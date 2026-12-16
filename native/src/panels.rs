use super::*;
use std::cell::Cell;

pub const DETAILS: usize = 701;
pub const POST: usize = 702;
const DISMISS: usize = 703;
const GUIDE_BACK: usize = 704;
const GUIDE_NEXT: usize = 705;

thread_local! {
    pub static ACTION: Cell<usize> = const { Cell::new(0) };
    static GUIDE_STAGE: Cell<usize> = const { Cell::new(0) };
}

#[derive(Default)]
pub struct Panel {
    window: HWND,
    key: String,
    previous: Option<(RECT, String)>,
}

impl Panel {
    pub fn show(&mut self, owner: HWND, content: Option<(&str, &str)>, action: usize, offset: i32) {
        let Some((key, content)) = content else {
            if !self.window.is_null() {
                unsafe { ShowWindow(self.window, SW_HIDE) };
            }
            self.previous = None;
            return;
        };
        if self.window.is_null() {
            let (title, button) = if action == POST {
                ("额度重置预告", "查看原帖")
            } else {
                ("会话上下文", "Token 详情")
            };
            self.window = create(owner, title, button, action, false);
        }
        if self.window.is_null() {
            return;
        }
        unsafe {
            if self.key != key {
                self.key = key.to_owned();
                SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
                self.previous = None;
            }
            if GetWindowLongPtrW(self.window, GWLP_USERDATA) != 0 {
                return;
            }
            let Some(rect) = place(owner, 530, 34, offset) else {
                ShowWindow(self.window, SW_HIDE);
                self.previous = None;
                return;
            };
            if self
                .previous
                .as_ref()
                .is_some_and(|(old, text)| equal(old, &rect) && text == content)
            {
                return;
            }
            let dpi = GetDpiForWindow(owner).max(96) as i32;
            let scale = |x| x * dpi / 96;
            let width = rect.right - rect.left;
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                rect.left,
                rect.top,
                width,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            SetWindowPos(
                GetDlgItem(self.window, 1),
                null_mut(),
                scale(8),
                scale(8),
                width - scale(138),
                scale(22),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SetWindowPos(
                GetDlgItem(self.window, action as i32),
                null_mut(),
                width - scale(126),
                scale(4),
                scale(84),
                scale(26),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SetWindowPos(
                GetDlgItem(self.window, DISMISS as i32),
                null_mut(),
                width - scale(36),
                scale(4),
                scale(30),
                scale(26),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SetWindowTextW(GetDlgItem(self.window, 1), wide(content).as_ptr());
            self.previous = Some((rect, content.to_owned()));
        }
    }

    pub fn visible(&self) -> bool {
        !self.window.is_null() && unsafe { IsWindowVisible(self.window) != 0 }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if !self.window.is_null() {
            unsafe { DestroyWindow(self.window) };
        }
    }
}

fn equal(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

unsafe fn place(owner: HWND, width: i32, height: i32, offset: i32) -> Option<RECT> {
    unsafe {
        let mut anchor: RECT = std::mem::zeroed();
        if GetWindowRect(owner, &mut anchor) == 0 {
            return None;
        }
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        if GetMonitorInfoW(
            MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) == 0
        {
            return None;
        }
        let work = monitor.rcWork;
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let w = (width * dpi / 96).min(work.right - work.left);
        let h = height * dpi / 96;
        let gap = (4 + offset) * dpi / 96;
        let left =
            (anchor.left + (anchor.right - anchor.left - w) / 2).clamp(work.left, work.right - w);
        let top = if anchor.bottom + gap + h <= work.bottom {
            anchor.bottom + gap
        } else {
            anchor.top - gap - h
        };
        (w >= 260 && top >= work.top).then_some(RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        })
    }
}

fn create(owner: HWND, title: &str, button: &str, action: usize, framed: bool) -> HWND {
    unsafe {
        let name = wide("CodexOverlayNativeAuxiliary");
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module,
            lpszClassName: name.as_ptr(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | if framed { 0 } else { WS_EX_NOACTIVATE },
            name.as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP
                | if framed {
                    WS_CAPTION | WS_SYSMENU
                } else {
                    WS_BORDER
                },
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return window;
        }
        crate::glass_ui::apply_app_icon(window);
        if let Some(material) = glass::current() {
            material.frame(window);
        }
        child(window, "STATIC", "", 1);
        if action != 0 {
            child(window, "BUTTON", button, action);
        }
        if !framed {
            child(window, "BUTTON", "×", DISMISS);
        }
        window
    }
}

unsafe fn child(parent: HWND, class: &str, label: &str, id: usize) -> HWND {
    unsafe {
        let child = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(label).as_ptr(),
            WS_VISIBLE | WS_CHILD | if class == "BUTTON" { WS_TABSTOP } else { 0 },
            0,
            0,
            0,
            0,
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(
            child,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
        child
    }
}

pub fn details(owner: HWND, content: &str) {
    show_details(
        owner,
        content,
        "会话 Token 详情",
        "缓存计入输入。缺失计时的轮次不计入首 Token 均值。",
        360,
    );
}

#[allow(dead_code)]
pub fn quota_details(owner: HWND, content: &str) {
    show_details(
        owner,
        content,
        "额度详情",
        "额度显示为剩余量。时间已按东八区 (UTC+8) 格式化。",
        520,
    );
}

fn find_details(owner: HWND, title: &str) -> Option<HWND> {
    unsafe {
        let existing = FindWindowW(
            wide("CodexOverlayNativeAuxiliary").as_ptr(),
            wide(title).as_ptr(),
        );
        (!existing.is_null() && GetWindow(existing, GW_OWNER) == owner).then_some(existing)
    }
}

fn show_details(owner: HWND, content: &str, title: &str, note: &str, width: i32) {
    unsafe {
        if let Some(existing) = find_details(owner, title) {
            fill_details(existing, content);
            SetForegroundWindow(existing);
            return;
        }
        let Some(rect) = (if cfg!(test) {
            Some(RECT {
                left: -32000,
                top: -32000,
                right: -32000 + width,
                bottom: -31775,
            })
        } else {
            place(owner, width, 225, 0)
        }) else {
            return;
        };
        let _ = details_at(
            owner,
            content,
            (title, note),
            rect,
            GetDpiForWindow(owner).max(96) as i32,
            !cfg!(test),
        );
    }
}

pub fn detail_at(owner: HWND, content: &str, rect: RECT, dpi: i32, visible: bool) -> Option<HWND> {
    details_at(
        owner,
        content,
        (
            "会话 Token 详情",
            "缓存计入输入。缺失计时的轮次不计入首 Token 均值。",
        ),
        rect,
        dpi,
        visible,
    )
}

fn details_at(
    owner: HWND,
    content: &str,
    (title, note): (&str, &str),
    rect: RECT,
    dpi: i32,
    visible: bool,
) -> Option<HWND> {
    unsafe {
        let window = create(owner, title, "", 0, true);
        if window.is_null() {
            return None;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let scale = |value| value * dpi / 96;
        for index in 0..6 {
            if index > 0 {
                child(window, "STATIC", "", 1 + index);
            }
            let label = GetDlgItem(window, 1 + index as i32);
            let value = child(window, "STATIC", "", 11 + index);
            SetWindowLongPtrW(value, GWL_STYLE, GetWindowLongPtrW(value, GWL_STYLE) | 2);
            let top = scale(10 + 22 * index as i32);
            SetWindowPos(
                label,
                null_mut(),
                scale(12),
                top,
                scale(158),
                scale(21),
                SWP_NOZORDER,
            );
            SetWindowPos(
                value,
                null_mut(),
                scale(174),
                top,
                width - scale(198),
                scale(21),
                SWP_NOZORDER,
            );
        }
        let note = child(window, "STATIC", note, 20);
        SetWindowPos(
            note,
            null_mut(),
            scale(12),
            scale(150),
            width - scale(36),
            scale(39),
            SWP_NOZORDER,
        );
        fill_details(window, content);
        SetWindowPos(
            window,
            HWND_TOPMOST,
            rect.left,
            rect.top,
            width,
            height,
            if visible {
                SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE | SWP_NOZORDER
            },
        );
        Some(window)
    }
}

pub fn update_quota_details(owner: HWND, caption: &str) {
    if let Some(window) = find_details(owner, "额度详情") {
        unsafe {
            fill_details(window, &crate::bar::details(caption));
        }
    }
}

unsafe fn fill_details(window: HWND, content: &str) {
    let mut lines = content.lines();
    for index in 0..6 {
        let label = lines.next().unwrap_or_default();
        let (label, value) = label.split_once('　').unwrap_or((label, ""));
        unsafe {
            SetWindowTextW(GetDlgItem(window, 1 + index), wide(label).as_ptr());
            SetWindowTextW(GetDlgItem(window, 11 + index), wide(value).as_ptr());
        }
    }
}

pub fn close_details(owner: HWND) {
    unsafe {
        let window = FindWindowW(
            wide("CodexOverlayNativeAuxiliary").as_ptr(),
            wide("会话 Token 详情").as_ptr(),
        );
        if !window.is_null() && GetWindow(window, GW_OWNER) == owner {
            DestroyWindow(window);
        }
    }
}

pub fn guide(owner: HWND) {
    unsafe {
        let existing = FindWindowW(
            wide("CodexOverlayNativeAuxiliary").as_ptr(),
            wide("首次使用").as_ptr(),
        );
        if !existing.is_null() {
            SetForegroundWindow(existing);
            return;
        }
        let Some(rect) = place(owner, 388, 175, 0) else {
            return;
        };
        let window = create(owner, "首次使用", "下一步", GUIDE_NEXT, true);
        if window.is_null() {
            return;
        }
        child(window, "BUTTON", "上一步", GUIDE_BACK);
        GUIDE_STAGE.set(0);
        guide_page(window, 0);
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let scale = |x| x * GetDpiForWindow(owner).max(96) as i32 / 96;
        SetWindowPos(
            GetDlgItem(window, 1),
            null_mut(),
            scale(12),
            scale(12),
            width - scale(30),
            height - scale(93),
            0,
        );
        SetWindowPos(
            GetDlgItem(window, GUIDE_BACK as i32),
            null_mut(),
            scale(12),
            height - scale(70),
            scale(84),
            scale(30),
            0,
        );
        SetWindowPos(
            GetDlgItem(window, GUIDE_NEXT as i32),
            null_mut(),
            width - scale(110),
            height - scale(70),
            scale(84),
            scale(30),
            0,
        );
        SetWindowPos(
            window,
            HWND_TOPMOST,
            rect.left,
            rect.top,
            width,
            height,
            SWP_SHOWWINDOW,
        );
    }
}

unsafe fn guide_page(window: HWND, page: usize) {
    const STEPS: [&str; 4] = [
        "用量栏\r\n查看套餐、周额度、重置时间与累计 Token。点击刷新可立即获取新额度。",
        "外观和位置\r\n在设置中选主题、字号、透明度及显示位置。",
        "会话上下文\r\n可在设置中启用扫描和侧栏徽标，并查看会话 Token 详情。",
        "用量分析与更新\r\n分析入口查看 7 天和 30 天统计，下载入口管理产品更新。",
    ];
    unsafe {
        SetWindowTextW(GetDlgItem(window, 1), wide(STEPS[page]).as_ptr());
        SetWindowTextW(
            GetDlgItem(window, GUIDE_NEXT as i32),
            wide(if page == 3 { "完成" } else { "下一步" }).as_ptr(),
        );
        ShowWindow(
            GetDlgItem(window, GUIDE_BACK as i32),
            if page > 0 { SW_SHOW } else { SW_HIDE },
        );
    }
}

unsafe extern "system" fn proc(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = glass::panel(window, message, wp) {
        return result;
    }
    unsafe {
        if message == WM_COMMAND {
            match wp & 0xffff {
                action @ (DETAILS | POST) => ACTION.set(action),
                DISMISS => {
                    SetWindowLongPtrW(window, GWLP_USERDATA, 1);
                    ShowWindow(window, SW_HIDE);
                }
                GUIDE_BACK => {
                    let page = GUIDE_STAGE.get().saturating_sub(1);
                    GUIDE_STAGE.set(page);
                    guide_page(window, page);
                }
                GUIDE_NEXT if GUIDE_STAGE.get() == 3 => {
                    SETTINGS
                        .with(|settings| settings.borrow_mut().set("OnboardingCompleted", true));
                    DestroyWindow(window);
                }
                GUIDE_NEXT => {
                    let page = GUIDE_STAGE.get() + 1;
                    GUIDE_STAGE.set(page);
                    guide_page(window, page);
                }
                _ => return DefWindowProcW(window, message, wp, lp),
            }
            return 0;
        }
        DefWindowProcW(window, message, wp, lp)
    }
}
