use super::*;
use crate::{SETTINGS, glass, glass_layer, preview, settings};
use windows_sys::Win32::{
    Graphics::{Dwm::DwmFlush, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::*,
};

#[test]
fn crop_respects_physical_coordinates_and_rejects_invalid_frames() {
    let host = RECT {
        left: -2731,
        top: -65,
        right: -331,
        bottom: 1335,
    };
    let size = SizeInt32 {
        Width: 2400,
        Height: 1400,
    };
    for (w, h) in [(720, 28), (900, 35), (1440, 56), (375, 35)] {
        let rect = RECT {
            left: -2321,
            top: -59,
            right: -2321 + w,
            bottom: -59 + h,
        };
        let area = Crop::in_frame(rect, host, size).unwrap();
        assert_eq!(
            (area.x, area.y, area.w, area.h),
            (410, 6, w as u32, h as u32)
        );
        assert_eq!(area.source_box().right, 410 + w as u32);
        assert!(
            Crop::in_frame(
                RECT {
                    left: -2732,
                    ..rect
                },
                host,
                size
            )
            .is_none()
        );
        assert!(
            Crop::in_frame(
                rect,
                host,
                SizeInt32 {
                    Width: 2399,
                    ..size
                }
            )
            .is_none()
        );
    }
    assert!(!allowed_size(SizeInt32 {
        Width: 8192,
        Height: 8192
    }));
    assert!(Source::verified(std::process::id(), null_mut()).is_none());
}

fn pump(duration: Duration) {
    let end = Instant::now() + duration;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while Instant::now() < end {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let left = end.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                MsgWaitForMultipleObjectsEx(
                    0,
                    null(),
                    left.as_millis().max(1) as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
    }
}

fn put(w: HWND, width: i32, height: i32, pixels: &[u32]) {
    assert_eq!(pixels.len(), (width * height) as usize);
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut data = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        assert!(!bitmap.is_null());
        let previous = SelectObject(dc, bitmap);
        let target = std::slice::from_raw_parts_mut(data.cast::<u32>(), pixels.len());
        target.copy_from_slice(pixels);
        GdiFlush();
        let size = windows_sys::Win32::Foundation::SIZE {
            cx: width,
            cy: height,
        };
        let point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        assert_ne!(
            UpdateLayeredWindow(
                w,
                null_mut(),
                null(),
                &size,
                dc,
                &point,
                0,
                &blend,
                ULW_ALPHA
            ),
            0
        );
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        DwmFlush();
    }
}

struct Fixture {
    source: HWND,
    bar: HWND,
    w: i32,
    h: i32,
}
impl Fixture {
    fn make_source(w: i32, h: i32) -> HWND {
        unsafe {
            let module = GetModuleHandleW(null());
            let name = wide("OverlayOwnedMotionFixture");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                lpszClassName: name.as_ptr(),
                hInstance: module,
                ..std::mem::zeroed()
            };
            assert!(
                RegisterClassW(&wc) != 0
                    || windows_sys::Win32::Foundation::GetLastError()
                        == windows_sys::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS
            );
            let source = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                name.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                -18000,
                -18000,
                w + 96,
                h + 80,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            assert!(!source.is_null());
            source
        }
    }

    fn new(w: i32, h: i32) -> Self {
        let source = Self::make_source(w, h);
        let bar = preview::fixture_window(w, h).unwrap();
        let s = Self { source, bar, w, h };
        s.place(-18000, -18000);
        pump(Duration::from_millis(50));
        s
    }

    fn place(&self, x: i32, y: i32) {
        unsafe {
            assert_ne!(
                SetWindowPos(
                    self.source,
                    HWND_BOTTOM,
                    x,
                    y,
                    self.w + 96,
                    self.h + 80,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW
                ),
                0
            );
            assert_ne!(
                SetWindowPos(
                    self.bar,
                    HWND_BOTTOM,
                    x + 48,
                    y + 40,
                    self.w,
                    self.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW
                ),
                0
            );
            glass_layer::configure(self.bar, glass_layer::Mode::Alpha(100));
            InvalidateRect(self.bar, null(), 0);
        }
    }

    fn open(&self) {
        let host = desktop::Desktop::fixture(std::process::id()).unwrap();
        let source = Source {
            window: self.source,
            host,
            fixture: true,
        };
        assert!(source.active() && source.window != self.bar);
        start(self.bar, source);
        assert!(
            active(),
            "WGC initialization did not create a fixture session"
        );
    }

    fn pixels(&self) -> Vec<u32> {
        let mut result = Vec::new();
        draw(self.bar, self.w, self.h, |pixels| {
            result.extend_from_slice(pixels)
        });
        result
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.bar) != 0 {
                SendMessageW(self.bar, WM_CLOSE, 0, 0);
            }
            DestroyWindow(self.source);
        }
    }
}

#[test]
#[ignore = "requires interactive Windows graphics, only our own off-screen fixture"]
fn window_transport() {
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let foreground = unsafe { GetForegroundWindow() };
    let old = SETTINGS.with(|s| s.replace(settings::Settings::preview(glass::THEME)));
    glass::preview(false, true, || {
        let f = Fixture::new(900, 35);
        let draw_color = |color: u32| put(f.source, 996, 115, &vec![0xff000000 | color; 996 * 115]);
        draw_color(0x00886333);
        let started = Instant::now();
        f.open();
        LIVE.with(|slot|{
            let current=slot.borrow();
            let c=&current.as_ref().unwrap().session;
            println!("WGC WinRT readback: cursor={:?}, secondary windows={:?}, border required={:?}, minimum interval (100ns units)={:?}",
                c.IsCursorCaptureEnabled(),c.IncludeSecondaryWindows(),c.IsBorderRequired(),c.MinUpdateInterval().map(|x|x.Duration));
        });
        println!("Fixture opened in {:?} dpi={}", started.elapsed(), unsafe {
            GetDpiForWindow(f.bar)
        });
        for color in [0x0033aff2, 0x00eebc88, 0x00443993] {
            draw_color(color);
            pump(Duration::from_millis(270));
            let pixels = f.pixels();
            println!(
                "Time {:?} WGC sample {:?} expected {:08x} pixels {} active {} error {}",
                started.elapsed(),
                pixels.first().map(|p| format!("{:08x}", p)),
                color,
                pixels.len(),
                active(),
                FAULT.get()
            );
            assert_eq!(pixels.len(), 900 * 35);
            assert_eq!(
                unsafe { GetPropW(f.bar, wide(STATUS).as_ptr()) } as usize,
                3
            );
            assert!(pixels.iter().all(|x| x & 0xffffff == color));
        }
        let mut empty = vec![0xff888888; 996 * 115];
        for row in empty.as_chunks_mut::<996>().0.iter_mut().skip(40).take(35) {
            row[48..948].fill(0);
        }
        put(f.source, 996, 115, &empty);
        pump(Duration::from_millis(230));
        assert!(active() && f.pixels().is_empty());
        glass_layer::inspect_presented(|_, _, lens| assert!(lens.is_none()));
        f.show_frame(&pattern(996, 115, 12));
        println!("Transparent region cleared all image data and recovered in the same session.");
        assert_eq!(foreground, unsafe { GetForegroundWindow() });
        stop(f.bar);
        assert!(!active() && f.pixels().is_empty());
    });
    SETTINGS.with(|s| s.replace(old));
}

fn pattern(w: i32, h: i32, phase: i32) -> Vec<u32> {
    let colors = [0x2166b2, 0x1ac6ce, 0x74d89b, 0xffcb46, 0xf16d53, 0x934acb];
    (0..h)
        .flat_map(|y| {
            (0..w).map(move |x| {
                let z = x + 2 * y + phase;
                let c = colors[(z / 56 % 6) as usize];
                let (a, b) = if (x + phase + y / 2) % 4 < 2 {
                    (44, 2)
                } else {
                    (-34, 0)
                };
                let channel =
                    |shift: u32| ((((c >> shift) & 255) + a + b).clamp(0, 255) as u32) << shift;
                let rgb = match z % 56 {
                    0..=2 => 0x111929,
                    3..=4 => 0xffefd3,
                    _ => channel(0) | channel(8) | channel(16),
                };
                0xff000000 | rgb
            })
        })
        .collect()
}

fn crop(source: &[u32], w: i32, h: i32) -> Vec<u32> {
    source
        .chunks_exact((w + 96) as usize)
        .skip(40)
        .take(h as usize)
        .flat_map(|row| row[48..48 + w as usize].iter().copied())
        .collect()
}

fn save(name: &str, w: i32, h: i32, source: &[u32]) {
    if let Some(root) = std::env::var_os("OWNED_MOTION_EVIDENCE") {
        let path = std::path::PathBuf::from(root).join(format!("{name}-{w}x{h}.bgra"));
        let bytes = unsafe {
            std::slice::from_raw_parts(source.as_ptr().cast::<u8>(), std::mem::size_of_val(source))
        };
        assert_eq!(source.len(), (w * h) as usize);
        std::fs::write(path, bytes).unwrap();
    }
}

fn crossing(line: &[u32]) -> f32 {
    let i = line
        .windows(2)
        .position(|p| p[0] & 255 < 128 && p[1] & 255 >= 128)
        .unwrap();
    let (a, b) = ((line[i] & 255) as f32, (line[i + 1] & 255) as f32);
    i as f32 + (127.5 - a) / (b - a)
}

fn high_frequency(data: &[u32], w: usize, h: usize) -> f64 {
    let mut total = 0f64;
    let mut n = 0;
    for row in data.chunks_exact(w) {
        for p in row[h..w - h].windows(3) {
            let v = |a: u32| ((a >> 8) & 255) as i32;
            total += (v(p[0]) - 2 * v(p[1]) + v(p[2])).abs() as f64;
            n += 1;
        }
    }
    total / n as f64
}

impl Fixture {
    fn show_frame(&self, src: &[u32]) -> Vec<u32> {
        let expected = crop(src, self.w, self.h);
        let end = Instant::now() + Duration::from_secs(2);
        put(self.source, self.w + 96, self.h + 80, src);
        while Instant::now() < end && active() {
            pump(Duration::from_millis(5));
            let now = self.pixels();
            if now == expected && unsafe { GetPropW(self.bar, wide(STATUS).as_ptr()) } as usize == 3
            {
                return now;
            }
        }
        let now = self.pixels();
        panic!(
            "No matching current WGC crop. Received {} px, different {}. Active {}. Failure {}. Status {} Layer {}.",
            now.len(),
            now.iter().zip(expected).filter(|(a, b)| **a != *b).count(),
            active(),
            FAULT.get(),
            unsafe { GetPropW(self.bar, wide(STATUS).as_ptr()) } as usize,
            unsafe { GetPropW(self.bar, wide("CodexUsageOverlay.GlassLayer").as_ptr()) } as usize
        );
    }
}

#[test]
#[ignore = "Windows, own off-screen WGC window. Exports only generated motion input and this fixture's DIBs."]
fn moving_texture() {
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let focus = unsafe { GetForegroundWindow() };
    let old = SETTINGS.with(|s| s.replace(settings::Settings::preview(glass::THEME)));
    let text = wide(preview::quota_caption("low").unwrap());
    for (logical, dpi, dark, count) in [
        (720, 120, false, 43),
        (720, 120, true, 3),
        (720, 96, false, 2),
        (720, 192, true, 2),
        (300, 120, true, 2),
    ] {
        glass::preview(dark, true, || {
            let (w, h) = (logical * dpi / 96, 28 * dpi / 96);
            let f = Fixture::new(w, h);
            let mode = if dark { "dark" } else { "light" };
            let caption = &text[..text.len() - 1];
            unsafe {
                SetWindowTextW(f.bar, text.as_ptr());
            }
            let initial = pattern(w + 96, h + 80, 0);
            put(f.source, w + 96, h + 80, &initial);
            f.open();
            let nominal = unsafe { GetDpiForWindow(f.bar) };
            let mut first = Vec::new();
            let mut begin = Instant::now();
            let mut previous = Vec::new();
            let mut min_changed = usize::MAX;
            let mut worst = Duration::ZERO;
            let mut high = 0.;
            for i in 0..count {
                let phase = 8 * i;
                let scene = pattern(w + 96, h + 80, phase);
                if i == 7 || i == 21 {
                    // A real negative-origin move, without touching the foreground.
                    f.place(-18000 - i * 2, -18000 - i);
                }
                if i == 1 {
                    begin = Instant::now();
                }
                let issued = Instant::now();
                let data = f.show_frame(&scene);
                if i > 0 {
                    worst = worst.max(issued.elapsed());
                }
                if nominal != dpi as u32 {
                    assert!(glass_layer::present(f.bar, dpi as u32, caption, None));
                }
                assert_eq!(
                    unsafe { GetPropW(f.bar, wide("CodexUsageOverlay.GlassLayer").as_ptr()) }
                        as usize,
                    2
                );
                let prefix = format!("{mode}-{dpi}-{logical}-{i:02}");
                save(&format!("{prefix}-source"), w + 96, h + 80, &scene);
                save(&format!("{prefix}-crop"), w, h, &data);
                glass_layer::inspect_presented(|pixels, background, lens| {
                    let lens = lens.unwrap();
                    assert_eq!(lens.dpi, dpi as u32);
                    assert_eq!(pixels[0], 0);
                    assert!(
                        pixels.iter().filter(|&&p| p >> 24 == 255).count() > pixels.len() * 9 / 10
                    );
                    assert!(pixels.iter().filter(|&&p| p >> 24 == 0).count() > 4);
                    save(&format!("{prefix}-after"), w, h, pixels);
                    save(&format!("{prefix}-pretext"), w, h, background);
                    if i == 0 {
                        first = pixels.to_vec();
                        let flat = lens.inspect(false);
                        let bent = lens.inspect(true);
                        let hf = |image: &[u32]| high_frequency(image, w as usize, h as usize);
                        high = hf(&flat) / hf(&data);
                        assert!(high < 0.14);
                        println!(
                            "WGC {mode} {w}x{h} DPI {dpi} (monitor {nominal}) HF {:.3} -> {:.3} -> {:.3}, stem pixels {}, clear corners {}, high-frequency reduction {:.2}%",
                            hf(&data),
                            hf(&flat),
                            hf(&bent),
                            pixels
                                .iter()
                                .zip(background)
                                .filter(|(p, b)| (**p & 0xffffff) != **b)
                                .count(),
                            pixels.iter().filter(|&&p| p == 0).count(),
                            100. * (1. - high)
                        );
                        save(&format!("{prefix}-blur"), w, h, &flat);
                        save(&format!("{prefix}-bent"), w, h, &bent);
                    } else {
                        let changed = pixels.iter().zip(&previous).filter(|(a, b)| a != b).count();
                        min_changed = min_changed.min(changed);
                        assert!(changed > pixels.len() / 3);
                    }
                    if i == 42 {
                        assert!(
                            pixels == first.as_slice(),
                            "One full motion period must be bit-identical"
                        );
                    }
                    previous = pixels.to_vec();
                });
            }
            println!(
                "{} distinct steps delivered in {:?}, worst frame {:?}, min changed {} of {}. Closed cycle {}",
                count - 1,
                begin.elapsed(),
                worst,
                min_changed,
                w * h,
                count == 43
            );
            if dpi == 120 && logical == 720 {
                let mut previous = Vec::new();
                for step in 0..3 {
                    let base = pattern(w + 96, h + 80, step * 16);
                    let neutral: Vec<_> = base
                        .iter()
                        .enumerate()
                        .map(|(i, &p)| {
                            let x = i % (w + 96) as usize;
                            let y = i / (w + 96) as usize;
                            let band = (x + step as usize * 16 + y / 2) % 198;
                            let tone = match band {
                                0..=2 => {
                                    if dark {
                                        200
                                    } else {
                                        60
                                    }
                                }
                                30..=100 => {
                                    if dark {
                                        28
                                    } else {
                                        247
                                    }
                                }
                                _ => {
                                    if dark {
                                        15 + (p & 255) / 5
                                    } else {
                                        190 + (p & 255) / 4
                                    }
                                }
                            };
                            0xff000000 | (tone * 0x010101)
                        })
                        .collect();
                    let prefix = format!("neutral-{mode}-{step:02}");
                    f.show_frame(&neutral);
                    save(&format!("{prefix}-source"), w + 96, h + 80, &neutral);
                    glass_layer::inspect_presented(|pixels, _, lens| {
                        assert!(lens.is_some() && pixels != previous);
                        save(&format!("{prefix}-after"), w, h, pixels);
                        previous = pixels.to_vec();
                    });
                }
            }
            if count == 43 {
                let chart: Vec<u32> = (0..h + 80)
                    .flat_map(|y| {
                        (0..w + 96).map(move |x| {
                            if x < w / 2 + 48 + 2 * (y - 40 - h / 2) {
                                0xff000000
                            } else {
                                0xffffffff
                            }
                        })
                    })
                    .collect();
                let data = f.show_frame(&chart);
                save("calibration-crop", w, h, &data);
                glass_layer::inspect_presented(|pixels, _, lens| {
                    let lens = lens.unwrap();
                    let flat = lens.inspect(false);
                    let bent = lens.inspect(true);
                    let delta = |y: usize| {
                        let row = y * w as usize;
                        let line = row..row + w as usize;
                        (crossing(&bent[line.clone()]) - crossing(&flat[line])) / 2.
                    };
                    let axis = delta(h as usize / 2);
                    let top = delta(1);
                    let bottom = delta(h as usize - 2);
                    println!(
                        "Same-frame vertical refraction measured by diagonal crossing: top {top:.3} center {axis:.3} bottom {bottom:.3} physical px"
                    );
                    assert!(top > 3. && bottom < -3. && axis.abs() < 0.1);
                    save("calibration-blur", w, h, &flat);
                    save("calibration-bent", w, h, &bent);
                    save("calibration-finished", w, h, pixels);
                });
                let blank = vec![0xfff8f8f8; ((w + 96) * (h + 80)) as usize];
                f.show_frame(&blank);
                glass_layer::inspect_presented(|pixels, _, _| save("uniform-live", w, h, pixels));
                let layout = crate::bar::Layout::new(
                    RECT {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                    dpi as u32,
                );
                let x = (0..w)
                    .find(|&x| layout.action_at(x, h / 2) == Some(crate::bar::Action::Refresh))
                    .unwrap()
                    + 5;
                unsafe {
                    SendMessageW(f.bar, WM_LBUTTONUP, 0, (x | ((h / 2) << 16)) as isize);
                }
                assert!(crate::REFRESH.take());
                crate::RADAR_REFRESH.take();
                fail(f.bar);
                pump(Duration::from_millis(50));
                assert!(!active() && FAULT.get());
                glass_layer::inspect_presented(|pixels, _, lens| {
                    assert!(lens.is_none());
                    save("fault-fallback", w, h, pixels);
                });
                reset(f.bar);
                assert!(!FAULT.get());
                f.open();
                f.show_frame(&initial);
                println!(
                    "Forced fault reverted to legacy per-pixel material. User reset and next frame successful."
                );
            }
            stop(f.bar);
            assert!(!active() && f.pixels().is_empty());
            assert_eq!(focus, unsafe { GetForegroundWindow() });
        });
    }
    SETTINGS.with(|s| s.replace(old));
}

#[derive(Clone, Copy, Debug)]
struct Resources {
    ws: usize,
    private: usize,
    handles: u32,
    gdi: u32,
    user: u32,
    cpu_ms: u64,
}

fn resources() -> Resources {
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};
    unsafe {
        let mut info: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        let process = GetCurrentProcess();
        let mut handles = 0;
        let mut times: [windows_sys::Win32::Foundation::FILETIME; 4] = std::mem::zeroed();
        assert_ne!(GetProcessHandleCount(process, &mut handles), 0);
        assert_ne!(
            GetProcessMemoryInfo(
                process,
                (&raw mut info).cast(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32
            ),
            0
        );
        assert_ne!(
            GetProcessTimes(
                process,
                &mut times[0],
                &mut times[1],
                &mut times[2],
                &mut times[3]
            ),
            0
        );
        let cpu_ms = times[2..]
            .iter()
            .map(|t| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64)
            .sum::<u64>()
            / 10_000;
        Resources {
            ws: info.WorkingSetSize,
            private: info.PrivateUsage,
            handles,
            gdi: GetGuiResources(process, GR_GDIOBJECTS),
            user: GetGuiResources(process, GR_USEROBJECTS),
            cpu_ms,
        }
    }
}

#[test]
#[ignore = "requires interactive Windows graphics. Only an owned synthetic window is sampled"]
fn resource_cycles() {
    use std::io::Write;
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let foreground = unsafe { GetForegroundWindow() };
    let old = SETTINGS.with(|s| s.replace(settings::Settings::preview(glass::THEME)));
    let start = Instant::now();
    let mut stream = std::env::var_os("OWNED_MOTION_EVIDENCE").map(|p| {
        let mut f =
            std::fs::File::create(std::path::PathBuf::from(p).join("resources.csv")).unwrap();
        writeln!(
            f,
            "ms,phase,step,ws,private,handles,gdi,user,cpu_ms,session"
        )
        .unwrap();
        f
    });
    let mut record = |phase: &str, n: usize| {
        let r = resources();
        if let Some(f) = stream.as_mut() {
            writeln!(
                f,
                "{},{},{},{},{},{},{},{},{},{}",
                start.elapsed().as_millis(),
                phase,
                n,
                r.ws,
                r.private,
                r.handles,
                r.gdi,
                r.user,
                r.cpu_ms,
                active()
            )
            .unwrap();
        }
        r
    };
    glass::preview(false, true, || {
        let mut f = Fixture::new(900, 35);
        let base = pattern(996, 115, 0);
        put(f.source, 996, 115, &base);
        println!("cold {:?}", record("cold", 0));
        let mut warm = None;
        let mut peak = Duration::ZERO;
        for n in 0..14 {
            let entered = Instant::now();
            f.open();
            f.show_frame(&base);
            if n > 1 {
                peak = peak.max(entered.elapsed());
            }
            record("opened", n);
            let generation = GENERATION.get();
            message(f.bar, LOST, generation.wrapping_sub(1), 1);
            assert!(
                active(),
                "a queued callback from a previous session must be ignored"
            );
            match n % 4 {
                0 => stop(f.bar),
                1 => unsafe {
                    ShowWindow(f.bar, SW_HIDE);
                    assert!(!active());
                    ShowWindow(f.bar, SW_SHOWNOACTIVATE);
                },
                2 => {
                    sync(f.bar, std::process::id(), None, false);
                    glass_layer::configure(f.bar, glass_layer::Mode::Uniform(100, None));
                    assert!(!active());
                    glass_layer::configure(f.bar, glass_layer::Mode::Alpha(100));
                    redraw(f.bar);
                }
                _ => unsafe {
                    ShowWindow(f.source, SW_SHOWMINNOACTIVE);
                    pump(Duration::from_millis(100));
                    assert!(IsIconic(f.source) != 0);
                    assert!(!active(), "minimize must close the session");
                    ShowWindow(f.source, SW_SHOWNOACTIVATE);
                    f.place(-18000, -18000);
                    put(f.source, 996, 115, &base);
                },
            }
            assert!(!active() && f.pixels().is_empty() && HOOK_SOURCE.get().is_null());
            pump(Duration::from_millis(100));
            let released = record("released", n);
            if n == 3 {
                warm = Some(released);
            }
            if n == 13 {
                println!(
                    "warm after 4 {:?} after 14 {:?}, worst warm start {:?}",
                    warm, released, peak
                );
            }
        }
        f.open();
        let t = Instant::now();
        let initial = record("moving-start", 0);
        let mut durations = Vec::new();
        let mut last = 0;
        for i in 1..=180 {
            let src = pattern(996, 115, i * 8);
            let at = Instant::now();
            f.show_frame(&src);
            durations.push(at.elapsed().as_micros());
            if i % 6 == 0 {
                record("moving", i as usize);
            }
            last = i;
        }
        durations.sort_unstable();
        let done = record("moving-end", last as usize);
        println!(
            "180 moving uploads with readback, compare and present {:?} p50/p95/max {:?}us, test process CPU incl. producer {}ms",
            t.elapsed(),
            [durations[90], durations[171], durations[179]],
            done.cpu_ms - initial.cpu_ms
        );
        for i in 1..=6 {
            pump(Duration::from_millis(500));
            record("static", i);
        }
        println!("static input 3s CPU {}ms", resources().cpu_ms - done.cpu_ms);
        // Exercise a real frame-pool resize, followed by a different logical width.
        f.w = 375;
        f.place(-17900, -17800);
        let resized = pattern(471, 115, 11);
        put(f.source, 471, 115, &resized);
        pump(Duration::from_millis(150));
        f.show_frame(&pattern(471, 115, 42));
        assert!(active());
        println!("Resized source and overlay in place, verified exact 375 x 35 crop");
        unsafe {
            SendMessageW(f.bar, WM_CLOSE, 0, 0);
        }
        assert!(!active() && f.pixels().is_empty() && unsafe { IsWindow(f.bar) } == 0);
        for i in 1..=10 {
            pump(Duration::from_millis(500));
            record("idle", i);
        }
        let end = resources();
        println!("After WM_CLOSE and 5s idle {:?}", end);
        let warm = warm.unwrap();
        assert!(end.gdi <= warm.gdi + 1 && end.user <= warm.user + 1);
        assert!(
            end.handles <= warm.handles + 6,
            "handle count failed to settle"
        );
        assert_eq!(foreground, unsafe { GetForegroundWindow() });
    });
    SETTINGS.with(|s| s.replace(old));
}

#[test]
#[ignore = "read-only identity check on the installed desktop. Never opens a capture session"]
fn codex_identity_without_capture() {
    let desktop = desktop::find().expect("no Codex desktop");
    let host = desktop::window_for(desktop.pid).unwrap();
    assert!(desktop.same_user() && desktop.alive());
    let mut affinity = 0;
    let ok = unsafe { GetWindowDisplayAffinity(host, &mut affinity) };
    println!(
        "Desktop PID={} same SID=true package/executable/session/owner=true foreground={} display-affinity-known={} affinity={} active={}",
        desktop.pid,
        desktop.foreground_window() == Some(host),
        ok != 0,
        affinity,
        active()
    );
    assert!(!active());
    if desktop.foreground_window().is_none() {
        assert!(Source::verified(desktop.pid, host).is_none());
    }
}

#[test]
#[ignore = "requires Windows graphics. Alternate and replace owned off-screen windows only"]
fn alternating_windows() {
    use std::io::Write;
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let foreground = unsafe { GetForegroundWindow() };
    let old = SETTINGS.with(|s| s.replace(settings::Settings::preview(glass::THEME)));
    let mut file = std::env::var_os("OWNED_MOTION_EVIDENCE").map(|p| {
        let mut f = std::fs::File::create(std::path::PathBuf::from(p).join("windows.csv")).unwrap();
        writeln!(f, "step,hwnd,recreated,ws,private,handles,gdi,user,cpu_ms").unwrap();
        f
    });
    glass::preview(false, true, || {
        let mut f = Fixture::new(900, 35);
        let mut other = Fixture::make_source(f.w, f.h);
        let scenes = [pattern(996, 115, 0), pattern(996, 115, 154)];
        let mut reference = [Vec::new(), Vec::new()];
        let mut last = 0;
        let mut results = Vec::new();
        let mut replacements = 0;
        for i in 0..240usize {
            let choice = i % 2;
            f.place(-18000 - (choice as i32) * 1100, -18000);
            assert_ne!(other, f.source);
            let input = &scenes[choice];
            put(f.source, 996, 115, input);
            f.open();
            assert!(IDLE_IDENTITY.with(|v| v.borrow().is_none()));
            assert!(f.pixels().is_empty());
            message(f.bar, FRAME, last, 0);
            message(f.bar, LOST, last, 1);
            assert!(active() && f.pixels().is_empty());
            last = GENERATION.get();
            f.show_frame(input);
            glass_layer::inspect_presented(|pixels, _, lens| {
                assert!(lens.is_some());
                if reference[choice].is_empty() {
                    reference[choice] = pixels.to_vec();
                }
                assert_eq!(pixels, reference[choice], "stale previous-window composite");
                if i < 2 {
                    save(&format!("owned-window-{i}"), f.w, f.h, pixels);
                }
            });
            let handle = f.source as usize;
            let recreate = (20..200).contains(&i) && i % 3 != 2;
            if recreate {
                assert_ne!(unsafe { DestroyWindow(f.source) }, 0);
                pump(Duration::from_millis(140));
                assert!(
                    !active() && !FAULT.get(),
                    "closed window must release its session"
                );
                f.source = Fixture::make_source(f.w, f.h);
                replacements += 1;
            } else {
                sync(f.bar, std::process::id(), Some(other), true);
            }
            assert!(!active() && f.pixels().is_empty() && HOOK_SOURCE.get().is_null());
            assert!(IDLE_IDENTITY.with(|v| v.borrow().is_some()));
            glass_layer::inspect_presented(|pixels, _, lens| {
                assert!(lens.is_none() && pixels != reference[choice]);
                if i == 0 {
                    save("between-windows", f.w, f.h, pixels);
                }
            });
            pump(Duration::from_millis(75));
            let r = resources();
            if let Some(file) = file.as_mut() {
                writeln!(
                    file,
                    "{i},{handle},{recreate},{},{},{},{},{},{}",
                    r.ws, r.private, r.handles, r.gdi, r.user, r.cpu_ms
                )
                .unwrap();
            }
            if i == 3 || i % 20 == 19 {
                println!("Switch {} released {:?}, last HWND {handle}", i + 1, r);
            }
            results.push(r);
            std::mem::swap(&mut f.source, &mut other);
        }
        unsafe {
            DestroyWindow(other);
        }
        let delta = reference[0]
            .iter()
            .zip(&reference[1])
            .filter(|(a, b)| a != b)
            .count();
        println!(
            "Two sources, {} output pixels differ, {} exact frame checks including {} replacements",
            delta,
            results.len(),
            replacements
        );
        assert!(delta > 900 * 35 / 2);
        let warm = results[59];
        let end = results.last().unwrap();
        assert!(
            end.handles <= warm.handles + 6 && end.gdi <= warm.gdi + 1 && end.user <= warm.user + 1
        );
        assert_eq!(foreground, unsafe { GetForegroundWindow() });
    });
    SETTINGS.with(|s| s.replace(old));
}

#[test]
#[ignore = "isolated LOCALAPPDATA must end with owned-glass-settings and have no existing INI"]
fn settings_roundtrip() {
    let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(path.is_absolute() && path.ends_with("owned-glass-settings"));
    assert!(!path.join("CodexUsageOverlayNative/settings.ini").exists());
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let foreground = unsafe { GetForegroundWindow() };
    let mut config = settings::Settings::read();
    config.set("Theme", glass::THEME);
    config.set("TitleBarFontSize", "12");
    config.set("RealtimeGlass", false);
    let old = SETTINGS.with(|s| s.replace(config));
    glass::preview(false, true, || unsafe {
        let f = Fixture::new(900, 35);
        let base = pattern(996, 115, 0);
        put(f.source, 996, 115, &base);
        let actual = crate::hub_panel::open_at(
            f.bar, crate::hub_panel::Tab::Settings, Some(96), None,
        ).unwrap();
        let check = |enabled: bool, theme: &str| {
            assert_eq!(SETTINGS.with(|cfg| cfg.borrow().flag("RealtimeGlass", false)), enabled);
            let saved = settings::Settings::read();
            assert_eq!(saved.flag("RealtimeGlass", false), enabled);
            assert_eq!(saved.string("Theme", ""), theme);
            assert_eq!(saved.string("TitleBarFontSize", ""), "12");
        };
        let click = |theme| {
            crate::hub_panel::click_settings_control(actual, theme);
            pump(Duration::from_millis(50));
        };
        assert!(!SETTINGS.with(|s| s.borrow().flag("RealtimeGlass", false)));
        click(None);
        check(true, glass::THEME);
        f.open();
        f.show_frame(&base);
        click(None);
        check(false, glass::THEME);
        assert!(!active() && f.pixels().is_empty());
        click(None);
        f.open();
        f.show_frame(&base);
        click(Some(5));
        check(true, "LightCard");
        assert!(!active() && f.pixels().is_empty());
        click(Some(8));
        check(true, glass::THEME);
        f.open();
        f.show_frame(&base);
        SendMessageW(actual, WM_CLOSE, 0, 0);
        assert_ne!(IsWindow(actual), 0);
        assert_eq!(IsWindowVisible(actual), 0);
        SendMessageW(f.bar, WM_CLOSE, 0, 0);
        assert!(!active() && f.pixels().is_empty());
        assert_eq!(foreground, GetForegroundWindow());
        println!(
            "Settings WM_LBUTTONUP enable, disable, LightCard and LiquidGlass, persisted readback, original font, control bounds and WM_CLOSE OK"
        );
    });
    SETTINGS.with(|s| s.replace(old));
}

#[test]
#[ignore = "full-size WGC stress with a generated, non-activating window"]
fn full_size_window() {
    let _runtime = Runtime::enter().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let foreground = unsafe { GetForegroundWindow() };
    let old = SETTINGS.with(|s| s.replace(settings::Settings::preview(glass::THEME)));
    glass::preview(false, true, || {
        let f = Fixture::new(900, 35);
        const W: usize = 1683;
        const H: usize = 1238;
        let (left, top) = (583, 6);
        let mut scene = vec![0xff515151; W * H];
        let update = |data: &mut [u32], phase| {
            let expected = pattern(f.w, f.h, phase);
            for (row, src) in data
                .as_chunks_mut::<W>().0.iter_mut()
                .skip(top)
                .zip(expected.as_chunks::<900>().0.iter())
            {
                row[left..left + 900].copy_from_slice(src);
            }
            put(f.source, W as i32, H as i32, data);
            expected
        };
        unsafe {
            assert_ne!(
                SetWindowPos(
                    f.bar,
                    HWND_BOTTOM,
                    -18000 + left as i32,
                    -18000 + top as i32,
                    f.w,
                    f.h,
                    SWP_NOACTIVATE
                ),
                0
            );
        }
        update(&mut scene, 0);
        let before = resources();
        f.open();
        let start = Instant::now();
        let mut durations = Vec::new();
        let mut peak_private = 0;
        let mut last = Vec::new();
        for i in 1..=60 {
            let issued = Instant::now();
            last = update(&mut scene, i * 8);
            while f.pixels() != last && issued.elapsed() < Duration::from_secs(2) {
                pump(Duration::from_millis(5));
            }
            assert!(
                f.pixels() == last,
                "wrong pixels in full-size window sample"
            );
            durations.push(issued.elapsed().as_micros());
            peak_private = peak_private.max(resources().private);
        }
        durations.sort_unstable();
        LIVE.with(|slot| {
            let borrowed = slot.borrow();
            let s = borrowed.as_ref().unwrap();
            let stage = s.stage.as_ref().unwrap();
            assert_eq!((s.size.Width, s.size.Height), (W as i32, H as i32));
            assert_eq!(
                stage.area,
                Crop {
                    x: 583,
                    y: 6,
                    w: 900,
                    h: 35
                }
            );
            assert_eq!(stage.pixels.len(), 31_500);
        });
        let mut previous = Vec::new();
        glass_layer::inspect_presented(|pixels, _, _| previous = pixels.to_vec());
        println!(
            "1683x1238. 60 moving frames, ROI 900x35 at (583,6), 126000 CPU bytes. Elapsed {:?} p50/p95/max {:?}us. Peak private {}. Before {:?}, active {:?}",
            start.elapsed(),
            [durations[30], durations[57], durations[59]],
            peak_private,
            before,
            resources()
        );
        for i in 0..12 {
            scene[100 * W..].fill(if i % 2 == 0 { 0xffdf713f } else { 0xff10e8ce });
            put(f.source, W as i32, H as i32, &scene);
            pump(Duration::from_millis(80));
            assert!(f.pixels() == last);
            glass_layer::inspect_presented(|pixels, _, _| assert!(pixels == previous));
        }
        println!("12 full-window changes outside the ROI gave identical output");
        let lost = Instant::now();
        // Directly exercise the callback without activating anything.
        unsafe {
            on_focus(null_mut(), EVENT_SYSTEM_FOREGROUND, f.bar, 0, 0, 0, 0);
        }
        while active() && lost.elapsed() < Duration::from_millis(500) {
            pump(Duration::from_millis(1));
        }
        assert!(!active() && f.pixels().is_empty());
        glass_layer::inspect_presented(|_, _, lens| assert!(lens.is_none()));
        println!(
            "Synthetic foreground-loss event to cleared overlay and released session {:?}",
            lost.elapsed()
        );
        pump(Duration::from_secs(3));
        println!("After release (producer is still alive) {:?}", resources());
        assert_eq!(foreground, unsafe { GetForegroundWindow() });
    });
    SETTINGS.with(|s| s.replace(old));
}
