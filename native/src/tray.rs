//! Windows 原生系统托盘图标与右键菜单（1:1 复刻原版 NotifyIcon 生命周期）。
//!
//! - 助手启动即常驻通知区域，悬停提示「Codex 用量与更新助手」；
//! - 左键单击：唤起或隐藏控制面板（外观设置 / 应用下载 / 用量分析）；
//! - 右键单击：弹出原生托盘菜单（打开控制面板 / 打开应用下载器 / 立即刷新用量 / 退出工具）；
//! - 仅在点击「退出工具」或进程退出时通过 `NIM_DELETE` 清理图标。

use crate::{RADAR_REFRESH, REFRESH, hub_panel, wide};
use std::{
    cell::Cell,
    time::{Duration, Instant},
    ffi::c_void,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_MODIFY, NIM_DELETE, NOTIFYICONDATAW,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

/// 托盘回调自定义消息 ID。
pub const WM_TRAY: u32 = WM_APP + 89;

const TRAY_UID: u32 = 1;
const CMD_OPEN_HUB: u32 = 9101;
const CMD_OPEN_DOWNLOADS: u32 = 9102;
const CMD_REFRESH_NOW: u32 = 9103;
const CMD_EXIT_APP: u32 = 9104;

pub struct TrayIcon {
    window: HWND,
    icon: HICON,
    active: bool,
    retry: Instant,
}

thread_local! {
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static RESTORE: Cell<bool> = const { Cell::new(false) };
    static RESIDENT: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub fn resident(window: HWND) -> bool {
    RESIDENT.get() == window && !window.is_null()
}

pub fn taskbar_created(msg: u32) -> bool {
    if msg != 0 && TASKBAR_CREATED.get() == msg {
        RESTORE.set(true);
        return true;
    }
    false
}

impl TrayIcon {
    pub fn register(window: HWND) -> Self {
        let mut tray = Self {
            window, icon: null_mut(), active: false, retry: Instant::now(),
        };
        if cfg!(test) { return tray; }
        unsafe {
            RESIDENT.set(window);
            SetPropW(window, wide("CodexUsageOverlay.Resident").as_ptr(), std::ptr::dangling_mut::<c_void>());
            TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            let size = GetSystemMetrics(SM_CXSMICON).max(16);
            tray.icon = LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1),
                IMAGE_ICON, size, size, LR_DEFAULTCOLOR) as HICON;
        }
        tray.poll();
        tray
    }

    // Keep the HICON alive through Explorer restarts. Never destroy the shared fallback.
    pub fn poll(&mut self) {
        if cfg!(test) || (!RESTORE.take() && (self.active || Instant::now() < self.retry)) {
            return;
        }
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.window;
            data.uID = TRAY_UID;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = WM_TRAY;
            data.hIcon = if self.icon.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else { self.icon };
            let tip = wide("Codex 用量与更新助手");
            data.szTip[..tip.len()].copy_from_slice(&tip);
            self.active = Shell_NotifyIconW(NIM_ADD, &data) != 0
                || Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
            let key = wide("CodexUsageOverlay.TrayActive");
            if self.active {
                SetPropW(self.window, key.as_ptr(), std::ptr::dangling_mut::<c_void>());
            } else {
                RemovePropW(self.window, key.as_ptr());
                self.retry = Instant::now() + Duration::from_secs(2);
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        RESIDENT.set(null_mut());
        TASKBAR_CREATED.set(0);
        unsafe {
            RemovePropW(self.window, wide("CodexUsageOverlay.Resident").as_ptr());
            if self.active {
                let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                data.hWnd = self.window;
                data.uID = TRAY_UID;
                Shell_NotifyIconW(NIM_DELETE, &data);
                RemovePropW(self.window, wide("CodexUsageOverlay.TrayActive").as_ptr());
            }
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
        }
    }
}

/// 处理来自通知区域托盘图标的鼠标消息。
pub fn handle_message(window: HWND, lparam: LPARAM) {
    let event = (lparam as u32) & 0xffff;
    match event {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
            hub_panel::toggle_or_open(window, hub_panel::Tab::Settings);
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            show_context_menu(window);
        }
        _ => {}
    }
}

fn show_context_menu(window: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_HUB as usize,
            wide("打开控制面板（设置 / 下载 / 分析）").as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_DOWNLOADS as usize,
            wide("打开应用下载器（Codex / Muse 等）").as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            CMD_REFRESH_NOW as usize,
            wide("立即刷新用量").as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(
            menu,
            MF_STRING,
            CMD_EXIT_APP as usize,
            wide("退出工具").as_ptr(),
        );

        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(window);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            window,
            null(),
        ) as u32;
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);

        dispatch_command(window, chosen);
    }
}

fn dispatch_command(window: HWND, cmd: u32) {
    match cmd {
        CMD_OPEN_HUB => { crate::HIDDEN.set(false); hub_panel::open(window, hub_panel::Tab::Settings); }
        CMD_OPEN_DOWNLOADS => { crate::HIDDEN.set(false); hub_panel::open(window, hub_panel::Tab::Downloads); }
        CMD_REFRESH_NOW => {
            REFRESH.set(true);
            RADAR_REFRESH.set(true);
        }
        CMD_EXIT_APP => unsafe {
            PostMessageW(window, crate::WM_EXIT_APP, 0, 0);
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_restart_coalesces_and_rejects_unrelated_messages() {
        assert!(!taskbar_created(0));
        TASKBAR_CREATED.set(0xc123);
        assert!(!taskbar_created(0xc124));
        assert!(taskbar_created(0xc123));
        assert!(taskbar_created(0xc123));
        assert!(RESTORE.take());
        assert!(!RESTORE.take());
        TASKBAR_CREATED.set(0);
    }

    #[test]
    fn tray_refresh_command_sets_refresh_flags() {
        REFRESH.set(false);
        RADAR_REFRESH.set(false);
        dispatch_command(null_mut(), CMD_REFRESH_NOW);
        assert!(REFRESH.take());
        assert!(RADAR_REFRESH.take());
    }
}
