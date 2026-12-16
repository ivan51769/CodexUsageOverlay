//! 液态玻璃镜面 UI 绘制引擎（遵循 `liquid-glass-mirror` 规范）。
//!
//! 采用「32bpp 抗锯齿光学画布 + 独立前景锐利文字层」分离架构：
//! - L0 柔和极光底景（浅色冰川微光 / 深色深海极光，纯净模式自动降级为干净实色底）；
//! - L1/L2 液态玻璃分层（顶部弧形弯月高光 + 左上非均匀棱镜白边 + 极细内暗缝 + 右下淡青反光）；
//! - 卡片内部子控件使用半实色低透明填充 + 1px 细分隔线，严格杜绝玻璃叠玻璃；
//! - 所有按钮强制单行禁换行（`DT_SINGLELINE | DT_END_ELLIPSIS`），静止态零持续重绘。

use crate::{brand_icon, glass, wide};
use chrono::{FixedOffset, Utc};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::Controls::MARGINS,
    UI::WindowsAndMessaging::*,
};

/// 液态玻璃三档质感模式（对应 HIG `.regular` / `.clear` / `Reduce Transparency`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceMode {
    Balanced,
    Crystal,
    Solid,
}

impl SurfaceMode {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "Crystal" => Self::Crystal,
            "Solid" => Self::Solid,
            _ => Self::Balanced,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Crystal => "Crystal",
            Self::Solid => "Solid",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Balanced => "清透平衡",
            Self::Crystal => "高透晶莹",
            Self::Solid => "纯净模式",
        }
    }
}

/// 当前窗口视觉配置快照。
#[derive(Clone, Copy, Debug)]
pub struct ThemeSpec {
    pub dark: bool,
    pub mode: SurfaceMode,
    #[allow(dead_code)]
    pub reduce_motion: bool,
    #[allow(dead_code)]
    pub high_contrast: bool,
}

impl ThemeSpec {
    pub fn current() -> Self {
        let (tone, mode_str, reduce_motion) = crate::SETTINGS.with(|s| {
            let s = s.borrow();
            (
                s.string("GlassThemeTone", "Auto").to_owned(),
                s.string("GlassMode", "Balanced").to_owned(),
                s.flag("ReduceMotion", false),
            )
        });
        let material = glass::Material::current(glass::THEME);
        let high_contrast = material.is_some_and(|m| m.high_contrast);
        let system_dark = material.is_some_and(|m| m.dark);
        let dark = match tone.as_str() {
            "Dark" => true,
            "Light" => false,
            _ => system_dark,
        };
        let mut mode = SurfaceMode::from_setting(&mode_str);
        if high_contrast || material.is_some_and(|m| !m.transparent) {
            mode = SurfaceMode::Solid;
        }
        Self {
            dark,
            mode,
            reduce_motion,
            high_contrast,
        }
    }

    pub fn ink_primary(self) -> u32 {
        if self.dark { 0xf2f6ff } else { 0x0a2341 }
    }

    pub fn ink_secondary(self) -> u32 {
        if self.dark { 0xc2d5ef } else { 0x294566 }
    }

    pub fn ink_muted(self) -> u32 {
        if self.dark { 0xacc2de } else { 0x3e5876 }
    }

    pub fn accent(self) -> u32 {
        if self.dark { 0x38bdf8 } else { 0x0284c7 }
    }

    pub fn success(self) -> u32 {
        if self.dark { 0x34d399 } else { 0x059669 }
    }

    #[allow(dead_code)]
    pub fn warning(self) -> u32 {
        if self.dark { 0xfbbf24 } else { 0xd97706 }
    }

    pub fn danger(self) -> u32 {
        if self.dark { 0xf87171 } else { 0xdc2626 }
    }
}

/// 东八区（Asia/Shanghai, UTC+8）固定偏移。
pub fn cst_offset() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).expect("UTC+8 偏移合法")
}

/// 返回当前东八区 `HH:mm UTC+8` 格式字符串。
pub fn now_cst_hm() -> String {
    let now = Utc::now().with_timezone(&cst_offset());
    format!("{} UTC+8", now.format("%H:%M"))
}

/// 返回当前东八区 `HH:mm:ss UTC+8` 格式字符串。
pub fn now_cst_hms() -> String {
    let now = Utc::now().with_timezone(&cst_offset());
    format!("{} UTC+8", now.format("%H:%M:%S"))
}

/// 将内嵌在 EXE 资源（ID = 1）的液态玻璃图标应用到窗口大小图标。
pub fn apply_app_icon(window: HWND) {
    unsafe {
        let module = GetModuleHandleW(null_mut());
        let icon_id = std::ptr::without_provenance::<u16>(1);
        let big = LoadImageW(module, icon_id, IMAGE_ICON, 32, 32, LR_SHARED);
        if !big.is_null() {
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, big as isize);
        }
        let small = LoadImageW(module, icon_id, IMAGE_ICON, 16, 16, LR_SHARED);
        if !small.is_null() {
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
    }
}

/// 为无边框液态玻璃窗口启用 DWM 圆角、深色模式属性与柔和原生投影（无灰标题栏）。
pub fn apply_frameless_dwm(window: HWND, dark: bool) {
    let dark_val = i32::from(dark);
    let corner = DWMWCP_ROUND;
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark_val).cast(),
            size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corner).cast(),
            size_of::<i32>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(window, &margins);
    }
}

/// 原版 Git「拾玖说跨境AI」48×48 圆形黑金品牌徽标（BGRA 原始字节流）。
const BRAND_CIRCLE_48: &[u8] = include_bytes!("../assets/brand_circle_48.bgra");

const BRAND_CIRCLE_96: &[u8] = include_bytes!("../assets/brand_circle_96.bgra");

/// 原版 C# 四段渐变，玻璃底按明暗分别调节亮度。
pub fn rainbow_rgb(t: f32, dark: bool, classic: bool) -> (i32, i32, i32) {
    let t = t.clamp(0.0, 1.0);
    let stops: [(f32, (f32, f32, f32)); 4] = if dark {
        [
            (0.00, (255.0, 158.0, 96.0)),
            (0.34, (255.0, 138.0, 188.0)),
            (0.68, (208.0, 165.0, 255.0)),
            (1.00, (108.0, 206.0, 255.0)),
        ]
    } else if classic {
        [
            (0.00, (255.0, 137.0, 47.0)),
            (0.34, (255.0, 48.0, 145.0)),
            (0.68, (158.0, 75.0, 255.0)),
            (1.00, (70.0, 196.0, 255.0)),
        ]
    } else {
        [
            // Preserve the four original hues, with darker ink for pale surfaces.
            (0.00, (173.0, 60.0, 0.0)),
            (0.34, (181.0, 15.0, 92.0)),
            (0.68, (110.0, 43.0, 185.0)),
            (1.00, (0.0, 92.0, 153.0)),
        ]
    };
    for pair in stops.windows(2) {
        let (p0, c0) = pair[0];
        let (p1, c1) = pair[1];
        if t <= p1 {
            let k = ((t - p0) / (p1 - p0).max(0.0001)).clamp(0.0, 1.0);
            return (
                (c0.0 + (c1.0 - c0.0) * k).round() as i32,
                (c0.1 + (c1.1 - c0.1) * k).round() as i32,
                (c0.2 + (c1.2 - c0.2) * k).round() as i32,
            );
        }
    }
    let last = stops[3].1;
    (last.0 as i32, last.1 as i32, last.2 as i32)
}

/// 在任意 32bpp 顶部向下 BGRA 像素缓冲区中逐像素绘制水平七彩渐变单行文字（零锯齿、高对比）。
#[allow(clippy::too_many_arguments)]
pub fn draw_text_pixels(
    dst_pixels: &mut [u32],
    dst_w: i32,
    dst_h: i32,
    rect: RECT,
    text: &str,
    height_px: i32,
    weight: i32,
    align: u32,
    dark: bool,
    face: &str,
    premultiply_alpha: bool,
    mono: Option<(i32, i32, i32)>,
) {
    let rw = (rect.right - rect.left).min(dst_w);
    let rh = (rect.bottom - rect.top).min(dst_h);
    if rw <= 0 || rh <= 0 || text.is_empty() {
        return;
    }
    // Above the embedded bitmap strikes YaHei yields an outline mask. Resolve
    // it once to grayscale before blending, never use subpixel RGB on glass.
    let (mw, mh) = (rw * 2, rh * 2);
    let Some(mask_canvas) = Canvas::new(mw, mh) else {
        return;
    };
    let encoded = wide(text);
    unsafe {
        std::ptr::write_bytes(mask_canvas.pixels, 0, (mw * mh) as usize);
        let font = CreateFontW(
            -height_px.max(10) * 2,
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
            ANTIALIASED_QUALITY as u32,
            0,
            wide(face).as_ptr(),
        );
        let old_font = SelectObject(mask_canvas.dc, font);
        let old_mode = SetBkMode(mask_canvas.dc, TRANSPARENT as i32);
        let old_col = SetTextColor(mask_canvas.dc, 0x00ff_ffff);
        let mut local_rect = RECT {
            left: 0,
            top: 0,
            right: mw,
            bottom: mh,
        };
        DrawTextW(
            mask_canvas.dc,
            encoded.as_ptr(),
            (encoded.len() - 1) as i32,
            &mut local_rect,
            align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        GdiFlush();
        SetTextColor(mask_canvas.dc, old_col);
        SetBkMode(mask_canvas.dc, old_mode);
        SelectObject(mask_canvas.dc, old_font);
        DeleteObject(font);
    }

    let mask_slice =
        unsafe { std::slice::from_raw_parts_mut(mask_canvas.pixels, (mw * mh) as usize) };
    // Resolve in place. Each output pixel precedes the next unread pair.
    for y in 0..rh as usize {
        for x in 0..rw as usize {
            let i = 2 * (y * mw as usize + x);
            let j = i + mw as usize;
            let sum = (mask_slice[i] & 255) + (mask_slice[i + 1] & 255)
                + (mask_slice[j] & 255) + (mask_slice[j + 1] & 255);
            mask_slice[y * rw as usize + x] = (sum + 2) / 4;
        }
    }
    // 计算实际有文字墨迹的水平跨度，让每个短词自身完整呈现橙->红->紫->蓝的绚丽渐变
    let mut min_x = rw;
    let mut max_x = 0;
    let (mut min_y, mut max_y) = (rh, 0);
    for y in 0..rh {
        let row = &mask_slice[(y * rw) as usize..((y + 1) * rw) as usize];
        for (x, &p) in row.iter().enumerate() {
            if (p & 0x00ff_ffff) != 0 {
                min_y = min_y.min(y);
                max_y = y;
                let xi = x as i32;
                if xi < min_x {
                    min_x = xi;
                }
                if xi > max_x {
                    max_x = xi;
                }
            }
        }
    }
    if min_x > max_x {
        return;
    }
    let span = (max_x - min_x).max(1) as f32;
    let classic = premultiply_alpha && crate::SETTINGS.with(|s| {
        s.borrow().string("Theme", glass::THEME) == "RainbowText"
    });

    // GDI centers the font cell. Align the actual ink to the capsule instead.
    let offset_x = if align & DT_CENTER != 0 { (rw - 1 - min_x - max_x) / 2 } else { 0 };
    let offset_y = (rh - 1 - min_y - max_y) / 2;
    for y in min_y..=max_y {
        let dy = rect.top + y + offset_y;
        if dy < 0 || dy >= dst_h {
            continue;
        }
        for x in min_x..=max_x {
            let dx = rect.left + x + offset_x;
            if dx < 0 || dx >= dst_w {
                continue;
            }
            let coverage = mask_slice[(y * rw + x) as usize] as i32;
            let alpha = coverage + coverage * (255 - coverage) / 592;
            if alpha == 0 {
                continue;
            }
            let t = (x - min_x) as f32 / span;
            let col = mono.unwrap_or_else(|| rainbow_rgb(t, dark, classic));
            let idx = (dy * dst_w + dx) as usize;
            if premultiply_alpha {
                // 目标为预乘 ARGB（用于 UpdateLayeredWindow 透明层）
                let dst = dst_pixels[idx];
                let da = ((dst >> 24) & 0xff) as i32;
                let dr = ((dst >> 16) & 0xff) as i32;
                let dg = ((dst >> 8) & 0xff) as i32;
                let db = (dst & 0xff) as i32;
                let inv = 255 - alpha;
                let out_a = (alpha + (da * inv + 127) / 255).clamp(0, 255);
                let out_r = ((col.0 * alpha + dr * inv + 127) / 255).clamp(0, out_a);
                let out_g = ((col.1 * alpha + dg * inv + 127) / 255).clamp(0, out_a);
                let out_b = ((col.2 * alpha + db * inv + 127) / 255).clamp(0, out_a);
                dst_pixels[idx] = ((out_a as u32) << 24)
                    | ((out_r as u32) << 16)
                    | ((out_g as u32) << 8)
                    | (out_b as u32);
            } else {
                dst_pixels[idx] = blend_rgb(dst_pixels[idx], col, alpha);
            }
        }
    }
}

/// 32bpp 离屏光学与前景分离画布。
pub struct Canvas {
    pub(crate) dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = null_mut();
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if dib.is_null() {
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, dib);
            Some(Self {
                dc,
                dib,
                previous,
                pixels: pixels.cast(),
                width,
                height,
            })
        }
    }

    pub(crate) fn slice_mut(&mut self) -> &mut [u32] {
        unsafe { GdiFlush(); }
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize) }
    }

    /// 绘制 L0 银冰珍珠 / 深海极光共享底景（像素级对齐 Launcher v1.8.11 光学参数）。
    pub fn fill_backdrop(&mut self, theme: ThemeSpec) {
        let w = self.width as usize;
        let h = self.height as usize;
        let inv_w = 1.0 / (w.max(1) as f32);
        let inv_h = 1.0 / (h.max(1) as f32);
        let solid = theme.mode == SurfaceMode::Solid;
        let dark = theme.dark;
        let data = self.slice_mut();

        for y in 0..h {
            let v = y as f32 * inv_h;
            for x in 0..w {
                let u = x as f32 * inv_w;
                let rgb = if solid {
                    if dark { (14, 21, 36) } else { (236, 242, 250) }
                } else if dark {
                    // 深海极光底景：#0C1322 -> #111A2E -> #0E1526 + 3 处柔和极光光斑 + 斜向焦散带
                    let t = (u * 0.45 + v * 0.55).clamp(0.0, 1.0);
                    let (mut r, mut g, mut b) = if t < 0.52 {
                        let k = t / 0.52;
                        (12.0 + 5.0 * k, 19.0 + 7.0 * k, 34.0 + 12.0 * k)
                    } else {
                        let k = (t - 0.52) / 0.48;
                        (17.0 - 3.0 * k, 26.0 - 5.0 * k, 46.0 - 8.0 * k)
                    };
                    let cool = (-((u - 0.16).powi(2) * 5.2 + (v - 0.08).powi(2) * 5.0)).exp();
                    let lav = (-((u - 0.62).powi(2) * 5.0 + (v - 0.14).powi(2) * 5.2)).exp();
                    let warm = (-((u - 0.80).powi(2) * 4.8 + (v - 0.72).powi(2) * 4.8)).exp();
                    // 斜向焦散折射带
                    let diag = (u - v * 0.55 - 0.28).abs();
                    let caustic = (1.0 - diag / 0.22).clamp(0.0, 1.0);
                    r += cool * 3.0 + lav * 20.0 + warm * 7.0 + caustic * 7.0;
                    g += cool * 35.0 + lav * 8.0 + warm * 20.0 + caustic * 10.0;
                    b += cool * 56.0 + lav * 40.0 + warm * 34.0 + caustic * 14.0;
                    (r as i32, g as i32, b as i32)
                } else {
                    // 银冰珍珠雾光画布：#DCE9F8 -> #EAF2FB -> #EFECF9 + 3 处极光光斑 + 斜向焦散带
                    let t = (u * 0.45 + v * 0.55).clamp(0.0, 1.0);
                    let (mut r, mut g, mut b) = if t < 0.52 {
                        let k = t / 0.52;
                        (218.0 + 15.0 * k, 232.0 + 10.0 * k, 248.0 + 3.0 * k)
                    } else {
                        let k = (t - 0.52) / 0.48;
                        (233.0 + 5.0 * k, 242.0 - 6.0 * k, 251.0 - 2.0 * k)
                    };
                    let cool = (-((u - 0.14).powi(2) * 4.8 + (v - 0.08).powi(2) * 4.8)).exp();
                    let lav = (-((u - 0.62).powi(2) * 4.8 + (v - 0.14).powi(2) * 5.0)).exp();
                    let warm = (-((u - 0.82).powi(2) * 4.8 + (v - 0.74).powi(2) * 4.8)).exp();
                    let diag = (u - v * 0.55 - 0.26).abs();
                    let caustic = (1.0 - diag / 0.24).clamp(0.0, 1.0);
                    r = r - cool * 10.0 - lav * 2.0 + warm * 7.0 + caustic * 12.0;
                    g = g + cool * 7.0 - lav * 7.0 - warm * 1.0 + caustic * 12.0;
                    b = b + cool * 6.0 + lav * 4.0 - warm * 4.0 + caustic * 8.0;
                    (r as i32, g as i32, b as i32)
                };
                data[y * w + x] = pack_rgb(rgb.0, rgb.1, rgb.2);
            }
        }
    }

    /// 绘制外层窗口细棱边（去塑料白边，非均匀镜面高光）。
    pub fn draw_window_border(&mut self, theme: ThemeSpec) {
        let rect = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        let (top_col, bot_col) = if theme.dark {
            (0x46638c, 0x1e2c42)
        } else {
            (0xffffff, 0xc3d6eb)
        };
        self.stroke_rect_gradient(rect, top_col, bot_col, if theme.dark { 170 } else { 210 });
    }

    /// 绘制 L1/L2 液态玻璃卡片（含柔和投影、顶部弧形弯月高光、非均匀镜面边与极细内暗缝）。
    pub fn fill_glass_card(
        &mut self,
        rect: RECT,
        radius: f32,
        theme: ThemeSpec,
        elevated: bool,
    ) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let w = self.width;
        let h = self.height;
        let (x0, y0, x1, y1) = (
            (rect.left - 8).max(0),
            (rect.top - 4).max(0),
            (rect.right + 8).min(w),
            (rect.bottom + 12).min(h),
        );
        let cx = (rect.left + rect.right) as f32 * 0.5;
        let cy = (rect.top + rect.bottom) as f32 * 0.5;
        let hx = (rect.right - rect.left) as f32 * 0.5;
        let hy = (rect.bottom - rect.top) as f32 * 0.5;
        let r = radius.min(hx).min(hy).max(2.0);

        let (top_rgb, top_a, bot_rgb, bot_a) = match (theme.dark, theme.mode, elevated) {
            (true, SurfaceMode::Solid, true) => ((28, 37, 58), 255, (24, 32, 50), 255),
            (true, SurfaceMode::Solid, false) => ((24, 32, 50), 255, (21, 29, 46), 255),
            (false, SurfaceMode::Solid, true) => ((255, 255, 255), 255, (248, 251, 255), 255),
            (false, SurfaceMode::Solid, false) => ((250, 252, 255), 255, (244, 248, 253), 255),
            (true, SurfaceMode::Crystal, true) => ((28, 42, 70), 178, (18, 28, 50), 146),
            (true, SurfaceMode::Crystal, false) => ((22, 34, 58), 156, (15, 24, 42), 132),
            (false, SurfaceMode::Crystal, true) => ((255, 255, 255), 204, (232, 243, 255), 148),
            (false, SurfaceMode::Crystal, false) => ((255, 255, 255), 182, (234, 244, 255), 134),
            (true, SurfaceMode::Balanced, true) => ((28, 40, 68), 206, (18, 28, 50), 172),
            (true, SurfaceMode::Balanced, false) => ((22, 32, 56), 188, (16, 24, 44), 158),
            (false, SurfaceMode::Balanced, true) => ((255, 255, 255), 228, (236, 245, 255), 178),
            (false, SurfaceMode::Balanced, false) => ((255, 255, 255), 206, (236, 244, 254), 162),
        };

        let data = self.slice_mut();
        let stride = w as usize;
        let card_h = (rect.bottom - rect.top).max(1) as f32;
        let card_w = (rect.right - rect.left).max(1) as f32;

        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let ny = ((fy - rect.top as f32) / card_h).clamp(0.0, 1.0);
            let cur_rgb = (
                (top_rgb.0 as f32 * (1.0 - ny) + bot_rgb.0 as f32 * ny) as i32,
                (top_rgb.1 as f32 * (1.0 - ny) + bot_rgb.1 as f32 * ny) as i32,
                (top_rgb.2 as f32 * (1.0 - ny) + bot_rgb.2 as f32 * ny) as i32,
            );
            let cur_a = top_a as f32 * (1.0 - ny) + bot_a as f32 * ny;
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let sd = sd_rrect(fx - cx, fy - cy, hx, hy, r);
                let idx = py as usize * stride + px as usize;

                if sd > 0.75 {
                    // 双层环境接触阴影（近接触 + 远漫射）
                    if theme.mode != SurfaceMode::Solid {
                        let sd_near = sd_rrect(fx - cx, fy - (cy + 2.0), hx, hy, r);
                        let sd_far = sd_rrect(fx - cx, fy - (cy + 2.8), hx, hy, r);
                        let mut sh_a = 0.0f32;
                        if sd_near < 4.5 {
                            let t = 1.0 - sd_near.max(0.0) / 4.5;
                            sh_a += t * t * if theme.dark { 48.0 } else { 21.0 };
                        }
                        if sd_far < 8.0 {
                            let t = 1.0 - sd_far.max(0.0) / 8.0;
                            sh_a += t * t * if theme.dark { 28.0 } else { 10.0 };
                        }
                        if sh_a > 0.5 {
                            let sh_col = if theme.dark { (2, 6, 18) } else { (30, 58, 108) };
                            data[idx] = blend_rgb(data[idx], sh_col, sh_a as i32);
                        }
                    }
                    continue;
                }

                let cov = (0.75 - sd).clamp(0.0, 1.0);
                let a = (cur_a * cov) as i32;
                let mut col = blend_rgb(data[idx], cur_rgb, a);

                if theme.mode != SurfaceMode::Solid && cov > 0.15 {
                    let edge = (-sd).max(0.0);
                    let nx = ((fx - rect.left as f32) / card_w).clamp(0.0, 1.0);

                    // 顶部曲面弯月釉光（前 26%）
                    if ny < 0.26 {
                        let vert = 1.0 - ny / 0.26;
                        let horiz = 1.0 - ((nx - 0.42) * 1.35).powi(2);
                        if horiz > 0.0 {
                            let ca = (horiz * vert * vert * if theme.dark { 28.0 } else { 66.0 } * cov) as i32;
                            col = blend_rgb(col, (255, 255, 255), ca);
                        }
                    }

                    // 超细 1px 双层棱镜边：外冷灰蓝细边 + 内顶部纯白高光 + 底缘淡冰蓝回光
                    if edge < 1.15 {
                        let rim_cov = ((1.15 - edge) / 1.15 * cov).clamp(0.0, 1.0);
                        let (outer_col, outer_a) = if theme.dark {
                            if ny < 0.45 { ((255, 255, 255), 98.0) } else { ((125, 211, 252), 78.0) }
                        } else if ny < 0.30 {
                            ((255, 255, 255), 228.0)
                        } else {
                            ((122, 154, 196), 138.0)
                        };
                        col = blend_rgb(col, outer_col, (outer_a * rim_cov) as i32);
                    } else if edge < 2.2 {
                        let inner_cov = (1.0 - (edge - 1.65).abs() / 0.55).clamp(0.0, 1.0) * cov;
                        if ny < 0.40 {
                            let hi_a = (inner_cov * (0.45 + 0.55 * (1.0 - (nx - 0.36).abs())) * if theme.dark { 34.0 } else { 154.0 }) as i32;
                            col = blend_rgb(col, (255, 255, 255), hi_a);
                        } else if ny > 0.72 {
                            let bot_a = (inner_cov * if theme.dark { 42.0 } else { 72.0 }) as i32;
                            col = blend_rgb(col, (165, 212, 255), bot_a);
                        }
                    }
                } else if theme.mode == SurfaceMode::Solid && (-sd) < 1.15 {
                    let border = if theme.dark { (62, 82, 114) } else { (176, 194, 216) };
                    col = blend_rgb(col, border, (220.0 * cov) as i32);
                }
                data[idx] = col;
            }
        }
    }

    /// 绘制卡片内部实色/低透明圆角胶囊或按钮（支持可选顶部微弯月釉光，避免玻璃叠玻璃）。
    pub fn fill_round_rect(
        &mut self,
        rect: RECT,
        radius: f32,
        fill_rgb: u32,
        fill_alpha: u8,
        border_rgb: u32,
        border_alpha: u8,
    ) {
        self.fill_round_rect_styled(rect, radius, fill_rgb, fill_alpha, border_rgb, border_alpha, 0, false);
    }

    /// 绘制带顶部弯月釉光或内顶凹影的精致圆角胶囊（用于分段槽、按钮、晶珠与液态雷达卡）。
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_rect_styled(
        &mut self,
        rect: RECT,
        radius: f32,
        fill_rgb: u32,
        fill_alpha: u8,
        border_rgb: u32,
        border_alpha: u8,
        top_glaze_alpha: u8,
        recessed_top_shadow: bool,
    ) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let w = self.width;
        let h = self.height;
        let (x0, y0, x1, y1) = (
            rect.left.max(0),
            rect.top.max(0),
            rect.right.min(w),
            rect.bottom.min(h),
        );
        let cx = (rect.left + rect.right) as f32 * 0.5;
        let cy = (rect.top + rect.bottom) as f32 * 0.5;
        let hx = (rect.right - rect.left) as f32 * 0.5;
        let hy = (rect.bottom - rect.top) as f32 * 0.5;
        let r = radius.min(hx).min(hy).max(1.0);
        let fc = unpack_rgb(fill_rgb);
        let bc = unpack_rgb(border_rgb);
        let rect_h = (rect.bottom - rect.top).max(1) as f32;
        let rect_w = (rect.right - rect.left).max(1) as f32;
        let data = self.slice_mut();
        let stride = w as usize;

        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let ny = ((fy - rect.top as f32) / rect_h).clamp(0.0, 1.0);
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let sd = sd_rrect(fx - cx, fy - cy, hx, hy, r);
                if sd > 0.7 {
                    continue;
                }
                let cov = (0.7 - sd).clamp(0.0, 1.0);
                let idx = py as usize * stride + px as usize;
                let mut col = blend_rgb(data[idx], fc, (fill_alpha as f32 * cov) as i32);

                if top_glaze_alpha > 0 && ny < 0.42 {
                    let nx = ((fx - rect.left as f32) / rect_w).clamp(0.0, 1.0);
                    let vert = 1.0 - ny / 0.42;
                    let horiz = (1.0 - ((nx - 0.5) * 1.45).powi(2)).clamp(0.0, 1.0);
                    let ga = (vert * vert * (0.4 + 0.6 * horiz) * f32::from(top_glaze_alpha) * cov) as i32;
                    if ga > 0 {
                        col = blend_rgb(col, (255, 255, 255), ga);
                    }
                }
                if recessed_top_shadow && ny < 0.22 {
                    let sa = ((1.0 - ny / 0.22) * 30.0 * cov) as i32;
                    if sa > 0 {
                        col = blend_rgb(col, (10, 24, 48), sa);
                    }
                }
                if border_alpha > 0 && (-sd) < 1.15 {
                    let ba = ((1.15 - (-sd).max(0.0)).clamp(0.0, 1.0)
                        * border_alpha as f32
                        * cov) as i32;
                    col = blend_rgb(col, bc, ba);
                }
                data[idx] = col;
            }
        }
    }

    /// 绘制紧凑单行操作按钮（主按钮克制染色，次级按钮半实色清晰边界，绝不叠玻璃）。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_button(
        &mut self,
        rect: RECT,
        label: &str,
        primary: bool,
        active: bool,
        hovered: bool,
        disabled: bool,
        theme: ThemeSpec,
        dpi: i32,
    ) {
        let radius = (rect.bottom - rect.top) as f32 * 0.5;
        let (fill, fill_a, border, border_a, text_col) = if disabled {
            if theme.dark {
                (0x1f2b3d, 160, 0x33455e, 140, 0x627796)
            } else {
                (0xe5edf6, 180, 0xcbd8e8, 160, 0x8da0b8)
            }
        } else if primary {
            let base = if hovered {
                if theme.dark { 0x0072af } else { 0x035382 }
            } else {
                0x006baa
            };
            (base, 245, 0x7dd3fc, if hovered { 180 } else { 110 }, 0xffffff)
        } else if active {
            if theme.dark {
                (0x173a5e, 235, 0x38bdf8, 210, 0xe0f2fe)
            } else {
                (0xdbf0ff, 245, 0x0284c7, 200, 0x035388)
            }
        } else if hovered {
            if theme.dark {
                (0x283a54, 230, 0x6488b5, 190, 0xf8fbff)
            } else {
                (0xffffff, 245, 0x94b8de, 210, 0x0a2341)
            }
        } else if theme.dark {
            (0x1e2c42, 215, 0x3c5273, 175, 0xdce7f7)
        } else {
            (0xf4f8fd, 235, 0xc3d5ea, 195, 0x123254)
        };
        let glaze = if disabled || theme.mode == SurfaceMode::Solid {
            0
        } else if primary {
            78
        } else if theme.dark {
            34
        } else {
            64
        };
        self.fill_round_rect_styled(rect, radius, fill, fill_a, border, border_a, glaze, false);
        self.draw_text_single_line(
            rect,
            label,
            12 * dpi / 96,
            400,
            text_col,
            DT_CENTER,
            false,
        );
    }

    /// 绘制丝滑液态流光进度条（内凹磨砂玻璃细槽 + 渐变填充 + 顶部镜面反光丝）。
    pub fn draw_progress_bar(&mut self, rect: RECT, ratio: f32, theme: ThemeSpec) {
        let r = (rect.bottom - rect.top) as f32 * 0.5;
        let (track, track_border) = if theme.dark {
            (0x132034, 0x334d70)
        } else {
            (0xd8e6f5, 0xb8cfe8)
        };
        self.fill_round_rect_styled(
            rect,
            r,
            track,
            if theme.mode == SurfaceMode::Solid { 255 } else { 210 },
            track_border,
            155,
            0,
            theme.mode != SurfaceMode::Solid,
        );
        let fill_w = ((rect.right - rect.left) as f32 * ratio.clamp(0.0, 1.0)).round() as i32;
        if fill_w > 2 {
            let fill_rect = RECT {
                right: (rect.left + fill_w).min(rect.right),
                ..rect
            };
            let accent = if theme.dark { 0x38bdf8 } else { 0x0284c7 };
            self.fill_round_rect_styled(
                fill_rect,
                r,
                accent,
                245,
                0xbae6fd,
                165,
                if theme.mode == SurfaceMode::Solid { 0 } else { 88 },
                false,
            );
        }
    }

    /// 绘制原版「拾玖说跨境AI」黑金圆形品牌徽标（48×48 内嵌资源，外圈附极细液态玻璃微光环）。
    pub fn draw_brand_circle_logo(&mut self, x: i32, y: i32, size: i32) {
        if size <= 0 {
            return;
        }
        let halo_rect = RECT {
            left: x - 2,
            top: y - 2,
            right: x + size + 2,
            bottom: y + size + 2,
        };
        self.fill_round_rect_styled(
            halo_rect,
            (size + 4) as f32 * 0.5,
            0xffffff,
            42,
            0x93c5fd,
            140,
            72,
            false,
        );
        let w = self.width;
        let h = self.height;
        let data = self.slice_mut();
        let (src_sz, src) = if size <= 48 { (48usize, BRAND_CIRCLE_48) }
            else { (96usize, BRAND_CIRCLE_96) };
        for iy in 0..size {
            let py = y + iy;
            if py < 0 || py >= h {
                continue;
            }
            let sy = ((iy as f32 + 0.5) * src_sz as f32 / size as f32 - 0.5)
                .clamp(0.0, (src_sz - 1) as f32);
            for ix in 0..size {
                let px = x + ix;
                if px < 0 || px >= w {
                    continue;
                }
                let sx = ((ix as f32 + 0.5) * src_sz as f32 / size as f32 - 0.5)
                    .clamp(0.0, (src_sz - 1) as f32);
                let (ix, iy) = (sx as usize, sy as usize);
                let (ix1, iy1) = ((ix+1).min(src_sz-1), (iy+1).min(src_sz-1));
                let channel = |c: usize| {
                    let at = |x, y| src[(y * src_sz + x) * 4 + c] as f32;
                    let row = |y| at(ix,y) + sx.fract() * (at(ix1,y) - at(ix,y));
                    (row(iy) + sy.fract() * (row(iy1) - row(iy))).round() as i32
                };
                let (sb,sg,sr,sa) = (channel(0),channel(1),channel(2),channel(3));
                let diameter = size as f32;
                let distance = (sx + 0.5 - src_sz as f32 * 0.5).hypot(sy + 0.5 - src_sz as f32 * 0.5);
                let coverage = (0.5 + diameter * (0.496 - distance / src_sz as f32)).clamp(0.0,1.0);
                let sa = (sa as f32 * coverage).round() as i32;
                if sa == 0 {
                    continue;
                }
                let idx = (py * w + px) as usize;
                data[idx] = blend_rgb(data[idx], (sr, sg, sb), sa);
            }
        }
    }

    /// 在当前画布上绘制逐像素七彩渐变单行文字。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rainbow_text(
        &mut self,
        rect: RECT,
        text: &str,
        height_px: i32,
        weight: i32,
        align: u32,
        dark: bool,
    ) {
        let w = self.width;
        let h = self.height;
        let data = self.slice_mut();
        draw_text_pixels(
            data,
            w,
            h,
            rect,
            text,
            height_px,
            weight,
            align,
            dark,
            "Microsoft YaHei UI",
            false,
            None,
        );
    }

    /// 绘制支持七彩渐变字的液态玻璃胶囊按钮（对齐原版 rainbow-text-expanded.png）。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rainbow_button(
        &mut self,
        rect: RECT,
        label: &str,
        primary: bool,
        active: bool,
        hovered: bool,
        disabled: bool,
        rainbow_text: bool,
        theme: ThemeSpec,
        dpi: i32,
    ) {
        if !rainbow_text || primary || disabled {
            self.draw_button(rect, label, primary, active, hovered, disabled, theme, dpi);
            return;
        }
        let radius = (rect.bottom - rect.top) as f32 * 0.5;
        let (fill, fill_a, border, border_a) = if active {
            if theme.dark {
                (0x1f3a5c, 235, 0x5ea8f5, 200)
            } else {
                (0xd4ebff, 245, 0x3984c9, 235)
            }
        } else if hovered {
            if theme.dark {
                (0x283a54, 225, 0x6488b5, 190)
            } else {
                (0xffffff, 240, 0x94b8de, 210)
            }
        } else if theme.dark {
            (0x1c2a40, 205, 0x3b5273, 165)
        } else {
            (0xf5f9ff, 222, 0xabc7e4, 184)
        };
        let glaze = if theme.mode == SurfaceMode::Solid {
            0
        } else if active {
            if theme.dark { 46 } else { 78 }
        } else if theme.dark {
            28
        } else {
            58
        };
        self.fill_round_rect_styled(rect, radius, fill, fill_a, border, border_a, glaze, false);
        self.draw_rainbow_text(
            rect,
            label,
            12 * dpi / 96,
            400,
            DT_CENTER,
            theme.dark,
        );
    }

    /// 绘制液态玻璃品牌 Logo（直接调用 `brand_icon::render_logo_bgra`）。
    pub fn draw_brand_logo(&mut self, x: i32, y: i32, size: i32) {
        if size <= 0 {
            return;
        }
        let icon = brand_icon::render_logo_bgra(size as u32);
        let w = self.width;
        let h = self.height;
        let data = self.slice_mut();
        let s = size as usize;
        for iy in 0..s {
            let py = y + iy as i32;
            if py < 0 || py >= h {
                continue;
            }
            for ix in 0..s {
                let px = x + ix as i32;
                if px < 0 || px >= w {
                    continue;
                }
                let src = icon[iy * s + ix];
                let a = ((src >> 24) & 0xff) as i32;
                if a == 0 {
                    continue;
                }
                let rgb = (
                    ((src >> 16) & 0xff) as i32,
                    ((src >> 8) & 0xff) as i32,
                    (src & 0xff) as i32,
                );
                let idx = py as usize * w as usize + px as usize;
                data[idx] = blend_rgb(data[idx], rgb, a);
            }
        }
    }

    /// 绘制顶栏 24×24 精致液态玻璃圆珠按钮（支持：深浅主题切换 / 材质切换 / 最小化 / 关闭）。
    pub fn draw_top_orb(&mut self, rect: RECT, kind: u8, hovered: bool, theme: ThemeSpec) {
        let is_close = kind == 3;
        let r = (rect.right - rect.left).min(rect.bottom - rect.top) as f32 * 0.5;
        let (fill, fill_a, border, sym_col) = if is_close && hovered {
            (0xef4444, 235, 0xfca5a5, 0xffffff)
        } else if hovered {
            if theme.dark {
                (0x3a5178, 225, 0x94c6f8, 0xf8fbff)
            } else {
                (0xffffff, 245, 0x7e9ec8, 0x121d30)
            }
        } else if theme.dark {
            (0x23334f, 195, 0x6285b3, 0xc4d4ec)
        } else {
            (0xffffff, 205, 0x7e9ec8, 0x384862)
        };
        self.fill_round_rect_styled(
            rect,
            r,
            fill,
            fill_a,
            border,
            if theme.dark { 155 } else { 165 },
            if theme.mode == SurfaceMode::Solid {
                0
            } else if theme.dark {
                48
            } else {
                92
            },
            false,
        );
        // Signed distances keep the four glyphs concentric at fractional DPI.
        let scale = (rect.right - rect.left) as f32 / 24.0;
        let (cx,cy) = ((rect.left + rect.right) as f32 * 0.5, (rect.top + rect.bottom) as f32 * 0.5);
        let (w,h) = (self.width, self.height);
        let data = self.slice_mut();
        for py in rect.top.max(0)..rect.bottom.min(h) {
            for px in rect.left.max(0)..rect.right.min(w) {
                let x = (px as f32 + 0.5 - cx) / scale;
                let y = (py as f32 + 0.5 - cy) / scale;
                let radius = x.hypot(y);
                let d = match kind {
                    0 if theme.dark => {
                        let ray = x.abs().min(y.abs()).min((x.abs()-y.abs()).abs() * std::f32::consts::FRAC_1_SQRT_2);
                        (radius-2.8).abs().min(ray.max((radius-5.15).abs()-0.35))
                    }
                    0 => ((x+0.2).hypot(y-0.3)-4.9).max(4.6-(x-2.5).hypot(y+2.0))+0.5,
                    1 => (x.abs()+y.abs()-5.35).abs() * std::f32::consts::FRAC_1_SQRT_2,
                    2 => y.abs().max(x.abs()-4.6),
                    _ => ((x.abs()-y.abs()).abs() * std::f32::consts::FRAC_1_SQRT_2).max(x.abs().max(y.abs())-3.8),
                };
                let alpha = ((0.55-d)*scale+0.5).clamp(0.0,1.0);
                let i = (py*w+px) as usize;
                data[i] = blend_rgb(data[i], unpack_rgb(sym_col), (alpha*255.0) as i32);
            }
        }
    }

    /// 绘制无边框顶栏液态圆球控制按钮（最小化 / 关闭）。
    pub fn draw_window_orb(
        &mut self,
        rect: RECT,
        is_close: bool,
        hovered: bool,
        theme: ThemeSpec,
    ) {
        let r = (rect.right - rect.left).min(rect.bottom - rect.top) as f32 * 0.5;
        let (fill, fill_a, border, sym_col) = if is_close && hovered {
            (0xef4444, 240, 0xfca5a5, 0xffffff)
        } else if hovered {
            if theme.dark {
                (0x334969, 230, 0x7da4d4, 0xf8fbff)
            } else {
                (0xffffff, 245, 0x94b8de, 0x0a2341)
            }
        } else if theme.dark {
            (0x21314a, 200, 0x425b80, 0xb8cce6)
        } else {
            (0xf2f7fd, 225, 0xc3d6eb, 0x3b5575)
        };
        self.fill_round_rect(rect, r, fill, fill_a, border, 180);
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let half = ((rect.right - rect.left) / 5).max(3);
        unsafe {
            let pen = CreatePen(PS_SOLID, 2, rgb_to_bgr(sym_col));
            let old = SelectObject(self.dc, pen);
            if is_close {
                MoveToEx(self.dc, cx - half, cy - half, null_mut());
                LineTo(self.dc, cx + half + 1, cy + half + 1);
                MoveToEx(self.dc, cx + half, cy - half, null_mut());
                LineTo(self.dc, cx - half - 1, cy + half + 1);
            } else {
                MoveToEx(self.dc, cx - half, cy, null_mut());
                LineTo(self.dc, cx + half + 1, cy);
            }
            SelectObject(self.dc, old);
            DeleteObject(pen);
        }
    }

    /// 绘制单行锐利 ClearType 文本（强制禁换行 + 省略号保护）。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_single_line(
        &mut self,
        rect: RECT,
        text: &str,
        height_px: i32,
        weight: i32,
        color_rgb: u32,
        align: u32,
        mono: bool,
    ) {
        let face = if mono && text.is_ascii() { "Consolas" } else { "Microsoft YaHei UI" };
        let (w, h) = (self.width, self.height);
        draw_text_pixels(self.slice_mut(), w, h, rect, text, height_px, weight, align,
            false, face, false, Some(unpack_rgb(color_rgb)));
    }

    /// 绘制多行自动换行说明文本（仅用于详情/状态描述区，不用于按钮）。
    #[allow(dead_code)]
    pub fn draw_text_multiline(
        &mut self,
        mut rect: RECT,
        text: &str,
        height_px: i32,
        weight: i32,
        color_rgb: u32,
    ) {
        let encoded = wide(text);
        unsafe {
            let font = CreateFontW(
                -height_px.max(10),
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
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Microsoft YaHei UI").as_ptr(),
            );
            let old_font = SelectObject(self.dc, font);
            let old_mode = SetBkMode(self.dc, TRANSPARENT as i32);
            let old_col = SetTextColor(self.dc, rgb_to_bgr(color_rgb));
            DrawTextW(
                self.dc,
                encoded.as_ptr(),
                (encoded.len() - 1) as i32,
                &mut rect,
                DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
            );
            SetTextColor(self.dc, old_col);
            SetBkMode(self.dc, old_mode);
            SelectObject(self.dc, old_font);
            DeleteObject(font);
        }
    }

    /// 对整张无边框窗体执行 16px 抗锯齿圆角裁切（四角外像素 alpha=0）并沿圆角外缘绘制 1px 双层棱镜闭合描边。
    /// 在 `liquid_glass=true` 且非 `Solid` 纯净模式时，按 `Balanced` / `Crystal` 赋予真实窗口级半透明 Alpha 层级；
    /// `Solid` 模式或非液态玻璃主题保持 `alpha=255` 高对比无障碍降级。
    /// 返回的像素缓冲为标准 32bpp 预乘 ARGB，可直接用于 `UpdateLayeredWindow` 或带透明通道导出。
    pub fn apply_rounded_window_mask(&mut self, radius: f32, theme: ThemeSpec, liquid_glass: bool) {
        let w = self.width;
        let h = self.height;
        if w <= 2 || h <= 2 {
            return;
        }
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let hx = w as f32 * 0.5;
        let hy = h as f32 * 0.5;
        let r = radius.min(hx).min(hy).max(2.0);
        let interior_alpha: f32 = if !liquid_glass || theme.mode == SurfaceMode::Solid {
            255.0
        } else {
            match (theme.dark, theme.mode) {
                (false, SurfaceMode::Crystal) => 218.0,
                (true, SurfaceMode::Crystal) => 222.0,
                (false, SurfaceMode::Balanced) => 238.0,
                (true, SurfaceMode::Balanced) => 240.0,
                (_, SurfaceMode::Solid) => 255.0,
            }
        };
        let (top_bc, bot_bc, border_a) = if theme.dark {
            if liquid_glass && theme.mode != SurfaceMode::Solid {
                ((220.0f32, 236.0f32, 255.0f32), (82.0f32, 134.0f32, 198.0f32), 0.78f32)
            } else {
                ((86.0f32, 118.0f32, 162.0f32), (48.0f32, 70.0f32, 104.0f32), 0.72f32)
            }
        } else if liquid_glass && theme.mode != SurfaceMode::Solid {
            ((255.0f32, 255.0f32, 255.0f32), (146.0f32, 184.0f32, 224.0f32), 0.90f32)
        } else {
            ((196.0f32, 214.0f32, 234.0f32), (166.0f32, 188.0f32, 212.0f32), 0.85f32)
        };
        let inv_w = 1.0 / w.max(1) as f32;
        let inv_h = 1.0 / h.max(1) as f32;
        let data = self.slice_mut();
        let stride = w as usize;

        for py in 0..h {
            let fy = py as f32 + 0.5;
            let ny = fy * inv_h;
            for px in 0..w {
                let fx = px as f32 + 0.5;
                let nx = fx * inv_w;
                let sd = sd_rrect(fx - cx, fy - cy, hx, hy, r);
                let idx = py as usize * stride + px as usize;
                if sd > 0.75 {
                    data[idx] = 0;
                    continue;
                }
                let cov = (0.75 - sd).clamp(0.0, 1.0);
                let raw = data[idx];
                let mut cr = ((raw >> 16) & 0xff) as f32;
                let mut cg = ((raw >> 8) & 0xff) as f32;
                let mut cb = (raw & 0xff) as f32;
                let edge = (-sd).max(0.0);
                // Raise coverage on text and other high-contrast details so external
                // content never bleeds through their strokes.
                let lum = (cr * 0.21 + cg * 0.72 + cb * 0.07) / 255.0;
                let ink = if theme.dark { lum } else { 1.0 - lum };
                let mut pix_a = interior_alpha + (255.0 - interior_alpha)
                    * ((ink - 0.34) * 3.8).clamp(0.0, 1.0);
                // 对角双层棱镜高光描边（顶左纯白银亮，右下柔和冰蓝折射）
                let diag = (nx * 0.35 + ny * 0.65).clamp(0.0, 1.0);
                if edge < 1.35 {
                    let br = top_bc.0 * (1.0 - diag) + bot_bc.0 * diag;
                    let bg = top_bc.1 * (1.0 - diag) + bot_bc.1 * diag;
                    let bb = top_bc.2 * (1.0 - diag) + bot_bc.2 * diag;
                    let k = ((1.35 - edge) / 1.35).clamp(0.0, 1.0) * border_a;
                    cr = cr * (1.0 - k) + br * k;
                    cg = cg * (1.0 - k) + bg * k;
                    cb = cb * (1.0 - k) + bb * k;
                    if liquid_glass && theme.mode != SurfaceMode::Solid {
                        pix_a = pix_a.max(248.0);
                    }
                } else if liquid_glass && theme.mode != SurfaceMode::Solid && edge < 2.5 && ny < 0.38 {
                    // 内圈顶部微弯月反光丝
                    let inner = (1.0 - (edge - 1.55).abs() / 0.65).clamp(0.0, 1.0) * (1.0 - ny / 0.38);
                    let k = inner * (0.9 - (nx - 0.35).abs()) * if theme.dark { 0.26 } else { 0.68 };
                    cr = cr * (1.0 - k) + 255.0 * k;
                    cg = cg * (1.0 - k) + 255.0 * k;
                    cb = cb * (1.0 - k) + 255.0 * k;
                }
                let out_a = (cov * pix_a).round().clamp(0.0, 255.0) as u32;
                let pr = ((cr.round().clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                let pg = ((cg.round().clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                let pb = ((cb.round().clamp(0.0, 255.0) as u32) * out_a / 255).min(out_a);
                data[idx] = (out_a << 24) | (pr << 16) | (pg << 8) | pb;
            }
        }
    }

    /// 通过 `UpdateLayeredWindow` 将 32bpp 预乘抗锯齿圆角画布无闪烁呈现到分层窗口。
    pub fn present_layered(&self, window: HWND) -> bool {
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            GdiFlush();
            UpdateLayeredWindow(
                window,
                null_mut(),
                std::ptr::null(),
                &size,
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }

    /// 将离屏画布像素直接拷贝到 32bpp BGRA 缓冲区（保留四角透明 Alpha 通道供测试与预览导出）。
    pub fn copy_bgra_pixels(&self) -> Vec<u32> {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.pixels, (self.width * self.height) as usize).to_vec()
        }
    }

    /// 将离屏画布一次性无闪烁输出到目标 DC。
    pub fn present_to(&self, target: HDC) {
        unsafe {
            GdiFlush();
            BitBlt(target, 0, 0, self.width, self.height, self.dc, 0, 0, SRCCOPY);
        }
    }

    fn stroke_rect_gradient(&mut self, rect: RECT, top_rgb: u32, bot_rgb: u32, alpha: i32) {
        let width = self.width;
        let height = self.height;
        let w = width as usize;
        let h = height as usize;
        let tc = unpack_rgb(top_rgb);
        let bc = unpack_rgb(bot_rgb);
        let data = self.slice_mut();
        for x in rect.left.max(0) as usize..rect.right.min(width) as usize {
            data[x] = blend_rgb(data[x], tc, alpha);
            if h > 1 {
                data[(h - 1) * w + x] = blend_rgb(data[(h - 1) * w + x], bc, alpha / 2);
            }
        }
        for y in rect.top.max(0) as usize..rect.bottom.min(height) as usize {
            let t = y as f32 / h.max(1) as f32;
            let c = (
                (tc.0 as f32 * (1.0 - t) + bc.0 as f32 * t) as i32,
                (tc.1 as f32 * (1.0 - t) + bc.1 as f32 * t) as i32,
                (tc.2 as f32 * (1.0 - t) + bc.2 as f32 * t) as i32,
            );
            data[y * w] = blend_rgb(data[y * w], c, alpha * 3 / 4);
            if w > 1 {
                data[y * w + (w - 1)] = blend_rgb(data[y * w + (w - 1)], c, alpha * 3 / 4);
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.dib);
            DeleteDC(self.dc);
        }
    }
}

pub fn pt_in_rect(rect: RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

fn sd_rrect(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

fn unpack_rgb(rgb: u32) -> (i32, i32, i32) {
    (
        ((rgb >> 16) & 0xff) as i32,
        ((rgb >> 8) & 0xff) as i32,
        (rgb & 0xff) as i32,
    )
}

fn pack_rgb(r: i32, g: i32, b: i32) -> u32 {
    0xff00_0000
        | ((r.clamp(0, 255) as u32) << 16)
        | ((g.clamp(0, 255) as u32) << 8)
        | (b.clamp(0, 255) as u32)
}

fn rgb_to_bgr(rgb: u32) -> u32 {
    ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
}

fn blend_rgb(dst: u32, src: (i32, i32, i32), alpha: i32) -> u32 {
    let a = alpha.clamp(0, 255);
    let inv = 255 - a;
    let dr = ((dst >> 16) & 0xff) as i32;
    let dg = ((dst >> 8) & 0xff) as i32;
    let db = (dst & 0xff) as i32;
    pack_rgb(
        (dr * inv + src.0 * a + 127) / 255,
        (dg * inv + src.1 * a + 127) / 255,
        (db * inv + src.2 * a + 127) / 255,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cst_time_format_contains_explicit_utc_plus_8_marker() {
        let hm = now_cst_hm();
        let hms = now_cst_hms();
        assert!(hm.ends_with("UTC+8"), "应显式标注 UTC+8: {hm}");
        assert!(hms.ends_with("UTC+8"), "应显式标注 UTC+8: {hms}");
        assert_eq!(hm.len(), 11);
        assert_eq!(hms.len(), 14);
    }

    #[test]
    fn surface_mode_roundtrips_all_three_variants() {
        for mode in [SurfaceMode::Balanced, SurfaceMode::Crystal, SurfaceMode::Solid] {
            assert_eq!(SurfaceMode::from_setting(mode.as_setting()), mode);
        }
    }
}

#[test]
fn centered_ink_is_balanced_and_premultiplied_at_fractional_dpi() {
    for dpi in [96, 120, 144] {
        let (w,h) = (136 * dpi / 96, 24 * dpi / 96);
        for label in ["周: 94%", "PRO 200", "无限制"] {
            let mut data = vec![0; (w*h) as usize];
            draw_text_pixels(&mut data, w,h, RECT{left:0,top:0,right:w,bottom:h}, label,
                14*dpi/96, 400, DT_CENTER, false, "Microsoft YaHei UI", true, None);
            let (mut l,mut t,mut r,mut b) = (w,h,0,0);
            for (index,&p) in data.iter().enumerate() {
                let a = p>>24;
                assert!([0,8,16].iter().all(|shift| (p>>shift)&255 <= a));
                if a > 0 {
                    let (x,y) = (index as i32 % w,index as i32 / w);
                    l=l.min(x); t=t.min(y); r=r.max(x); b=b.max(y);
                }
            }
            assert!(l<r && t<b && t>0 && b<h-1);
            assert!((l+r+1-w).abs()<=1 && (t+b+1-h).abs()<=1);
        }
    }
}
