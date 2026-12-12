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
    const ALL: [Self; 5] = [
        Self::Details,
        Self::Refresh,
        Self::Settings,
        Self::Downloads,
        Self::Analysis,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Details => "详情",
            Self::Refresh => "刷新",
            Self::Settings => "设置",
            Self::Downloads => "下载",
            Self::Analysis => "分析",
        }
    }
}

pub struct Layout {
    pub text: RECT,
    buttons: [(Action, RECT); 5],
}

impl Layout {
    pub fn new(bounds: RECT, dpi: u32) -> Self {
        let px = |logical| (logical * dpi.max(96) as i32 + 48) / 96;
        let available = (bounds.right - bounds.left).saturating_sub(px(3)).max(0);
        let buttons_width = px(34).min(available / 9);
        let start = bounds.left + available - 5 * buttons_width;
        let bottom = bounds.top + px(28).min(bounds.bottom - bounds.top);
        let buttons = std::array::from_fn(|index| {
            let left = start + index as i32 * buttons_width;
            (
                Action::ALL[index],
                RECT {
                    left,
                    top: bounds.top,
                    right: left + buttons_width,
                    bottom,
                },
            )
        });
        Self {
            text: RECT {
                right: start.max(bounds.left),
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

pub fn draw(dc: HDC, bounds: RECT, dpi: u32, text: &[u16]) {
    let layout = Layout::new(bounds, dpi);
    let text = String::from_utf16_lossy(text);
    let fields = Fields::new(&text);
    let (palette, style) = crate::SETTINGS.with(|settings| {
        let settings = settings.borrow();
        let (base, foreground) = settings.colors();
        (
            Palette::new(
                settings.string("Theme", "RainbowText"),
                base,
                foreground,
                settings.transparent_background(),
            ),
            settings
                .string("BottomCapsuleStyle", "SmallRoundedRectangle")
                .to_owned(),
        )
    });
    let px = |logical| (logical * dpi.max(96) as i32 + 48) / 96;
    let font_size = crate::SETTINGS.with(|settings| settings.borrow().font_size().min(14.0));
    unsafe {
        let face = crate::SETTINGS
            .with(|settings| wide(settings.borrow().string("FontName", "Microsoft YaHei UI")));
        let ui = font(&face, px(font_size.round() as i32), 400);
        let monospace = font(&wide("Consolas"), px(font_size.round() as i32 + 1), 600);
        let compact_mono = font(&wide("Consolas"), px(11), 600);
        let small = font(&face, px(11), 400);
        let old = SelectObject(dc, ui);
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = SetTextColor(dc, palette.ink);
        fill(dc, bounds, palette.background);
        let cells = quota_cells(layout.text, dpi, text.contains('\n'));
        for (index, area) in cells.primary.into_iter().enumerate() {
            let quota = fields.quotas[index];
            let is_low = quota.percent.is_some_and(|value| value <= 20);
            let wide_card = area.right - area.left >= px(174);
            let tight = area.right - area.left < px(117);
            let mut card = RECT {
                left: area.left + px(2),
                top: area.top + px(2),
                right: area.right - px(2),
                bottom: area.bottom - px(2),
            };
            if card.right <= card.left {
                continue;
            }
            if style != "TextOnly" {
                fill_capsule(
                    dc,
                    card,
                    palette.card,
                    px(if style == "Rounded" { 22 } else { 7 }),
                );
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
            card.left += px(if tight { 2 } else { 7 });
            card.right -= px(if tight { 1 } else { 5 });
            let label = match (index, wide_card) {
                (0, true) => "5小时剩余",
                (0, false) => "5H剩余",
                (1, true) => "本周剩余",
                _ => "周剩余",
            };
            let label_width = px(if wide_card { 67 } else { 52 });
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
            let width = px(43);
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
            let after = value_right + px(5);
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
            fill(dc, button, palette.button);
            draw_line(dc, action.label(), button, palette.ink, DT_CENTER);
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
    fn new(theme: &str, base: u32, foreground: u32, key: Option<u32>) -> Self {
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

fn font(face: &[u16], pixels: i32, weight: i32) -> HFONT {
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
            CLEARTYPE_QUALITY as u32,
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
    let each = (width / 2).min(logical(214)).max(0);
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
            Action::Settings => "CodexOverlayNativeSettings",
            Action::Downloads => "CodexOverlayNativeUpdater",
            Action::Analysis => "CodexOverlayNativeAnalysis",
            Action::Details => "CodexOverlayNativeAuxiliary",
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
