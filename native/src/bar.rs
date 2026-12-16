use crate::{usage::Usage, wide};
use chrono::{DateTime, TimeZone, Utc};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Details,
    Refresh,
    Settings,
    Downloads,
    Analysis,
}

impl Action {
    #[allow(dead_code)]
    const ALL: [Self; 5] = [
        Self::Details,
        Self::Refresh,
        Self::Settings,
        Self::Downloads,
        Self::Analysis,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Details => "详情",
            Self::Refresh => "刷新",
            Self::Settings => "设置",
            Self::Downloads => "下载",
            Self::Analysis => "分析",
        }
    }
}

thread_local! {
    static PILL_RECTS: std::cell::RefCell<Vec<RECT>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static PILL_HOVER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

pub fn pill_at(x: i32, y: i32) -> Option<usize> {
    PILL_RECTS.with(|slot| slot.borrow().iter().position(|r| crate::glass_ui::pt_in_rect(*r, x, y)))
}

pub struct Layout {
    pub text: RECT,
    pub buttons: [(Action, RECT); 5],
}

impl Layout {
    pub fn new(bounds: RECT, dpi: u32) -> Self {
        let px = |logical| (logical * dpi.max(96) as i32 + 48) / 96;
        let available = (bounds.right - bounds.left).saturating_sub(px(4)).max(0);
        let icon_w = px(24).min(available / 14).max(px(18));
        let gap = px(2);
        let right_icons_w = 5 * icon_w + 4 * gap;
        let icons_start = (bounds.right - px(3) - right_icons_w).max(bounds.left);
        let bottom = bounds.top + px(28).min(bounds.bottom - bounds.top);
        let buttons = std::array::from_fn(|index| {
            let left = icons_start + index as i32 * (icon_w + gap);
            (
                Action::ALL[index],
                RECT {
                    left,
                    top: bounds.top,
                    right: left + icon_w,
                    bottom,
                },
            )
        });
        Self {
            text: RECT {
                right: icons_start.max(bounds.left),
                ..bounds
            },
            buttons,
        }
    }

    pub fn action_at(&self, x: i32, y: i32) -> Option<Action> {
        self.buttons
            .iter()
            .find(|(_, bounds)| {
                x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom
            })
            .map(|(action, _)| *action)
    }
}

/// Native tooltip tools share one owned popup. Static UTF-16 labels live
/// until the parent destroys it. On resize only the hit rectangles change.
pub fn install_tooltips(window: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::{w, Win32::UI::{Controls::*, HiDpi::GetDpiForWindow, WindowsAndMessaging::*}};
    use std::ptr::null_mut;
    unsafe {
        let mut bounds = std::mem::zeroed();
        if GetClientRect(window, &mut bounds) == 0 { return; }
        let layout = Layout::new(bounds, GetDpiForWindow(window));
        let key = w!("CodexUsageOverlay.Tips");
        let mut tips = GetPropW(window, key);
        let create = tips.is_null();
        if create {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            });
            tips = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW, std::ptr::null(), WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                0, 0, 0, 0, window, null_mut(), null_mut(), std::ptr::null());
            if tips.is_null() { return; }
            if SetPropW(window, key, tips) == 0 { DestroyWindow(tips); return; }
        }
        let labels = [w!("查看用量详情"), w!("刷新用量和雷达"), w!("外观设置"),
            w!("应用下载"), w!("用量分析"), w!("查看用量详情 · 重置时间为 UTC+8")];
        for (i, rect) in layout.buttons.iter().map(|(_, r)| *r)
            .chain(std::iter::once(layout.text)).enumerate() {
            let mut tool: TTTOOLINFOW = std::mem::zeroed();
            tool.cbSize = size_of::<TTTOOLINFOW>() as u32;
            tool.hwnd = window;
            tool.uId = i + 1;
            tool.uFlags = TTF_SUBCLASS;
            tool.rect = rect;
            tool.lpszText = labels[i].cast_mut();
            SendMessageW(tips, if create { TTM_ADDTOOLW } else { TTM_NEWTOOLRECTW },
                0, (&raw const tool) as isize);
        }
    }
}

pub fn draw_hover(dc: HDC, bounds: RECT, dpi: u32, text: &[u16], hovered: Option<Action>) {
    draw(dc, bounds, dpi, text, hovered, None);
}

pub fn draw_glass_layer(
    dc: HDC,
    bounds: RECT,
    dpi: u32,
    text: &[u16],
    hovered: Option<Action>,
    mut before_text: impl FnMut(),
) {
    draw(dc, bounds, dpi, text, hovered, Some(&mut before_text));
}

fn draw(
    dc: HDC,
    bounds: RECT,
    dpi: u32,
    text: &[u16],
    hovered: Option<Action>,
    before_text: Option<&mut dyn FnMut()>,
) {
    let layout = Layout::new(bounds, dpi);
    let text = String::from_utf16_lossy(text);
    let fields = Fields::new(&text);
    let glass = crate::glass::current();
    let (palette, style) = crate::SETTINGS.with(|settings| {
        let settings = settings.borrow();
        let (base, foreground) = settings.colors();
        (
            Palette::new(
                settings.string("Theme", "RainbowText"),
                base,
                foreground,
                settings.transparent_background(),
                glass,
            ),
            settings
                .string("BottomCapsuleStyle", "SmallRoundedRectangle")
                .to_owned(),
        )
    });
    let px = |logical| (logical * dpi.max(96) as i32 + 48) / 96;
    let font_size = crate::SETTINGS.with(|settings| settings.borrow().font_size().min(14.0));
    let layered = before_text.is_some();
    unsafe {
        let face = crate::SETTINGS
            .with(|settings| wide(settings.borrow().string("FontName", "Microsoft YaHei UI")));
        let quality = if layered {
            ANTIALIASED_QUALITY
        } else {
            CLEARTYPE_QUALITY
        };
        let ui = font(&face, px(font_size.round() as i32), 400, quality);
        let monospace = font(
            &wide("Consolas"),
            px(font_size.round() as i32 + 1),
            600,
            quality,
        );
        let compact_mono = font(&wide("Consolas"), px(11), 600, quality);
        let small = font(&face, px(11), 400, quality);
        let old = SelectObject(dc, ui);
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = SetTextColor(dc, palette.ink);
        if !layered {
            if let Some(material) = glass {
                material.capsule(dc, bounds, dpi);
            } else {
                fill(dc, bounds, palette.background);
            }
        }
        let clip = if !layered && glass.is_some_and(|material| !material.high_contrast) {
            crate::glass::clip_capsule(dc, bounds)
        } else {
            0
        };
        let text_area = layout.text;
        let cells = quota_cells(text_area, dpi, text.contains('\n'));
        let cards = cells.primary.map(|area| RECT {
            left: area.left + px(2),
            top: area.top + px(2),
            right: area.right - px(2),
            bottom: area.bottom - px(2),
        });
        // 液态玻璃整根透镜保持通透一体（还原 v0.5.5 实时折射质感），仅非液态玻璃卡片主题绘制内嵌实底块
        if style != "TextOnly" && glass.is_none() {
            for card in cards.into_iter().filter(|card| card.right > card.left) {
                fill_capsule(
                    dc,
                    card,
                    palette.card,
                    px(if style == "Rounded" { 22 } else { 7 }),
                );
            }
        }
        for (action, button) in layout.buttons {
            if glass.is_none() {
                fill(dc, button, palette.button);
            } else if hovered == Some(action) {
                fill_capsule(
                    dc,
                    RECT {
                        left: button.left + px(2),
                        top: button.top + px(3),
                        right: button.right - px(2),
                        bottom: button.bottom - px(3),
                    },
                    palette.button,
                    px(11),
                );
            }
        }
        if let Some(snapshot) = before_text {
            snapshot();
        }
        for (index, area) in cells.primary.into_iter().enumerate() {
            let quota = fields.quotas[index];
            let is_low = quota.percent.is_some_and(|value| value <= 20);
            let wide_card = area.right - area.left >= px(174);
            let tight = area.right - area.left < px(117);
            let mut card = cards[index];
            if card.right <= card.left {
                continue;
            }
            if tight {
                SelectObject(dc, small);
                let mid = card.top + (card.bottom - card.top) / 2;
                draw_line(
                    dc,
                    if index == 0 { "5H剩余" } else { "周剩余" },
                    RECT {
                        bottom: mid,
                        ..card
                    },
                    palette.muted,
                    DT_CENTER,
                );
                let value = if is_low {
                    format!("{} 低", quota.value)
                } else {
                    quota.value.to_owned()
                };
                SelectObject(
                    dc,
                    if quota.percent.is_some() {
                        compact_mono
                    } else {
                        small
                    },
                );
                draw_line(
                    dc,
                    &value,
                    RECT { top: mid, ..card },
                    if is_low { palette.warning } else { palette.ink },
                    DT_CENTER,
                );
                continue;
            }
            card.left += px(if tight { 2 } else { 6 });
            card.right -= px(if tight { 1 } else { 3 });
            let label = match (index, wide_card) {
                (0, true) => "5小时剩余",
                (0, false) => "5H剩余",
                (1, true) => "本周剩余",
                _ => "周剩余",
            };
            let label_width = px(if wide_card { 62 } else { 48 });
            SelectObject(dc, ui);
            draw_line(
                dc,
                label,
                RECT {
                    right: card.left + label_width,
                    ..card
                },
                palette.ink,
                DT_LEFT,
            );
            let value = quota.value;
            let width = px(40);
            let left = card.left + label_width;
            let value_right = (left + width).min(card.right);
            let value_bounds = RECT {
                left,
                right: value_right,
                ..card
            };
            SelectObject(
                dc,
                if quota.percent.is_some() {
                    monospace
                } else {
                    ui
                },
            );
            draw_line(
                dc,
                value,
                value_bounds,
                if is_low { palette.warning } else { palette.ink },
                DT_RIGHT,
            );
            SelectObject(dc, small);
            let after = value_right + px(4);
            let reset_left = if is_low {
                let warning_width = px(16);
                draw_line(
                    dc,
                    "低",
                    RECT {
                        left: after,
                        right: (after + warning_width).min(card.right),
                        ..card
                    },
                    palette.warning,
                    DT_LEFT,
                );
                after + warning_width
            } else {
                after
            };
            if let Some(reset) = quota.reset.filter(|_| card.right - reset_left >= px(60)) {
                draw_line(
                    dc,
                    &format!("重置 {}", reset.replace('月', "/").replace('日', " ")),
                    RECT {
                        left: reset_left,
                        ..card
                    },
                    palette.muted,
                    DT_LEFT,
                );
            }
        }
        if cells.secondary.right - cells.secondary.left >= px(42) {
            SelectObject(dc, small);
            draw_line(
                dc,
                &fields.secondary_fit(dc, cells.secondary.right - cells.secondary.left),
                cells.secondary,
                palette.muted,
                DT_LEFT,
            );
        }
        SelectObject(dc, ui);
        for (action, button) in layout.buttons {
            // 还原 v0.5.5 清晰可辨的「详情 刷新 设置 下载 分析」文字按钮，悬停带柔和品牌高光
            let text_col = if hovered == Some(action) && glass.is_some_and(|m| !m.high_contrast) {
                if glass.is_some_and(|m| m.dark) {
                    0xf8bd38
                } else {
                    0xc78402
                }
            } else {
                palette.ink
            };
            draw_line(dc, action.label(), button, text_col, DT_CENTER);
        }
        if clip != 0 {
            RestoreDC(dc, clip);
        }
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
        SelectObject(dc, old);
        for handle in [ui, monospace, compact_mono, small] {
            DeleteObject(handle);
        }
    }
}

struct Palette {
    background: u32,
    card: u32,
    button: u32,
    ink: u32,
    muted: u32,
    warning: u32,
}

impl Palette {
    fn new(
        theme: &str,
        base: u32,
        foreground: u32,
        key: Option<u32>,
        glass: Option<crate::glass::Material>,
    ) -> Self {
        if let Some(material) = glass {
            let (background, card, ink, muted, warning) = material.palette();
            return Self {
                background,
                card,
                button: if material.high_contrast {
                    background
                } else if material.dark {
                    0x595047
                } else {
                    0xfffbf6
                },
                ink,
                muted,
                warning,
            };
        }
        let dark = matches!(theme, "NeonBlue" | "DarkCard")
            || (theme == "Custom" && foreground == 0xffffff);
        let (background, card, button, ink, muted, warning) = if dark {
            (0x282521, 0x38332e, 0x2d2a26, 0xf3f0ec, 0xbeb8ad, 0x879fff)
        } else {
            (0xf6f4f1, 0xece8e2, 0xf3f0ec, 0x282522, 0x59534b, 0x18218c)
        };
        // Preserve custom and existing theme treatments on the surrounding strip.
        let background = key.unwrap_or(
            if ["RainbowText", "LightCard", "DarkCard", "NeonBlue"].contains(&theme) {
                background
            } else {
                base
            },
        );
        Self {
            background,
            card: if key == Some(card) { card ^ 1 } else { card },
            button: if key == Some(button) {
                button ^ 1
            } else {
                button
            },
            ink,
            muted,
            warning,
        }
    }
}

fn font(face: &[u16], pixels: i32, weight: i32, quality: u8) -> HFONT {
    unsafe {
        CreateFontW(
            -pixels,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            quality as u32,
            0,
            face.as_ptr(),
        )
    }
}

fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

fn fill_capsule(dc: HDC, rect: RECT, color: u32, corner: i32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let previous = SelectObject(dc, brush);
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            corner,
            corner,
        );
        SelectObject(dc, pen);
        SelectObject(dc, previous);
        DeleteObject(brush);
    }
}

fn draw_line(dc: HDC, text: &str, mut rect: RECT, color: u32, alignment: u32) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let text = wide(text);
    unsafe {
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            text.as_ptr(),
            (text.len() - 1) as i32,
            &mut rect,
            alignment | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}

struct QuotaCells {
    primary: [RECT; 2],
    secondary: RECT,
}

fn quota_cells(bounds: RECT, dpi: u32, two_rows: bool) -> QuotaCells {
    let logical = |px| px * dpi.max(96) as i32 / 96;
    let width = bounds.right - bounds.left;
    if two_rows {
        let split = bounds.top + (bounds.bottom - bounds.top) / 2;
        let end = (bounds.left + logical(214)).min(bounds.right);
        return QuotaCells {
            primary: [
                RECT {
                    right: end,
                    bottom: split,
                    ..bounds
                },
                RECT {
                    right: end,
                    top: split,
                    ..bounds
                },
            ],
            secondary: RECT {
                left: end + logical(6),
                ..bounds
            },
        };
    }
    let each = (width / 2).min(logical(222)).max(0);
    QuotaCells {
        primary: [
            RECT {
                right: bounds.left + each,
                ..bounds
            },
            RECT {
                left: bounds.left + each,
                right: bounds.left + 2 * each,
                ..bounds
            },
        ],
        secondary: RECT {
            left: bounds.left + 2 * each + logical(5),
            ..bounds
        },
    }
}

#[derive(Clone, Copy)]
struct Quota<'a> {
    value: &'a str,
    percent: Option<u8>,
    reset: Option<&'a str>,
}

impl<'a> Quota<'a> {
    fn new(raw: &'a str) -> Self {
        let (value, reset) = raw
            .trim()
            .split_once(' ')
            .map_or((raw.trim(), None), |(value, reset)| (value, Some(reset)));
        Self {
            value,
            percent: value
                .strip_suffix('%')
                .and_then(|number| number.parse().ok()),
            reset,
        }
    }
}

struct Fields<'a> {
    quotas: [Quota<'a>; 2],
    plan: &'a str,
    voucher: &'a str,
    tokens: &'a str,
    notes: Vec<&'a str>,
}

impl<'a> Fields<'a> {
    fn new(caption: &'a str) -> Self {
        let mut fields = Self {
            quotas: [Quota::new("待刷新"); 2],
            plan: "",
            voucher: "",
            tokens: "",
            notes: Vec::new(),
        };
        for (index, part) in caption.split(['|', '\n']).map(str::trim).enumerate() {
            if let Some(raw) = part.strip_prefix("5H：") {
                fields.quotas[0] = Quota::new(raw);
            } else if let Some(raw) = part.strip_prefix("周：") {
                fields.quotas[1] = Quota::new(raw);
            } else if let Some(value) = part.strip_prefix("重置券：") {
                fields.voucher = value;
            } else if let Some(value) = part.strip_prefix("累计 Token：") {
                fields.tokens = value;
            } else if index == 0 && caption.contains("5H：") {
                fields.plan = part;
            } else if !part.is_empty() {
                fields.notes.push(part);
            }
        }
        fields
    }

    fn secondary_fit(&self, dc: HDC, width: i32) -> String {
        let voucher = self.voucher.split('·').next().unwrap_or_default().trim();
        let tokens = self.tokens.split('（').next().unwrap_or_default();
        let groups = [
            self.notes
                .iter()
                .find(|&&note| note == "上次记录")
                .map(|&note| note.to_owned()),
            Some(self.plan.to_owned()),
            (!voucher.is_empty()).then(|| format!("券 {voucher}")),
            (!tokens.is_empty()).then(|| tokens.to_owned()),
            self.notes
                .iter()
                .find(|&&note| note != "上次记录")
                .map(|&note| note.to_owned()),
        ];
        let mut visible = String::new();
        for part in groups.into_iter().flatten().filter(|part| !part.is_empty()) {
            let joined = if visible.is_empty() {
                part
            } else {
                format!("{visible} · {part}")
            };
            let measured = wide(&joined);
            let mut extent: windows_sys::Win32::Foundation::SIZE = unsafe { std::mem::zeroed() };
            unsafe {
                GetTextExtentPoint32W(
                    dc,
                    measured.as_ptr(),
                    (measured.len() - 1) as i32,
                    &mut extent,
                );
            }
            if extent.cx <= width {
                visible = joined;
            }
        }
        visible
    }
}

pub fn details(caption: &str) -> String {
    let fields = Fields::new(caption);
    let value = |quota: Quota<'_>| {
        let mut text = if quota.percent.is_some() {
            format!("剩余 {}", quota.value)
        } else {
            quota.value.to_owned()
        };
        if quota.percent.is_some_and(|value| value <= 20) {
            text.push_str(" · 低额度");
        }
        if let Some(reset) = quota.reset {
            text.push_str(&format!(" · 重置 {reset}"));
        }
        text
    };
    let with_fallback = |text: &str| {
        if text.is_empty() {
            "—".to_owned()
        } else {
            text.to_owned()
        }
    };
    let tokens = fields
        .tokens
        .split_once('（')
        .map_or(fields.tokens, |(_, exact)| exact.trim_end_matches('）'));
    format!(
        "5小时额度　{}\r\n本周额度　{}\r\n套餐　{}\r\n重置券　{}\r\n累计 Token　{}\r\n状态　{}",
        value(fields.quotas[0]),
        value(fields.quotas[1]),
        with_fallback(fields.plan),
        with_fallback(fields.voucher),
        with_fallback(tokens),
        with_fallback(&fields.notes.join(" · "))
    )
}

pub fn format_usage<Tz: TimeZone>(data: &Usage, now: DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let plan = match data.plan.trim().to_ascii_uppercase().as_str() {
        "PRO" => "PRO 200".to_owned(),
        "PROLITE" => "PRO 100".to_owned(),
        "PROMAX" => "PRO 500".to_owned(),
        plan => plan.to_owned(),
    };
    let quota = |window: &crate::usage::Window, weekly: bool| {
        let percent = format!("{:.0}%", window.remaining);
        let reset = window
            .resets_at
            .and_then(|unix| DateTime::<Utc>::from_timestamp(i64::try_from(unix).ok()?, 0))
            .filter(|reset| reset.timestamp() > now.timestamp())
            .map(|reset| reset.with_timezone(&now.timezone()));
        reset.map_or_else(
            || percent.clone(),
            |reset| {
                let pattern = if weekly || reset.date_naive() != now.date_naive() {
                    "%-m月%-d日%H:%M"
                } else {
                    "%H:%M"
                };
                format!("{percent} {}", reset.format(pattern))
            },
        )
    };
    let short = if plan == "PRO 200" {
        "无限制".to_owned()
    } else {
        data.five_hours
            .as_ref()
            .map_or("待刷新".to_owned(), |window| quota(window, false))
    };
    let weekly = data
        .week
        .as_ref()
        .map_or("待刷新".to_owned(), |window| quota(window, true));
    let mut parts = vec![plan, format!("5H：{short}"), format!("周：{weekly}")];
    if let Some(credits) = data.credits {
        let mut label = format!("重置券：{credits}");
        if let Some(expiry) = data.credit_expiry {
            let remaining = expiry.saturating_sub(now.timestamp().max(0) as u64);
            let suffix = match remaining {
                0 => " · 最近已到期".to_owned(),
                1..=59 => " · 最早不足1分到期".to_owned(),
                60..=3599 => format!(" · 最早{}分到期", remaining.div_ceil(60)),
                _ => format!(" · 最早{}时到期", remaining.div_ceil(3600)),
            };
            label.push_str(&suffix);
        }
        parts.push(label);
    }
    if let Some(tokens) = data.tokens {
        parts.push(format!(
            "累计 Token：{}（{}）",
            chinese_count(tokens),
            group_tokens(tokens)
        ));
    }
    parts.join(" | ")
}

fn group_tokens(n: u64) -> String {
    let text = n.to_string();
    let mut result = String::new();
    for (index, digit) in text.chars().enumerate() {
        if index > 0 && (text.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

pub fn caption(usage: &str, radar: Option<&str>, extra: Option<&str>, stale: bool) -> String {
    let mut text = usage.to_owned();
    if stale {
        text.push_str(" | 上次记录");
    }
    if let Some(radar) = radar {
        text.push_str(" | ");
        text.push_str(radar);
    }
    if let Some(extra) = extra {
        text.push('\n');
        text.push_str(extra);
    }
    text
}

pub fn without_voucher_deadline(segment: &[u16]) -> &[u16] {
    const PREFIX: [u16; 4] = ['重' as u16, '置' as u16, '券' as u16, '：' as u16];
    if segment.starts_with(&PREFIX)
        && let Some(separator) = segment.iter().position(|&unit| unit == '·' as u16)
    {
        let prefix = &segment[..separator];
        let end = prefix.iter().rposition(|&unit| unit != ' ' as u16);
        return &prefix[..end.map_or(0, |index| index + 1)];
    }
    segment
}

#[test]
fn only_voucher_deadline_is_eligible_for_compaction() {
    for (label, expected) in [
        ("重置券：2 · 最早17时到期", "重置券：2"),
        ("重置券：2", "重置券：2"),
        ("650.5亿", "650.5亿"),
        ("今日已重置", "今日已重置"),
    ] {
        let utf16 = label.encode_utf16().collect::<Vec<_>>();
        assert_eq!(
            String::from_utf16_lossy(without_voucher_deadline(&utf16)),
            expected
        );
    }
}

pub fn chinese_count(n: u64) -> String {
    let (unit, suffix) = match n {
        100_000_000.. => (100_000_000_u128, "亿"),
        10_000.. => (10_000, "万"),
        1_000.. => return format!("{},{:03}", n / 1_000, n % 1_000),
        _ => return n.to_string(),
    };
    let tenths = (u128::from(n) * 10 + unit / 2) / unit;
    if tenths % 10 == 0 {
        format!("{}{suffix}", tenths / 10)
    } else {
        format!("{}.{}{suffix}", tenths / 10, tenths % 10)
    }
}

#[test]
fn buttons_are_visible_and_hit_tested_at_both_scales() {
    for dpi in [96, 192] {
        let scale = (dpi / 96) as i32;
        let layout = Layout::new(
            RECT {
                left: 0,
                top: 0,
                right: 720 * scale,
                bottom: 56 * scale,
            },
            dpi,
        );
        for (action, button) in layout.buttons {
            assert_eq!(
                layout.action_at((button.left + button.right) / 2, button.top + 8 * scale),
                Some(action)
            );
            assert!(button.left >= layout.text.right);
            assert_eq!(
                layout.action_at((button.left + button.right) / 2, button.bottom),
                None
            );
        }
    }
}

#[test]
fn formats_plan_quota_and_chinese_units_from_real_schema() {
    assert_eq!(chinese_count(5_590_000_000), "55.9亿");
    assert_eq!(chinese_count(125_000), "12.5万");
    assert_eq!(chinese_count(100_000_000), "1亿");
    assert_eq!(chinese_count(99_999_999), "10000万");
    assert_eq!(chinese_count(9_500), "9,500");
    let mut usage = crate::usage::preview_usage();
    let now = DateTime::from_timestamp(1_787_508_000, 0)
        .unwrap()
        .with_timezone(&Utc);
    assert!(format_usage(&usage, now).contains("PRO 200 | 5H：无限制"));
    usage.plan = "plus".into();
    assert!(format_usage(&usage, now).contains("PLUS | 5H：待刷新"));
    assert_eq!(
        caption("额度", Some("今日已重置"), Some("上下文"), true),
        "额度 | 上次记录 | 今日已重置\n上下文"
    );
}

#[test]
fn quota_details_keep_exact_values_and_low_quota_with_narrow_layout() {
    let now = DateTime::parse_from_rfc3339("2026-08-24T09:36:00+08:00").unwrap();
    let mut data = crate::usage::preview_usage();
    data.plan = "plus".into();
    data.five_hours = Some(crate::usage::Window {
        remaining: 8.0,
        resets_at: Some(now.timestamp() as u64 + 3600),
    });
    data.tokens = Some(u64::MAX);
    let label = caption(&format_usage(&data, now), Some("今日已重置"), None, true);
    let detail = details(&label);
    assert!(detail.contains("5小时额度　剩余 8% · 低额度 · 重置 10:36"));
    assert!(detail.contains("累计 Token　18,446,744,073,709,551,615"));
    assert!(detail.contains("上次记录"));
    assert!(details("正在读取").contains("本周额度　待刷新"));
    for dpi in [96, 120, 192] {
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 300 * dpi as i32 / 96,
            bottom: 28 * dpi as i32 / 96,
        };
        let layout = Layout::new(bounds, dpi);
        let cells = quota_cells(layout.text, dpi, false);
        assert!(cells.primary[0].right <= cells.primary[1].left);
        assert!(cells.primary[1].right <= layout.buttons[0].1.left);
        assert_eq!(
            layout.action_at(layout.buttons[0].1.left, 1),
            Some(Action::Details)
        );
    }
}

/// 1:1 复刻原版 C# `CreateDisplayFont` 纤细秀气字重（FW_REGULAR = 400，杜绝粗黑体）。
pub const DISPLAY_FONT_WEIGHT: i32 = 400;

/// 按原版 Git 截图（`rainbow-text-collapsed.png`）与 `UiRendering.cs` 精确参数，
/// 在 32bpp 预乘 ARGB 缓冲中逐像素绘制「纤细七彩渐变字 + 独立精致小胶囊 + 1px 淡彩图标」。
#[allow(clippy::too_many_arguments)]
pub fn paint_rainbow_glass_bar(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    dpi: u32,
    text: &[u16],
    hover: Option<Action>,
    dark: bool,
    opacity: u8,
    style: &str,
    rainbow_enabled: bool,
    liquid_glass: bool,
    live_backdrop: Option<&[u32]>,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    pixels.fill(0);
    let px = |logical: i32| (logical * dpi.max(96) as i32 + 48) / 96;
    let bounds = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let layout = Layout::new(bounds, dpi);
    let caption = String::from_utf16_lossy(text);
    let fields = Fields::new(&caption);
    let (font_face, font_pt) = crate::SETTINGS.with(|s| {
        let s = s.borrow();
        (
            s.string("FontName", "Microsoft YaHei UI").to_owned(),
            s.font_size().clamp(9.0, 14.0),
        )
    });
    let mut font_h = ((font_pt * dpi.max(96) as f32 / 72.0).round() as i32)
        .min((height - px(8)).max(10));

    // 组装原版顺序的独立胶囊文本列表：套餐 | 5H | 周 | 重置券 | 累计 Token | 雷达信号
    let mut items: Vec<String> = Vec::with_capacity(6);
    if !fields.plan.is_empty() {
        items.push(fields.plan.to_owned());
    }
    let format_q = |prefix: &str, q: Quota<'_>, compact: bool| {
        let mut s = format!("{prefix} {}", q.value);
        if q.percent.is_some_and(|v| v <= 20) {
            s.push_str(" 低");
        }
        if let Some(reset) = q.reset {
            s.push(' ');
            if compact {
                s.push_str(&reset.replace('月', "/").replace('日', " "));
            } else {
                s.push_str(reset);
            }
        }
        s
    };
    if caption.contains("5H：") {
        items.push(format_q("5H:", fields.quotas[0], false));
        items.push(format_q("周:", fields.quotas[1], false));
    } else {
        items.push(caption.clone());
    }
    let voucher = fields.voucher.split('·').next().unwrap_or_default().trim();
    if !voucher.is_empty() {
        items.push(format!("重置券: {voucher}"));
    }
    let tokens = fields.tokens.split('（').next().unwrap_or_default().trim();
    if !tokens.is_empty() {
        items.push(tokens.to_owned());
    }
    if caption.contains("5H：") && let Some(note) = fields.notes.first() {
        items.push((*note).to_owned());
    }

    // 使用临时 DC 精准测量每枚胶囊的文字像素宽度（FW_REGULAR 400），确保绝不截断
    let measure_list = |list: &[String], font_h: i32| -> Vec<i32> {
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let f = font(&wide(&font_face), font_h * 2, DISPLAY_FONT_WEIGHT, ANTIALIASED_QUALITY);
            let old = SelectObject(dc, f);
            let out = list
                .iter()
                .map(|s| {
                    let w_str = wide(s);
                    let mut sz: windows_sys::Win32::Foundation::SIZE = std::mem::zeroed();
                    GetTextExtentPoint32W(dc, w_str.as_ptr(), (w_str.len() - 1) as i32, &mut sz);
                    (sz.cx + 1) / 2
                })
                .collect();
            SelectObject(dc, old);
            DeleteObject(f);
            DeleteDC(dc);
            out
        }
    };

    let mut widths = measure_list(&items, font_h);
    let data_avail = (layout.text.right - layout.text.left - px(6)).max(1);
    let gap = px(3);
    let mut pad_x = px(9);
    let total_needed = |ws: &[i32], p: i32| -> i32 {
        let count = ws.len() as i32;
        ws.iter().sum::<i32>() + count * (p * 2) + (count - 1).max(0) * gap
    };
    if total_needed(&widths, pad_x) > data_avail && caption.contains("5H：") {
        // 先将“12月23日08:21”优雅简写为“12/23 08:21”，再缩内边距，避免任何“...”截断
        if items.len() >= 3 {
            let idx = if !fields.plan.is_empty() { 2 } else { 1 };
            if idx < items.len() {
                items[idx] = format_q("周:", fields.quotas[1], true);
            }
        }
        widths = measure_list(&items, font_h);
        if total_needed(&widths, pad_x) > data_avail {
            pad_x = px(5);
        }
    }

    // Prefer full fields, then reduce padding and type together. On genuinely
    // narrow hosts drop whole secondary pills instead of clipping a number.
    if total_needed(&widths, pad_x) > data_avail {
        pad_x = px(4);
    }
    while total_needed(&widths, pad_x) > data_avail && font_h > px(12) {
        font_h -= 1;
        widths = measure_list(&items, font_h);
    }
    while total_needed(&widths, pad_x) > data_avail && items.len() > 1 {
        let index = if items.len() == 3 && !fields.plan.is_empty() { 0 } else { items.len() - 1 };
        items.remove(index);
        widths.remove(index);
    }
    let is_text_only = style == "TextOnly";
    let is_rounded = style == "Rounded";
    let cap_top = px(2);
    let cap_bot = (height - px(2)).max(cap_top + 4);
    let cap_h = cap_bot - cap_top;
    let radius = if is_rounded {
        cap_h as f32 * 0.5
    } else {
        px(5) as f32
    };

    let data_total = total_needed(&widths, pad_x).min(data_avail);
    let mut cur_x = (layout.text.right - px(4) - data_total).max(layout.text.left + px(2));

    PILL_RECTS.with(|rects| rects.borrow_mut().clear());
    // 1. 逐枚绘制独立数据胶囊与水平七彩渐变字
    for (idx, (label, tw)) in items.iter().zip(widths.iter()).enumerate() {
        let pill_w = (*tw + pad_x * 2).min((layout.text.right - cur_x - px(2)).max(px(24)));
        if pill_w <= px(16) || cur_x >= layout.text.right - px(4) {
            break;
        }
        let rect = RECT {
            left: cur_x,
            top: cap_top,
            right: (cur_x + pill_w).min(layout.text.right - px(2)),
            bottom: cap_bot,
        };
        PILL_RECTS.with(|rects| rects.borrow_mut().push(rect));
        if !is_text_only {
            draw_liquid_capsule_premul(
                pixels,
                width,
                height,
                dpi,
                rect,
                radius,
                dark,
                opacity,
                PILL_HOVER.get() == Some(idx),
                liquid_glass,
                live_backdrop,
            );
        } else if idx > 0 {
            // 无胶囊模式在段间画一条柔和细竖线分隔
            let sep_x = (cur_x - gap / 2).clamp(0, width - 1);
            let sep_col = if dark {
                (160u32, 185u32, 220u32, 110u32)
            } else {
                (130u32, 152u32, 184u32, 120u32)
            };
            for sy in (cap_top + px(5))..(cap_bot - px(5)) {
                if sy >= 0 && sy < height {
                    let a = sep_col.3;
                    pixels[(sy * width + sep_x) as usize] = (a << 24)
                        | ((sep_col.0 * a / 255) << 16)
                        | ((sep_col.1 * a / 255) << 8)
                        | (sep_col.2 * a / 255);
                }
            }
        }

        let mono = (!rainbow_enabled).then_some(if dark { (242, 247, 255) } else { (34, 48, 70) });
        crate::glass_ui::draw_text_pixels(
            pixels, width, height, rect, label, font_h, DISPLAY_FONT_WEIGHT,
            DT_CENTER, dark, &font_face, true, mono,
        );
        cur_x = rect.right + gap;
    }

    // 2. 右侧 5 枚精致独立图标胶囊：[ i ] [ ↻ ] [ ⚙ ] [ ↓ ] [ 📊 ]
    for &(action, btn_rect) in &layout.buttons {
        let rect = RECT {
            left: btn_rect.left,
            top: (height - (btn_rect.right - btn_rect.left)) / 2,
            right: btn_rect.right,
            bottom: (height + (btn_rect.right - btn_rect.left)) / 2,
        };
        let is_hover = hover == Some(action) && PILL_HOVER.get().is_none();
        if !is_text_only || is_hover {
            draw_liquid_capsule_premul(
                pixels,
                width,
                height,
                dpi,
                rect,
                radius,
                dark,
                opacity,
                is_hover,
                liquid_glass,
                live_backdrop,
            );
        }
        draw_rainbow_icon_premul(
            pixels,
            width,
            height,
            rect,
            action,
            dpi,
            dark,
            rainbow_enabled,
            is_hover,
        );
    }
}

/// 对实时后景执行 5 点柔和模糊 + 边缘 ±4.9px 光学折射采样（用于液态玻璃水滴胶囊内部）。
#[allow(clippy::too_many_arguments)]
fn sample_refracted_backdrop(
    src: &[u32],
    w: i32,
    h: i32,
    fx: f32,
    fy: f32,
    dx_refract: f32,
    dy_refract: f32,
    blur_step: f32,
) -> (f32, f32, f32) {
    let sx = fx - 0.5 + dx_refract;
    let sy = fy - 0.5 + dy_refract;
    let offsets = [
        (0.0f32, 0.0f32, 0.36f32),
        (-blur_step, 0.0, 0.16),
        (blur_step, 0.0, 0.16),
        (0.0, -blur_step, 0.16),
        (0.0, blur_step, 0.16),
    ];
    let (mut sr, mut sg, mut sb) = (0.0f32, 0.0f32, 0.0f32);
    for (ox, oy, weight) in offsets {
        let px = ((sx + ox).round() as i32).clamp(0, w - 1);
        let py = ((sy + oy).round() as i32).clamp(0, h - 1);
        let p = src[(py * w + px) as usize];
        sr += ((p >> 16) & 0xff) as f32 * weight;
        sg += ((p >> 8) & 0xff) as f32 * weight;
        sb += (p & 0xff) as f32 * weight;
    }
    (sr, sg, sb)
}

#[allow(clippy::too_many_arguments)]
fn draw_liquid_capsule_premul(
    pixels: &mut [u32],
    w: i32,
    h: i32,
    dpi: u32,
    rect: RECT,
    radius: f32,
    dark: bool,
    opacity: u8,
    hovered: bool,
    liquid_glass: bool,
    live_backdrop: Option<&[u32]>,
) {
    let cx = (rect.left + rect.right) as f32 * 0.5;
    let cy = (rect.top + rect.bottom) as f32 * 0.5;
    let hx = (rect.right - rect.left) as f32 * 0.5;
    let hy = (rect.bottom - rect.top) as f32 * 0.5;
    let r = radius.min(hx).min(hy).max(2.0);
    let op = (f32::from(opacity) / 100.0).clamp(0.45, 1.0);
    let scale = dpi.max(96) as f32 / 96.0;
    let (solid, crystal) = crate::SETTINGS.with(|slot| {
        let settings = slot.borrow();
        let mode = settings.string("GlassMode", "Balanced");
        (mode == "Solid" || crate::glass::current().is_some_and(|m| !m.transparent), mode == "Crystal")
    });
    let max_refract = 4.9 * scale;
    let blur_step = (1.6 * scale).max(1.0);
    let cap_w = (rect.right - rect.left).max(1) as f32;
    let cap_h = (rect.bottom - rect.top).max(1) as f32;
    let x0 = (rect.left - 3).max(0);
    let y0 = (rect.top - 1).max(0);
    let x1 = (rect.right + 3).min(w);
    let y1 = (rect.bottom + 4).min(h);
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let ny = ((fy - rect.top as f32) / cap_h).clamp(0.0, 1.0);
        for px_i in x0..x1 {
            let fx = px_i as f32 + 0.5;
            let dx = fx - cx;
            let dy = fy - cy;
            let qx = dx.abs() - (hx - r);
            let qy = dy.abs() - (hy - r);
            let sd = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let idx = (py * w + px_i) as usize;

            if sd >= 0.5 {
                // 液态玻璃模式：胶囊下方 1.5–2px 极轻柔和环境接触影（胶囊外远端仍保持 alpha=0）
                if liquid_glass && !solid {
                    let sdy = fy - (cy + 1.5 * scale);
                    let sqx = dx.abs() - (hx - r);
                    let sqy = sdy.abs() - (hy - r);
                    let ssd = (sqx.max(0.0).powi(2) + sqy.max(0.0).powi(2)).sqrt()
                        + sqx.max(sqy).min(0.0)
                        - r;
                    let sh_span = 1.5 * scale;
                    if ssd < sh_span && py > 0 && py < h - 1 && px_i > 0 && px_i < w - 1 {
                        let t = 1.0 - ssd.max(0.0) / sh_span;
                        let sh_a = (t * t * if dark { 36.0 } else { 21.0 } * op)
                            .round()
                            .clamp(0.0, 255.0) as u32;
                        if sh_a > 0 {
                            let existing_a = (pixels[idx] >> 24) & 0xff;
                            if sh_a > existing_a {
                                let (sr, sg, sb) = if dark { (4u32, 10, 24) } else { (26u32, 52, 96) };
                                let pr = sr * sh_a / 255;
                                let pg = sg * sh_a / 255;
                                let pb = sb * sh_a / 255;
                                pixels[idx] = (sh_a << 24) | (pr << 16) | (pg << 8) | pb;
                            }
                        }
                    }
                }
                continue;
            }
            let cov = (0.5 - sd).clamp(0.0, 1.0);
            let edge = (-sd).max(0.0);

            if !liquid_glass {
                // 1:1 经典彩字模式：原版 UiRendering.ResolveCapsuleSurfaceColors
                let (mut br, mut bg, mut bb, base_a) = if dark {
                    if hovered {
                        (40.0, 56.0, 86.0, 224.0)
                    } else {
                        (22.0, 32.0, 52.0, 206.0)
                    }
                } else if hovered {
                    (255.0, 255.0, 255.0, 248.0)
                } else {
                    (255.0, 255.0, 255.0, 238.0)
                };

                if let Some(src) = live_backdrop
                    && let Some(&sp) = src.get(idx)
                {
                    let sr = ((sp >> 16) & 0xff) as f32;
                    let sg = ((sp >> 8) & 0xff) as f32;
                    let sb = (sp & 0xff) as f32;
                    br = br * 0.80 + sr * 0.20;
                    bg = bg * 0.80 + sg * 0.20;
                    bb = bb * 0.80 + sb * 0.20;
                }

                let mut alpha = base_a * op;
                if edge < 1.10 {
                    let rim = ((1.10 - edge) / 1.10).clamp(0.0, 1.0);
                    let (rr, rg, rb, ra) = if dark {
                        (138.0, 168.0, 208.0, 0.52)
                    } else {
                        (188.0, 198.0, 209.0, 0.62)
                    };
                    let k = rim * ra;
                    br = br * (1.0 - k) + rr * k;
                    bg = bg * (1.0 - k) + rg * k;
                    bb = bb * (1.0 - k) + rb * k;
                    alpha = alpha.max(238.0 * op);
                }

                let out_a = (alpha * cov).round().clamp(0.0, 255.0) as u32;
                let pr = ((br.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                let pg = ((bg.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                let pb = ((bb.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                pixels[idx] = (out_a << 24) | (pr << 16) | (pg << 8) | pb;
                continue;
            }

            // 阶段二旗舰液态玻璃水滴胶囊：垂直银冰/深海微渐变 + 实时后景模糊与 ±4.9px 边缘折射
            let nx = ((fx - rect.left as f32) / cap_w).clamp(0.0, 1.0);
            let (mut br, mut bg, mut bb, base_a) = if dark {
                if hovered {
                    (
                        34.0 + 10.0 * (1.0 - ny),
                        52.0 + 12.0 * (1.0 - ny),
                        86.0 + 14.0 * (1.0 - ny),
                        214.0,
                    )
                } else {
                    (
                        18.0 + 10.0 * (1.0 - ny),
                        30.0 + 12.0 * (1.0 - ny),
                        54.0 + 16.0 * (1.0 - ny),
                        196.0,
                    )
                }
            } else if hovered {
                (
                    244.0 + 11.0 * (1.0 - ny),
                    249.0 + 6.0 * (1.0 - ny),
                    255.0,
                    228.0,
                )
            } else {
                (
                    236.0 + 18.0 * (1.0 - ny),
                    245.0 + 10.0 * (1.0 - ny),
                    255.0,
                    210.0,
                )
            };

            if !solid && let Some(src) = live_backdrop
                && src.len() >= (w * h) as usize
            {
                // 边缘曲率折射：越靠近胶囊边缘折射偏移越接近 ±4.9px，中心平滑归零
                let edge_band = (1.0 - (edge / (hy.max(4.0) * 0.65)).clamp(0.0, 1.0)).powi(2);
                // SDF normal: the straight top refracts vertically, only the
                // rounded ends bend horizontally.
                let ax = qx.max(0.0) * dx.signum();
                let ay = qy.max(0.0) * dy.signum();
                let k = max_refract * edge_band / (ax * ax + ay * ay).sqrt().max(0.01);
                let (sr, sg, sb) = sample_refracted_backdrop(src, w, h, fx, fy, ax*k, ay*k, blur_step);
                let (sr, sg, sb) = crate::lens::capsule_sample(sr, sg, sb, dark, edge_band);
                let mix = if crystal { 0.38 } else { 0.25 } + edge_band * 0.22;
                br = br * (1.0 - mix) + sr * mix;
                bg = bg * (1.0 - mix) + sg * mix;
                bb = bb * (1.0 - mix) + sb * mix;
            }

            let mut alpha = if solid { 255.0 } else {
                let center = (edge / (5.0 * scale)).clamp(0.0, 1.0);
                let target = if crystal { 226.0 } else { 243.0 };
                (base_a + (target - base_a) * center) * op
            };

            // 1. 非均匀顶部弯月镜面高光（顶弧 38% 晶亮柔白，向两侧平滑渐隐）
            if !solid && ny < 0.32 {
                let vert = 1.0 - ny / 0.32;
                let horiz = (1.0 - ((nx - 0.46) * 1.45).powi(2)).clamp(0.0, 1.0);
                let sheen = vert * vert * (0.35 + 0.65 * horiz);
                let hi_k = sheen * if dark { 0.22 } else { 0.48 };
                br = br * (1.0 - hi_k) + 255.0 * hi_k;
                bg = bg * (1.0 - hi_k) + 255.0 * hi_k;
                bb = bb * (1.0 - hi_k) + 255.0 * hi_k;
                alpha = alpha.max((base_a + sheen * if dark { 28.0 } else { 36.0 }).min(248.0) * op);
            }

            // 2. 1px 双层棱镜折射边：外冷棱镜边 + 内弧顶高光 / 底弧淡冰蓝回光
            if edge < 1.15 {
                let rim = ((1.15 - edge) / 1.15).clamp(0.0, 1.0);
                let (rr, rg, rb, ra) = if dark {
                    if ny < 0.42 {
                        (236.0, 246.0, 255.0, 0.72)
                    } else {
                        (120.0, 198.0, 248.0, 0.56)
                    }
                } else if ny < 0.34 {
                    (255.0, 255.0, 255.0, 0.92)
                } else {
                    (144.0, 178.0, 218.0, 0.74)
                };
                let k = rim * ra;
                br = br * (1.0 - k) + rr * k;
                bg = bg * (1.0 - k) + rg * k;
                bb = bb * (1.0 - k) + rb * k;
                alpha = alpha.max(242.0 * op);
            } else if edge < 2.2 {
                let inner = (1.0 - (edge - 1.65).abs() / 0.55).clamp(0.0, 1.0);
                if ny < 0.36 {
                    let k = inner * (0.94 - (nx - 0.32).abs()) * if dark { 0.19 } else { 0.50 };
                    br = br * (1.0 - k) + 255.0 * k;
                    bg = bg * (1.0 - k) + 255.0 * k;
                    bb = bb * (1.0 - k) + 255.0 * k;
                } else if ny > 0.70 {
                    // 底部内弧淡冰蓝折射回光
                    let k = inner * if dark { 0.18 } else { 0.25 };
                    br = br * (1.0 - k) + 150.0 * k;
                    bg = bg * (1.0 - k) + 214.0 * k;
                    bb = bb * (1.0 - k) + 255.0 * k;
                }
            }

            let out_a = (alpha * cov).round().clamp(0.0, 255.0) as u32;
            let pr = ((br.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
            let pg = ((bg.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
            let pb = ((bb.clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
            pixels[idx] = (out_a << 24) | (pr << 16) | (pg << 8) | pb;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rainbow_icon_premul(
    dst_pixels: &mut [u32],
    dst_w: i32,
    dst_h: i32,
    rect: RECT,
    action: Action,
    dpi: u32,
    dark: bool,
    rainbow: bool,
    hovered: bool,
) {
    let rw = (rect.right - rect.left).min(dst_w);
    let rh = (rect.bottom - rect.top).min(dst_h);
    if rw <= 4 || rh <= 4 {
        return;
    }
    // Render subpixel strokes in a 4x mask. Fractional monitor scales no
    // longer jump from a 1px hairline directly to double-sized glyphs.
    let unit = ((dpi as i32 * 4 + 48) / 96).max(4);
    let Some(mut mask) = crate::glass_ui::Canvas::new(rw * 4, rh * 4) else { return };
    let mask_pixels = unsafe {
        let (rw, rh) = (rw * 4, rh * 4);
        let dc = mask.dc;
        let pen = CreatePen(PS_SOLID, unit, 0x00ff_ffff);
        let old_p = SelectObject(dc, pen);
        let old_br = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
        let cx = rw / 2;
        let cy = rh / 2;
        let r = (5 * unit).max(4);
        match action {
            Action::Details => {
                // 精致信息圆环 i
                Ellipse(dc, cx - r, cy - r, cx + r + 1, cy + r + 1);
                MoveToEx(dc, cx, cy - r / 2, std::ptr::null_mut());
                LineTo(dc, cx, cy - r / 2 + 1);
                MoveToEx(dc, cx, cy, std::ptr::null_mut());
                LineTo(dc, cx, cy + r / 2 + 1);
            }
            Action::Refresh => {
                Arc(dc, cx - r, cy - r, cx + r + 1, cy + r + 1, cx + 2 * unit, cy - r, cx + r, cy + unit);
                MoveToEx(dc, cx + 2 * unit, cy - r, std::ptr::null_mut());
                LineTo(dc, cx - unit, cy - r - unit);
                MoveToEx(dc, cx + 2 * unit, cy - r, std::ptr::null_mut());
                LineTo(dc, cx + unit, cy - r + 3 * unit);
            }
            Action::Settings => {
                // 精致齿轮轮廓（对齐原版 rainbow-text-collapsed.png 右侧齿轮）
                Ellipse(dc, cx - r + unit, cy - r + unit, cx + r - unit + 1, cy + r - unit + 1);
                Ellipse(dc, cx - 2 * unit, cy - 2 * unit, cx + 2 * unit + 1, cy + 2 * unit + 1);
                for (dx, dy) in [(0, -r), (0, r), (-r, 0), (r, 0)] {
                    MoveToEx(dc, cx + dx, cy + dy, std::ptr::null_mut());
                    LineTo(dc, cx + dx + dx.signum() * unit, cy + dy + dy.signum() * unit);
                }
            }
            Action::Downloads => {
                MoveToEx(dc, cx, cy - r, std::ptr::null_mut());
                LineTo(dc, cx, cy + r - 2 * unit);
                MoveToEx(dc, cx - 3 * unit, cy + r - 5 * unit, std::ptr::null_mut());
                LineTo(dc, cx, cy + r - 2 * unit);
                LineTo(dc, cx + 3 * unit + 1, cy + r - 5 * unit - 1);
                MoveToEx(dc, cx - r, cy + r, std::ptr::null_mut());
                LineTo(dc, cx + r + 1, cy + r);
            }
            _ => {
                MoveToEx(dc, cx - 4 * unit, cy + r, std::ptr::null_mut());
                LineTo(dc, cx - 4 * unit, cy + 1);
                MoveToEx(dc, cx, cy + r, std::ptr::null_mut());
                LineTo(dc, cx, cy - r);
                MoveToEx(dc, cx + 4 * unit, cy + r, std::ptr::null_mut());
                LineTo(dc, cx + 4 * unit, cy - 2 * unit);
            }
        }
        GdiFlush();
        SelectObject(dc, old_br);
        SelectObject(dc, old_p);
        DeleteObject(pen);
        mask.slice_mut()
    };

    for y in 0..rh {
        let dy = rect.top + y;
        if dy < 0 || dy >= dst_h {
            continue;
        }
        for x in 0..rw {
            let dx = rect.left + x;
            if dx < 0 || dx >= dst_w {
                continue;
            }
            let start = ((y * 4 * rw + x) * 4) as usize;
            let mut coverage = 0;
            for row in 0..4 {
                let i = start + row * (rw * 4) as usize;
                coverage += mask_pixels[i..i+4].iter().map(|p| p & 255).sum::<u32>();
            }
            if coverage == 0 {
                continue;
            }
            let t = x as f32 / rw.max(1) as f32;
            let col = if hovered {
                if dark { (96, 198, 255) } else { (2, 132, 199) }
            } else if rainbow {
                crate::glass_ui::rainbow_rgb(t, dark, false)
            } else if dark {
                (226, 236, 250)
            } else {
                (44, 64, 96)
            };
            let dst = &mut dst_pixels[(dy * dst_w + dx) as usize];
            let a = (coverage + 8) / 16;
            let over = |src: u32, shift: u32| {
                ((src * a + ((*dst >> shift) & 255) * (255 - a) + 127) / 255) << shift
            };
            *dst = over(255,24) | over(col.0 as u32,16) | over(col.1 as u32,8) | over(col.2 as u32,0);
        }
    }
}

#[test]
fn rainbow_glass_bar_renders_multi_stop_gradient_and_all_capsule_styles() {
    const {
        assert!(DISPLAY_FONT_WEIGHT <= 500);
    }
    let caption = crate::preview::preview_caption();
    let encoded = wide(&caption);
    let text = &encoded[..encoded.len() - 1];
    let (w, h) = (720, 28);
    let mut buf = vec![0u32; (w * h) as usize];
    for style in ["SmallRoundedRectangle", "Rounded", "TextOnly"] {
        paint_rainbow_glass_bar(&mut buf, w, h, 96, text, None, false, 100, style, true, false, None);
        let mut warm_pixels = 0usize;
        let mut cool_pixels = 0usize;
        for &p in &buf {
            let a = (p >> 24) & 0xff;
            if a < 180 {
                continue;
            }
            let r = (p >> 16) & 0xff;
            let b = p & 0xff;
            if r > b + 40 {
                warm_pixels += 1;
            }
            if b > r + 40 {
                cool_pixels += 1;
            }
        }
        assert!(
            warm_pixels > 20 && cool_pixels > 20,
            "风格 {style} 必须同时包含暖橙与蔚蓝七彩渐变文字像素 (warm={warm_pixels}, cool={cool_pixels})"
        );
    }
}

#[test]
fn liquid_glass_bar_refracts_backdrop_and_keeps_exterior_transparent() {
    const {
        assert!(DISPLAY_FONT_WEIGHT <= 500);
    }
    let caption = crate::preview::preview_caption();
    let encoded = wide(&caption);
    let text = &encoded[..encoded.len() - 1];
    let (w, h) = (720, 28);
    let mut backdrop_a = vec![0xff10_2040u32; (w * h) as usize];
    let mut backdrop_b = vec![0xffe8_6020u32; (w * h) as usize];
    for (idx, p) in backdrop_a.iter_mut().enumerate() {
        if idx % 7 == 0 {
            *p = 0xff24_60b0;
        }
    }
    for (idx, p) in backdrop_b.iter_mut().enumerate() {
        if idx % 7 == 0 {
            *p = 0xffff_b040;
        }
    }
    let mut out_a = vec![0u32; (w * h) as usize];
    let mut out_b = vec![0u32; (w * h) as usize];
    paint_rainbow_glass_bar(&mut out_a, w, h, 96, text, None, false, 100, "Rounded", true, true, Some(&backdrop_a));
    paint_rainbow_glass_bar(&mut out_b, w, h, 96, text, None, false, 100, "Rounded", true, true, Some(&backdrop_b));

    assert_eq!((out_a[0] >> 24) & 0xff, 0, "胶囊外侧左上角必须完全透明");
    assert_eq!((out_a[(w - 1) as usize] >> 24) & 0xff, 0, "胶囊外侧右上角必须完全透明");
    let diff = out_a
        .iter()
        .zip(out_b.iter())
        .filter(|&(a, b)| a != b)
        .count();
    assert!(
        diff > 400,
        "液态玻璃水滴胶囊内部必须随实时后景变化产生真实折射与混合差异 (diff={diff})"
    );
}

#[test]
fn offscreen_runtime_window_routes_every_visible_action() {
    use crate::{RADAR_REFRESH, REFRESH, preview, wide};
    use windows_sys::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        System::Threading::GetCurrentThreadId,
        UI::HiDpi::GetDpiForWindow,
        UI::WindowsAndMessaging::*,
    };
    unsafe extern "system" fn match_class(window: HWND, raw: LPARAM) -> BOOL {
        let (class, result) = unsafe { &mut *(raw as *mut (&[u16], HWND)) };
        let mut buffer = [0u16; 64];
        let length = unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
        if length > 0 && &buffer[..length as usize] == *class {
            *result = window;
            return 0;
        }
        1
    }
    let window = preview::fixture_window(720, 28).unwrap();
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    assert_eq!(
        String::from_utf16_lossy(&buffer[..length as usize]),
        preview::preview_caption()
    );
    let mut bounds: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(window, &mut bounds);
    }
    let layout = Layout::new(bounds, unsafe { GetDpiForWindow(window) });
    for (action, bounds) in layout.buttons {
        let x = (bounds.left + bounds.right) / 2;
        let y = (bounds.top + bounds.bottom) / 2;
        unsafe {
            SendMessageW(window, WM_LBUTTONUP, 0, (x | (y << 16)) as isize);
        }
        let class = match action {
            Action::Refresh => {
                assert!(REFRESH.take());
                assert!(RADAR_REFRESH.take());
                continue;
            }
            Action::Settings | Action::Downloads | Action::Analysis | Action::Details => {
                "CodexOverlayNativeHub"
            }
        };
        let encoded = wide(class);
        let mut found = (
            &encoded[..encoded.len() - 1],
            std::ptr::null_mut::<std::ffi::c_void>(),
        );
        unsafe {
            EnumThreadWindows(
                GetCurrentThreadId(),
                Some(match_class),
                (&raw mut found) as LPARAM,
            );
        }
        assert!(!found.1.is_null(), "{class} did not open");
        unsafe {
            DestroyWindow(found.1);
        }
    }
    unsafe {
        DestroyWindow(window);
    }
}

#[test]
fn capsule_edges_are_clear_and_each_pill_has_a_separate_hover_target() {
    let text = wide(crate::preview::preview_caption());
    for dpi in [96, 120, 144] {
        let (w, h) = (720 * dpi / 96, 28 * dpi / 96);
        let mut surface = vec![0; (w*h) as usize];
        paint_rainbow_glass_bar(&mut surface, w, h, dpi as u32, &text[..text.len()-1],
            None, false, 100, "Rounded", true, true, None);
        for (i, p) in surface.iter().copied().enumerate() {
            let (x,y) = (i as i32 % w,i as i32 / w);
            if x == 0 || x == w-1 || y == 0 || y == h-1 { assert_eq!(p,0); }
            assert!([0,8,16].iter().all(|shift| (p>>shift)&255 <= p>>24));
        }
        PILL_RECTS.with(|slot| {
            let rects = slot.borrow();
            assert!(rects.len() >= 4);
            for (i,r) in rects.iter().enumerate() {
                assert_eq!(pill_at((r.left+r.right)/2, h/2),Some(i));
                assert_eq!(pill_at(r.right, h/2),None);
            }
        });
    }
}
