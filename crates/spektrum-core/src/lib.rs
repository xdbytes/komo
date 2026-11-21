//! Spektrum 的胶片引擎。
//!
//! 约定（详见仓库根目录的 AGENTS.md）：
//!
//! - 桌面版和 iOS 版共用这一个引擎；iOS 经 C 接口打包成 XCFramework。
//! - GPU 部分用 wgpu + WGSL，和界面共用调用方创建的 `wgpu::Device`，
//!   结果以一张 wgpu 纹理交出；读回 CPU 是桌面界面层的事，iOS 不读回。
//! - 每个模块先有书面规格（`docs/specs/`）和 f64 的 CPU 参考实现，
//!   GPU 版本和它逐级对比，误差阈值写进测试，再固定金样图。
//!
//! 目前只有第一个模块 [`display_encode`]，用来走通上面这套验证流程；胶片模型在后续里程碑实现。

pub mod display_encode;

#[cfg(test)]
mod testing;

/// 引擎版本号（来自 Cargo.toml）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }
}
