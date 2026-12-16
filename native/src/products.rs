use super::*;
use windows_sys::Win32::{
    Storage::Packaging::Appx::GetPackagesByPackageFamily, UI::Shell::ShellExecuteW,
};

pub struct ProductInfo {
    pub label: &'static str,
    pub subtitle: &'static str,
    pub product_id: &'static str,
    pub family: &'static str,
    pub page: &'static str,
    #[allow(dead_code)]
    pub web_page: &'static str,
    pub accent_rgb: u32,
}

const PRODUCTS: [ProductInfo; 5] = [
    ProductInfo {
        label: "Codex",
        subtitle: "OpenAI 桌面客户端",
        product_id: "9PLM9XGG6VKS",
        family: "OpenAI.Codex_2p2nqsd0c76g0",
        page: "ms-windows-store://pdp/?ProductId=9PLM9XGG6VKS",
        web_page: "https://apps.microsoft.com/detail/9plm9xgg6vks?hl=zh-CN&gl=CN",
        accent_rgb: 0x0ea5e9,
    },
    ProductInfo {
        label: "Claude 官网版",
        subtitle: "Anthropic 官方直装包",
        product_id: "claude.ai",
        family: "Claude_pzs8sxrjxfjjc",
        page: "https://claude.ai/download",
        web_page: "https://claude.ai/download",
        accent_rgb: 0xd97706,
    },
    ProductInfo {
        label: "Claude 商店版",
        subtitle: "Microsoft Store 发行版",
        product_id: "9P6K58THS811",
        family: "AnthropicPBC.Claude_fnn82j28hfe8t",
        page: "ms-windows-store://pdp/?ProductId=9P6K58THS811",
        web_page: "https://apps.microsoft.com/detail/9p6k58ths811?hl=zh-CN&gl=CN",
        accent_rgb: 0xc2410c,
    },
    ProductInfo {
        label: "Bitwarden",
        subtitle: "开源密码管理器",
        product_id: "9PJSDV0VPK04",
        family: "8bitSolutionsLLC.bitwardendesktop_h4e712dmw3xyy",
        page: "ms-windows-store://pdp/?ProductId=9PJSDV0VPK04",
        web_page: "https://apps.microsoft.com/detail/9pjsdv0vpk04?hl=zh-CN&gl=CN",
        accent_rgb: 0x2563eb,
    },
    ProductInfo {
        label: "Muse from Meta",
        subtitle: "Meta 官方桌面应用",
        product_id: "9PPFK9B2FP5M",
        family: "Facebook.Muse_8xx8rvfyw5nnt",
        page: "ms-windows-store://pdp/?productid=9ppfk9b2fp5m",
        web_page: "https://apps.microsoft.com/detail/9ppfk9b2fp5m?cid=download_apps&hl=zh-CN&gl=CN",
        accent_rgb: 0x6366f1,
    },
];

pub const MUSE_INDEX: usize = 4;

pub const fn count() -> usize {
    PRODUCTS.len()
}

pub fn info(index: usize) -> &'static ProductInfo {
    &PRODUCTS[index]
}

pub fn installed_text(index: usize) -> String {
    match installed(PRODUCTS[index].family) {
        Ok(Some([a, b, c, d])) => format!("{a}.{b}.{c}.{d}"),
        Ok(None) => "未安装".to_owned(),
        Err(_) => "读取失败".to_owned(),
    }
}

pub fn installed(family: &str) -> io::Result<Option<[u16; 4]>> {
    let family = wide(family);
    let (mut count, mut length) = (0, 0);
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        )
    };
    if result == ERROR_SUCCESS && count == 0 {
        return Ok(None);
    }
    if result != ERROR_INSUFFICIENT_BUFFER {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let mut pointers = vec![std::ptr::null_mut(); count as usize];
    let mut buffer = vec![0u16; length as usize];
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            pointers.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let base = buffer.as_ptr() as usize;
    Ok(pointers
        .into_iter()
        .take(count as usize)
        .filter_map(|pointer| {
            let offset = (pointer as usize).checked_sub(base)? / std::mem::size_of::<u16>();
            let name = buffer.get(offset..)?;
            let end = name.iter().position(|&unit| unit == 0)?;
            let full = String::from_utf16_lossy(&name[..end]);
            package_version(&full)
        })
        .max())
}

pub fn package_version(full: &str) -> Option<[u16; 4]> {
    let version: Vec<u16> = full
        .split('_')
        .nth(1)?
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    version.try_into().ok()
}

pub fn family(index: usize) -> &'static str {
    PRODUCTS[index].family
}

pub fn label(index: usize) -> String {
    let product = &PRODUCTS[index];
    let installed = match installed(product.family) {
        Ok(Some([a, b, c, d])) => format!("{a}.{b}.{c}.{d}"),
        Ok(None) => "未安装".to_owned(),
        Err(_) => "读取失败".to_owned(),
    };
    format!("{} · {installed}", product.label)
}

pub fn open_page(window: HWND, index: usize) -> bool {
    unsafe {
        let result = ShellExecuteW(
            window,
            wide("open").as_ptr(),
            wide(PRODUCTS[index].page).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
        (result as isize) > 32
    }
}

pub fn report() -> String {
    (0..PRODUCTS.len())
        .map(label)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn expected_family(family: &str) -> bool {
    PRODUCTS
        .iter()
        .any(|product| product.family.eq_ignore_ascii_case(family))
}

#[test]
fn compares_numeric_versions_and_rejects_invalid_identity() {
    assert!(
        package_version("OpenAI.Codex_26.1209.2770.0_x64__2p2nqsd0c76g0")
            > package_version("OpenAI.Codex_26.1209.900.0_x64__2p2nqsd0c76g0")
    );
    assert_eq!(
        package_version("OpenAI.Codex_26.1209_x64__2p2nqsd0c76g0"),
        None
    );
}

#[test]
fn muse_from_meta_is_registered_as_first_class_product() {
    let muse = info(MUSE_INDEX);
    assert_eq!(muse.label, "Muse from Meta");
    assert_eq!(muse.product_id, "9PPFK9B2FP5M");
    assert_eq!(muse.family, "Facebook.Muse_8xx8rvfyw5nnt");
    assert!(muse.page.contains("9ppfk9b2fp5m"));
    assert!(expected_family("Facebook.Muse_8xx8rvfyw5nnt"));
    assert_eq!(
        package_version("Facebook.Muse_6.22.0.0_neutral_~_8xx8rvfyw5nnt"),
        Some([6, 22, 0, 0])
    );
}
