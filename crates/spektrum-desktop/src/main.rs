//! Spektrum 桌面版。
//!
//! 运行：`cargo run --release`
//! 预览链路基准测试：`cargo run --release --features bench -- --bench`（参数见 `bench` 模块）。

mod app;
#[cfg(feature = "bench")]
mod bench;
mod logger;
// 第 2 步（打开照片、预览）接进界面以前，只有测试用到它。
#[allow(dead_code)]
mod photo;
mod preview;

fn main() -> anyhow::Result<()> {
    logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();

    #[cfg(feature = "bench")]
    let options = match bench::BenchConfig::from_args(&args)? {
        Some(config) => app::RunOptions {
            fixed_preview: Some(config.viewport),
            unthrottled: true,
            bench: Some(config),
        },
        None => app::RunOptions {
            fixed_preview: None,
            unthrottled: false,
            bench: None,
        },
    };

    #[cfg(not(feature = "bench"))]
    let options = {
        if args.iter().any(|arg| arg == "--bench") {
            anyhow::bail!(
                "这个版本没有编进基准测试，请用 `cargo run --release --features bench -- --bench`"
            );
        }
        app::RunOptions {
            fixed_preview: None,
            unthrottled: false,
        }
    };

    log::info!("spektrum-core {}", spektrum_core::VERSION);
    app::run(options)
}
