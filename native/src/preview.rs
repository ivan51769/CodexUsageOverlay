use super::*;
use std::{ffi::OsString, fs::OpenOptions, io::Write};

pub fn render(path: OsString, dpi: u32) -> io::Result<()> {
    let width = (720 * dpi / 96) as i32;
    let height = (28 * dpi / 96) as i32;
    let window = fixture_window(width, height)?;
    if dpi == 120 {
        let now = chrono::DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
        let mut fixture = usage::preview_usage();
        fixture.credit_expiry = Some((now.timestamp() + 17 * 3600) as u64);
        fixture.tokens = Some(65_050_000_000);
        let usage = bar::format_usage(&fixture, now);
        let caption = bar::caption(&usage, Some("今日已重置"), None, false);
        unsafe { SetWindowTextW(window, wide(&caption).as_ptr()) };
    }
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
    if ![96, 120, 192].contains(&dpi)
        || !(300..=960).contains(&logical_width)
        || !["LightCard", "DarkCard"].contains(&theme)
    {
        return Err(io::Error::other("无效的额度预览选项"));
    }
    let width = logical_width * dpi as i32 / 96;
    let height = 28 * dpi as i32 / 96;
    let now = chrono::DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
    let mut sample = usage::preview_usage();
    let caption = match mode {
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
    };
    let window = fixture_window(width, height)?;
    unsafe {
        SetWindowTextW(window, wide(caption).as_ptr());
    }
    let prior = SETTINGS.with(|slot| slot.replace(settings::Settings::preview(theme)));
    let result = bitmap(path, width, height, |dc| render_client(window, dc, dpi));
    SETTINGS.with(|slot| slot.replace(prior));
    unsafe {
        DestroyWindow(window);
    }
    result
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

pub fn render_updater(path: OsString, dpi: i32) -> io::Result<()> {
    let owner = create_window()?;
    let Some(window) = updater_panel::open_at(owner, Some(dpi)) else {
        unsafe {
            DestroyWindow(owner);
        }
        return Err(io::Error::other("无法创建更新器预览窗口"));
    };
    let result = bitmap(path, 520 * dpi / 96, 470 * dpi / 96, |dc| unsafe {
        SendMessageW(
            window,
            WM_PRINT,
            dc as usize,
            (PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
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
