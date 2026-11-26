//! 第三层校验（需求第 8 节）：整条链路的效果。用胶片包（`data/films/`）建引擎的模型
//! （`spektrum_core::film`，参考实现），走 L1–L5 看灰阶和颜色。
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
//! 场景光源（每一对）：曝光表算出的中灰三层偏移对直接光谱积分、校回中性要的滤色，见 [`light`]。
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
pub mod light;
pub mod mtf;
pub mod samples;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use spektrum_core::film::reference::{
    curve_lookup, develop_uniform_patch, luminance, negative_exposure, scan, tetrahedral,
};
use spektrum_core::film::{FilmModel, FilmStock, MIDDLE_GRAY, SceneLight};

use color::{delta_e00, lab};

/// 要查的胶片和印放介质组合（负片编号, 相纸/电影正片编号）。覆盖全部 16 款负片与 6 款印放介质
/// （SIM-02、D-19、D-34、D-36、D-39）：每款负片连同代表印放介质（静态负片配默认相纸 Portra Endura，
/// 电影负片配电影正片 VISION 2383，并保留 M3 第一对 Portra 400 → Endura Premier）；胶片扩容阶段 1
/// 新增的相纸各配代表负片 Portra 400。
pub const PAIRS: &[(&str, &str)] = &[
    ("kodak-portra-400", "kodak-endura-premier"),
    ("kodak-portra-400", "kodak-portra-endura"),
    ("kodak-portra-160", "kodak-portra-endura"),
    ("kodak-portra-800", "kodak-portra-endura"),
    ("kodak-ektar-100", "kodak-portra-endura"),
    ("kodak-gold-200", "kodak-portra-endura"),
    ("kodak-ultramax-400", "kodak-portra-endura"),
    ("fujicolor-pro-160s", "kodak-portra-endura"),
    ("fujicolor-pro-400h", "kodak-portra-endura"),
    ("fujicolor-superia-xtra-400", "kodak-portra-endura"),
    ("kodak-vision3-200t", "kodak-vision-2383"),
    ("kodak-vision3-250d", "kodak-vision-2383"),
    ("kodak-vision3-500t", "kodak-vision-2383"),
    ("kodak-vision3-50d", "kodak-vision-2383"),
    ("fujicolor-pro-160c", "kodak-portra-endura"),
    ("fujicolor-c200", "kodak-portra-endura"),
    ("kodak-pro-image-100", "kodak-portra-endura"),
    ("kodak-portra-400", "kodak-supra-endura"),
    ("kodak-portra-400", "kodak-ultra-endura"),
    ("kodak-portra-400", "fujicolor-ever-beauty-type-ii"),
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
    // 1.0 全部 13 对实测：柯达静态负片配柯达相纸 ≤ 2.96，VISION3 配 2383 亮部暖滚降 ≤ 5.00，
    // 跨厂富士 PRO 400H 配柯达 Portra Endura 亮部 5.63；取 6.0 防回归。
    gray_midtones_de00: 6.0,
    // 13 对暗部实测最大 5.55（PRO 400H → Portra Endura）、5.24（Ektar 100 → Portra Endura）；取 6.0 防回归。
    gray_shadows_de00: 6.0,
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
    pub hue_shift_mean_max: f64,
    /// 色相偏移的单块上限（度）：部分负片红感层峰值偏短（如 PRO 400H 611 nm）对单个深紫窄带色样
    /// 可偏转至 63.1°；取 65° 防通道接反、染料认错（90°–180°）等量级错误。
    pub hue_shift_max: f64,
}

pub const LIMITS_SAMPLES: SampleLimits = SampleLimits {
    reconstruction_layer_mean: 0.17,
    hue_min_chroma: 15.0,
    hue_shift_mean_max: 16.0,
    hue_shift_max: 65.0,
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

/// 一对负片和相纸，或单卷反转片（`paper` 为 `None`），模型建好了。
pub struct Pair {
    pub negative: FilmStock,
    pub paper: Option<FilmStock>,
    pub model: FilmModel,
}

impl Pair {
    pub fn subject(&self) -> String {
        match &self.paper {
            Some(paper) => format!("{} → {}", self.negative.id, paper.id),
            None => self.negative.id.clone(),
        }
    }

    /// 片基白的 XYZ（D65 下，Y = 1）：p = 0 的扫描结果。
    pub fn white(&self) -> [f64; 3] {
        scan(&self.model, [0.0; 3]).xyz
    }
}

/// 读 `films` 目录里 [`PAIRS`]、[`bw::BW_PAIRS`] 与 [`REVERSALS`] 用到的胶片包，建模型。
pub fn load(films: &Path) -> Result<Vec<Pair>> {
    let read = |id: &str| -> Result<FilmStock> {
        let path = films.join(format!("{id}.toml"));
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("读 {}", path.display()))?;
        FilmStock::from_toml(&text).with_context(|| format!("解析 {}", path.display()))
    };
    let mut out = Vec::with_capacity(PAIRS.len() + bw::BW_PAIRS.len() + REVERSALS.len());
    for &(negative, paper) in PAIRS {
        let negative = read(negative)?;
        let paper = read(paper)?;
        let model = FilmModel::build(&negative, &paper)
            .map_err(|e| anyhow::anyhow!("建 {} → {} 的模型：{e:?}", negative.id, paper.id))?;
        out.push(Pair {
            negative,
            paper: Some(paper),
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
            for set in samples {
                outcomes.extend(bw::filters(pair, set));
            }
            outcomes.push(bw::scene_light(pair));
            continue;
        }
        if pair.model.is_direct_scan() {
            outcomes.push(reversal_exposure_anchor(pair));
            outcomes.push(reversal_gray_scale(pair));
        } else {
            outcomes.push(gray_balance(pair));
            outcomes.push(gray_scale(pair));
            outcomes.push(gray_adjustable(pair));
        }
        for set in samples {
            outcomes.extend(samples::check(pair, set));
        }
        outcomes.push(light::check(pair, samples));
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

/// 匹配胶片的光源、负片曝光 `ev` 档时，场景的灰 `gray` 走完 L1–L5；印放偏移 `offsets` 是相纸三层 lgH′ 在表外
/// 加的数（自动平衡 b 加上印放曝光、滤色，规格 13.2）。返回 (相纸三层 lgH′, XYZ, 工作空间 RGB)。
fn print_gray(
    pair: &Pair,
    ev: f64,
    gray: f64,
    offsets: [f64; 3],
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    print_gray_light(pair, SceneLight::Matched, ev, gray, offsets)
}

/// 同 [`print_gray`]，场景光源是 `light`（规格第 4.5 节）。
fn print_gray_light(
    pair: &Pair,
    light: SceneLight,
    ev: f64,
    gray: f64,
    offsets: [f64; 3],
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let model = &pair.model;
    let opt = model.optical().expect("负片对有光学印放模型");
    let log_h = negative_exposure(model, light, ev, [gray; 3]);
    let c = develop_uniform_patch(model, 1.0, log_h);
    let printed = tetrahedral(&opt.print, c);
    let log_h_print = std::array::from_fn(|k| printed[k] + offsets[k]);
    let p = curve_lookup(&opt.paper_curve, log_h_print);
    let scanned = scan(model, p);
    (log_h_print, scanned.xyz, scanned.rgb)
}

/// 反转片单卷曝光锚定检查（规格第 21.1 节，D-39）：0 档 18% 灰输出 Rec.2020 亮度精确锚定 0.18，
/// 并记录原厂白平衡色度（不强制归零）。
fn reversal_exposure_anchor(pair: &Pair) -> Outcome {
    const MAX_LUMA_DIFF: f64 = 0.0005;
    let model = &pair.model;
    let log_h = negative_exposure(model, SceneLight::Matched, 0.0, [MIDDLE_GRAY; 3]);
    let c = develop_uniform_patch(model, 1.0, log_h);
    let scanned = scan(model, c);
    let y_out = luminance(scanned.rgb);
    let white = pair.white();
    let mid_lab = lab(scanned.xyz, white);
    let neutral_de = neutral_de00(mid_lab);
    Outcome {
        check: "reversal_exposure_anchor",
        subject: pair.subject(),
        title: "反转片曝光锚定：0 档 18% 灰输出 Rec.2020 亮度 = 0.18，保留原厂白平衡（规格第 21.1 节，D-39）"
            .into(),
        passed: (y_out - MIDDLE_GRAY).abs() <= MAX_LUMA_DIFF,
        limit: format!("|Y_out − 0.18| ≤ {MAX_LUMA_DIFF}"),
        measured: measured(&[
            ("y_out", y_out),
            ("red", scanned.rgb[0]),
            ("green", scanned.rgb[1]),
            ("blue", scanned.rgb[2]),
            ("mid_l", mid_lab[0]),
            ("mid_a", mid_lab[1]),
            ("mid_b", mid_lab[2]),
            ("native_neutral_de00", neutral_de),
        ]),
        notes: vec![
            "反转片不用三通道自动平衡（D-39），native_neutral_de00 与 mid_a/mid_b 反映胶片自身的原厂中灰白平衡个性。".into(),
        ],
    }
}

/// 反转片灰阶响应检查：沿 −2.5 到 +2.5 档（每 1/4 档）量灰阶明度单调性与原厂灰阶偏色分布。
fn reversal_gray_scale(pair: &Pair) -> Outcome {
    const MAX_REV_GRAY_DE00: f64 = 12.0;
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
        let log_h = negative_exposure(
            model,
            SceneLight::Matched,
            0.0,
            [MIDDLE_GRAY * stops.exp2(); 3],
        );
        let c = develop_uniform_patch(model, 1.0, log_h);
        let scanned = scan(model, c);
        let p = lab(scanned.xyz, white);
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
    let passed =
        monotonic && worst_mid.0 <= MAX_REV_GRAY_DE00 && worst_shadow.0 <= MAX_REV_GRAY_DE00;
    Outcome {
        check: "reversal_gray_scale",
        subject: pair.subject(),
        title:
            "反转片灰阶：场景灰 −2.5 到 +2.5 档明度单调递增，记录原厂灰阶偏色 ΔE00（白点为片基白）"
                .into(),
        passed,
        limit: format!("明度单调递增，各段 ΔE00 ≤ {MAX_REV_GRAY_DE00}（防通道接反或曲线损坏）"),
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
        notes: Vec::new(),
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
            scan(model, curve_lookup(&opt.paper_curve, equal)).xyz,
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
    let passed =
        worst_mid.0 <= LIMITS.gray_midtones_de00 && worst_shadow.0 <= LIMITS.gray_shadows_de00;
    Outcome {
        check: "gray_scale",
        subject: pair.subject(),
        title: format!(
            "灰阶的中性：场景的灰 {GRAY_FROM:+} 到 {GRAY_TO:+} 档（每 {GRAY_STEP} 档），和同明度中性灰的 ΔE00（白点是相纸白）"
        ),
        passed,
        limit: format!(
            "{SHADOW_EDGE:+} 档及以上 ≤ {}；更暗的（暗部）≤ {}",
            LIMITS.gray_midtones_de00, LIMITS.gray_shadows_de00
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
    let log_h = negative_exposure(
        model,
        SceneLight::Matched,
        0.0,
        [MIDDLE_GRAY * stops.exp2(); 3],
    );
    let c = curve_lookup(&model.negative_curve, log_h);
    tetrahedral(&opt.print, c).map(|v| -v)
}

/// 负片曝光 `ev` 档时，把场景的中灰印回 0.18 中性要的印放曝光（档）和滤色（CC，三个的平均为 0）。
pub fn rebalance(pair: &Pair, ev: f64) -> Option<(f64, [f64; 3])> {
    rebalance_light(pair, SceneLight::Matched, ev)
}

/// 同 [`rebalance`]，场景光源是 `light`。
pub fn rebalance_light(pair: &Pair, light: SceneLight, ev: f64) -> Option<(f64, [f64; 3])> {
    let opt = pair.model.optical()?;
    let aim = MIDDLE_GRAY.log10();
    let residual = |offsets: [f64; 3]| -> [f64; 3] {
        let (_, _, rgb) = print_gray_light(pair, light, ev, MIDDLE_GRAY, offsets);
        rgb.map(|v| v.max(1e-12).log10() - aim)
    };
    // 初值直接补齐负片印放曝光差，避免高反差正片（如 2383）在 +3 档直接落进趾部平坦区导致雅可比奇异。
    let (mid0, _, _) = print_gray(pair, 0.0, MIDDLE_GRAY, [0.0; 3]);
    let (midev, _, _) = print_gray_light(pair, light, ev, MIDDLE_GRAY, [0.0; 3]);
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
        generated_by: format!("spektrum-digitize {}", env!("CARGO_PKG_VERSION")),
        passed: outcomes.len() - failed,
        failed,
        check: outcomes,
    };
    Ok(format!(
        "# 由 `spektrum-digitize chain-check data/films data/validation` 生成，不要手改。第三层校验（需求第 8 节）：\n\
         # 整条链路的灰阶和颜色；做法和阈值的依据见 crates/spektrum-digitize/src/chain/mod.rs。\n\n{}",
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
