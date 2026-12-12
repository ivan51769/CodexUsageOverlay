use super::*;
use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

struct Fixture(Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(role: &str, root: &std::path::Path) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--exact", "lifecycle_tests::fixture_process", "--nocapture"])
        .env("OVERLAY_TEST_ROLE", role)
        .env("OVERLAY_TEST_ROOT", root)
        .stdout(Stdio::null());
    command
}

fn wait_for<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "Windows fixture did not reach expected state"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

fn windows(pid: u32, class: &str) -> Vec<HWND> {
    struct Query<'a> {
        pid: u32,
        class: &'a str,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn collect(window: HWND, context: LPARAM) -> BOOL {
        let query = unsafe { &mut *(context as *mut Query<'_>) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
        }
        if pid == query.pid {
            let mut name = [0u16; 64];
            let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), 64) };
            if length > 0 && String::from_utf16_lossy(&name[..length as usize]) == query.class {
                query.found.push(window);
            }
        }
        1
    }
    let mut query = Query {
        pid,
        class,
        found: vec![],
    };
    unsafe {
        EnumWindows(Some(collect), (&raw mut query) as LPARAM);
    }
    query.found
}

fn show_host_windows(root: PathBuf) {
    let class = wide("Chrome_WidgetWin_1");
    unsafe {
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let controls = [(30, "A"), (180, "B")].map(|(x, name)| {
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.as_ptr(),
                wide(format!("Overlay test {name}")).as_ptr(),
                WS_OVERLAPPEDWINDOW,
                x,
                110,
                860,
                270,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            assert!(!window.is_null());
            ShowWindow(window, SW_SHOWNOACTIVATE);
            window
        });
        fs::write(
            root.join("windows"),
            format!("{} {}", controls[0] as usize, controls[1] as usize),
        )
        .unwrap();
        while !root.join("quit").exists() {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(15));
        }
        for window in controls {
            DestroyWindow(window);
        }
    }
}

fn fixture_usage() -> Result<usage::Usage, &'static str> {
    let root = PathBuf::from(env::var_os("OVERLAY_TEST_ROOT").unwrap());
    let (child, _job) = usage::spawn_managed(&mut command("idle", &root))?;
    fs::write(root.join("worker"), child.id().to_string()).unwrap();
    thread::sleep(Duration::from_secs(25));
    Err("fixture timed out")
}

fn fixture_recovery() -> Result<usage::Usage, &'static str> {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
        panic!("simulated refresh failure");
    }
    Ok(usage::preview_usage())
}

#[test]
fn fixture_process() {
    let Ok(role) = env::var("OVERLAY_TEST_ROLE") else {
        return;
    };
    let root = PathBuf::from(env::var_os("OVERLAY_TEST_ROOT").unwrap());
    match role.as_str() {
        "host" => show_host_windows(root),
        "idle" => thread::sleep(Duration::from_secs(30)),
        "overlay" | "recovery" => {
            let pid = env::var("OVERLAY_TEST_PID").unwrap().parse().unwrap();
            let mutex = format!(
                "Local\\CodexOverlayFixture-{}",
                root.parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
            );
            let selected = || {
                fs::read_to_string(root.join("selected"))
                    .ok()?
                    .parse::<usize>()
                    .ok()
                    .map(|hwnd| hwnd as HWND)
            };
            let started = Instant::now();
            let refreshed = std::cell::Cell::new(false);
            run_with(
                &mutex,
                || desktop::Desktop::fixture(pid),
                |desktop| {
                    if role == "recovery"
                        && started.elapsed() >= Duration::from_secs(3)
                        && !refreshed.replace(true)
                    {
                        REFRESH.set(true);
                    }
                    selected().and_then(|window| desktop.visible_window(window))
                },
                if role == "recovery" {
                    fixture_recovery
                } else {
                    fixture_usage
                },
                0,
                "fixture",
            )
            .unwrap();
        }
        _ => panic!("unexpected fixture role"),
    }
}

#[test]
fn refresh_recovers_after_the_usage_worker_panics() {
    let root = env::temp_dir().join(format!("codex-recover-{}", std::process::id()));
    let session = root.join("host");
    fs::create_dir_all(&session).unwrap();
    let mut host = Fixture(command("host", &session).spawn().unwrap());
    let hwnd = wait_for(|| {
        fs::read_to_string(session.join("windows"))
            .ok()?
            .split_whitespace()
            .next()?
            .parse::<usize>()
            .ok()
    });
    fs::write(session.join("selected"), hwnd.to_string()).unwrap();
    let mut launch = command("recovery", &session);
    launch.env("OVERLAY_TEST_PID", host.0.id().to_string());
    let mut assistant = Fixture(launch.spawn().unwrap());
    let window = wait_for(|| {
        windows(assistant.0.id(), "CodexUsageOverlayNative")
            .into_iter()
            .next()
    });
    let label = || {
        let mut data = [0u16; 512];
        let len = unsafe { GetWindowTextW(window, data.as_mut_ptr(), data.len() as i32) };
        String::from_utf16_lossy(&data[..len.max(0) as usize])
    };
    wait_for(|| label().contains("用量读取中断").then_some(()));
    wait_for(|| label().contains("PRO 200").then_some(()));
    fs::write(session.join("quit"), b"").unwrap();
    assert!(wait_for(|| host.0.try_wait().unwrap()).success());
    assert!(wait_for(|| assistant.0.try_wait().unwrap()).success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn desktop_lifecycle_releases_overlay_and_work_on_exit_and_reopen() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!("codex-overlay-test-{}-{stamp}", std::process::id()));
    for abrupt in [false, true] {
        let scenario = root.join(if abrupt { "abrupt" } else { "normal" });
        fs::create_dir_all(&scenario).unwrap();
        let mut host = Fixture(command("host", &scenario).spawn().unwrap());
        let handles = wait_for(|| {
            let text = fs::read_to_string(scenario.join("windows")).ok()?;
            let pair: Vec<usize> = text
                .split_whitespace()
                .filter_map(|v| v.parse().ok())
                .collect();
            (pair.len() == 2).then_some(pair)
        });
        // The same class in an unpackaged process must fail normal discovery.
        assert!(desktop::find().is_none_or(|real| real.pid != host.0.id()));
        let mut run = command("overlay", &scenario);
        run.env("OVERLAY_TEST_PID", host.0.id().to_string());
        fs::write(scenario.join("selected"), handles[0].to_string()).unwrap();
        let mut overlay = Fixture(run.spawn().unwrap());
        let window = wait_for(|| {
            windows(overlay.0.id(), "CodexUsageOverlayNative")
                .into_iter()
                .find(|&w| unsafe { IsWindowVisible(w) } != 0)
        });
        let worker = wait_for(|| {
            fs::read_to_string(scenario.join("worker"))
                .ok()?
                .parse()
                .ok()
        });
        let work =
            OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, worker) }).unwrap();
        assert_eq!(unsafe { WaitForSingleObject(work.0, 0) }, WAIT_TIMEOUT);
        let mut duplicate = Fixture(run.spawn().unwrap());
        assert!(wait_for(|| duplicate.0.try_wait().unwrap()).success());
        let mut first: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(window, &mut first);
        }
        fs::write(scenario.join("selected"), handles[1].to_string()).unwrap();
        wait_for(|| unsafe {
            let mut next: RECT = std::mem::zeroed();
            GetWindowRect(window, &mut next);
            (next.left != first.left).then_some(())
        });
        unsafe {
            ShowWindowAsync(handles[1] as HWND, SW_SHOWMINNOACTIVE);
        }
        wait_for(|| (unsafe { IsWindowVisible(window) } == 0).then_some(()));
        assert!(overlay.0.try_wait().unwrap().is_none());
        unsafe {
            ShowWindowAsync(handles[1] as HWND, SW_RESTORE);
        }
        wait_for(|| (unsafe { IsWindowVisible(window) } != 0).then_some(()));
        if abrupt {
            host.0.kill().unwrap();
        } else {
            fs::write(scenario.join("quit"), b"").unwrap();
        }
        assert_eq!(wait_for(|| host.0.try_wait().unwrap()).success(), !abrupt);
        assert!(wait_for(|| overlay.0.try_wait().unwrap()).success());
        assert_eq!(unsafe { WaitForSingleObject(work.0, 3000) }, WAIT_OBJECT_0);
        assert!(windows(overlay.0.id(), "CodexUsageOverlayNative").is_empty());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_launcher_job_can_remove_its_assistant_while_the_host_is_alive() {
    let root = env::temp_dir().join(format!("codex-launch-job-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let host = Fixture(command("host", &root).spawn().unwrap());
    wait_for(|| root.join("windows").exists().then_some(()));
    fs::write(root.join("selected"), b"").unwrap();
    let mut launch = command("overlay", &root);
    launch.env("OVERLAY_TEST_PID", host.0.id().to_string());
    let (assistant, launcher_job) = usage::spawn_managed(&mut launch).unwrap();
    let mut assistant = Fixture(assistant);
    wait_for(|| (!windows(assistant.0.id(), "CodexUsageOverlayNative").is_empty()).then_some(()));
    drop(launcher_job);
    wait_for(|| assistant.0.try_wait().unwrap());
    assert!(desktop::Desktop::fixture(host.0.id()).unwrap().alive());
    fs::write(root.join("quit"), b"").unwrap();
    wait_for(|| {
        desktop::Desktop::fixture(host.0.id())
            .is_none()
            .then_some(())
    });
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_manual_assistant_close_releases_workers_and_allows_reattachment() {
    let root = env::temp_dir().join(format!("codex-manual-close-{}", std::process::id()));
    let session = root.join("host");
    fs::create_dir_all(&session).unwrap();
    let mut host = Fixture(command("host", &session).spawn().unwrap());
    wait_for(|| session.join("windows").exists().then_some(()));
    let mut launch = command("overlay", &session);
    launch.env("OVERLAY_TEST_PID", host.0.id().to_string());
    let mut assistant = Fixture(launch.spawn().unwrap());
    let window = wait_for(|| {
        windows(assistant.0.id(), "CodexUsageOverlayNative")
            .into_iter()
            .next()
    });
    let worker = wait_for(|| {
        fs::read_to_string(session.join("worker"))
            .ok()?
            .parse()
            .ok()
    });
    let worker = OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, worker) }).unwrap();
    assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
    assert!(wait_for(|| assistant.0.try_wait().unwrap()).success());
    assert_eq!(
        unsafe { WaitForSingleObject(worker.0, 3000) },
        WAIT_OBJECT_0
    );
    assert!(desktop::Desktop::fixture(host.0.id()).unwrap().alive());
    let mut replacement = Fixture(launch.spawn().unwrap());
    wait_for(|| {
        windows(replacement.0.id(), "CodexUsageOverlayNative")
            .into_iter()
            .next()
    });
    fs::write(session.join("quit"), b"").unwrap();
    assert!(wait_for(|| host.0.try_wait().unwrap()).success());
    assert!(wait_for(|| replacement.0.try_wait().unwrap()).success());
    fs::remove_dir_all(root).unwrap();
}
