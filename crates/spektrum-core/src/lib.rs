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
//! 模块：
//!
//! - [`edit`]：编辑状态。一张照片的全部参数是一个可以保存的值，撤销、重做只是换值，
//!   存成 TOML 文本。
//! - [`pipeline`]：流水线。各处理环节的统一接口（[`pipeline::Stage`]），以及把它们串起来的
//!   [`pipeline::Pipeline`]。
//! - [`input_transform`]：输入转换，流水线的第一个环节。把外壳交来的 16 位码值线性化、缩小到
//!   渲染尺寸、转到引擎的工作空间（线性 Rec.2020，D65）；ICC 配置的解析、DNG 相机色彩的换算
//!   也在这里。
//! - [`cie`]：CIE 的标准数表（1931 2° 色匹配函数），照决定记录 D-25 署名使用。
//! - [`exposure`]：曝光（占位），工作空间的线性 RGB 乘 2^ev。它就是胶片流水线的负片曝光，
//!   胶片流水线换掉占位流水线时去掉（`docs/specs/film-model.md` 第 1.5 节，D-21）。
//! - [`display_encode`]：显示编码，第一个走通验证流程的环节，也是预览流水线的最后一个环节。
//! - [`placeholder`]：M2 的占位流水线，输入转换 → 曝光 → 显示编码。
//! - [`schedule`]：渲染调度。请求序号和过时结果的判定、拖动中先出低分辨率、缓存输入转换的输出、
//!   一次请求拆成几步提交。
//!
//! 胶片模型在 M3 起实现，到时换掉占位流水线。

pub mod cie;
pub mod display_encode;
pub mod edit;
pub mod exposure;
pub mod input_transform;
pub mod pipeline;
pub mod placeholder;
pub mod schedule;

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
