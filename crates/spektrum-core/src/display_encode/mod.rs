//! 显示编码：工作空间的线性 RGB → 转到显示原色（sRGB 或 Display P3）→ sRGB 编码 →
//! TPDF 抖动 → 8 位码值。
//!
//! 规格见仓库里的 `docs/specs/display-encode.md`。用于桌面预览（读回后交给 GPUI；macOS
//! 用 Display P3）和以后的 8 位导出。
//!
//! - [`reference`](mod@reference)：f64 CPU 参考实现，规格的可执行版本，GPU 的对错以它为准。
//! - [`DisplayEncoder`]：GPU 版本（WGSL），用调用方的 `wgpu::Device`，结果写进一张 8 位纹理。
//!   它实现了流水线的 [`Stage`](crate::pipeline::Stage)，作为预览流水线的最后一个环节。
//! - 逐级对比测试和金样图测试在 `tests.rs`，阈值和规格第 5 节一致。

mod gpu;
pub mod reference;

pub use gpu::{ChannelOrder, DisplayEncoder, INPUT_FORMATS, OUTPUT_FORMAT};
pub use reference::{DisplayIccError, DisplayProfile, DisplaySpace, DisplayTarget};

#[cfg(test)]
mod tests;
