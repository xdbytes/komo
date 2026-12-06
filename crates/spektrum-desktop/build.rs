//! 桌面端构建脚本：在 Windows 目标上将官方应用图标（ID = 1，与 `gpui-pre-windows` 的 `load_icon` 对齐）
//! 与版本元数据嵌入 `Spektrum.exe`。不定义 `RT_MANIFEST`（由 `gpui-pre` 的 `windows-manifest` 提供）。

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=locales/app.yml");
    println!("cargo:rerun-if-changed=../../assets/logo/Spektrum.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources();
    }
}

fn embed_windows_resources() {
    let manifest_dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let logo_dir = manifest_dir.join("../../assets/logo");

    let major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".into());
    let minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".into());
    let patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".into());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into());

    // 资源 ID 1 对应 `gpui-pre-windows` 的 `LoadImageW(..., PCWSTR(1), IMAGE_ICON, ...)`，
    // 同时被 Windows 资源管理器、任务栏与 Alt+Tab 用作默认应用图标。
    let rc_content = format!(
        r#"1 ICON "Spektrum.ico"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Spektrum\0"
            VALUE "FileDescription", "Spektrum — Spectral Film Simulation Darkroom\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "Spektrum\0"
            VALUE "LegalCopyright", "GPL-3.0-or-later\0"
            VALUE "OriginalFilename", "Spektrum.exe\0"
            VALUE "ProductName", "Spektrum\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    let rc_path = out_dir.join("spektrum.rc");
    std::fs::write(&rc_path, rc_content).expect("写入 Windows 资源脚本 spektrum.rc 失败");

    embed_resource::compile(&rc_path, embed_resource::ParamsIncludeDirs([logo_dir]))
        .manifest_required()
        .expect("编译并嵌入 Windows 应用图标与版本元数据失败");
}
