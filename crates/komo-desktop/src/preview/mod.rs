//! 桌面预览通道。
//!
//! 链路：照片（`crate::photo`）上传成 `rgba16uint` / `rgba8uint` 纹理 → 引擎渲染调度跑胶片流水线
//! （`komo_core::chain::scheduler_with_target`：输入转换 → 负片 → 印放 → 显示编码，BGRA 字节顺序）
//! → `copy_texture_to_buffer` 读回（两块缓冲轮换）→ CPU 抽样直方图 → `DisplayGate` 判定还要不要显示 →
//! 包成 `RenderImage` → GPUI 的 `paint_image` 上传进图集并显示 → 上一帧用 `drop_image` 从图集释放。
//!
//! 这条链路只在桌面用；移动端与 Web 端直接经 `wgpu::Surface` 零拷贝上屏，不整帧读回。
//! 处理环节、请求序号和过时结果的判定都只在 `komo-core` 里有一份，这里只调用，不自带副本。

pub mod display_icc;
mod gpu;
mod pane;
mod readback;
mod renderer;
pub mod thumbnails;

use komo_core::display_encode::DisplaySpace;

pub use gpu::GpuContext;
#[cfg(feature = "bench")]
pub use pane::PaintedFrame;
pub use pane::{CropOverlayChanged, HistogramUpdated, PreviewPane, ZoomChanged, ZoomMode};
pub use renderer::{FrameReceiver, PreviewRenderer};
pub use thumbnails::{ThumbnailBatch, ThumbnailReceiver, ThumbnailRenderer, compute_auto_exposure};

/// 预览编码到哪个显示色彩空间（COL-01，显示编码规格第 2 节）。
///
/// - macOS：Display P3。主窗口的图层也标成 Display P3（[`USE_DISPLAY_P3`]），由系统转换到
///   实际的显示器。图层的标记对整个窗口生效，界面本身的颜色也按 Display P3 解释：在 P3 屏上
///   和不标时几乎一样，在 sRGB 屏上界面里的彩色会稍艳一点，灰色不受影响（架构第 4 节）。
/// - Windows、Linux：默认预设为 sRGB，启动时通过 [`display_icc`] 读取显示器 Matrix-TRC ICC 并交由引擎转换（不可用时退回 sRGB）。
pub const DISPLAY_SPACE: DisplaySpace = if cfg!(target_os = "macos") {
    DisplaySpace::DisplayP3
} else {
    DisplaySpace::Srgb
};

/// 主窗口的图层要不要标成 Display P3（GPUI 的 `WindowOptions::use_display_p3`，只在 macOS 起作用）。
/// 必须和 [`DISPLAY_SPACE`] 一致，否则系统会按错的色彩空间解释预览的码值。
pub const USE_DISPLAY_P3: bool = matches!(DISPLAY_SPACE, DisplaySpace::DisplayP3);
