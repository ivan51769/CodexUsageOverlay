//! 液态玻璃「应用下载与更新中心」（遵循 `liquid-glass-mirror` 规范）。
//!
//! - 无边框自绘液态玻璃顶栏（品牌 Logo + 版本胶囊 + 东八区时间 + 最小化/关闭液态圆球 + 拖拽移动）；
//! - 5 张 L2 清晰产品卡片：Codex、Muse from Meta (`9PPFK9B2FP5M`)、Claude 官网版、Claude 商店版、Bitwarden；
//! - 卡片内部使用半实色低透明按钮与状态胶囊，杜绝玻璃叠玻璃；
//! - 全部按钮强制单行禁换行（2–4 字短词），支持实时下载进度条、SHA-256 核验与安装状态提示。

use crate::{
    glass_ui::{self, Canvas, ThemeSpec, pt_in_rect},
    products, update, wide,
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

/// 下载中心产品展示顺序：Codex 与 Muse from Meta 置顶展示，保留全部既有产品。
const DISPLAY_ORDER: [usize; 5] = [0, products::MUSE_INDEX, 1, 2, 3];

const LOGICAL_W: i32 = 720;
const LOGICAL_H: i32 = 590;

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

/// 后台任务回传事件。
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
}

/// 单个产品的实时状态。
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

/// 可点击交互区域标识。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Minimize,
    Close,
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
}

struct HitRect {
    hit: Hit,
    rect: RECT,
}

struct Panel {
    form: HWND,
    dpi: i32,
    standalone: bool,
    cards: [CardState; 5],
    rx: Option<mpsc::Receiver<Event>>,
    tx: mpsc::Sender<Event>,
    footer_status: String,
    footer_time: String,
    defer_install: bool,
    cleanup_after: bool,
    confirm_self: Option<Hit>,
    hovered: Option<Hit>,
    tracking: bool,
    hits: Vec<HitRect>,
    title_bar: RECT,
}

pub fn open(owner: HWND) {
    let _ = open_at(owner, cfg!(test).then_some(96));
}

#[allow(dead_code)]
pub fn open_standalone() -> io::Result<()> {
    let Some(hwnd) = open_internal(null_mut(), None, true) else {
        return Err(io::Error::other("无法打开液态玻璃下载中心"));
    };
    unsafe {
        SetTimer(hwnd, 1, 100, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

pub fn open_at(owner: HWND, preview_dpi: Option<i32>) -> Option<HWND> {
    open_internal(owner, preview_dpi, false)
}

fn open_internal(owner: HWND, preview_dpi: Option<i32>, standalone: bool) -> Option<HWND> {
    if let Some(existing) = PANEL.with(|slot| slot.borrow().as_ref().map(|p| p.form)) {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        return Some(existing);
    }
    unsafe {
        let module = GetModuleHandleW(null());
        let class_name = wide("CodexOverlayNativeUpdater");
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
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            ((sw - w) / 2, ((sh - h) / 2).max(32))
        };

        let ex_style = if standalone {
            WS_EX_APPWINDOW
        } else {
            WS_EX_TOOLWINDOW
        };
        let form = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide("应用下载与更新中心 · Codex & Muse").as_ptr(),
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

        let theme = ThemeSpec::current();
        glass_ui::apply_app_icon(form);
        glass_ui::apply_frameless_dwm(form, theme.dark);

        let (tx, rx) = mpsc::channel();
        let (defer_install, cleanup_after) = crate::SETTINGS.with(|s| {
            let s = s.borrow();
            (
                s.flag("UpdaterDeferInstall", true),
                s.flag("UpdaterCleanup", false),
            )
        });

        let mut cards = std::array::from_fn(|i| CardState {
            installed: products::installed_text(i),
            remote: None,
            status: "就绪 · 点击检查更新或下载".to_owned(),
            is_error: false,
            busy: false,
            progress: None,
            artifact: None,
            confirm_install: false,
        });

        // 预览模式下补充真实感状态样例（展示 Codex + Muse from Meta 真实结构）
        if preview {
            cards[0].remote = Some("26.1212.5370.0".to_owned());
            cards[0].status = "发现新版 · 支持 SHA-256 自动核验".to_owned();
            cards[products::MUSE_INDEX].remote = Some("6.22.0.0".to_owned());
            cards[products::MUSE_INDEX].status = "微软商店源就绪 · 可一键下载离线包".to_owned();
        }

        PANEL.with(|slot| {
            *slot.borrow_mut() = Some(Panel {
                form,
                dpi,
                standalone,
                cards,
                rx: Some(rx),
                tx,
                footer_status: format!(
                    "下载目录：{}",
                    download_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| "默认目录".to_owned())
                ),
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
                    bottom: 52 * dpi / 96,
                },
            });
        });

        ShowWindow(form, if preview { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(form);
        Some(form)
    }
}

pub fn poll() {
    PANEL.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(panel) = guard.as_mut() else {
            return;
        };
        let mut changed = false;
        let mut should_quit = false;
        if let Some(rx) = &panel.rx {
            while let Ok(event) = rx.try_recv() {
                changed = true;
                match event {
                    Event::Progress { product, progress } => {
                        if let Some(card) = panel.cards.get_mut(product) {
                            card.status = progress.summary();
                            card.progress = Some(progress);
                        }
                    }
                    Event::ProductDone { product, result } => {
                        if let Some(card) = panel.cards.get_mut(product) {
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
                                    panel.footer_status = format!(
                                        "{} · {}",
                                        products::info(product).label,
                                        item.text
                                    );
                                }
                                Err(err) => {
                                    card.is_error = true;
                                    card.status = err.clone();
                                    panel.footer_status =
                                        format!("{} · {err}", products::info(product).label);
                                }
                            }
                            panel.footer_time = glass_ui::now_cst_hms();
                        }
                    }
                    Event::DeployDone { product, message } => {
                        if let Some(card) = panel.cards.get_mut(product) {
                            card.busy = false;
                            card.installed = products::installed_text(product);
                            card.status = message.clone();
                            card.is_error = message.starts_with("未安装");
                        }
                        panel.footer_status = message;
                        panel.footer_time = glass_ui::now_cst_hms();
                    }
                    Event::SelfCheck(msg) => {
                        panel.footer_status = msg;
                        panel.footer_time = glass_ui::now_cst_hms();
                    }
                    Event::SelfUpdate(res) => match res {
                        Ok(label) => {
                            crate::QUIT_REASON.set("self-update");
                            panel.footer_status = format!("已准备 {label}，助手机制将重新启动");
                            should_quit = true;
                        }
                        Err(err) => {
                            panel.footer_status = format!("助手保持当前版本 · {err}");
                        }
                    },
                }
            }
        }
        if changed {
            unsafe {
                InvalidateRect(panel.form, null(), 0);
            }
        }
        if should_quit {
            unsafe {
                PostQuitMessage(0);
            }
        }
    });
}

fn download_dir() -> io::Result<PathBuf> {
    let custom = crate::SETTINGS
        .with(|s| s.borrow().string("DownloadDirectory", "").to_owned());
    let path = if !custom.is_empty() {
        PathBuf::from(custom)
    } else {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))?
            .join("CodexUsageOverlayNative/downloads")
    };
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn paint(window: HWND, target_dc: HDC) {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(window, &mut client);
    }
    let w = client.right - client.left;
    let h = client.bottom - client.top;
    let Some(mut canvas) = Canvas::new(w, h) else {
        return;
    };
    let theme = ThemeSpec::current();
    canvas.fill_backdrop(theme);

    PANEL.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(panel) = guard.as_mut() else {
            return;
        };
        let dpi = panel.dpi;
        let s = |v: i32| v * dpi / 96;
        let mut hits = Vec::with_capacity(32);

        // 1. 顶部液态玻璃无边框顶栏
        let header_h = s(52);
        panel.title_bar = RECT {
            left: 0,
            top: 0,
            right: w - s(82),
            bottom: header_h,
        };
        canvas.draw_brand_logo(s(16), s(12), s(28));
        canvas.draw_text_single_line(
            RECT {
                left: s(52),
                top: s(10),
                right: s(320),
                bottom: s(34),
            },
            "应用下载与更新中心",
            s(16),
            700,
            theme.ink_primary(),
            DT_LEFT,
            false,
        );
        // 版本胶囊
        let ver_rect = RECT {
            left: s(208),
            top: s(15),
            right: s(266),
            bottom: s(35),
        };
        canvas.fill_round_rect(
            ver_rect,
            s(10) as f32,
            if theme.dark { 0x173a5e } else { 0xdbf0ff },
            235,
            theme.accent(),
            170,
        );
        canvas.draw_text_single_line(
            ver_rect,
            concat!("v", env!("CARGO_PKG_VERSION")),
            s(11),
            600,
            if theme.dark { 0x7dd3fc } else { 0x0369a1 },
            DT_CENTER,
            true,
        );

        // 东八区时间胶囊
        let time_rect = RECT {
            left: w - s(202),
            top: s(14),
            right: w - s(88),
            bottom: s(36),
        };
        canvas.fill_round_rect(
            time_rect,
            s(11) as f32,
            if theme.dark { 0x1c2a40 } else { 0xf0f6fd },
            220,
            if theme.dark { 0x3b5273 } else { 0xc3d6eb },
            165,
        );
        canvas.draw_text_single_line(
            time_rect,
            &glass_ui::now_cst_hm(),
            s(11),
            500,
            theme.ink_secondary(),
            DT_CENTER,
            true,
        );

        // 最小化 & 关闭液态圆球按钮
        let min_rect = RECT {
            left: w - s(76),
            top: s(14),
            right: w - s(48),
            bottom: s(38),
        };
        let close_rect = RECT {
            left: w - s(42),
            top: s(14),
            right: w - s(14),
            bottom: s(38),
        };
        canvas.draw_window_orb(min_rect, false, panel.hovered == Some(Hit::Minimize), theme);
        canvas.draw_window_orb(close_rect, true, panel.hovered == Some(Hit::Close), theme);
        hits.push(HitRect {
            hit: Hit::Minimize,
            rect: min_rect,
        });
        hits.push(HitRect {
            hit: Hit::Close,
            rect: close_rect,
        });

        // 2. 顶部工具栏（L1 紧凑液态条，单行短词按钮）
        let bar_rect = RECT {
            left: s(16),
            top: s(54),
            right: w - s(16),
            bottom: s(98),
        };
        canvas.fill_glass_card(bar_rect, s(14) as f32, theme, true);

        let mut bx = bar_rect.left + s(10);
        let by = bar_rect.top + s(8);
        let bh = s(28);
        for (hit, label, bw, primary, active) in [
            (Hit::CheckAll, "全部检查", s(82), true, false),
            (Hit::OpenDir, "打开目录", s(76), false, false),
            (Hit::CheckSelf, "检查助手", s(76), false, false),
            (Hit::UpdateSelf, "更新助手", s(76), false, panel.confirm_self == Some(Hit::UpdateSelf)),
            (Hit::RollbackSelf, "回退助手", s(76), false, panel.confirm_self == Some(Hit::RollbackSelf)),
        ] {
            let rect = RECT {
                left: bx,
                top: by,
                right: bx + bw,
                bottom: by + bh,
            };
            canvas.draw_button(
                rect,
                label,
                primary,
                active,
                panel.hovered == Some(hit),
                false,
                theme,
                dpi,
            );
            hits.push(HitRect { hit, rect });
            bx += bw + s(8);
        }

        // 右侧两个开关胶囊：退出生效 / 装后清理
        let cleanup_rect = RECT {
            left: bar_rect.right - s(92),
            top: by,
            right: bar_rect.right - s(10),
            bottom: by + bh,
        };
        let defer_rect = RECT {
            left: cleanup_rect.left - s(90),
            top: by,
            right: cleanup_rect.left - s(8),
            bottom: by + bh,
        };
        canvas.draw_button(
            defer_rect,
            if panel.defer_install { "✓ 退出生效" } else { "退出生效" },
            false,
            panel.defer_install,
            panel.hovered == Some(Hit::ToggleDefer),
            false,
            theme,
            dpi,
        );
        canvas.draw_button(
            cleanup_rect,
            if panel.cleanup_after { "✓ 装后清理" } else { "装后清理" },
            false,
            panel.cleanup_after,
            panel.hovered == Some(Hit::ToggleCleanup),
            false,
            theme,
            dpi,
        );
        hits.push(HitRect {
            hit: Hit::ToggleDefer,
            rect: defer_rect,
        });
        hits.push(HitRect {
            hit: Hit::ToggleCleanup,
            rect: cleanup_rect,
        });

        // 3. 五张 L2 清晰产品卡片（Codex + Muse from Meta 置顶）
        let mut cy = s(108);
        let card_h = s(76);
        let card_gap = s(8);
        for &product_idx in &DISPLAY_ORDER {
            let info = products::info(product_idx);
            let card = &panel.cards[product_idx];
            let card_rect = RECT {
                left: s(16),
                top: cy,
                right: w - s(16),
                bottom: cy + card_h,
            };
            canvas.fill_glass_card(card_rect, s(14) as f32, theme, false);

            // 品牌彩色矢量小徽章（半实色，无玻璃叠加）
            let badge_rect = RECT {
                left: card_rect.left + s(12),
                top: card_rect.top + s(16),
                right: card_rect.left + s(52),
                bottom: card_rect.top + s(56),
            };
            canvas.fill_round_rect(
                badge_rect,
                s(11) as f32,
                info.accent_rgb,
                if theme.dark { 225 } else { 235 },
                0xffffff,
                110,
            );
            let glyph = match product_idx {
                0 => "CX",
                products::MUSE_INDEX => "MU",
                1 | 2 => "CL",
                _ => "BW",
            };
            canvas.draw_text_single_line(
                badge_rect,
                glyph,
                s(14),
                700,
                0xffffff,
                DT_CENTER,
                true,
            );

            // 第一行：产品名 + Product ID 胶囊 + 已装版本胶囊 + 远端版本胶囊
            let name_left = badge_rect.right + s(12);
            canvas.draw_text_single_line(
                RECT {
                    left: name_left,
                    top: card_rect.top + s(10),
                    right: name_left + s(155),
                    bottom: card_rect.top + s(32),
                },
                info.label,
                s(14),
                700,
                theme.ink_primary(),
                DT_LEFT,
                false,
            );

            // Product ID 徽章（突出显示 Muse 的 9PPFK9B2FP5M）
            let id_rect = RECT {
                left: name_left + s(134),
                top: card_rect.top + s(12),
                right: name_left + s(238),
                bottom: card_rect.top + s(30),
            };
            canvas.fill_round_rect(
                id_rect,
                s(9) as f32,
                if theme.dark { 0x1a283d } else { 0xeaf2fb },
                225,
                if theme.dark { 0x354b6b } else { 0xc3d6eb },
                150,
            );
            canvas.draw_text_single_line(
                id_rect,
                info.product_id,
                s(10),
                600,
                theme.ink_secondary(),
                DT_CENTER,
                true,
            );

            // 本机已装版本胶囊
            let inst_label = if card.installed == "未安装" {
                "未安装".to_owned()
            } else {
                format!("已装 {}", card.installed)
            };
            let inst_rect = RECT {
                left: id_rect.right + s(6),
                top: card_rect.top + s(12),
                right: id_rect.right + s(140),
                bottom: card_rect.top + s(30),
            };
            let is_installed = card.installed != "未安装" && card.installed != "读取失败";
            canvas.fill_round_rect(
                inst_rect,
                s(9) as f32,
                if is_installed {
                    if theme.dark { 0x12352c } else { 0xdff7ee }
                } else if theme.dark {
                    0x232d3d
                } else {
                    0xedf2f8
                },
                235,
                if is_installed {
                    theme.success()
                } else if theme.dark {
                    0x3d4f69
                } else {
                    0xcad6e6
                },
                145,
            );
            canvas.draw_text_single_line(
                inst_rect,
                &inst_label,
                s(10),
                600,
                if is_installed {
                    theme.success()
                } else {
                    theme.ink_muted()
                },
                DT_CENTER,
                true,
            );

            // 远端版本胶囊（如有）
            if let Some(remote) = &card.remote {
                let rem_rect = RECT {
                    left: inst_rect.right + s(6),
                    top: card_rect.top + s(12),
                    right: (card_rect.right - s(14)).min(inst_rect.right + s(146)),
                    bottom: card_rect.top + s(30),
                };
                if rem_rect.right - rem_rect.left > s(60) {
                    canvas.fill_round_rect(
                        rem_rect,
                        s(9) as f32,
                        if theme.dark { 0x163454 } else { 0xdcf0ff },
                        235,
                        theme.accent(),
                        170,
                    );
                    canvas.draw_text_single_line(
                        rem_rect,
                        &format!("源 {remote}"),
                        s(10),
                        600,
                        if theme.dark { 0x7dd3fc } else { 0x0369a1 },
                        DT_CENTER,
                        true,
                    );
                }
            }

            // 第二行：状态文案或实时下载进度条
            let btn_area_left = card_rect.right - s(248);
            if let Some(prog) = &card.progress {
                let ratio = prog.percent().map_or(0.35, |p| p as f32 / 100.0);
                canvas.draw_progress_bar(
                    RECT {
                        left: name_left,
                        top: card_rect.top + s(38),
                        right: btn_area_left - s(12),
                        bottom: card_rect.top + s(46),
                    },
                    ratio,
                    theme,
                );
                canvas.draw_text_single_line(
                    RECT {
                        left: name_left,
                        top: card_rect.top + s(48),
                        right: btn_area_left - s(12),
                        bottom: card_rect.top + s(66),
                    },
                    &card.status,
                    s(11),
                    500,
                    theme.accent(),
                    DT_LEFT,
                    true,
                );
            } else {
                let status_color = if card.is_error {
                    theme.danger()
                } else if card.artifact.is_some() {
                    theme.success()
                } else {
                    theme.ink_secondary()
                };
                canvas.draw_text_single_line(
                    RECT {
                        left: name_left,
                        top: card_rect.top + s(40),
                        right: btn_area_left - s(10),
                        bottom: card_rect.top + s(62),
                    },
                    &format!("{} · {}", info.subtitle, card.status),
                    s(11),
                    400,
                    status_color,
                    DT_LEFT,
                    false,
                );
            }

            // 右侧 4 枚紧凑单行操作按钮（高度 28px，2-3 字绝不换行）
            let btn_y = card_rect.top + s(38);
            let btn_h = s(28);
            let mut rx = btn_area_left;
            for (hit, label, bw, primary, disabled) in [
                (Hit::CardCheck(product_idx), "检查", s(52), false, card.busy),
                (
                    Hit::CardDownload(product_idx),
                    if card.busy { "下载中" } else { "下载" },
                    s(56),
                    true,
                    card.busy,
                ),
                (
                    Hit::CardInstall(product_idx),
                    if card.confirm_install { "确认装" } else { "安装" },
                    s(56),
                    false,
                    card.busy || card.artifact.is_none(),
                ),
                (Hit::CardStore(product_idx), "商店页", s(60), false, false),
            ] {
                let rect = RECT {
                    left: rx,
                    top: btn_y,
                    right: rx + bw,
                    bottom: btn_y + btn_h,
                };
                canvas.draw_button(
                    rect,
                    label,
                    primary,
                    card.confirm_install && matches!(hit, Hit::CardInstall(_)),
                    panel.hovered == Some(hit),
                    disabled,
                    theme,
                    dpi,
                );
                hits.push(HitRect { hit, rect });
                rx += bw + s(6);
            }

            cy += card_h + card_gap;
        }

        // 4. 底部紧凑状态与目录栏（告别大面积白底 EDIT 框）
        let footer_rect = RECT {
            left: s(16),
            top: cy + s(2),
            right: w - s(16),
            bottom: h - s(14),
        };
        canvas.fill_glass_card(footer_rect, s(12) as f32, theme, false);

        let reset_btn = RECT {
            left: footer_rect.right - s(88),
            top: footer_rect.top + s(8),
            right: footer_rect.right - s(10),
            bottom: footer_rect.bottom - s(8),
        };
        canvas.draw_button(
            reset_btn,
            "默认目录",
            false,
            false,
            panel.hovered == Some(Hit::ResetDir),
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
                left: footer_rect.left + s(12),
                top: footer_rect.top + s(4),
                right: reset_btn.left - s(10),
                bottom: footer_rect.bottom - s(4),
            },
            &format!("[{}] {}", panel.footer_time, panel.footer_status),
            s(11),
            500,
            theme.ink_secondary(),
            DT_LEFT,
            false,
        );

        panel.hits = hits;
    });

    canvas.draw_window_border(theme);
    canvas.present_to(target_dc);
}

fn handle_click(hit: Hit) {
    PANEL.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(panel) = guard.as_mut() else {
            return;
        };
        if !matches!(hit, Hit::UpdateSelf | Hit::RollbackSelf) {
            panel.confirm_self = None;
        }
        match hit {
            Hit::Minimize => unsafe {
                ShowWindow(panel.form, SW_MINIMIZE);
            },
            Hit::Close => unsafe {
                DestroyWindow(panel.form);
            },
            Hit::ToggleDefer => {
                panel.defer_install = !panel.defer_install;
                crate::SETTINGS
                    .with(|s| s.borrow_mut().set("UpdaterDeferInstall", panel.defer_install));
            }
            Hit::ToggleCleanup => {
                panel.cleanup_after = !panel.cleanup_after;
                crate::SETTINGS
                    .with(|s| s.borrow_mut().set("UpdaterCleanup", panel.cleanup_after));
            }
            Hit::OpenDir => match download_dir() {
                Ok(dir) => unsafe {
                    ShellExecuteW(
                        panel.form,
                        wide("open").as_ptr(),
                        wide(dir.as_os_str()).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                },
                Err(e) => {
                    panel.footer_status = format!("打开目录失败：{e}");
                }
            },
            Hit::ResetDir => {
                crate::SETTINGS.with(|s| s.borrow_mut().set("DownloadDirectory", ""));
                panel.footer_status = format!(
                    "已恢复默认目录：{}",
                    download_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
                panel.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CheckAll => {
                for &idx in &DISPLAY_ORDER {
                    spawn_product_task(panel, idx, false);
                }
                panel.footer_status = "正在批量检查全部 5 个产品…".to_owned();
                panel.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CardCheck(idx) => {
                spawn_product_task(panel, idx, false);
            }
            Hit::CardDownload(idx) => {
                spawn_product_task(panel, idx, true);
            }
            Hit::CardInstall(idx) => {
                let Some(card) = panel.cards.get_mut(idx) else {
                    return;
                };
                let Some(artifact) = card.artifact.clone() else {
                    card.status = "请先下载并校验安装包".to_owned();
                    return;
                };
                if !card.confirm_install {
                    card.confirm_install = true;
                    card.status = "再次点击「确认装」开始调用 Windows 安装".to_owned();
                    panel.footer_status = "请再次点击以确认安装已校验包".to_owned();
                    return;
                }
                card.confirm_install = false;
                card.busy = true;
                card.status = "正在请求 Windows 安装…".to_owned();
                let defer = panel.defer_install;
                let cleanup = panel.cleanup_after;
                let tx = panel.tx.clone();
                thread::spawn(move || {
                    let msg = deploy(&artifact, defer, cleanup);
                    let _ = tx.send(Event::DeployDone {
                        product: idx,
                        message: msg,
                    });
                });
            }
            Hit::CardStore(idx) => {
                let ok = products::open_page(panel.form, idx);
                panel.footer_status = if ok {
                    format!("已唤起 {} 官方页面", products::info(idx).label)
                } else {
                    format!("无法唤起 {} 商店页面", products::info(idx).label)
                };
                panel.footer_time = glass_ui::now_cst_hms();
            }
            Hit::CheckSelf => {
                panel.footer_status = "正在检查助手发布通道…".to_owned();
                panel.footer_time = glass_ui::now_cst_hms();
                let tx = panel.tx.clone();
                thread::spawn(move || {
                    let msg = crate::self_update::check().unwrap_or_else(|e| e.to_string());
                    let _ = tx.send(Event::SelfCheck(msg));
                });
            }
            Hit::UpdateSelf | Hit::RollbackSelf => {
                if panel.confirm_self != Some(hit) {
                    panel.confirm_self = Some(hit);
                    panel.footer_status = if hit == Hit::UpdateSelf {
                        "再次点击「更新助手」以确认下载并替换".to_owned()
                    } else {
                        "再次点击「回退助手」以恢复上一已验证版本".to_owned()
                    };
                    panel.footer_time = glass_ui::now_cst_hms();
                    return;
                }
                panel.confirm_self = None;
                panel.footer_status = "正在准备助手可执行文件…".to_owned();
                let rollback = hit == Hit::RollbackSelf;
                let tx = panel.tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(Event::SelfUpdate(crate::self_update::queue(rollback)));
                });
            }
        }
        unsafe {
            InvalidateRect(panel.form, null(), 0);
        }
    });
}

fn spawn_product_task(panel: &mut Panel, product: usize, download: bool) {
    let Some(card) = panel.cards.get_mut(product) else {
        return;
    };
    if card.busy {
        return;
    }
    let dest = if download {
        match download_dir() {
            Ok(dir) => Some(dir),
            Err(e) => {
                card.is_error = true;
                card.status = e.to_string();
                return;
            }
        }
    } else {
        None
    };
    card.busy = true;
    card.is_error = false;
    card.confirm_install = false;
    card.progress = None;
    card.status = if download {
        "正在连接官方分发通道…".to_owned()
    } else {
        "正在检查远端版本…".to_owned()
    };
    let tx = panel.tx.clone();
    thread::spawn(move || {
        let tx_prog = tx.clone();
        let res = update::run_with_progress(product, dest.as_deref(), move |progress| {
            let _ = tx_prog.send(Event::Progress { product, progress });
        })
        .map_err(|e| e.to_string());
        let _ = tx.send(Event::ProductDone {
            product,
            result: res,
        });
    });
}

fn deploy(artifact: &update::Artifact, defer: bool, cleanup: bool) -> String {
    let result = (|| -> io::Result<String> {
        if crate::switch_plan::fingerprint(&artifact.path)? != artifact.sha256 {
            return Err(io::Error::other("下载文件在校验后发生变化"));
        }
        let result = crate::msix::deploy(&artifact.path, defer)?;
        if cleanup
            && !result.deferred
            && crate::switch_plan::fingerprint(&artifact.path)
                .is_ok_and(|hash| hash == artifact.sha256)
            && let Err(error) = std::fs::remove_file(&artifact.path)
        {
            return Ok(format!("{result} · 保留下载文件（{error}）"));
        }
        Ok(result.to_string())
    })();
    result.unwrap_or_else(|error| format!("未安装 · {} · {error}", artifact.path.display()))
}

unsafe extern "system" fn window_proc(
    window: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let dc = unsafe { BeginPaint(window, &mut ps) };
            paint(window, dc);
            unsafe {
                EndPaint(window, &ps);
            }
            0
        }
        WM_PRINT | WM_PRINTCLIENT => {
            paint(window, wp as HDC);
            0
        }
        WM_TIMER => {
            poll();
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            unsafe {
                DestroyWindow(window);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp as i16) as i32;
            let y = ((lp >> 16) as i16) as i32;
            PANEL.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(panel) = guard.as_mut() else {
                    return;
                };
                if !panel.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        TrackMouseEvent(&mut tme);
                    }
                    panel.tracking = true;
                }
                let next = panel
                    .hits
                    .iter()
                    .find(|item| pt_in_rect(item.rect, x, y))
                    .map(|item| item.hit);
                if panel.hovered != next {
                    panel.hovered = next;
                    unsafe {
                        InvalidateRect(window, null(), 0);
                    }
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            PANEL.with(|slot| {
                if let Some(panel) = slot.borrow_mut().as_mut() {
                    panel.tracking = false;
                    if panel.hovered.take().is_some() {
                        unsafe {
                            InvalidateRect(window, null(), 0);
                        }
                    }
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as i16) as i32;
            let y = ((lp >> 16) as i16) as i32;
            let drag = PANEL.with(|slot| {
                slot.borrow().as_ref().is_some_and(|panel| {
                    pt_in_rect(panel.title_bar, x, y)
                        && !panel.hits.iter().any(|item| pt_in_rect(item.rect, x, y))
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
            let hit = PANEL.with(|slot| {
                slot.borrow().as_ref().and_then(|panel| {
                    panel
                        .hits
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
            let standalone = PANEL.with(|slot| {
                slot.borrow_mut()
                    .take()
                    .is_some_and(|panel| panel.standalone)
            });
            if standalone {
                unsafe {
                    PostQuitMessage(0);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liquid_glass_updater_fits_all_controls_at_all_dpis_and_includes_muse() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        for dpi in [96, 120, 192] {
            let form = open_at(owner, Some(dpi)).unwrap();
            let mut client: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(form, &mut client);
            }
            let canvas = Canvas::new(client.right, client.bottom).unwrap();
            unsafe {
                SendMessageW(form, WM_PRINTCLIENT, canvas.width as usize, 0);
            }
            paint(form, unsafe { CreateCompatibleDC(null_mut()) });
            PANEL.with(|slot| {
                let guard = slot.borrow();
                let panel = guard.as_ref().unwrap();
                assert!(
                    panel
                        .hits
                        .iter()
                        .any(|h| h.hit == Hit::CardDownload(products::MUSE_INDEX)),
                    "下载中心应包含 Muse from Meta 下载按钮"
                );
                for item in &panel.hits {
                    assert!(
                        item.rect.left >= 0
                            && item.rect.top >= 0
                            && item.rect.right <= client.right
                            && item.rect.bottom <= client.bottom,
                        "DPI={dpi} 控件 {:?} 超出边界",
                        item.hit
                    );
                }
            });
            unsafe {
                DestroyWindow(form);
            }
        }
        unsafe {
            DestroyWindow(owner);
        }
    }
}
