//! 输入转换：16 位码值 → 查表线性化 → 面积平均缩小 → 乘矩阵转到工作空间（线性 Rec.2020，D65）。
//!
//! 规格见仓库里的 `docs/specs/input-transform.md`。它是流水线的第一个环节。
//!
//! - [`SourceColorSpace`]：原图的色彩空间说明（三条传递曲线和原色矩阵）。有 ICC 配置时用
//!   [`SourceColorSpace::from_icc`] 解析（外壳把 ICC 字节原样交过来，D-14），没有时由色度坐标构造；
//!   RAW 用 [`SourceColorSpace::from_camera`] 由 DNG 的相机色彩标签构造（规格 4.5，D-24）。
//! - [`camera`](mod@camera)：DNG 规范第 6 章的换算（f64），相机色彩 → 色彩空间说明。
//! - [`recover_highlights`]：RAW 的高光恢复（规格 4.6，f64），外壳解码之后、上传之前调用一次。
//! - [`reference`](mod@reference)：f64 CPU 参考实现，规格的可执行版本，GPU 的对错以它为准。
//!   规格第 4 节的矩阵（工作空间、Bradford 色适应）也在这里，显示编码也用。
//! - [`InputTransform`]：GPU 版本（WGSL），实现了流水线的 [`Stage`](crate::pipeline::Stage)。
//! - 逐级对比测试和金样图测试在 `tests.rs`，阈值和规格第 7 节一致。

pub mod camera;
mod color_space;
mod gpu;
mod highlights;
mod icc;
pub mod reference;
pub mod yuv;

pub use camera::{CameraColor, CameraColorError, Illuminant};
pub use color_space::{
    ColorSpaceError, Curve, MIN_COLORANT_DETERMINANT, Parametric, SourceColorSpace,
};
pub use gpu::{
    INPUT_FORMAT, INPUT_FORMAT_8, INPUT_FORMAT_F16, INPUT_FORMAT_F32, INPUT_FORMATS,
    InputTransform, OUTPUT_FORMAT,
};
pub use highlights::{
    HIGHLIGHT_REACH, HighlightHistogram, HighlightMoments, HighlightPlan, HighlightPrelude,
    HighlightRecovery, apply_highlight_rows, highlight_plan, highlight_prelude, recover_highlights,
    recover_highlights_with_white,
};
pub use icc::IccError;
pub use yuv::{
    APPLE_WIDE_GAMUT_PRIMARIES, VideoInputSpec, VideoPrimaries, VideoTransfer, YUV8_UV_FORMAT,
    YUV8_Y_FORMAT, YUV10_UV_FORMAT, YUV10_Y_FORMAT, YuvEncoding, YuvInputTransform, YuvMatrix,
};

// 测试用的图（金样图输入、伪随机原图）占位流水线的测试也用。
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) fn icc_srgb_for_test() -> Vec<u8> {
    icc::tests::srgb_icc()
}
