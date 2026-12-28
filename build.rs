//! 给 exe 嵌入 Windows 版本资源（RT_VERSION / VS_FIXEDFILEINFO），
//! 版本号取 Cargo.toml 的 package version。更新机制靠它做 PE 版本校验，
//! 发版 workflow 也会在打包后核对 FileVersion 与 tag 一致。
//!
//! winresource 需要宿主机有 rc 编译器（Windows SDK 自带），因此仅在
//! Windows 宿主机上执行；Linux 交叉 cargo check 时跳过（产物不用于发版）。

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    embed_version_resource();
}

#[cfg(windows)]
fn embed_version_resource() {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let mut parts = [0u64; 4];
    for (i, part) in version.split('.').take(4).enumerate() {
        parts[i] = part.parse().unwrap_or(0);
    }
    let packed = (parts[0] << 48) | (parts[1] << 32) | (parts[2] << 16) | parts[3];

    let mut res = winresource::WindowsResource::new();
    res.set_version_info(winresource::VersionInfo::FILEVERSION, packed);
    res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
    res.set("FileDescription", "Windows 11 任务栏系统状态栏");
    res.set("ProductName", "win-taskbar-monitor");
    res.set("OriginalFilename", "win-taskbar-monitor.exe");
    res.set("FileVersion", &version);
    res.set("ProductVersion", &version);
    if let Err(e) = res.compile() {
        panic!("嵌入版本资源失败: {e}");
    }
}
