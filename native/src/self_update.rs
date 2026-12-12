use crate::{
    http::{self, Proxy},
    switch_plan::fingerprint,
    wide,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use url::Url;
use windows::{
    Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    core::PCWSTR,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    Networking::WinHttp::WINHTTP_QUERY_LOCATION,
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

const FILE: &str = "codex-usage-overlay-native.exe";
const MAX: usize = 32 * 1024 * 1024;
const PREFIX: &str = "CodexUsageOverlayNative-build:";

pub const IDENTITY: &str = concat!(
    "CodexUsageOverlayNative-build:",
    env!("CARGO_PKG_VERSION"),
    "\0"
);

struct Release {
    version: [u16; 3],
    name: String,
    url: Url,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct Plan {
    applied: bool,
    before: String,
    after: String,
    version: [u16; 3],
}

pub(crate) fn installation() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA 不可用"))?,
    )
    .join("Programs/CodexUsageOverlayNative"))
}

fn installed() -> io::Result<PathBuf> {
    if std::env::current_exe()?.canonicalize()? != installation()?.join(FILE).canonicalize()? {
        return Err(io::Error::other("自更新只适用于当前用户固定目录的原生助手"));
    }
    installation()?.canonicalize()
}

fn discover() -> io::Result<Option<Release>> {
    let url =
        Url::parse("https://api.github.com/repos/ivan51769/CodexUsageOverlay/releases/latest")
            .unwrap();
    let data = http::request(
        &url,
        "GET",
        "CodexUsageOverlayNative",
        Proxy::System,
        "Accept: application/vnd.github+json\r\n",
        &[],
    )?
    .into_body(2 * 1024 * 1024)?;
    Ok(select(&serde_json::from_slice(&data)?, current()))
}

pub fn check() -> io::Result<String> {
    Ok(discover()?.map_or_else(
        || {
            format!(
                "暂无较新的原生 Rust 助手发布。当前 {}",
                version_text(current())
            )
        },
        |asset| {
            format!(
                "Rust 助手有可用版本 {}，当前 {}",
                version_text(asset.version),
                version_text(current())
            )
        },
    ))
}

fn select(release: &Value, installed: [u16; 3]) -> Option<Release> {
    if release["draft"].as_bool() != Some(false) || release["prerelease"].as_bool() != Some(false) {
        return None;
    }
    let tag = release["tag_name"].as_str()?;
    let number = tag.strip_prefix("native-v")?;
    let version = version_tuple(number)?;
    if version <= installed {
        return None;
    }
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let name = format!("CodexUsageOverlay-native-{number}-win-{arch}.exe");
    let expected =
        format!("https://github.com/ivan51769/CodexUsageOverlay/releases/download/{tag}/{name}");
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|asset| asset["name"] == name && asset["browser_download_url"] == expected)?;
    let hash = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    (hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| Release {
        version,
        name,
        url: Url::parse(&expected).unwrap(),
        hash: hash.to_ascii_lowercase(),
    })
}

fn version_tuple(value: &str) -> Option<[u16; 3]> {
    let mut items = value.split('.');
    let version = [
        items.next()?.parse().ok()?,
        items.next()?.parse().ok()?,
        items.next()?.parse().ok()?,
    ];
    (items.next().is_none() && version_text(version) == value).then_some(version)
}

fn version_text(version: [u16; 3]) -> String {
    format!("{}.{}.{}", version[0], version[1], version[2])
}

fn current() -> [u16; 3] {
    version_tuple(env!("CARGO_PKG_VERSION")).unwrap()
}

fn download(asset: &Release) -> io::Result<Vec<u8>> {
    let mut url = asset.url.clone();
    for _ in 0..4 {
        let proxy = if cfg!(test) && url.host_str() == Some("127.0.0.1") {
            Proxy::Direct
        } else {
            Proxy::System
        };
        let response = http::request(&url, "GET", "CodexUsageOverlayNative", proxy, "", &[])?;
        match response.status {
            200 => {
                let bytes = response.into_body(MAX)?;
                verify(&bytes, &asset.hash, asset.version)?;
                return Ok(bytes);
            }
            301 | 302 | 303 | 307 | 308 => {
                let location = response
                    .header(WINHTTP_QUERY_LOCATION)
                    .ok_or_else(|| io::Error::other("助手下载响应缺少地址"))?;
                url = url.join(&location).map_err(io::Error::other)?;
                if url.scheme() != "https"
                    || !matches!(
                        url.host_str(),
                        Some(
                            "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                        )
                    )
                {
                    return Err(io::Error::other("助手下载重定向到非 GitHub 发布端点"));
                }
            }
            status => return Err(io::Error::other(format!("助手下载 HTTP {status}"))),
        }
    }
    Err(io::Error::other("助手下载重定向过多"))
}

fn verify(data: &[u8], hash: &str, version: [u16; 3]) -> io::Result<()> {
    if data.len() > MAX
        || format!("{:x}", Sha256::digest(data)) != hash
        || !native_binary(data, version)
    {
        return Err(io::Error::other("助手包摘要、构建身份或架构不匹配"));
    }
    Ok(())
}

fn native_binary(data: &[u8], version: [u16; 3]) -> bool {
    let Some(offset) = data.get(60..64) else {
        return false;
    };
    let offset = u32::from_le_bytes(offset.try_into().unwrap()) as usize;
    let Some(header) = data.get(offset..offset.saturating_add(6)) else {
        return false;
    };
    let architecture = if cfg!(target_arch = "aarch64") {
        [0x64, 0xaa]
    } else {
        [0x64, 0x86]
    };
    let marker = format!("{PREFIX}{}\0", version_text(version));
    data.starts_with(b"MZ")
        && header.starts_with(b"PE\0\0")
        && header[4..] == architecture
        && data
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
}

pub fn queue(rollback: bool) -> io::Result<String> {
    let root = installed()?;
    let exe = root.join(FILE);
    let before = fingerprint(&exe)?;
    let (version, bytes, label) = if rollback {
        let stage = last_successful(&root)?;
        let history: Plan = serde_json::from_slice(&fs::read(stage.join("plan.json"))?)?;
        if !history.applied || history.after != before {
            return Err(io::Error::other("当前安装与上次受验证更新不符"));
        }
        let bytes = fs::read(stage.join("before.exe"))?;
        let version: [u16; 3] =
            serde_json::from_slice(&fs::read(stage.join("before-version.json"))?)?;
        verify(&bytes, &history.before, version)?;
        (version, bytes, "回退".to_owned())
    } else {
        let asset = discover()?.ok_or_else(|| io::Error::other("没有较新的原生 Rust 助手发布"))?;
        let bytes = download(&asset)?;
        (asset.version, bytes, asset.name)
    };
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let stage = root.join(format!("update-{id:?}"));
    fs::create_dir(&stage)?;
    write_new(&stage.join("next.exe"), &bytes)?;
    fs::copy(&exe, stage.join("apply.exe"))?;
    let plan = Plan {
        applied: false,
        before,
        after: format!("{:x}", Sha256::digest(bytes)),
        version,
    };
    write_new(&stage.join("plan.json"), &serde_json::to_vec(&plan)?)?;
    write_new(
        &stage.join("before-version.json"),
        &serde_json::to_vec(&current())?,
    )?;
    let mut helper = Command::new(stage.join("apply.exe"));
    helper
        .arg("--apply-self-update")
        .arg(&stage)
        .arg(std::process::id().to_string())
        .creation_flags(0x0800_0000);
    helper.spawn()?;
    Ok(label)
}

fn last_successful(root: &Path) -> io::Result<PathBuf> {
    fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let finished = path.join("applied.txt").metadata().ok()?.modified().ok()?;
            path.file_name()?
                .to_str()?
                .starts_with("update-")
                .then_some((finished, path))
        })
        .max()
        .map(|(_, path)| path)
        .ok_or_else(|| io::Error::other("没有已验证的原生助手回退包"))
}

pub fn apply(stage: &Path, pid: u32) -> io::Result<()> {
    let root = installation()?.canonicalize()?;
    let stage = stage.canonicalize()?;
    if stage.parent() != Some(root.as_path())
        || !stage
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("update-"))
        || std::env::current_exe()?.canonicalize()? != stage.join("apply.exe").canonicalize()?
    {
        return Err(io::Error::other("助手更新路径不属于当前用户安装目录"));
    }
    let exe = root.join(FILE);
    let value = (|| {
        let mut plan: Plan = serde_json::from_slice(&fs::read(stage.join("plan.json"))?)?;
        if plan.applied || fingerprint(&stage.join("apply.exe"))? != plan.before {
            return Err(io::Error::other("助手更新计划已使用或来源不匹配"));
        }
        // The PID is the running helper's predecessor, never the desktop host.
        if let Some(old) =
            crate::OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) })
            && unsafe { WaitForSingleObject(old.0, 30000) } != WAIT_OBJECT_0
        {
            return Err(io::Error::other("助手未按时退出，保留当前安装"));
        }
        replace(&exe, &stage, &plan, |target| {
            probe(target, &stage, plan.version)
        })?;
        plan.applied = true;
        fs::write(stage.join("plan.json"), serde_json::to_vec(&plan)?)?;
        write_new(&stage.join("applied.txt"), b"OK")?;
        Ok(())
    })();
    let restarted = if crate::desktop::find().is_some() {
        crate::task::run_installed(&exe)
    } else {
        Ok(())
    };
    let result = value.and(restarted);
    let _ = fs::write(
        stage.join("result.txt"),
        result
            .as_ref()
            .map_or_else(|error| error.to_string(), |_| "OK".to_owned()),
    );
    result
}

fn probe(exe: &Path, stage: &Path, version: [u16; 3]) -> io::Result<()> {
    let state = stage.join("identity.txt");
    let mut process = Command::new(exe)
        .arg("--self-update-identity")
        .arg(&state)
        .creation_flags(0x0800_0000)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(result) = process.try_wait()? {
            if result.success()
                && fs::read_to_string(&state)? == format!("{PREFIX}{}", version_text(version))
            {
                return Ok(());
            }
            return Err(io::Error::other("新助手健康检查不通过"));
        }
        if Instant::now() >= deadline {
            let _ = process.kill();
            let _ = process.wait();
            return Err(io::Error::other("新助手健康检查超时"));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn replace(
    exe: &Path,
    stage: &Path,
    plan: &Plan,
    check: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let incoming = stage.join("next.exe");
    let bytes = fs::read(&incoming)?;
    verify(&bytes, &plan.after, plan.version)?;
    let backup = stage.join("before.exe");
    let original = fs::read(exe)?;
    if format!("{:x}", Sha256::digest(&original)) != plan.before {
        return Err(io::Error::other("助手可执行文件在准备更新后已变化"));
    }
    write_new(&backup, &original)?;
    if fingerprint(exe)? != plan.before {
        return Err(io::Error::other("助手可执行文件已变化，保留备份"));
    }
    move_into_place(&incoming, exe)?;
    if let Err(error) = check(exe) {
        let restore = stage.join("restore.exe");
        write_new(&restore, &original)?;
        if fingerprint(exe)? != plan.after {
            return Err(io::Error::other("更新后文件已变化，保留旧助手备份供恢复"));
        }
        move_into_place(&restore, exe)?;
        return Err(io::Error::other(format!(
            "验证失败，已恢复旧助手 · {error}"
        )));
    }
    Ok(())
}

fn move_into_place(source: &Path, destination: &Path) -> io::Result<()> {
    unsafe {
        MoveFileExW(
            PCWSTR(wide(source.as_os_str()).as_ptr()),
            PCWSTR(wide(destination.as_os_str()).as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(io::Error::other)
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[test]
fn old_setup_and_candidate_assets_never_offer_an_update() {
    use serde_json::json;
    let hash = "a".repeat(64);
    let asset = |tag: &str, name: &str| {
        json!({"draft":false,"prerelease":false,"tag_name":tag,"assets":[{
        "name":name,"digest":format!("sha256:{hash}"),"browser_download_url":format!("https://github.com/ivan51769/CodexUsageOverlay/releases/download/{tag}/{name}")} ]})
    };
    assert!(
        select(
            &asset("v1.4.72", "CodexUsageOverlay-native-1.4.72-win-x64.exe"),
            [0, 4, 1]
        )
        .is_none()
    );
    assert!(
        select(
            &asset(
                "native-v1.0.0",
                "CodexUsageOverlay-rust-v1.0.0-candidate-win-x64.zip"
            ),
            [0, 4, 1]
        )
        .is_none()
    );
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let official = asset(
        "native-v1.0.0",
        &format!("CodexUsageOverlay-native-1.0.0-win-{arch}.exe"),
    );
    assert!(select(&official, [0, 4, 1]).is_some());
    assert!(select(&official, [1, 2, 0]).is_none());
}

#[test]
fn verifies_candidate_and_restores_previous_file_after_failed_probe() {
    let root = std::env::temp_dir().join(format!("codex-self-update-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let exe = root.join(FILE);
    let mut new = vec![0; 72];
    new[..2].copy_from_slice(b"MZ");
    new[60] = 64;
    new[64..68].copy_from_slice(b"PE\0\0");
    new[68..70].copy_from_slice(if cfg!(target_arch = "aarch64") {
        &[0x64, 0xaa]
    } else {
        &[0x64, 0x86]
    });
    new.extend_from_slice(b"CodexUsageOverlayNative-build:1.0.0\0");
    fs::write(&exe, b"original bytes").unwrap();
    fs::write(root.join("next.exe"), &new).unwrap();
    let plan = Plan {
        applied: false,
        before: fingerprint(&exe).unwrap(),
        after: format!("{:x}", Sha256::digest(&new)),
        version: [1, 0, 0],
    };
    assert!(
        replace(&exe, &root, &plan, |target| {
            assert_eq!(fs::read(target).unwrap(), new);
            Err(io::Error::other("fixture rejected"))
        })
        .is_err()
    );
    assert_eq!(fs::read(&exe).unwrap(), b"original bytes");
    assert_eq!(
        fs::read(root.join("before.exe")).unwrap(),
        b"original bytes"
    );
    for file in [&exe, &root.join("before.exe")] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn fixture_download_and_swap_a_real_release_binary_when_requested() {
    use std::{
        io::BufRead,
        net::{Ipv4Addr, TcpListener},
    };
    let Some(path) = std::env::var_os("CODEX_RELEASE_FIXTURE_EXE") else {
        return;
    };
    let bytes = fs::read(path).unwrap();
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = Url::parse(&format!(
        "http://{}/native.exe",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let reader = io::BufReader::new(&mut socket);
        for line in reader.lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )
        .unwrap();
        socket.write_all(&bytes).unwrap();
    });
    let asset = Release {
        version: current(),
        name: NATIVE_FIXTURE.to_owned(),
        url,
        hash,
    };
    let bytes = download(&asset).unwrap();
    server.join().unwrap();
    let root = std::env::temp_dir().join(format!("codex-self-real-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let target = root.join(FILE);
    fs::write(&target, b"original fixture bytes").unwrap();
    write_new(&root.join("next.exe"), &bytes).unwrap();
    let plan = Plan {
        applied: false,
        before: fingerprint(&target).unwrap(),
        after: asset.hash,
        version: asset.version,
    };
    replace(&target, &root, &plan, |exe| probe(exe, &root, plan.version)).unwrap();
    assert_eq!(fingerprint(&target).unwrap(), plan.after);
    assert_eq!(
        fs::read(root.join("before.exe")).unwrap(),
        b"original fixture bytes"
    );
    for file in [FILE, "before.exe", "identity.txt"] {
        fs::remove_file(root.join(file)).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[cfg(test)]
const NATIVE_FIXTURE: &str = "native.exe";
