//! Komo Web 端常驻渲染 WASM（W1 正式接口，D-42）。
//!
//! 复用了 `komo-core` 完整胶片流水线（`NegativeStage` → `PrintStage` → `DisplayEncoder` /
//! `ExportEncoder` / `GpuHistogram`）、共享 `komo-photo`（JPEG / PNG / 8&16 位 TIFF、EXIF、
//! 内嵌预览秒提、JPEG 95 / 16 位无损 TIFF 导出打包）与支持 `source_rect` 裁切的零拷贝全屏 Blit
//! Render Pass。严格零 `komo-raw` / `rawler` 依赖。

pub mod blit;
pub mod golden;
pub mod protocol;
pub mod viewport;

#[cfg(target_arch = "wasm32")]
pub mod web;
