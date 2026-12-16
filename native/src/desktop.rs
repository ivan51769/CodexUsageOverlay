use crate::OwnedHandle;
use std::path::Path;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName},
    System::{RemoteDesktop::ProcessIdToSessionId, Threading::*},
    UI::WindowsAndMessaging::*,
};

const FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";
const APP: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";

pub struct Desktop {
    pub pid: u32,
    process: OwnedHandle,
}

impl Desktop {
    pub(super) fn open(pid: u32) -> Option<Self> {
        let mut session = 0;
        let mut desktop_session = 0;
        unsafe {
            if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) == 0
                || ProcessIdToSessionId(pid, &mut desktop_session) == 0
                || session != desktop_session
            {
                return None;
            }
            let process = OwnedHandle::new(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            ))?;
            let mut text = [0u16; 256];
            let mut size = text.len() as u32;
            if GetPackageFamilyName(process.0, &mut size, text.as_mut_ptr()) != 0
                || String::from_utf16_lossy(&text[..size.saturating_sub(1) as usize]) != FAMILY
            {
                return None;
            }
            size = text.len() as u32;
            if GetApplicationUserModelId(process.0, &mut size, text.as_mut_ptr()) != 0
                || String::from_utf16_lossy(&text[..size.saturating_sub(1) as usize]) != APP
            {
                return None;
            }
            let mut image = [0u16; 1024];
            size = image.len() as u32;
            if QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut size) == 0 {
                return None;
            }
            let image = String::from_utf16_lossy(&image[..size as usize]);
            let mut parts = Path::new(&image).components().rev();
            let valid = parts
                .next()
                .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("ChatGPT.exe"))
                && parts
                    .next()
                    .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("app"));
            valid.then_some(Self { pid, process })
        }
    }

    pub fn alive(&self) -> bool {
        // The handle remains bound to this exact process after PID reuse.
        unsafe { WaitForSingleObject(self.process.0, 0) == WAIT_TIMEOUT }
    }

    // A session can contain windows launched under a different account.
    // Keep both TokenUser buffers alive and aligned while comparing the SIDs.
    pub fn same_user(&self) -> bool {
        use windows_sys::Win32::Security::{
            EqualSid, GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
        };
        fn user(process: HANDLE, storage: &mut [usize; 32]) -> Option<PSID> {
            let mut token = std::ptr::null_mut();
            let mut len = 0;
            unsafe {
                if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                    return None;
                }
                let token = OwnedHandle::new(token)?;
                let info = storage.as_mut_ptr().cast::<TOKEN_USER>();
                if GetTokenInformation(
                    token.0,
                    TokenUser,
                    info.cast(),
                    size_of_val(storage) as u32,
                    &mut len,
                ) == 0
                {
                    return None;
                }
                Some((*info).User.Sid)
            }
        }
        let (mut local, mut target) = ([0; 32], [0; 32]);
        match (
            user(unsafe { GetCurrentProcess() }, &mut local),
            user(self.process.0, &mut target),
        ) {
            (Some(a), Some(b)) => unsafe { EqualSid(a, b) != 0 },
            _ => false,
        }
    }

    pub fn foreground_window(&self) -> Option<HWND> {
        self.visible_window(unsafe { GetForegroundWindow() })
    }

    /// 查找宿主进程当前可见、未最小化且未被虚拟桌面隐藏（cloaked）的主窗口。
    pub fn visible_main_window(&self) -> Option<HWND> {
        select_window(self.pid, true)
    }

    pub(super) fn visible_window(&self, window: HWND) -> Option<HWND> {
        if window_pid(window) != Some(self.pid) {
            return None;
        }
        available(window).then_some(window)
    }

    #[cfg(test)]
    pub(super) fn fixture(pid: u32) -> Option<Self> {
        let process = OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) })?;
        let desktop = Self { pid, process };
        desktop.alive().then_some(desktop)
    }
}

pub(super) fn window_pid(window: HWND) -> Option<u32> {
    unsafe {
        if window.is_null()
            || IsWindowVisible(window) == 0
            || !GetWindow(window, GW_OWNER).is_null()
        {
            return None;
        }
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        if length <= 0
            || String::from_utf16_lossy(&class[..length as usize]) != "Chrome_WidgetWin_1"
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        (pid != 0).then_some(pid)
    }
}

pub fn find() -> Option<Desktop> {
    unsafe extern "system" fn visit(window: HWND, context: LPARAM) -> BOOL {
        if let Some(desktop) = window_pid(window).and_then(Desktop::open) {
            unsafe {
                *(context as *mut Option<Desktop>) = Some(desktop);
            }
            return 0;
        }
        1
    }

    let mut result = None;
    unsafe {
        EnumWindows(Some(visit), (&raw mut result) as LPARAM);
    }
    result
}

fn available(window: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        IsIconic(window) == 0 && (DwmGetWindowAttribute(
            window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), size_of::<u32>() as u32,
        ) < 0 || cloaked == 0)
    }
}

pub fn window_for(pid: u32) -> Option<HWND> {
    select_window(pid, false)
}

fn select_window(pid: u32, require_available: bool) -> Option<HWND> {
    unsafe extern "system" fn visit(window: HWND, context: LPARAM) -> BOOL {
        let context = unsafe { &mut *(context as *mut (u32, HWND, bool)) };
        if window_pid(window) == Some(context.0) && (!context.2 || available(window)) {
            context.1 = window;
            return 0;
        }
        1
    }
    let mut context: (u32, HWND, bool) = (pid, std::ptr::null_mut(), require_available);
    unsafe {
        EnumWindows(Some(visit), (&raw mut context) as LPARAM);
    }
    (!context.1.is_null()).then_some(context.1)
}
