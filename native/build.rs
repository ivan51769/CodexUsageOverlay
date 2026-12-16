//! 构建脚本：在编译期生成液态玻璃多分辨率 `.ico` 并通过 Windows 资源编译器 (`rc.exe`)
//! 将应用图标（资源 ID = 1）与版本信息直接内嵌进 Rust EXE，彻底解决无内嵌图标的问题。

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[path = "src/brand_icon.rs"]
mod brand_icon;

fn main() {
    println!("cargo:rerun-if-changed=src/brand_icon.rs");
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_bytes = brand_icon::encode_multi_size_ico();

    let out_ico = out_dir.join("app.ico");
    fs::write(&out_ico, &ico_bytes).expect("写入 OUT_DIR/app.ico 失败");

    // 同步输出一份到 assets/codex-usage-logo.ico，供快捷方式与安装脚本复用
    let assets_dir = manifest_dir.join("assets");
    let _ = fs::create_dir_all(&assets_dir);
    let asset_ico = assets_dir.join("codex-usage-logo.ico");
    let need_write = fs::read(&asset_ico).map_or(true, |existing| existing != ico_bytes);
    if need_write {
        let _ = fs::write(&asset_ico, &ico_bytes);
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.6.0".to_owned());
    let parts: Vec<u16> = version
        .split('.')
        .filter_map(|p| p.parse::<u16>().ok())
        .collect();
    let v0 = parts.first().copied().unwrap_or(0);
    let v1 = parts.get(1).copied().unwrap_or(6);
    let v2 = parts.get(2).copied().unwrap_or(0);

    let rc_content = format!(
        r#"1 ICON "app.ico"
1 VERSIONINFO
FILEVERSION {v0},{v1},{v2},0
PRODUCTVERSION {v0},{v1},{v2},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "080404B0"
    BEGIN
      VALUE "ProductName", "Codex Usage Overlay Native\0"
      VALUE "FileDescription", "Codex Usage & Update Assistant (Liquid Glass)\0"
      VALUE "FileVersion", "{v0}.{v1}.{v2}.0\0"
      VALUE "ProductVersion", "{v0}.{v1}.{v2}.0\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0804, 1200
  END
END
"#
    );

    let rc_path = out_dir.join("app.rc");
    let res_path = out_dir.join("app.res");
    fs::write(&rc_path, rc_content).expect("写入 app.rc 失败");

    if let Some(rc_exe) = locate_rc_exe() {
        let status = Command::new(&rc_exe)
            .current_dir(&out_dir)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .expect("执行 rc.exe 失败");
        assert!(status.success(), "rc.exe 编译资源失败");
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        println!("cargo:warning=未找到 Windows SDK rc.exe，跳过 EXE 图标资源内嵌");
    }
}

fn locate_rc_exe() -> Option<PathBuf> {
    if let Ok(status) = Command::new("rc.exe").arg("/?").output()
        && status.status.success()
    {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if !kits_root.exists() {
        return None;
    }
    let arch = if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let mut versions: Vec<PathBuf> = fs::read_dir(kits_root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    versions.reverse();
    for dir in versions {
        let candidate = dir.join(arch).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
