#![cfg_attr(not(test), windows_subsystem = "windows")]

mod analytics;
mod bar;
mod context;
mod desktop;
mod http;
mod lifecycle;
#[cfg(test)]
mod lifecycle_tests;
mod msix;
mod notice;
mod panels;
mod preview;
mod products;
mod radar;
mod ranges;
mod self_update;
mod settings;
#[cfg(test)]
mod soak_tests;
mod store;
mod surface;
mod switch_plan;
mod task;
mod timing;
mod update;
mod updater_panel;
mod usage;

use std::cell::RefCell;
use std::{
    ffi::OsStr,
    io,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    UI::{HiDpi::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

thread_local! {
    static SETTINGS: RefCell<settings::Settings> = RefCell::new(settings::Settings::read());
    static REFRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RADAR_REFRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ANALYSIS: RefCell<Option<AnalysisRequest>> = const { RefCell::new(None) };
    static QUIT_REASON: std::cell::Cell<&'static str> = const { std::cell::Cell::new("message-quit") };
}

struct AnalysisRequest {
    form: HWND,
    text: HWND,
    result: Option<mpsc::Receiver<Result<String, &'static str>>>,
}

struct OwnedHandle(HANDLE);

struct MutexLease(OwnedHandle);

impl Drop for MutexLease {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.0);
        }
    }
}

impl OwnedHandle {
    fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn main() {
    let mut event_host = None;
    let mut origin = "standalone";
    if std::env::args().nth(1).as_deref() == Some("--scheduled-host") {
        match scheduled_argument(std::env::args().nth(2).as_deref()) {
            Ok((pid, source)) => {
                event_host = pid;
                origin = source;
            }
            Err(()) => std::process::exit(2),
        }
    }
    if let Some(path) = std::env::args_os().nth(2) {
        match std::env::args().nth(1).as_deref() {
            Some(mode @ ("--render-updater" | "--render-updater-125" | "--render-updater-200")) => {
                let dpi = match mode {
                    "--render-updater-125" => 120,
                    "--render-updater-200" => 192,
                    _ => 96,
                };
                if preview::render_updater(path, dpi).is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--prepare-switch") => {
                let result = switch_plan::prepare(std::path::Path::new(&path));
                if let Err(error) = result {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return;
            }
            Some(mode @ ("--activate-native" | "--rollback-native")) => {
                let result = if mode == "--activate-native" {
                    switch_plan::activate()
                } else {
                    switch_plan::rollback()
                };
                let status = result
                    .as_ref()
                    .map_or_else(|error| error.to_string(), |value| value.to_owned());
                std::fs::write(path, status).expect("write switch result");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--surface-worker") => {
                let hwnd = path.to_str().and_then(|value| value.parse().ok());
                if hwnd.is_none_or(|hwnd| surface::worker(hwnd).is_err()) {
                    std::process::exit(1);
                }
                return;
            }
            Some("--self-update-identity") => {
                if std::fs::write(path, self_update::IDENTITY.trim_end_matches('\0')).is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--render-context-preview") => {
                if preview::render_details(path).is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--apply-self-update") => {
                let pid = std::env::args().nth(3).and_then(|pid| pid.parse().ok());
                if pid
                    .is_none_or(|pid| self_update::apply(std::path::Path::new(&path), pid).is_err())
                {
                    std::process::exit(1);
                }
                return;
            }
            Some("--probe-surface") => {
                let surface = desktop::find()
                    .and_then(|host| desktop::window_for(host.pid))
                    .and_then(|window| surface::read(window as usize));
                let summary = surface.as_ref().map_or_else(
                    || "UIA 安全探测未返回".to_owned(),
                    |surface| {
                        format!(
                            "composer={} sidebar_rows={} active_title={}",
                            surface.composer.is_some(),
                            surface.rows.len(),
                            surface.active_title.is_some()
                        )
                    },
                );
                std::fs::write(path, summary).expect("write surface probe");
                if surface.is_none() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--check-updates" | "--download-updates") => {
                let selection = update::parse_selection(
                    &std::env::args()
                        .nth(3)
                        .unwrap_or_else(|| "0,1,2,3".to_owned()),
                );
                let download = std::env::args().nth(1).as_deref() == Some("--download-updates");
                let destination = if download {
                    std::env::args_os().nth(4).map(std::path::PathBuf::from)
                } else {
                    None
                };
                let results = if download && destination.is_none() {
                    vec![Err("请输入现有下载目录".to_owned())]
                } else {
                    selection.map_or_else(
                        |error| vec![Err(error.to_string())],
                        |selection| update::batch(&selection, destination.as_deref()),
                    )
                };
                let failed = results.iter().any(Result::is_err);
                let report = results
                    .into_iter()
                    .map(|result| {
                        result
                            .map(|item| item.text)
                            .unwrap_or_else(|error| format!("失败 · {error}"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                std::fs::write(path, report).expect("write update report");
                if failed {
                    std::process::exit(1);
                }
                return;
            }
            Some("--check-self-update") => {
                let report = self_update::check();
                let failed = report.is_err();
                std::fs::write(path, report.unwrap_or_else(|error| error.to_string()))
                    .expect("write self update report");
                if failed {
                    std::process::exit(1);
                }
                return;
            }
            Some("--deploy-msix" | "--deploy-msix-deferred") => {
                let output = std::env::args_os().nth(3).expect("deployment result path");
                let deferred = std::env::args().nth(1).as_deref() == Some("--deploy-msix-deferred");
                let result = msix::deploy(std::path::Path::new(&path), deferred);
                let failed = result.is_err();
                std::fs::write(
                    output,
                    result.map_or_else(|error| error.to_string(), |result| result.to_string()),
                )
                .expect("write deployment result");
                if failed {
                    std::process::exit(1);
                }
                return;
            }
            Some("--probe-daily-tokens") => {
                let result = usage::daily_tokens();
                std::fs::write(path, result.as_deref().unwrap_or_else(|error| error))
                    .expect("write daily tokens probe");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--probe-analytics") => {
                let days = std::env::args()
                    .nth(3)
                    .and_then(|days| days.parse().ok())
                    .unwrap_or(30);
                let result = analytics::native(days);
                std::fs::write(path, result.as_deref().unwrap_or_else(|error| error))
                    .expect("write analytics");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--event-pid") => {
                origin = "direct-pid";
                event_host = path.to_str().and_then(|value| value.parse::<u32>().ok());
                if event_host.is_none() {
                    std::process::exit(2);
                }
            }
            Some("--scheduled-host") => {}
            Some("--enable-integration" | "--disable-integration") => {
                let enable = std::env::args().nth(1).as_deref() == Some("--enable-integration");
                let result = task::integrate(enable);
                let status = result
                    .as_ref()
                    .map_or_else(|error| error.to_string(), |()| "OK".to_owned());
                std::fs::write(path, status).expect("write integration status");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--inspect-msix") => {
                let output = std::env::args_os().nth(3).expect("output path");
                let result = msix::inspect(std::path::Path::new(&path));
                std::fs::write(
                    output,
                    result
                        .as_ref()
                        .map_or_else(|error| error.to_string(), |message| message.to_string()),
                )
                .expect("write package inspection");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some(mode @ ("--render-preview" | "--render-preview-125" | "--render-preview-200")) => {
                let dpi = match mode {
                    "--render-preview-125" => 120,
                    "--render-preview-200" => 192,
                    _ => 96,
                };
                if let Err(error) = preview::render(path, dpi) {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return;
            }
            Some("--render-quota-preview") => {
                let args = std::env::args().skip(3).collect::<Vec<_>>();
                let [dpi, width, mode, theme] = args.as_slice() else {
                    std::process::exit(2);
                };
                if preview::render_quota(
                    path,
                    dpi.parse().unwrap_or(0),
                    width.parse().unwrap_or(0),
                    mode,
                    theme,
                )
                .is_err()
                {
                    std::process::exit(1);
                }
                return;
            }
            Some("--probe-products") => {
                std::fs::write(path, products::report()).expect("write package probe");
                return;
            }
            Some("--probe-radar") => {
                let result = radar::read();
                std::fs::write(path, format!("{result:?}")).expect("write radar probe");
                if result.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some("--write-task-xml") => {
                if let Err(error) = task::write(path) {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return;
            }
            Some("--probe-host") => {
                let info =
                    desktop::find().map_or("absent".to_owned(), |host| format!("pid={}", host.pid));
                std::fs::write(path, info).expect("write host probe");
                return;
            }
            Some("--probe-usage") => {
                let outcome = usage::read();
                std::fs::write(path, format!("{outcome:?}")).expect("write usage probe");
                if outcome.is_err() {
                    std::process::exit(1);
                }
                return;
            }
            Some(command) if command.starts_with("--") => std::process::exit(2),
            _ => {}
        }
    }
    if let Err(error) = run(event_host, origin) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn scheduled_argument(argument: Option<&str>) -> Result<(Option<u32>, &'static str), ()> {
    match argument {
        None | Some("" | "$(HostPid)") => Ok((None, "scheduler-on-demand")),
        Some(pid) => pid
            .parse::<u32>()
            .ok()
            .filter(|&pid| pid != 0)
            .map(|pid| (Some(pid), "scheduler-event"))
            .ok_or(()),
    }
}

#[test]
fn scheduler_pid_is_strict_with_explicit_on_demand_fallback() {
    assert_eq!(
        scheduled_argument(Some("427")),
        Ok((Some(427), "scheduler-event"))
    );
    assert_eq!(
        scheduled_argument(Some("$(HostPid)")),
        Ok((None, "scheduler-on-demand"))
    );
    assert_eq!(scheduled_argument(None), Ok((None, "scheduler-on-demand")));
    assert!(scheduled_argument(Some("invalid")).is_err());
    assert!(scheduled_argument(Some("0")).is_err());
}

fn run(event_host: Option<u32>, origin: &'static str) -> io::Result<()> {
    let event_host = if origin == "scheduler-on-demand" {
        let Some(host) = desktop::find() else {
            return Ok(());
        };
        Some(host.pid)
    } else {
        event_host
    };
    if let Some(pid) = event_host
        && let Some(host) = desktop::Desktop::open(pid)
    {
        return run_with(
            "Local\\CodexUsageOverlayNative",
            || desktop::Desktop::open(host.pid).filter(desktop::Desktop::alive),
            desktop::Desktop::foreground_window,
            usage::read,
            1500,
            origin,
        );
    }
    if event_host.is_some() {
        return Ok(());
    }
    run_with(
        "Local\\CodexUsageOverlayNative",
        desktop::find,
        desktop::Desktop::foreground_window,
        usage::read,
        0,
        origin,
    )
}

fn run_with(
    mutex: &str,
    find_host: impl Fn() -> Option<desktop::Desktop>,
    foreground: impl Fn(&desktop::Desktop) -> Option<HWND>,
    read_usage: fn() -> Result<usage::Usage, &'static str>,
    lock_timeout_ms: u32,
    origin: &'static str,
) -> io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let handle = unsafe { CreateMutexW(null(), 0, wide(mutex).as_ptr()) };
    let mutex = OwnedHandle::new(handle).ok_or_else(io::Error::last_os_error)?;
    let _lease = match unsafe { WaitForSingleObject(mutex.0, lock_timeout_ms) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => MutexLease(mutex),
        WAIT_TIMEOUT => return Ok(()),
        _ => return Err(io::Error::last_os_error()),
    };

    let start_deadline = Instant::now() + Duration::from_secs(25);
    let mut host = loop {
        if let Some(host) = find_host() {
            break host;
        }
        if Instant::now() >= start_deadline {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250));
    };
    let window = create_window()?;
    let log = lifecycle::Log::new(host.pid, origin);
    log.event("attached");
    let mut notices = notice::Notice::new(window);
    let mut previous_geometry = None;
    let mut visible = None;
    let mut last_focused_host = None;
    let mut usage_label = "正在读取 Codex 用量…".to_owned();
    let mut last_good = None;
    let mut stale = false;
    let (tx, rx) = mpsc::channel();
    let mut next_refresh = Instant::now();
    let mut busy = false;
    let (context_tx, context_rx) = mpsc::channel::<(
        Vec<String>,
        Option<String>,
        std::collections::HashMap<String, context::Summary>,
    )>();
    let mut context_busy = false;
    let mut next_context = Instant::now();
    let mut context_titles = Vec::new();
    let mut timed_title = None;
    let timing = Arc::new(Mutex::new(timing::Reader::default()));
    let mut summaries = std::collections::HashMap::new();
    let mut surface_tracker = surface::Tracker::default();
    let mut sidebar = surface::Sidebar::default();
    let mut painted_caption = String::new();
    let (radar_tx, radar_rx) = mpsc::channel();
    let mut next_radar = Instant::now();
    let mut radar_busy = false;
    let mut radar_label = None;
    let mut context_panel = panels::Panel::default();
    let mut forecast = panels::Panel::default();
    let mut guide_seen = false;
    let mut opacity = None;
    loop {
        if !host.alive() {
            log.event("host-exit");
            let Some(replacement) = find_host() else {
                break;
            };
            host = replacement;
        }
        if !busy && (REFRESH.take() || Instant::now() >= next_refresh) {
            busy = true;
            let tx = tx.clone();
            thread::spawn(move || {
                let result =
                    std::panic::catch_unwind(read_usage).unwrap_or(Err("用量读取中断，可重新刷新"));
                let _ = tx.send(result);
            });
        }
        if let Ok(result) = rx.try_recv() {
            busy = false;
            let interval = if result.is_ok() {
                SETTINGS.with(|settings| settings.borrow().refresh())
            } else {
                20
            };
            usage_label = match result {
                Ok(data) => {
                    notices.credit(&data);
                    stale = false;
                    let label = bar::format_usage(&data, chrono::Local::now());
                    last_good = Some(label.clone());
                    label
                }
                Err(message) => {
                    stale = last_good.is_some();
                    last_good.clone().unwrap_or_else(|| message.to_owned())
                }
            };
            next_refresh = Instant::now() + Duration::from_secs(interval);
        }
        let foreground_window = foreground(&host).or_else(|| {
            if owned_foreground(window) {
                last_focused_host.and_then(|last| host.visible_window(last))
            } else {
                None
            }
        });
        last_focused_host = foreground_window;
        let (context_enabled, position, stage, two_rows) = SETTINGS.with(|config| {
            let config = config.borrow();
            (
                config.flag("ContextStripEnabled", false),
                config.string("DisplayPosition", "TitleBar").to_owned(),
                config
                    .string("SidebarContextStage", "2")
                    .parse::<u8>()
                    .unwrap_or(2)
                    .min(2),
                config.string("ComposerInsideLayout", "OneLine") == "TwoLines",
            )
        });
        let surface = surface_tracker.refresh(
            foreground_window,
            !cfg!(test) && (context_enabled || !position.eq_ignore_ascii_case("TitleBar")),
        );
        let title = foreground_window
            .filter(|_| context_enabled)
            .and_then(window_title)
            .or_else(|| {
                surface
                    .filter(|_| context_enabled)
                    .and_then(|surface| surface.active_title.clone())
            });
        let mut requested = title
            .iter()
            .cloned()
            .chain(
                surface
                    .filter(|_| context_enabled)
                    .into_iter()
                    .flat_map(|surface| surface.rows.iter().map(|row| row.title.clone())),
            )
            .chain(
                surface
                    .filter(|_| context_enabled)
                    .into_iter()
                    .flat_map(|surface| surface.headers.iter().cloned()),
            )
            .collect::<Vec<_>>();
        requested.sort_unstable();
        requested.dedup();
        if requested != context_titles || title != timed_title {
            panels::close_details(window);
            context_titles = requested;
            timed_title = title.clone();
            summaries.retain(|name, _| context_titles.contains(name));
            next_context = Instant::now();
        }
        if let Ok((titles, active, result)) = context_rx.try_recv() {
            context_busy = false;
            if context_titles == titles && timed_title == active {
                summaries = result;
            }
        }
        if !context_busy && Instant::now() >= next_context && !context_titles.is_empty() {
            context_busy = true;
            next_context = Instant::now() + Duration::from_secs(60);
            let tx = context_tx.clone();
            let names = context_titles.clone();
            let active = timed_title.clone();
            let timing = timing.clone();
            thread::spawn(move || {
                if let Ok(mut timing) = timing.lock() {
                    let context = usage::read_context(&names, active.as_deref(), &mut timing);
                    let _ = tx.send((names, active, context));
                }
            });
        }
        let current_context = title
            .as_ref()
            .and_then(|title| summaries.get(title))
            .or_else(|| {
                let mut matched = surface?
                    .headers
                    .iter()
                    .filter_map(|title| summaries.get(title));
                let candidate = matched.next()?;
                matched
                    .all(|other| std::ptr::eq(candidate, other))
                    .then_some(candidate)
            })
            .filter(|_| context_enabled && foreground_window.is_some());
        let context_label = current_context.map(context::Summary::label);
        if current_context.is_none() {
            panels::close_details(window);
        }
        sidebar.render(surface.filter(|_| context_enabled), &summaries, stage);
        if !cfg!(test) && !radar_busy && (RADAR_REFRESH.take() || Instant::now() >= next_radar) {
            radar_busy = true;
            next_radar = Instant::now() + Duration::from_secs(600);
            let sender = radar_tx.clone();
            thread::spawn(move || {
                let _ = sender.send(radar::read());
            });
        }
        if let Ok(result) = radar_rx.try_recv() {
            radar_busy = false;
            radar_label = result.unwrap_or_else(|_| {
                next_radar = Instant::now() + Duration::from_secs(60);
                None
            });
            if let Some(signal) = &radar_label {
                notices.radar(signal);
            }
        }
        let first_use =
            !cfg!(test) && SETTINGS.with(|settings| !settings.borrow().onboarding_completed());
        let mut top = bar::caption(
            &usage_label,
            radar_label.as_ref().map(|radar| radar.label.as_str()),
            None,
            stale,
        );
        if first_use {
            top = format!("{top} | 点击设置开始使用");
        }
        let caption = if two_rows && position.eq_ignore_ascii_case("ComposerInside") {
            top.replacen(" | 周", "\n周", 1)
        } else {
            top
        };
        if caption != painted_caption {
            let text = wide(&caption);
            unsafe {
                SetWindowTextW(window, text.as_ptr());
                InvalidateRect(window, null(), 1);
            }
            panels::update_quota_details(window, &caption);
            painted_caption = caption;
        }
        let geometry = foreground_window.and_then(|window| {
            surface::anchor(window, surface, &position, painted_caption.contains('\n'))
        });
        if visible != Some(geometry.is_some()) {
            visible = Some(geometry.is_some());
            log.event(if geometry.is_some() {
                "shown"
            } else {
                "hidden"
            });
        }
        if geometry != previous_geometry {
            unsafe {
                if let Some((x, y, width, height)) = geometry {
                    SetWindowPos(
                        window,
                        HWND_TOPMOST,
                        x,
                        y,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                } else {
                    ShowWindow(window, SW_HIDE);
                }
            }
            previous_geometry = geometry;
        }
        let current_opacity = SETTINGS.with(|settings| {
            let settings = settings.borrow();
            (settings.opacity(), settings.transparent_background())
        });
        if opacity != Some(current_opacity) {
            unsafe {
                SetLayeredWindowAttributes(
                    window,
                    current_opacity.1.unwrap_or(0),
                    (u16::from(current_opacity.0) * 255 / 100) as u8,
                    LWA_ALPHA
                        | if current_opacity.1.is_some() {
                            LWA_COLORKEY
                        } else {
                            0
                        },
                );
            }
            opacity = Some(current_opacity);
        }
        let radar_content = radar_label
            .as_ref()
            .filter(|signal| signal.scheduled && geometry.is_some());
        forecast.show(
            window,
            radar_content.map(|signal| (signal.post_id.as_str(), signal.label.as_str())),
            panels::POST,
            0,
        );
        context_panel.show(
            window,
            context_label
                .as_deref()
                .filter(|_| geometry.is_some())
                .map(|label| (title.as_deref().unwrap_or(label), label)),
            panels::DETAILS,
            if forecast.visible() { 38 } else { 0 },
        );
        match panels::ACTION.take() {
            panels::DETAILS if geometry.is_some() => {
                if let Some(summary) = current_context {
                    panels::details(window, &summary.details());
                }
            }
            panels::POST if geometry.is_some() => {
                if let Some(signal) = radar_content {
                    unsafe {
                        ShellExecuteW(
                            window,
                            wide("open").as_ptr(),
                            wide(signal.source_url()).as_ptr(),
                            null(),
                            null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
            }
            _ => {}
        }
        if !guide_seen && first_use && geometry.is_some() {
            panels::guide(window);
            guide_seen = true;
        }
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        ANALYSIS.with(|slot| {
            if let Some(request) = slot.borrow_mut().as_mut()
                && let Some(result) = request
                    .result
                    .as_ref()
                    .and_then(|result| result.try_recv().ok())
            {
                request.result = None;
                let label = wide(result.as_deref().unwrap_or_else(|error| error));
                unsafe {
                    SetWindowTextW(request.text, label.as_ptr());
                }
            }
        });
        updater_panel::poll();
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    log.event(QUIT_REASON.get());
                    return Ok(());
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        thread::sleep(Duration::from_millis(125));
    }
    drop(notices);
    unsafe {
        DestroyWindow(window);
    }
    Ok(())
}

fn window_title(window: HWND) -> Option<String> {
    let mut title = [0u16; 1024];
    let len = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) };
    let title = String::from_utf16_lossy(&title[..len.max(0) as usize]);
    context::canonical_title(&title).map(str::to_owned)
}

fn owned_foreground(owner: HWND) -> bool {
    unsafe { owned_window(GetForegroundWindow(), owner) }
}

unsafe fn owned_window(mut window: HWND, owner: HWND) -> bool {
    for _ in 0..8 {
        if window.is_null() {
            return false;
        }
        if window == owner {
            return true;
        }
        window = unsafe { GetWindow(window, GW_OWNER) };
    }
    false
}

#[test]
fn only_an_owned_panel_keeps_the_assistant_foreground_scope() {
    let owner = preview::fixture_window(720, 28).unwrap();
    let unrelated = preview::fixture_window(720, 28).unwrap();
    let panel = panels::detail_at(
        owner,
        "测试",
        RECT {
            left: -32000,
            top: -32000,
            right: -31640,
            bottom: -31775,
        },
        96,
        false,
    )
    .unwrap();
    unsafe {
        assert!(owned_window(panel, owner));
        assert!(!owned_window(unrelated, owner));
        DestroyWindow(unrelated);
        DestroyWindow(owner);
    }
}

fn overlay_geometry(host: HWND) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(host, &mut rect) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(host).max(96) as i32;
        let scale = |value| value * dpi / 96;
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromWindow(host, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) == 0
        {
            return None;
        }
        let left_bound = rect.left.max(monitor.rcWork.left);
        let right_bound = rect.right.min(monitor.rcWork.right);
        let width = scale(720).min(right_bound - left_bound - scale(220));
        if width < scale(300) {
            return None;
        }
        let left = right_bound - scale(160) - width;
        Some((
            left,
            rect.top.max(monitor.rcWork.top) + scale(5),
            width,
            scale(28),
        ))
    }
}

fn create_window() -> io::Result<HWND> {
    let class = wide("CodexUsageOverlayNative");
    let module = unsafe { GetModuleHandleW(null()) };
    let descriptor = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { RegisterClassW(&descriptor) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(io::Error::last_os_error());
    }
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class.as_ptr(),
            wide("正在读取 Codex 用量…").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    if window.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(window)
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_RBUTTONUP => {
                activate(window, bar::Action::Settings);
                0
            }
            WM_LBUTTONUP => {
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(window, &mut rect);
                let (x, y) = (lp as u16 as i16 as i32, (lp >> 16) as u16 as i16 as i32);
                if let Some(action) =
                    bar::Layout::new(rect, GetDpiForWindow(window)).action_at(x, y)
                {
                    activate(window, action);
                }
                0
            }
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(window, &mut paint);
                render_client(window, dc, GetDpiForWindow(window).max(96));
                EndPaint(window, &paint);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_CLOSE => {
                QUIT_REASON.set("window-close");
                DefWindowProcW(window, msg, wp, lp)
            }
            WM_ENDSESSION if wp != 0 => {
                QUIT_REASON.set("session-end");
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, msg, wp, lp),
        }
    }
}

fn render_client(window: HWND, dc: HDC, dpi: u32) {
    unsafe {
        let mut text = [0u16; 512];
        let len = GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32);
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(window, &mut rect);
        bar::draw(dc, rect, dpi, &text[..len.max(0) as usize]);
    }
}

fn activate(window: HWND, action: bar::Action) {
    match action {
        bar::Action::Details => {
            let mut buf = [0u16; 2048];
            let len = unsafe {
                GetWindowTextW(window, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize
            };
            panels::quota_details(
                window,
                &bar::details(&String::from_utf16_lossy(&buf[..len])),
            );
        }
        bar::Action::Refresh => {
            REFRESH.set(true);
            RADAR_REFRESH.set(true);
        }
        bar::Action::Settings => {
            show_settings(window);
        }
        bar::Action::Downloads => updater_panel::open(window),
        bar::Action::Analysis => show_analysis(window),
    }
}

fn draw_overlay(dc: HDC, bounds: RECT, mut rect: RECT, dpi: u32, text: &[u16]) {
    let (colors, font_size, font_name, rainbow, capsule, gradient) = SETTINGS.with(|settings| {
        let settings = settings.borrow();
        (
            settings.colors(),
            settings.font_size(),
            wide(settings.string("FontName", "Microsoft YaHei UI")),
            settings.string("Theme", "RainbowText") == "RainbowText",
            settings
                .string("BottomCapsuleStyle", "SmallRoundedRectangle")
                .to_owned(),
            settings.gradient_end(),
        )
    });
    unsafe {
        let is_text = capsule == "TextOnly";
        let base = if rainbow { 0xf8f5f2 } else { colors.0 };
        let brush = CreateSolidBrush(base);
        FillRect(dc, &bounds, brush);
        DeleteObject(brush);
        if let Some(end) = gradient.filter(|_| !is_text) {
            let vertex = |x, y, color: u32| TRIVERTEX {
                x,
                y,
                Red: (color as u8 as u16) << 8,
                Green: ((color >> 8) as u8 as u16) << 8,
                Blue: ((color >> 16) as u8 as u16) << 8,
                Alpha: 0,
            };
            let vertices = [
                vertex(bounds.left, bounds.top, base),
                vertex(bounds.right, bounds.bottom, end),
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
                GRADIENT_FILL_RECT_H,
            );
        }
        let font = CreateFontW(
            -(font_size * dpi as f32 / 72.0).round() as i32,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            font_name.as_ptr(),
        );
        let previous = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, colors.1);
        let mut rows = text.splitn(2, |&ch| ch == b'\n' as u16);
        let first = rows.next().unwrap_or(&[]);
        let second = rows.next();
        let bottom = rect.bottom;
        if second.is_some() {
            rect.bottom = rect.top + (bottom - rect.top) / 2;
        }
        let flags = DT_VCENTER | DT_SINGLELINE | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
        if rainbow || !is_text {
            draw_segments(dc, rect, first, rainbow, &capsule, colors.1, flags);
        } else {
            DrawTextW(dc, first.as_ptr(), first.len() as i32, &mut rect, flags);
        }
        if let Some(second) = second {
            rect.top = rect.bottom;
            rect.bottom = bottom;
            if rainbow {
                SetTextColor(dc, 0x70284a);
            }
            DrawTextW(dc, second.as_ptr(), second.len() as i32, &mut rect, flags);
        }
        SelectObject(dc, previous);
        DeleteObject(font);
    }
}

fn draw_segments(
    dc: HDC,
    mut rect: RECT,
    row: &[u16],
    rainbow: bool,
    style: &str,
    foreground: u32,
    flags: u32,
) {
    let inks = [0x004fc0, 0x5b126f, 0x7e147a, 0x833248, 0xa95c15, 0x770076];
    let measure = |text: &[u16]| {
        let mut size: SIZE = unsafe { std::mem::zeroed() };
        unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size) };
        size.cx
    };
    let mut segments: Vec<_> = row
        .split(|&ch| ch == b'|' as u16)
        .map(|text| {
            let start = text
                .iter()
                .position(|unit| *unit != b' ' as u16)
                .unwrap_or(text.len());
            let end = text
                .iter()
                .rposition(|unit| *unit != b' ' as u16)
                .map_or(start, |index| index + 1);
            let text = &text[start..end];
            (text, measure(text))
        })
        .collect();
    let available = rect.right - rect.left;
    let mut width: i32 = segments.iter().map(|(_, width)| width).sum();
    let count = segments.len() as i32;
    if width + count * 8 > available {
        for (text, segment_width) in &mut segments {
            let shortened = bar::without_voucher_deadline(text);
            if shortened.len() != text.len() {
                let measured = measure(shortened);
                width -= *segment_width - measured;
                *segment_width = measured;
                *text = shortened;
            }
        }
    }
    let padding = ((available - width) / count).clamp(2, 8);
    width += count * padding;
    unsafe {
        if width > available {
            SetTextColor(dc, if rainbow { inks[2] } else { foreground });
            let join = |parts: &[(&[u16], i32)]| {
                parts
                    .iter()
                    .map(|(text, _)| *text)
                    .collect::<Vec<_>>()
                    .join(&[32u16][..])
            };
            if let Some((last, _)) = segments.last()
                && (last.starts_with(&wide("今日已重置")[..5])
                    || last.starts_with(&[84, 105, 98, 111]))
            {
                let tail_start = segments.len().saturating_sub(2);
                let tail = join(&segments[tail_start..]);
                let reserved = (measure(&tail) + 4).min(available / 2);
                let edge = rect.right;
                let body = join(&segments[..tail_start]);
                rect.right -= reserved;
                DrawTextW(dc, body.as_ptr(), body.len() as i32, &mut rect, flags);
                rect.left = rect.right;
                rect.right = edge;
                SetTextColor(dc, if rainbow { inks[0] } else { foreground });
                DrawTextW(dc, tail.as_ptr(), tail.len() as i32, &mut rect, flags);
            } else {
                let body = join(&segments);
                DrawTextW(dc, body.as_ptr(), body.len() as i32, &mut rect, flags);
            }
            return;
        }
        let mut left = rect.left + (rect.right - rect.left - width) / 2;
        for (index, (text, w)) in segments.into_iter().enumerate() {
            let w = w + padding;
            let mut item = RECT {
                left,
                right: left + w,
                ..rect
            };
            if style != "TextOnly" {
                let brush = CreateSolidBrush(if rainbow { 0xf0e9ee } else { 0x4f403f });
                let previous = SelectObject(dc, brush);
                let pen = SelectObject(dc, GetStockObject(NULL_PEN));
                let radius = if style == "Rounded" {
                    item.bottom - item.top
                } else {
                    8
                };
                RoundRect(
                    dc,
                    item.left + 2,
                    item.top + 3,
                    item.right - 2,
                    item.bottom - 3,
                    radius,
                    radius,
                );
                SelectObject(dc, pen);
                SelectObject(dc, previous);
                DeleteObject(brush);
            }
            SetTextColor(
                dc,
                if rainbow {
                    inks[index % inks.len()]
                } else {
                    foreground
                },
            );
            DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut item, flags);
            left += w;
        }
    }
}

const THEMES: [(&str, &str); 8] = [
    ("RainbowText", "中性文字"),
    ("NeonBlue", "霓虹蓝"),
    ("FrostedGlass", "磨砂"),
    ("OrangeGradient", "橙色"),
    ("PinkGradient", "粉色"),
    ("LightCard", "浅色"),
    ("Custom", "自定义色"),
    ("DarkCard", "深色卡片"),
];

fn show_settings(owner: HWND) {
    unsafe {
        let name = wide("CodexOverlayNativeSettings");
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(settings_proc),
            hInstance: module,
            lpszClassName: name.as_ptr(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let opened = FindWindowW(name.as_ptr(), null());
        if !opened.is_null() && GetWindow(opened, GW_OWNER) == owner {
            SetForegroundWindow(opened);
            return;
        }
        let mut position: RECT = std::mem::zeroed();
        GetWindowRect(owner, &mut position);
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let scale = |value| value * dpi / 96;
        let form = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            name.as_ptr(),
            wide("Codex 用量设置").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            position.left,
            position.bottom,
            scale(350),
            scale(560),
            owner,
            null_mut(),
            module,
            null(),
        );
        if form.is_null() {
            return;
        }
        let add = |id: usize, caption: &str, x, y, width| {
            CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(caption).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                scale(x),
                scale(y),
                scale(width),
                scale(30),
                form,
                id as HMENU,
                module,
                null(),
            );
        };
        for (index, (_, label)) in THEMES.iter().enumerate() {
            add(
                100 + index,
                label,
                12 + 106 * (index % 3) as i32,
                12 + (index / 3) as i32 * 36,
                98,
            );
        }
        add(200, "字号 −", 12, 126, 98);
        add(201, "字号 +", 118, 126, 98);
        add(202, "立即刷新", 224, 126, 98);
        add(210, "每 15 秒", 12, 166, 98);
        add(211, "每 60 秒", 118, 166, 98);
        add(212, "每 300 秒", 224, 166, 98);
        let on = SETTINGS.with(|settings| settings.borrow().flag("ContextStripEnabled", false));
        add(
            220,
            if on {
                "关闭上下文"
            } else {
                "启用上下文"
            },
            12,
            206,
            98,
        );
        add(230, "每日用量", 118, 206, 98);
        add(231, "更新管理", 224, 206, 98);
        for index in 0..4 {
            add(
                300 + index,
                &products::label(index),
                12,
                246 + index as i32 * 35,
                310,
            );
        }
        add(250, "顶部", 12, 390, 98);
        add(251, "输入区旁", 118, 390, 98);
        add(252, "输入区下方", 224, 390, 98);
        add(253, "切换行数", 12, 430, 98);
        add(254, "侧栏详情", 118, 430, 98);
        add(255, "胶囊样式", 224, 430, 98);
        add(256, "透明度 −", 12, 470, 98);
        add(257, "透明度 +", 118, 470, 98);
        add(258, "使用引导", 224, 470, 98);
        ShowWindow(
            form,
            if cfg!(test) {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOW
            },
        );
    }
}

unsafe extern "system" fn settings_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COMMAND {
        let id = wp & 0xffff;
        match id {
            230 => {
                show_analysis(window);
                return 0;
            }
            231 => {
                updater_panel::open(window);
                return 0;
            }
            258 => {
                panels::guide(window);
                return 0;
            }
            _ => {}
        }
        SETTINGS.with(|settings| {
            let mut settings = settings.borrow_mut();
            match id {
                100..=107 => settings.set("Theme", THEMES[id - 100].0),
                200 | 201 => {
                    let size = (settings.font_size() + if id == 200 { -0.5 } else { 0.5 })
                        .clamp(6.0, 18.0);
                    settings.set("FontSizeSettingsVersion", 2);
                    settings.set("TitleBarFontSize", size);
                }
                210..=212 => {
                    settings.set("RefreshSeconds", [15, 60, 300][id - 210]);
                    REFRESH.set(true);
                }
                202 => REFRESH.set(true),
                220 => {
                    let enable = !settings.flag("ContextStripEnabled", false);
                    settings.set("ContextStripEnabled", enable);
                    unsafe {
                        SetWindowTextW(
                            GetDlgItem(window, 220),
                            wide(if enable {
                                "关闭上下文"
                            } else {
                                "启用上下文"
                            })
                            .as_ptr(),
                        );
                    }
                }
                250..=252 => settings.set(
                    "DisplayPosition",
                    ["TitleBar", "ComposerInside", "ComposerBelow"][id - 250],
                ),
                253 => {
                    let next = if settings.string("ComposerInsideLayout", "OneLine") == "OneLine" {
                        "TwoLines"
                    } else {
                        "OneLine"
                    };
                    settings.set("ComposerInsideLayout", next);
                }
                254 => {
                    let stage = settings
                        .string("SidebarContextStage", "2")
                        .parse::<u8>()
                        .unwrap_or(2)
                        .min(2);
                    settings.set("SidebarContextStage", (stage + 1) % 3);
                }
                255 => {
                    let next = match settings.string("BottomCapsuleStyle", "SmallRoundedRectangle")
                    {
                        "SmallRoundedRectangle" => "TextOnly",
                        "TextOnly" => "Rounded",
                        _ => "SmallRoundedRectangle",
                    };
                    settings.set("BottomCapsuleStyle", next);
                }
                256 | 257 => {
                    let step = if id == 256 { -5 } else { 5 };
                    let percent = (i32::from(settings.opacity()) + step).clamp(35, 100);
                    settings.set("OverlayOpacityPercent", percent);
                }
                300..=303 if !products::open_page(window, id - 300) => unsafe {
                    SetWindowTextW(
                        GetDlgItem(window, id as i32),
                        wide("无法打开官方更新页面").as_ptr(),
                    );
                },
                _ => {}
            }
        });
        unsafe {
            InvalidateRect(GetWindow(window, GW_OWNER), null(), 1);
        }
        return 0;
    }
    unsafe { DefWindowProcW(window, msg, wp, lp) }
}

fn show_analysis(owner: HWND) {
    ANALYSIS.with(|slot| {
        if let Some(request) = slot.borrow().as_ref() {
            unsafe {
                SetForegroundWindow(request.form);
            }
            return;
        }
        unsafe {
            let module = GetModuleHandleW(null());
            let class = wide("CodexOverlayNativeAnalysis");
            let descriptor = WNDCLASSW {
                lpfnWndProc: Some(analysis_proc),
                hInstance: module,
                lpszClassName: class.as_ptr(),
                hbrBackground: GetSysColorBrush(COLOR_WINDOW),
                ..std::mem::zeroed()
            };
            RegisterClassW(&descriptor);
            let dpi = GetDpiForWindow(owner).max(96) as i32;
            let scale = |value| value * dpi / 96;
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(owner, &mut rect);
            let form = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                wide("Codex 用量分析").as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                rect.left,
                rect.top,
                scale(460),
                scale(454),
                owner,
                null_mut(),
                module,
                null(),
            );
            if form.is_null() {
                return;
            }
            let text = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("EDIT").as_ptr(),
                wide("正在读取…").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32,
                scale(12),
                scale(52),
                scale(416),
                scale(330),
                form,
                null_mut(),
                module,
                null(),
            );
            if text.is_null() {
                DestroyWindow(form);
                return;
            }
            for (id, label, x) in [
                (701, "7 天", 12),
                (702, "30 天", 126),
                (703, "每日 Token", 240),
            ] {
                CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide(label).as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    scale(x),
                    scale(12),
                    scale(105),
                    scale(32),
                    form,
                    id as HMENU,
                    module,
                    null(),
                );
            }
            *slot.borrow_mut() = Some(AnalysisRequest {
                form,
                text,
                result: None,
            });
            load_analysis(slot, 702);
            ShowWindow(
                form,
                if cfg!(test) {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_SHOW
                },
            );
        }
    });
}

unsafe extern "system" fn analysis_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COMMAND && matches!(wp & 0xffff, 701..=703) {
        ANALYSIS.with(|slot| load_analysis(slot, wp & 0xffff));
        return 0;
    }
    if msg == WM_DESTROY {
        ANALYSIS.with(|slot| {
            slot.borrow_mut().take();
        });
    }
    unsafe { DefWindowProcW(window, msg, wp, lp) }
}

fn load_analysis(slot: &RefCell<Option<AnalysisRequest>>, which: usize) {
    let mut slot = slot.borrow_mut();
    let Some(request) = slot.as_mut().filter(|request| request.result.is_none()) else {
        return;
    };
    let (tx, result) = mpsc::channel();
    request.result = Some(result);
    unsafe {
        SetWindowTextW(request.text, wide("正在读取用量分析…").as_ptr());
    }
    thread::spawn(move || {
        if cfg!(test) {
            let _ = tx.send(Ok("离线分析测试".to_owned()));
            return;
        }
        let result = match which {
            701 => analytics::native(7),
            702 => analytics::native(30),
            _ => usage::daily_tokens(),
        };
        let _ = tx.send(result);
    });
}
