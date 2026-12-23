//! 胶片环节：负片曝光（含光谱重建）→ 负片冲洗 → 印放 → 相纸冲洗 → 扫描（D-21）。
//!
//! 规格见仓库里的 `docs/specs/film-model.md`（各级的公式）和 `docs/specs/film-data.md`（胶片包）。
//!
//! - [`spectral`]：光谱网格（380–780 nm，每 5 nm）和网格上的常数光谱。
//! - [`bw`]：黑白负片的镜头滤镜与曝光表、黑白相纸的号数表（规格第 22 节）。
//! - [`FilmStock`]：胶片包，外壳给文本，引擎解析、校验。
//! - [`reconstruct`]：光谱重建的节点表（对数域张力样条，D-54）。
//! - [`grain`]：成片域双尺度结构颗粒（D-50、D-56，规格第 19.4 节）。
//! - [`FilmModel`]：一对胶片和相纸的全部查找表和自动平衡，换胶片、相纸时按 f64 建好，
//!   建好的留在 [`FilmLibrary`] 里（[`FilmLibrary::model`]）。
//! - [`reference`](mod@reference)：逐像素 L1–L5 的 f64 参考实现，规格的可执行版本。
//! - [`FilmStage`]：GPU 版本（WGSL），流水线的环节；[`FilmLibrary`]：外壳交来的全部胶片包。
//! - 逐级对比、离散误差、QA-02 和金样图的测试在 `tests/`，阈值和规格第 6 节一致。

pub mod bw;
pub mod curve;
pub mod direct_scan;
pub mod gallery;
mod gpu;
pub mod grain;
mod library;
mod linear;
pub(crate) mod model;
mod model_cache;
pub mod reconstruct;
pub mod reference;
pub mod spatial;
pub mod spectral;
mod stock;
mod surface;

pub use bw::{
    BW_GRADE_MAX, BW_GRADE_MIN, BwFilter, DEFAULT_BW_GRADE, DEFAULT_BW_PAPER, GradeTable,
};
pub use curve::{
    CURVE_LUT_SIZE, CURVE_MAX_POINTS, CURVE_MIN_X_GAP, CurveChannel, DEFAULT_CURVE_POINTS,
    MonotoneSpline, ToneCurve, ToneCurveLut,
};
pub use direct_scan::{
    DIRECT_SCAN_SOFT_ID, DIRECT_SCAN_STANDARD_ID, DirectNegScanPrint, DirectScanProfile,
    is_direct_scan_id,
};
pub use gallery::{StockGallery, StockTile, natural_cmp};
pub use gpu::{NEGATIVE_FORMAT, NegativeStage, PRINT_OUTPUT_FORMAT, PrintStage};
pub use grain::{
    APERTURE_UM, COARSE_BSPLINE_2D_RMS, COARSE_DIRECT_LIMIT_Q, FRAME_135_MM, Grain, GrainConfig,
    GrainRoughness, GrainTone,
};
pub use library::{DEFAULT_NEGATIVE, DEFAULT_PAPER, FilmLibrary, LibraryError, Resolved};
pub use model::{
    BwPrint, DYE_CURVE_POINTS, DyeCurve, ExposureTables, FilmModel, GRANULARITY_POINTS,
    GranularityCurve, Lut3, MIDDLE_GRAY, ModelError, NeutralCompCurve, OpticalPrint,
    PRINT_FILM_ADDITIVE_CENTERS_NM, PRINT_FILM_ADDITIVE_FWHM_NM, PRINT_FILM_LAD_GROSS,
    PRINT_FILM_UV_CUTOFF_NM, PRINT_FILM_XENON_KELVIN, PRINT_LIGHT_KELVIN, PRINT_TABLE_SIZE,
    PrintOutput, SCAN_TABLE_SIZE, integral_densities, invert, print_film_lad_dyes,
    spectral_density,
};
pub use reference::{
    AUTO_EXPOSURE_CLAMP, AUTO_EXPOSURE_DETAIL_BASE, AUTO_EXPOSURE_DETAIL_HALF, AUTO_EXPOSURE_GRID,
    AUTO_EXPOSURE_MIN_LUMA, AUTO_EXPOSURE_NOISE_FLOOR, AUTO_EXPOSURE_SPATIAL_SIGMA,
    COLOR_DEPTH_LIMIT, DEFAULT_HALATION, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT, FilmParams,
    HALATION_LIMIT, TONE_LIMIT, WB_LIMIT, auto_exposure, auto_exposure_rgba32f, gray_response,
};
pub use stock::{
    CameraExposure, Densitometry, DonorSpatial, FORMAT, FilmDataError, FilmStock, GranularityData,
    INTERLAYER, Illuminant, OLDEST_FORMAT, PaperGrade, Source, SpatialParams, StockKind,
    canonical_stock_id,
};
pub use surface::PrintSurface;

#[cfg(test)]
pub(crate) mod tests;

/// 测试用：这个线程上算过几次光晕低频图（看缓存命中没有）。
#[cfg(test)]
pub(crate) fn gpu_halation_map_builds() -> usize {
    gpu::HALATION_MAP_BUILDS.with(std::cell::Cell::get)
}
