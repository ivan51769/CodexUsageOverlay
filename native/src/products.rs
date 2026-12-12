use super::*;
use windows_sys::Win32::{
    Storage::Packaging::Appx::GetPackagesByPackageFamily, UI::Shell::ShellExecuteW,
};

struct Product {
    label: &'static str,
    family: &'static str,
    page: &'static str,
}

const PRODUCTS: [Product; 4] = [
    Product {
        label: "Codex",
        family: "OpenAI.Codex_2p2nqsd0c76g0",
        page: "ms-windows-store://pdp/?ProductId=9PLM9XGG6VKS",
    },
    Product {
        label: "Claude 官网版",
        family: "Claude_pzs8sxrjxfjjc",
        page: "https://claude.ai/download",
    },
    Product {
        label: "Claude 商店版",
        family: "AnthropicPBC.Claude_fnn82j28hfe8t",
        page: "ms-windows-store://pdp/?ProductId=9P6K58THS811",
    },
    Product {
        label: "Bitwarden",
        family: "8bitSolutionsLLC.bitwardendesktop_h4e712dmw3xyy",
        page: "ms-windows-store://pdp/?ProductId=9PJSDV0VPK04",
    },
];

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
