use crate::*;
use std::path::PathBuf;
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush};

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

enum Outcome {
    Batch(Vec<Result<update::Item, String>>),
    Deployment(String),
    SelfUpdate(io::Result<String>),
}
struct Panel {
    form: HWND,
    status: HWND,
    pending: Option<mpsc::Receiver<Outcome>>,
    packages: Vec<update::Artifact>,
    confirms_install: bool,
    confirms_self: Option<usize>,
    font: HFONT,
}

pub fn open(owner: HWND) {
    let _ = open_at(owner, cfg!(test).then_some(96));
}

pub fn open_at(owner: HWND, preview_dpi: Option<i32>) -> Option<HWND> {
    if let Some(existing) = PANEL.with(|slot| slot.borrow().as_ref().map(|panel| panel.form)) {
        unsafe {
            SetForegroundWindow(existing);
        }
        return Some(existing);
    }
    unsafe {
        let module = GetModuleHandleW(null());
        let name = wide("CodexOverlayNativeUpdater");
        let class = WNDCLASSW {
            hInstance: module,
            lpszClassName: name.as_ptr(),
            lpfnWndProc: Some(window_proc),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let preview = preview_dpi.is_some();
        let dpi = preview_dpi.unwrap_or_else(|| GetDpiForWindow(owner).max(96) as i32);
        let scale = |px| px * dpi / 96;
        let mut origin: RECT = std::mem::zeroed();
        GetWindowRect(owner, &mut origin);
        let form = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            name.as_ptr(),
            wide("桌面应用更新").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            if preview {
                -32000
            } else {
                origin.left - scale(140)
            },
            if preview { -32000 } else { origin.top },
            scale(520),
            scale(470),
            owner,
            null_mut(),
            module,
            null(),
        );
        if form.is_null() {
            return None;
        }
        let font = CreateFontW(
            -scale(14),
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
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let add = |class, label, id, x, y, width, height, style| {
            let child = control(
                form,
                class,
                label,
                id,
                scale(x),
                scale(y),
                scale(width),
                scale(height),
                style,
            );
            if !font.is_null() {
                SendMessageW(child, WM_SETFONT, font as usize, 1);
            }
            child
        };
        let selection =
            SETTINGS.with(|settings| settings.borrow().string("UpdaterProducts", "0").to_owned());
        let selection = update::parse_selection(&selection).unwrap_or_else(|_| vec![0]);
        let labels = (0..4).map(products::label).collect::<Vec<_>>();
        for (index, label) in labels.iter().enumerate() {
            let check = add(
                "BUTTON",
                label,
                100 + index,
                12,
                12 + index as i32 * 30,
                475,
                27,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            );
            if selection.contains(&index) {
                SendMessageW(check, BM_SETCHECK, 1, 0);
            }
        }
        for (id, label, x) in [
            (201, "检查所选", 12),
            (202, "下载并校验", 132),
            (203, "安装已校验包", 252),
            (206, "检查助手", 372),
        ] {
            add("BUTTON", label, id, x, 140, 112, 32, WS_TABSTOP);
        }
        for (id, label, x, width, key, default) in [
            (204, "应用退出后生效", 12, 172, "UpdaterDeferInstall", true),
            (205, "成功后清理本次下载", 196, 276, "UpdaterCleanup", false),
        ] {
            let checkbox = add(
                "BUTTON",
                label,
                id,
                x,
                176,
                width,
                26,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            );
            let checked = SETTINGS.with(|settings| settings.borrow().flag(key, default));
            SendMessageW(checkbox, BM_SETCHECK, usize::from(checked), 0);
        }
        let status = add(
            "EDIT",
            "选择产品后检查或下载",
            240,
            12,
            244,
            474,
            171,
            WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | WS_BORDER,
        );
        add(
            "BUTTON",
            "下载并更新助手",
            207,
            12,
            209,
            175,
            28,
            WS_TABSTOP,
        );
        add("BUTTON", "回退助手更新", 208, 196, 209, 170, 28, WS_TABSTOP);
        PANEL.with(|slot| {
            *slot.borrow_mut() = Some(Panel {
                form,
                status,
                pending: None,
                packages: Vec::new(),
                confirms_install: false,
                confirms_self: None,
                font,
            })
        });
        ShowWindow(form, if preview { SW_SHOWNOACTIVATE } else { SW_SHOW });
        Some(form)
    }
}

#[allow(clippy::too_many_arguments)]
fn control(
    parent: HWND,
    class: &str,
    label: &str,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    style: u32,
) -> HWND {
    unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}

fn status(window: HWND, value: &str) {
    unsafe {
        SetWindowTextW(window, wide(value).as_ptr());
    }
}

pub fn poll() {
    PANEL.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(panel) = slot.as_mut() else {
            return;
        };
        let Some(result) = panel
            .pending
            .as_ref()
            .and_then(|pending| pending.try_recv().ok())
        else {
            return;
        };
        panel.pending = None;
        match result {
            Outcome::Batch(items) => {
                let mut lines = Vec::new();
                for item in items {
                    match item {
                        Ok(item) => {
                            lines.push(item.text);
                            if let Some(path) = item.package
                                && !panel.packages.contains(&path)
                            {
                                panel.packages.push(path);
                            }
                        }
                        Err(issue) => lines.push(format!("失败 · {issue}")),
                    }
                }
                status(panel.status, &lines.join("\r\n"));
            }
            Outcome::Deployment(text) => status(panel.status, &text),
            Outcome::SelfUpdate(result) => match result {
                Ok(label) => {
                    QUIT_REASON.set("self-update");
                    status(
                        panel.status,
                        &format!("已准备 {label}，助手机制将重新启动。"),
                    );
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
                Err(error) => status(panel.status, &format!("助手保持当前版本 · {error}")),
            },
        }
    });
}

fn native_downloads() -> io::Result<PathBuf> {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))?
        .join("CodexUsageOverlayNative/downloads");
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn selected(window: HWND) -> Vec<usize> {
    (0..4).filter(|i| unsafe { SendMessageW(GetDlgItem(window, (100 + i) as i32), BM_GETCHECK, 0, 0) } == 1).collect()
}

fn click(id: usize) {
    PANEL.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(panel) = slot.as_mut() else { return; };
        if (100..=103).contains(&id) {
            let indices = selected(panel.form).iter().map(usize::to_string).collect::<Vec<_>>().join(",");
            SETTINGS.with(|settings| settings.borrow_mut().set("UpdaterProducts", indices));
            panel.confirms_install = false;
            return;
        }
        if matches!(id, 204 | 205) {
            let on = unsafe { SendMessageW(GetDlgItem(panel.form, id as i32), BM_GETCHECK, 0, 0) == 1 };
            SETTINGS.with(|settings| settings.borrow_mut().set(
                if id == 204 { "UpdaterDeferInstall" } else { "UpdaterCleanup" }, on));
            panel.confirms_install = false;
            return;
        }
        if panel.pending.is_some() { return; }
        if id != 203 { panel.confirms_install = false; }
        if !matches!(id, 207 | 208) { panel.confirms_self = None; }
        let (output, result) = mpsc::channel();
        match id {
            207 | 208 => {
                if panel.confirms_self != Some(id) {
                    panel.confirms_self = Some(id);
                    status(panel.status, if id == 207 { "再次点击以确认下载和更新助手。" } else { "再次点击以确认恢复上一份已验证的 Rust 助手。" });
                    return;
                }
                panel.confirms_self = None;
                status(panel.status, "正在准备助手可执行文件…");
                thread::spawn(move || { let _ = output.send(Outcome::SelfUpdate(crate::self_update::queue(id == 208))); });
            }
            206 => {
                status(panel.status, "正在检查助手发布通道…");
                thread::spawn(move || {
                    let result = crate::self_update::check().unwrap_or_else(|error| error.to_string());
                    let _ = output.send(Outcome::Deployment(result));
                });
            }
            201 | 202 => {
                let selection = selected(panel.form);
                if selection.is_empty() { status(panel.status, "请至少选择一个产品"); return; }
                let path = if id == 202 {
                    match native_downloads() { Ok(path) => Some(path), Err(error) => { status(panel.status, &error.to_string()); return; } }
                } else { None };
                status(panel.status, if id == 202 { "正在下载并校验…" } else { "正在检查…" });
                thread::spawn(move || { let _ = output.send(Outcome::Batch(update::batch(&selection, path.as_deref()))); });
            }
            203 => {
                let packages = panel.packages.clone();
                if packages.is_empty() { status(panel.status, "请先下载并校验安装包"); return; }
                if !panel.confirms_install {
                    panel.confirms_install = true;
                    status(panel.status, "再次点击“安装已校验包”确认。正在使用的应用会保留，Windows 如拒绝安装，请在退出后重试。");
                    return;
                }
                panel.confirms_install = false;
                status(panel.status, "正在请求 Windows 安装所选软件包…");
                let defer = unsafe { SendMessageW(GetDlgItem(panel.form, 204), BM_GETCHECK, 0, 0) == 1 };
                let cleanup = unsafe { SendMessageW(GetDlgItem(panel.form, 205), BM_GETCHECK, 0, 0) == 1 };
                thread::spawn(move || {
                    let result = packages.iter().map(|artifact| deploy(artifact, defer, cleanup))
                        .collect::<Vec<_>>().join("\r\n");
                    let _ = output.send(Outcome::Deployment(result));
                });
            }
            _ => return,
        }
        panel.pending = Some(result);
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

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            click(wp & 0xffff);
            0
        }
        WM_DESTROY => {
            PANEL.with(|slot| {
                if let Some(panel) = slot.borrow_mut().take()
                    && !panel.font.is_null()
                {
                    unsafe {
                        DeleteObject(panel.font);
                    }
                }
            });
            0
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

#[test]
fn real_update_panel_prevents_empty_selection_and_unverified_install() {
    let owner = create_window().unwrap();
    let panel = open_at(owner, Some(96)).unwrap();
    let result = || {
        let status = unsafe { GetDlgItem(panel, 240) };
        let mut text = [0u16; 128];
        let count = unsafe { GetWindowTextW(status, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..count.max(0) as usize])
    };
    unsafe {
        for id in 100..=103 {
            SendMessageW(GetDlgItem(panel, id), BM_SETCHECK, 0, 0);
        }
        SendMessageW(panel, WM_COMMAND, 201, 0);
        assert_eq!(result(), "请至少选择一个产品");
        SendMessageW(panel, WM_COMMAND, 203, 0);
        assert_eq!(result(), "请先下载并校验安装包");
        DestroyWindow(panel);
        DestroyWindow(owner);
    }
}

#[test]
fn updater_controls_fit_the_client_at_all_supported_scales() {
    let owner = create_window().unwrap();
    for dpi in [96, 120, 192] {
        let panel = open_at(owner, Some(dpi)).unwrap();
        unsafe {
            let mut client = std::mem::zeroed();
            GetClientRect(panel, &mut client);
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(panel, &mut origin);
            for id in [
                100, 101, 102, 103, 201, 202, 203, 204, 205, 206, 207, 208, 240,
            ] {
                let mut rect = std::mem::zeroed();
                assert_ne!(GetWindowRect(GetDlgItem(panel, id), &mut rect), 0);
                assert!(
                    rect.left >= origin.x
                        && rect.top >= origin.y
                        && rect.right <= origin.x + client.right
                        && rect.bottom <= origin.y + client.bottom,
                    "DPI={dpi}, control={id}"
                );
            }
            DestroyWindow(panel);
        }
    }
    unsafe {
        DestroyWindow(owner);
    }
}
