use crate::{
    http::{self, Proxy},
    msix, products, store,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use url::Url;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_QUERY_ACCEPT_RANGES, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CONTENT_RANGE,
    WINHTTP_QUERY_ETAG, WINHTTP_QUERY_LOCATION,
};

const LIMIT: u64 = 2 * 1024 * 1024 * 1024;

enum Release {
    Store(store::StoreAsset),
    Claude { url: Url, version: [u16; 4] },
}

pub fn parse_selection(value: &str) -> io::Result<Vec<usize>> {
    let limit = products::count();
    let mut indices = value
        .split(',')
        .map(|id| {
            id.trim()
                .parse::<usize>()
                .ok()
                .filter(|&id| id < limit)
                .ok_or_else(|| io::Error::other(format!("产品编号应在 0 到 {} 之间", limit - 1)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

fn version(version: [u16; 4]) -> String {
    let [a, b, c, d] = version;
    format!("{a}.{b}.{c}.{d}")
}

/// 实时下载进度快照（供下载中心卡片绘制液态流光进度条与速率）。
#[derive(Clone, Debug)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub bytes_per_sec: f64,
}

impl Progress {
    pub fn percent(&self) -> Option<u8> {
        let total = self.total.filter(|&t| t > 0)?;
        Some(((self.downloaded.saturating_mul(100)) / total).min(100) as u8)
    }

    pub fn summary(&self) -> String {
        let dl = format_bytes(self.downloaded);
        let speed = if self.bytes_per_sec >= 1024.0 * 1024.0 {
            format!("{:.1} MB/s", self.bytes_per_sec / (1024.0 * 1024.0))
        } else if self.bytes_per_sec >= 1024.0 {
            format!("{:.0} KB/s", self.bytes_per_sec / 1024.0)
        } else {
            format!("{:.0} B/s", self.bytes_per_sec)
        };
        if let Some(total) = self.total.filter(|&t| t > 0) {
            let pct = self.percent().unwrap_or(0);
            format!("{dl} / {} · {pct}% · {speed}", format_bytes(total))
        } else {
            format!("已下载 {dl} · {speed}")
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub struct Item {
    pub text: String,
    pub remote_version: Option<String>,
    pub package: Option<Artifact>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Artifact {
    pub path: PathBuf,
    pub sha256: String,
}

pub fn batch(selection: &[usize], destination: Option<&Path>) -> Vec<Result<Item, String>> {
    std::thread::scope(|scope| {
        selection
            .iter()
            .map(|&product| {
                scope.spawn(move || {
                    let label = products::label(product);
                    run(product, destination)
                        .map(|mut result| {
                            result.text = format!("{label} · {}", result.text);
                            result
                        })
                        .map_err(|error| format!("{label} · {error}"))
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|task| {
                task.join()
                    .unwrap_or_else(|_| Err("更新线程异常退出".to_owned()))
            })
            .collect()
    })
}

pub(crate) fn proxy() -> Option<String> {
    let proxy = std::env::var("HTTPS_PROXY")
        .ok()
        .or_else(|| std::env::var("https_proxy").ok())?;
    let proxy = Url::parse(&proxy).ok()?;
    if !["http", "https"].contains(&proxy.scheme())
        || !proxy.username().is_empty()
        || proxy.password().is_some()
    {
        return None;
    }
    Some(format!(
        "{}:{}",
        proxy.host_str()?,
        proxy.port_or_known_default()?
    ))
}

fn claude_proxy(url: &Url) -> io::Result<Option<String>> {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|root| root.join("Programs/Codex Usage Overlay"));
    let enabled = path
        .as_ref()
        .and_then(|path| fs::read_to_string(path.join("updater-proxy-policy.ini")).ok())
        .is_some_and(|value| {
            value
                .trim_start_matches('\u{feff}')
                .trim()
                .eq_ignore_ascii_case("true")
        });
    if !enabled {
        return Ok(None);
    }
    let settings = path
        .and_then(|root| fs::read_to_string(root.join("updater-network.ini")).ok())
        .unwrap_or_default();
    let setting = |key: &str| {
        settings
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim())
    };
    let value = match setting("proxymode") {
        Some("none") => None,
        Some("manual") => setting("proxy").and_then(http::proxy_server),
        Some("auto") => [7890, 7897, 10809, 10811, 1080, 8080, 8888]
            .into_iter()
            .find(|port| {
                std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], *port)),
                    Duration::from_millis(150),
                )
                .is_ok()
            })
            .map(|port| format!("127.0.0.1:{port}")),
        _ => return http::required_system_proxy(url).map(Some),
    };
    value
        .map(Some)
        .ok_or_else(|| io::Error::other("Claude 代理规则要求代理，但未找到可用 HTTP 代理"))
}

fn claude() -> io::Result<Release> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let url = Url::parse(&format!(
        "https://claude.ai/api/desktop/win32/{arch}/msix/latest/redirect"
    ))
    .map_err(io::Error::other)?;
    let proxy = claude_proxy(&url)?;
    let mut response = http::request(
        &url,
        "HEAD",
        "CodexUsageOverlayNative",
        proxy.as_deref().map_or(Proxy::Direct, Proxy::Named),
        "",
        &[],
    )?;
    if response.status == 405 {
        response = http::request(
            &url,
            "GET",
            "CodexUsageOverlayNative",
            proxy.as_deref().map_or(Proxy::Direct, Proxy::Named),
            "",
            &[],
        )?;
    }
    if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        return Err(io::Error::other(format!(
            "Claude 发布链接未返回重定向 (HTTP {})",
            response.status
        )));
    }
    let location = response
        .header(WINHTTP_QUERY_LOCATION)
        .ok_or_else(|| io::Error::other("Claude 响应缺少下载地址"))?;
    let url = Url::parse(&location).map_err(io::Error::other)?;
    let version = claude_version(&url, arch)
        .ok_or_else(|| io::Error::other("Claude 下载地址或版本未通过校验"))?;
    Ok(Release::Claude { url, version })
}

fn claude_version(url: &Url, arch: &str) -> Option<[u16; 4]> {
    if url.scheme() != "https"
        || url.host_str() != Some("downloads.claude.ai")
        || !url.path().to_ascii_lowercase().ends_with(".msix")
    {
        return None;
    }
    let segments = url
        .path()
        .strip_prefix("/releases/win32/")?
        .strip_prefix(arch)?
        .strip_prefix('/')?;
    let version: Vec<u16> = segments
        .split('/')
        .next()?
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match version.as_slice() {
        [a, b, c] => Some([*a, *b, *c, 0]),
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        _ => None,
    }
}

pub fn run_with_progress(
    product: usize,
    destination: Option<&Path>,
    mut on_progress: impl FnMut(Progress),
) -> io::Result<Item> {
    let release = if product == 1 {
        claude()?
    } else {
        Release::Store(store::discover(product)?)
    };
    let family = products::family(product);
    let remote = match &release {
        Release::Store(asset) => asset.version,
        Release::Claude { version, .. } => *version,
    };
    let remote_str = version(remote);
    if products::installed(family)?.is_some_and(|installed| installed >= remote) {
        return Ok(Item {
            text: format!("已是最新（源 {remote_str}）"),
            remote_version: Some(remote_str),
            package: None,
        });
    }
    let Some(destination) = destination else {
        return Ok(Item {
            text: format!("发现新版 {remote_str}"),
            remote_version: Some(remote_str),
            package: None,
        });
    };
    fs::create_dir_all(destination)?;
    let path = destination.canonicalize()?;
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let work = path.join(format!("package-{guid:?}"));
    fs::create_dir(&work)?;
    let result = download(release, family, &work, &mut on_progress);
    if result.is_err() {
        let _ = fs::remove_dir(&work);
    }
    result.and_then(|file| {
        let sha256 = crate::switch_plan::fingerprint(&file)?;
        let short_sha = &sha256[..sha256.len().min(12)];
        Ok(Item {
            text: format!("已校验 SHA-256:{short_sha}… · {}", file.display()),
            remote_version: Some(remote_str),
            package: Some(Artifact { path: file, sha256 }),
        })
    })
}

fn run(product: usize, destination: Option<&Path>) -> io::Result<Item> {
    run_with_progress(product, destination, |_| {})
}

fn download(
    release: Release,
    family: &str,
    work: &Path,
    on_progress: &mut dyn FnMut(Progress),
) -> io::Result<PathBuf> {
    let (mut url, expected, filename, remote) = match release {
        Release::Store(asset) => {
            let suffix = if asset.bundle { "msixbundle" } else { "msix" };
            (
                store::download_url(&asset)?,
                Some((asset.size, asset.digest_bytes)),
                format!("{}.{suffix}", asset.full_name),
                asset.version,
            )
        }
        Release::Claude {
            url,
            version: remote,
        } => (
            url,
            None,
            format!("Claude-{}.msix", version(remote)),
            remote,
        ),
    };
    let response = (0..4)
        .find_map(|_| {
            let result = (|| {
                let response = if expected.is_some() {
                    http::store_payload(&url)?
                } else {
                    let proxy = claude_proxy(&url)?;
                    http::request(
                        &url,
                        "GET",
                        "CodexUsageOverlayNative",
                        proxy.as_deref().map_or(Proxy::Direct, Proxy::Named),
                        "",
                        &[],
                    )?
                };
                if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                    let location = response
                        .header(WINHTTP_QUERY_LOCATION)
                        .ok_or_else(|| io::Error::other("缺少重定向地址"))?;
                    let next = url.join(&location).map_err(io::Error::other)?;
                    if (expected.is_some()
                        && store::cdn(&next)
                        && (url.scheme() == "http" || next.scheme() == "https"))
                        || (expected.is_none()
                            && next.scheme() == "https"
                            && next.host_str() == Some("downloads.claude.ai"))
                    {
                        url = next;
                        return Ok(None);
                    }
                    return Err(io::Error::other("下载重定向到未授权域名"));
                }
                if response.status != 200 {
                    return Err(io::Error::other(format!("下载 HTTP {}", response.status)));
                }
                Ok(Some(response))
            })();
            result.transpose()
        })
        .ok_or_else(|| io::Error::other("下载重定向次数过多"))??;
    let digest = expected
        .as_ref()
        .map(|(size, digest)| (*size, digest.as_slice()));
    let validate = |partial: &Path| {
        let package = msix::inspect(partial)?;
        if !package.family.eq_ignore_ascii_case(family) || package.version != remote {
            return Err(io::Error::other("签名包身份或版本与发现结果不符"));
        }
        Ok(())
    };
    let size = digest
        .map(|(size, _)| size)
        .or_else(|| response.header(WINHTTP_QUERY_CONTENT_LENGTH)?.parse().ok());
    let etag = response.header(WINHTTP_QUERY_ETAG).filter(|tag| {
        tag.starts_with('"')
            && tag.ends_with('"')
            && tag.bytes().all(|byte| byte.is_ascii_graphic())
    });
    if let Some(size) = size.filter(|&size| (4 * 1024 * 1024..=LIMIT).contains(&size))
        && response
            .header(WINHTTP_QUERY_ACCEPT_RANGES)
            .is_some_and(|value| value.eq_ignore_ascii_case("bytes"))
        && (digest.is_some() || etag.is_some())
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        let mut identity = Sha256::new();
        identity.update(filename.as_bytes());
        identity.update(size.to_le_bytes());
        identity.update(digest.map_or(&[][..], |(_, hash)| hash));
        if let Some(etag) = &etag {
            identity.update(etag.as_bytes());
        }
        let key = format!("{:x}", identity.finalize());
        let root = PathBuf::from(local).join("CodexUsageOverlayNative/download-resume");
        let cached = crate::ranges::Cache::open(&root, &key, size)?;
        let configured_proxy = if digest.is_none() {
            claude_proxy(&url)?
        } else {
            None
        };
        let fetched = cached.fetch(|start, end| {
            let mut headers = format!("Range: bytes={start}-{end}\r\n");
            if let Some(etag) = &etag {
                headers.push_str(&format!("If-Range: {etag}\r\n"));
            }
            let body = if digest.is_some() {
                http::store_payload_with_headers(&url, &headers)?
            } else {
                http::request(
                    &url,
                    "GET",
                    "CodexUsageOverlayNative",
                    configured_proxy
                        .as_deref()
                        .map_or(Proxy::Direct, Proxy::Named),
                    &headers,
                    &[],
                )?
            };
            if etag.as_ref().is_some_and(|tag| {
                body.status == 206 && body.header(WINHTTP_QUERY_ETAG).as_ref() != Some(tag)
            }) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "分块源文件已变更",
                ));
            }
            Ok(crate::ranges::Reply {
                status: body.status,
                content_range: body.header(WINHTTP_QUERY_CONTENT_RANGE),
                body,
            })
        });
        match fetched {
            Ok(()) => {
                on_progress(Progress {
                    downloaded: size,
                    total: Some(size),
                    bytes_per_sec: 0.0,
                });
                let result = transaction(work, &filename, |partial| {
                    transfer_with_progress(cached.reader()?, partial, digest, on_progress)?;
                    if fs::metadata(partial)?.len() != size {
                        return Err(io::Error::other("安装包大小与范围不符"));
                    }
                    validate(partial)
                });
                cached.discard();
                return result;
            }
            Err(error) if error.kind() == io::ErrorKind::Unsupported => cached.discard(),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                cached.discard();
                return Err(error);
            }
            Err(error) => return Err(error),
        }
    }
    transaction(work, &filename, |partial| {
        transfer_with_progress(response, partial, digest, on_progress)?;
        validate(partial)
    })
}

fn transaction(
    work: &Path,
    filename: &str,
    verify: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let pending = work.join("pending");
    fs::create_dir(&pending)?;
    let partial = pending.join(filename);
    let final_path = work.join(filename);
    let result = verify(&partial).and_then(|()| fs::hard_link(&partial, &final_path));
    let _ = fs::remove_file(partial);
    let _ = fs::remove_dir(pending);
    result?;
    Ok(final_path)
}

#[cfg(test)]
fn transfer(input: impl Read, path: &Path, expected: Option<(u64, &[u8])>) -> io::Result<()> {
    transfer_with_progress(input, path, expected, &mut |_| {})
}

fn transfer_with_progress(
    mut input: impl Read,
    path: &Path,
    expected: Option<(u64, &[u8])>,
    on_progress: &mut dyn FnMut(Progress),
) -> io::Result<()> {
    let max = expected.map_or(LIMIT, |(size, _)| size.min(LIMIT));
    let expected_total = expected.map(|(size, _)| size);
    let mut output = OpenOptions::new().write(true).create_new(true).open(path)?;
    let (mut sha1, mut sha256) = (sha1::Sha1::new(), Sha256::new());
    let mut buffer = vec![0u8; 128 * 1024];
    let mut total = 0u64;
    let start = Instant::now();
    let mut last_report = Instant::now();
    loop {
        let bytes = input.read(&mut buffer)?;
        if bytes == 0 {
            break;
        }
        total += bytes as u64;
        if total > max || start.elapsed() > Duration::from_secs(900) {
            return Err(io::Error::other("下载大小或耗时超过限制"));
        }
        sha1.update(&buffer[..bytes]);
        sha256.update(&buffer[..bytes]);
        output.write_all(&buffer[..bytes])?;
        if last_report.elapsed() >= Duration::from_millis(120) {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            on_progress(Progress {
                downloaded: total,
                total: expected_total,
                bytes_per_sec: total as f64 / elapsed,
            });
            last_report = Instant::now();
        }
    }
    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    on_progress(Progress {
        downloaded: total,
        total: expected_total.or(Some(total)),
        bytes_per_sec: total as f64 / elapsed,
    });
    if total == 0 {
        return Err(io::Error::other("安装包为空"));
    }
    if let Some((bytes, digest)) = expected {
        let hash = if digest.len() == 20 {
            sha1.finalize().to_vec()
        } else {
            sha256.finalize().to_vec()
        };
        if total != bytes || hash != digest {
            return Err(io::Error::other("安装包大小或摘要不匹配"));
        }
    }
    output.sync_all()
}

#[test]
fn rejects_wrong_hash_and_does_not_overwrite_preexisting_package() {
    let name = format!("codex-transfer-{}", std::process::id());
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).unwrap();
    let path = root.join("test.msix");
    assert!(transfer(&b"test"[..], &path, Some((4, &[0u8; 32]))).is_err());
    assert!(transfer(&b"overwrite"[..], &path, None).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"test");
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn failed_verification_or_commit_rolls_back_only_staging() {
    let root = std::env::temp_dir().join(format!("codex-transaction-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("fixture.msix");
    fs::write(&path, b"existing").unwrap();
    let data = b"fresh package";
    let hash = Sha256::digest(data);
    let verify = |path: &Path| transfer(&data[..], path, Some((data.len() as u64, &hash)));
    assert!(
        transaction(&root, "wrong.msix", |path| transfer(
            &data[..],
            path,
            Some((data.len() as u64, &[0; 32]))
        ))
        .is_err()
    );
    assert!(!root.join("wrong.msix").exists());
    assert!(transaction(&root, "fixture.msix", verify).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    let fresh = transaction(&root, "correct.msix", verify).unwrap();
    assert_eq!(fs::read(&fresh).unwrap(), data);
    assert!(!root.join("pending").exists());
    fs::remove_file(path).unwrap();
    fs::remove_file(fresh).unwrap();
    fs::remove_dir(root).unwrap();
}
