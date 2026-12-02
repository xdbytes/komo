//! 极简日志：GPUI、wgpu 和本程序的 `log` 输出写到 stderr。
//! 级别由环境变量 `SPEKTRUM_LOG` 控制（error / warn / info / debug / trace / off），默认 warn。
//!
//! 没设 `SPEKTRUM_LOG` 时，rawler 只放行 error：它自带的镜头库查不到镜头时会刷一串 warn
//! （“Found multiple lens definitions”“No lens definition found” 等），不影响解码，只是噪声。
//! 显式设了级别（如 `SPEKTRUM_LOG=warn`）就按设定原样输出，排查 RAW 问题时用。

struct StderrLogger {
    /// 没显式设级别时为真：压低 rawler 的输出。
    quiet_rawler: bool,
}

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        if self.quiet_rawler && metadata.target().starts_with("rawler") {
            return metadata.level() <= log::Level::Error;
        }
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{} {}] {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

pub fn init() {
    let configured = std::env::var("SPEKTRUM_LOG").ok();
    let level = match configured.as_deref() {
        Some("error") => log::LevelFilter::Error,
        Some("info") => log::LevelFilter::Info,
        Some("debug") => log::LevelFilter::Debug,
        Some("trace") => log::LevelFilter::Trace,
        Some("off") => log::LevelFilter::Off,
        _ => log::LevelFilter::Warn,
    };
    let logger = Box::new(StderrLogger {
        quiet_rawler: configured.is_none(),
    });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}
