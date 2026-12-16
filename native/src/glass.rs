use crate::{SETTINGS, wide};
use std::{cell::Cell, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{Dwm::*, Gdi::*},
    System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    },
};

pub const THEME: &str = "LiquidGlass";
pub const KEY: u32 = 0x01fe01;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Material {
    pub dark: bool,
    pub transparent: bool,
    pub high_contrast: bool,
}

thread_local! {
    static SYSTEM: Cell<Option<Material>> = const { Cell::new(None) };
}

impl Material {
    pub fn current(theme: &str) -> Option<Self> {
        match theme {
            THEME => {
                let mut base = SYSTEM.with(|slot| {
                    slot.get().unwrap_or_else(|| {
                        let value = Self::read();
                        slot.set(Some(value));
                        value
                    })
                });
                let (tone, mode) = SETTINGS.with(|s| {
                    let s = s.borrow();
                    (
                        s.string("GlassThemeTone", "Auto").to_owned(),
                        s.string("GlassMode", "Balanced").to_owned(),
                    )
                });
                match tone.as_str() {
                    "Dark" => base.dark = true,
                    "Light" => base.dark = false,
                    _ => {}
                }
                if mode == "Solid" {
                    base.transparent = false;
                }
                Some(base)
            }
            _ => None,
        }
    }

    fn read() -> Self {
        let mut high = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            dwFlags: 0,
            lpszDefaultScheme: null_mut(),
        };
        let mut composed = 0;
        unsafe {
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, high.cbSize, (&raw mut high).cast(), 0);
            DwmIsCompositionEnabled(&mut composed);
        }
        let high_contrast = high.dwFlags & HCF_HIGHCONTRASTON != 0;
        Self {
            dark: !personalize("AppsUseLightTheme"),
            transparent: !high_contrast && composed != 0 && personalize("EnableTransparency"),
            high_contrast,
        }
    }

    pub fn palette(self) -> (u32, u32, u32, u32, u32) {
        if self.high_contrast {
            unsafe {
                let background = GetSysColor(COLOR_WINDOW);
                let ink = GetSysColor(COLOR_WINDOWTEXT);
                return (background, background, ink, ink, ink);
            }
        }
        if self.dark {
            // 深海极光玻璃（BGR 序）：深海蓝底 / 卡片微亮 / 冰白正文 / 柔和浅蓝次级 / 高对比亮蓝告警
            (0x2e1f14, 0x422d1e, 0xfff6f2, 0xe2d0be, 0x8db4ff)
        } else {
            // 冰川液态玻璃（BGR 序）：澄澈冰蓝白 / 亮白卡片 / 深海蓝黑正文 / 蓝灰次级 / 深红高对比告警
            (0xfaefe6, 0xfffcfa, 0x41230a, 0x6b4e38, 0x18328d)
        }
    }

    pub fn capsule(self, dc: HDC, rect: RECT, dpi: u32) {
        let (background, _, _, _, _) = self.palette();
        if self.high_contrast {
            fill(dc, rect, background);
            return;
        }
        fill(dc, rect, if self.transparent { KEY } else { background });
        let height = rect.bottom - rect.top;
        if height <= 3 || rect.right - rect.left <= 3 {
            return;
        }
        let inset = (dpi / 96).max(1) as i32;
        let (top, lower, edge, shade) = if self.dark {
            // 深海极光胶囊渐变（BGR 序）
            (0x452d1d, 0x291a10, 0x8c6346, 0x1c1109)
        } else {
            // 冰川液态玻璃胶囊渐变（BGR 序）
            (0xfffdf8, 0xf5e8dc, 0xffffff, 0xe2ccb8)
        };
        rounded_gradient(dc, rect, height, edge, shade);
        let inner = RECT {
            left: rect.left + inset,
            top: rect.top + inset,
            right: rect.right - inset,
            bottom: rect.bottom - inset,
        };
        rounded_gradient(dc, inner, height - 2 * inset, top, lower);
    }

    pub fn frame(self, window: HWND) {
        apply_frame(window, Some(self));
    }
}

fn personalize(name: &str) -> bool {
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let mut value = 1u32;
    let mut bytes = size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut bytes,
        );
    }
    value != 0
}

pub fn current() -> Option<Material> {
    SETTINGS.with(|s| Material::current(s.borrow().string("Theme", "RainbowText")))
}

pub fn clip_capsule(dc: HDC, rect: RECT) -> i32 {
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return 0;
        }
        let height = rect.bottom - rect.top;
        let clip = CreateRoundRectRgn(rect.left, rect.top, rect.right, rect.bottom, height, height);
        if !clip.is_null() {
            ExtSelectClipRgn(dc, clip, RGN_AND);
            DeleteObject(clip);
        }
        saved
    }
}

pub fn preview<T>(dark: bool, transparent: bool, draw: impl FnOnce() -> T) -> T {
    SYSTEM.with(|slot| {
        let previous = slot.replace(Some(Material {
            dark,
            transparent,
            high_contrast: false,
        }));
        let result = draw();
        slot.set(previous);
        result
    })
}

fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = GetStockObject(DC_BRUSH) as HBRUSH;
        let previous = SetDCBrushColor(dc, color);
        FillRect(dc, &rect, brush);
        SetDCBrushColor(dc, previous);
    }
}

fn rounded_gradient(dc: HDC, rect: RECT, diameter: i32, top: u32, bottom: u32) {
    let vertex = |x, y, color: u32| TRIVERTEX {
        x,
        y,
        Red: ((color & 255) << 8) as u16,
        Green: (color & 0xff00) as u16,
        Blue: ((color >> 8) & 0xff00) as u16,
        Alpha: 0,
    };
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        let clip = CreateRoundRectRgn(
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            diameter,
            diameter,
        );
        if !clip.is_null() {
            ExtSelectClipRgn(dc, clip, RGN_AND);
            let vertices = [
                vertex(rect.left, rect.top, top),
                vertex(rect.right, rect.bottom, bottom),
            ];
            let mesh = GRADIENT_RECT {
                UpperLeft: 0,
                LowerRight: 1,
            };
            GradientFill(
                dc,
                vertices.as_ptr(),
                2,
                (&raw const mesh).cast(),
                1,
                GRADIENT_FILL_RECT_V,
            );
            DeleteObject(clip);
        }
        RestoreDC(dc, saved);
    }
}

fn apply_frame(window: HWND, material: Option<Material>) {
    let dark = i32::from(material.is_some_and(|m| m.dark && !m.high_contrast));
    let backdrop = if material.is_some_and(|m| m.transparent) {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_AUTO
    };
    let corner = if material.is_some_and(|m| !m.high_contrast) {
        DWMWCP_ROUND
    } else {
        DWMWCP_DEFAULT
    };
    for (attribute, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, dark),
        (DWMWA_SYSTEMBACKDROP_TYPE, backdrop),
        (DWMWA_WINDOW_CORNER_PREFERENCE, corner),
    ] {
        unsafe {
            DwmSetWindowAttribute(
                window,
                attribute as u32,
                (&raw const value).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

pub fn refresh_windows(owner: HWND) {
    unsafe extern "system" fn refresh(window: HWND, owner: LPARAM) -> i32 {
        if unsafe { crate::owned_window(window, owner as HWND) } {
            if window != owner as HWND {
                apply_frame(window, current());
            }
            unsafe {
                RedrawWindow(
                    window,
                    std::ptr::null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                );
            }
        }
        1
    }
    unsafe {
        EnumThreadWindows(
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
            Some(refresh),
            owner as LPARAM,
        );
    }
}

pub fn system_changed(owner: HWND) {
    SYSTEM.set(None);
    if current().is_some() {
        refresh_windows(owner);
    }
}

pub fn panel(window: HWND, message: u32, dc: WPARAM) -> Option<LRESULT> {
    if !matches!(
        message,
        WM_ERASEBKGND | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
    ) {
        return None;
    }
    let (base, _, ink, _, _) = current()?.palette();
    let dc = dc as HDC;
    unsafe {
        if message == WM_ERASEBKGND {
            let mut rect = std::mem::zeroed();
            GetClientRect(window, &mut rect);
            fill(dc, rect, base);
            return Some(1);
        }
        SetBkColor(dc, base);
        SetTextColor(dc, ink);
        SetDCBrushColor(dc, base);
        Some(GetStockObject(DC_BRUSH) as LRESULT)
    }
}

#[test]
fn glass_paints_rounded_corners_and_preserves_resources() {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };

    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 1440;
        info.bmiHeader.biHeight = 56;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut data = null_mut();
        let image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        assert!(!image.is_null());
        let saved = SelectObject(dc, image);
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let settings =
            SETTINGS.with(|slot| slot.replace(crate::settings::Settings::preview(THEME)));
        let sample = wide(crate::preview::preview_caption());
        let counts = || {
            (
                GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
                GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
            )
        };
        let mut before = counts();
        let started = std::time::Instant::now();
        for i in 0..204 {
            let dpi = [96, 120, 192][i % 3];
            let width = if i % 4 == 0 { 300 } else { 720 } * dpi as i32 / 96;
            let bounds = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: 28 * dpi as i32 / 96,
            };
            let material = Material {
                dark: i % 2 == 0,
                transparent: i % 5 != 0,
                high_contrast: false,
            };
            preview(material.dark, material.transparent, || {
                crate::bar::draw_hover(
                    dc,
                    bounds,
                    dpi,
                    &sample[..sample.len() - 1],
                    Some(crate::bar::Action::Settings),
                );
            });
            assert_eq!(
                GetPixel(dc, 0, 0),
                if material.transparent {
                    KEY
                } else {
                    material.palette().0
                }
            );
            assert_ne!(GetPixel(dc, bounds.right / 2, bounds.top + 3), KEY);
            if i == 23 {
                before = counts();
            }
        }
        SendMessageW(owner, WM_MOUSEMOVE, 0, 657 | (10 << 16));
        assert!(crate::HOVER.get().is_some());
        SendMessageW(owner, windows_sys::Win32::UI::Controls::WM_MOUSELEAVE, 0, 0);
        assert_eq!(crate::HOVER.get(), None);
        let after = counts();
        if std::env::var_os("OVERLAY_GLASS_RESOURCE_CHECK").is_some() {
            println!(
                "GDI/USER after warmup then 180 glass draws and hover: {before:?} -> {after:?}, elapsed {:?} with 24 warmup draws",
                started.elapsed()
            );
            assert_eq!(before, after);
        }
        SETTINGS.with(|slot| slot.replace(settings));
        DestroyWindow(owner);
        SelectObject(dc, saved);
        DeleteObject(image);
        DeleteDC(dc);
    }
}

#[test]
fn theme_button_switches_and_persists_in_an_isolated_profile() {
    use std::{env, fs, process::Command};
    if env::var_os("OVERLAY_GLASS_SETTINGS_FIXTURE").is_some() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        crate::show_settings(owner);
        unsafe {
            let name = wide("CodexOverlayNativeSettings");
            let mut form = null_mut();
            loop {
                form = FindWindowExW(null_mut(), form, name.as_ptr(), std::ptr::null());
                if form.is_null() || GetWindow(form, GW_OWNER) == owner {
                    break;
                }
            }
            assert!(!form.is_null());
            SendMessageW(form, WM_COMMAND, 108, 0);
            assert_eq!(crate::settings::Settings::read().string("Theme", ""), THEME);
            SendMessageW(form, WM_COMMAND, 105, 0);
            let restored = crate::settings::Settings::read();
            assert_eq!(restored.string("Theme", ""), "LightCard");
            assert_eq!(restored.string("RefreshSeconds", ""), "60");
            DestroyWindow(form);
            DestroyWindow(owner);
        }
        return;
    }
    let root = env::temp_dir().join(format!("codex-glass-test-{}", std::process::id()));
    let profile = root.join("CodexUsageOverlayNative");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("settings.ini"),
        "Theme=RainbowText\r\nRefreshSeconds=60\r\nOnboardingCompleted=True\r\n",
    )
    .unwrap();
    let result = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "glass::theme_button_switches_and_persists_in_an_isolated_profile",
        ])
        .env("OVERLAY_GLASS_SETTINGS_FIXTURE", "1")
        .env("LOCALAPPDATA", &root)
        .status()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(result.success());
}
