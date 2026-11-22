//! 曝光：工作空间的线性 RGB 乘增益 g = 2^ev。M2 占位流水线的中间环节。
//!
//! 规格见仓库里的 `docs/specs/exposure.md`。它是占位：它就是胶片流水线的负片曝光，
//! 胶片流水线换掉占位流水线时去掉（`docs/specs/film-model.md` 第 1.5 节，D-21）。
//!
//! - [`reference`](mod@reference)：f64 CPU 参考实现，规格的可执行版本，GPU 的对错以它为准。
//! - [`ExposureStage`]：GPU 版本（WGSL），实现了流水线的 [`Stage`](crate::pipeline::Stage)，
//!   从编辑状态的 `[exposure] ev` 取参数。
//! - 逐级对比测试和金样图测试在 `tests.rs`，阈值和规格第 5 节一致。

mod gpu;
pub mod reference;

pub use gpu::{ExposureStage, FORMAT};
pub use reference::EV_LIMIT;

#[cfg(test)]
mod tests;
