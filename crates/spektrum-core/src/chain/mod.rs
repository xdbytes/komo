//! 胶片流水线（M3）：输入转换 → 胶片 → 显示编码（`docs/specs/film-model.md` 第 1.3 节，D-21）。
//! 换掉了 M2 的占位流水线（输入转换 → 曝光 → 显示编码）。
//!
//! - [`pipeline`]：输入转换后面的两个环节（胶片、显示编码）。输入转换由渲染调度单独跑、
//!   按渲染尺寸缓存，所以拖动参数时只跑这两个环节。
//! - [`scheduler`]：用这条流水线建好的渲染调度。
//! - [`reference_image`]：整条链的 f64 参考，三个环节的参考实现依次接起来，中间不舍入。

use std::sync::Arc;

use crate::display_encode::{self, ChannelOrder, DisplayEncoder, DisplaySpace};
use crate::film::{self, FilmLibrary, FilmModel, FilmParams, NegativeStage, PrintStage};
use crate::input_transform::{self, SourceColorSpace};
use crate::pipeline::{Pipeline, Size};
use crate::schedule::Scheduler;

#[cfg(test)]
mod dng;
#[cfg(test)]
mod tests;

/// 负片 → 印放 → 显示编码（D-21、D-35）。胶片、相纸从 `library` 里按编辑状态的编号取；
/// 负片环节按 `[film]` 缓存输出，拖动印放参数时不重算负片。
pub fn pipeline(
    device: &wgpu::Device,
    library: Arc<FilmLibrary>,
    space: DisplaySpace,
    order: ChannelOrder,
) -> Pipeline {
    Pipeline::new(vec![
        Box::new(NegativeStage::new(device, library.clone())),
        Box::new(PrintStage::new(device, library)),
        Box::new(DisplayEncoder::new(device, space, order)),
    ])
    .expect("负片输出 rgba32float，印放输出 rgba32float，显示编码都接受")
}

/// 跑胶片流水线的渲染调度：照片交给它（`set_photo`），它跑输入转换，再跑 [`pipeline`]。
pub fn scheduler(
    device: &wgpu::Device,
    library: Arc<FilmLibrary>,
    space: DisplaySpace,
    order: ChannelOrder,
) -> Scheduler {
    Scheduler::new(pipeline(device, library, space, order))
        .expect("胶片环节接受输入转换的输出 rgba32float")
}

/// 整条链的 f64 参考：原图 `codes`（`source` 那么大）按 `color_space` 做输入转换、缩小到 `size`，
/// 按 `model`、`params` 走胶片环节，再编码到 `space`。返回 8 位 RGB，按行优先。
pub fn reference_image(
    color_space: &SourceColorSpace,
    codes: &[[u16; 3]],
    source: Size,
    size: Size,
    model: &FilmModel,
    params: &FilmParams,
    space: DisplaySpace,
) -> Vec<[u8; 3]> {
    let filmed = reference_linear(color_space, codes, source, size, model, params);
    display_encode::reference::encode_image(space, size.width, size.height, &filmed)
}

/// 整条链到胶片环节为止的 f64 参考（工作空间线性 RGB，显示编码之前）：QA-02 量的就是它（D-22）。
pub fn reference_linear(
    color_space: &SourceColorSpace,
    codes: &[[u16; 3]],
    source: Size,
    size: Size,
    model: &FilmModel,
    params: &FilmParams,
) -> Vec<[f64; 3]> {
    let linear: Vec<[f64; 3]> =
        input_transform::reference::transform_image(color_space, codes, source, size)
            .into_iter()
            .map(|trace| trace.output)
            .collect();
    film::reference::apply_image(model, params, size, &linear)
}
