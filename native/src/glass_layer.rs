use crate::{bar, glass, wide};
use std::{
    cell::{Cell, RefCell},
    ffi::{OsString, c_void},
    fs::OpenOptions,
    io::{self, Write},
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Alpha(u8),
    Uniform(u8, Option<u32>),
}

thread_local! {
    static MODE: Cell<Option<Mode>> = const { Cell::new(None) };
    static FAILED: Cell<bool> = const { Cell::new(false) };
    static BUFFER: RefCell<Option<Buffer>> = const { RefCell::new(None) };
}

fn tag(window: HWND, mode: usize) {
    unsafe {
        SetPropW(
            window,
            wide("CodexUsageOverlay.GlassLayer").as_ptr(),
            mode as *mut c_void,
        );
    }
}

fn uniform(window: HWND, percent: u8, key: Option<u32>) {
    unsafe {
        SetLayeredWindowAttributes(
            window,
            key.unwrap_or(0),
            (u16::from(percent) * 255 / 100) as u8,
            LWA_ALPHA | if key.is_some() { LWA_COLORKEY } else { 0 },
        );
    }
}

pub fn configure(window: HWND, mode: Mode) -> bool {
    let previous = MODE.replace(Some(mode));
    if previous == Some(mode) {
        return false;
    }
    let alpha = matches!(mode, Mode::Alpha(_));
    let was_alpha = matches!(previous, Some(Mode::Alpha(_)));
    let failed = FAILED.take();
    if alpha != was_alpha || failed {
        unsafe {
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
        }
    }
    match mode {
        Mode::Alpha(_) => tag(window, 1),
        Mode::Uniform(percent, key) => {
            BUFFER.with(|buffer| buffer.borrow_mut().take());
            uniform(window, percent, key);
            unsafe {
                RemovePropW(window, wide("CodexUsageOverlay.GlassLayer").as_ptr());
            }
        }
    }
    true
}

pub fn available() -> bool {
    !FAILED.get()
}

pub fn purge() {
    BUFFER.with(|buffer| buffer.borrow_mut().take());
}

pub fn clear(window: HWND) {
    MODE.set(None);
    FAILED.set(false);
    BUFFER.with(|buffer| buffer.borrow_mut().take());
    unsafe {
        RemovePropW(window, wide("CodexUsageOverlay.GlassLayer").as_ptr());
    }
}

pub fn present(window: HWND, dpi: u32, text: &[u16], hover: Option<bar::Action>) -> bool {
    let Some(Mode::Alpha(opacity)) = MODE.get() else {
        return false;
    };
    if FAILED.get() {
        return false;
    }
    let material = glass::current().unwrap_or_else(|| {
        let is_rainbow = crate::SETTINGS
            .with(|s| s.borrow().string("Theme", "RainbowText") == "RainbowText");
        if is_rainbow {
            glass::Material {
                dark: false,
                transparent: true,
                high_contrast: false,
            }
        } else {
            glass::Material {
                dark: false,
                transparent: false,
                high_contrast: false,
            }
        }
    });
    if material.high_contrast {
        return false;
    }
    let mut rect = unsafe { std::mem::zeroed() };
    if unsafe { GetClientRect(window, &mut rect) } == 0 || rect.right <= 0 || rect.bottom <= 0 {
        return false;
    }
    let mut live = false;
    let ok = BUFFER.with(|slot| {
        let mut buffer = slot.borrow_mut();
        if buffer
            .as_ref()
            .is_none_or(|b| (b.width, b.height) != (rect.right, rect.bottom))
        {
            *buffer = Buffer::new(rect.right, rect.bottom);
        }
        buffer.as_mut().is_some_and(|b| {
            live = material.transparent && crate::backdrop::draw(window, b.width, b.height, |source| {
                b.paint_live(dpi, text, hover, material, opacity, source);
            });
            if !live {
                b.paint(dpi, text, hover, material, opacity);
            }
            let size = SIZE {
                cx: b.width,
                cy: b.height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            unsafe {
                UpdateLayeredWindow(
                    window,
                    null_mut(),
                    null(),
                    &size,
                    b.dc,
                    &POINT { x: 0, y: 0 },
                    0,
                    &blend,
                    ULW_ALPHA,
                ) != 0
            }
        })
    });
    if ok {
        crate::backdrop::painted(window, live);
        tag(window, 2);
    } else {
        FAILED.set(true);
        crate::backdrop::fail(window);
        BUFFER.with(|slot| slot.borrow_mut().take());
        uniform(window, opacity.min(88), Some(glass::KEY));
        tag(window, 3);
    }
    ok
}

#[cfg(test)]
pub fn inspect_presented(inspect: impl FnOnce(&[u32], &[u32], Option<&crate::lens::Lens>)) {
    BUFFER.with(|slot| {
        let current = slot.borrow();
        let b = current.as_ref().unwrap();
        let pixels = unsafe { std::slice::from_raw_parts(b.pixels, b.tint.len()) };
        inspect(pixels, &b.tint, b.lens.as_ref());
    })
}

pub struct Buffer {
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    width: i32,
    height: i32,
    tint: Vec<u32>,
    lens: Option<crate::lens::Lens>,
}

impl Buffer {
    fn paint_live(
        &mut self,
        dpi: u32,
        text: &[u16],
        hover: Option<bar::Action>,
        material: glass::Material,
        opacity: u8,
        source: &[u32],
    ) {
        let (rainbow_on, style, liquid_glass) = crate::SETTINGS.with(|s| {
            let s = s.borrow();
            (
                s.flag("RainbowTextEnabled", true),
                s.string("BottomCapsuleStyle", "Rounded").to_owned(),
                s.string("Theme", glass::THEME) == glass::THEME,
            )
        });
        if !cfg!(test) && (rainbow_on || liquid_glass) {
            let (w, h) = (self.width as usize, self.height as usize);
            let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, w * h) };
            bar::paint_rainbow_glass_bar(
                pixels,
                self.width,
                self.height,
                dpi,
                text,
                hover,
                material.dark,
                opacity,
                &style,
                rainbow_on,
                liquid_glass,
                Some(source),
            );
            return;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        if self.lens.as_ref().is_none_or(|lens| lens.dpi != dpi) {
            self.lens = Some(crate::lens::Lens::new(w, h, dpi));
        }
        let lens = self.lens.as_mut().unwrap();
        lens.filter(source);
        let pixels = self.pixels;
        let rect = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        unsafe {
            std::ptr::write_bytes(pixels, 0, w * h);
        }
        bar::draw_glass_layer(self.dc, rect, dpi, text, hover, || unsafe {
            GdiFlush();
            let data = std::slice::from_raw_parts_mut(pixels, w * h);
            lens.material(data, material, opacity);
            #[cfg(test)]
            self.tint.copy_from_slice(data);
        });
        unsafe {
            GdiFlush();
            lens.finish(std::slice::from_raw_parts_mut(pixels, w * h));
        }
    }

    pub fn new(width: i32, height: i32) -> Option<Self> {
        if !(1..=4096).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = null_mut();
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if dib.is_null() {
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, dib);
            if previous.is_null() {
                DeleteObject(dib);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                dib,
                previous,
                pixels: pixels.cast(),
                width,
                height,
                tint: vec![0; (width * height) as usize],
                lens: None,
            })
        }
    }

    pub fn paint(
        &mut self,
        dpi: u32,
        text: &[u16],
        hover: Option<bar::Action>,
        material: glass::Material,
        opacity: u8,
    ) {
        let (rainbow_on, style, liquid_glass) = crate::SETTINGS.with(|s| {
            let s = s.borrow();
            (
                s.flag("RainbowTextEnabled", true),
                s.string("BottomCapsuleStyle", "Rounded").to_owned(),
                s.string("Theme", glass::THEME) == glass::THEME,
            )
        });
        if !cfg!(test) && (rainbow_on || liquid_glass) {
            self.lens = None;
            let len = self.tint.len();
            let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, len) };
            bar::paint_rainbow_glass_bar(
                pixels,
                self.width,
                self.height,
                dpi,
                text,
                hover,
                material.dark,
                opacity,
                &style,
                rainbow_on,
                liquid_glass,
                None,
            );
            return;
        }
        // A dropped or unusable frame must not survive in the filter cache.
        self.lens = None;
        let bounds = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        let pixels = self.pixels;
        let len = self.tint.len();
        let width = self.width as usize;
        let rows = unsafe { std::slice::from_raw_parts_mut(pixels, len) };
        let (light, dark) = if material.dark {
            (0x474346, 0x242529)
        } else {
            (0xf0f3fa, 0xdbe2ed)
        };
        for (y, row) in rows.chunks_exact_mut(width).enumerate() {
            let t = y as f32 / self.height as f32;
            row.fill(mix(light, dark, (t * t).min(1.0)));
        }
        // Synchronize GDI before reading the selected top-down DIB.
        bar::draw_glass_layer(self.dc, bounds, dpi, text, hover, || unsafe {
            GdiFlush();
            self.tint
                .copy_from_slice(std::slice::from_raw_parts(pixels, len));
        });
        unsafe {
            GdiFlush();
        }
        let radius = (self.height.min(self.width) as f32) / 2.;
        let span = self.width as f32;
        let rows = unsafe { std::slice::from_raw_parts_mut(pixels, len) };
        for (y, row) in rows.chunks_exact_mut(width).enumerate() {
            let y = y as f32 + 0.5;
            let t = y / self.height as f32;
            let dy = (y - radius).abs();
            let opacity = f32::from(opacity) / 100.;
            let band = ((0.5 - (t - 0.5).abs()) / 0.25).clamp(0., 1.);
            let band = band * band * (3. - 2. * band);
            let surface_alpha = if material.dark { 169. } else { 164. } + 67. * band;
            let rim_rgb = if t < 0.52 {
                if material.dark { 0xccc3bb } else { 0xffffff }
            } else {
                if material.dark { 0x191b21 } else { 0x8a9aaf }
            };
            for (x, pixel) in row.iter_mut().enumerate() {
                let dx = (radius - (x as f32 + 0.5).min(span - x as f32 - 0.5)).max(0.);
                let dist = if dx == 0. { dy } else { dx.hypot(dy) };
                let edge = radius - dist;
                let coverage = (edge + 0.5).clamp(0., 1.);
                if coverage == 0. {
                    *pixel = 0;
                    continue;
                }
                let raw = *pixel & 0x00ffffff;
                let index = (y as usize) * width + x;
                let foreground = raw != (self.tint[index] & 0x00ffffff);
                let rim = ((1.45 - edge) / 1.45).clamp(0., 1.);
                let (rgb, alpha) = if foreground {
                    (raw, 255.)
                } else {
                    (
                        mix(raw, rim_rgb, rim * 0.48),
                        opacity * (surface_alpha + rim * (235. - surface_alpha).max(0.)),
                    )
                };
                let alpha = (alpha * coverage).round() as u32;
                let premultiply = |shift| (channel(rgb, shift) * alpha / 255) << shift;
                *pixel = (alpha << 24) | premultiply(16) | premultiply(8) | premultiply(0);
            }
        }
    }

    pub fn write_bitmap(&self, path: OsString) -> io::Result<()> {
        let bytes = (self.tint.len() * 4) as u32;
        let mut out = OpenOptions::new().create_new(true).write(true).open(path)?;
        out.write_all(b"BM")?;
        for value in [54 + bytes, 0, 54, 40] {
            out.write_all(&value.to_le_bytes())?;
        }
        out.write_all(&self.width.to_le_bytes())?;
        out.write_all(&(-self.height).to_le_bytes())?;
        out.write_all(&1u16.to_le_bytes())?;
        out.write_all(&32u16.to_le_bytes())?;
        for value in [0, bytes, 0, 0, 0, 0] {
            out.write_all(&value.to_le_bytes())?;
        }
        out.write_all(unsafe {
            std::slice::from_raw_parts(self.pixels.cast::<u8>(), bytes as usize)
        })
    }
}

fn channel(value: u32, shift: u32) -> u32 {
    (value >> shift) & 255
}

fn mix(a: u32, b: u32, ratio: f32) -> u32 {
    let alpha = (ratio * 256.).round() as u32;
    let component =
        |shift| ((channel(a, shift) * (256 - alpha) + channel(b, shift) * alpha) >> 8) << shift;
    component(16) | component(8) | component(0)
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.dib);
            DeleteDC(self.dc);
        }
    }
}

#[test]
fn per_pixel_layer_presents_preserves_clicks_and_releases_the_buffer() {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };
    let owner = crate::preview::fixture_window(720, 28).unwrap();
    let previous =
        crate::SETTINGS.with(|slot| slot.replace(crate::settings::Settings::preview(glass::THEME)));
    let text = wide(crate::preview::preview_caption());
    let text = &text[..text.len() - 1];
    glass::preview(false, true, || unsafe {
        configure(owner, Mode::Uniform(88, Some(glass::KEY)));
        assert!(configure(owner, Mode::Alpha(100)));
        ShowWindow(owner, SW_SHOWNOACTIVATE);
        InvalidateRect(owner, null(), 0);
        SendMessageW(owner, WM_PAINT, 0, 0);
        assert_ne!(IsWindowVisible(owner), 0);
        assert_ne!(GetForegroundWindow(), owner);
        assert_eq!(
            GetPropW(owner, wide("CodexUsageOverlay.GlassLayer").as_ptr()) as usize,
            2
        );
        let (mut corner, mut middle, mut glyph, mut edge) = (0, 0, 0, 0);
        BUFFER.with(|slot| {
            let value = slot.borrow();
            let b = value.as_ref().unwrap();
            let pixels = std::slice::from_raw_parts(b.pixels, b.tint.len());
            corner = pixels[0] >> 24;
            middle = pixels[14 * 720 + 400] >> 24;
            glyph = pixels.iter().filter(|&&p| p >> 24 == 255).count();
            edge = pixels
                .iter()
                .filter(|&&p| (1..150).contains(&(p >> 24)))
                .count();
            assert!(
                pixels
                    .iter()
                    .all(|&p| [0, 8, 16].iter().all(|shift| channel(p, *shift) <= p >> 24))
            );
        });
        assert_eq!(corner, 0);
        assert!((140..255).contains(&middle));
        assert!(glyph > 200 && edge > 20);
        let counts = || {
            (
                GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
                GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
            )
        };
        for _ in 0..12 {
            assert!(present(owner, 96, text, Some(bar::Action::Refresh)));
        }
        let warm = counts();
        let start = std::time::Instant::now();
        for i in 0..120 {
            assert!(present(
                owner,
                96,
                text,
                (i % 2 == 0).then_some(bar::Action::Refresh)
            ));
        }
        let after = counts();
        if std::env::var_os("OVERLAY_PIXEL_RESOURCE_CHECK").is_some() {
            println!(
                "Opaque glyph pixels={glyph}; partial edge pixels={edge}; middle alpha={middle}; 120 presents {:?}; GDI/USER {warm:?}->{after:?}",
                start.elapsed()
            );
            assert_eq!(warm, after);
        }
        let layout = bar::Layout::new(
            RECT {
                left: 0,
                top: 0,
                right: 720,
                bottom: 28,
            },
            96,
        );
        let x = (0..720)
            .find(|&x| layout.action_at(x, 14) == Some(bar::Action::Refresh))
            .unwrap()
            + 10;
        SendMessageW(owner, WM_LBUTTONUP, 0, (x | (14 << 16)) as isize);
        assert!(crate::REFRESH.take());
        crate::RADAR_REFRESH.take();
        configure(owner, Mode::Uniform(100, None));
        assert_ne!(
            GetLayeredWindowAttributes(owner, null_mut(), null_mut(), null_mut()),
            0
        );
        BUFFER.with(|slot| assert!(slot.borrow().is_none()));
        configure(owner, Mode::Alpha(100));
        assert!(present(owner, 96, text, None));
        SendMessageW(owner, WM_CLOSE, 0, 0);
        assert_eq!(IsWindow(owner), 0);
        BUFFER.with(|slot| assert!(slot.borrow().is_none()));
    });
    crate::SETTINGS.with(|slot| slot.replace(previous));
}
