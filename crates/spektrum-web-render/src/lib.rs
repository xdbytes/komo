//! Spektrum Web 端常驻渲染 WASM（W0 验证原型，D-42）。
//!
//! 复用了 `spektrum-core` 完整胶片流水线（`NegativeStage` → `PrintStage` → `DisplayEncoder`）与
//! 全屏三角形 Blit Render Pass，在浏览器 Dedicated Web Worker 中经 `OffscreenCanvas` 零拷贝上屏。

pub mod blit;
pub mod golden;

#[cfg(target_arch = "wasm32")]
pub mod web;
