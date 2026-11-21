//! 桌面预览通道（M1）。
//!
//! 链路：引擎（目前是合成测试图）按视口分辨率渲染一张线性 RGB 浮点纹理 →
//! 引擎的显示编码（`spektrum_core::display_encode`）编成 8 位、BGRA 字节顺序 →
//! `copy_texture_to_buffer` 读回（两块缓冲轮换）→ 包成 `RenderImage` →
//! GPUI 的 `paint_image` 上传进图集并显示 → 上一帧用 `drop_image` 从图集释放。
//!
//! 这条链路只在桌面用；iOS 版直接把引擎纹理交给 MTKView，不读回。
//! 显示编码等处理环节只在 `spektrum-core` 里有一份，这里只调用，不自带副本。

mod gpu;
mod pane;
mod readback;
mod renderer;
mod test_pattern;

pub use gpu::GpuContext;
#[cfg(feature = "bench")]
pub use pane::PaintedFrame;
pub use pane::PreviewPane;
pub use renderer::{FrameReceiver, PreviewRenderer};
