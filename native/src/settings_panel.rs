//! 液态玻璃图形化设置窗口（遵循 `liquid-glass-mirror` 规范）。
//!
//! - 无边框自定义液态玻璃顶栏（品牌 Logo + 标题 + 东八区时间 + 液态圆球关闭按钮 + 拖拽移动）；
//! - 两大清晰 L2 玻璃卡片：「外观与材质」（明暗外观 / 三档质感 / 经典主题 / 实时折射 / 动效开关）与
//!   「显示与排版」（停靠位置 / 刷新周期 / 字号与透明度 / 行数与胶囊样式）；
//! - 底部快捷入口栏（下载中心 / 每日分析 / 使用引导 / 立即刷新），支持 `--open-settings` 独立唤起。

use crate::{
    REFRESH, SETTINGS, glass,
    glass_ui::{self, Canvas, SurfaceMode, ThemeSpec, pt_in_rect},
    panels, updater_panel, wide,
};
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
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
        WindowsAndMessaging::*,
    },
};

const LOGICAL_W: i32 = 520;
const LOGICAL_H: i32 = 516;

thread_local! {
    static STATE: RefCell<Option<SettingsPanel>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Close,
    ToneAuto,
    ToneLight,
    ToneDark,
    ModeBalanced,
    ModeCrystal,
    ModeSolid,
    Theme(usize),
    ToggleRealtime,
    ToggleMotion,
    PosTop,
    PosInside,
    PosBelow,
    Refresh15,
    Refresh60,
    Refresh300,
    FontMinus,
    FontPlus,
    AlphaMinus,
    AlphaPlus,
    ToggleLines,
    ToggleCapsule,
    ToggleContext,
    OpenDownloads,
    OpenAnalysis,
    OpenGuide,
    RefreshNow,
}

struct HitRect {
    action: Action,
    rect: RECT,
}

struct SettingsPanel {
    form: HWND,
    owner: HWND,
    dpi: i32,
    standalone: bool,
    hovered: Option<Action>,
    tracking: bool,
    hits: Vec<HitRect>,
    title_bar: RECT,
}

#[allow(dead_code)]
pub fn open(owner: HWND) {
    let _ = open_internal(owner, cfg!(test).then_some(96), false);
}

pub fn open_at(owner: HWND, preview_dpi: Option<i32>) -> Option<HWND> {
    open_internal(owner, preview_dpi, false)
}

#[allow(dead_code)]
pub fn open_standalone() -> io::Result<()> {
    let Some(_hwnd) = open_internal(null_mut(), None, true) else {
        return Err(io::Error::other("无法打开液态玻璃设置窗口"));
    };
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn open_internal(owner: HWND, preview_dpi: Option<i32>, standalone: bool) -> Option<HWND> {
    if let Some(existing) = STATE.with(|slot| slot.borrow().as_ref().map(|p| p.form)) {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        return Some(existing);
    }
    unsafe {
        let module = GetModuleHandleW(null());
        let name = wide("CodexOverlayNativeSettings");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: name.as_ptr(),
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

        let form = CreateWindowExW(
            if standalone {
                WS_EX_APPWINDOW
            } else {
                WS_EX_TOOLWINDOW
            },
            name.as_ptr(),
            wide("Codex 用量与液态玻璃设置").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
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

        STATE.with(|slot| {
            *slot.borrow_mut() = Some(SettingsPanel {
                form,
                owner,
                dpi,
                standalone,
                hovered: None,
                tracking: false,
                hits: Vec::new(),
                title_bar: RECT {
                    left: 0,
                    top: 0,
                    right: w - 48 * dpi / 96,
                    bottom: 50 * dpi / 96,
                },
            });
        });

        ShowWindow(form, if preview { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(form);
        Some(form)
    }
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

    let (
        tone,
        mode,
        cur_theme,
        realtime,
        reduce_motion,
        pos,
        refresh,
        font_size,
        opacity,
        two_lines,
        capsule,
        context_on,
    ) = SETTINGS.with(|s| {
        let s = s.borrow();
        (
            s.string("GlassThemeTone", "Auto").to_owned(),
            SurfaceMode::from_setting(s.string("GlassMode", "Balanced")),
            s.string("Theme", glass::THEME).to_owned(),
            s.flag("RealtimeGlass", false),
            s.flag("ReduceMotion", false),
            s.string("DisplayPosition", "TitleBar").to_owned(),
            s.refresh(),
            s.font_size(),
            s.opacity(),
            s.string("ComposerInsideLayout", "OneLine") == "TwoLines",
            s.string("BottomCapsuleStyle", "SmallRoundedRectangle").to_owned(),
            s.flag("ContextStripEnabled", false),
        )
    });

    STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(panel) = guard.as_mut() else {
            return;
        };
        let dpi = panel.dpi;
        let s = |v: i32| v * dpi / 96;
        let mut hits = Vec::with_capacity(40);

        // 1. 液态玻璃无边框顶栏
        panel.title_bar = RECT {
            left: 0,
            top: 0,
            right: w - s(52),
            bottom: s(50),
        };
        canvas.draw_brand_logo(s(16), s(11), s(28));
        canvas.draw_text_single_line(
            RECT {
                left: s(52),
                top: s(10),
                right: s(280),
                bottom: s(34),
            },
            "液态玻璃与显示设置",
            s(15),
            700,
            theme.ink_primary(),
            DT_LEFT,
            false,
        );
        let time_rect = RECT {
            left: w - s(162),
            top: s(13),
            right: w - s(52),
            bottom: s(35),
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
            s(10),
            500,
            theme.ink_secondary(),
            DT_CENTER,
            true,
        );
        let close_rect = RECT {
            left: w - s(42),
            top: s(12),
            right: w - s(14),
            bottom: s(36),
        };
        canvas.draw_window_orb(close_rect, true, panel.hovered == Some(Action::Close), theme);
        hits.push(HitRect {
            action: Action::Close,
            rect: close_rect,
        });

        let mut push_btn = |canvas: &mut Canvas,
                            action: Action,
                            rect: RECT,
                            label: &str,
                            primary: bool,
                            active: bool| {
            canvas.draw_button(
                rect,
                label,
                primary,
                active,
                panel.hovered == Some(action),
                false,
                theme,
                dpi,
            );
            hits.push(HitRect { action, rect });
        };

        // 2. 卡片一：外观与液态玻璃材质
        let card1 = RECT {
            left: s(16),
            top: s(54),
            right: w - s(16),
            bottom: s(258),
        };
        canvas.fill_glass_card(card1, s(16) as f32, theme, false);
        canvas.draw_text_single_line(
            RECT {
                left: card1.left + s(14),
                top: card1.top + s(10),
                right: card1.right - s(14),
                bottom: card1.top + s(30),
            },
            "外观与液态玻璃材质",
            s(13),
            700,
            theme.ink_primary(),
            DT_LEFT,
            false,
        );

        // 明暗外观分段
        let row_y1 = card1.top + s(38);
        let seg_w = (card1.right - card1.left - s(44)) / 3;
        for (i, (act, lbl, on)) in [
            (Action::ToneAuto, "跟随系统", tone == "Auto"),
            (Action::ToneLight, "冰川浅色", tone == "Light"),
            (Action::ToneDark, "深海深色", tone == "Dark"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card1.left + s(14) + i as i32 * (seg_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: row_y1,
                    right: x + seg_w,
                    bottom: row_y1 + s(30),
                },
                lbl,
                false,
                on,
            );
        }

        // 三档质感分段
        let row_y2 = row_y1 + s(38);
        for (i, (act, m)) in [
            (Action::ModeBalanced, SurfaceMode::Balanced),
            (Action::ModeCrystal, SurfaceMode::Crystal),
            (Action::ModeSolid, SurfaceMode::Solid),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card1.left + s(14) + i as i32 * (seg_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: row_y2,
                    right: x + seg_w,
                    bottom: row_y2 + s(30),
                },
                m.label(),
                false,
                mode == m,
            );
        }

        // 实时折射 & 动效开关
        let row_y3 = row_y2 + s(38);
        let half_w = (card1.right - card1.left - s(36)) / 2;
        push_btn(
            &mut canvas,
            Action::ToggleRealtime,
            RECT {
                left: card1.left + s(14),
                top: row_y3,
                right: card1.left + s(14) + half_w,
                bottom: row_y3 + s(30),
            },
            if realtime { "✓ 实时折射" } else { "实时折射" },
            false,
            realtime,
        );
        push_btn(
            &mut canvas,
            Action::ToggleMotion,
            RECT {
                left: card1.left + s(22) + half_w,
                top: row_y3,
                right: card1.right - s(14),
                bottom: row_y3 + s(30),
            },
            if reduce_motion { "动效：已关闭" } else { "✓ 动效已开启" },
            false,
            !reduce_motion,
        );

        // 经典主题保留一键切换（每行 5 个紧凑短词）
        let row_y4 = row_y3 + s(40);
        let t_w = (card1.right - card1.left - s(52)) / 5;
        let quick_themes: [(usize, &str, &str); 5] = [
            (8, glass::THEME, "液态玻璃"),
            (5, "LightCard", "浅色卡片"),
            (7, "DarkCard", "深色卡片"),
            (0, "RainbowText", "中性文字"),
            (2, "FrostedGlass", "经典磨砂"),
        ];
        for (i, (idx, key, lbl)) in quick_themes.into_iter().enumerate() {
            let x = card1.left + s(14) + i as i32 * (t_w + s(6));
            push_btn(
                &mut canvas,
                Action::Theme(idx),
                RECT {
                    left: x,
                    top: row_y4,
                    right: x + t_w,
                    bottom: row_y4 + s(28),
                },
                lbl,
                key == glass::THEME && cur_theme == key,
                cur_theme == key,
            );
        }

        // 3. 卡片二：主胶囊排版与刷新控制
        let card2 = RECT {
            left: s(16),
            top: s(268),
            right: w - s(16),
            bottom: s(448),
        };
        canvas.fill_glass_card(card2, s(16) as f32, theme, false);
        canvas.draw_text_single_line(
            RECT {
                left: card2.left + s(14),
                top: card2.top + s(10),
                right: card2.right - s(14),
                bottom: card2.top + s(30),
            },
            &format!("排版与刷新 · 字号 {font_size:.1} · 透明度 {opacity}%"),
            s(13),
            700,
            theme.ink_primary(),
            DT_LEFT,
            false,
        );

        // 停靠位置
        let r2_y1 = card2.top + s(38);
        for (i, (act, lbl, on)) in [
            (Action::PosTop, "顶部停靠", pos == "TitleBar"),
            (Action::PosInside, "输入区旁", pos == "ComposerInside"),
            (Action::PosBelow, "输入区下", pos == "ComposerBelow"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card2.left + s(14) + i as i32 * (seg_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: r2_y1,
                    right: x + seg_w,
                    bottom: r2_y1 + s(30),
                },
                lbl,
                false,
                on,
            );
        }

        // 刷新周期
        let r2_y2 = r2_y1 + s(38);
        for (i, (act, lbl, on)) in [
            (Action::Refresh15, "每 15 秒", refresh == 15),
            (Action::Refresh60, "每 60 秒", refresh == 60),
            (Action::Refresh300, "每 300 秒", refresh == 300),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card2.left + s(14) + i as i32 * (seg_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: r2_y2,
                    right: x + seg_w,
                    bottom: r2_y2 + s(30),
                },
                lbl,
                false,
                on,
            );
        }

        // 字号与透明度微调 + 样式开关（一行 4 个 + 第二行 3 个）
        let r2_y3 = r2_y2 + s(38);
        let q_w = (card2.right - card2.left - s(46)) / 4;
        for (i, (act, lbl, on)) in [
            (Action::FontMinus, "字号 −", false),
            (Action::FontPlus, "字号 +", false),
            (Action::AlphaMinus, "透明 −", false),
            (Action::AlphaPlus, "透明 +", false),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card2.left + s(14) + i as i32 * (q_w + s(6));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: r2_y3,
                    right: x + q_w,
                    bottom: r2_y3 + s(28),
                },
                lbl,
                false,
                on,
            );
        }

        let r2_y4 = r2_y3 + s(34);
        let cap_label = match capsule.as_str() {
            "Rounded" => "胶囊：圆润",
            "TextOnly" => "胶囊：纯文",
            _ => "胶囊：标准",
        };
        for (i, (act, lbl, on)) in [
            (
                Action::ToggleLines,
                if two_lines { "双行模式" } else { "单行模式" },
                two_lines,
            ),
            (Action::ToggleCapsule, cap_label, false),
            (
                Action::ToggleContext,
                if context_on { "✓ 上下文条" } else { "上下文条" },
                context_on,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card2.left + s(14) + i as i32 * (seg_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: r2_y4,
                    right: x + seg_w,
                    bottom: r2_y4 + s(28),
                },
                lbl,
                false,
                on,
            );
        }

        // 4. 底部快捷入口栏
        let footer = RECT {
            left: s(16),
            top: s(458),
            right: w - s(16),
            bottom: h - s(14),
        };
        canvas.fill_glass_card(footer, s(14) as f32, theme, true);
        let f_w = (footer.right - footer.left - s(46)) / 4;
        for (i, (act, lbl, primary)) in [
            (Action::OpenDownloads, "下载中心", true),
            (Action::OpenAnalysis, "每日用量", false),
            (Action::OpenGuide, "使用引导", false),
            (Action::RefreshNow, "立即刷新", false),
        ]
        .into_iter()
        .enumerate()
        {
            let x = footer.left + s(10) + i as i32 * (f_w + s(8));
            push_btn(
                &mut canvas,
                act,
                RECT {
                    left: x,
                    top: footer.top + s(7),
                    right: x + f_w,
                    bottom: footer.bottom - s(7),
                },
                lbl,
                primary,
                false,
            );
        }

        panel.hits = hits;
    });

    canvas.draw_window_border(theme);
    canvas.present_to(target_dc);
}

fn handle_action(action: Action) {
    let (form, owner) = STATE.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or((null_mut(), null_mut()), |p| (p.form, p.owner))
    });
    if form.is_null() {
        return;
    }
    match action {
        Action::Close => unsafe {
            DestroyWindow(form);
            return;
        },
        Action::OpenDownloads => {
            updater_panel::open(form);
            return;
        }
        Action::OpenAnalysis => {
            crate::show_analysis(form);
            return;
        }
        Action::OpenGuide => {
            panels::guide(form);
            return;
        }
        Action::RefreshNow => {
            REFRESH.set(true);
            return;
        }
        _ => {}
    }

    SETTINGS.with(|s| {
        let mut s = s.borrow_mut();
        match action {
            Action::ToneAuto => s.set("GlassThemeTone", "Auto"),
            Action::ToneLight => s.set("GlassThemeTone", "Light"),
            Action::ToneDark => s.set("GlassThemeTone", "Dark"),
            Action::ModeBalanced => s.set("GlassMode", SurfaceMode::Balanced.as_setting()),
            Action::ModeCrystal => s.set("GlassMode", SurfaceMode::Crystal.as_setting()),
            Action::ModeSolid => s.set("GlassMode", SurfaceMode::Solid.as_setting()),
            Action::Theme(idx) => {
                if let Some((key, _)) = crate::THEMES.get(idx) {
                    s.set("Theme", *key);
                }
            }
            Action::ToggleRealtime => {
                let next = !s.flag("RealtimeGlass", false);
                s.set("RealtimeGlass", next);
            }
            Action::ToggleMotion => {
                let next = !s.flag("ReduceMotion", false);
                s.set("ReduceMotion", next);
            }
            Action::PosTop => s.set("DisplayPosition", "TitleBar"),
            Action::PosInside => s.set("DisplayPosition", "ComposerInside"),
            Action::PosBelow => s.set("DisplayPosition", "ComposerBelow"),
            Action::Refresh15 => {
                s.set("RefreshSeconds", 15);
                REFRESH.set(true);
            }
            Action::Refresh60 => {
                s.set("RefreshSeconds", 60);
                REFRESH.set(true);
            }
            Action::Refresh300 => {
                s.set("RefreshSeconds", 300);
                REFRESH.set(true);
            }
            Action::FontMinus | Action::FontPlus => {
                let delta = if action == Action::FontMinus { -0.5 } else { 0.5 };
                let next = (s.font_size() + delta).clamp(6.0, 18.0);
                s.set("FontSizeSettingsVersion", 2);
                s.set("TitleBarFontSize", next);
            }
            Action::AlphaMinus | Action::AlphaPlus => {
                let cur = s.opacity() as i32;
                let next = (cur + if action == Action::AlphaMinus { -10 } else { 10 }).clamp(35, 100);
                s.set("OverlayOpacityPercent", next);
            }
            Action::ToggleLines => {
                let next = if s.string("ComposerInsideLayout", "OneLine") == "OneLine" {
                    "TwoLines"
                } else {
                    "OneLine"
                };
                s.set("ComposerInsideLayout", next);
            }
            Action::ToggleCapsule => {
                let next = match s.string("BottomCapsuleStyle", "SmallRoundedRectangle") {
                    "SmallRoundedRectangle" => "Rounded",
                    "Rounded" => "TextOnly",
                    _ => "SmallRoundedRectangle",
                };
                s.set("BottomCapsuleStyle", next);
            }
            Action::ToggleContext => {
                let next = !s.flag("ContextStripEnabled", false);
                s.set("ContextStripEnabled", next);
            }
            _ => {}
        }
    });

    let theme = ThemeSpec::current();
    glass_ui::apply_frameless_dwm(form, theme.dark);
    if !owner.is_null() {
        crate::backdrop::reset(owner);
        crate::HOVER.set(None);
        glass::refresh_windows(owner);
        unsafe {
            InvalidateRect(owner, null(), 1);
        }
    }
    unsafe {
        InvalidateRect(form, null(), 0);
    }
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
        // 向后兼容旧版自动化测试使用的 WM_COMMAND 100..=108 主题切换消息
        WM_COMMAND => {
            let id = wp & 0xffff;
            if (100..=108).contains(&id) {
                handle_action(Action::Theme(id - 100));
            }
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
            STATE.with(|slot| {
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
                    .map(|item| item.action);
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
            STATE.with(|slot| {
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
            let drag = STATE.with(|slot| {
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
            let action = STATE.with(|slot| {
                slot.borrow().as_ref().and_then(|panel| {
                    panel
                        .hits
                        .iter()
                        .find(|item| pt_in_rect(item.rect, x, y))
                        .map(|item| item.action)
                })
            });
            if let Some(action) = action {
                handle_action(action);
            }
            0
        }
        WM_DESTROY => {
            let standalone = STATE.with(|slot| {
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
    fn liquid_glass_settings_fits_all_controls_at_all_dpis() {
        let owner = crate::preview::fixture_window(720, 28).unwrap();
        for dpi in [96, 120, 192] {
            let form = open_at(owner, Some(dpi)).unwrap();
            let mut client: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(form, &mut client);
            }
            paint(form, unsafe { CreateCompatibleDC(null_mut()) });
            STATE.with(|slot| {
                let guard = slot.borrow();
                let panel = guard.as_ref().unwrap();
                assert!(panel.hits.len() >= 20, "设置窗口应包含完整交互按钮");
                for item in &panel.hits {
                    assert!(
                        item.rect.left >= 0
                            && item.rect.top >= 0
                            && item.rect.right <= client.right
                            && item.rect.bottom <= client.bottom,
                        "DPI={dpi} 设置按钮 {:?} 超出边界",
                        item.action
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
