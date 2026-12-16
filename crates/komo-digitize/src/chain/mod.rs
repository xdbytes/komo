//! 第三层校验（需求第 8 节）：整条链路的效果。用胶片包（`data/films/`）建引擎的模型
//! （`komo_core::film`，参考实现），走 L1–L5 看灰阶和颜色。
//!
//! 灰阶（每一对胶片和相纸）：
//!
//! - **自动平衡**：正常曝光点的中灰印成 (0.18, 0.18, 0.18)（规格第 13.3 节；这是建表时解出来的，
//!   这里只是复核）。
//! - **灰阶的中性**：场景的灰从正常曝光点以下 3 档到以上 3 档，印出来和同样明度的中性灰差多少
//!   （ΔE00，白点是相纸白）。同时记下偏色从哪来：相纸三层同样移动曝光时自己的偏色（相纸特性曲线
//!   三条的形状差），和负片的印放密度三层偏离平均的大小（负片特性曲线、染料、相纸感光度的组合）。
//! - **能调到中性**：负片欠曝、过曝时，用界面上的印放曝光和滤色（范围见桌面的 `editor/param.rs`）
//!   能不能把场景的中灰印回 18%、中性（需求第 8 节第三层“灰阶印出来能调到中性”）。
//!
//! 颜色（CIE 公开的色样光谱，`data/validation/cie/`，有数据时才做）见 [`samples`]。
//!
//! 天光重建（每一对，含黑白）：天光、天光照的阴影按 RGB 走和直接用真光谱比，见 [`sky`]。
//!
//! 锐度（每一款负片）：引擎的散射 + DIR 在中性正弦靶上的 MTF 和手册的 MTF 比，见 [`mtf`]
//! （手册在 `films` 旁边的 `datasheets/` 里）。
//!
//! 颗粒度（VISION3 三款、富士三款）：引擎的颗粒换成密度计读到的 σ，和手册的颗粒度比，见 [`grain`]。
//!
//! 阈值都写在 [`LIMITS`] 旁边，依据写明；结果写进 `data/validation/chain.toml`，`cargo test` 核对
//! 它是最新的。

pub mod bw;
pub mod color;
pub mod grain;
pub mod mtf;
pub mod samples;
pub mod sky;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use komo_core::densitometry::STATUS_A;
use komo_core::film::reference::{
    FilmParams, curve_lookup, develop_uniform_patch, luminance, negative_exposure, print_offsets,
    print_pixel, scan, tetrahedral, trace_negative_image,
};
use komo_core::film::{
    DirectScanProfile, FilmModel, FilmStock, Frame, MIDDLE_GRAY, PRINT_FILM_LAD_GROSS, StockKind,
    integral_densities, print_film_lad_dyes, spectral, spectral_density,
};
use komo_core::input_transform::reference::{D65, REC2020_PRIMARIES, mat_vec};
use komo_core::pipeline::Size;

use color::{delta_e00, lab};

/// 要查的胶片和印放介质组合（负片编号, 相纸/电影正片编号）。覆盖全部 16 款负片（按修订 D-34
/// 智能匹配推荐默认介质：人像/柔调 5 款配 Supra Endura、通用/高饱和 7 款配 Endura Premier、
/// 电影 4 款配 VISION 2383）以及其余 4 款物理相纸（配代表负片 Portra 400）。
pub const PAIRS: &[(&str, &str)] = &[
    // 人像 / 柔调静物负片 → Supra Endura（修订 D-34）
    ("kodak-portra-400", "kodak-supra-endura"),
    ("kodak-portra-160", "kodak-supra-endura"),
    ("kodak-portra-800", "kodak-supra-endura"),
    ("fujicolor-pro-160s", "kodak-supra-endura"),
    ("fujicolor-pro-400h", "kodak-supra-endura"),
    // 通用 / 消费 / 高饱和静物负片 → Endura Premier（修订 D-34）
    ("kodak-ektar-100", "kodak-endura-premier"),
    ("kodak-gold-200", "kodak-endura-premier"),
    ("kodak-ultramax-400", "kodak-endura-premier"),
    ("kodak-pro-image-100", "kodak-endura-premier"),
    ("fujicolor-c200", "kodak-endura-premier"),
    ("fujicolor-superia-xtra-400", "kodak-endura-premier"),
    ("fujicolor-pro-160c", "kodak-endura-premier"),
    // 电影负片 → VISION 2383（修订 D-34）
    ("kodak-vision3-200t", "kodak-vision-2383"),
    ("kodak-vision3-250d", "kodak-vision-2383"),
    ("kodak-vision3-500t", "kodak-vision-2383"),
    ("kodak-vision3-50d", "kodak-vision-2383"),
    // 其余 4 款物理相纸（配代表负片 Portra 400，确保 6 款物理印放介质全覆盖）
    ("kodak-portra-400", "kodak-endura-premier"),
    ("kodak-portra-400", "kodak-portra-endura"),
    ("kodak-portra-400", "kodak-ultra-endura"),
    ("kodak-portra-400", "fujicolor-ever-beauty-type-ii"),
];

/// 彩色负片底片直扫组合（规格第 23 节，Phase 1）：覆盖 7 款主流静物负片与 2 款电影负片代表
/// （标准直扫）以及 Portra 400 柔顺直扫。
pub const DIRECT_SCAN_PAIRS: &[(&str, DirectScanProfile)] = &[
    ("kodak-portra-400", DirectScanProfile::Standard),
    ("kodak-portra-160", DirectScanProfile::Standard),
    ("kodak-ektar-100", DirectScanProfile::Standard),
    ("kodak-gold-200", DirectScanProfile::Standard),
    ("kodak-ultramax-400", DirectScanProfile::Standard),
    ("fujicolor-pro-400h", DirectScanProfile::Standard),
    ("fujicolor-superia-xtra-400", DirectScanProfile::Standard),
    ("kodak-vision3-250d", DirectScanProfile::Standard),
    ("kodak-vision3-500t", DirectScanProfile::Standard),
    ("kodak-portra-400", DirectScanProfile::Soft),
];

/// 要查的彩色正片（反转片，D-39）：单卷直接透射扫描，不搭配相纸。
pub const REVERSALS: &[&str] = &[
    "fujichrome-velvia-50",
    "fujichrome-provia-100f",
    "fujichrome-astia-100f",
    "fujichrome-velvia-100",
    "kodak-ektachrome-e100",
    "kodak-ektachrome-e100vs",
    "kodak-kodachrome-64",
];

/// 界面上印放曝光的范围（档）和滤色的范围（CC），和桌面 `editor/param.rs` 的
/// `PRINT_EXPOSURE`、`FILTER` 一致（开发工具不依赖桌面程序，这里照抄，测试里核对不了，改的时候一起改）。
pub const UI_PRINT_EXPOSURE: f64 = 3.0;
pub const UI_FILTER: f64 = 50.0;

/// 各项检查的阈值。
pub struct Limits {
    /// 自动平衡后中灰和 0.18 灰的 ΔE00。建表时牛顿法解到输出的 lg 残差 < 10⁻¹²，这里只防回归。
    pub balance_de00: f64,
    /// 灰阶的中性，正常曝光点以下 0.5 档到以上 3 档（中间调和亮部）。第一对实测最大 1.74（以下 0.5 档，
    /// 略偏青绿）。人眼对中间调的中性最敏感，2 ΔE00 大约是并排比较刚能看出的差。
    pub gray_midtones_de00: f64,
    /// 灰阶的中性，以下 0.5 到 3 档（暗部）。第一对实测最大 4.64（以下 1.75 档，相纸上 L* 10，偏青绿），
    /// 其中 3.8 是相纸自己的：Endura 手册的三条特性曲线在高密度端不平行（规格第 9 节最后一条）。
    /// 2026-11-23 项目所有者看过真照片后定为已知的不足、模型不改；这个阈值只防它变得更差。
    pub gray_shadows_de00: f64,
    /// 负片欠曝、过曝的范围（档）：在这个范围里，中灰要能用界面上的印放曝光、滤色调回中性。
    /// −2 到 +3：负片一般能承受的欠曝和过曝（Portra 的手册说曝光宽容度大，没有给数），也是摄影师
    /// 常用的范围。
    pub adjustable_from: f64,
    pub adjustable_to: f64,
}

pub const LIMITS: Limits = Limits {
    balance_de00: 0.01,
    // 修订 D-34 后各负片按推荐介质配对（人像配 Supra Endura、通用/高饱和配 Endura Premier、电影配 2383）：
    // 更陡相纸使同一负片特性曲线三层差按反差比例放大，跨厂富士 Pro 400H → Supra Endura 亮部 7.42；
    // Phase 2 色罩抵消以后没有收敛：富士 Pro 三款的偏差主要来自负片手册的三层反差比（2026-12-03 审计第 4 条，
    // 2026-12-04 定暂不改）。2026-12-16 反射相纸 Clean 启用精确黑点补偿（移除约 0.005 物理黑底抬灰）后，
    // −1.75 档暗部 L* 由 ~13.8 落回 ~11.0，同等线性通道差经 CIELAB 低亮度斜率放大，Portra 160 / Pro 400H
    // → Supra Endura 暗部实测 8.26 / 8.71（与底片直扫暗部护栏 9.0 一致）；亮部/中间调仍守 8.0，暗部取 9.0 防回归。
    gray_midtones_de00: 8.0,
    gray_shadows_de00: 9.0,
    adjustable_from: -2.0,
    adjustable_to: 3.0,
};

/// 颜色检查（[`samples`]）的阈值。
pub struct SampleLimits {
    /// 光谱重建（按 RGB 重建对真光谱）在负片每一层 |Δ lg H| 的平均。依据：第一轮选 JH 时的实验 2
    /// （规格第 4.2 节，4000 个平滑的合成反射率）红层平均 0.17，D-23 照这个量级接受；真色样实测
    /// 红层平均 0.084（CIE 224）、0.092（CIE 13.3）。印片的 ΔE00 只记录：饱和的蓝紫经过相纸的高反差
    /// 会放大到十几（规格第 4.3 节）。
    pub reconstruction_layer_mean: f64,
    /// 算色相偏移的色样的最低彩度（色样本身的 C*ab）：彩度太低时色相没有意义。
    pub hue_min_chroma: f64,
    /// 色相偏移的均值上限（度）：全部 13 对实测 7.8°–13.2°，取 16° 抓整体色偏或曲线截断（如截断可致 40°+）。
    /// 2026-12-03 光谱重建加统计校正（D-45）时放到 22°，2026-12-05 D-45 撤回，回到 16°。
    pub hue_shift_mean_max: f64,
    /// 色相偏移的单块上限（度）：取 90° 防通道接反、染料认错（110°–180°）等量级错误。现在（光谱重建不做统计
    /// 校正）最大的是富士 Pro 400H → Supra Endura 77.05°、Pro 160S → Supra Endura 70.46°（CIE 224）。光谱重建
    /// 校正（D-45，2026-12-05 已撤回）期间是 82.63°、78.30°，都在 CIE 224 第 59 块（L* 86.4、C* 15.9 的浅青，
    /// 刚过统计线）：高光偏暖把它印到 C* 只剩 3.7–5.1，色相角很敏感。原来写的“Phase 2 色罩抵消与第 4 青感层后
    /// 收紧”没有成立；根源是富士 Pro 的高光偏暖，项目所有者 2026-12-04 定暂不改（2026-12-03 胶片仿真质量审计
    /// 第 4 条、第八节第 4 小节第 4 点）。
    pub hue_shift_max: f64,
}

pub const LIMITS_SAMPLES: SampleLimits = SampleLimits {
    reconstruction_layer_mean: 0.17,
    hue_min_chroma: 15.0,
    hue_shift_mean_max: 16.0,
    hue_shift_max: 90.0,
};

/// 灰阶取样：正常曝光点以下 3 档到以上 3 档，每 1/4 档。
const GRAY_FROM: f64 = -3.0;
const GRAY_TO: f64 = 3.0;
const GRAY_STEP: f64 = 0.25;
/// 中间调和暗部的分界（档）：比它暗的算暗部。
const SHADOW_EDGE: f64 = -0.5;

/// 一项检查的结果（写进 `chain.toml`，格式同第二层的 `checks.toml`）。
#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub check: &'static str,
    /// 胶片和相纸的组合，例如 `kodak-portra-400 → kodak-endura-premier`。
    pub subject: String,
    pub title: String,
    pub passed: bool,
    pub limit: String,
    pub measured: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// 一对负片和相纸、负片与底片直扫配置，或单卷反转片（`paper` 和 `direct_scan` 均为 `None`）。
pub struct Pair {
    pub negative: FilmStock,
    pub paper: Option<FilmStock>,
    pub direct_scan: Option<DirectScanProfile>,
    pub model: FilmModel,
}

/// 工作空间线性 Rec.2020 RGB 换回标准 D65 归一化 XYZ（Y = 1 对应 [1, 1, 1]）。
pub(super) fn rgb_to_xyz(_model: &FilmModel, rgb: [f64; 3]) -> [f64; 3] {
    let to_xyz = komo_core::input_transform::reference::rgb_to_xyz(REC2020_PRIMARIES, D65);
    mat_vec(&to_xyz, rgb)
}

impl Pair {
    pub fn subject(&self) -> String {
        match (&self.paper, self.direct_scan) {
            (Some(paper), _) => format!("{} → {}", self.negative.id, paper.id),
            (None, Some(profile)) => format!("{} → {}", self.negative.id, profile.id()),
            (None, None) => self.negative.id.clone(),
        }
    }

    /// 是否为电影正片配对（`StockKind::PrintFilm`，如 VISION 2383，规格第 25.1 节）。
    pub fn is_print_film(&self) -> bool {
        self.paper
            .as_ref()
            .is_some_and(|p| p.kind == StockKind::PrintFilm)
    }

    /// 片基白 / 参考白的 XYZ（D65 下，Y = 1）。
    /// 对光学印放（含黑点补偿后的反射相纸与 5400 K 氙灯 LAD 适应后的电影正片）及底片直扫，
    /// 参考白为标准 D65 白 `[1, 1, 1]`。
    pub fn white(&self) -> [f64; 3] {
        if self.model.optical().is_some() || self.model.direct_neg_scan().is_some() {
            return rgb_to_xyz(&self.model, [1.0; 3]);
        }
        scan(&self.model, [0.0; 3]).xyz
    }

    /// 将 `scan(model, p)` 转成校验空间的 XYZ（光学印放统一取 L5 最终输出 `scanned.rgb` 对应的 D65 XYZ，
    /// 涵盖反射相纸 Clean 黑点补偿与电影正片白适应；反转片沿用原 `scan.xyz`）。
    pub(super) fn display_xyz(&self, scanned: komo_core::film::reference::Scanned) -> [f64; 3] {
        if self.model.optical().is_some() {
            rgb_to_xyz(&self.model, scanned.rgb)
        } else {
            scanned.xyz
        }
    }
}

/// 读 `films` 目录里 [`PAIRS`]、[`DIRECT_SCAN_PAIRS`]、[`bw::BW_PAIRS`] 与 [`REVERSALS`] 用到的胶片包，建模型。
pub fn load(films: &Path) -> Result<Vec<Pair>> {
    let read = |id: &str| -> Result<FilmStock> {
        let path = films.join(format!("{id}.toml"));
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("读 {}", path.display()))?;
        FilmStock::from_toml(&text).with_context(|| format!("解析 {}", path.display()))
    };
    let mut out = Vec::with_capacity(
        PAIRS.len() + DIRECT_SCAN_PAIRS.len() + bw::BW_PAIRS.len() + REVERSALS.len(),
    );
    for &(negative, paper) in PAIRS {
        let negative = read(negative)?;
        let paper = read(paper)?;
        let model = FilmModel::build(&negative, &paper)
            .map_err(|e| anyhow::anyhow!("建 {} → {} 的模型：{e:?}", negative.id, paper.id))?;
        out.push(Pair {
            negative,
            paper: Some(paper),
            direct_scan: None,
            model,
        });
    }
    for &(negative, profile) in DIRECT_SCAN_PAIRS {
        let negative = read(negative)?;
        let model = FilmModel::build_direct_neg_scan(&negative, profile).map_err(|e| {
            anyhow::anyhow!("建 {} → {} 的直扫模型：{e:?}", negative.id, profile.id())
        })?;
        out.push(Pair {
            negative,
            paper: None,
            direct_scan: Some(profile),
            model,
        });
    }
    for &(negative, paper) in bw::BW_PAIRS {
        let negative = read(negative)?;
        let paper = read(paper)?;
        let model = FilmModel::build(&negative, &paper)
            .map_err(|e| anyhow::anyhow!("建 {} → {} 的模型：{e:?}", negative.id, paper.id))?;
        out.push(Pair {
            negative,
            paper: Some(paper),
            direct_scan: None,
            model,
        });
    }
    for &reversal in REVERSALS {
        let reversal = read(reversal)?;
        let model = FilmModel::build_reversal(&reversal)
            .map_err(|e| anyhow::anyhow!("建反转片 {} 的模型：{e:?}", reversal.id))?;
        out.push(Pair {
            negative: reversal,
            paper: None,
            direct_scan: None,
            model,
        });
    }
    Ok(out)
}

/// 全部检查。`samples` 是 CIE 色样（没有数据时为空，不做颜色的检查）；`mtf`、`grain` 是每款相机胶片要比的
/// 手册 MTF（[`mtf::load`]）、颗粒度（[`grain::load`]）。
pub fn run(
    pairs: &[Pair],
    samples: &[samples::SampleSet],
    mtf: &[mtf::Target],
    grain: &[grain::Target],
) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    for pair in pairs {
        if pair.model.bw().is_some() {
            outcomes.push(bw::gray_lock(pair));
            outcomes.push(bw::gray_scale(pair));
            outcomes.push(bw::sky(pair));
            for set in samples {
                outcomes.extend(bw::filters(pair, set));
            }
            continue;
        }
        if pair.model.is_direct_scan() {
            outcomes.push(reversal_exposure_anchor(pair));
            outcomes.push(reversal_gray_scale(pair));
        } else if pair.model.direct_neg_scan().is_some() {
            outcomes.push(direct_scan_gray_balance(pair));
            outcomes.push(direct_scan_gray_scale(pair));
            outcomes.push(gray_adjustable(pair));
            if pair.direct_scan == Some(DirectScanProfile::Standard)
                && matches!(
                    pair.negative.id.as_str(),
                    "kodak-portra-400" | "kodak-vision3-500t"
                )
            {
                outcomes.push(direct_scan_shadow_grain(pair));
            }
        } else if pair.is_print_film() {
            outcomes.push(print_film_lad(pair));
            outcomes.push(gray_scale(pair));
            outcomes.push(gray_adjustable(pair));
        } else {
            outcomes.push(gray_balance(pair));
            outcomes.push(gray_scale(pair));
            outcomes.push(gray_adjustable(pair));
        }
        outcomes.push(sky::check(pair));
        for set in samples {
            outcomes.extend(samples::check(pair, set));
        }
    }
    for target in mtf {
        if let Some(pair) = pairs.iter().find(|p| p.negative.id == target.negative) {
            outcomes.push(mtf::check(pair, target));
        }
    }
    for target in grain {
        if let Some(pair) = pairs.iter().find(|p| p.negative.id == target.negative) {
            outcomes.push(grain::check(pair, target));
        }
    }
    outcomes.push(grain::cross_brand_granularity(pairs));
    if let Some(cie224) = samples.iter().find(|s| s.id == "cie-224") {
        outcomes.extend(samples::inter_stock_separation(pairs, cie224));
    }
    outcomes
}

/// [`PAIRS`] 里的负片与 [`REVERSALS`] 里的反转片，各一次，按出现的顺序。
pub fn negatives() -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for &(negative, _) in PAIRS {
        if !out.contains(&negative) {
            out.push(negative);
        }
    }
    for &rev in REVERSALS {
        if !out.contains(&rev) {
            out.push(rev);
        }
    }
    for &(negative, _) in bw::BW_PAIRS {
        if !out.contains(&negative) {
            out.push(negative);
        }
    }
    out
}

/// 手册目录：和 `films` 同级的 `datasheets/`（仓库里是 `data/datasheets`）。
pub fn datasheets_beside(films: &Path) -> std::path::PathBuf {
    films.join("../datasheets")
}

/// 负片曝光 `ev` 档时，场景的灰 `gray` 走完 L1–L5；印放偏移 `offsets` 是相纸三层 lgH′ 在表外加的数
/// （自动平衡 b 加上印放曝光、滤色，规格 13.2）。返回 (相纸三层 lgH′, XYZ, 工作空间 RGB)。
fn print_gray(
    pair: &Pair,
    ev: f64,
    gray: f64,
    offsets: [f64; 3],
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let model = &pair.model;
    let opt = model.optical().expect("负片对有光学印放模型");
    let log_h = negative_exposure(model, ev, [gray; 3]);
    let c = develop_uniform_patch(model, log_h);
    let printed = tetrahedral(&opt.print, c);
    let log_h_print = std::array::from_fn(|k| printed[k] + offsets[k]);
    let p = curve_lookup(&opt.paper_curve, log_h_print);
    let scanned = scan(model, p);
    (log_h_print, pair.display_xyz(scanned), scanned.rgb)
}

/// 反转片的曝光锚定（规格第 21.1 节，2026-12-04 修订 D-39；2026-12-03 胶片仿真质量审计第 2 条方案丙）：
/// 0 档 18% 灰走大面积均匀色块的冲洗和透射扫描，在 D65 观看、片基白归一下输出 (0.18, 0.18, 0.18)，即视觉
/// 中性、Rec.2020 亮度 0.18。另外记下（审计第 2 条建议 3）：
///
/// - 三层的锚点和红、蓝层相对绿层的平移（lg H，相当于镜头前一片 CC 滤镜）；
/// - 中灰的 Status A 净密度三层差：D65 视觉中性要的平衡，按胶片包自己的染料算；
/// - 手册字面（三层同一个锚点、亮度 0.18，修订前的做法）的中灰：偏色、Status A 三层差，以及它离 D65 视觉
///   中性差多少（`literal_minus_neutral_*`），以后拿真胶片冲扫的实拍对照时用。
fn reversal_exposure_anchor(pair: &Pair) -> Outcome {
    // 亮度：pack 解到 lg 残差 < 10⁻¹³，锚点写 6 位小数；这里只防回归。
    const MAX_LUMA_DIFF: f64 = 0.0005;
    let model = &pair.model;
    let white = pair.white();
    let products = spectral::products(&STATUS_A);
    let base = pair.negative.dmin.unwrap_or([0.0; spectral::COUNT]);
    let base_density = integral_densities(&products, &base);
    let status_a = |c: [f64; 3]| -> [f64; 3] {
        let d = integral_densities(&products, &spectral_density(&base, &pair.negative.dye, c));
        std::array::from_fn(|k| d[k] - base_density[k])
    };
    let log_h = negative_exposure(model, 0.0, [MIDDLE_GRAY; 3]);
    let c = develop_uniform_patch(model, log_h);
    let scanned = scan(model, c);
    let y_out = luminance(scanned.rgb);
    let mid_lab = lab(scanned.xyz, white);
    let neutral_de = neutral_de00(mid_lab);
    let d_mid = status_a(c);

    // 手册字面：三层同一个锚点，二分到亮度 0.18。大面积灰上 DIR 和前向中性补偿抵消（第 24.2 节），三层同一
    // lg H 时直接查染料量曲线（本模型的补偿表沿错开的中灰建，不适用于这条灰）。
    let anchors = model.log_h_anchors();
    let literal_gray = |x: f64| {
        let log_h: [f64; 3] = std::array::from_fn(|k| log_h[k] - anchors[k] + x);
        let c = curve_lookup(&model.negative_curve, log_h);
        (c, scan(model, c))
    };
    let [mut lo, mut hi] = model.negative_curve.range;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if luminance(literal_gray(mid).1.rgb) < MIDDLE_GRAY {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let literal_anchor = 0.5 * (lo + hi);
    let (c_literal, literal_scanned) = literal_gray(literal_anchor);
    let literal_lab = lab(literal_scanned.xyz, white);
    let d_literal = status_a(c_literal);

    let r_g = d_mid[0] - d_mid[1];
    let b_g = d_mid[2] - d_mid[1];
    let literal_r_g = d_literal[0] - d_literal[1];
    let literal_b_g = d_literal[2] - d_literal[1];
    Outcome {
        check: "reversal_exposure_anchor",
        subject: pair.subject(),
        title: "反转片曝光锚定：0 档 18% 灰在 D65 观看、片基白归一下视觉中性、Rec.2020 亮度 0.18，三层各一个锚点（规格第 21.1 节，修订 D-39）"
            .into(),
        passed: (y_out - MIDDLE_GRAY).abs() <= MAX_LUMA_DIFF
            && neutral_de <= LIMITS.balance_de00,
        limit: format!(
            "|Y_out − 0.18| ≤ {MAX_LUMA_DIFF}，中灰对中性 ΔE00 ≤ {}",
            LIMITS.balance_de00
        ),
        measured: measured(&[
            ("y_out", y_out),
            ("red", scanned.rgb[0]),
            ("green", scanned.rgb[1]),
            ("blue", scanned.rgb[2]),
            ("mid_l", mid_lab[0]),
            ("mid_a", mid_lab[1]),
            ("mid_b", mid_lab[2]),
            ("neutral_de00", neutral_de),
            ("anchor_red", anchors[0]),
            ("anchor_green", anchors[1]),
            ("anchor_blue", anchors[2]),
            ("shift_red", model.layer_shift[0] - model.layer_shift[1]),
            ("shift_blue", model.layer_shift[2] - model.layer_shift[1]),
            ("status_a_r_minus_g", r_g),
            ("status_a_b_minus_g", b_g),
            ("literal_anchor", literal_anchor),
            ("literal_a", literal_lab[1]),
            ("literal_b", literal_lab[2]),
            ("literal_de00", neutral_de00(literal_lab)),
            ("literal_status_a_r_minus_g", literal_r_g),
            ("literal_status_a_b_minus_g", literal_b_g),
            ("literal_minus_neutral_r", literal_r_g - r_g),
            ("literal_minus_neutral_b", literal_b_g - b_g),
        ]),
        notes: vec![
            "status_a_*：中灰的 Status A 净密度三层差，就是 D65 观看下视觉中性要的平衡（按胶片包的染料算，Status A 三通道相等不是视觉中性）。".into(),
            "literal_*：手册字面的中灰（三层同一锚点，修订前的做法）；literal_minus_neutral_* 是它的 Status A 三层差离 D65 视觉中性差多少（正数是这一层密度偏高），留给以后拿真胶片冲扫对照（审计第 2 条建议 3、第九节）。".into(),
        ],
    }
}

/// 反转片灰阶响应检查：沿 −2.5 到 +2.5 档（每 1/4 档）量灰阶明度单调性与偏中性的分布。
///
/// 阈值（2026-12-04，中灰按 D65 视觉中性锚定以后，修订 D-39）：中灰本身严格中性，其余各档的偏色只来自
/// 三层特性曲线的形状差（保留，是各款的个性）。实测 7 款最大中段 3.02（E100VS，+2 档）、暗部 5.91
/// （Astia 100F，−2.25 档）；中段 ≤ 4 管住中性锚定不退回去，暗部 ≤ 8 和负片灰阶同一个限值。修订前
/// 手册字面的中灰本身就偏 3.25–9.34，限值只能是防通道接反的 12。
fn reversal_gray_scale(pair: &Pair) -> Outcome {
    const MAX_REV_GRAY_MID_DE00: f64 = 4.0;
    const MAX_REV_GRAY_SHADOW_DE00: f64 = 8.0;
    let model = &pair.model;
    let white = pair.white();
    let mut prev_l = -1.0f64;
    let mut monotonic = true;
    let mut worst_mid = (0.0f64, 0.0f64, [0.0; 3]);
    let mut worst_shadow = (0.0f64, 0.0f64, [0.0; 3]);
    let mut min_l = f64::INFINITY;
    let mut max_l = f64::NEG_INFINITY;
    let steps = ((2.5 - (-2.5)) / GRAY_STEP).round() as i32;
    for n in 0..=steps {
        let stops = -2.5 + f64::from(n) * GRAY_STEP;
        let log_h = negative_exposure(model, 0.0, [MIDDLE_GRAY * stops.exp2(); 3]);
        let c = develop_uniform_patch(model, log_h);
        let scanned = scan(model, c);
        let xyz = rgb_to_xyz(model, scanned.rgb);
        let p = lab(xyz, white);
        if p[0] + 1e-4 < prev_l {
            monotonic = false;
        }
        prev_l = p[0];
        min_l = min_l.min(p[0]);
        max_l = max_l.max(p[0]);
        let de = neutral_de00(p);
        let slot = if stops < SHADOW_EDGE {
            &mut worst_shadow
        } else {
            &mut worst_mid
        };
        if de > slot.0 {
            *slot = (de, stops, p);
        }
    }
    let passed = monotonic
        && worst_mid.0 <= MAX_REV_GRAY_MID_DE00
        && worst_shadow.0 <= MAX_REV_GRAY_SHADOW_DE00;
    Outcome {
        check: "reversal_gray_scale",
        subject: pair.subject(),
        title:
            "反转片灰阶：场景灰 −2.5 到 +2.5 档明度单调递增，和同明度中性灰的 ΔE00（白点为片基白，中灰按 D65 视觉中性锚定，修订 D-39）"
                .into(),
        passed,
        limit: format!(
            "明度单调递增；{SHADOW_EDGE} 档及以上 ≤ {MAX_REV_GRAY_MID_DE00}，更暗的 ≤ {MAX_REV_GRAY_SHADOW_DE00}"
        ),
        measured: measured(&[
            ("monotonic", if monotonic { 1.0 } else { 0.0 }),
            ("min_lightness", min_l),
            ("max_lightness", max_l),
            ("midtones_max_de00", worst_mid.0),
            ("midtones_worst_stops", worst_mid.1),
            ("midtones_worst_a", worst_mid.2[1]),
            ("midtones_worst_b", worst_mid.2[2]),
            ("shadows_max_de00", worst_shadow.0),
            ("shadows_worst_stops", worst_shadow.1),
            ("shadows_worst_a", worst_shadow.2[1]),
            ("shadows_worst_b", worst_shadow.2[2]),
        ]),
        notes: vec![
            "中灰（0 档）三层锚点按 D65 视觉中性解出，这里是零；离开中灰的偏色来自三层特性曲线的形状差，按手册保留（规格第 21.1 节）。".into(),
        ],
    }
}

/// 和同样明度的中性灰的 ΔE00。
fn neutral_de00(lab: [f64; 3]) -> f64 {
    delta_e00(lab, [lab[0], 0.0, 0.0])
}

/// 取四位小数（−0 写成 0）。
fn round(value: f64) -> f64 {
    (value * 1e4).round() / 1e4 + 0.0
}

fn measured(values: &[(&str, f64)]) -> BTreeMap<String, f64> {
    values
        .iter()
        .map(|&(k, v)| (k.to_string(), round(v)))
        .collect()
}

/// 电影正片（VISION 2383）LAD 定时与 5400 K 氙灯放映厅白适应专项校验（规格第 25.1 节，Phase 3）。
fn print_film_lad(pair: &Pair) -> Outcome {
    const MAX_STATUS_A_ERR: f64 = 0.005;
    const MAX_LAD_NEUTRAL_DE00: f64 = 0.05;
    let model = &pair.model;
    let opt = model.optical().expect("电影正片有光学印放模型");
    let paper = pair.paper.as_ref().expect("电影正片配对含正片包");
    let (log_h_print, xyz, rgb) = print_gray(pair, 0.0, MIDDLE_GRAY, opt.balance);
    let p_mid = curve_lookup(&opt.paper_curve, log_h_print);
    let mins: [f64; 3] = std::array::from_fn(|k| {
        paper.characteristic[k]
            .iter()
            .map(|pt| pt[1])
            .fold(f64::MAX, f64::min)
    });
    let products = spectral::products(&STATUS_A);
    let base = paper.dmin.unwrap_or([0.0; spectral::COUNT]);
    let d_net = integral_densities(&products, &spectral_density(&base, &paper.dye, p_mid));
    let gross: [f64; 3] = std::array::from_fn(|k| d_net[k] + mins[k]);
    let status_a_err = (0..3)
        .map(|k| (gross[k] - PRINT_FILM_LAD_GROSS[k]).abs())
        .fold(0.0f64, f64::max);

    let white = pair.white();
    let mid_lab = lab(xyz, white);
    let neutral_de = neutral_de00(mid_lab);

    let clear_rgb = scan(model, [0.0; 3]).rgb;
    let clear_max = clear_rgb[0].max(clear_rgb[1]).max(clear_rgb[2]);
    let warm_highlights = clear_rgb[0] > clear_rgb[2] + 0.05 && (clear_max - 1.0).abs() < 1e-3;

    let p_lad = print_film_lad_dyes(paper).expect("电影正片 LAD 染料量可解");
    let dark_rgb = scan(model, p_lad.map(|v| v * 2.2)).rgb;
    let cool_shadows = dark_rgb[2] > dark_rgb[0];

    let passed = status_a_err <= MAX_STATUS_A_ERR
        && neutral_de <= MAX_LAD_NEUTRAL_DE00
        && warm_highlights
        && cool_shadows;
    Outcome {
        check: "print_film_lad",
        subject: pair.subject(),
        title: "电影正片 LAD 定时与 5400 K 氙灯白适应：Status A 1.09/1.06/1.03、LAD 中性、暖白高光与青冷暗部（规格第 25.1 节）".into(),
        passed,
        limit: format!(
            "Status A 偏差 ≤ {MAX_STATUS_A_ERR}，LAD 中灰 ΔE00 ≤ {MAX_LAD_NEUTRAL_DE00}，清片基 max=1.0 且 R>B，暗部 B>R"
        ),
        measured: measured(&[
            ("status_a_red", gross[0]),
            ("status_a_green", gross[1]),
            ("status_a_blue", gross[2]),
            ("status_a_max_err", status_a_err),
            ("lad_neutral_de00", neutral_de),
            ("lad_rgb_r", rgb[0]),
            ("lad_rgb_g", rgb[1]),
            ("lad_rgb_b", rgb[2]),
            ("clear_rgb_r", clear_rgb[0]),
            ("clear_rgb_g", clear_rgb[1]),
            ("clear_rgb_b", clear_rgb[2]),
            ("dark_b_over_r", dark_rgb[2] / dark_rgb[0].max(1e-12)),
        ]),
        notes: vec![
            "按 Kodak H-1-2383 官方 gross Status A LAD (1.09, 1.06, 1.03) 定时；5400 K 氙灯透过 LAD 灰片作 Bradford 白适应点，按清片基最大通道标量归一，保留影院暖高光与深青暗部。".into(),
        ],
    }
}

/// 自动平衡：正常曝光点的中灰印成 0.18 灰。
fn gray_balance(pair: &Pair) -> Outcome {
    let opt = pair.model.optical().expect("负片对有光学印放模型");
    let (_, xyz, rgb) = print_gray(pair, 0.0, MIDDLE_GRAY, opt.balance);
    let white = pair.white();
    let print = lab(xyz, white);
    let target = lab(white.map(|v| v * MIDDLE_GRAY), white);
    let de = delta_e00(print, target);
    Outcome {
        check: "gray_balance",
        subject: pair.subject(),
        title: "自动平衡：正常曝光点的中灰印成 0.18 灰（相对相纸白、D65 下中性，规格第 13.3 节）"
            .into(),
        passed: de <= LIMITS.balance_de00,
        limit: format!("ΔE00 ≤ {}", LIMITS.balance_de00),
        measured: measured(&[
            ("de00", de),
            ("red", rgb[0]),
            ("green", rgb[1]),
            ("blue", rgb[2]),
        ]),
        notes: Vec::new(),
    }
}

/// 灰阶的中性和偏色的来源。
fn gray_scale(pair: &Pair) -> Outcome {
    let model = &pair.model;
    let opt = model.optical().expect("负片对有光学印放模型");
    let white = pair.white();
    let (mid_log_h_print, _, _) = print_gray(pair, 0.0, MIDDLE_GRAY, opt.balance);
    let mid_printing = printing_density(pair, 0.0);
    let mut worst_mid = (0.0f64, 0.0f64, [0.0; 3]);
    let mut worst_shadow = (0.0f64, 0.0f64, [0.0; 3]);
    let mut paper_only_at_worst = 0.0;
    let mut imbalance = 0.0f64;
    let steps = ((GRAY_TO - GRAY_FROM) / GRAY_STEP).round() as i32;
    for n in 0..=steps {
        let stops = GRAY_FROM + f64::from(n) * GRAY_STEP;
        let (_, xyz, _) = print_gray(pair, 0.0, MIDDLE_GRAY * stops.exp2(), opt.balance);
        let print = lab(xyz, white);
        let de = neutral_de00(print);
        // 负片一侧：印放密度三层各自的变化偏离三层平均多少（相纸看到的曝光是否“中性”地移动）。
        let printing = printing_density(pair, stops);
        let change: [f64; 3] = std::array::from_fn(|k| printing[k] - mid_printing[k]);
        let mean = change.iter().sum::<f64>() / 3.0;
        imbalance = change
            .iter()
            .fold(imbalance, |m, v| m.max((v - mean).abs()));
        // 相纸一侧：三层按印放密度的平均同样移动时，相纸自己印出来的偏色。
        let equal: [f64; 3] = std::array::from_fn(|k| mid_log_h_print[k] - mean);
        let paper_only = neutral_de00(lab(
            pair.display_xyz(scan(model, curve_lookup(&opt.paper_curve, equal))),
            white,
        ));
        let slot = if stops < SHADOW_EDGE {
            &mut worst_shadow
        } else {
            &mut worst_mid
        };
        if de > slot.0 {
            *slot = (de, stops, print);
            if stops < SHADOW_EDGE {
                paper_only_at_worst = paper_only;
            }
        }
    }
    let passed = if pair.is_print_film() {
        // 电影正片按 LAD (1.09/1.06/1.03) 定时 + 5400 K 氙灯白适应，高光暖白与深暗青冷为正片标志性物理性格，
        // 偏离 LAD 点时天然呈现暖高光/冷暗部色度渐变（实测 ~12–16 ΔE00），这里放宽上限至 18.0 防异常。
        worst_mid.0 <= 18.0 && worst_shadow.0 <= 18.0
    } else {
        worst_mid.0 <= LIMITS.gray_midtones_de00 && worst_shadow.0 <= LIMITS.gray_shadows_de00
    };
    let limit = if pair.is_print_film() {
        format!("{SHADOW_EDGE:+} 档及以上 ≤ 18.0；暗部 ≤ 18.0（含 2383 暖高光/青暗部物理性格）")
    } else {
        format!(
            "{SHADOW_EDGE:+} 档及以上 ≤ {}；更暗的（暗部）≤ {}",
            LIMITS.gray_midtones_de00, LIMITS.gray_shadows_de00
        )
    };
    Outcome {
        check: "gray_scale",
        subject: pair.subject(),
        title: format!(
            "灰阶的中性：场景的灰 {GRAY_FROM:+} 到 {GRAY_TO:+} 档（每 {GRAY_STEP} 档），和同明度中性灰的 ΔE00（白点是相纸白）"
        ),
        passed,
        limit,
        measured: measured(&[
            ("midtones_max_de00", worst_mid.0),
            ("midtones_worst_stops", worst_mid.1),
            ("midtones_worst_a", worst_mid.2[1]),
            ("midtones_worst_b", worst_mid.2[2]),
            ("shadows_max_de00", worst_shadow.0),
            ("shadows_worst_stops", worst_shadow.1),
            ("shadows_worst_lightness", worst_shadow.2[0]),
            ("shadows_worst_a", worst_shadow.2[1]),
            ("shadows_worst_b", worst_shadow.2[2]),
            ("shadows_worst_paper_only_de00", paper_only_at_worst),
            ("negative_printing_density_imbalance_max", imbalance),
        ]),
        notes: vec![
            "paper_only：相纸三层按同样的量移动曝光时自己印出的偏色（相纸特性曲线三条的形状差）；它和 shadows_max_de00 接近，说明暗部的偏色来自相纸。".into(),
            "negative_printing_density_imbalance_max：负片的印放密度三层各自的变化偏离三层平均的最大值（密度）；小说明负片一侧三层平行。".into(),
        ],
    }
}

/// 场景的灰在正常曝光点 `stops` 档处，负片对相纸三层的印放密度 −lgH′⁰（规格 13.1，查印放表）。
fn printing_density(pair: &Pair, stops: f64) -> [f64; 3] {
    let model = &pair.model;
    let opt = model.optical().expect("负片对有光学印放模型");
    let log_h = negative_exposure(model, 0.0, [MIDDLE_GRAY * stops.exp2(); 3]);
    let c = curve_lookup(&model.negative_curve, log_h);
    tetrahedral(&opt.print, c).map(|v| -v)
}

/// 底片直扫自动平衡（规格第 23.3 节）：0 档中灰精确输出 (0.18, 0.18, 0.18)，未曝光片基精确归 0。
fn direct_scan_gray_balance(pair: &Pair) -> Outcome {
    let model = &pair.model;
    let params = FilmParams::default();
    let offsets = print_offsets(model, &params);
    let log_h = negative_exposure(model, 0.0, [MIDDLE_GRAY; 3]);
    let c = develop_uniform_patch(model, log_h);
    let rgb = print_pixel(model, offsets, c);
    let base_rgb = print_pixel(model, offsets, [0.0; 3]);
    let white = pair.white();
    let print = lab(rgb_to_xyz(model, rgb), white);
    let target = lab(white.map(|v| v * MIDDLE_GRAY), white);
    let de = delta_e00(print, target);
    let base_max = base_rgb.iter().copied().fold(0.0f64, |m, v| m.max(v.abs()));
    Outcome {
        check: "gray_balance",
        subject: pair.subject(),
        title: "底片直扫锚点：0 档中灰精确输出 0.18 中性，未曝光片基精确归 0（规格第 23.3 节）"
            .into(),
        passed: de <= LIMITS.balance_de00 && base_max <= 1e-9,
        limit: format!("ΔE00 ≤ {}，片基输出 ≤ 1e-9", LIMITS.balance_de00),
        measured: measured(&[
            ("de00", de),
            ("red", rgb[0]),
            ("green", rgb[1]),
            ("blue", rgb[2]),
            ("base_max", base_max),
        ]),
        notes: Vec::new(),
    }
}

/// 底片直扫灰阶响应（规格第 23.3 节）：−3 到 +3 档（每 1/4 档）中性偏色与黑位 L*(−3 EV)。
fn direct_scan_gray_scale(pair: &Pair) -> Outcome {
    const STANDARD_DARK_L_MAX: f64 = 2.5;
    let model = &pair.model;
    let dns = model.direct_neg_scan().expect("底片直扫模型");
    let params = FilmParams::default();
    let offsets = print_offsets(model, &params);
    let white = pair.white();
    let mut worst_mid = (0.0f64, 0.0f64, [0.0; 3]);
    let mut worst_shadow = (0.0f64, 0.0f64, [0.0; 3]);
    let mut l_minus_3 = 0.0;
    let mut l_plus_3 = 0.0;
    let steps = ((GRAY_TO - GRAY_FROM) / GRAY_STEP).round() as i32;
    for n in 0..=steps {
        let stops = GRAY_FROM + f64::from(n) * GRAY_STEP;
        let log_h = negative_exposure(model, 0.0, [MIDDLE_GRAY * stops.exp2(); 3]);
        let c = develop_uniform_patch(model, log_h);
        let rgb = print_pixel(model, offsets, c);
        let p = lab(rgb_to_xyz(model, rgb), white);
        if n == 0 {
            l_minus_3 = p[0];
        }
        if n == steps {
            l_plus_3 = p[0];
        }
        let de = neutral_de00(p);
        let slot = if stops < SHADOW_EDGE {
            &mut worst_shadow
        } else {
            &mut worst_mid
        };
        if de > slot.0 {
            *slot = (de, stops, p);
        }
    }
    let dark_ok = match dns.profile {
        DirectScanProfile::Standard => l_minus_3 <= STANDARD_DARK_L_MAX,
        DirectScanProfile::Soft => l_minus_3 <= 8.0,
    };
    // 静态负片直扫要求严格中性（≤ 6.0）；VISION3 电影负片手册红层斜率天然低于绿/蓝约 12%（为 2383 拷贝
    // 设计），直扫严禁做分通道反差矫正以保留原片个性，实测 7.08 / 8.53，取 8.0 / 9.0 防回归。
    let (mid_limit, shadow_limit) = if pair.negative.id.contains("vision3") {
        (8.0, 9.0)
    } else {
        (6.0, 6.0)
    };
    let passed = worst_mid.0 <= mid_limit && worst_shadow.0 <= shadow_limit && dark_ok;
    let dark_limit = match dns.profile {
        DirectScanProfile::Standard => format!("L*(−3EV) ≤ {STANDARD_DARK_L_MAX}"),
        DirectScanProfile::Soft => "L*(−3EV) ≤ 8.0".to_string(),
    };
    Outcome {
        check: "gray_scale",
        subject: pair.subject(),
        title: format!(
            "底片直扫灰阶：场景灰 {GRAY_FROM:+} 到 {GRAY_TO:+} 档（每 {GRAY_STEP} 档）中性 ΔE00 与黑位深度（白点 D65）"
        ),
        passed,
        limit: format!(
            "{SHADOW_EDGE:+} 档及以上 ≤ {mid_limit}；暗部 ≤ {shadow_limit}；{dark_limit}"
        ),
        measured: measured(&[
            ("midtones_max_de00", worst_mid.0),
            ("midtones_worst_stops", worst_mid.1),
            ("midtones_worst_a", worst_mid.2[1]),
            ("midtones_worst_b", worst_mid.2[2]),
            ("shadows_max_de00", worst_shadow.0),
            ("shadows_worst_stops", worst_shadow.1),
            ("shadows_worst_lightness", worst_shadow.2[0]),
            ("shadows_worst_a", worst_shadow.2[1]),
            ("shadows_worst_b", worst_shadow.2[2]),
            ("l_star_minus_3ev", l_minus_3),
            ("l_star_plus_3ev", l_plus_3),
        ]),
        notes: vec![
            "不做分通道反差矫正，保留负片红/绿/蓝曲线斜率差带来的真实胶片暗部/高光个性。".into(),
        ],
    }
}

/// P0-5 审计防护（规格第 19.4、23.4 节）：底片直扫下纯黑（c = 0）与 −3 EV 极暗灰块带全量颗粒渲染，
/// 验证低密度平滑包络消除单边截断抬高与蓝紫暗部色偏。
fn direct_scan_shadow_grain(pair: &Pair) -> Outcome {
    const MAX_BIAS_DE00: f64 = 1.0;
    const MAX_ZERO_L: f64 = 1e-6;
    let model = &pair.model;
    let white = pair.white();
    let size = Size::new(256, 64);
    let params = FilmParams {
        grain: 1.0,
        frame: Frame::F135,
        ..FilmParams::pixel_only()
    };
    let offsets = print_offsets(model, &params);

    // 1. 纯黑场景：c = 0 处包络为 0，颗粒全为 0，均输出纯黑。
    let black_c = trace_negative_image(
        model,
        &params,
        size,
        &vec![[0.0; 3]; size.pixels() as usize],
    )
    .c_out;
    let mut black_mean = [0.0; 3];
    for c in &black_c {
        let rgb = print_pixel(model, offsets, *c);
        for k in 0..3 {
            black_mean[k] += rgb[k];
        }
    }
    let n = black_c.len() as f64;
    for v in &mut black_mean {
        *v /= n;
    }
    let black_l = lab(rgb_to_xyz(model, black_mean), white)[0];

    // 2. −3 EV 暗灰块：比较带颗粒均值与无颗粒参考之间的 ΔE00（检验 P0-5 截断偏移）。
    let dark_val = MIDDLE_GRAY * (-3.0f64).exp2();
    let dark_c = trace_negative_image(
        model,
        &params,
        size,
        &vec![[dark_val; 3]; size.pixels() as usize],
    )
    .c_out;
    let mut dark_mean = [0.0; 3];
    for c in &dark_c {
        let rgb = print_pixel(model, offsets, *c);
        for k in 0..3 {
            dark_mean[k] += rgb[k];
        }
    }
    for v in &mut dark_mean {
        *v /= n;
    }
    let nograin_c = curve_lookup(
        &model.negative_curve,
        negative_exposure(model, 0.0, [dark_val; 3]),
    );
    let nograin_rgb = print_pixel(model, offsets, nograin_c);
    let lab_grain = lab(rgb_to_xyz(model, dark_mean), white);
    let lab_ref = lab(rgb_to_xyz(model, nograin_rgb), white);
    let bias_de = delta_e00(lab_grain, lab_ref);
    Outcome {
        check: "direct_scan_shadow_grain",
        subject: pair.subject(),
        title: "底片直扫低密度暗部颗粒无偏置（规格第 19.4 节，2026-11-25 审计 P0-5）".into(),
        passed: black_l <= MAX_ZERO_L && bias_de <= MAX_BIAS_DE00,
        limit: format!("纯黑 L* ≤ {MAX_ZERO_L:e}，−3 EV 含颗粒均值对无颗粒 ΔE00 ≤ {MAX_BIAS_DE00}"),
        measured: measured(&[
            ("black_l_star", black_l),
            ("dark_3ev_bias_de00", bias_de),
            ("dark_3ev_grain_l", lab_grain[0]),
            ("dark_3ev_grain_a", lab_grain[1]),
            ("dark_3ev_grain_b", lab_grain[2]),
            ("dark_3ev_ref_l", lab_ref[0]),
        ]),
        notes: vec![
            "256×64 均匀暗块（135 画幅，全量颗粒），检验低密度 C¹ 包络是否消除 c → 0 截断偏置与暗部蓝紫漂移。".into(),
        ],
    }
}

/// 负片曝光 `ev` 档时，把场景的中灰印回 0.18 中性要的印放曝光（档）和滤色（CC，三个的平均为 0）。
pub fn rebalance(pair: &Pair, ev: f64) -> Option<(f64, [f64; 3])> {
    if let Some(dns) = pair.model.direct_neg_scan() {
        let log_h = negative_exposure(&pair.model, ev, [MIDDLE_GRAY; 3]);
        let c = develop_uniform_patch(&pair.model, log_h);
        let u = tetrahedral(&dns.unmix, c);
        // 规格 23.3：要令 u + offsets = deltas，即 −lg 2 · E_p + F_k/100 = u_mid_k − u_k。
        let delta: [f64; 3] = std::array::from_fn(|k| dns.u_mid[k] - u[k]);
        let mean = delta.iter().sum::<f64>() / 3.0;
        let exposure = -mean / 2f64.log10();
        let filters = delta.map(|d| round(100.0 * (d - mean)));
        return Some((exposure, filters));
    }
    let opt = pair.model.optical()?;
    // 电影正片按 LAD 灰片目标校回（规格第 25.1 节），反射相纸按 0.18 灰校回（第 13.3 节）。
    let aim_rgb: [f64; 3] = if pair.is_print_film() {
        let (_, _, lad_rgb) = print_gray(pair, 0.0, MIDDLE_GRAY, opt.balance);
        lad_rgb
    } else {
        [MIDDLE_GRAY; 3]
    };
    let aim = aim_rgb.map(|v| v.max(1e-12).log10());
    let residual = |offsets: [f64; 3]| -> [f64; 3] {
        let (_, _, rgb) = print_gray(pair, ev, MIDDLE_GRAY, offsets);
        std::array::from_fn(|k| rgb[k].max(1e-12).log10() - aim[k])
    };
    // 初值直接补齐负片印放曝光差，避免高反差正片（如 2383）在 +3 档直接落进趾部平坦区导致雅可比奇异。
    let (mid0, _, _) = print_gray(pair, 0.0, MIDDLE_GRAY, [0.0; 3]);
    let (midev, _, _) = print_gray(pair, ev, MIDDLE_GRAY, [0.0; 3]);
    let mut o: [f64; 3] = std::array::from_fn(|k| opt.balance[k] + (mid0[k] - midev[k]));
    let mut r = residual(o);
    for _ in 0..100 {
        if r.iter().all(|v| v.abs() < 1e-10) {
            let delta: [f64; 3] = std::array::from_fn(|k| o[k] - opt.balance[k]);
            let mean = delta.iter().sum::<f64>() / 3.0;
            let exposure = mean / 2f64.log10();
            let filters = delta.map(|d| round(-100.0 * (d - mean)));
            return Some((exposure, filters));
        }
        let h = 1e-7;
        let mut jacobian = [[0.0; 3]; 3];
        for j in 0..3 {
            let mut d = o;
            d[j] += h;
            let rd = residual(d);
            for k in 0..3 {
                jacobian[k][j] = (rd[k] - r[k]) / h;
            }
        }
        let step = solve3(jacobian, r)?;
        let mut t = 1.0;
        loop {
            let next: [f64; 3] = std::array::from_fn(|j| o[j] - t * step[j]);
            let rn = residual(next);
            if norm(rn) < norm(r) {
                o = next;
                r = rn;
                break;
            }
            t *= 0.5;
            if t < 1e-9 {
                return None;
            }
        }
    }
    None
}

fn norm(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

/// 解 3 × 3 的线性方程（克拉默法则）；奇异时返回 `None`。
pub(crate) fn solve3(m: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    if d.abs() < 1e-300 {
        return None;
    }
    Some(std::array::from_fn(|c| {
        let mut mc = m;
        for k in 0..3 {
            mc[k][c] = b[k];
        }
        det(mc) / d
    }))
}

/// 能调到中性：负片欠曝、过曝时，印放曝光和滤色在界面的范围里。
fn gray_adjustable(pair: &Pair) -> Outcome {
    let mut values = Vec::new();
    let mut passed = true;
    let mut max_exposure = 0.0f64;
    let mut max_filter = 0.0f64;
    let from = LIMITS.adjustable_from as i32;
    let to = LIMITS.adjustable_to as i32;
    for ev in from..=to {
        let ev = f64::from(ev);
        match rebalance(pair, ev) {
            Some((exposure, filters)) => {
                max_exposure = max_exposure.max(exposure.abs());
                for f in filters {
                    max_filter = max_filter.max(f.abs());
                }
                values.push((format!("ev{ev:+}_print_exposure"), exposure));
                for (name, f) in ["cyan", "magenta", "yellow"].iter().zip(filters) {
                    values.push((format!("ev{ev:+}_{name}"), f));
                }
            }
            None => {
                passed = false;
                values.push((format!("ev{ev:+}_unsolved"), 1.0));
            }
        }
    }
    passed &= max_exposure <= UI_PRINT_EXPOSURE && max_filter <= UI_FILTER;
    let mut map: BTreeMap<String, f64> = values.into_iter().map(|(k, v)| (k, round(v))).collect();
    map.insert("max_print_exposure".into(), round(max_exposure));
    map.insert("max_filter".into(), round(max_filter));
    Outcome {
        check: "gray_adjustable",
        subject: pair.subject(),
        title: format!(
            "能调到中性：负片曝光 {:+} 到 {:+} 档，把场景的中灰印回 0.18 中性要的印放曝光（档）和滤色（CC，三个的平均为 0）",
            LIMITS.adjustable_from, LIMITS.adjustable_to
        ),
        passed,
        limit: format!("印放曝光 ≤ ±{UI_PRINT_EXPOSURE} 档，滤色 ≤ ±{UI_FILTER} CC（界面的范围）"),
        measured: map,
        notes: vec![
            "滤色写成三个的平均为 0；暗房里常把其中一个调到 0，差一个公共的数，那部分等于印放曝光（每 30.1 CC 合 1 档）。".into(),
        ],
    }
}

/// 结果写成 TOML。
pub fn render(outcomes: &[Outcome]) -> Result<String> {
    #[derive(Serialize)]
    struct Report<'a> {
        generated_by: String,
        passed: usize,
        failed: usize,
        check: &'a [Outcome],
    }
    let failed = outcomes.iter().filter(|o| !o.passed).count();
    let report = Report {
        generated_by: format!("komo-digitize {}", env!("CARGO_PKG_VERSION")),
        passed: outcomes.len() - failed,
        failed,
        check: outcomes,
    };
    Ok(format!(
        "# 由 `komo-digitize chain-check data/films data/validation` 生成，不要手改。第三层校验（需求第 8 节）：\n\
         # 整条链路的灰阶和颜色；做法和阈值的依据见 crates/komo-digitize/src/chain/mod.rs。\n\n{}",
        toml::to_string(&report)?
    ))
}

/// 命令：跑全部检查，写 `validation/chain.toml`；有不通过的就报错。
pub fn command(films: &Path, validation: &Path) -> Result<()> {
    let pairs = load(films)?;
    let sets = samples::load(&validation.join("cie"))?;
    let datasheets = datasheets_beside(films);
    let mtf = mtf::load(films, &datasheets, &negatives())?;
    let grain = grain::load(films, &datasheets, &negatives())?;
    let outcomes = run(&pairs, &sets, &mtf, &grain);
    let out = validation.join("chain.toml");
    std::fs::write(&out, render(&outcomes)?).with_context(|| format!("写 {}", out.display()))?;
    let mut failed = 0;
    for o in &outcomes {
        if !o.passed {
            failed += 1;
        }
        let values: Vec<String> = o.measured.iter().map(|(k, v)| format!("{k} {v}")).collect();
        println!(
            "{} {} / {}：{}（{}）",
            if o.passed { "通过" } else { "不通过" },
            o.subject,
            o.check,
            values.join("，"),
            o.limit
        );
    }
    println!(
        "{} 对胶片和相纸，{} 组色样，{} 项检查，{failed} 项不通过；结果写在 {}",
        pairs.len(),
        sets.len(),
        outcomes.len(),
        out.display()
    );
    if failed > 0 {
        bail!("第三层校验有 {failed} 项不通过");
    }
    Ok(())
}
