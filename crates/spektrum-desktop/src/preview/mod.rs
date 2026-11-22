//! 桌面预览通道。
//!
//! 链路：照片（`crate::photo`）上传成 `rgba16uint` 纹理 → 引擎的渲染调度跑占位流水线
//! （`spektrum_core::placeholder::scheduler`：输入转换 → 曝光 → 显示编码，BGRA 字节顺序）→
//! `copy_texture_to_buffer` 读回（两块缓冲轮换）→ `DisplayGate` 判定还要不要显示 →
//! 包成 `RenderImage` → GPUI 的 `paint_image` 上传进图集并显示 → 上一帧用 `drop_image` 从图集释放。
//!
//! 这条链路只在桌面用；iOS 版直接把引擎纹理交给 MTKView，不读回。
//! 处理环节、请求序号和过时结果的判定都只在 `spektrum-core` 里有一份，这里只调用，不自带副本。

mod gpu;
mod pane;
mod readback;
mod renderer;

pub use gpu::GpuContext;
#[cfg(feature = "bench")]
pub use pane::PaintedFrame;
pub use pane::PreviewPane;
pub use renderer::{FrameReceiver, PreviewRenderer};
