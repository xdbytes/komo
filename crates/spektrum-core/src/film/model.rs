//! 建表（`docs/specs/film-model.md` 第 1.4 节）：换胶片、相纸时由两个胶片包按 f64 建好模型的全部
//! 查找表，再算自动平衡。参考实现和 GPU 用同一套表（D-22）：参考直接用这里的 f64 值，GPU 存成 f32。
//!
//! 函数名和规格的小节对应：曝光表（4.4）、染料量曲线（11.2、14）、印放表（13.1）、扫描表（15）、
//! 自动平衡（13.3）。

use std::fmt;
use std::sync::{Arc, OnceLock};

use super::bw::{self, BwFilter, GradeTable};
use super::direct_scan::{self, DirectNegScanPrint, DirectScanProfile};
use super::grain::{GrainRecipe, GrainTileCache};
use super::jh::{self, Colorimetry};
use super::linear::{max_abs, solve3};
use super::reference;
use super::residual;
use super::spectral::{self, COUNT, Spectrum};
use super::stock::{FilmStock, GranularityData, Illuminant, SpatialParams, StockKind};
use super::surface::PrintSurface;
use crate::densitometry::{STATUS_A, integral_density};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, bradford, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// 染料量曲线的点数（第 1.4 节）。
pub const DYE_CURVE_POINTS: usize = 4096;
/// 颗粒度曲线的点数（第 19.4 节）。
pub const GRANULARITY_POINTS: usize = 256;
/// 印放表每边的节点数（第 13.1 节）。
pub const PRINT_TABLE_SIZE: usize = 33;
/// 扫描表每边的节点数（第 15 节）。
pub const SCAN_TABLE_SIZE: usize = 65;
/// 印放光源的色温（D-28）。
pub const PRINT_LIGHT_KELVIN: f64 = 3200.0;
/// 正常曝光点的灰：工作空间 0.18（D-28），自动平衡也印成 0.18（第 13.3 节）。
pub const MIDDLE_GRAY: f64 = 0.18;
/// Kodak H-1-2383 官方 gross Status A LAD 目标（红、绿、蓝，规格第 25.1 节）。
pub const PRINT_FILM_LAD_GROSS: [f64; 3] = [1.09, 1.06, 1.03];
/// 电影正片放映厅观看氙弧灯近似连续谱色温（K，规格第 25.1 节）。
pub const PRINT_FILM_XENON_KELVIN: f64 = 5400.0;
/// 电影正片 3 通道窄带加法印片灯中心波长（红、绿、蓝，nm，规格第 25.1 节）。
pub const PRINT_FILM_ADDITIVE_CENTERS_NM: [f64; 3] = [685.0, 548.0, 455.0];
/// 电影正片 3 通道窄带加法印片灯半高全宽（nm，规格第 25.1 节）。
pub const PRINT_FILM_ADDITIVE_FWHM_NM: f64 = 35.0;
/// 电影正片加法印片灯 UV 截止波长（Kodak WRATTEN No. 2B，nm，规格第 25.1 节）。
pub const PRINT_FILM_UV_CUTOFF_NM: f64 = 400.0;

/// 反解和自动平衡的残差要求（第 11.2、13.3 节）。
const NEWTON_TOLERANCE: f64 = 1e-12;
/// 牛顿法的最多步数。
const NEWTON_ITERATIONS: usize = 100;

/// 一条染料量曲线（第 11.2、14 节）：lg H 在 [x₀, x₁] 上等间隔 [`DYE_CURVE_POINTS`] 个点，每点是
/// 三层的染料量（青、品、黄）；第 j 层只取第 j 个分量（每层只看自己的曝光）。
#[derive(Clone, Debug, PartialEq)]
pub struct DyeCurve {
    pub range: [f64; 2],
    pub values: Vec<[f64; 3]>,
}

/// 三维表：每个轴 `size` 个等间隔节点，范围 `range[axis]`；节点 (i, j, k) 的下标是
/// (k · size + j) · size + i（i 是第 0 个轴）。
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3 {
    pub size: usize,
    pub range: [[f64; 2]; 3],
    pub nodes: Vec<[f64; 3]>,
}

impl Lut3 {
    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.size + j) * self.size + i
    }
}

/// 前向中性补偿表 `N_j(x)`（规格第 24.2 节，Phase 2 / D-35）：与 `negative_curve` 同 4096 点等间隔网格
/// `[x0, x1]`，存大面积中性灰曝光 `x` 处各层承受的 DIR + 捐助层基准抑制总和，保证任意 `s_dir` 下大面积
/// 灰阶零畸变且无需反解无 DIR 原曲线。
#[derive(Clone, Debug, PartialEq)]
pub struct NeutralCompCurve {
    pub range: [f64; 2],
    pub values: Vec<[f64; 3]>,
}

/// 颗粒度查找表（规格第 19.4 节）：按染料量 `[0, max_density[k]]` 等间隔采样 [`GRANULARITY_POINTS`] 点，
/// 存测量孔径 `aperture_um` 下染料量的 RMS `sigma_aperture`。
#[derive(Clone, Debug, PartialEq)]
pub struct GranularityCurve {
    pub aperture_um: f64,
    pub cloud_diameter_um: f64,
    pub max_density: [f64; 3],
    pub values: Vec<[f64; 3]>,
}

/// 只和相机胶片（负片或反转片）有关的表和常数（第 1.4、19、21、24 节）：换印放介质时不用重建。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct NegativeModel {
    pub id: String,
    pub kind: StockKind,
    /// 黑白负片：三层相同、单色颗粒（第 22.1、22.6 节）。
    pub mono: bool,
    pub log_h_ref: f64,
    /// 反转片三层锚点相对 `log_h_ref` 的平移（第 21.1 节）；别的种类是 0。
    pub layer_shift: [f64; 3],
    /// 各层中灰曲线最大染料量 `c_max[j]`（用于计算归一化第一阶段显影度 `a_j`，第 24.2 节）。
    pub c_max: [f64; 3],
    /// 是否启用第 4 青感捐助层（第 24.3 节）。
    pub has_donor: bool,
    pub exposure: Arc<ExposureTables>,
    pub curve: Arc<DyeCurve>,
    pub neutral_comp: Arc<NeutralCompCurve>,
    pub spatial: SpatialParams,
    pub granularity: Arc<GranularityCurve>,
    /// 物理毫米坐标晶体 / 染料云颗粒配方与惰性 CPU 参考瓦片缓存（第 26 节，Phase 4A）。
    pub grain: GrainTileCache,
}

impl NegativeModel {
    /// 同 [`FilmModel::log_h_offsets`]：L1 的 lg H 偏移 `lgH_ref + δ_k − lg 0.18`（第 4.4、21.1 节）。
    pub fn log_h_offsets(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.log_h_ref + self.layer_shift[k] - MIDDLE_GRAY.log10())
    }

    /// 曝光表、染料量曲线、前向中性补偿表、颗粒度表。`stock` 不是相机胶片（负片或反转片）时报错。
    pub fn build(stock: &FilmStock) -> Result<Self, ModelError> {
        if !stock.kind.is_camera_film() {
            return Err(ModelError::Kind {
                id: stock.id.clone(),
                expected: StockKind::Negative,
            });
        }
        let exposure_settings = stock.exposure.expect("相机胶片的胶片包校验过 [exposure]");
        let spatial = stock.spatial.expect("相机胶片的胶片包校验过 [spatial]");
        let gran_data = stock
            .granularity
            .as_ref()
            .expect("相机胶片的胶片包校验过 [granularity]");
        let mono = stock.kind.is_bw_negative();
        // 黑白负片：净银密度不用反解（第 22.4 节）；曝光表是五种滤镜各一张（第 22.2 节，
        // `ExposureTables` 用到才建）。
        let curve = if mono {
            bw::bw_density_curve(stock)
        } else {
            dye_curve(stock)?
        };
        let c_max = max_dye_amounts(&curve);
        let is_reversal = stock.kind == StockKind::Reversal;
        let has_donor = stock.donor_sensitivity.is_some() && spatial.donor.is_some();
        let neutral_comp = neutral_comp_curve(
            &curve,
            c_max,
            is_reversal,
            &spatial,
            exposure_settings.layer_shift,
        );
        let granularity = Arc::new(granularity_lut(gran_data));
        let grain = GrainTileCache::new(GrainRecipe::build(
            &stock.id,
            stock.kind,
            &curve,
            c_max,
            &granularity,
        ));
        Ok(Self {
            id: stock.id.clone(),
            kind: stock.kind,
            mono,
            log_h_ref: exposure_settings.log_h_ref,
            layer_shift: exposure_settings.layer_shift,
            c_max,
            has_donor,
            exposure: Arc::new(ExposureTables::new(stock)),
            curve: Arc::new(curve),
            neutral_comp: Arc::new(neutral_comp),
            spatial,
            granularity,
            grain,
        })
    }

    /// 用外部持久化缓存（如 Web OPFS）恢复的 `DyeCurve` 直接组装相机胶片模型，跳过 4096 点牛顿反解。
    pub(super) fn from_cached_curve(
        stock: &FilmStock,
        curve: DyeCurve,
    ) -> Result<Self, ModelError> {
        if !stock.kind.is_camera_film() {
            return Err(ModelError::Kind {
                id: stock.id.clone(),
                expected: StockKind::Negative,
            });
        }
        let exposure_settings = stock.exposure.expect("相机胶片的胶片包校验过 [exposure]");
        let spatial = stock.spatial.expect("相机胶片的胶片包校验过 [spatial]");
        let gran_data = stock
            .granularity
            .as_ref()
            .expect("相机胶片的胶片包校验过 [granularity]");
        let mono = stock.kind.is_bw_negative();
        let c_max = max_dye_amounts(&curve);
        let is_reversal = stock.kind == StockKind::Reversal;
        let has_donor = stock.donor_sensitivity.is_some() && spatial.donor.is_some();
        let neutral_comp = neutral_comp_curve(
            &curve,
            c_max,
            is_reversal,
            &spatial,
            exposure_settings.layer_shift,
        );
        let granularity = Arc::new(granularity_lut(gran_data));
        let grain = GrainTileCache::new(GrainRecipe::build(
            &stock.id,
            stock.kind,
            &curve,
            c_max,
            &granularity,
        ));
        Ok(Self {
            id: stock.id.clone(),
            kind: stock.kind,
            mono,
            log_h_ref: exposure_settings.log_h_ref,
            layer_shift: exposure_settings.layer_shift,
            c_max,
            has_donor,
            exposure: Arc::new(ExposureTables::new(stock)),
            curve: Arc::new(curve),
            neutral_comp: Arc::new(neutral_comp),
            spatial,
            granularity,
            grain,
        })
    }
}

/// 只和印放介质有关的表和常数（第 14、15、25 节）：换负片时不用重建。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaperModel {
    pub id: String,
    pub surface: PrintSurface,
    pub curve: Arc<DyeCurve>,
    pub scan: Arc<Lut3>,
    pub xyz_to_rgb: Mat3,
    pub white_rgb: [f64; 3],
}

impl PaperModel {
    /// 染料量曲线、扫描表、片基白（默认 `PrintSurface::Clean`）。`paper` 不是印放介质时报错。
    pub fn build(paper: &FilmStock) -> Result<Self, ModelError> {
        Self::build_with_surface(paper, PrintSurface::Clean, None)
    }

    /// 按指定纸面质感构建印放介质模型（规格第 25.1、25.2 节）：
    /// - 反射相纸（`StockKind::Paper`）：将 `surface` 的第一表面眩光与纸基反射率吸收进 L5 65³ 扫描表；
    /// - 透射电影正片（`StockKind::PrintFilm`）：忽略 `surface`（按 `Clean` 归一化），使用 5400 K 氙灯与
    ///   LAD Bradford 色适应矩阵及标量清片基白归一。
    ///
    /// 若已持有同款相纸的 `existing_curve`，直接复用避免重复反解 4096 点曲线。
    pub fn build_with_surface(
        paper: &FilmStock,
        surface: PrintSurface,
        existing_curve: Option<Arc<DyeCurve>>,
    ) -> Result<Self, ModelError> {
        if !paper.kind.is_print_media() {
            return Err(ModelError::Kind {
                id: paper.id.clone(),
                expected: StockKind::Paper,
            });
        }
        let effective_surface = if paper.kind == StockKind::Paper {
            surface
        } else {
            PrintSurface::Clean
        };
        let curve = match existing_curve {
            Some(c) => c,
            None => Arc::new(dye_curve(paper)?),
        };
        let mut scan_range = value_range(&curve);
        for axis in &mut scan_range {
            axis[0] = axis[0].min(0.0);
        }
        let (xyz_to_rgb, white_rgb) = if paper.kind == StockKind::PrintFilm {
            print_film_scan_setup(paper)?
        } else {
            let xyz_to_rgb = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
            let white_rgb = scan_base_white_rgb(paper, &xyz_to_rgb);
            (xyz_to_rgb, white_rgb)
        };
        Ok(Self {
            id: paper.id.clone(),
            surface: effective_surface,
            curve,
            scan: Arc::new(scan_table_with_surface(
                paper,
                scan_range,
                effective_surface,
            )),
            xyz_to_rgb,
            white_rgb,
        })
    }

    /// 用外部持久化缓存恢复的 `DyeCurve` 与 65³ `scan` 表直接组装印放介质模型。
    pub(super) fn from_cached(
        paper: &FilmStock,
        surface: PrintSurface,
        curve: Arc<DyeCurve>,
        scan: Arc<Lut3>,
    ) -> Result<Self, ModelError> {
        if !paper.kind.is_print_media() {
            return Err(ModelError::Kind {
                id: paper.id.clone(),
                expected: StockKind::Paper,
            });
        }
        let effective_surface = if paper.kind == StockKind::Paper {
            surface
        } else {
            PrintSurface::Clean
        };
        let (xyz_to_rgb, white_rgb) = if paper.kind == StockKind::PrintFilm {
            print_film_scan_setup(paper)?
        } else {
            let xyz_to_rgb = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
            let white_rgb = scan_base_white_rgb(paper, &xyz_to_rgb);
            (xyz_to_rgb, white_rgb)
        };
        Ok(Self {
            id: paper.id.clone(),
            surface: effective_surface,
            curve,
            scan,
            xyz_to_rgb,
            white_rgb,
        })
    }
}

/// 只和黑白相纸有关的表（第 22.7 节）：换负片时不用重建。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BwPaperModel {
    pub id: String,
    pub table: Arc<GradeTable>,
}

impl BwPaperModel {
    /// 号数表。`paper` 不是黑白相纸时报错。
    pub fn build(paper: &FilmStock) -> Result<Self, ModelError> {
        if !paper.kind.is_bw_paper() {
            return Err(ModelError::Kind {
                id: paper.id.clone(),
                expected: StockKind::BwPaper,
            });
        }
        Ok(Self {
            id: paper.id.clone(),
            table: Arc::new(bw::grade_table(paper)?),
        })
    }
}

/// 黑白印放后段（黑白负片 → 黑白可变反差相纸）的号数表、自动平衡与纸面质感（第 22.7、25.2 节）。
#[derive(Clone, Debug, PartialEq)]
pub struct BwPrint {
    pub paper: String,
    /// 中灰对齐的号数表。
    pub table: Arc<GradeTable>,
    /// 自动平衡 b：正常曝光点中灰的负片净密度 `d_ref`（第 22.7 节）。
    pub balance: f64,
    /// 黑白反射相纸表面质感（第 25.2 节，默认 `Clean`）。
    pub surface: PrintSurface,
}

/// 光学印放后段（彩色负片 → 反射相纸或透射电影正片）的表与自动平衡（第 13–14、25 节）。
#[derive(Clone, Debug, PartialEq)]
pub struct OpticalPrint {
    pub paper: String,
    /// 印放表 c → lgH′⁰（第 13.1、25.1 节），33³。
    pub print: Lut3,
    /// 相纸或电影正片的染料量曲线 P_j（第 14 节）。
    pub paper_curve: Arc<DyeCurve>,
    /// 自动平衡 b（第 13.3、25.1 节）。
    pub balance: [f64; 3],
    /// 正常曝光点的中灰在相纸上的 lg H′：lgH′⁰(c_mid) + b（自动平衡给中灰定的印放点，第 27.2 节影调的支点）。
    pub mid_log_h: [f64; 3],
    /// 反射相纸表面质感（透射电影正片恒为 `Clean`，第 25.2 节）。
    pub surface: PrintSurface,
}

/// 规格 27.2：正常曝光点的中灰（三层 lgH = lgH_ref）印到相纸上的 lg H′：lgH′⁰(c_mid) + b。
pub fn optical_mid_log_h(
    negative_curve: &DyeCurve,
    log_h_ref: f64,
    print: &Lut3,
    balance: [f64; 3],
) -> [f64; 3] {
    let c_mid = reference::curve_lookup(negative_curve, [log_h_ref; 3]);
    let printed = reference::tetrahedral(print, c_mid);
    std::array::from_fn(|k| printed[k] + balance[k])
}

/// 胶片模型的后段输出路径（第 13–15、21.5、22.7、23 节）。
#[derive(Clone, Debug, PartialEq)]
pub enum PrintOutput {
    /// 彩色负片：经 L3 印放表、L4 相纸/电影正片冲洗与自动平衡，再由 L5 扫描。
    Optical(OpticalPrint),
    /// 彩色正片（反转片）：冲洗后直接透射扫描，跳过 L3/L4 与自动平衡（D-39）。
    DirectScan,
    /// 黑白负片：一维印放 → 号数插值的相纸曲线 → 中性反射（第 22.7 节）。
    Bw(BwPrint),
    /// 彩色负片底片直扫 / 数字反转：窄带透射读取 → 参考染料基去串色 → Grade-2 S 曲线与精确黑点补偿（第 23 节）。
    DirectNegScan(DirectNegScanPrint),
}

/// 胶片模型：全部查找表和常数（第 1.4、19、21 节）。大的表用 `Arc` 和同一款负片或相纸的
/// 其他配对共用（第 7.1 节）。
#[derive(Clone, Debug, PartialEq)]
pub struct FilmModel {
    pub negative: String,
    /// 相机胶片种类（负片、反转片或黑白负片）。
    pub kind: StockKind,
    /// 黑白负片：三层相同、单色颗粒（第 22.1、22.6 节）。
    pub mono: bool,
    /// 相机胶片的正常曝光点（第 4.4、21.1 节）。
    pub log_h_ref: f64,
    /// 反转片三层锚点相对 `log_h_ref` 的 lg H 平移（第 21.1 节，2026-12-04 修订 D-39）；别的种类是 0。
    pub layer_shift: [f64; 3],
    /// 各层中灰染料量曲线最大值 `c_max`（用于归一化显影度 `a_j`，第 24.2 节）。
    pub c_max: [f64; 3],
    /// 是否启用第 4 青感捐助层（第 24.3 节）。
    pub has_donor: bool,
    /// 曝光表 T_k（含第 4 青感层分量 `[3]`），按胶片包的标定光源建一张（第 4.4、24.3 节）；黑白负片是
    /// 五种滤镜的五张首尾相接（第 22.2 节，用 [`FilmModel::exposure_for`] 取一张）。
    pub exposure: Arc<ExposureTables>,
    /// 相机胶片的染料量曲线 C_gray（第 11.2、21.2 节）。
    pub negative_curve: Arc<DyeCurve>,
    /// 空间效果参数（散射、光晕、非线性 DIR 扩散与抑制矩阵、可选第 4 捐助层，第 19.2–19.3、24.2 节）。
    pub spatial: SpatialParams,
    /// 前向中性补偿表 `N_j(x)`（第 24.2 节）。
    pub neutral_comp: Arc<NeutralCompCurve>,
    /// 物理颗粒度查找表（第 19.4、21.4 节）。
    pub granularity: Arc<GranularityCurve>,
    /// 物理毫米坐标晶体 / 染料云颗粒配方与惰性 CPU 参考瓦片缓存（第 26 节，Phase 4A）。
    pub grain: GrainTileCache,
    /// 后段输出路径：光学印放（负片）或直接透射扫描（反转片，第 21.5 节）。
    pub output: PrintOutput,
    /// 扫描表 p/c → lg X、lg Y、lg Z（第 15、21.5 节），65³。黑白不用（中性反射，第 22.7 节），
    /// 放一张 2³ 的空表。
    pub scan: Arc<Lut3>,
    /// XYZ → 线性 Rec.2020（输入转换规格 4.1 的逆）。
    pub xyz_to_rgb: Mat3,
    /// 片基白（染料量 = 0）的工作空间 RGB，输出逐通道除以它（第 15、21.5 节）。
    pub white_rgb: [f64; 3],
}

impl FilmModel {
    /// 三层的锚点 `lgH_ref + δ_k`（第 4.4、21.1 节）：0 档的 18% 灰在第 k 层落在特性曲线横轴上的 lg H。
    /// 负片、黑白负片三层都是 `log_h_ref`。
    pub fn log_h_anchors(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.log_h_ref + self.layer_shift[k])
    }

    /// L1 的 lg H 偏移 `lgH_ref + δ_k − lg 0.18`（第 4.4、21.1 节）：`lgH_k = lg E_k + 偏移_k`。
    /// 负片、黑白负片三层相同，和 `log_h_ref − lg 0.18` 逐位相同。
    pub fn log_h_offsets(&self) -> [f64; 3] {
        self.log_h_anchors()
            .map(|anchor| anchor - MIDDLE_GRAY.log10())
    }

    /// 是否为反转片直扫模型（无印放阶段）。
    pub fn is_direct_scan(&self) -> bool {
        matches!(self.output, PrintOutput::DirectScan)
    }

    /// 光学印放后段的表与自动平衡；反转片直扫、黑白、底片直扫模型返回 `None`。
    pub fn optical(&self) -> Option<&OpticalPrint> {
        match &self.output {
            PrintOutput::Optical(opt) => Some(opt),
            PrintOutput::DirectScan | PrintOutput::Bw(_) | PrintOutput::DirectNegScan(_) => None,
        }
    }

    /// 黑白印放后段；别的模型返回 `None`。
    pub fn bw(&self) -> Option<&BwPrint> {
        match &self.output {
            PrintOutput::Bw(bw) => Some(bw),
            PrintOutput::Optical(_) | PrintOutput::DirectScan | PrintOutput::DirectNegScan(_) => {
                None
            }
        }
    }

    /// 彩色负片底片直扫后段（第 23 节）；别的模型返回 `None`。
    pub fn direct_neg_scan(&self) -> Option<&DirectNegScanPrint> {
        match &self.output {
            PrintOutput::DirectNegScan(dns) => Some(dns),
            PrintOutput::Optical(_) | PrintOutput::DirectScan | PrintOutput::Bw(_) => None,
        }
    }

    /// 镜头滤镜 `filter` 的曝光表（3 × 65² 个节点，每节点 4 分量含第 4 青感层）：黑白负片按滤镜取五张里的
    /// 一张，彩色胶片只有一张、不看滤镜（第 4.4、22.2、24.3 节）。
    pub fn exposure_for(&self, filter: BwFilter) -> &[[f64; 4]] {
        let tables = self.exposure.get();
        let per_table = jh::coefficients().len();
        if tables.len() == per_table {
            tables
        } else {
            let start = filter.index() * per_table;
            &tables[start..start + per_table]
        }
    }

    /// 由负片 `negative` 和相纸 `paper` 建表、算自动平衡（默认 `PrintSurface::Clean`），不经过缓存。
    /// 要反复换胶片、相纸时用 [`FilmLibrary::model`](super::FilmLibrary::model)，它把建好的表留着（规格第 7.1 节）。
    pub fn build(negative: &FilmStock, paper: &FilmStock) -> Result<Self, ModelError> {
        Self::build_with_surface(negative, paper, PrintSurface::Clean)
    }

    /// 由负片 `negative`、印放介质 `paper` 与反射相纸表面质感 `surface` 建表，不经过缓存（规格第 25.2 节）。
    /// 对电影正片 `PrintFilm` 忽略 `surface`（恒为 `Clean`）；对非 `Clean` 的彩色反射相纸，自动平衡仍按
    /// `Clean` 扫描表定标以保留纸白微敛与眩光抬黑。
    pub fn build_with_surface(
        negative: &FilmStock,
        paper: &FilmStock,
        surface: PrintSurface,
    ) -> Result<Self, ModelError> {
        if negative.kind == StockKind::BwNegative {
            return Ok(Self::assemble_bw_with_surface(
                &NegativeModel::build(negative)?,
                &BwPaperModel::build(paper)?,
                surface,
            ));
        }
        if negative.kind != StockKind::Negative {
            return Err(ModelError::Kind {
                id: negative.id.clone(),
                expected: StockKind::Negative,
            });
        }
        let negative_model = NegativeModel::build(negative)?;
        if paper.kind == StockKind::Paper && surface != PrintSurface::Clean {
            let clean_paper = PaperModel::build(paper)?;
            let clean_model = Self::assemble(negative, paper, &negative_model, &clean_paper)?;
            let surface_paper =
                PaperModel::build_with_surface(paper, surface, Some(clean_paper.curve.clone()))?;
            return Ok(Self::with_paper_surface(&clean_model, &surface_paper));
        }
        Self::assemble(negative, paper, &negative_model, &PaperModel::build(paper)?)
    }

    /// 由彩色正片（反转片）`reversal` 单独建表，不经过缓存（规格第 21 节，D-39）。
    pub fn build_reversal(reversal: &FilmStock) -> Result<Self, ModelError> {
        if reversal.kind != StockKind::Reversal {
            return Err(ModelError::Kind {
                id: reversal.id.clone(),
                expected: StockKind::Reversal,
            });
        }
        Self::assemble_reversal(reversal, &NegativeModel::build(reversal)?)
    }

    /// 由彩色负片 `negative` 与内置底片直扫档案 `profile` 建表，不经过缓存（规格第 23 节，Phase 1）。
    pub fn build_direct_neg_scan(
        negative: &FilmStock,
        profile: DirectScanProfile,
    ) -> Result<Self, ModelError> {
        if negative.kind != StockKind::Negative {
            return Err(ModelError::Kind {
                id: negative.id.clone(),
                expected: StockKind::Negative,
            });
        }
        let negative_model = NegativeModel::build(negative)?;
        let unmix = Arc::new(Self::build_unmix_table(negative, &negative_model)?);
        Ok(Self::assemble_direct_neg_scan(
            &negative_model,
            unmix,
            profile,
        ))
    }

    /// 为彩色负片建 33³ 底片直扫去串色表（包含 `c = 0` 未曝光片基，规格第 23.2 节）。
    pub(super) fn build_unmix_table(
        negative: &FilmStock,
        negative_model: &NegativeModel,
    ) -> Result<Lut3, ModelError> {
        let mut range = value_range(&negative_model.curve);
        for axis in &mut range {
            axis[0] = axis[0].min(0.0);
        }
        direct_scan::unmix_table(negative, range)
    }

    /// 彩色负片前段表与 33³ 去串色表建好以后，按指定档案标定黑点补偿并装配底片直扫模型（第 23 节）。
    pub(super) fn assemble_direct_neg_scan(
        negative_model: &NegativeModel,
        unmix: Arc<Lut3>,
        profile: DirectScanProfile,
    ) -> Self {
        let c_mid = reference::curve_lookup(&negative_model.curve, [negative_model.log_h_ref; 3]);
        let direct = DirectNegScanPrint::build(unmix, c_mid, profile);
        Self {
            negative: negative_model.id.clone(),
            kind: StockKind::Negative,
            mono: false,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::DirectNegScan(direct),
            scan: Arc::new(Lut3 {
                size: 2,
                range: [[0.0, 1.0]; 3],
                nodes: vec![[0.0; 3]; 8],
            }),
            xyz_to_rgb: mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65)),
            white_rgb: [1.0; 3],
        }
    }

    /// 负片、相纸各自的表建好以后，再建这一对的印放表、算自动平衡。
    pub(super) fn assemble(
        negative: &FilmStock,
        paper: &FilmStock,
        negative_model: &NegativeModel,
        paper_model: &PaperModel,
    ) -> Result<Self, ModelError> {
        let mut model = Self {
            negative: negative_model.id.clone(),
            kind: StockKind::Negative,
            mono: false,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::Optical(OpticalPrint {
                paper: paper_model.id.clone(),
                print: print_table(negative, paper, value_range(&negative_model.curve)),
                paper_curve: paper_model.curve.clone(),
                balance: [0.0; 3],
                mid_log_h: [0.0; 3],
                surface: paper_model.surface,
            }),
            scan: paper_model.scan.clone(),
            xyz_to_rgb: paper_model.xyz_to_rgb,
            white_rgb: paper_model.white_rgb,
        };
        let balance = auto_balance(&model, paper)?;
        if let PrintOutput::Optical(opt) = &mut model.output {
            opt.balance = balance;
            opt.mid_log_h = optical_mid_log_h(
                &negative_model.curve,
                negative_model.log_h_ref,
                &opt.print,
                balance,
            );
        }
        Ok(model)
    }

    /// 由同一对 `(negative, paper)` 的 `Clean` 光学印放模型替换 L5 扫描表得到带纸面质感的模型：
    /// 复用 33³ 印放表、相纸曲线与 `Clean` 自动平衡，确保切换纸面不重平衡（规格第 25.2 节）。
    pub(super) fn with_paper_surface(clean: &Self, paper_model: &PaperModel) -> Self {
        let mut model = clean.clone();
        if let PrintOutput::Optical(opt) = &mut model.output {
            opt.surface = paper_model.surface;
        }
        model.scan = paper_model.scan.clone();
        model.xyz_to_rgb = paper_model.xyz_to_rgb;
        model.white_rgb = paper_model.white_rgb;
        model
    }

    /// 用外部持久化缓存恢复的 33³ 印放表与自动平衡直接组装光学印放模型。
    pub(super) fn from_cached_optical(
        negative_model: &NegativeModel,
        paper_model: &PaperModel,
        print: Lut3,
        balance: [f64; 3],
    ) -> Self {
        let mid_log_h = optical_mid_log_h(
            &negative_model.curve,
            negative_model.log_h_ref,
            &print,
            balance,
        );
        Self {
            negative: negative_model.id.clone(),
            kind: StockKind::Negative,
            mono: false,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::Optical(OpticalPrint {
                paper: paper_model.id.clone(),
                print,
                paper_curve: paper_model.curve.clone(),
                balance,
                mid_log_h,
                surface: paper_model.surface,
            }),
            scan: paper_model.scan.clone(),
            xyz_to_rgb: paper_model.xyz_to_rgb,
            white_rgb: paper_model.white_rgb,
        }
    }

    /// 用外部持久化缓存恢复的 65³ 透射扫描表直接组装反转片直扫模型。
    pub(super) fn from_cached_reversal(
        reversal: &FilmStock,
        negative_model: &NegativeModel,
        scan: Arc<Lut3>,
    ) -> Self {
        let xyz_to_rgb = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
        Self {
            negative: negative_model.id.clone(),
            kind: StockKind::Reversal,
            mono: false,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::DirectScan,
            scan,
            white_rgb: scan_base_white_rgb(reversal, &xyz_to_rgb),
            xyz_to_rgb,
        }
    }

    /// 反转片前段表建好以后，再建直接透射扫描表（规格第 21.5 节）。
    pub(super) fn assemble_reversal(
        reversal: &FilmStock,
        negative_model: &NegativeModel,
    ) -> Result<Self, ModelError> {
        let mut scan_range = value_range(&negative_model.curve);
        for axis in &mut scan_range {
            axis[0] = axis[0].min(0.0);
        }
        let xyz_to_rgb = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
        Ok(Self {
            negative: negative_model.id.clone(),
            kind: StockKind::Reversal,
            mono: false,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::DirectScan,
            scan: Arc::new(scan_table(reversal, scan_range)),
            white_rgb: scan_base_white_rgb(reversal, &xyz_to_rgb),
            xyz_to_rgb,
        })
    }
}

impl FilmModel {
    /// 黑白负片的前段表、黑白相纸的号数表建好以后，算自动平衡（第 22.7 节）：`b = d_ref`，正常曝光点的
    /// 中灰在任何号数下都印成 0.18。闭式解，不用迭代。
    pub(super) fn assemble_bw_with_surface(
        negative_model: &NegativeModel,
        paper_model: &BwPaperModel,
        surface: PrintSurface,
    ) -> Self {
        let d_ref =
            reference::curve_lookup(&negative_model.curve, [negative_model.log_h_ref; 3])[0];
        Self {
            negative: negative_model.id.clone(),
            kind: StockKind::BwNegative,
            mono: true,
            log_h_ref: negative_model.log_h_ref,
            layer_shift: negative_model.layer_shift,
            c_max: negative_model.c_max,
            has_donor: negative_model.has_donor,
            exposure: negative_model.exposure.clone(),
            negative_curve: negative_model.curve.clone(),
            spatial: negative_model.spatial,
            neutral_comp: negative_model.neutral_comp.clone(),
            granularity: negative_model.granularity.clone(),
            grain: negative_model.grain.clone(),
            output: PrintOutput::Bw(BwPrint {
                paper: paper_model.id.clone(),
                table: paper_model.table.clone(),
                balance: d_ref,
                surface,
            }),
            scan: Arc::new(Lut3 {
                size: 2,
                range: [[0.0, 1.0]; 3],
                nodes: vec![[0.0; 3]; 8],
            }),
            xyz_to_rgb: mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65)),
            white_rgb: [1.0; 3],
        }
    }
}

// ---------------------------------------------------------------------------
// 第 4.4 节 曝光表
// ---------------------------------------------------------------------------

/// 规格 4.4、4.6、24.3：标定光源 `film` 照明时的曝光表（3 × 65² 个节点，每节点 `[R, G, B, CL]`，无第 4
/// 捐助层时 `[3] = 0.0`），下标同 [`jh::node_index`]。节点光谱是统计校正后的 JH 光谱
/// （[`residual::node_reflectances`]，第 4.6 节）。
pub fn exposure_table_with_donor(
    film: Illuminant,
    sensitivity: &[Spectrum; 3],
    donor_sensitivity: Option<&Spectrum>,
) -> Vec<[f64; 4]> {
    exposure_table_of(
        residual::node_reflectances(),
        film,
        sensitivity,
        donor_sensitivity,
    )
}

/// 规格 4.6、27.1：同 [`exposure_table_with_donor`]，节点光谱换成未校正的 JH 光谱（[`jh::reflectances`]）。
/// 调过色温、色调时，光的变化查这张表，材料的校正另按调色温前的颜色取（第 4.6 节“和白平衡”）。
pub fn raw_exposure_table_with_donor(
    film: Illuminant,
    sensitivity: &[Spectrum; 3],
    donor_sensitivity: Option<&Spectrum>,
) -> Vec<[f64; 4]> {
    exposure_table_of(jh::reflectances(), film, sensitivity, donor_sensitivity)
}

/// 规格 4.4、24.3：节点光谱 `spectra`（下标同 [`jh::node_index`]）在标定光源 `film` 下的曝光表。
fn exposure_table_of(
    spectra: &[Spectrum],
    film: Illuminant,
    sensitivity: &[Spectrum; 3],
    donor_sensitivity: Option<&Spectrum>,
) -> Vec<[f64; 4]> {
    let weights = exposure_weights(film, sensitivity);
    let donor_weights = donor_sensitivity.map(|s| exposure_weight_single(film, s));
    let w0 = &weights[0];
    let w1 = &weights[1];
    let w2 = &weights[2];
    match donor_weights {
        Some(wd) => spectra
            .iter()
            .map(|f| {
                let (mut r, mut g, mut b, mut cl) = (0.0, 0.0, 0.0, 0.0);
                for i in 0..COUNT {
                    let v = f[i];
                    r += w0[i] * v;
                    g += w1[i] * v;
                    b += w2[i] * v;
                    cl += wd[i] * v;
                }
                [r, g, b, cl]
            })
            .collect(),
        None => spectra
            .iter()
            .map(|f| {
                let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
                for i in 0..COUNT {
                    let v = f[i];
                    r += w0[i] * v;
                    g += w1[i] * v;
                    b += w2[i] * v;
                }
                [r, g, b, 0.0]
            })
            .collect(),
    }
}

/// 规格 4.4：标定光源 `film` 照明时的三层曝光表（3 × 65² 个节点，兼容单测调用）。
#[cfg(test)]
pub fn exposure_table(film: Illuminant, sensitivity: &[Spectrum; 3]) -> Vec<[f64; 3]> {
    exposure_table_with_donor(film, sensitivity, None)
        .into_iter()
        .map(|v| [v[0], v[1], v[2]])
        .collect()
}

/// 规格 4.4：单层光谱曝光权重 `W S / Σ W S`（平坦反射率 1 给出 1）。
pub fn exposure_weight_single(illuminant: Illuminant, sensitivity: &Spectrum) -> Spectrum {
    let film = illuminant.spectrum();
    let layer: Spectrum = std::array::from_fn(|i| film[i] * 10f64.powf(sensitivity[i]));
    let total: f64 = layer.iter().sum();
    layer.map(|w| w / total)
}

/// 规格 4.4：三层的权重 W S_k / Σ W S_k，反射率乘上它求和就是有效曝光。
pub fn exposure_weights(illuminant: Illuminant, sensitivity: &[Spectrum; 3]) -> [Spectrum; 3] {
    std::array::from_fn(|k| exposure_weight_single(illuminant, &sensitivity[k]))
}

/// 一款相机胶片的曝光表（规格第 4.4、4.6、24.3 节）：按胶片包的标定光源建一张，用到才建，建好留着，几路渲染
/// 共用。每节点为 `[R, G, B, CL]`（无第 4 青感捐助层时 `[3] = 0.0`）；黑白负片是五种镜头滤镜的五张首尾相接
/// （第 22.2 节）。彩色胶片另有一张未校正的（[`ExposureTables::raw`]），只在调过色温、色调时用。
/// 2026-11-30 以前每种场景光源各一张（最多 5 份，D-43 删除）。
#[derive(Debug)]
pub struct ExposureTables {
    illuminant: Illuminant,
    sensitivity: [Spectrum; 3],
    donor_sensitivity: Option<Spectrum>,
    /// 黑白负片：五种镜头滤镜的光谱透过率，按 [`BwFilter::ALL`] 的顺序（第 22.2 节）；彩色胶片是 `None`。
    filters: Option<[Spectrum; bw::BW_FILTER_COUNT]>,
    table: OnceLock<Vec<[f64; 4]>>,
    raw: OnceLock<Vec<[f64; 4]>>,
}

impl ExposureTables {
    /// `negative` 是校验过的相机胶片的胶片包。
    pub fn new(negative: &FilmStock) -> Self {
        Self {
            illuminant: negative
                .exposure
                .expect("相机胶片的胶片包校验过 [exposure]")
                .illuminant,
            sensitivity: negative.sensitivity,
            donor_sensitivity: negative.donor_sensitivity,
            filters: negative
                .kind
                .is_bw_negative()
                .then(|| BwFilter::ALL.map(|filter| bw::filter_transmittance(negative, filter))),
            table: OnceLock::new(),
            raw: OnceLock::new(),
        }
    }

    /// 曝光表，3 × 65² 个节点（每节点 4 分量含第 4 层），下标同 [`jh::node_index`]；黑白负片是五张首尾相接，
    /// 共 5 × 3 × 65² 个（用 [`FilmModel::exposure_for`] 按滤镜取一张）。
    pub fn get(&self) -> &[[f64; 4]] {
        self.table.get_or_init(|| match &self.filters {
            Some(transmittance) => {
                bw::bw_exposure_tables(self.illuminant, &self.sensitivity[0], transmittance)
            }
            None => exposure_table_with_donor(
                self.illuminant,
                &self.sensitivity,
                self.donor_sensitivity.as_ref(),
            ),
        })
    }

    /// 彩色胶片未校正的曝光表（节点光谱不经过第 4.6 节的校正），排法同 [`ExposureTables::get`]；调过色温、
    /// 色调时用（第 4.6 节“和白平衡”）。黑白负片不调白平衡（第 27.1 节），返回 `None`。
    pub fn raw(&self) -> Option<&[[f64; 4]]> {
        self.filters.is_none().then(|| {
            self.raw
                .get_or_init(|| {
                    raw_exposure_table_with_donor(
                        self.illuminant,
                        &self.sensitivity,
                        self.donor_sensitivity.as_ref(),
                    )
                })
                .as_slice()
        })
    }
}

/// 表由标定光源、感光度、捐助层感光度和滤镜定，建没建过不算区别。
impl PartialEq for ExposureTables {
    fn eq(&self, other: &Self) -> bool {
        self.illuminant == other.illuminant
            && self.sensitivity == other.sensitivity
            && self.donor_sensitivity == other.donor_sensitivity
            && self.filters == other.filters
    }
}

// ---------------------------------------------------------------------------
// 第 11 节 L2、第 14 节 L4：特性曲线 → 染料量曲线
// ---------------------------------------------------------------------------

/// 折线在 `x` 上的值：线性插值，范围外取端点值（第 11.2 节）。
pub fn curve_at(points: &[[f64; 2]], x: f64) -> f64 {
    let last = points.len() - 1;
    if x <= points[0][0] {
        return points[0][1];
    }
    if x >= points[last][0] {
        return points[last][1];
    }
    let i = points.partition_point(|p| p[0] <= x).clamp(1, last);
    let (a, b) = (points[i - 1], points[i]);
    a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1])
}

/// 规格 11.2：三个通道的积分密度。
pub fn integral_densities(products: &[Spectrum; 3], density: &Spectrum) -> [f64; 3] {
    products.map(|p| integral_density(&p, density))
}

/// 规格 11.1：光谱密度 base(λ) + Σ_j c_j · d_j(λ)。
pub fn spectral_density(base: &Spectrum, dyes: &[Spectrum; 3], c: [f64; 3]) -> Spectrum {
    std::array::from_fn(|i| base[i] + c[0] * dyes[0][i] + c[1] * dyes[1][i] + c[2] * dyes[2][i])
}

/// 预计算好归一化光谱权重与解析雅可比系数的反解上下文：
/// - 每次牛顿迭代仅算 1 次 81 波长 `exp(-ln10 · Σ c_j d_j)`，三通道共用同一份透过率光谱，
///   并用精确解析雅可比 `J_{k,j} = (Σ W_k T d_j) / (Σ W_k T)` 取代有限差分（消除 12× 冗余 `pow`）。
pub(crate) struct InvertContext {
    norm_weights: [Spectrum; 3],
    w_dye: [[Spectrum; 3]; 3],
    dyes: [Spectrum; 3],
    base_trans: Spectrum,
    base_density: [f64; 3],
}

impl InvertContext {
    pub(crate) fn new(products: &[Spectrum; 3], dyes: &[Spectrum; 3], base: &Spectrum) -> Self {
        let norm_weights: [Spectrum; 3] = std::array::from_fn(|k| {
            let total: f64 = products[k].iter().sum();
            let inv = 1.0 / total;
            std::array::from_fn(|i| products[k][i] * inv)
        });
        let w_dye: [[Spectrum; 3]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|j| std::array::from_fn(|i| norm_weights[k][i] * dyes[j][i]))
        });
        let base_trans: Spectrum =
            std::array::from_fn(|i| (-std::f64::consts::LN_10 * base[i]).exp());
        let base_density: [f64; 3] = std::array::from_fn(|k| {
            let mut s = 0.0;
            for i in 0..COUNT {
                s += norm_weights[k][i] * base_trans[i];
            }
            -s.log10()
        });
        Self {
            norm_weights,
            w_dye,
            dyes: *dyes,
            base_trans,
            base_density,
        }
    }

    #[inline]
    fn eval(&self, c: [f64; 3], target: [f64; 3]) -> ([f64; 3], [f64; 3], Spectrum) {
        let mut trans = [0.0; COUNT];
        let (c0, c1, c2) = (c[0], c[1], c[2]);
        let (d0, d1, d2) = (&self.dyes[0], &self.dyes[1], &self.dyes[2]);
        let (w0, w1, w2) = (
            &self.norm_weights[0],
            &self.norm_weights[1],
            &self.norm_weights[2],
        );
        let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
        for i in 0..COUNT {
            let d = c0 * d0[i] + c1 * d1[i] + c2 * d2[i];
            let t = self.base_trans[i] * (-std::f64::consts::LN_10 * d).exp();
            trans[i] = t;
            s0 += w0[i] * t;
            s1 += w1[i] * t;
            s2 += w2[i] * t;
        }
        let s = [s0, s1, s2];
        let r = [
            -s0.log10() - self.base_density[0] - target[0],
            -s1.log10() - self.base_density[1] - target[1],
            -s2.log10() - self.base_density[2] - target[2],
        ];
        (r, s, trans)
    }

    pub(crate) fn invert(&self, target: [f64; 3], init: [f64; 3]) -> Option<[f64; 3]> {
        let norm = |r: [f64; 3]| r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
        let mut c = init;
        let (mut r, mut s, mut trans) = self.eval(c, target);
        let mut r_norm = norm(r);
        for _ in 0..NEWTON_ITERATIONS {
            if max_abs(r) < NEWTON_TOLERANCE {
                return Some(c);
            }
            let mut jacobian = [[0.0; 3]; 3];
            for k in 0..3 {
                let inv_sk = 1.0 / s[k];
                let (wd0, wd1, wd2) = (&self.w_dye[k][0], &self.w_dye[k][1], &self.w_dye[k][2]);
                let (mut a0, mut a1, mut a2) = (0.0, 0.0, 0.0);
                for i in 0..COUNT {
                    let t = trans[i];
                    a0 += wd0[i] * t;
                    a1 += wd1[i] * t;
                    a2 += wd2[i] * t;
                }
                jacobian[k][0] = a0 * inv_sk;
                jacobian[k][1] = a1 * inv_sk;
                jacobian[k][2] = a2 * inv_sk;
            }
            let step = solve3(jacobian, r)?;
            let mut t = 1.0;
            loop {
                let next = [c[0] - t * step[0], c[1] - t * step[1], c[2] - t * step[2]];
                let (rn, sn, tn) = self.eval(next, target);
                let rn_norm = norm(rn);
                if rn_norm < r_norm {
                    c = next;
                    r = rn;
                    s = sn;
                    trans = tn;
                    r_norm = rn_norm;
                    break;
                }
                t *= 0.5;
                if t < 1e-6 {
                    return (max_abs(r) < NEWTON_TOLERANCE).then_some(c);
                }
            }
        }
        (max_abs(r) < NEWTON_TOLERANCE).then_some(c)
    }
}

/// 规格 11.2：解 D_k[base + Σ c_j d_j] − D_k[base] = `target`_k。牛顿法解析雅可比，残差最大分量
/// < 10⁻¹²；牛顿步使残差变大时步长减半。从 `init` 开始。
pub fn invert(
    products: &[Spectrum; 3],
    dyes: &[Spectrum; 3],
    base: &Spectrum,
    target: [f64; 3],
    init: [f64; 3],
) -> Option<[f64; 3]> {
    InvertContext::new(products, dyes, base).invert(target, init)
}

/// 规格 11.2（负片，Status M，base = 最小密度）、第 14 节（相纸/电影正片，Status A）、第 21.2 节
/// （反转片，Status A，递减曲线）：特性曲线减去自己的最低点，在三条曲线范围的交集上等间隔取 4096 点
/// 逐点反解；递增曲线从 `x₀` 向 `x₁`、递减反转片从 `x₁`（最小密度 `c = 0`）向 `x₀`（最大密度 `D_max`）
/// 反向续接，结果均按 `lg H` 升序存入 `values`。
pub fn dye_curve(stock: &FilmStock) -> Result<DyeCurve, ModelError> {
    let products =
        spectral::products(
            stock
                .densitometry
                .responses()
                .ok_or_else(|| ModelError::Kind {
                    id: stock.id.clone(),
                    expected: StockKind::Negative,
                })?,
        );
    let base = stock.dmin.unwrap_or([0.0; COUNT]);
    let x0 = stock
        .characteristic
        .iter()
        .map(|c| c[0][0])
        .fold(f64::MIN, f64::max);
    let x1 = stock
        .characteristic
        .iter()
        .map(|c| c[c.len() - 1][0])
        .fold(f64::MAX, f64::min);
    if x0.is_nan() || x1.is_nan() || x1 <= x0 {
        return Err(ModelError::Range {
            id: stock.id.clone(),
        });
    }
    let minimum = stock
        .characteristic
        .clone()
        .map(|c| c.iter().map(|p| p[1]).fold(f64::MAX, f64::min));
    let solver = InvertContext::new(&products, &stock.dye, &base);
    let mut values = vec![[0.0; 3]; DYE_CURVE_POINTS];
    let mut init = [0.0; 3];
    if stock.kind == StockKind::Reversal {
        for n in (0..DYE_CURVE_POINTS).rev() {
            let x = curve_x([x0, x1], n);
            let target: [f64; 3] =
                std::array::from_fn(|k| curve_at(&stock.characteristic[k], x) - minimum[k]);
            let c = solver
                .invert(target, init)
                .ok_or_else(|| ModelError::Inversion {
                    id: stock.id.clone(),
                    log_h: x,
                })?;
            values[n] = c;
            init = c;
        }
    } else {
        for (n, slot) in values.iter_mut().enumerate() {
            let x = curve_x([x0, x1], n);
            let target: [f64; 3] =
                std::array::from_fn(|k| curve_at(&stock.characteristic[k], x) - minimum[k]);
            let c = solver
                .invert(target, init)
                .ok_or_else(|| ModelError::Inversion {
                    id: stock.id.clone(),
                    log_h: x,
                })?;
            *slot = c;
            init = c;
        }
    }
    Ok(DyeCurve {
        range: [x0, x1],
        values,
    })
}

/// 染料量曲线第 `n` 个点的 lg H。
pub fn curve_x(range: [f64; 2], n: usize) -> f64 {
    range[0] + (range[1] - range[0]) * n as f64 / (DYE_CURVE_POINTS - 1) as f64
}

/// 曲线上每种染料的最小到最大值：印放表、扫描表各轴的范围（第 13.1、15 节）。
pub fn value_range(curve: &DyeCurve) -> [[f64; 2]; 3] {
    std::array::from_fn(|j| {
        let lo = curve.values.iter().map(|c| c[j]).fold(f64::MAX, f64::min);
        let hi = curve.values.iter().map(|c| c[j]).fold(f64::MIN, f64::max);
        [lo, if hi > lo { hi } else { lo + 1e-9 }]
    })
}

/// 三维表第 `n` 个节点在轴 `range` 上的值。
pub fn node_value(range: [f64; 2], size: usize, n: usize) -> f64 {
    range[0] + (range[1] - range[0]) * n as f64 / (size - 1) as f64
}

// ---------------------------------------------------------------------------
// 第 13、25.1 节 L3 印放表
// ---------------------------------------------------------------------------

/// 规格 25.1：电影正片（`StockKind::PrintFilm`）3 通道窄带加法印片灯光谱：
/// `L_k(λ) = L_3200K(λ) · 1_{λ ≥ 400 nm} · exp(-(λ - μ_k)² / (2σ²))`，
/// 模拟 Bell & Howell 6123 类加法电影印片机配合 WRATTEN No. 2B UV 截止滤片。
pub fn additive_printer_light(channel: usize) -> Spectrum {
    let base = spectral::blackbody(PRINT_LIGHT_KELVIN);
    let center = PRINT_FILM_ADDITIVE_CENTERS_NM[channel];
    let sigma = PRINT_FILM_ADDITIVE_FWHM_NM / (2.0 * (2.0 * 2f64.ln()).sqrt());
    let inv_2sig2 = 1.0 / (2.0 * sigma * sigma);
    std::array::from_fn(|i| {
        let nm = spectral::lambda(i);
        if nm < PRINT_FILM_UV_CUTOFF_NM {
            0.0
        } else {
            let d = nm - center;
            base[i] * (-d * d * inv_2sig2).exp()
        }
    })
}

/// 规格 13.1、25.1：lgH′⁰_k(c) = lg( Σ S′_k L_k 10^(−D(c)) / Σ S′_k L_k )，
/// 反射相纸 L_k 取 3200 K 黑体（D-28），电影正片（`StockKind::PrintFilm`）取 UV 截止 3 通道窄带加法灯；
/// S′_k 是印放介质第 k 层的光谱感光度（线性，只用形状），D(c) 是负片的光谱密度（第 11.1 节）。
/// 10^(−D) 按 10^(−D_min) · Π_j 10^(−c_j d_j) 算（数学上相同），各轴的因子先算好。
pub fn print_table(negative: &FilmStock, paper: &FilmStock, range: [[f64; 2]; 3]) -> Lut3 {
    let lights: [Spectrum; 3] = if paper.kind == StockKind::PrintFilm {
        std::array::from_fn(additive_printer_light)
    } else {
        let bb = spectral::blackbody(PRINT_LIGHT_KELVIN);
        [bb; 3]
    };
    let base = negative.dmin.expect("负片的胶片包校验过最小密度");
    let weights: [Spectrum; 3] = std::array::from_fn(|k| {
        let light = &lights[k];
        let raw: Spectrum = std::array::from_fn(|i| {
            10f64.powf(paper.sensitivity[k][i]) * light[i] * 10f64.powf(-base[i])
        });
        let total: f64 = std::array::from_fn::<f64, COUNT, _>(|i| {
            10f64.powf(paper.sensitivity[k][i]) * light[i]
        })
        .iter()
        .sum();
        raw.map(|w| w / total)
    });
    let (w0, w1, w2) = (&weights[0], &weights[1], &weights[2]);
    table3(PRINT_TABLE_SIZE, range, &negative.dye, |transmittance| {
        let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
        for i in 0..COUNT {
            let t = transmittance[i];
            s0 += w0[i] * t;
            s1 += w1[i] * t;
            s2 += w2[i] * t;
        }
        [s0.log10(), s1.log10(), s2.log10()]
    })
}

// ---------------------------------------------------------------------------
// 第 15、25.1、25.2 节 L5 扫描表与电影正片 LAD 放映厅白适应
// ---------------------------------------------------------------------------

/// 规格 25.1：由电影正片特性曲线最低点与 Kodak H-1-2383 gross Status A LAD 目标 `(1.09, 1.06, 1.03)`
/// 反解正片 LAD 染料量 `p_LAD`。
pub fn print_film_lad_dyes(paper: &FilmStock) -> Result<[f64; 3], ModelError> {
    let products = spectral::products(&STATUS_A);
    let base = paper.dmin.unwrap_or([0.0; COUNT]);
    let minimum = paper
        .characteristic
        .clone()
        .map(|c| c.iter().map(|p| p[1]).fold(f64::MAX, f64::min));
    let target: [f64; 3] = std::array::from_fn(|k| (PRINT_FILM_LAD_GROSS[k] - minimum[k]).max(0.0));
    invert(&products, &paper.dye, &base, target, [1.0; 3]).ok_or_else(|| ModelError::Inversion {
        id: paper.id.clone(),
        log_h: 0.0,
    })
}

/// 规格 25.1：电影正片在 5400 K 氙灯下的放映白适应矩阵 `M_Rec2020 · M_Bradford(W_LAD → W_D65)`
/// 及标量开放片门白归一因子 `[s_white; 3]`（保留暖白高光与深青暗部，且清片基最高通道恒为 1.0）。
fn print_film_scan_setup(paper: &FilmStock) -> Result<(Mat3, [f64; 3]), ModelError> {
    let p_lad = print_film_lad_dyes(paper)?;
    let xenon = spectral::blackbody(PRINT_FILM_XENON_KELVIN);
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| xenon[i] * cmf[i][1]).sum();
    let base = paper.dmin.unwrap_or([0.0; COUNT]);
    let xyz_of = |p: [f64; 3]| -> [f64; 3] {
        let d = spectral_density(&base, &paper.dye, p);
        std::array::from_fn(|k| {
            (0..COUNT)
                .map(|i| xenon[i] * cmf[i][k] * 10f64.powf(-d[i]) / norm)
                .sum()
        })
    };
    let xyz_clear = xyz_of([0.0; 3]);
    let xyz_lad = xyz_of(p_lad);
    let w_lad = xyz_lad.map(|v| v / xyz_lad[1]);
    let w_d65 = Colorimetry::new().white_xyz;
    let ca = bradford(w_lad, w_d65);
    let rec2020 = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
    let xyz_to_rgb = mat_mul(&rec2020, &ca);
    let clear_rgb = mat_vec(&xyz_to_rgb, xyz_clear);
    let s_white = clear_rgb[0].max(clear_rgb[1]).max(clear_rgb[2]);
    Ok((xyz_to_rgb, [s_white; 3]))
}

/// 规格 15、25.1、25.2：构建 65³ L5 扫描表（默认 `PrintSurface::Clean`）。
pub fn scan_table(paper: &FilmStock, range: [[f64; 2]; 3]) -> Lut3 {
    scan_table_with_surface(paper, range, PrintSurface::Clean)
}

/// 规格 15、25.1、25.2：
/// - 反射相纸（`Paper`）：在 D65 下积分，并按 `surface` 吸收第一表面眩光与纸基反射率
///   `ρ_eff(λ) = (1 − r_flare) · ρ_base · ρ_0(λ) + r_flare`（`Clean` 逐位不变）；
/// - 透射电影正片（`PrintFilm`）：在 5400 K 氙灯下积分（忽略 `surface`）；
/// - 透射反转片（`Reversal`）：在 D65 下积分（忽略 `surface`）。
///
/// 均按 CIE 1931 2° 积分得 XYZ，存 lg X、lg Y、lg Z。
pub fn scan_table_with_surface(
    paper: &FilmStock,
    range: [[f64; 2]; 3],
    surface: PrintSurface,
) -> Lut3 {
    let illuminant = if paper.kind == StockKind::PrintFilm {
        spectral::blackbody(PRINT_FILM_XENON_KELVIN)
    } else {
        spectral::d65()
    };
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| illuminant[i] * cmf[i][1]).sum();
    let base_trans: Spectrum = match paper.dmin {
        Some(base) => std::array::from_fn(|i| 10f64.powf(-base[i])),
        None => [1.0; COUNT],
    };
    let effective_surface = if paper.kind == StockKind::Paper {
        surface
    } else {
        PrintSurface::Clean
    };
    let (scale, flare) = effective_surface.scale_and_flare();
    let weights: [Spectrum; 3] = std::array::from_fn(|k| {
        std::array::from_fn(|i| illuminant[i] * cmf[i][k] * base_trans[i] / norm)
    });
    let flare_xyz: [f64; 3] = if effective_surface == PrintSurface::Clean {
        [0.0; 3]
    } else {
        std::array::from_fn(|k| {
            flare
                * (0..COUNT)
                    .map(|i| illuminant[i] * cmf[i][k] / norm)
                    .sum::<f64>()
        })
    };
    let (w0, w1, w2) = (&weights[0], &weights[1], &weights[2]);
    if effective_surface == PrintSurface::Clean {
        table3(SCAN_TABLE_SIZE, range, &paper.dye, |transmittance| {
            let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
            for i in 0..COUNT {
                let t = transmittance[i];
                s0 += w0[i] * t;
                s1 += w1[i] * t;
                s2 += w2[i] * t;
            }
            [s0.log10(), s1.log10(), s2.log10()]
        })
    } else {
        table3(SCAN_TABLE_SIZE, range, &paper.dye, |transmittance| {
            let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
            for i in 0..COUNT {
                let t = transmittance[i];
                s0 += w0[i] * t;
                s1 += w1[i] * t;
                s2 += w2[i] * t;
            }
            [
                (scale * s0 + flare_xyz[0]).log10(),
                (scale * s1 + flare_xyz[1]).log10(),
                (scale * s2 + flare_xyz[2]).log10(),
            ]
        })
    }
}

/// 规格 15：片基白（p = 0）的工作空间 RGB，输出逐通道除以它使未曝光片基恒为 (1, 1, 1)（D-28）。
/// 当 `dmin` 为 `None`（反射相纸或按清晰片基建模的正片）时与 D65 完美白完全一致。
fn scan_base_white_rgb(paper: &FilmStock, xyz_to_rgb: &Mat3) -> [f64; 3] {
    let Some(base) = paper.dmin else {
        return mat_vec(xyz_to_rgb, Colorimetry::new().white_xyz);
    };
    let d65 = spectral::d65();
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
    let white_xyz: [f64; 3] = std::array::from_fn(|k| {
        (0..COUNT)
            .map(|i| d65[i] * cmf[i][k] * 10f64.powf(-base[i]) / norm)
            .sum()
    });
    mat_vec(xyz_to_rgb, white_xyz)
}

/// 建三维表：节点 (i, j, k) 的透过率（或反射率）光谱 10^(−Σ_j v_j dye_j) 交给 `node` 算节点的值。
/// 每轴的因子 10^(−v · dye(λ)) 先算好；按 k 分给几个线程。
fn table3(
    size: usize,
    range: [[f64; 2]; 3],
    dyes: &[Spectrum; 3],
    node: impl Fn(&Spectrum) -> [f64; 3] + Sync,
) -> Lut3 {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(size);
    table3_with_threads(size, range, dyes, node, threads)
}

/// 同 [`table3`]，线程数由调用方指定：`threads <= 1` 走纯串行退路（不调用 `std::thread::scope`，
/// 兼容单线程 `wasm32`，D-42），结果与多线程并行逐位相同。
pub(crate) fn table3_with_threads(
    size: usize,
    range: [[f64; 2]; 3],
    dyes: &[Spectrum; 3],
    node: impl Fn(&Spectrum) -> [f64; 3] + Sync,
    threads: usize,
) -> Lut3 {
    let factors: [Vec<Spectrum>; 3] = std::array::from_fn(|axis| {
        (0..size)
            .map(|n| {
                let v = node_value(range[axis], size, n);
                std::array::from_fn(|i| 10f64.powf(-v * dyes[axis][i]))
            })
            .collect()
    });
    let mut nodes = vec![[0.0; 3]; size * size * size];
    let threads = threads.min(size);
    let slab = size * size;
    let fill_chunk = |k_start: usize, chunk: &mut [[f64; 3]]| {
        let mut jk = [0.0; COUNT];
        let mut spectrum = [0.0; COUNT];
        for (offset, k_slab) in chunk.chunks_mut(slab).enumerate() {
            let k = k_start + offset;
            let fk = &factors[2][k];
            for j in 0..size {
                let fj = &factors[1][j];
                for l in 0..COUNT {
                    jk[l] = fj[l] * fk[l];
                }
                let row = &mut k_slab[j * size..(j + 1) * size];
                for (i, value) in row.iter_mut().enumerate() {
                    let fi = &factors[0][i];
                    for l in 0..COUNT {
                        spectrum[l] = fi[l] * jk[l];
                    }
                    *value = node(&spectrum);
                }
            }
        }
    };
    if threads <= 1 {
        fill_chunk(0, &mut nodes);
    } else {
        let per_thread = size.div_ceil(threads);
        std::thread::scope(|scope| {
            for (chunk_index, chunk) in nodes.chunks_mut(slab * per_thread).enumerate() {
                let k_start = chunk_index * per_thread;
                let fill_chunk = &fill_chunk;
                scope.spawn(move || fill_chunk(k_start, chunk));
            }
        });
    }
    Lut3 { size, range, nodes }
}

// ---------------------------------------------------------------------------
// 第 13.3 节 自动平衡
// ---------------------------------------------------------------------------

/// 规格 13.3、25.1：
/// - 反射相纸（`StockKind::Paper`）：b 使正常曝光点的中灰（三层 lgH = lgH_ref）印出来以后输出
///   `(0.18, 0.18, 0.18)`（残差 < 10⁻¹²）；
/// - 电影正片（`StockKind::PrintFilm`）：按 Kodak H-1-2383 官方 gross Status A LAD 目标 `(1.09, 1.06, 1.03)`
///   定时，使正常曝光中灰负片冲洗后精确落于 `p_LAD`（在 4096 点正片曲线上闭式线性反解）。
pub fn auto_balance(model: &FilmModel, paper: &FilmStock) -> Result<[f64; 3], ModelError> {
    let opt = model.optical().ok_or_else(|| ModelError::Kind {
        id: model.negative.clone(),
        expected: StockKind::Negative,
    })?;
    let c = reference::curve_lookup(&model.negative_curve, [model.log_h_ref; 3]);
    let printed = reference::tetrahedral(&opt.print, c);
    if paper.kind == StockKind::PrintFilm {
        let p_lad = print_film_lad_dyes(paper)?;
        let mut b = [0.0; 3];
        let curve = &opt.paper_curve;
        let last = curve.values.len() - 1;
        for k in 0..3 {
            let goal = p_lad[k];
            let mut found = None;
            for i in 0..last {
                let y0 = curve.values[i][k];
                let y1 = curve.values[i + 1][k];
                if y0 <= goal && goal <= y1 && y1 > y0 {
                    let t = (goal - y0) / (y1 - y0);
                    let x0 = curve_x(curve.range, i);
                    let x1 = curve_x(curve.range, i + 1);
                    found = Some(x0 + t * (x1 - x0));
                    break;
                }
            }
            let x_lad = found.ok_or(ModelError::Balance { residual: goal })?;
            b[k] = x_lad - printed[k];
        }
        let log_h = [0, 1, 2].map(|k| printed[k] + b[k]);
        let p_out = reference::curve_lookup(curve, log_h);
        let err = max_abs([0, 1, 2].map(|k| p_out[k] - p_lad[k]));
        if err < 1e-9 {
            return Ok(b);
        }
        return Err(ModelError::Balance { residual: err });
    }
    let aim = MIDDLE_GRAY.log10();
    let residual = |b: [f64; 3]| -> [f64; 3] {
        let log_h = [0, 1, 2].map(|k| printed[k] + b[k]);
        let p = reference::curve_lookup(&opt.paper_curve, log_h);
        let rgb = reference::scan(model, p).rgb;
        rgb.map(|v| v.max(1e-12).log10() - aim)
    };
    let mut b: [f64; 3] = std::array::from_fn(|k| {
        let curve = &paper.characteristic[k];
        let minimum = curve.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let goal = minimum - aim;
        let x = curve
            .windows(2)
            .find(|w| w[0][1] <= goal && goal <= w[1][1] && w[1][1] > w[0][1])
            .map_or((curve[0][0] + curve[curve.len() - 1][0]) / 2.0, |w| {
                w[0][0] + (goal - w[0][1]) / (w[1][1] - w[0][1]) * (w[1][0] - w[0][0])
            });
        x - printed[k]
    });
    let norm = |r: [f64; 3]| r.iter().map(|v| v * v).sum::<f64>();
    let mut r = residual(b);
    for _ in 0..NEWTON_ITERATIONS {
        if max_abs(r) < NEWTON_TOLERANCE {
            return Ok(b);
        }
        let mut jacobian = [[0.0; 3]; 3];
        for j in 0..3 {
            let h = 1e-7;
            let mut d = b;
            d[j] += h;
            let rd = residual(d);
            for k in 0..3 {
                jacobian[k][j] = (rd[k] - r[k]) / h;
            }
        }
        let Some(step) = solve3(jacobian, r) else {
            break;
        };
        let mut t = 1.0;
        loop {
            let next = [0, 1, 2].map(|j| b[j] - t * step[j]);
            let rn = residual(next);
            if norm(rn) < norm(r) {
                b = next;
                r = rn;
                break;
            }
            t *= 0.5;
            if t < 1e-9 {
                break;
            }
        }
    }
    if max_abs(r) < NEWTON_TOLERANCE {
        Ok(b)
    } else {
        Err(ModelError::Balance {
            residual: max_abs(r),
        })
    }
}

/// 规格 24.2：Hill / QDI 竞争动力学非线性释放函数 `r(a) = a^γ / (a^γ + κ (1 − a)^γ)`。
/// `κ = 1, γ = 1` 时严格退化为线性 `r(a) = a`；`a ≤ 0 → 0`，`a ≥ 1 → 1`。
#[inline]
pub fn hill_release(a: f64, kappa: f64, gamma_r: f64) -> f64 {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    if (gamma_r - 1.0).abs() <= 1e-12 {
        return a / (a + kappa * (1.0 - a));
    }
    let ag = a.powf(gamma_r);
    let bg = (1.0 - a).powf(gamma_r);
    ag / (ag + kappa * bg)
}

/// 归一化显影度 `a = c / c_max`（夹到 [0, 1]），反转片取 `1 − a`（第 24.2 节）。
fn c_frac(c: f64, c_max: f64, is_reversal: bool) -> f64 {
    let frac = (c / c_max).clamp(0.0, 1.0);
    if is_reversal { 1.0 - frac } else { frac }
}

/// 各层中灰染料量曲线的最大值 `c_max[j]`（下限 `1e-9` 防除零）。
pub fn max_dye_amounts(curve: &DyeCurve) -> [f64; 3] {
    std::array::from_fn(|j| {
        curve
            .values
            .iter()
            .map(|c| c[j])
            .fold(0.0_f64, f64::max)
            .max(1e-9)
    })
}

/// 规格 24.2：在 `negative_curve` 同 4096 点等间隔网格 `[x0, x1]` 上预计算前向中性补偿表
/// `N_j(x) = Σ_k A_jk r_k(a_gray,k(x)) + B_j r_CL(a_gray,CL(x))`。
///
/// 反转片三层锚点错开（`layer_shift` 不全为 0，第 21.1 节）时，沿引擎里的中灰建：第 j 层在 x 时第 k 层在
/// `x − δ_j + δ_k`，`N_j(x) = Σ_k A_jk r_k(C_k(x − δ_j + δ_k))`，大面积中灰上 DIR 照样严格抵消（第 24.2 节）。
/// 全为 0 时和原来逐位相同。
pub fn neutral_comp_curve(
    negative_curve: &DyeCurve,
    c_max: [f64; 3],
    is_reversal: bool,
    spatial: &SpatialParams,
    layer_shift: [f64; 3],
) -> NeutralCompCurve {
    let a_mat = &spatial.dir_matrix;
    let kappa = spatial.dir_kappa;
    let gamma_r = spatial.dir_gamma;
    let donor = spatial.donor;
    if layer_shift != [0.0; 3] {
        let release =
            |k: usize, c: f64| hill_release(c_frac(c, c_max[k], is_reversal), kappa[k], gamma_r);
        let last = (negative_curve.values.len() - 1) as f64;
        let [x0, x1] = negative_curve.range;
        let values = negative_curve
            .values
            .iter()
            .enumerate()
            .map(|(n, node)| {
                let x = x0 + (x1 - x0) * n as f64 / last;
                std::array::from_fn(|j| {
                    let r: [f64; 3] = std::array::from_fn(|k| {
                        let c = if k == j {
                            node[k]
                        } else {
                            reference::curve_lookup_channel(
                                negative_curve,
                                k,
                                x - layer_shift[j] + layer_shift[k],
                            )
                        };
                        release(k, c)
                    });
                    let donor_term = donor.map_or(0.0, |d| {
                        let c = reference::curve_lookup_channel(
                            negative_curve,
                            1,
                            x - layer_shift[j] + layer_shift[1],
                        );
                        d.weights[j]
                            * hill_release(c_frac(c, c_max[1], is_reversal), d.kappa, gamma_r)
                    });
                    a_mat[j][0] * r[0] + a_mat[j][1] * r[1] + a_mat[j][2] * r[2] + donor_term
                })
            })
            .collect();
        return NeutralCompCurve {
            range: negative_curve.range,
            values,
        };
    }
    let values = negative_curve
        .values
        .iter()
        .map(|&c| {
            let a: [f64; 3] = std::array::from_fn(|k| {
                let frac = (c[k] / c_max[k]).clamp(0.0, 1.0);
                if is_reversal { 1.0 - frac } else { frac }
            });
            let r: [f64; 3] = std::array::from_fn(|k| hill_release(a[k], kappa[k], gamma_r));
            let (b_w, r_cl) = match donor {
                Some(d) => (d.weights, hill_release(a[1], d.kappa, gamma_r)),
                None => ([0.0; 3], 0.0),
            };
            std::array::from_fn(|j| {
                a_mat[j][0] * r[0] + a_mat[j][1] * r[1] + a_mat[j][2] * r[2] + b_w[j] * r_cl
            })
        })
        .collect();
    NeutralCompCurve {
        range: negative_curve.range,
        values,
    }
}

/// 规格 19.4：把胶片包里的颗粒度折线重采样为 256 点等间隔表（下限 0，上限为折线最大的染料量）。
pub fn granularity_lut(data: &GranularityData) -> GranularityCurve {
    let max_density: [f64; 3] = std::array::from_fn(|k| {
        let last = data.curves[k][data.curves[k].len() - 1][0];
        if last > 0.0 { last } else { 1.0 }
    });
    let mut values = vec![[0.0; 3]; GRANULARITY_POINTS];
    for (i, slot) in values.iter_mut().enumerate() {
        let frac = i as f64 / (GRANULARITY_POINTS - 1) as f64;
        for k in 0..3 {
            let d = frac * max_density[k];
            slot[k] = curve_at(&data.curves[k], d).max(0.0);
        }
    }
    GranularityCurve {
        aperture_um: data.aperture_um,
        cloud_diameter_um: data.cloud_diameter_um,
        max_density,
        values,
    }
}

/// 建表出的错。用校验过的胶片包不该出现；出现时说明数据或模型有问题。
#[derive(Clone, Debug, PartialEq)]
pub enum ModelError {
    /// 负片的位置给了相纸，或者反过来。
    Kind { id: String, expected: StockKind },
    /// 三条特性曲线的范围没有交集。
    Range { id: String },
    /// 特性曲线在 lg H = `log_h` 处反解不出染料量。
    Inversion { id: String, log_h: f64 },
    /// 自动平衡没有收敛。
    Balance { residual: f64 },
}

impl ModelError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Kind { .. } => "film_model.wrong_kind",
            Self::Range { .. } => "film_model.disjoint_range",
            Self::Inversion { .. } => "film_model.inversion_failed",
            Self::Balance { .. } => "film_model.balance_failed",
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kind { id, expected } => {
                write!(
                    f,
                    "{id} 不是{}",
                    match expected {
                        StockKind::Negative => "负片",
                        StockKind::Reversal => "反转片",
                        StockKind::Paper => "相纸",
                        StockKind::PrintFilm => "电影正片",
                        StockKind::BwNegative => "黑白负片",
                        StockKind::BwPaper => "黑白相纸",
                    }
                )
            }
            Self::Range { id } => write!(f, "{id} 的三条特性曲线没有共同的范围"),
            Self::Inversion { id, log_h } => {
                write!(f, "{id} 的特性曲线在 lg H = {log_h} 处反解不出染料量")
            }
            Self::Balance { residual } => write!(f, "自动平衡没有收敛（残差 {residual:e}）"),
        }
    }
}

impl std::error::Error for ModelError {}
