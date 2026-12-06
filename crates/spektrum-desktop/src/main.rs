//! Spektrum 桌面版。
//!
//! 运行：`cargo run --release [-- 照片.tif]`（给了照片路径就在启动时打开它）
//! 预览链路基准测试：`cargo run --release --features bench -- --bench`（参数见 `bench` 模块）。

// Windows 正式构建不弹出控制台黑框；开发模式与 `--features bench` 保留控制台便于查看日志。
#![cfg_attr(
    all(not(debug_assertions), not(feature = "bench")),
    windows_subsystem = "windows"
)]

mod app;
mod assets;
#[cfg(feature = "bench")]
mod bench;
mod editor;
mod export;
mod films;
mod locale;
mod logger;
mod photo;
mod presets;
mod preview;
mod settings;
mod sidecar;
mod theme;
mod theme_tokens;
mod ui;
mod updater;

use std::path::PathBuf;

// 界面文字（UX-08）：locales/ 里的 YAML，编译时读进来。缺英文的条目退回中文。
rust_i18n::i18n!("locales", fallback = "zh-CN");

fn main() -> anyhow::Result<()> {
    // 必须放在 main() 最开头：处理 Velopack 安装、更新与重启激活钩子（D-08）。
    updater::init_runtime();
    logger::init();
    locale::apply(settings::AppSettings::load().language);
    let args: Vec<String> = std::env::args().skip(1).collect();

    #[cfg(feature = "bench")]
    if let Some(config) = bench::BenchConfig::from_args(&args)? {
        log::info!("spektrum-core {}", spektrum_core::VERSION);
        return app::run(app::RunOptions {
            open: None,
            fixed_preview: Some(config.viewport),
            unthrottled: true,
            bench: Some(config),
        });
    }

    #[cfg(not(feature = "bench"))]
    if args.iter().any(|arg| arg == "--bench") {
        anyhow::bail!(
            "这个版本没有编进基准测试，请用 `cargo run --release --features bench -- --bench`"
        );
    }

    let open = match args.as_slice() {
        [] => None,
        [path] if !path.starts_with("--") => Some(PathBuf::from(path)),
        _ => anyhow::bail!("用法：Spektrum [照片：DNG、RAW、TIFF、JPEG 或 PNG]"),
    };

    log::info!("spektrum-core {}", spektrum_core::VERSION);
    app::run(app::RunOptions {
        open,
        fixed_preview: None,
        unthrottled: false,
        #[cfg(feature = "bench")]
        bench: None,
    })
}
