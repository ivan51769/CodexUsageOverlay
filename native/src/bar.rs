use crate::{usage::Usage, wide};
use chrono::{DateTime, TimeZone, Utc};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Refresh,
    Settings,
    Downloads,
    Analysis,
}

impl Action {
    const ALL: [Self; 4] = [
        Self::Refresh,
        Self::Settings,
        Self::Downloads,
        Self::Analysis,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Refresh => "刷新",
            Self::Settings => "设置",
            Self::Downloads => "下载",
            Self::Analysis => "分析",
        }
    }
}

pub struct Layout {
    pub text: RECT,
    buttons: [(Action, RECT); 4],
}

impl Layout {
    pub fn new(bounds: RECT, dpi: u32) -> Self {
        let px = |logical| (logical * dpi.max(96) as i32 + 48) / 96;
        let buttons_width = px(34).min(((bounds.right - bounds.left) / 5).max(0));
        let start = bounds.right - 4 * buttons_width - px(3);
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
    crate::draw_overlay(dc, bounds, layout.text, dpi, text);
    unsafe {
        let (base, foreground, font_name) = crate::SETTINGS.with(|settings| {
            let settings = settings.borrow();
            let (base, foreground) = settings.colors();
            let rainbow = settings.string("Theme", "RainbowText") == "RainbowText";
            let background = if rainbow { 0xf8f5f2 } else { base };
            (
                if settings.transparent_background().is_some() {
                    background ^ 1
                } else {
                    background
                },
                if rainbow { 0x675448 } else { foreground },
                wide(settings.string("FontName", "Microsoft YaHei UI")),
            )
        });
        let font = CreateFontW(
            -(12 * dpi as i32 / 96),
            0,
            0,
            0,
            400,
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
        let old = SelectObject(dc, font);
        let background = CreateSolidBrush(base);
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = SetTextColor(dc, foreground);
        for (action, mut button) in layout.buttons {
            FillRect(dc, &button, background);
            let label = wide(action.label());
            DrawTextW(
                dc,
                label.as_ptr(),
                (label.len() - 1) as i32,
                &mut button,
                DT_VCENTER | DT_SINGLELINE | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
        SelectObject(dc, old);
        DeleteObject(background);
        DeleteObject(font);
    }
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
    parts.push(data.tokens.map_or("待刷新".to_owned(), chinese_count));
    parts.join(" | ")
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
