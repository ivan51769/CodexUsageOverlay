//! 紧凑三合一液态玻璃控制中心（用量详情 | 应用下载 | 外观设置）。
//!
//! 像素级对齐 `AI 企业中台启动器 v1.8.11` 紧凑微距液态玻璃工艺：
//! - 逻辑尺寸 `600 × 468` px，零空旷浪费；
//! - 顶栏 `38px`（20px 蓝宝石图标 + 标题 + 版本微标 + UTC+8 等宽时钟 + 4 枚 24px 玻璃圆珠）；
//! - 内凹 `28px` 三段式液态玻璃分段槽一键切换三页；
//! - 100% 接入真实实时数据与本地分析，严禁任何写死假数字；
//! - 全部操作按钮统一 `24–26px` 纤巧单行胶囊，设置修改即时同步到 Codex 主悬浮胶囊。

use crate::{
    RADAR_REFRESH, REFRESH, SETTINGS, analytics, backdrop, glass, glass_layer,
    glass_ui::{self, Canvas, SurfaceMode, ThemeSpec, pt_in_rect},
    msix, panels, products, self_update, update, usage, wide,
};
use std::{
    cell::RefCell,
    io,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            ReleaseCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
        },
        Shell::ShellExecuteW,
        WindowsAndMessaging::*,
    },
};

/// 三合一控制中心标签页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Usage = 0,
    Downloads = 1,
    Settings = 2,
}

impl Tab {
    pub fn from_usize(value: usize) -> Self {
        match value {
            1 => Self::Downloads,
            2 => Self::Settings,
            _ => Self::Usage,
        }
    }
}

/// 下载页产品展示顺序：Codex 与 Muse from Meta (`9PPFK9B2FP5M`) 置顶。
const DISPLAY_ORDER: [usize; 5] = [0, products::MUSE_INDEX, 1, 2, 3];

/// 紧凑微距窗口逻辑尺寸（容纳原版设置矩阵 + Tibo Radar + 拾玖说跨境AI品牌区，一屏无滚动条）。
pub const LOGICAL_W: i32 = 600;
pub const LOGICAL_H: i32 = 468;

thread_local! {
    static HUB: RefCell<Option<HubState>> = const { RefCell::new(None) };
}

enum Event {
    Progress {
        product: usize,
        progress: update::Progress,
    },
    ProductDone {
        product: usize,
        result: Result<update::Item, String>,
    },
    DeployDone {
        product: usize,
        message: String,
    },
    SelfCheck(String),
    SelfUpdate(io::Result<String>),
    AnalysisDone {
        kind: AnalysisKind,
        result: Result<String, &'static str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnalysisKind {
    Days7,
    Days30,
    DailyTokens,
}

#[derive(Clone, Default)]
struct CardState {
    installed: String,
    remote: Option<String>,
    status: String,
    is_error: bool,
    busy: bool,
    progress: Option<update::Progress>,
    artifact: Option<update::Artifact>,
    confirm_install: bool,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    // 顶栏 4 枚 24px 玻璃圆珠 + 三段切换
    ToggleToneOrb,
    ToggleSurfaceOrb,
    Minimize,
    Close,
    Tab(Tab),
    // 用量详情页
    RefreshUsage,
    Analysis(AnalysisKind),
    // 应用下载页
    CheckAll,
    OpenDir,
    ResetDir,
    CheckSelf,
    UpdateSelf,
    RollbackSelf,
    ToggleDefer,
    ToggleCleanup,
    CardCheck(usize),
    CardDownload(usize),
    CardInstall(usize),
    CardStore(usize),
    // 外观设置页
    ToneAuto,
    ToneLight,
    ToneDark,
    ModeBalanced,
    ModeCrystal,
    ModeSolid,
    Theme(usize),
    ToggleRainbow,
    ToggleRealtime,
    ToggleMotion,
    ToggleResetNotify,
    PosTop,
    PosInside,
    PosBelow,
    RefreshMinus,
    RefreshPlus,
    FontMinus,
    FontPlus,
    InsideFontMinus,
    InsideFontPlus,
    CapsuleRounded,
    CapsuleSmall,
    CapsuleNone,
    LayoutOneLine,
    LayoutTwoLines,
    ToggleContext,
    OpenGuide,
    ExitApp,
}

struct HitRect {
    hit: Hit,
    rect: RECT,
}

struct HubState {
    form: HWND,
    owner: HWND,
    dpi: i32,
    tab: Tab,
    caption: String,
    analysis_kind: AnalysisKind,
    analysis_text: String,
    analysis_busy: bool,
    first_line: usize,
    scroll_limit: usize,
    cards: [CardState; 5],
    rx: Option<mpsc::Receiver<Event>>,
    tx: mpsc::Sender<Event>,
    footer_status: String,
    clock: String,
    footer_time: String,
    defer_install: bool,
    cleanup_after: bool,
    confirm_self: Option<Hit>,
    hovered: Option<Hit>,
    tracking: bool,
    hits: Vec<HitRect>,
    title_bar: RECT,
    theme_override: Option<bool>,
}

/// 打开或唤醒三合一控制中心并切到指定标签页。
pub fn open(owner: HWND, tab: Tab) {
    let _ = open_internal(owner, tab, cfg!(test).then_some(96), None);
}

/// 托盘左键单击：若面板当前可见则缩回系统托盘，否则唤起并置前。
pub fn toggle_or_open(owner: HWND, tab: Tab) {
    let visible = HUB.with(|slot| {
        if let Some(hub) = slot.borrow().as_ref() {
            let form = hub.form;
            unsafe {
                if IsWindowVisible(form) != 0 {
                    return Some(form);
                }
            }
        }
        None
    });
    if let Some(form) = visible {
        hide_to_tray(form);
    } else {
        open(owner, tab);
    }
}

pub fn hide() {
    let form = HUB.with(|slot| slot.borrow().as_ref().map(|hub| hub.form));
    if let Some(form) = form {
        hide_to_tray(form);
    }
}

fn hide_to_tray(window: HWND) {
    unsafe { ShowWindow(window, SW_HIDE); }
}

/// 预览/测试专用：按指定 DPI、标签页与可选浅深覆盖创建离屏控制中心（全部接入真实数据）。
pub fn open_at(
    owner: HWND,
    tab: Tab,
    preview_dpi: Option<i32>,
    force_dark: Option<bool>,
) -> Option<HWND> {
    open_internal(owner, tab, preview_dpi, force_dark)
}

/// 同步最新主悬浮条真实文案到已打开的控制中心。
pub fn sync_caption(caption: &str) {
    let mut form_to_present: Option<HWND> = None;
    HUB.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(hub) = guard.as_mut()
            && hub.caption != caption
        {
            hub.caption = caption.to_owned();
            if hub.tab != Tab::Downloads && unsafe { IsWindowVisible(hub.form) } != 0 {
                form_to_present = Some(hub.form);
            }
        }
    });
    if let Some(form) = form_to_present {
        present_window(form);
    }
}

fn read_real_caption(owner: HWND) -> String {
    if !owner.is_null() {
        let mut buf = [0u16; 1024];
        let len =
            unsafe { GetWindowTextW(owner, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize };
        let text = String::from_utf16_lossy(&buf[..len]);
        if !text.is_empty() && (text.contains("5H：") || crate::tray::resident(owner)) {
            return text;
        }
    }
    if cfg!(test) {
        return crate::preview::preview_caption();
    }
    match usage::read() {
        Ok(data) => {
            let now_cst = chrono::Utc::now().with_timezone(&glass_ui::cst_offset());
            crate::bar::format_usage(&data, now_cst)
        }
        Err(msg) => format!("正在读取 Codex 用量 · {msg}"),
    }
}

fn open_internal(
    owner: HWND,
    tab: Tab,
    preview_dpi: Option<i32>,
    force_dark: Option<bool>,
) -> Option<HWND> {
    if let Some(existing) = HUB.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(hub) = guard.as_mut() {
            hub.tab = tab;
            hub.theme_override = force_dark;
            if !owner.is_null() {
                hub.caption = read_real_caption(owner);
            }
            if tab == Tab::Usage && hub.analysis_text.is_empty() && !hub.analysis_busy {
                spawn_analysis(hub, hub.analysis_kind);
            }
            let form = hub.form;
            Some(form)
        } else {
            None
        }
    }) {
        present_window(existing);
        unsafe {
            ShowWindow(existing, SW_SHOW);
            SetForegroundWindow(existing);
        }
        return Some(existing);
    }

    unsafe {
        let module = GetModuleHandleW(null());
        let class_name = wide("CodexOverlayNativeHub");
        let class = WNDCLASSW {
            hInstance: module,
            lpszClassName: class_name.as_ptr(),
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            style: CS_HREDRAW | CS_VREDRAW,
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);

        let preview = preview_dpi.is_some();
        let dpi = preview_dpi.unwrap_or_else(|| {
            if !owner.is_null() {
                GetDpiForWindow(owner).max(96) as i32
            } else {
                96
            }
        });
        let w = LOGICAL_W * dpi / 96;
        let h = LOGICAL_H * dpi / 96;
        let (x, y) = if preview {
            (-32000, -32000)
        } else {
            let mut monitor: MONITORINFO = std::mem::zeroed();
            monitor.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut monitor);
            let area = monitor.rcWork;
            (area.left + ((area.right - area.left - w) / 2).max(0),
             area.top + ((area.bottom - area.top - h) / 2).max(0))
        };

        let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW;
        let form = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide("Codex 用量与更新助手").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN | WS_MINIMIZEBOX,
            x,
            y,
            w,
            h,
            owner,
            null_mut(),
            module,
            null(),
        );
        if form.is_null() {
            return None;
        }

        let mut theme = ThemeSpec::current();
        if let Some(d) = force_dark {
            theme.dark = d;
        }
        glass_ui::apply_app_icon(form);
        glass_ui::apply_frameless_dwm(form, theme.dark);

        let (tx, rx) = mpsc::channel();
        let (defer_install, cleanup_after) = SETTINGS.with(|s| {
            let s = s.borrow();
            (
                s.flag("UpdaterDeferInstall", true),
                s.flag("UpdaterCleanup", false),
            )
        });

        let cards = std::array::from_fn(|i| CardState {
            installed: products::installed_text(i),
            remote: None,
            status: "就绪 · 可检查或下载".to_owned(),
            is_error: false,
            busy: false,
            progress: None,
            artifact: None,
            confirm_install: false,
        });

        // 严格禁止任何写死假数据：预览与运行期均读取本机真实额度与本地分析
        let caption = read_real_caption(owner);
        let initial_analysis = if preview && !cfg!(test) && tab == Tab::Usage {
            analytics::native(30).unwrap_or_else(|e| format!("暂无本地分析记录（{e}）"))
        } else {
            String::new()
        };

        HUB.with(|slot| {
            let mut hub = HubState {
                form,
                owner,
                dpi,
                tab,
                caption,
                analysis_kind: AnalysisKind::Days30,
                analysis_text: initial_analysis,
                analysis_busy: false,
                first_line: 0,
                scroll_limit: 0,
                cards,
                rx: Some(rx),
                tx,
                footer_status: format!(
                    "下载目录：{}",
                    download_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| "默认目录".to_owned())
                ),
                clock: glass_ui::now_cst_hms(),
                footer_time: glass_ui::now_cst_hms(),
                defer_install,
                cleanup_after,
                confirm_self: None,
                hovered: None,
                tracking: false,
                hits: Vec::new(),
                title_bar: RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: 38 * dpi / 96,
                },
                theme_override: force_dark,
            };
            if !preview && tab == Tab::Usage {
                spawn_analysis(&mut hub, AnalysisKind::Days30);
            }
            *slot.borrow_mut() = Some(hub);
        });

        present_window(form);
        ShowWindow(form, if preview { SW_SHOWNOACTIVATE } else { SW_SHOW });
        Some(form)
    }
}

pub fn transferring() -> bool {
    HUB.with(|slot| slot.borrow().as_ref().is_some_and(|hub| {
        hub.tab == Tab::Downloads && hub.cards.iter().any(|card| card.busy)
            && unsafe { IsWindowVisible(hub.form) != 0 }
    }))
}

/// 主循环周期消费异步事件。
pub fn poll() {
    HUB.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(hub) = guard.as_mut() else {
            return;
        };
        let clock = glass_ui::now_cst_hms();
        let mut changed = hub.clock != clock;
        hub.clock = clock;
        let mut should_quit = false;
        if let Some(rx) = &hub.rx {
            while let Ok(event) = rx.try_recv() {
                changed = true;
                match event {
                    Event::Progress { product, progress } => {
                        if let Some(card) = hub.cards.get_mut(product) {
                            card.status = progress.summary();
                            card.progress = Some(progress);
                        }
                    }
                    Event::ProductDone { product, result } => {
                        if let Some(card) = hub.cards.get_mut(product) {
                            card.busy = false;
                            card.progress = None;
                            card.installed = products::installed_text(product);
                            match result {
                                Ok(item) => {
                                    card.is_error = false;
                                    if let Some(v) = item.remote_version {
                                        card.remote = Some(v);
                                    }
                                    card.status = item.text.clone();
                                    if let Some(art) = item.package {
                                        card.artifact = Some(art);
                                    }
                                    hub.footer_status = format!(
                                        "{}：{}",
                                        products::info(product).label,
                                        item.text
                                    );
                                }
                                Err(err) => {
                                    card.is_error = true;
                                    card.status = format!("失败 · {err}");
                                    hub.footer_status =
                                        format!("{} 失败：{err}", products::info(product).label);
                                }
                            }
                            hub.footer_time = glass_ui::now_cst_hms();
                        }
                    }
                    Event::DeployDone { product, message } => {
                        if let Some(card) = hub.cards.get_mut(product) {
                            card.busy = false;
                            card.confirm_install = false;
                            card.installed = products::installed_text(product);
                            card.status = message.clone();
                            hub.footer_status =
                                format!("{}：{message}", products::info(product).label);
                            hub.footer_time = glass_ui::now_cst_hms();
                        }
                    }
                    Event::SelfCheck(message) => {
                        hub.footer_status = message;
                        hub.footer_time = glass_ui::now_cst_hms();
                    }
                    Event::SelfUpdate(result) => {
                        match result {
                            Ok(message) => {
                                hub.footer_status = message;
                                should_quit = true;
                            }
                            Err(err) => {
                                hub.footer_status = format!("助手更新失败：{err}");
                            }
                        }
                        hub.footer_time = glass_ui::now_cst_hms();
                    }
                    Event::AnalysisDone { kind, result } => {
                        if hub.analysis_kind == kind {
                            hub.analysis_busy = false;
                            hub.analysis_text = match result {
                                Ok(text) => text,
                                Err(err) => format!("暂无记录：{err}"),
                            };
                        }
                    }
                }
            }
        }
        if changed {
            let form = hub.form;
            drop(guard);
            if unsafe { IsWindowVisible(form) } != 0 {
                present_window(form);
            }
            if should_quit {
                unsafe {
                    PostQuitMessage(0);
                }
            }
            return;
        }
        if should_quit {
            unsafe {
                PostQuitMessage(0);
            }
        }
    });
}

fn download_dir() -> io::Result<PathBuf> {
    let custom = SETTINGS.with(|s| s.borrow().string("DownloadDirectory", "").to_owned());
    let path = if !custom.trim().is_empty() {
        PathBuf::from(custom.trim())
    } else {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))?
            .join("CodexUsageOverlayNative/downloads")
    };
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn spawn_analysis(hub: &mut HubState, kind: AnalysisKind) {
    hub.analysis_kind = kind;
    hub.first_line = 0;
    hub.analysis_busy = true;
    hub.analysis_text = "正在读取本地真实 Codex 用量记录…".to_owned();
    let tx = hub.tx.clone();
    thread::spawn(move || {
        let result = if cfg!(test) {
            Ok("测试模式：已接入本地分析接口".to_owned())
        } else {
            match kind {
                AnalysisKind::Days7 => analytics::native(7),
                AnalysisKind::Days30 => analytics::native(30),
                AnalysisKind::DailyTokens => usage::daily_tokens(),
            }
        };
        let _ = tx.send(Event::AnalysisDone { kind, result });
    });
}

fn spawn_product_task(hub: &mut HubState, product: usize, download: bool) {
    if hub.cards[product].busy {
        return;
    }
    let destination = if download {
        match download_dir() {
            Ok(dir) => Some(dir),
            Err(err) => {
                hub.cards[product].is_error = true;
                hub.cards[product].status = format!("目录无效：{err}");
                return;
            }
        }
    } else {
        None
    };
    hub.cards[product].busy = true;
    hub.cards[product].is_error = false;
    hub.cards[product].confirm_install = false;
    hub.cards[product].status = if download {
        "正在连接下载…".to_owned()
    } else {
        "正在检查版本…".to_owned()
    };
    let tx = hub.tx.clone();
    thread::spawn(move || {
        let progress_tx = tx.clone();
        let outcome = update::run_with_progress(product, destination.as_deref(), |progress| {
            let _ = progress_tx.send(Event::Progress { product, progress });
        })
        .map_err(|e| e.to_string());
        let _ = tx.send(Event::ProductDone {
            product,
            result: outcome,
        });
    });
}

fn spawn_install(hub: &mut HubState, product: usize) {
    let Some(artifact) = hub.cards[product].artifact.clone() else {
        return;
    };
    if !hub.cards[product].confirm_install {
        hub.cards[product].confirm_install = true;
        hub.cards[product].status = "再点「确认装」立即执行安装".to_owned();
        return;
    }
    hub.cards[product].busy = true;
    hub.cards[product].confirm_install = false;
    hub.cards[product].status = "正在调用系统安装…".to_owned();
    let defer = hub.defer_install;
    let cleanup = hub.cleanup_after;
    let tx = hub.tx.clone();
    thread::spawn(move || {
        let result = (|| -> io::Result<String> {
            if crate::switch_plan::fingerprint(&artifact.path)? != artifact.sha256 {
                return Err(io::Error::other("下载文件在校验后发生变化"));
            }
            let report = msix::deploy(&artifact.path, defer)?;
            if cleanup
                && !report.deferred
                && crate::switch_plan::fingerprint(&artifact.path)
                    .is_ok_and(|hash| hash == artifact.sha256)
                && let Err(error) = std::fs::remove_file(&artifact.path)
            {
                return Ok(format!("{report} · 保留文件（{error}）"));
            }
            Ok(report.to_string())
        })();
        let message = result
            .unwrap_or_else(|error| format!("未安装 · {} · {error}", artifact.path.display()));
        let _ = tx.send(Event::DeployDone { product, message });
    });
}

/// 渲染整张带 16px 抗锯齿圆角与透明外角的 32bpp 预乘画布。
fn render_canvas(window: HWND) -> Option<Canvas> {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(window, &mut client);
    }
    let w = client.right - client.left;
    let h = client.bottom - client.top;
    let mut canvas = Canvas::new(w, h)?;

    let mut theme = ThemeSpec::current();
    let mut dpi = 96i32;
    HUB.with(|slot| {
        if let Some(hub) = slot.borrow().as_ref() {
            dpi = hub.dpi;
            if let Some(dark) = hub.theme_override {
                theme.dark = dark;
            }
        }
    });
    canvas.fill_backdrop(theme);

    HUB.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(hub) = guard.as_mut() else {
            return;
        };
        let dpi = hub.dpi;
        let s = |v: i32| v * dpi / 96;
        let mut hits = std::mem::take(&mut hub.hits);
        hits.clear();
        let rainbow_on = SETTINGS.with(|cfg| cfg.borrow().flag("RainbowTextEnabled", true));

        // 1. 紧凑 38px 无边框液态玻璃顶栏（七彩渐变标题 + UTC+8 时钟 + 4 枚 24px 玻璃圆珠）
        hub.title_bar = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: s(38),
        };
        canvas.draw_brand_logo(s(12), s(9), s(20));
        let title_rect = RECT {
            left: s(38),
            top: s(8),
            right: s(194),
            bottom: s(30),
        };
        if rainbow_on {
            canvas.draw_rainbow_text(title_rect, "Codex 用量与更新助手", s(13), 500, DT_LEFT, theme.dark);
        } else {
            canvas.draw_text_single_line(
                title_rect,
                "Codex 用量与更新助手",
                s(13),
                500,
                theme.ink_primary(),
                DT_LEFT,
                false,
            );
        }
        canvas.draw_text_single_line(
            RECT {
                left: s(194),
                top: s(9),
                right: s(238),
                bottom: s(29),
            },
            concat!("v", env!("CARGO_PKG_VERSION")),
            s(10),
            500,
            if theme.dark { 0xfb923c } else { 0xea580c },
            DT_LEFT,
            true,
        );
        canvas.draw_text_single_line(
            RECT {
                left: s(242),
                top: s(9),
                right: s(362),
                bottom: s(29),
            },
            &hub.clock,
            s(10),
            500,
            theme.ink_muted(),
            DT_LEFT,
            true,
        );

        // 顶栏右侧 4 枚 24×24 精致玻璃圆珠（深浅 / 材质 / 最小化 / 关闭）
        let orb_sz = s(24);
        let orb_y = s(7);
        let orb_gap = s(6);
        let orb_specs = [
            (Hit::ToggleToneOrb, 0u8),
            (Hit::ToggleSurfaceOrb, 1u8),
            (Hit::Minimize, 2u8),
            (Hit::Close, 3u8),
        ];
        let mut ox = w - s(12) - (orb_sz * 4 + orb_gap * 3);
        for (hit, kind) in orb_specs {
            let rect = RECT {
                left: ox,
                top: orb_y,
                right: ox + orb_sz,
                bottom: orb_y + orb_sz,
            };
            canvas.draw_top_orb(rect, kind, hub.hovered == Some(hit), theme);
            hits.push(HitRect { hit, rect });
            ox += orb_sz + orb_gap;
        }

        // 2. 内凹 28px 液态玻璃三段式分段槽（外观设置 | 应用下载 | 用量分析）
        let seg_box = RECT {
            left: s(12),
            top: s(42),
            right: w - s(12),
            bottom: s(70),
        };
        canvas.fill_round_rect_styled(
            seg_box,
            s(14) as f32,
            if theme.dark { 0x0e1524 } else { 0xc4d6eb },
            if theme.dark { 196 } else { 142 },
            if theme.dark { 0x4e6c94 } else { 0x8ea9cc },
            148,
            0,
            theme.mode != SurfaceMode::Solid,
        );
        let inner_pad = s(3);
        let tab_w = (seg_box.right - seg_box.left - inner_pad * 2) / 3;
        for (i, (tab, label)) in [
            (Tab::Settings, "外观设置"),
            (Tab::Downloads, "应用下载"),
            (Tab::Usage, "用量分析"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = RECT {
                left: seg_box.left + inner_pad + (i as i32) * tab_w,
                top: seg_box.top + inner_pad,
                right: seg_box.left + inner_pad + ((i as i32) + 1) * tab_w,
                bottom: seg_box.bottom - inner_pad,
            };
            let hit = Hit::Tab(tab);
            let active = hub.tab == tab;
            let hovered = hub.hovered == Some(hit);
            if active {
                canvas.fill_round_rect_styled(
                    rect,
                    s(11) as f32,
                    if theme.dark { 0x364d74 } else { 0xffffff },
                    if theme.dark { 238 } else { 248 },
                    if theme.dark { 0x84c2f8 } else { 0x92b0d4 },
                    190,
                    if theme.mode == SurfaceMode::Solid {
                        0
                    } else if theme.dark {
                        52
                    } else {
                        110
                    },
                    false,
                );
                let bar = RECT {
                    left: rect.left + s(48),
                    top: rect.bottom - s(2),
                    right: rect.right - s(48),
                    bottom: rect.bottom,
                };
                canvas.fill_round_rect(
                    bar,
                    1.0,
                    if theme.dark { 0xfb923c } else { 0xea580c },
                    235,
                    0,
                    0,
                );
            } else if hovered {
                canvas.fill_round_rect(
                    rect,
                    s(11) as f32,
                    if theme.dark { 0x22324d } else { 0xf4f9ff },
                    135,
                    0,
                    0,
                );
            }
            if rainbow_on {
                canvas.draw_rainbow_text(
                    rect,
                    label,
                    s(12),
                    400,
                    DT_CENTER,
                    theme.dark,
                );
            } else {
                canvas.draw_text_single_line(
                    rect,
                    label,
                    s(12),
                    400,
                    if active {
                        theme.ink_primary()
                    } else {
                        theme.ink_secondary()
                    },
                    DT_CENTER,
                    false,
                );
            }
            hits.push(HitRect { hit, rect });
        }

        // 3. 主体区域（紧凑零浪费：top=76..h-10）
        let body = RECT {
            left: s(12),
            top: s(76),
            right: w - s(12),
            bottom: h - s(10),
        };
        match hub.tab {
            Tab::Usage => paint_usage_tab(&mut canvas, hub, body, theme, dpi, &mut hits),
            Tab::Downloads => paint_downloads_tab(&mut canvas, hub, body, theme, dpi, &mut hits),
            Tab::Settings => paint_settings_tab(&mut canvas, hub, body, theme, dpi, &mut hits),
        }

        hub.hits = hits;
    });

    // 关键：16px 抗锯齿真圆角裁切（四角外像素 alpha=0）+ 1px 双层棱镜闭合圆角描边 + 真实液态玻璃半透明层级
    let liquid_glass = SETTINGS.with(|cfg| cfg.borrow().string("Theme", glass::THEME) == glass::THEME);
    unsafe { GdiFlush(); }
    canvas.apply_rounded_window_mask(16.0 * dpi as f32 / 96.0, theme, liquid_glass);
    Some(canvas)
}

/// 将 16px 抗锯齿圆角画布实时呈现到分层窗口。
fn present_window(window: HWND) {
    if let Some(canvas) = render_canvas(window) {
        let _ = canvas.present_layered(window);
    }
}

/// 导出 32bpp 预乘 ARGB 像素快照（保留四角 alpha=0 透明通道，供预览导出与单测验证）。
pub fn render_bgra_snapshot(window: HWND) -> Option<(i32, i32, Vec<u32>)> {
    let canvas = render_canvas(window)?;
    Some((canvas.width, canvas.height, canvas.copy_bgra_pixels()))
}

fn paint(window: HWND, target_dc: HDC) {
    if let Some(canvas) = render_canvas(window) {
        canvas.present_to(target_dc);
    }
}

fn parse_caption_parts(caption: &str) -> (String, String, String, String, String, String) {
    let mut plan = "Codex".to_owned();
    let mut five_h = "待刷新".to_owned();
    let mut weekly = "待刷新".to_owned();
    let mut voucher = "—".to_owned();
    let mut tokens = "—".to_owned();
    let mut notes = Vec::new();
    for (idx, raw) in caption.split(['|', '\n']).map(str::trim).enumerate() {
        if let Some(v) = raw.strip_prefix("5H：") {
            five_h = v.to_owned();
        } else if let Some(v) = raw.strip_prefix("周：") {
            weekly = v.to_owned();
        } else if let Some(v) = raw.strip_prefix("重置券：") {
            voucher = v.to_owned();
        } else if let Some(v) = raw.strip_prefix("累计 Token：") {
            tokens = v.to_owned();
        } else if idx == 0 && caption.contains("5H：") {
            plan = raw.to_owned();
        } else if !raw.is_empty() {
            notes.push(raw);
        }
    }
    let note = if notes.is_empty() {
        "实时同步 · 东八区 (UTC+8)".to_owned()
    } else {
        notes.join(" · ")
    };
    (plan, five_h, weekly, voucher, tokens, note)
}

fn extract_percent(raw: &str) -> Option<f32> {
    let first = raw.split_whitespace().next()?;
    let num = first.strip_suffix('%')?.parse::<f32>().ok()?;
    Some((num / 100.0).clamp(0.0, 1.0))
}

fn paint_usage_tab(
    canvas: &mut Canvas,
    hub: &mut HubState,
    body: RECT,
    theme: ThemeSpec,
    dpi: i32,
    hits: &mut Vec<HitRect>,
) {
    let s = |v: i32| v * dpi / 96;
    let (plan, five_h, weekly, voucher, tokens, note) = parse_caption_parts(&hub.caption);

    // 顶部两张紧凑 86px 高 L2 玻璃额度卡
    let gap = s(8);
    let half_w = (body.right - body.left - gap) / 2;
    let card_h = s(86);
    for (rect, title, raw, sub) in [
        (
            RECT {
                left: body.left,
                top: body.top,
                right: body.left + half_w,
                bottom: body.top + card_h,
            },
            "5 小时剩余额度",
            five_h.as_str(),
            "短周期对话与代码生成额度",
        ),
        (
            RECT {
                left: body.left + half_w + gap,
                top: body.top,
                right: body.right,
                bottom: body.top + card_h,
            },
            "本周剩余额度",
            weekly.as_str(),
            "7 天滚动额度 · 东八区重置",
        ),
    ] {
        canvas.fill_glass_card(rect, s(12) as f32, theme, true);
        let (main_val, reset_hint) = raw
            .split_once(' ')
            .map_or((raw, None), |(v, r)| (v, Some(r)));
        let pct = extract_percent(raw);
        let is_low = pct.is_some_and(|p| p <= 0.20);

        canvas.draw_text_single_line(
            RECT {
                left: rect.left + s(12),
                top: rect.top + s(8),
                right: rect.right - s(108),
                bottom: rect.top + s(24),
            },
            title,
            s(11),
            500,
            theme.ink_secondary(),
            DT_LEFT,
            false,
        );
        if let Some(reset) = reset_hint {
            let pill = RECT {
                left: rect.right - s(112),
                top: rect.top + s(7),
                right: rect.right - s(10),
                bottom: rect.top + s(24),
            };
            canvas.fill_round_rect(
                pill,
                s(8) as f32,
                if theme.dark { 0x182b45 } else { 0xe5f0fb },
                215,
                if theme.dark { 0x3b5880 } else { 0xb2cbe6 },
                150,
            );
            canvas.draw_text_single_line(
                pill,
                &format!("重置 {reset}"),
                s(9),
                500,
                theme.ink_secondary(),
                DT_CENTER,
                true,
            );
        }
        let val_rect = RECT {
            left: rect.left + s(12),
            top: rect.top + s(24),
            right: rect.right - s(12),
            bottom: rect.top + s(54),
        };
        let rainbow_on = SETTINGS.with(|c| c.borrow().flag("RainbowTextEnabled", true));
        if rainbow_on && !is_low {
            canvas.draw_rainbow_text(val_rect, main_val, s(20), 500, DT_LEFT, theme.dark);
        } else {
            canvas.draw_text_single_line(
                val_rect,
                main_val,
                s(20),
                500,
                if is_low {
                    theme.danger()
                } else {
                    theme.ink_primary()
                },
                DT_LEFT,
                pct.is_some(),
            );
        }
        let bar_rect = RECT {
            left: rect.left + s(12),
            top: rect.top + s(58),
            right: rect.right - s(12),
            bottom: rect.top + s(64),
        };
        let ratio = pct.unwrap_or(if main_val.contains("无限制") { 1.0 } else { 0.0 });
        canvas.draw_progress_bar(bar_rect, ratio, theme);
        canvas.draw_text_single_line(
            RECT {
                left: rect.left + s(12),
                top: rect.top + s(67),
                right: rect.right - s(12),
                bottom: rect.bottom - s(4),
            },
            sub,
            s(10),
            400,
            theme.ink_muted(),
            DT_LEFT,
            false,
        );
    }

    // 中部 36px 实时摘要条
    let summary_rect = RECT {
        left: body.left,
        top: body.top + card_h + s(7),
        right: body.right,
        bottom: body.top + card_h + s(43),
    };
    canvas.fill_glass_card(summary_rect, s(10) as f32, theme, false);

    let refresh_btn = RECT {
        left: summary_rect.right - s(76),
        top: summary_rect.top + s(6),
        right: summary_rect.right - s(8),
        bottom: summary_rect.bottom - s(6),
    };
    canvas.draw_button(
        refresh_btn,
        "立即刷新",
        true,
        false,
        hub.hovered == Some(Hit::RefreshUsage),
        false,
        theme,
        dpi,
    );
    hits.push(HitRect {
        hit: Hit::RefreshUsage,
        rect: refresh_btn,
    });

    canvas.draw_text_single_line(
        RECT {
            left: summary_rect.left + s(12),
            top: summary_rect.top + s(4),
            right: refresh_btn.left - s(8),
            bottom: summary_rect.bottom - s(4),
        },
        &format!("套餐 {plan}  ·  重置券 {}  ·  累计 {}  ·  {note}",
            voucher.split('·').next().unwrap_or_default().trim(),
            tokens.split('（').next().unwrap_or_default().trim()),
        s(11),
        400,
        theme.ink_primary(),
        DT_LEFT,
        false,
    );

    // 底部真实本地用量与 Token 分析卡（100% 真实数据，零假数字）
    let analysis_rect = RECT {
        left: body.left,
        top: summary_rect.bottom + s(7),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_glass_card(analysis_rect, s(12) as f32, theme, true);

    canvas.draw_text_single_line(
        RECT {
            left: analysis_rect.left + s(12),
            top: analysis_rect.top + s(8),
            right: analysis_rect.left + s(210),
            bottom: analysis_rect.top + s(32),
        },
        "用量与 Token 统计",
        s(12),
        500,
        theme.ink_primary(),
        DT_LEFT,
        false,
    );

    if !hub.analysis_busy && hub.analysis_kind != AnalysisKind::DailyTokens {
        canvas.draw_text_single_line(
            RECT { left:analysis_rect.left+s(164), top:analysis_rect.top+s(8),
                right:analysis_rect.right-s(224), bottom:analysis_rect.top+s(32) },
            "条长按组内最高值计算", s(10), 400, theme.ink_muted(), DT_RIGHT, false);
    }
    let mut ax = analysis_rect.right - s(10) - s(208);
    for (kind, label, bw) in [
        (AnalysisKind::Days7, "7 天", s(56)),
        (AnalysisKind::Days30, "30 天", s(60)),
        (AnalysisKind::DailyTokens, "每日 Token", s(82)),
    ] {
        let rect = RECT {
            left: ax,
            top: analysis_rect.top + s(8),
            right: ax + bw,
            bottom: analysis_rect.top + s(32),
        };
        let hit = Hit::Analysis(kind);
        canvas.draw_button(
            rect,
            label,
            false,
            hub.analysis_kind == kind,
            hub.hovered == Some(hit),
            hub.analysis_busy,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
        ax += bw + s(5);
    }

    let text_box = RECT {
        left: analysis_rect.left + s(10),
        top: analysis_rect.top + s(38),
        right: analysis_rect.right - s(10),
        bottom: analysis_rect.bottom - s(10),
    };
    canvas.fill_round_rect(
        text_box,
        s(8) as f32,
        if theme.dark { 0x101828 } else { 0xf4f8fd },
        if theme.dark { 220 } else { 205 },
        if theme.dark { 0x2c4060 } else { 0xc3d5ea },
        150,
    );

    let display = if hub.analysis_text.is_empty() {
        "正在读取 Codex 用量…"
    } else {
        &hub.analysis_text
    };
    let row_h = s(18);
    let visible = ((text_box.bottom - text_box.top - s(10)) / row_h).max(1) as usize;
    let rows: Vec<_> = display.lines().filter(|line| !line.is_empty()).collect();
    hub.scroll_limit = rows.len().saturating_sub(visible);
    hub.first_line = hub.first_line.min(hub.scroll_limit);
    if hub.scroll_limit > 0 {
        let h = text_box.bottom - text_box.top - s(14);
        let size = (h * visible as i32 / rows.len() as i32).max(s(12));
        let y = text_box.top + s(7) + (h-size) * hub.first_line as i32 / hub.scroll_limit as i32;
        canvas.fill_round_rect(RECT { left:text_box.right-s(7), right:text_box.right-s(4),
            top:y, bottom:y+size }, 1.5, theme.ink_muted(), 130, 0, 0);
    }
    let mut peak = 0.0_f32;
    for (idx, line) in rows.iter().take(hub.first_line + visible).enumerate() {
        // The analytics rows are sorted within each group. Reset the scale on
        // every section header so credits, turns and tokens are never mixed.
        let metric = line.rsplit_once("   ").and_then(|(label, n)| {
            n.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| (label,n,v))
        });
        if metric.is_none() { peak = 0.0; }
        if let Some((_,_,value)) = metric { peak = peak.max(value); }
        if idx < hub.first_line { continue; }
        let top = text_box.top + s(5) + (idx-hub.first_line) as i32 * row_h;
        let row = RECT { left:text_box.left+s(12), top, right:text_box.right-s(15), bottom:top+row_h };
        if let Some((label, n, value)) = metric {
            canvas.draw_text_single_line(RECT { right:row.left+s(194), ..row },
                label, s(11), 400, theme.ink_secondary(), DT_LEFT, true);
            let chart = RECT { left:row.left+s(200), right:row.right-s(106),
                top:top+s(7), bottom:top+s(11) };
            if hub.analysis_kind != AnalysisKind::DailyTokens && peak > 0.0 {
                canvas.draw_progress_bar(chart, value/peak, theme);
            }
            canvas.draw_text_single_line(RECT { left:chart.right+s(5), ..row },
                n, s(11), 400, theme.ink_primary(), DT_RIGHT, true);
        } else {
            canvas.draw_text_single_line(row, line, s(11), 400, theme.ink_primary(), DT_LEFT, false);
        }
    }
}

fn paint_downloads_tab(
    canvas: &mut Canvas,
    hub: &HubState,
    body: RECT,
    theme: ThemeSpec,
    dpi: i32,
    hits: &mut Vec<HitRect>,
) {
    let s = |v: i32| v * dpi / 96;

    // 顶部 34px 紧凑操作条
    let toolbar = RECT {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + s(34),
    };
    canvas.fill_glass_card(toolbar, s(10) as f32, theme, false);

    let btn_top = toolbar.top + s(5);
    let btn_bot = toolbar.bottom - s(5);
    let mut x = toolbar.left + s(6);
    for (hit, label, bw, primary, active) in [
        (Hit::CheckAll, "全部检查", s(68), true, false),
        (Hit::OpenDir, "下载目录", s(64), false, false),
        (Hit::ToggleDefer, "延后安装", s(64), false, hub.defer_install),
        (Hit::ToggleCleanup, "装后清理", s(64), false, hub.cleanup_after),
    ] {
        let rect = RECT {
            left: x,
            top: btn_top,
            right: x + bw,
            bottom: btn_bot,
        };
        canvas.draw_button(
            rect,
            label,
            primary,
            active,
            hub.hovered == Some(hit),
            false,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
        x += bw + s(5);
    }

    let mut rx = toolbar.right - s(6);
    for (hit, label, bw) in [
        (
            Hit::RollbackSelf,
            if hub.confirm_self == Some(Hit::RollbackSelf) {
                "确认回退"
            } else {
                "回退"
            },
            s(64),
        ),
        (
            Hit::UpdateSelf,
            if hub.confirm_self == Some(Hit::UpdateSelf) {
                "确认更新"
            } else {
                "更新助手"
            },
            s(64),
        ),
        (Hit::CheckSelf, "检查助手", s(64)),
    ] {
        let rect = RECT {
            left: rx - bw,
            top: btn_top,
            right: rx,
            bottom: btn_bot,
        };
        canvas.draw_button(
            rect,
            label,
            false,
            hub.confirm_self == Some(hit),
            hub.hovered == Some(hit),
            false,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
        rx -= bw + s(5);
    }

    // 5 张 52px 纤巧珠宝盒产品卡片
    let mut cy = toolbar.bottom + s(6);
    let card_h = s(52);
    let card_gap = s(5);
    for &product_idx in &DISPLAY_ORDER {
        let info = products::info(product_idx);
        let card = &hub.cards[product_idx];
        let card_rect = RECT {
            left: body.left,
            top: cy,
            right: body.right,
            bottom: cy + card_h,
        };
        canvas.fill_glass_card(card_rect, s(12) as f32, theme, true);

        let name_left = card_rect.left + s(10);
        let btn_area_left = card_rect.right - s(206);

        canvas.draw_text_single_line(
            RECT {
                left: name_left,
                top: card_rect.top + s(5),
                right: name_left + s(134),
                bottom: card_rect.top + s(23),
            },
            info.label,
            s(12),
            500,
            theme.ink_primary(),
            DT_LEFT,
            false,
        );

        let badge = RECT {
            left: name_left + s(136),
            top: card_rect.top + s(6),
            right: btn_area_left - s(8),
            bottom: card_rect.top + s(22),
        };
        let badge_text = if let Some(remote) = &card.remote {
            format!("{} -> {}", card.installed, remote)
        } else {
            card.installed.clone()
        };
        canvas.fill_round_rect(
            badge,
            s(8) as f32,
            if theme.dark { 0x182b45 } else { 0xe5f0fb },
            210,
            if theme.dark { 0x3b5880 } else { 0xb5cde8 },
            145,
        );
        canvas.draw_text_single_line(
            badge,
            &badge_text,
            s(9),
            500,
            theme.ink_secondary(),
            DT_CENTER,
            true,
        );

        if let Some(progress) = &card.progress {
            let ratio = progress.total.filter(|&t| t > 0)
                .map_or(0.0, |t| progress.downloaded as f32 / t as f32);
            canvas.draw_progress_bar(
                RECT {
                    left: name_left,
                    top: card_rect.top + s(26),
                    right: btn_area_left - s(10),
                    bottom: card_rect.top + s(31),
                },
                ratio,
                theme,
            );
            canvas.draw_text_single_line(
                RECT {
                    left: name_left,
                    top: card_rect.top + s(32),
                    right: btn_area_left - s(10),
                    bottom: card_rect.bottom - s(3),
                },
                &card.status,
                s(9),
                500,
                theme.accent(),
                DT_LEFT,
                true,
            );
        } else {
            let status_col = if card.is_error {
                theme.danger()
            } else if card.artifact.is_some() {
                theme.success()
            } else {
                theme.ink_muted()
            };
            canvas.draw_text_single_line(
                RECT {
                    left: name_left,
                    top: card_rect.top + s(25),
                    right: btn_area_left - s(8),
                    bottom: card_rect.bottom - s(4),
                },
                &format!("{} · {}", info.subtitle, card.status),
                s(10),
                400,
                status_col,
                DT_LEFT,
                false,
            );
        }

        // 右侧 4 枚纤巧 24px 单行胶囊操作键
        let btn_y = card_rect.top + (card_h - s(24)) / 2;
        let btn_h = s(24);
        let mut bx = btn_area_left;
        for (hit, label, bw, primary, disabled) in [
            (Hit::CardCheck(product_idx), "检查", s(44), false, card.busy),
            (
                Hit::CardDownload(product_idx),
                if card.progress.is_some() { "下载中" } else { "下载" },
                s(48),
                true,
                card.busy,
            ),
            (
                Hit::CardInstall(product_idx),
                if card.confirm_install { "确认" } else { "安装" },
                s(44),
                false,
                card.busy || card.artifact.is_none(),
            ),
            (Hit::CardStore(product_idx), "商店", s(46), false, false),
        ] {
            let rect = RECT {
                left: bx,
                top: btn_y,
                right: bx + bw,
                bottom: btn_y + btn_h,
            };
            canvas.draw_button(
                rect,
                label,
                primary,
                card.confirm_install && matches!(hit, Hit::CardInstall(_)),
                hub.hovered == Some(hit),
                disabled,
                theme,
                dpi,
            );
            hits.push(HitRect { hit, rect });
            bx += bw + s(4);
        }

        cy += card_h + card_gap;
    }

    // 底部紧致状态栏
    let footer = RECT {
        left: body.left,
        top: cy + s(1),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_glass_card(footer, s(9) as f32, theme, false);

    let mid = (footer.top + footer.bottom) / 2;
    canvas.draw_text_single_line(
        RECT { left: footer.left + s(10), top: mid - s(17), right: footer.right - s(100), bottom: mid - s(1) },
        &hub.footer_time, s(10), 400, theme.ink_muted(), DT_LEFT, true,
    );
    let reset_btn = RECT {
        left: footer.right - s(84),
        top: mid - s(12),
        right: footer.right - s(12),
        bottom: mid + s(12),
    };
    canvas.draw_button(
        reset_btn,
        "默认目录",
        false,
        false,
        hub.hovered == Some(Hit::ResetDir),
        false,
        theme,
        dpi,
    );
    hits.push(HitRect {
        hit: Hit::ResetDir,
        rect: reset_btn,
    });

    canvas.draw_text_single_line(
        RECT {
            left: footer.left + s(10),
            top: mid,
            right: reset_btn.left - s(8),
            bottom: mid + s(17),
        },
        &hub.footer_status,
        s(10),
        500,
        theme.ink_secondary(),
        DT_LEFT,
        false,
    );
}

fn paint_settings_tab(
    canvas: &mut Canvas,
    hub: &HubState,
    body: RECT,
    theme: ThemeSpec,
    dpi: i32,
    hits: &mut Vec<HitRect>,
) {
    let s = |v: i32| v * dpi / 96;
    let (
        font_name,
        cur_theme,
        rainbow_on,
        realtime,
        reset_notify,
        pos,
        refresh,
        title_font,
        inside_font,
        two_lines,
        capsule,
        context_on,
    ) = SETTINGS.with(|cfg| {
        let cfg = cfg.borrow();
        (
            cfg.string("FontName", "Microsoft YaHei UI").to_owned(),
            cfg.string("Theme", glass::THEME).to_owned(),
            cfg.flag("RainbowTextEnabled", true),
            cfg.flag("RealtimeGlass", true),
            cfg.flag("ResetNotificationsEnabled", true),
            cfg.string("DisplayPosition", "TitleBar").to_owned(),
            cfg.refresh(),
            cfg.string("TitleBarFontSize", "12.0")
                .parse::<f32>()
                .unwrap_or(12.0),
            cfg.string("ComposerInsideFontSize", "7.2")
                .parse::<f32>()
                .unwrap_or(7.2),
            cfg.string("ComposerInsideLayout", "OneLine") == "TwoLines",
            cfg.string("BottomCapsuleStyle", "Rounded")
                .to_owned(),
            cfg.flag("ContextStripEnabled", false),
        )
    });

    // 主设置液态玻璃卡片（精确呼应原版 rainbow-text-expanded.png 紧凑矩阵）
    let card = RECT {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.bottom - s(112),
    };
    canvas.fill_glass_card(card, s(12) as f32, theme, true);

    let lx = card.left + s(12);
    let lw = s(60);
    let rx = lx + lw;
    let rw = card.right - s(12) - rx;
    let row_h = s(24);
    let mut y = card.top + s(10);

    // 1. 字体行
    draw_row_label(canvas, lx, y, lw, row_h, "字体", theme, dpi);
    let font_box = RECT {
        left: rx,
        top: y,
        right: rx + rw,
        bottom: y + row_h,
    };
    canvas.fill_round_rect(
        font_box,
        s(12) as f32,
        if theme.dark { 0x1b2a42 } else { 0xeaf3fb },
        215,
        if theme.dark { 0x3b5273 } else { 0xbcd2e8 },
        160,
    );
    if rainbow_on {
        canvas.draw_rainbow_text(font_box, &format!("‹   {font_name}   ›"), s(11), 400, DT_CENTER, theme.dark);
    } else {
        canvas.draw_text_single_line(
            font_box,
            &format!("‹   {font_name}   ›"),
            s(11),
            400,
            theme.ink_primary(),
            DT_CENTER,
            false,
        );
    }

    // 2. 外观行（含液态玻璃 + 原版经典 7 款）
    y += s(30);
    draw_row_label(canvas, lx, y, lw, row_h, "外观", theme, dpi);
    let themes = [
        (8usize, "液态玻璃"),
        (0, "彩字"),
        (1, "荧光蓝"),
        (2, "磨砂"),
        (3, "渐变橙"),
        (4, "渐变粉"),
        (5, "轻盈白"),
        (7, "深海"),
    ];
    let usable = rw - s(4) * 7;
    for (i, (theme_idx, label)) in themes.into_iter().enumerate() {
        let i = i as i32;
        let tx = rx + i * usable / 8 + i * s(4);
        let rect = RECT {
            left: tx,
            top: y,
            right: rx + (i + 1) * usable / 8 + i * s(4),
            bottom: y + row_h,
        };
        let active = crate::THEMES
            .get(theme_idx)
            .is_some_and(|(key, _)| *key == cur_theme);
        let hit = Hit::Theme(theme_idx);
        canvas.draw_rainbow_button(
            rect,
            label,
            false,
            active,
            hub.hovered == Some(hit),
            false,
            rainbow_on,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
    }

    // 3. 彩字 / 折射 / 自动刷新行
    y += s(30);
    draw_row_label(canvas, lx, y, lw, row_h, "光学特效", theme, dpi);
    let mut ox = rx;
    for (hit, label, active, bw) in [
        (
            Hit::ToggleRainbow,
            if rainbow_on { "七彩字：开" } else { "七彩字：关" },
            rainbow_on,
            s(94),
        ),
        (
            Hit::ToggleRealtime,
            if realtime { "实时折射：开" } else { "实时折射：关" },
            realtime,
            s(102),
        ),
        (
            Hit::ToggleContext,
            if context_on { "上下文：开" } else { "上下文：关" },
            context_on,
            s(90),
        ),
    ] {
        let rect = RECT {
            left: ox,
            top: y,
            right: ox + bw,
            bottom: y + row_h,
        };
        canvas.draw_rainbow_button(
            rect,
            label,
            false,
            active,
            hub.hovered == Some(hit),
            false,
            rainbow_on,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
        ox += bw + s(6);
    }
    // 右侧自动刷新步进器
    let ref_x = card.right - s(12) - s(166);
    draw_row_label(canvas, ref_x, y, s(56), row_h, "自动刷新", theme, dpi);
    let rm = RECT { left: ref_x + s(56), top: y, right: ref_x + s(80), bottom: y + row_h };
    let rv = RECT { left: ref_x + s(82), top: y, right: ref_x + s(138), bottom: y + row_h };
    let rp = RECT { left: ref_x + s(140), top: y, right: ref_x + s(164), bottom: y + row_h };
    canvas.draw_rainbow_button(rm, "-", false, false, hub.hovered == Some(Hit::RefreshMinus), false, rainbow_on, theme, dpi);
    canvas.fill_round_rect(rv, s(10) as f32, if theme.dark { 0x162438 } else { 0xeaf3fb }, 215, if theme.dark { 0x385073 } else { 0xbbd0e8 }, 155);
    if rainbow_on {
        canvas.draw_rainbow_text(rv, &format!("{refresh} 秒"), s(11), 400, DT_CENTER, theme.dark);
    } else {
        canvas.draw_text_single_line(rv, &format!("{refresh} 秒"), s(11), 400, theme.ink_primary(), DT_CENTER, true);
    }
    canvas.draw_rainbow_button(rp, "+", false, false, hub.hovered == Some(Hit::RefreshPlus), false, rainbow_on, theme, dpi);
    hits.push(HitRect { hit: Hit::RefreshMinus, rect: rm });
    hits.push(HitRect { hit: Hit::RefreshPlus, rect: rp });

    // 4. 显示位置行（3 等宽胶囊）
    y += s(30);
    draw_row_label(canvas, lx, y, lw, row_h, "显示位置", theme, dpi);
    let pos_w = (rw - s(8)) / 3;
    for (i, (hit, label, active)) in [
        (Hit::PosTop, "顶部任务栏", pos.eq_ignore_ascii_case("TitleBar")),
        (Hit::PosInside, "聊天对话框内", pos.eq_ignore_ascii_case("ComposerInside")),
        (Hit::PosBelow, "聊天对话框下面", pos.eq_ignore_ascii_case("ComposerBelow")),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = RECT {
            left: rx + (i as i32) * (pos_w + s(4)),
            top: y,
            right: rx + (i as i32) * (pos_w + s(4)) + pos_w,
            bottom: y + row_h,
        };
        canvas.draw_rainbow_button(rect, label, false, active, hub.hovered == Some(hit), false, rainbow_on, theme, dpi);
        hits.push(HitRect { hit, rect });
    }

    // 5. 字号行（顶 / 内）+ 用量排版（一行概览 / 两行详情）
    y += s(30);
    draw_row_label(canvas, lx, y, lw, row_h, "字号排版", theme, dpi);
    let stepper = |canvas: &mut Canvas, hits: &mut Vec<HitRect>, sx: i32, sy: i32, minus: Hit, plus: Hit, val: &str| {
        let m = RECT { left: sx, top: sy, right: sx + s(24), bottom: sy + row_h };
        let v = RECT { left: sx + s(26), top: sy, right: sx + s(94), bottom: sy + row_h };
        let p = RECT { left: sx + s(96), top: sy, right: sx + s(120), bottom: sy + row_h };
        canvas.draw_rainbow_button(m, "-", false, false, hub.hovered == Some(minus), false, rainbow_on, theme, dpi);
        canvas.fill_round_rect(v, s(10) as f32, if theme.dark { 0x162438 } else { 0xeaf3fb }, 215, if theme.dark { 0x385073 } else { 0xbbd0e8 }, 155);
        if rainbow_on {
            canvas.draw_rainbow_text(v, val, s(11), 400, DT_CENTER, theme.dark);
        } else {
            canvas.draw_text_single_line(v, val, s(11), 400, theme.ink_primary(), DT_CENTER, true);
        }
        canvas.draw_rainbow_button(p, "+", false, false, hub.hovered == Some(plus), false, rainbow_on, theme, dpi);
        hits.push(HitRect { hit: minus, rect: m });
        hits.push(HitRect { hit: plus, rect: p });
    };
    stepper(canvas, hits, rx, y, Hit::FontMinus, Hit::FontPlus, &format!("顶 {:.1}", title_font));
    stepper(canvas, hits, rx + s(126), y, Hit::InsideFontMinus, Hit::InsideFontPlus, &format!("内 {:.1}", inside_font));
    let lay_x = rx + s(256);
    let lay_w = (card.right - s(12) - lay_x - s(4)) / 2;
    for (i, (hit, label, active)) in [
        (Hit::LayoutOneLine, "一行概览", !two_lines),
        (Hit::LayoutTwoLines, "两行详情", two_lines),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = RECT {
            left: lay_x + (i as i32) * (lay_w + s(4)),
            top: y,
            right: lay_x + (i as i32) * (lay_w + s(4)) + lay_w,
            bottom: y + row_h,
        };
        canvas.draw_rainbow_button(rect, label, false, active, hub.hovered == Some(hit), false, rainbow_on, theme, dpi);
        hits.push(HitRect { hit, rect });
    }

    // 6. 胶囊风格行（圆角 / 小圆角 / 无胶囊 —— 3 等宽大胶囊，对齐原版！）
    y += s(30);
    draw_row_label(canvas, lx, y, lw, row_h, "胶囊风格", theme, dpi);
    for (i, (hit, label, active)) in [
        (Hit::CapsuleRounded, "圆角", capsule == "Rounded"),
        (Hit::CapsuleSmall, "小圆角", capsule == "SmallRoundedRectangle"),
        (Hit::CapsuleNone, "无胶囊", capsule == "TextOnly"),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = RECT {
            left: rx + (i as i32) * (pos_w + s(4)),
            top: y,
            right: rx + (i as i32) * (pos_w + s(4)) + pos_w,
            bottom: y + row_h,
        };
        canvas.draw_rainbow_button(rect, label, false, active, hub.hovered == Some(hit), false, rainbow_on, theme, dpi);
        hits.push(HitRect { hit, rect });
    }

    // 7. TIBO RADAR 状态卡（通透冰青蓝液态玻璃特调卡 + 发光微点 + 提醒开关）
    let radar_rect = RECT {
        left: card.left + s(12),
        top: y + s(32),
        right: card.right - s(12),
        bottom: card.bottom - s(10),
    };
    canvas.fill_round_rect_styled(
        radar_rect,
        s(10) as f32,
        if theme.dark { 0x102c3a } else { 0xc9e8ee },
        if theme.dark { 210 } else { 188 },
        if theme.dark { 0x4ca2b8 } else { 0x7ec0cf },
        185,
        if theme.mode == SurfaceMode::Solid {
            0
        } else if theme.dark {
            42
        } else {
            84
        },
        false,
    );
    let radar_center = (radar_rect.top + radar_rect.bottom) / 2;
    let dot_r = s(3).max(3);
    let dot_rect = RECT {
        left: radar_rect.left + s(12),
        top: radar_center - s(13),
        right: radar_rect.left + s(12) + dot_r * 2,
        bottom: radar_center - s(13) + dot_r * 2,
    };
    canvas.fill_round_rect(
        dot_rect,
        dot_r as f32,
        if reset_notify {
            if theme.dark { 0x34d399 } else { 0x059669 }
        } else if theme.dark {
            0x64748b
        } else {
            0x94a3b8
        },
        245,
        0xffffff,
        140,
    );
    let notify_btn = RECT {
        left: radar_rect.right - s(84),
        top: radar_center - s(13),
        right: radar_rect.right - s(10),
        bottom: radar_center + s(13),
    };
    canvas.draw_button(
        notify_btn,
        if reset_notify { "提醒 开" } else { "提醒 关" },
        false,
        reset_notify,
        hub.hovered == Some(Hit::ToggleResetNotify),
        false,
        theme,
        dpi,
    );
    hits.push(HitRect {
        hit: Hit::ToggleResetNotify,
        rect: notify_btn,
    });
    canvas.draw_text_single_line(
        RECT {
            left: radar_rect.left + s(24),
            top: radar_center - s(20),
            right: notify_btn.left - s(8),
            bottom: radar_center,
        },
        "TIBO RADAR · 重置信号监测 · 非官方",
        s(12),
        500,
        if theme.dark { 0x9de6f5 } else { 0x0e4f63 },
        DT_LEFT,
        false,
    );
    canvas.draw_text_single_line(
        RECT {
            left: radar_rect.left + s(24),
            top: radar_center,
            right: notify_btn.left - s(8),
            bottom: radar_center + s(20),
        },
        &hub.caption.split('|').map(str::trim)
            .find(|v| v.contains("已重置") || v.contains("预计") || v.contains("预告"))
            .map_or_else(|| "暂无重置信号 · 东八区 UTC+8".to_owned(),
                         |v| format!("{v} · 东八区 UTC+8")),
        s(10),
        400,
        if theme.dark { 0x7bc2d4 } else { 0x2b6b7d },
        DT_LEFT,
        false,
    );

    // 8. 底部原版「拾玖说跨境AI」黑金圆标 + 恒定七彩渐变字署名 + 操作胶囊行
    let brand_card = RECT {
        left: body.left,
        top: card.bottom + s(8),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_glass_card(brand_card, s(12) as f32, theme, false);

    let logo_sz = s(48);
    let brand_mid = (brand_card.top + brand_card.bottom) / 2;
    canvas.draw_brand_circle_logo(brand_card.left + s(12), brand_mid - logo_sz / 2, logo_sz);
    let btx = brand_card.left + s(68);
    canvas.draw_rainbow_text(
        RECT { left: btx, top: brand_mid - s(28), right: btx + s(220), bottom: brand_mid - s(10) },
        "公众号：拾玖说跨境AI",
        s(12),
        500,
        DT_LEFT,
        theme.dark,
    );
    canvas.draw_rainbow_text(
        RECT { left: btx, top: brand_mid - s(9), right: btx + s(220), bottom: brand_mid + s(9) },
        concat!("作者：拾玖Blues · v", env!("CARGO_PKG_VERSION")),
        s(11),
        400,
        DT_LEFT,
        theme.dark,
    );
    canvas.draw_text_single_line(
        RECT { left: btx, top: brand_mid + s(10), right: btx + s(240), bottom: brand_mid + s(28) },
        &format!("{}  ·  {}  ·  UTC+8", if theme.dark { "深海极光" } else { "银冰珍珠" }, theme.mode.label()),
        s(9),
        400,
        theme.ink_muted(),
        DT_LEFT,
        false,
    );

    // 底部右侧操作胶囊：使用指引 | 退出工具 | 关闭
    let foot_y = brand_mid - s(13);
    let foot_h = s(26);
    let mut fx = brand_card.right - s(12);
    for (hit, label, bw, primary) in [
        (Hit::Close, "关闭", s(60), true),
        (Hit::ExitApp, "退出工具", s(76), false),
        (Hit::OpenGuide, "使用指引", s(76), false),
    ] {
        let rect = RECT {
            left: fx - bw,
            top: foot_y,
            right: fx,
            bottom: foot_y + foot_h,
        };
        canvas.draw_rainbow_button(
            rect,
            label,
            primary,
            false,
            hub.hovered == Some(hit),
            false,
            rainbow_on && !primary,
            theme,
            dpi,
        );
        hits.push(HitRect { hit, rect });
        fx -= bw + s(6);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row_label(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    theme: ThemeSpec,
    dpi: i32,
) {
    let s = |v: i32| v * dpi / 96;
    canvas.draw_text_single_line(
        RECT {
            left: x,
            top: y,
            right: x + w - s(4),
            bottom: y + h,
        },
        label,
        s(11),
        400,
        theme.ink_secondary(),
        DT_LEFT,
        false,
    );
}

fn handle_click(hit: Hit) {
    let mut need_refresh_owner: Option<HWND> = None;
    let mut need_guide_owner: Option<HWND> = None;
    let mut form_to_present: Option<HWND> = None;

    HUB.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(hub) = guard.as_mut() else {
            return;
        };
        if !matches!(hit, Hit::UpdateSelf | Hit::RollbackSelf) {
            hub.confirm_self = None;
        }
        match hit {
            Hit::ToggleToneOrb => {
                hub.theme_override = None;
                let cur_dark = ThemeSpec::current().dark;
                let next = if cur_dark { "Light" } else { "Dark" };
                SETTINGS.with(|s| s.borrow_mut().set("GlassThemeTone", next));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ToggleSurfaceOrb => {
                let cur = SETTINGS.with(|s| s.borrow().string("GlassMode", "Balanced").to_owned());
                let next = match SurfaceMode::from_setting(&cur) {
                    SurfaceMode::Balanced => "Crystal",
                    SurfaceMode::Crystal => "Solid",
                    SurfaceMode::Solid => "Balanced",
                };
                SETTINGS.with(|s| s.borrow_mut().set("GlassMode", next));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::Minimize => unsafe {
                let form = hub.form;
                drop(guard);
                ShowWindow(form, SW_HIDE);
                return;
            },
            Hit::Close => {
                // 1:1 复刻原版：点击关闭/× 仅缩回系统托盘，绝不杀死主助手进程
                let form = hub.form;
                drop(guard);
                hide_to_tray(form);
                return;
            }
            Hit::Tab(tab) => {
                hub.tab = tab;
                if tab == Tab::Usage && hub.analysis_text.is_empty() && !hub.analysis_busy {
                    spawn_analysis(hub, hub.analysis_kind);
                }
            }
            Hit::RefreshUsage => {
                REFRESH.set(true);
                RADAR_REFRESH.set(true);
                if !hub.analysis_busy {
                    spawn_analysis(hub, hub.analysis_kind);
                }
            }
            Hit::Analysis(kind) => {
                if !hub.analysis_busy {
                    spawn_analysis(hub, kind);
                }
            }
            Hit::ToggleDefer => {
                hub.defer_install = !hub.defer_install;
                SETTINGS.with(|s| s.borrow_mut().set("UpdaterDeferInstall", hub.defer_install));
            }
            Hit::ToggleCleanup => {
                hub.cleanup_after = !hub.cleanup_after;
                SETTINGS.with(|s| s.borrow_mut().set("UpdaterCleanup", hub.cleanup_after));
            }
            Hit::OpenDir => match download_dir() {
                Ok(dir) => unsafe {
                    ShellExecuteW(
                        hub.form,
                        wide("open").as_ptr(),
                        wide(dir.as_os_str()).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                },
                Err(e) => hub.footer_status = format!("打开目录失败：{e}"),
            },
            Hit::ResetDir => {
                SETTINGS.with(|s| s.borrow_mut().set("DownloadDirectory", ""));
                hub.footer_status = format!(
                    "已恢复默认目录：{}",
                    download_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
                hub.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CheckAll => {
                for &idx in &DISPLAY_ORDER {
                    spawn_product_task(hub, idx, false);
                }
                hub.footer_status = "正在批量检查全部 5 个产品…".to_owned();
                hub.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CardCheck(idx) => spawn_product_task(hub, idx, false),
            Hit::CardDownload(idx) => spawn_product_task(hub, idx, true),
            Hit::CardInstall(idx) => spawn_install(hub, idx),
            Hit::CardStore(idx) => {
                let ok = products::open_page(hub.form, idx);
                hub.footer_status = if ok {
                    format!("已唤起 {} 官方页面", products::info(idx).label)
                } else {
                    format!("无法唤起 {} 官方页面", products::info(idx).label)
                };
                hub.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CheckSelf => {
                let tx = hub.tx.clone();
                hub.footer_status = "正在检查助手更新…".to_owned();
                hub.footer_time = glass_ui::now_cst_hms();
                thread::spawn(move || {
                    let msg = self_update::check().unwrap_or_else(|e| format!("检查失败：{e}"));
                    let _ = tx.send(Event::SelfCheck(msg));
                });
            }
            Hit::UpdateSelf => {
                if hub.confirm_self != Some(Hit::UpdateSelf) {
                    hub.confirm_self = Some(Hit::UpdateSelf);
                    hub.footer_status = "再点「确认更新」下载并重启助手".to_owned();
                    hub.footer_time = glass_ui::now_cst_hms();
                } else {
                    hub.confirm_self = None;
                    let tx = hub.tx.clone();
                    hub.footer_status = "正在执行助手更新…".to_owned();
                    thread::spawn(move || {
                        let _ = tx.send(Event::SelfUpdate(self_update::queue(false)));
                    });
                }
            }
            Hit::RollbackSelf => {
                if hub.confirm_self != Some(Hit::RollbackSelf) {
                    hub.confirm_self = Some(Hit::RollbackSelf);
                    hub.footer_status = "再点「确认回退」恢复上一版本".to_owned();
                    hub.footer_time = glass_ui::now_cst_hms();
                } else {
                    hub.confirm_self = None;
                    let tx = hub.tx.clone();
                    hub.footer_status = "正在回退到上一版本…".to_owned();
                    thread::spawn(move || {
                        let _ = tx.send(Event::SelfUpdate(self_update::queue(true)));
                    });
                }
            }
            Hit::ToneAuto | Hit::ToneLight | Hit::ToneDark => {
                hub.theme_override = None;
                let val = match hit {
                    Hit::ToneLight => "Light",
                    Hit::ToneDark => "Dark",
                    _ => "Auto",
                };
                SETTINGS.with(|s| s.borrow_mut().set("GlassThemeTone", val));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ModeBalanced | Hit::ModeCrystal | Hit::ModeSolid => {
                let val = match hit {
                    Hit::ModeCrystal => "Crystal",
                    Hit::ModeSolid => "Solid",
                    _ => "Balanced",
                };
                SETTINGS.with(|s| s.borrow_mut().set("GlassMode", val));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::Theme(idx) => {
                if let Some((key, _)) = crate::THEMES.get(idx) {
                    SETTINGS.with(|s| {
                        let mut cfg = s.borrow_mut();
                        cfg.set("Theme", *key);
                        if *key == "RainbowText" || *key == glass::THEME {
                            cfg.set("RainbowTextEnabled", true);
                        }
                    });
                    need_refresh_owner = Some(hub.owner);
                }
            }
            Hit::ToggleRainbow => {
                SETTINGS.with(|s| {
                    let next = !s.borrow().flag("RainbowTextEnabled", true);
                    s.borrow_mut().set("RainbowTextEnabled", next);
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ToggleRealtime => {
                SETTINGS.with(|s| {
                    let next = !s.borrow().flag("RealtimeGlass", true);
                    s.borrow_mut().set("RealtimeGlass", next);
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ToggleMotion => {
                SETTINGS.with(|s| {
                    let next = !s.borrow().flag("ReduceMotion", false);
                    s.borrow_mut().set("ReduceMotion", next);
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ToggleResetNotify => {
                SETTINGS.with(|s| {
                    let next = !s.borrow().flag("ResetNotificationsEnabled", true);
                    s.borrow_mut().set("ResetNotificationsEnabled", next);
                });
            }
            Hit::PosTop | Hit::PosInside | Hit::PosBelow => {
                let val = match hit {
                    Hit::PosInside => "ComposerInside",
                    Hit::PosBelow => "ComposerBelow",
                    _ => "TitleBar",
                };
                SETTINGS.with(|s| s.borrow_mut().set("DisplayPosition", val));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::RefreshMinus | Hit::RefreshPlus => {
                SETTINGS.with(|s| {
                    let mut cfg = s.borrow_mut();
                    let cur = cfg.refresh() as i64;
                    let next = if hit == Hit::RefreshPlus {
                        (cur + 5).min(300)
                    } else {
                        (cur - 5).max(10)
                    };
                    cfg.set("RefreshSeconds", next);
                });
                REFRESH.set(true);
            }
            Hit::FontMinus | Hit::FontPlus => {
                let delta = if hit == Hit::FontPlus { 0.5 } else { -0.5 };
                SETTINGS.with(|s| {
                    let mut cfg = s.borrow_mut();
                    let cur = cfg
                        .string("TitleBarFontSize", "12.0")
                        .parse::<f32>()
                        .unwrap_or(12.0);
                    let next = (cur + delta).clamp(8.0, 16.0);
                    cfg.set("TitleBarFontSize", format!("{next:.1}"));
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::InsideFontMinus | Hit::InsideFontPlus => {
                let delta = if hit == Hit::InsideFontPlus { 0.4 } else { -0.4 };
                SETTINGS.with(|s| {
                    let mut cfg = s.borrow_mut();
                    let cur = cfg
                        .string("ComposerInsideFontSize", "7.2")
                        .parse::<f32>()
                        .unwrap_or(7.2);
                    let next = (cur + delta).clamp(6.0, 12.0);
                    cfg.set("ComposerInsideFontSize", format!("{next:.1}"));
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::LayoutOneLine | Hit::LayoutTwoLines => {
                let val = if hit == Hit::LayoutTwoLines {
                    "TwoLines"
                } else {
                    "OneLine"
                };
                SETTINGS.with(|s| s.borrow_mut().set("ComposerInsideLayout", val));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::CapsuleRounded | Hit::CapsuleSmall | Hit::CapsuleNone => {
                let val = match hit {
                    Hit::CapsuleRounded => "Rounded",
                    Hit::CapsuleNone => "TextOnly",
                    _ => "SmallRoundedRectangle",
                };
                SETTINGS.with(|s| s.borrow_mut().set("BottomCapsuleStyle", val));
                need_refresh_owner = Some(hub.owner);
            }
            Hit::ToggleContext => {
                SETTINGS.with(|s| {
                    let next = !s.borrow().flag("ContextStripEnabled", false);
                    s.borrow_mut().set("ContextStripEnabled", next);
                });
                need_refresh_owner = Some(hub.owner);
            }
            Hit::OpenGuide => {
                need_guide_owner = Some(if !hub.owner.is_null() {
                    hub.owner
                } else {
                    hub.form
                });
            }
            Hit::ExitApp => unsafe {
                let (owner, form) = (hub.owner, hub.form);
                drop(guard);
                if owner.is_null() {
                    DestroyWindow(form);
                } else {
                    PostMessageW(owner, crate::WM_EXIT_APP, 0, 0);
                }
                return;
            },
        }

        let theme = ThemeSpec::current();
        glass_ui::apply_frameless_dwm(hub.form, theme.dark);
        form_to_present = Some(hub.form);
    });

    if let Some(form) = form_to_present {
        present_window(form);
    }

    if let Some(owner) = need_refresh_owner
        && !owner.is_null()
    {
        backdrop::reset(owner);
        glass_layer::purge();
        glass::refresh_windows(owner);
        backdrop::redraw(owner);
    }
    if let Some(owner) = need_guide_owner {
        panels::guide(owner);
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        crate::WM_OPEN_HUB => {
            HUB.with(|slot| {
                if let Some(hub) = slot.borrow_mut().as_mut() {
                    let tab = Tab::from_usize(wp);
                    hub.tab = tab;
                    if tab == Tab::Usage && hub.analysis_text.is_empty() && !hub.analysis_busy {
                        spawn_analysis(hub, hub.analysis_kind);
                    }
                }
            });
            present_window(window);
            unsafe {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
            0
        }
        WM_DPICHANGED if lp != 0 => {
            let dpi = (wp & 0xffff).clamp(96, 768) as i32;
            let suggested = unsafe { *(lp as *const RECT) };
            HUB.with(|slot| {
                if let Some(hub) = slot.borrow_mut().as_mut() {
                    hub.dpi = dpi;
                    hub.hovered = None;
                }
            });
            unsafe {
                SetWindowPos(window, null_mut(), suggested.left, suggested.top,
                    LOGICAL_W * dpi / 96, LOGICAL_H * dpi / 96, SWP_NOACTIVATE | SWP_NOZORDER);
            }
            present_window(window);
            0
        }
        WM_TIMER => {
            poll();
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let _dc = BeginPaint(window, &mut ps);
            present_window(window);
            EndPaint(window, &ps);
            0
        },
        WM_PRINTCLIENT => {
            paint(window, wp as HDC);
            1
        }
        WM_CLOSE => {
            hide_to_tray(window);
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            hide_to_tray(window);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16;
            let changed = HUB.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(hub) = guard.as_mut() else { return false };
                if hub.tab != Tab::Usage { return false; }
                let prior = hub.first_line;
                hub.first_line = prior.saturating_add_signed(-3 * delta.signum() as isize)
                    .min(hub.scroll_limit);
                prior != hub.first_line
            });
            if changed { present_window(window); }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp as i16) as i32;
            let y = ((lp >> 16) as i16) as i32;
            let mut changed = false;
            HUB.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(hub) = guard.as_mut() else {
                    return;
                };
                if !hub.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    hub.tracking = unsafe { TrackMouseEvent(&mut tme) != 0 };
                }
                let hit = hub
                    .hits
                    .iter()
                    .find(|item| pt_in_rect(item.rect, x, y))
                    .map(|item| item.hit);
                if hub.hovered != hit {
                    hub.hovered = hit;
                    changed = true;
                }
            });
            if changed {
                present_window(window);
            }
            0
        }
        WM_MOUSELEAVE => {
            let mut changed = false;
            HUB.with(|slot| {
                if let Some(hub) = slot.borrow_mut().as_mut() {
                    hub.tracking = false;
                    if hub.hovered.take().is_some() {
                        changed = true;
                    }
                }
            });
            if changed {
                present_window(window);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as i16) as i32;
            let y = ((lp >> 16) as i16) as i32;
            let drag = HUB.with(|slot| {
                slot.borrow().as_ref().is_some_and(|hub| {
                    pt_in_rect(hub.title_bar, x, y)
                        && !hub.hits.iter().any(|item| pt_in_rect(item.rect, x, y))
                })
            });
            if drag {
                unsafe {
                    ReleaseCapture();
                    SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lp as i16) as i32;
            let y = ((lp >> 16) as i16) as i32;
            let hit = HUB.with(|slot| {
                slot.borrow().as_ref().and_then(|hub| {
                    hub.hits
                        .iter()
                        .find(|item| pt_in_rect(item.rect, x, y))
                        .map(|item| item.hit)
                })
            });
            if let Some(hit) = hit {
                handle_click(hit);
            }
            0
        }
        WM_DESTROY => {
            HUB.with(|slot| { slot.borrow_mut().take(); });
            0
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

#[cfg(test)]
pub fn click_settings_control(form: HWND, theme: Option<usize>) {
    let hit = theme.map_or(Hit::ToggleRealtime, Hit::Theme);
    let rect = HUB.with(|slot| {
        let guard = slot.borrow();
        let hub = guard.as_ref().unwrap();
        assert_eq!(hub.form, form);
        hub.hits.iter().find(|item| item.hit == hit).unwrap().rect
    });
    unsafe {
        let mut client = std::mem::zeroed();
        GetClientRect(form, &mut client);
        assert!(rect.left >= 0 && rect.top > 0 && rect.right <= client.right && rect.bottom <= client.bottom);
        let point = ((rect.left + rect.right)/2) | (((rect.top+rect.bottom)/2)<<16);
        SendMessageW(form, WM_LBUTTONUP, 0, point as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_window_corners_are_fully_transparent_and_smooth() {
        let mut solid = crate::settings::Settings::preview(glass::THEME);
        solid.set("GlassMode", "Solid");
        let prior = SETTINGS.with(|slot| slot.replace(solid));
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let form = open_at(owner, Tab::Settings, Some(96), Some(false)).unwrap();
        let (w, h, pixels) = render_bgra_snapshot(form).expect("应成功导出圆角透明像素");
        let w = w as usize;
        let h = h as usize;
        // 验证四个最外角完全透明 (alpha == 0)，彻底杜绝 90° 尖直角
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            let a = (pixels[y * w + x] >> 24) & 0xff;
            assert_eq!(a, 0, "外角 ({x},{y}) 必须完全透明 alpha=0，实际={a}");
        }
        // 验证窗口中心不透明，且左上角 16px 圆角区域存在抗锯齿过渡像素
        let center_a = (pixels[(h / 2) * w + (w / 2)] >> 24) & 0xff;
        assert_eq!(center_a, 255, "窗口中心必须完全不透明");
        let mut aa_pixels = 0usize;
        for y in 0..20 {
            for x in 0..20 {
                let a = (pixels[y * w + x] >> 24) & 0xff;
                if a > 0 && a < 255 {
                    aa_pixels += 1;
                }
            }
        }
        SETTINGS.with(|slot| slot.replace(prior));
        assert!(aa_pixels >= 8, "左上角圆角弧线应具有平滑抗锯齿过渡像素");
        unsafe {
            DestroyWindow(form);
            DestroyWindow(owner);
        }
    }

    #[test]
    fn liquid_glass_hub_has_real_translucent_interior_and_solid_fallback() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let prior = SETTINGS.with(|slot| slot.replace(crate::settings::Settings::preview(glass::THEME)));

        let sample_center = |mode: &str, dark: bool| -> (u32, u32, [u32; 4]) {
            SETTINGS.with(|slot| {
                let mut cfg = crate::settings::Settings::preview(glass::THEME);
                cfg.set("GlassMode", mode);
                cfg.set("GlassThemeTone", if dark { "Dark" } else { "Light" });
                slot.replace(cfg);
            });
            let form = open_at(owner, Tab::Settings, Some(96), Some(dark)).unwrap();
            let (w, h, pixels) = render_bgra_snapshot(form).unwrap();
            unsafe {
                DestroyWindow(form);
            }
            let wu = w as usize;
            let hu = h as usize;
            let corners = [
                (pixels[0] >> 24) & 0xff,
                (pixels[wu - 1] >> 24) & 0xff,
                (pixels[(hu - 1) * wu] >> 24) & 0xff,
                (pixels[(hu - 1) * wu + (wu - 1)] >> 24) & 0xff,
            ];
            let center = pixels[(hu / 2) * wu + (wu / 2)];
            let ca = (center >> 24) & 0xff;
            let lum = ((center >> 16) & 0xff) + ((center >> 8) & 0xff) + (center & 0xff);
            (ca, lum, corners)
        };

        let (bal_a, light_lum, bal_corners) = sample_center("Balanced", false);
        let (cry_a, _, cry_corners) = sample_center("Crystal", false);
        let (sol_a, _, sol_corners) = sample_center("Solid", false);
        let (dark_a, dark_lum, dark_corners) = sample_center("Balanced", true);

        SETTINGS.with(|slot| slot.replace(prior));
        unsafe {
            DestroyWindow(owner);
        }

        for corners in [bal_corners, cry_corners, sol_corners, dark_corners] {
            assert_eq!(corners, [0, 0, 0, 0], "四个最外角必须始终保持 alpha=0");
        }
        assert!(
            (200..=248).contains(&bal_a),
            "液态玻璃清透平衡档内部必须具备真实半透明层级 (alpha={bal_a})"
        );
        assert!(
            cry_a < bal_a,
            "高透晶莹档应比清透平衡档更通透 (crystal={cry_a}, balanced={bal_a})"
        );
        assert_eq!(sol_a, 255, "纯净模式必须退回 255 不透明无障碍高对比降级");
        assert!(
            (200..=248).contains(&dark_a) && dark_lum < light_lum,
            "深海极光深色档应保持半透明且亮度显著低于银冰浅色 (dark_lum={dark_lum}, light_lum={light_lum})"
        );
    }

    #[test]
    fn material_orb_cycles_through_all_three_surfaces() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let prior = SETTINGS.with(|slot| slot.replace(crate::settings::Settings::preview(glass::THEME)));
        let form = open_at(owner, Tab::Settings, Some(96), None).unwrap();
        for expected in ["Crystal", "Solid", "Balanced"] {
            handle_click(Hit::ToggleSurfaceOrb);
            SETTINGS.with(|cfg| assert_eq!(cfg.borrow().string("GlassMode", ""), expected));
        }
        unsafe { DestroyWindow(form); DestroyWindow(owner); }
        SETTINGS.with(|slot| slot.replace(prior));
    }

    #[test]
    fn dpi_transition_rebuilds_bounds_and_escape_preserves_the_hub() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let form = open_at(owner, Tab::Settings, Some(96), Some(false)).unwrap();
        unsafe {
            for dpi in [120, 144, 96] {
                let pos = RECT { left: -32000, top: -32000, right: -31000, bottom: -31000 };
                SendMessageW(form, WM_DPICHANGED, dpi as usize, (&raw const pos) as isize);
                let mut rect = std::mem::zeroed();
                GetClientRect(form, &mut rect);
                assert_eq!((rect.right, rect.bottom), (LOGICAL_W*dpi/96, LOGICAL_H*dpi/96));
                HUB.with(|slot| {
                    let state = slot.borrow();
                    let hits = &state.as_ref().unwrap().hits;
                    for (i,a) in hits.iter().enumerate() {
                        for b in &hits[i+1..] {
                            let mut intersection = std::mem::zeroed();
                            assert_eq!(IntersectRect(&mut intersection, &a.rect, &b.rect), 0,
                                "overlapping targets {:?} {:?}", a.hit, b.hit);
                        }
                    }
                });
            }
            SendMessageW(form, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            assert_eq!(IsWindowVisible(form), 0);
            assert_ne!(IsWindow(form), 0);
            DestroyWindow(form);
            DestroyWindow(owner);
        }
    }

    #[test]
    fn closing_hub_hides_to_tray_without_destroying_host_process() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        let form = open_at(owner, Tab::Settings, Some(96), Some(false)).unwrap();
        unsafe {
            SendMessageW(form, WM_CLOSE, 0, 0);
            assert_ne!(IsWindow(form), 0, "关窗缩回托盘后窗口句柄应继续存活");
            assert_eq!(IsWindowVisible(form), 0, "关窗后面板应隐藏缩回托盘");
            DestroyWindow(form);
            DestroyWindow(owner);
        }
    }

    #[test]
    fn compact_unified_hub_fits_all_three_tabs_at_all_dpis_without_fake_data() {
        const {
            assert!(LOGICAL_W <= 620 && LOGICAL_H <= 480);
        }
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        for dpi in [96, 120, 144, 192] {
            for tab in [Tab::Usage, Tab::Downloads, Tab::Settings] {
                let form = open_at(owner, tab, Some(dpi), Some(false)).unwrap();
                let mut client: RECT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetClientRect(form, &mut client);
                }
                let dc = unsafe { CreateCompatibleDC(null_mut()) };
                paint(form, dc);
                unsafe {
                    DeleteDC(dc);
                }
                HUB.with(|slot| {
                    let guard = slot.borrow();
                    let hub = guard.as_ref().unwrap();
                    assert_eq!(hub.tab, tab);
                    assert!(
                        !hub.analysis_text.contains("GPT-5.4-Codex")
                            && !hub.analysis_text.contains("148 次"),
                        "严禁包含写死假数据"
                    );
                    assert!(
                        hub.hits.iter().any(|h| h.hit == Hit::Tab(Tab::Usage))
                            && hub.hits.iter().any(|h| h.hit == Hit::Tab(Tab::Downloads))
                            && hub.hits.iter().any(|h| h.hit == Hit::Tab(Tab::Settings)),
                        "顶栏必须包含三段式切换槽"
                    );
                    if tab == Tab::Downloads {
                        assert!(
                            hub.hits
                                .iter()
                                .any(|h| h.hit == Hit::CardDownload(products::MUSE_INDEX)),
                            "应用下载页必须包含 Muse from Meta 下载按钮"
                        );
                    }
                    for item in &hub.hits {
                        assert!(
                            item.rect.left >= 0
                                && item.rect.top >= 0
                                && item.rect.right <= client.right
                                && item.rect.bottom <= client.bottom,
                            "DPI={dpi} tab={tab:?} 控件 {:?} 超出边界",
                            item.hit
                        );
                    }
                });
                unsafe {
                    DestroyWindow(form);
                }
            }
        }
        unsafe {
            DestroyWindow(owner);
        }
    }
}
