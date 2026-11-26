//! 实时直方图模块（规格 `docs/specs/histogram.md` v1）。
//!
//! 统计显示编码输出的 8 位纹理的 64 档 RGB / 亮度分布与暗部/高光溢出标记，
//! 供零拷贝上屏的移动端仅回读 1,040 字节即可绘制实时直方图。

mod gpu;
pub mod reference;

pub use gpu::GpuHistogram;
pub use reference::{
    CLIP_RATIO_THRESHOLD, HISTOGRAM_BINS, HISTOGRAM_BUFFER_SIZE, HistogramData, HistogramRaw,
    MAX_GRID_DIM, RAW_BUFFER_WORDS,
};

#[cfg(test)]
mod tests;
