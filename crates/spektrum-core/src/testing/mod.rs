//! 测试共用的工具，只在 `cargo test` 时编译：GPU 设备、上传和读回、金样图、假环节。

pub mod golden;
pub mod gpu;
pub mod stages;
