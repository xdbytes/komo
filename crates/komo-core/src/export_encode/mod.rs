//! 导出编码：工作空间线性 RGB → 导出原色（sRGB / Display P3 / Adobe RGB）→
//! 负分量保亮度收域 → 裁剪 → 传递函数编码 → 8 位 TPDF 抖动（`rgba8unorm`）或
//! 16 位就近量化（`rgba16uint`）。
//!
//! 规格见仓库里的 `docs/specs/export-encode.md`（OUT-01，D-36 第 7、9 条）。
//!
//! - [`reference`](mod@reference)：f64 CPU 参考实现；
//! - [`icc_profile`]：按 ICC.1:2022（v4.4）自行生成标准 Matrix-TRC ICC 配置文件字节；
//! - [`ExportEncoder`]：GPU 版本（WGSL），实现 [`Stage`](crate::pipeline::Stage)，
//!   支持 8 位（JPEG）与 16 位（TIFF）分块导出。

mod gpu;
mod icc;
pub mod reference;

pub use gpu::{ExportEncoder, INPUT_FORMATS, OUTPUT_FORMAT_8, OUTPUT_FORMAT_10, OUTPUT_FORMAT_16};
pub use icc::icc_profile;
pub use reference::{ExportBitDepth, ExportSpace};

#[cfg(test)]
mod tests;
