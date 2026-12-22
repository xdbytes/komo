//! Komo 的胶片引擎。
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
//! - [`raw_denoise`]：RAW 降噪。打开 RAW 时对整幅原图做一次，不是流水线的环节（D-55）。
//! - [`cie`]：CIE 的标准数表（1931 2° 色匹配函数，D65、D55），照决定记录 D-25 署名使用。
//! - [`densitometry`]：密度计的标准光谱响应 Status A、M（ANSI IT2.18-1996，D-26）。
//! - [`film`]：胶片环节，负片曝光（含光谱重建）→ 负片冲洗 → 印放 → 相纸冲洗 → 扫描（D-21）；
//!   胶片包（外壳给文本，引擎解析、建表）。
//! - [`display_encode`]：显示编码，第一个走通验证流程的环节，也是预览流水线的最后一个环节。
//! - [`chain`]：M3 的胶片流水线，输入转换 → 胶片 → 显示编码（换掉了 M2 的占位流水线）。
//! - [`schedule`]：渲染调度。请求序号和过时结果的判定、拖动中先出低分辨率、缓存输入转换的输出、
//!   一次请求拆成几步提交。

pub mod border;
pub mod chain;
pub mod cie;
pub mod composition;
pub mod date_stamp;
pub mod densitometry;
pub mod display_encode;
pub mod edit;
pub mod export_encode;
pub mod film;
pub mod histogram;
pub mod input_transform;
pub mod pipeline;
pub mod raw_denoise;
pub mod schedule;
mod worker;

#[cfg(test)]
mod testing;

/// 引擎版本号（来自 Cargo.toml）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use crate::{display_encode, edit, film, input_transform, pipeline};

    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }

    #[test]
    fn structured_error_codes_are_stable() {
        assert_eq!(
            edit::FileError::MissingFormat.code(),
            "edit.file.missing_format"
        );
        assert_eq!(
            edit::FileError::NewerFormat { found: 99 }.code(),
            "edit.file.newer_format"
        );
        assert_eq!(input_transform::IccError::NotIcc.code(), "icc.not_icc");
        assert_eq!(
            input_transform::ColorSpaceError::ColorantNotFinite.code(),
            "color_space.colorant_not_finite"
        );
        assert_eq!(
            input_transform::CameraColorError::MissingColorMatrix1.code(),
            "camera.missing_color_matrix1"
        );
        assert_eq!(
            film::FilmDataError::Format { found: 99 }.code(),
            "film_data.unsupported_format"
        );
        assert_eq!(
            film::LibraryError::Missing(film::StockKind::Negative).code(),
            "film_library.missing_negative"
        );
        assert_eq!(
            film::ModelError::Balance { residual: 1.0 }.code(),
            "film_model.balance_failed"
        );
        assert_eq!(
            display_encode::DisplayIccError::NonPositiveLuminance.code(),
            "display_icc.non_positive_luminance"
        );
        assert_eq!(pipeline::ChainError::Empty.code(), "pipeline.empty");
    }
}
