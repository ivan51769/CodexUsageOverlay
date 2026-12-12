use std::{
    fs::OpenOptions,
    io,
    mem::size_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows::{
    Foundation::Uri,
    Management::Deployment::{AddPackageOptions, DeploymentOptions, PackageManager},
    Win32::{
        Storage::Packaging::Appx::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, STGM_SHARE_DENY_WRITE,
        },
        UI::Shell::SHCreateStreamOnFileEx,
    },
    core::{HSTRING, PCWSTR},
};
use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, Security::WinTrust::*};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

#[derive(Debug)]
pub struct Package {
    pub family: String,
    pub version: [u16; 4],
}

impl std::fmt::Display for Package {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, build, revision] = self.version;
        write!(
            formatter,
            "{} {major}.{minor}.{build}.{revision}",
            self.family
        )
    }
}

pub fn inspect(path: &Path) -> io::Result<Package> {
    let path = path.canonicalize()?;
    let locked = OpenOptions::new().read(true).share_mode(1).open(&path)?;
    inspect_locked(&path, &locked)
}

fn inspect_locked(path: &Path, locked: &std::fs::File) -> io::Result<Package> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let bundle = match extension.as_str() {
        "msix" | "appx" => false,
        "msixbundle" | "appxbundle" => true,
        _ => return Err(io::Error::other("请选择 MSIX、APPX 或对应 bundle")),
    };
    let path = crate::wide(path.as_os_str());
    unsafe {
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: path.as_ptr(),
            hFile: locked.as_raw_handle(),
            pgKnownSubject: null_mut(),
        };
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_WHOLECHAIN;
        data.dwProvFlags = WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast());
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast());
        if status != 0 {
            return Err(io::Error::other(format!(
                "Windows 签名验证失败 (0x{:08x})",
                status as u32
            )));
        }
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(io::Error::other)?;
        let _apartment = Apartment;
        let stream = SHCreateStreamOnFileEx(
            PCWSTR(path.as_ptr()),
            STGM_SHARE_DENY_WRITE.0,
            0,
            false,
            None,
        )
        .map_err(io::Error::other)?;
        let identity = if bundle {
            let factory: IAppxBundleFactory =
                CoCreateInstance(&AppxBundleFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(io::Error::other)?;
            let manifest = factory
                .CreateBundleReader(&stream)
                .and_then(|reader| reader.GetManifest())
                .map_err(io::Error::other)?;
            let items = manifest.GetPackageInfoItems().map_err(io::Error::other)?;
            let mut suitable = false;
            while items.GetHasCurrent().map_err(io::Error::other)?.as_bool() {
                let item = items.GetCurrent().map_err(io::Error::other)?;
                if item.GetPackageType().map_err(io::Error::other)?
                    == APPX_BUNDLE_PAYLOAD_PACKAGE_TYPE_APPLICATION
                    && accepts_arch(
                        item.GetPackageId()
                            .and_then(|item| item.GetArchitecture())
                            .map_err(io::Error::other)?,
                    )
                {
                    suitable = true;
                    break;
                }
                let _ = items.MoveNext().map_err(io::Error::other)?;
            }
            if !suitable {
                return Err(io::Error::other("安装包不包含适用的应用架构"));
            }
            manifest.GetPackageId().map_err(io::Error::other)?
        } else {
            let factory: IAppxFactory = CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(io::Error::other)?;
            let identity = factory
                .CreatePackageReader(&stream)
                .and_then(|reader| reader.GetManifest())
                .and_then(|manifest| manifest.GetPackageId())
                .map_err(io::Error::other)?;
            if !accepts_arch(identity.GetArchitecture().map_err(io::Error::other)?) {
                return Err(io::Error::other("安装包与本机架构不符"));
            }
            identity
        };
        let family = identity.GetPackageFamilyName().map_err(io::Error::other)?;
        let family_string = family.to_string();
        CoTaskMemFree(Some(family.0.cast()));
        let family_string = family_string.map_err(io::Error::other)?;
        if !crate::products::expected_family(&family_string) {
            return Err(io::Error::other("安装包不属于受支持的产品"));
        }
        let version = identity.GetVersion().map_err(io::Error::other)?;
        Ok(Package {
            family: family_string,
            version: [
                (version >> 48) as u16,
                (version >> 32) as u16,
                (version >> 16) as u16,
                version as u16,
            ],
        })
    }
}

fn accepts_arch(architecture: APPX_PACKAGE_ARCHITECTURE) -> bool {
    architecture == APPX_PACKAGE_ARCHITECTURE_NEUTRAL
        || architecture == APPX_PACKAGE_ARCHITECTURE_X86
        || ((cfg!(target_arch = "x86_64") || cfg!(target_arch = "aarch64"))
            && architecture == APPX_PACKAGE_ARCHITECTURE_X64)
        || (cfg!(target_arch = "aarch64") && architecture == APPX_PACKAGE_ARCHITECTURE_ARM64)
}

pub struct Deployment {
    pub package: Package,
    pub deferred: bool,
}

impl std::fmt::Display for Deployment {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = if self.deferred {
            "等待应用退出后注册"
        } else {
            "已安装"
        };
        write!(formatter, "{status} · {}", self.package)
    }
}

pub fn deploy(path: &Path, allow_defer: bool) -> io::Result<Deployment> {
    let path = path.canonicalize()?;
    let locked = OpenOptions::new().read(true).share_mode(1).open(&path)?;
    let package = inspect_locked(&path, &locked)?;
    let family = &package.family;
    let old = crate::products::installed(family)?;
    if old.is_some_and(|old| old >= package.version) {
        return Err(io::Error::other("本机已安装相同或更高版本"));
    }
    for (first, other) in [(1, 2), (2, 1)] {
        if family.eq_ignore_ascii_case(crate::products::family(first))
            && crate::products::installed(crate::products::family(other))?.is_some()
        {
            return Err(io::Error::other(
                "检测到另一发行渠道的 Claude，保留原渠道并取消安装",
            ));
        }
    }
    let normal = path
        .to_str()
        .and_then(|path| path.strip_prefix(r"\\?\"))
        .ok_or_else(|| io::Error::other("安装包需位于本机磁盘"))?;
    let uri = url::Url::from_file_path(PathBuf::from(normal))
        .map_err(|_| io::Error::other("无法生成安装包本地 URI"))?;
    let result = (|| -> windows::core::Result<bool> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let _apartment = Apartment;
        let uri = Uri::CreateUri(&HSTRING::from(uri.as_str()))?;
        let manager = PackageManager::new()?;
        let operation = if allow_defer {
            let options = AddPackageOptions::new()?;
            options.SetDeferRegistrationWhenPackagesAreInUse(true)?;
            manager.AddPackageByUriAsync(&uri, &options)?
        } else {
            manager.AddPackageAsync(&uri, None, DeploymentOptions::None)?
        };
        let result = operation.get()?;
        result.ExtendedErrorCode()?.ok()?;
        Ok(allow_defer && !result.IsRegistered()?)
    })();
    let after = crate::products::installed(family)?;
    let deferred = result.map_err(|error| {
        io::Error::other(format!(
            "部署失败 (0x{:08x})。{}",
            error.code().0 as u32,
            if after == old {
                "原安装版本已核对。"
            } else {
                "安装状态发生变化，请检查 Windows 部署日志。"
            }
        ))
    })?;
    if deferred {
        return Ok(Deployment {
            package,
            deferred: true,
        });
    }
    if after.is_none_or(|version| version < package.version) {
        return Err(io::Error::other("部署完成但当前用户的包版本未通过回读"));
    }
    Ok(Deployment {
        package,
        deferred: false,
    })
}
