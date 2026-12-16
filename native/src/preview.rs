use super::*;
use std::{ffi::OsString, fs::OpenOptions, io::Write};

pub fn render(path: OsString, dpi: u32) -> io::Result<()> {
    let width = (720 * dpi / 96) as i32;
    let height = (28 * dpi / 96) as i32;
    let window = fixture_window(width, height)?;
    let caption = real_caption();
    unsafe { SetWindowTextW(window, wide(caption).as_ptr()) };
    let result = bitmap(path, width, height, |dc| render_client(window, dc, dpi));
    unsafe {
        DestroyWindow(window);
    }
    result
}

pub fn render_quota(
    path: OsString,
    dpi: u32,
    logical_width: i32,
    mode: &str,
    theme: &str,
) -> io::Result<()> {
    if ![96, 120, 144, 192].contains(&dpi)
        || !(300..=960).contains(&logical_width)
        || ![
            "LightCard",
            "DarkCard",
            "LiquidGlassLight",
            "LiquidGlassDark",
            "LiquidGlassFallback",
            "LiquidGlassAlphaLight",
            "LiquidGlassAlphaDark",
        ]
        .contains(&theme)
    {
        return Err(io::Error::other("无效的额度预览选项"));
    }
    let width = logical_width * dpi as i32 / 96;
    let height = 28 * dpi as i32 / 96;
    let caption = quota_caption(mode)?;
    let window = fixture_window(width, height)?;
    unsafe {
        SetWindowTextW(window, wide(caption).as_ptr());
    }
    let is_glass = theme.starts_with(glass::THEME);
    let theme_setting = if is_glass { glass::THEME } else { theme };
    let prior = SETTINGS.with(|slot| slot.replace(settings::Settings::preview(theme_setting)));
    let alpha = theme.starts_with("LiquidGlassAlpha");
    let draw = || {
        if alpha {
            let mut buffer =
                glass_layer::Buffer::new(width, height).ok_or_else(io::Error::last_os_error)?;
            let mut text = [0u16; 512];
            let len = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
            buffer.paint(
                dpi,
                &text[..len.max(0) as usize],
                None,
                glass::current().unwrap(),
                100,
            );
            buffer.write_bitmap(path)
        } else {
            bitmap(path, width, height, |dc| render_client(window, dc, dpi))
        }
    };
    let result = if is_glass {
        glass::preview(
            theme.ends_with("Dark"),
            theme != "LiquidGlassFallback",
            draw,
        )
    } else {
        draw()
    };
    SETTINGS.with(|slot| slot.replace(prior));
    unsafe {
        DestroyWindow(window);
    }
    result
}

pub fn quota_caption(mode: &str) -> io::Result<String> {
    let now = chrono::DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
    let mut sample = usage::preview_usage();
    Ok(match mode {
        "missing" => "正在读取 Codex 用量…".to_owned(),
        "low" | "long" => {
            sample.plan = "plus".into();
            sample.five_hours = Some(usage::Window {
                remaining: 8.0,
                resets_at: Some(now.timestamp() as u64 + 3600),
            });
            if mode == "long" {
                sample.tokens = Some(u64::MAX);
                sample.credits = Some(u64::MAX);
            }
            bar::caption(
                &bar::format_usage(&sample, now),
                Some("今日已重置"),
                None,
                false,
            )
        }
        "normal" => preview_caption(),
        _ => return Err(io::Error::other("无效的额度预览数据")),
    })
}

pub fn fixture_window(width: i32, height: i32) -> io::Result<HWND> {
    let window = create_window()?;
    unsafe {
        let placed = SetWindowPos(
            window,
            null_mut(),
            -32000,
            -32000,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        if placed == 0 || SetWindowTextW(window, wide(preview_caption()).as_ptr()) == 0 {
            let error = io::Error::last_os_error();
            DestroyWindow(window);
            return Err(error);
        }
    }
    Ok(window)
}

pub fn preview_caption() -> String {
    let now = chrono::DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
    let usage = bar::format_usage(&usage::preview_usage(), now);
    let radar = radar::sample(now.with_timezone(&chrono::Utc));
    bar::caption(
        &usage,
        radar.as_ref().map(|signal| signal.label.as_str()),
        None,
        false,
    )
}

fn real_caption() -> String {
    match usage::read() {
        Ok(data) => bar::format_usage(&data, chrono::Utc::now().with_timezone(&glass_ui::cst_offset())),
        Err(reason) => format!("用量暂不可用 · {reason}"),
    }
}

pub fn render_bar_style(
    path: OsString,
    dpi: u32,
    style: &str,
    dark: bool,
    liquid_glass: bool,
) -> io::Result<()> {
    if !(96..=768).contains(&dpi) { return Err(io::Error::other("无效的主条 DPI")); }
    let width = (720 * dpi / 96) as i32;
    let height = (28 * dpi / 96) as i32;
    let caption = real_caption();
    let encoded = wide(&caption);
    let text = &encoded[..encoded.len() - 1];
    let mut pixels = vec![0u32; (width * height) as usize];
    let backdrop = liquid_glass.then(|| {
        let mut bg = vec![0u32; (width * height) as usize];
        for y in 0..height {
            let v = y as f32 / height.max(1) as f32;
            for x in 0..width {
                let u = x as f32 / width.max(1) as f32;
                let wave = ((u * 14.0 + v * 4.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
                let (r, g, b) = if dark {
                    (
                        (18.0 + 26.0 * wave + 18.0 * u) as u32,
                        (30.0 + 46.0 * wave + 24.0 * (1.0 - u)) as u32,
                        (54.0 + 64.0 * wave + 32.0 * u) as u32,
                    )
                } else {
                    (
                        (196.0 + 36.0 * wave + 14.0 * u) as u32,
                        (214.0 + 28.0 * wave + 12.0 * (1.0 - u)) as u32,
                        (236.0 + 18.0 * wave + 10.0 * u) as u32,
                    )
                };
                bg[(y * width + x) as usize] = 0xff00_0000 | (r.min(255) << 16) | (g.min(255) << 8) | b.min(255);
            }
        }
        bg
    });
    bar::paint_rainbow_glass_bar(
        &mut pixels,
        width,
        height,
        dpi,
        text,
        None,
        dark,
        100,
        style,
        true,
        liquid_glass,
        backdrop.as_deref(),
    );
    // 直接输出真实 32bpp 预乘 ARGB（胶囊外侧 alpha=0 完全透明，零白框包裹）
    let bytes = (pixels.len() * 4) as u32;
    let mut out = OpenOptions::new().create(true).truncate(true).write(true).open(path)?;
    out.write_all(b"BM")?;
    for value in [54 + bytes, 0, 54, 40] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(&width.to_le_bytes())?;
    out.write_all(&(-height).to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?;
    out.write_all(&32u16.to_le_bytes())?;
    for value in [0, bytes, 0, 0, 0, 0] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(unsafe {
        std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), bytes as usize)
    })
}

pub fn render_hub(
    path: OsString,
    tab: hub_panel::Tab,
    dpi: i32,
    force_dark: Option<bool>,
) -> io::Result<()> {
    if !(96..=768).contains(&dpi) { return Err(io::Error::other("无效的面板 DPI")); }
    let owner = create_window()?;
    let Some(window) = hub_panel::open_at(owner, tab, Some(dpi), force_dark) else {
        unsafe {
            DestroyWindow(owner);
        }
        return Err(io::Error::other("无法创建三合一控制中心预览窗口"));
    };
    let snapshot = hub_panel::render_bgra_snapshot(window);
    unsafe {
        DestroyWindow(window);
        DestroyWindow(owner);
    }
    let Some((width, height, pixels)) = snapshot else {
        return Err(io::Error::other("无法捕获三合一控制中心圆角像素"));
    };
    // 输出带真实 32bpp 透明 Alpha 通道的 DIB（四角 alpha=0，叠放任意深色背景零白边零直角）
    let bytes = (pixels.len() * 4) as u32;
    let mut out = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)?;
    out.write_all(b"BM")?;
    for value in [54 + bytes, 0, 54, 40] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(&width.to_le_bytes())?;
    out.write_all(&(-height).to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?;
    out.write_all(&32u16.to_le_bytes())?;
    for value in [0, bytes, 0, 0, 0, 0] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(unsafe {
        std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), bytes as usize)
    })
}

pub fn render_updater(path: OsString, dpi: i32) -> io::Result<()> {
    let owner = create_window()?;
    let Some(window) = updater_panel::open_at(owner, Some(dpi)) else {
        unsafe {
            DestroyWindow(owner);
        }
        return Err(io::Error::other("无法创建更新器预览窗口"));
    };
    let result = bitmap(path, 720 * dpi / 96, 590 * dpi / 96, |dc| unsafe {
        SendMessageW(
            window,
            WM_PRINTCLIENT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
    });
    unsafe {
        DestroyWindow(window);
        DestroyWindow(owner);
    }
    result
}

pub fn render_settings(path: OsString, dpi: i32) -> io::Result<()> {
    let owner = create_window()?;
    let Some(window) = settings_panel::open_at(owner, Some(dpi)) else {
        unsafe {
            DestroyWindow(owner);
        }
        return Err(io::Error::other("无法创建设置预览窗口"));
    };
    let result = bitmap(path, 520 * dpi / 96, 516 * dpi / 96, |dc| unsafe {
        SendMessageW(
            window,
            WM_PRINTCLIENT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
    });
    unsafe {
        DestroyWindow(window);
        DestroyWindow(owner);
    }
    result
}

pub fn render_details(path: OsString) -> io::Result<()> {
    let owner = create_window()?;
    let bounds = RECT {
        left: -32000,
        right: -31640,
        top: -32000,
        bottom: -31775,
    };
    let content = context::Summary::preview().details();
    let Some(window) = panels::detail_at(owner, &content, bounds, 96, false) else {
        unsafe {
            DestroyWindow(owner);
        }
        return Err(io::Error::other("无法创建详情预览窗口"));
    };
    let result = bitmap(path, 360, 225, |dc| unsafe {
        SendMessageW(
            window,
            WM_PRINT,
            dc as usize,
            (PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
        );
    });
    unsafe {
        DestroyWindow(owner);
    }
    result
}

pub(crate) fn bitmap(
    path: OsString,
    width: i32,
    height: i32,
    draw: impl FnOnce(HDC),
) -> io::Result<()> {
    let bytes = (width * height * 4) as usize;
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut pixels = null_mut();
    let dc = unsafe { CreateCompatibleDC(null_mut()) };
    if dc.is_null() {
        return Err(io::Error::last_os_error());
    }
    let bitmap = unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0) };
    if bitmap.is_null() {
        unsafe {
            DeleteDC(dc);
        }
        return Err(io::Error::last_os_error());
    }
    let original = unsafe { SelectObject(dc, bitmap) };
    draw(dc);
    unsafe {
        GdiFlush();
    }
    let result = (|| {
        let mut output = OpenOptions::new().create_new(true).write(true).open(path)?;
        output.write_all(b"BM")?;
        output.write_all(&(54 + bytes as u32).to_le_bytes())?;
        output.write_all(&0u32.to_le_bytes())?;
        output.write_all(&54u32.to_le_bytes())?;
        output.write_all(unsafe {
            std::slice::from_raw_parts((&raw const info.bmiHeader).cast::<u8>(), 40)
        })?;
        output.write_all(unsafe { std::slice::from_raw_parts(pixels.cast::<u8>(), bytes) })
    })();
    unsafe {
        SelectObject(dc, original);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
    result
}
