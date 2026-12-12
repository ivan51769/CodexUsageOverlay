use super::*;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

#[test]
fn local_soak() {
    let Some(output) = std::env::var_os("CODEX_SOAK_DIR") else {
        return;
    };
    let output = PathBuf::from(output);
    let seconds: u64 = std::env::var("CODEX_SOAK_SECONDS")
        .unwrap_or_else(|_| "1800".into())
        .parse()
        .unwrap();
    let start = Instant::now();
    let mut notes = fs::File::create(output.join("cycles.csv")).unwrap();
    writeln!(notes, "elapsed,phase,event,child").unwrap();
    let record = |notes: &mut fs::File, phase, event, child| {
        writeln!(
            notes,
            "{},{phase},{event},{child}",
            start.elapsed().as_secs()
        )
        .unwrap();
        notes.flush().unwrap();
    };
    let owner = preview::fixture_window(900, 35).unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
    fs::write(output.join("pid.txt"), std::process::id().to_string()).unwrap();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 900;
        info.bmiHeader.biHeight = 225;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        assert!(!bitmap.is_null());
        let original = SelectObject(dc, bitmap);
        keep_offscreen(owner);
        let mut cycle = 0;
        while start.elapsed() < Duration::from_secs(seconds) {
            let at = start.elapsed().as_secs();
            let phase = if at < seconds / 15 {
                "warm"
            } else if at >= seconds * 5 / 6 {
                "idle"
            } else {
                "active"
            };
            if phase == "idle" {
                ShowWindow(owner, SW_HIDE);
                record(&mut notes, phase, "idle", 0);
            } else {
                cycle += 1;
                let mut usage = usage::preview_usage();
                usage.plan = "plus".into();
                usage.five_hours = Some(usage::Window {
                    remaining: if cycle % 4 == 0 { 8.0 } else { 73.0 },
                    resets_at: Some(now.timestamp() as u64 + 3600),
                });
                let label = bar::format_usage(&usage, now);
                let stale = cycle % 9 == 0;
                let title = bar::caption(&label, Some("今日已重置"), None, stale);
                SetWindowTextW(owner, wide(&title).as_ptr());
                activate(owner, bar::Action::Refresh);
                assert!(REFRESH.take());
                assert!(RADAR_REFRESH.take());
                ShowWindow(owner, SW_SHOWNOACTIVATE);
                render_client(owner, dc, 120);
                if cycle % 2 == 0 {
                    let box_rect = RECT {
                        left: -32000,
                        top: -32000,
                        right: -31640,
                        bottom: -31775,
                    };
                    let detail = panels::detail_at(
                        owner,
                        &context::Summary::preview().details(),
                        box_rect,
                        96,
                        false,
                    )
                    .unwrap();
                    SendMessageW(
                        detail,
                        WM_PRINT,
                        dc as usize,
                        (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
                    );
                    DestroyWindow(detail);
                }
                if cycle % 4 == 0 {
                    let mut child = Command::new(std::env::current_exe().unwrap());
                    child
                        .args(["--exact", "lifecycle_tests::fixture_process"])
                        .env("OVERLAY_TEST_ROLE", "idle")
                        .env("OVERLAY_TEST_ROOT", &output)
                        .stdout(Stdio::null());
                    let (mut process, job) = usage::spawn_managed(&mut child).unwrap();
                    let handle =
                        OwnedHandle::new(OpenProcess(PROCESS_SYNCHRONIZE, 0, process.id()))
                            .unwrap();
                    record(&mut notes, phase, "worker-start", process.id());
                    thread::sleep(Duration::from_millis(1100));
                    drop(job);
                    assert_eq!(WaitForSingleObject(handle.0, 3000), WAIT_OBJECT_0);
                    let _ = process.wait();
                    record(&mut notes, phase, "worker-released", process.id());
                }
                ShowWindow(owner, SW_HIDE);
                record(
                    &mut notes,
                    phase,
                    if stale { "error-stale" } else { "fresh" },
                    0,
                );
            }
            thread::sleep(Duration::from_secs(5));
        }
        SelectObject(dc, original);
        DeleteObject(bitmap);
        DeleteDC(dc);
        DestroyWindow(owner);
    }
    record(&mut notes, "done", "released", 0);
}

fn keep_offscreen(owner: HWND) {
    unsafe {
        SetWindowPos(
            owner,
            null_mut(),
            -32000,
            -32000,
            900,
            35,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}
