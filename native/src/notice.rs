use super::*;
use windows_sys::Win32::UI::Shell::*;

pub struct Notice {
    window: HWND,
    created: bool,
}

impl Notice {
    pub fn new(window: HWND) -> Self {
        Self {
            window,
            created: false,
        }
    }

    pub fn radar(&mut self, signal: &radar::Signal) {
        if !legacy_contains("reset-radar-state.ini", &signal.post_id) {
            self.emit_once(
                "LastRadarNotice",
                &signal.post_id,
                "Codex 重置雷达",
                &signal.label,
            );
        }
    }

    pub fn credit(&mut self, usage: &usage::Usage) {
        let Some(expiry) = usage.credit_expiry else {
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let Some(remaining) = expiry
            .checked_sub(now)
            .filter(|seconds| (1..=86_400).contains(seconds))
        else {
            return;
        };
        let stage = if remaining <= 3600 { 1 } else { 24 };
        let ticks = (u128::from(expiry) + 62_135_596_800) * 10_000_000;
        let key = format!("{ticks}:{stage}");
        if !legacy_contains("reset-credit-reminders.ini", &key) {
            self.emit_once(
                "LastCreditNotice",
                &key,
                "重置券即将到期",
                &format!("最早一批重置券还有约 {} 分钟到期。", remaining.div_ceil(60)),
            );
        }
    }

    fn emit_once(&mut self, key: &str, id: &str, title: &str, message: &str) {
        if cfg!(test)
            || !SETTINGS.with(|settings| {
                let settings = settings.borrow();
                settings.flag("ResetNotificationsEnabled", false) && settings.string(key, "") != id
            })
        {
            return;
        }
        let mut data = self.data();
        if !self.created {
            data.uFlags = NIF_ICON | NIF_TIP;
            data.hIcon = unsafe { LoadIconW(null_mut(), IDI_INFORMATION) };
            set_text(&mut data.szTip, "Codex 用量与更新助手");
            self.created = unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 };
        }
        if self.created {
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_INFO;
            set_text(&mut data.szInfoTitle, title);
            set_text(&mut data.szInfo, message);
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0 {
                SETTINGS.with(|settings| settings.borrow_mut().set(key, id));
            }
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            ..unsafe { std::mem::zeroed() }
        }
    }
}

impl Drop for Notice {
    fn drop(&mut self) {
        if self.created {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
        }
    }
}

fn set_text(buffer: &mut [u16], text: &str) {
    let end = buffer.len().saturating_sub(1);
    for (out, input) in buffer[..end].iter_mut().zip(text.encode_utf16()) {
        *out = input;
    }
}

fn legacy_contains(file: &str, id: &str) -> bool {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .and_then(|root| {
            std::fs::read_to_string(root.join("Programs/Codex Usage Overlay").join(file)).ok()
        })
        .is_some_and(|text| {
            text.split(|ch: char| !ch.is_ascii_digit() && ch != ':')
                .any(|value| value == id)
        })
}
