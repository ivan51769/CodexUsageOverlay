use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::{RemoteDesktop::ProcessIdToSessionId, Threading::*},
    UI::WindowsAndMessaging::*,
};

const NATIVE: &str = "codex-usage-overlay-native.exe";
const OLD: &str = "CodexUsageOverlay.exe";
const SHORTCUTS: [&str; 2] = ["Codex Usage Overlay.lnk", "Codex 用量与更新助手.lnk"];

fn local() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))
}

fn startup() -> io::Result<PathBuf> {
    Ok(std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("APPDATA 不可用"))?
        .join("Microsoft/Windows/Start Menu/Programs/Startup"))
}

pub fn prepare(destination: &Path) -> io::Result<()> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))?;
    let roaming = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("APPDATA 不可用"))?;
    let install = local.join("Programs/Codex Usage Overlay");
    let startup = roaming.join("Microsoft/Windows/Start Menu/Programs/Startup");
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("备份目录需有明确父目录"))?
        .canonicalize()?;
    let folder = parent.join(
        destination
            .file_name()
            .ok_or_else(|| io::Error::other("备份目录名称无效"))?,
    );
    if install
        .canonicalize()
        .is_ok_and(|path| folder.starts_with(path))
        || startup
            .canonicalize()
            .is_ok_and(|path| folder.starts_with(path))
    {
        return Err(io::Error::other("备份目录不得位于当前安装或启动目录内"));
    }
    fs::create_dir(&folder)?;
    let mut inventory = Vec::new();
    for (group, from, names) in [
        (
            "original-install",
            install,
            &[
                "CodexUsageOverlay.exe",
                "settings.ini",
                "updater-network.ini",
                "updater-products.ini",
                "updater-proxy-policy.ini",
                "package-cleanup.ini",
                "reset-credit-reminders.ini",
                "reset-radar-state.ini",
                "reset-radar-cache.json",
            ][..],
        ),
        ("original-startup", startup, &SHORTCUTS[..]),
    ] {
        let dest = folder.join(group);
        fs::create_dir(&dest)?;
        for name in names {
            let source = from.join(name);
            if source.is_file() {
                let backup = dest.join(name);
                let sha256 = snapshot(&source, &backup)?;
                inventory
                    .push(serde_json::json!({"source":source, "backup":backup, "sha256":sha256}));
            } else {
                inventory.push(serde_json::json!({"source":source, "state":"未发现"}));
            }
        }
    }
    let status = serde_json::json!({
        "type":"仅切换准备", "original_install_modified":false, "original_startup_modified":false,
        "candidate_executable":std::env::current_exe()?, "files":inventory
    });
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(folder.join("backup-plan.json"))?
        .write_all(&serde_json::to_vec_pretty(&status)?)
}

fn sha256(mut file: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 32 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub fn fingerprint(path: &Path) -> io::Result<String> {
    sha256(File::open(path)?)
}

fn snapshot(source: &Path, backup: &Path) -> io::Result<String> {
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(backup)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    let verified = sha256(File::open(backup)?)?;
    if verified != sha256(File::open(source)?)? {
        return Err(io::Error::other("备份与当前原文件哈希不一致，请稍后重试"));
    }
    Ok(verified)
}

fn legacy_running() -> io::Result<bool> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let report = crate::task::system_command("tasklist.exe")?
        .args([
            "/FI",
            &format!("IMAGENAME eq {OLD}"),
            "/FI",
            &format!("SESSION eq {session}"),
            "/FO",
            "CSV",
            "/NH",
        ])
        .output()?;
    if !report.status.success() {
        return Err(io::Error::other("无法验证旧助手的当前会话状态"));
    }
    Ok(String::from_utf8_lossy(&report.stdout)
        .lines()
        .any(|line| line.starts_with("\"CodexUsageOverlay.exe\",")))
}

struct SavedShortcut {
    path: PathBuf,
    backup: PathBuf,
    hash: String,
}

fn shortcuts(backup: &Path) -> io::Result<Vec<SavedShortcut>> {
    let root = startup()?;
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(backup.join("backup-plan.json"))?)?;
    let files = data["files"]
        .as_array()
        .ok_or_else(|| io::Error::other("启动项备份清单无效"))?;
    let mut result = Vec::new();
    for name in SHORTCUTS {
        let path = root.join(name);
        let entry = files
            .iter()
            .find(|entry| {
                entry["source"]
                    .as_str()
                    .is_some_and(|source| Path::new(source) == path)
            })
            .ok_or_else(|| io::Error::other("备份清单没有记录旧启动项状态"))?;
        let Some(hash) = entry["sha256"].as_str() else {
            if path.exists() {
                return Err(io::Error::other("备份之后出现了同名启动项"));
            }
            continue;
        };
        let backup = backup.join("original-startup").join(name);
        if fingerprint(&backup)? != hash || (path.exists() && fingerprint(&path)? != hash) {
            return Err(io::Error::other("旧启动项或备份已变化，保留现场"));
        }
        result.push(SavedShortcut {
            path,
            backup,
            hash: hash.to_owned(),
        });
    }
    Ok(result)
}

fn restore(items: &[SavedShortcut]) -> io::Result<()> {
    for item in items {
        if fingerprint(&item.backup)? != item.hash {
            return Err(io::Error::other("旧启动项备份已变化"));
        }
        if item.path.exists() {
            if fingerprint(&item.path)? != item.hash {
                return Err(io::Error::other("原位置已有其他文件，保留现场"));
            }
        } else {
            snapshot(&item.backup, &item.path)?;
        }
    }
    Ok(())
}

pub fn activate() -> io::Result<String> {
    if legacy_running()? {
        return Err(io::Error::other(
            "请从旧用量助手托盘菜单退出助手，再执行切换。Codex 可继续运行。",
        ));
    }
    let install = crate::self_update::installation()?;
    fs::create_dir(&install)?;
    let backup = install.join("legacy-backup");
    prepare(&backup)?;
    let items = shortcuts(&backup)?;
    let target = install.join(NATIVE);
    let hash = snapshot(&std::env::current_exe()?, &target)?;
    create_rollback_shortcut(&install, &target)?;
    let data = local()?.join("CodexUsageOverlayNative");
    let previous_settings = backup.join("original-install/settings.ini");
    if previous_settings.is_file() && !data.join("settings.ini").exists() {
        fs::create_dir_all(&data)?;
        snapshot(&previous_settings, &data.join("settings.ini"))?;
    }
    let result = (|| {
        for item in &items {
            if fingerprint(&item.path)? != item.hash {
                return Err(io::Error::other("旧启动项已在切换期间变化"));
            }
            fs::remove_file(&item.path)?;
        }
        crate::task::change(true, &target, false)?;
        if crate::desktop::find().is_some() {
            crate::task::run_installed(&target)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while assistant_window(&target)?.is_none() {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::other("计划任务未能附着当前 Codex"));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        Ok(format!(
            "Rust {} · {} · SHA-256 {hash}",
            env!("CARGO_PKG_VERSION"),
            target.display()
        ))
    })();
    if let Err(error) = result {
        let task = crate::task::change(false, &target, false);
        let restored = restore(&items);
        if let Err(rollback) = task.and(restored) {
            return Err(io::Error::other(format!(
                "切换失败 · {error} · 回退遇到问题 · {rollback}"
            )));
        }
        return Err(error);
    }
    result
}

fn create_rollback_shortcut(root: &Path, target: &Path) -> io::Result<()> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(io::Error::other)?;
        let _apartment = Apartment;
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io::Error::other)?;
        link.SetPath(PCWSTR(crate::wide(target.as_os_str()).as_ptr()))
            .map_err(io::Error::other)?;
        let result = root.join("rollback-result.txt");
        let args = format!("--rollback-native \"{}\"", result.display());
        link.SetArguments(PCWSTR(crate::wide(args).as_ptr()))
            .map_err(io::Error::other)?;
        let file: IPersistFile = link.cast().map_err(io::Error::other)?;
        let shortcut = root.join("回退到旧版用量助手.lnk");
        if shortcut.exists() {
            return Err(io::Error::other("回退快捷方式已存在"));
        }
        file.Save(PCWSTR(crate::wide(shortcut.as_os_str()).as_ptr()), true)
            .map_err(io::Error::other)
    }
}

fn assistant_window(
    target: &Path,
) -> io::Result<Option<(windows_sys::Win32::Foundation::HWND, crate::OwnedHandle)>> {
    unsafe {
        let window = FindWindowW(
            crate::wide("CodexUsageOverlayNative").as_ptr(),
            std::ptr::null(),
        );
        if window.is_null() {
            return Ok(None);
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let process = crate::OwnedHandle::new(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        ))
        .ok_or_else(io::Error::last_os_error)?;
        let mut image = [0u16; 1024];
        let mut size = image.len() as u32;
        if QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut size) == 0
            || PathBuf::from(String::from_utf16_lossy(&image[..size as usize])).canonicalize()?
                != target.canonicalize()?
        {
            return Err(io::Error::other("活动助手不属于本次安装"));
        }
        Ok(Some((window, process)))
    }
}

fn stop_native(target: &Path) -> io::Result<()> {
    if let Some((window, process)) = assistant_window(target)?
        && (unsafe { PostMessageW(window, if GetPropW(window, crate::wide("CodexUsageOverlay.Resident").as_ptr()).is_null() {
                WM_CLOSE
            } else { crate::WM_EXIT_APP }, 0, 0) } == 0
            || unsafe { WaitForSingleObject(process.0, 8000) } != WAIT_OBJECT_0)
    {
        return Err(io::Error::other("Rust 助手未正常退出"));
    }
    Ok(())
}

pub fn rollback() -> io::Result<String> {
    let install = crate::self_update::installation()?;
    let target = install.join(NATIVE);
    let backup = install.join("legacy-backup");
    let items = shortcuts(&backup)?;
    stop_native(&target)?;
    crate::task::change(false, &target, false)?;
    restore(&items)?;
    let original = local()?.join("Programs/Codex Usage Overlay").join(OLD);
    if fingerprint(&original)? != fingerprint(&backup.join("original-install").join(OLD))? {
        return Err(io::Error::other("原版程序与备份不一致，已恢复原启动项"));
    }
    if !legacy_running()? {
        Command::new(&original)
            .creation_flags(0x0800_0000)
            .spawn()?;
    }
    Ok(format!("已撤销 Rust 联动并恢复 {}", original.display()))
}

#[test]
fn rollback_restores_missing_shortcut_and_refuses_unrelated_replacement() {
    let root = std::env::temp_dir().join(format!("codex-switch-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let backup = root.join("saved.lnk");
    let path = root.join("startup.lnk");
    fs::write(&backup, b"original").unwrap();
    let items = [SavedShortcut {
        path: path.clone(),
        hash: fingerprint(&backup).unwrap(),
        backup: backup.clone(),
    }];
    restore(&items).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"original");
    fs::write(&path, b"other").unwrap();
    assert!(restore(&items).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"other");
    for file in [path, backup] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(root).unwrap();
}
