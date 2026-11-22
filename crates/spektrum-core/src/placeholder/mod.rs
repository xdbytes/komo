//! 占位流水线（M2）：输入转换 → 曝光 → 显示编码。M3 有了胶片流水线以后换掉。
//!
//! 规格见仓库里的 `docs/specs/exposure.md` 第 7 节。
//!
//! - [`pipeline`]：输入转换后面的两个环节（曝光、显示编码）。输入转换由渲染调度单独跑、
//!   按渲染尺寸缓存，所以拖动曝光时只跑这两个环节。
//! - [`scheduler`]：用这条流水线建好的渲染调度。
//! - [`reference_image`]：整条链的 f64 参考，三个环节的参考实现依次接起来，中间不舍入。

use crate::display_encode::{self, ChannelOrder, DisplayEncoder, DisplaySpace};
use crate::edit::EditState;
use crate::exposure::{self, ExposureStage};
use crate::input_transform::{self, SourceColorSpace};
use crate::pipeline::{Pipeline, Size};
use crate::schedule::Scheduler;

#[cfg(test)]
mod tests;

/// 曝光 → 显示编码。显示编码输出到 `space`（macOS 预览用 Display P3），
/// 按 `order` 的字节顺序写（桌面预览用 BGRA）。
pub fn pipeline(device: &wgpu::Device, space: DisplaySpace, order: ChannelOrder) -> Pipeline {
    Pipeline::new(vec![
        Box::new(ExposureStage::new(device)),
        Box::new(DisplayEncoder::new(device, space, order)),
    ])
    .expect("曝光输出 rgba32float，显示编码接受它")
}

/// 跑占位流水线的渲染调度：照片交给它（`set_photo`），它跑输入转换，再跑 [`pipeline`]。
pub fn scheduler(device: &wgpu::Device, space: DisplaySpace, order: ChannelOrder) -> Scheduler {
    Scheduler::new(pipeline(device, space, order)).expect("曝光接受输入转换的输出 rgba32float")
}

/// 整条链的 f64 参考：原图 `codes`（`source` 那么大）按 `color_space` 做输入转换、缩小到 `size`，
/// 按 `state` 的曝光乘增益，再编码到 `space`。返回 8 位 RGB，按行优先。
pub fn reference_image(
    color_space: &SourceColorSpace,
    codes: &[[u16; 3]],
    source: Size,
    size: Size,
    state: &EditState,
    space: DisplaySpace,
) -> Vec<[u8; 3]> {
    let linear: Vec<[f64; 3]> =
        input_transform::reference::transform_image(color_space, codes, source, size)
            .into_iter()
            .map(|trace| trace.output)
            .collect();
    let exposed = exposure::reference::apply_image(state.exposure.ev, &linear);
    display_encode::reference::encode_image(space, size.width, size.height, &exposed)
}
