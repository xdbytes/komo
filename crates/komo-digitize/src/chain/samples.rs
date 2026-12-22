//! 第三层校验的颜色部分：CIE 公开的色样光谱（`data/validation/cie/`）走整条链（需求第 8 节
//! “用公开的色卡光谱数据走整条链路看颜色”）。
//!
//! 每组色样、每对胶片和相纸做两项：
//!
//! - **光谱重建**（D-54）：照片只给 RGB，L1 用张力样条重建光谱（规格第 4.1 节）；色样有真的光谱。
//!   同一块色样，一路按它在照片里的 RGB（[`working_rgb`]）走引擎，一路直接用真光谱算负片三层的曝光
//!   （规格第 4.4 节的定义，不经重建），后面 L2–L5 相同。比负片三层的 lg H（重建作用的地方）和两张
//!   印片的 ΔE00。差的就是“只知道 RGB”造成的同色异谱：胶片红层看得到 650–700 nm，人眼几乎看不到，
//!   RGB 里没有这一段的信息（规格第 4.3 节，现在接受）。检查只防它比第一轮接受的量级大。
//! - **印出来的颜色**：引擎（RGB 一路）印出来的颜色和色样本身（D65 下，白点是完美白）比：色相偏了
//!   多少、彩度变了多少。胶片和相纸本来就会改颜色，这一项不是对错，只抓量级上的错（例如通道接反、
//!   染料认错会让色相转半圈），并把数记下来。
//!
//! 数据（CIE 数据集，CC BY-SA 4.0，照 D-25 署名使用）：
//!
//! - `CIE_srf_cri.csv`：CIE 13.3:1995 显色指数的 14 块测试色样，DOI 10.25039/CIE.DS.wuiuu9cz。
//! - `CIE_srf_cfi_1nm.csv`：CIE 224:2017 颜色保真指数的 99 块色样（皮肤、植物、织物、颜料等真实
//!   材料），DOI 10.25039/CIE.DS.8svs5rqd。
//!
//! 文件不在时不做这两项（返回空）。

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use komo_core::film::bw::BwFilter;
use komo_core::film::reference::{
    FilmParams, curve_lookup, develop_uniform_patch_with_donor, negative_exposure_with_donor,
    print_exposure, print_offsets, print_pixel, scan,
};
use komo_core::film::spectral::{self, COUNT, LAMBDA_MIN, STEP, Spectrum};
use komo_core::film::{DirectScanProfile, FilmModel, MIDDLE_GRAY, PrintOutput};

use super::color::{chroma, delta_e00, hue, hue_difference, lab};
use super::{LIMITS_SAMPLES as LIMITS, Outcome, Pair, measured, rgb_to_xyz};

/// 一组色样。
pub struct SampleSet {
    /// 简称，例如 `cie-13.3`。
    pub id: &'static str,
    pub title: &'static str,
    /// 每块的光谱反射率（辐亮度因数），在模型的网格上（380–780 nm，每 5 nm）。
    pub samples: Vec<Spectrum>,
}

/// 文件名、简称、说明。
const FILES: &[(&str, &str, &str)] = &[
    (
        "CIE_srf_cri.csv",
        "cie-13.3",
        "CIE 13.3:1995 的 14 块测试色样",
    ),
    (
        "CIE_srf_cfi_1nm.csv",
        "cie-224",
        "CIE 224:2017 的 99 块色样",
    ),
];

/// 读 `dir` 里的色样；一个文件也没有时返回空。
pub fn load(dir: &Path) -> Result<Vec<SampleSet>> {
    let mut sets = Vec::new();
    for &(file, id, title) in FILES {
        let path = dir.join(file);
        if !path.is_file() {
            continue;
        }
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("读 {}", path.display()))?;
        let samples = parse(&text).with_context(|| format!("解析 {}", path.display()))?;
        sets.push(SampleSet { id, title, samples });
    }
    Ok(sets)
}

/// CIE 数据集的 CSV：每行“波长, 第 1 块, 第 2 块, …”，没有表头（有表头也跳过）。取网格上的波长；
/// 网格上缺的波长报错。
pub fn parse(text: &str) -> Result<Vec<Spectrum>> {
    let mut rows: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
    let mut columns = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let Ok(lambda) = fields[0].parse::<f64>() else {
            continue; // 表头
        };
        let values = fields[1..]
            .iter()
            .map(|v| v.parse::<f64>())
            .collect::<Result<Vec<_>, _>>()
            .with_context(|| format!("{lambda} nm 那一行"))?;
        match columns {
            None => columns = Some(values.len()),
            Some(n) if n != values.len() => {
                bail!("{lambda} nm 那一行有 {} 列，应是 {n}", values.len())
            }
            Some(_) => {}
        }
        if lambda.fract() == 0.0 {
            rows.insert(lambda as u32, values);
        }
    }
    let n = columns.context("没有数据")?;
    let grid: Vec<&Vec<f64>> = (0..COUNT)
        .map(|i| {
            let lambda = LAMBDA_MIN + STEP * i as u32;
            rows.get(&lambda).with_context(|| format!("缺 {lambda} nm"))
        })
        .collect::<Result<_>>()?;
    Ok((0..n)
        .map(|s| std::array::from_fn(|i| grid[i][s]))
        .collect())
}

/// 色样在光源 `light` 下的 XYZ（完美白的 Y = 1）。
fn xyz_under(light: &Spectrum, reflectance: &Spectrum) -> [f64; 3] {
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| light[i] * cmf[i][1]).sum();
    std::array::from_fn(|k| {
        (0..COUNT)
            .map(|i| reflectance[i] * light[i] * cmf[i][k])
            .sum::<f64>()
            / norm
    })
}

/// 色样在 D65 下的 XYZ（完美白的 Y = 1）。
pub(super) fn xyz_d65(reflectance: &Spectrum) -> [f64; 3] {
    xyz_under(&spectral::d65(), reflectance)
}

/// 色样在照片里的工作空间 RGB，照真照片的来路算（规格第 18 节，D-54）：在胶片的标定光源下拍，按拍摄白平衡
/// 用 Bradford 换到 D65（输入转换规格第 4.2 节），转成线性 Rec.2020，完美白是 (1, 1, 1)。
pub(super) fn working_rgb(pair: &Pair, reflectance: &Spectrum) -> [f64; 3] {
    use komo_core::input_transform::reference::{
        D65, REC2020_PRIMARIES, bradford, mat_inv, mat_vec, rgb_to_xyz,
    };
    let exposure = pair.negative.exposure.as_ref();
    let light = exposure
        .expect("相机胶片都有 [exposure]")
        .illuminant
        .spectrum();
    let white_d65 = xyz_d65(&[1.0; COUNT]);
    let adapt = bradford(xyz_under(&light, &[1.0; COUNT]), white_d65);
    let to_rgb = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
    let white = mat_vec(&to_rgb, white_d65);
    let rgb = mat_vec(&to_rgb, mat_vec(&adapt, xyz_under(&light, reflectance)));
    std::array::from_fn(|k| rgb[k] / white[k])
}

/// 不经重建：真光谱在胶片的标定光源下的三层 lg H（规格第 4.4 节的定义）和走完 L2–L5 的 XYZ
/// （若胶片含第 4 青感捐助层，同步以真光谱积分计算第 4 层曝光）。
pub(super) fn print_from_spectrum(
    pair: &Pair,
    reflectance: &Spectrum,
    params: &FilmParams,
) -> ([f64; 3], [f64; 3]) {
    let exposure = pair
        .negative
        .exposure
        .as_ref()
        .expect("负片的胶片包都有 [exposure]");
    let light = exposure.illuminant.spectrum();
    // 第 21.1 节：反转片三层各一个锚点（第 4 青感层只有负片，用公共的 lgH_ref）。
    let offsets = exposure
        .anchors()
        .map(|anchor| anchor - MIDDLE_GRAY.log10());
    let layer_log_h = |sens: &Spectrum, offset: f64| -> f64 {
        let s: Vec<f64> = (0..COUNT).map(|i| light[i] * 10f64.powf(sens[i])).collect();
        let num: f64 = (0..COUNT).map(|i| reflectance[i] * s[i]).sum();
        let den: f64 = s.iter().sum();
        (params.exposure.exp2() * num / den).max(1e-10).log10() + offset
    };
    let log_h: [f64; 3] =
        std::array::from_fn(|k| layer_log_h(&pair.negative.sensitivity[k], offsets[k]));
    let log_h_cl = pair
        .negative
        .donor_sensitivity
        .as_ref()
        .map(|sens| layer_log_h(sens, exposure.log_h_ref - MIDDLE_GRAY.log10()));
    let model = &pair.model;
    let c = develop_uniform_patch_with_donor(model, log_h, log_h_cl);
    let xyz = match &model.output {
        PrintOutput::Optical(opt) => {
            let log_h_print = print_exposure(model, print_offsets(model, params), c);
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            pair.display_xyz(scan(model, p))
        }
        PrintOutput::DirectScan => rgb_to_xyz(model, scan(model, c).rgb),
        PrintOutput::DirectNegScan(_) => {
            rgb_to_xyz(model, print_pixel(model, print_offsets(model, params), c))
        }
        PrintOutput::Bw(_) => bw_xyz(model, params, c),
    };
    (log_h, xyz)
}

/// 均匀色块按 RGB 走整条链（含 DIR 层间抑制矩阵与可选第 4 青感捐助层，不含随机颗粒）。
pub(super) fn print_from_rgb(
    pair: &Pair,
    rgb: [f64; 3],
    params: &FilmParams,
) -> ([f64; 3], [f64; 3]) {
    let model = &pair.model;
    let lh4 = negative_exposure_with_donor(model, params.exposure, BwFilter::None, rgb);
    let log_h = [lh4[0], lh4[1], lh4[2]];
    let log_h_cl = model.has_donor.then_some(lh4[3]);
    let c = develop_uniform_patch_with_donor(model, log_h, log_h_cl);
    let xyz = match &model.output {
        PrintOutput::Optical(opt) => {
            let log_h_print = print_exposure(model, print_offsets(model, params), c);
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            pair.display_xyz(scan(model, p))
        }
        PrintOutput::DirectScan => rgb_to_xyz(model, scan(model, c).rgb),
        PrintOutput::DirectNegScan(_) => {
            rgb_to_xyz(model, print_pixel(model, print_offsets(model, params), c))
        }
        PrintOutput::Bw(_) => bw_xyz(model, params, c),
    };
    (log_h, xyz)
}

/// 黑白（胶片模型规格第 22.7 节）：中性反射 ρ 的 XYZ（D65 白的 Y = 1 乘 ρ）。
fn bw_xyz(model: &komo_core::film::FilmModel, params: &FilmParams, c: [f64; 3]) -> [f64; 3] {
    let rho =
        komo_core::film::reference::bw_print(model, print_offsets(model, params), c[0]).reflectance;
    let to_xyz = komo_core::input_transform::reference::mat_inv(&model.xyz_to_rgb);
    komo_core::input_transform::reference::mat_vec(&to_xyz, [rho; 3])
}

/// 一组数的平均、95% 分位、最大和最大的那一块（从 1 数）。
fn stats(values: &[f64]) -> (f64, f64, f64, usize) {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let p95 = sorted[((sorted.len() as f64 * 0.95).ceil() as usize).saturating_sub(1)];
    let (worst, max) =
        values.iter().enumerate().fold(
            (0, f64::MIN),
            |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc },
        );
    (mean, p95, max, worst + 1)
}

/// 一对胶片和相纸、一组色样的两项检查。
pub fn check(pair: &Pair, set: &SampleSet) -> Vec<Outcome> {
    let params = FilmParams::default();
    let white = pair.white();
    let perfect_white = xyz_d65(&[1.0; COUNT]);
    let mut reconstruction = Vec::new();
    let mut layer_errors: [Vec<f64>; 3] = Default::default();
    let mut rendering = Vec::new();
    let mut hue_shifts = Vec::new();
    let mut chroma_ratios = Vec::new();
    for reflectance in &set.samples {
        let rgb = working_rgb(pair, reflectance);
        let (rgb_log_h, rgb_xyz) = print_from_rgb(pair, rgb, &params);
        let via_rgb = lab(rgb_xyz, white);
        let (log_h, xyz) = print_from_spectrum(pair, reflectance, &params);
        let via_spectrum = lab(xyz, white);
        reconstruction.push(delta_e00(via_rgb, via_spectrum));
        for k in 0..3 {
            layer_errors[k].push((rgb_log_h[k] - log_h[k]).abs());
        }
        let scene = lab(xyz_d65(reflectance), perfect_white);
        rendering.push(delta_e00(via_rgb, scene));
        if chroma(scene) >= LIMITS.hue_min_chroma {
            hue_shifts.push(hue_difference(hue(scene), hue(via_rgb)).abs());
            chroma_ratios.push(chroma(via_rgb) / chroma(scene));
        }
    }
    let (r_mean, r_p95, r_max, r_worst) = stats(&reconstruction);
    let layers = layer_errors.each_ref().map(|e| stats(e));
    let worst_layer_mean = layers.iter().map(|l| l.0).fold(0.0, f64::max);
    let (d_mean, d_p95, d_max, d_worst) = stats(&rendering);
    let (h_mean, _, h_max, _) = stats(&hue_shifts);
    let mut ratios = chroma_ratios.clone();
    ratios.sort_by(f64::total_cmp);
    let ratio_median = ratios[ratios.len() / 2];
    vec![
        Outcome {
            check: "samples_reconstruction",
            subject: pair.subject(),
            title: format!(
                "光谱重建（D-54）：{}，按 RGB 重建光谱和直接用真光谱，负片三层的 |Δ lg H| 和印出来的 ΔE00（白点是相纸白）",
                set.title
            ),
            passed: worst_layer_mean <= LIMITS.reconstruction_layer_mean,
            limit: format!(
                "每层 |Δ lg H| 的平均 ≤ {}（ΔE00 只记录）",
                LIMITS.reconstruction_layer_mean
            ),
            measured: measured(&[
                ("red_mean_log_h", layers[0].0),
                ("red_max_log_h", layers[0].2),
                ("green_mean_log_h", layers[1].0),
                ("green_max_log_h", layers[1].2),
                ("blue_mean_log_h", layers[2].0),
                ("blue_max_log_h", layers[2].2),
                ("mean_de00", r_mean),
                ("p95_de00", r_p95),
                ("max_de00", r_max),
                ("worst_sample", r_worst as f64),
            ]),
            notes: vec![format!(
                "色样组 {}，{} 块。差主要在红层：蓝、紫、绿的真光谱在 650–700 nm 往往又升起来，重建出的光谱没有，胶片红层的曝光少算（规格第 4.3 节）",
                set.id,
                set.samples.len()
            )],
        },
        Outcome {
            check: "samples_rendering",
            subject: pair.subject(),
            title: format!(
                "印出来的颜色：{}，印片（引擎按 RGB 走）和色样本身（D65，白点是完美白）比",
                set.title
            ),
            passed: h_mean <= LIMITS.hue_shift_mean_max && h_max <= LIMITS.hue_shift_max,
            limit: format!(
                "彩度 ≥ {} 的色样，平均色相偏移 ≤ {}°、最大 ≤ {}°（抓量级上的错）",
                LIMITS.hue_min_chroma, LIMITS.hue_shift_mean_max, LIMITS.hue_shift_max
            ),
            measured: measured(&[
                ("mean_de00", d_mean),
                ("p95_de00", d_p95),
                ("max_de00", d_max),
                ("worst_sample", d_worst as f64),
                ("hue_shift_mean_deg", h_mean),
                ("hue_shift_max_deg", h_max),
                ("chroma_ratio_median", ratio_median),
            ]),
            notes: vec![format!(
                "色样组 {}，{} 块；色相、彩度只算彩度 ≥ {} 的 {} 块",
                set.id,
                set.samples.len(),
                LIMITS.hue_min_chroma,
                hue_shifts.len()
            )],
        },
    ]
}

/// Phase 2 胶片辨识度校验：7 款主流静物彩色负片在同款相纸（Endura Premier）与底片直扫（标准）上的卷间
/// 平均 ΔE00（修订 D-31、D-35 与富士第 4 青感层验收门禁）。饱和四色按 RGB 走，≥ 3.2。CIE 224 高彩度色样
/// 2026-12-03 起（项目所有者定）和真光谱比：直接用真光谱走同一条链的卷间平均 ≥ 3.1（胶片数据本身分得开，
/// 和光谱重建无关），按 RGB 走的不低于它的 85%（引擎重建光谱以后保住多少）。原来只要求按 RGB 走的 ≥ 3.2：
/// 按 RGB 走比真光谱夸大约 40%（Endura Premier 4.70 对 3.26），重建误差在各卷感光度的两端被放大，看不出胶片
/// 数据本身分不分得开。这条门禁和光谱重建的统计校正（D-45）一起定下，2026-12-05 D-45 撤回后照旧保留。
/// （2026-12-04 因 Gold 200 蓝层修平曾临时降到 3.1，2026-12-05 撤回修平后恢复 3.2。）
/// 真光谱门限 3.1 是回归护栏，没有感知依据：按 2026-12-05 DIR 改为线性释放（撤回 Hill 非线性释放，D-35）后的
/// 实测定，Endura Premier 实测 3.187、底片直扫 3.487（之前 3.257、3.575）。
pub fn inter_stock_separation(pairs: &[Pair], cie224: &SampleSet) -> Vec<Outcome> {
    const SEVEN_STILLS: [&str; 7] = [
        "kodak-portra-400",
        "kodak-portra-160",
        "kodak-ektar-100",
        "kodak-gold-200",
        "kodak-ultramax-400",
        "fujicolor-pro-400h",
        "fujicolor-superia-xtra-400",
    ];
    const SATURATED_QUAD: [[f64; 3]; 4] = [
        [0.42, 0.04, 0.03], // 饱和红
        [0.05, 0.35, 0.06], // 饱和绿
        [0.04, 0.08, 0.42], // 饱和蓝
        [0.50, 0.44, 0.04], // 饱和黄
    ];
    const MIN_CHROMA: f64 = 35.0;
    const MIN_MEAN_DE00: f64 = 3.2;
    /// CIE 224 真光谱卷间平均的门限：回归护栏，按 2026-12-05 线性释放后的实测定，实测 3.187。
    const MIN_TRUE_MEAN_DE00: f64 = 3.1;
    /// 按 RGB 走的卷间平均至少是真光谱的多少（光谱重建不做统计校正，实测 1.45、1.36；D-45 期间 0.94、0.97）。
    const MIN_RGB_TO_SPECTRUM: f64 = 0.85;

    let perfect_white = xyz_d65(&[1.0; COUNT]);
    let high_chroma: Vec<&Spectrum> = cie224
        .samples
        .iter()
        .filter(|s| chroma(lab(xyz_d65(s), perfect_white)) >= MIN_CHROMA)
        .collect();
    let params = FilmParams::default();

    let eval_group = |subject: &str, group: &[Pair]| -> Outcome {
        let mut pair_quad = Vec::new();
        let mut pair_cie = Vec::new();
        let quad_labs: Vec<Vec<[f64; 3]>> = group
            .iter()
            .map(|p| {
                let w = p.white();
                SATURATED_QUAD
                    .iter()
                    .map(|&rgb| lab(print_from_rgb(p, rgb, &params).1, w))
                    .collect()
            })
            .collect();
        let cie_labs: Vec<Vec<[f64; 3]>> = group
            .iter()
            .map(|p| {
                let w = p.white();
                high_chroma
                    .iter()
                    .map(|s| {
                        let rgb = working_rgb(p, s);
                        lab(print_from_rgb(p, rgb, &params).1, w)
                    })
                    .collect()
            })
            .collect();
        let true_labs: Vec<Vec<[f64; 3]>> = group
            .iter()
            .map(|p| {
                let w = p.white();
                high_chroma
                    .iter()
                    .map(|s| lab(print_from_spectrum(p, s, &params).1, w))
                    .collect()
            })
            .collect();
        let mut pair_true = Vec::new();
        let mut min_pair_de = f64::INFINITY;
        let mut max_pair_de = 0.0f64;
        let pair_mean = |labs: &[Vec<[f64; 3]>], a: usize, b: usize| {
            (0..high_chroma.len())
                .map(|i| delta_e00(labs[a][i], labs[b][i]))
                .sum::<f64>()
                / high_chroma.len() as f64
        };
        for a in 0..group.len() {
            for b in (a + 1)..group.len() {
                let q_mean = (0..SATURATED_QUAD.len())
                    .map(|i| delta_e00(quad_labs[a][i], quad_labs[b][i]))
                    .sum::<f64>()
                    / SATURATED_QUAD.len() as f64;
                let c_mean = pair_mean(&cie_labs, a, b);
                pair_quad.push(q_mean);
                pair_cie.push(c_mean);
                pair_true.push(pair_mean(&true_labs, a, b));
                min_pair_de = min_pair_de.min(c_mean);
                max_pair_de = max_pair_de.max(c_mean);
            }
        }
        let quad_mean = pair_quad.iter().sum::<f64>() / pair_quad.len() as f64;
        let cie_mean = pair_cie.iter().sum::<f64>() / pair_cie.len() as f64;
        let true_mean = pair_true.iter().sum::<f64>() / pair_true.len() as f64;
        let rgb_to_true = cie_mean / true_mean;
        Outcome {
            check: "inter_stock_separation",
            subject: subject.to_string(),
            title: "7 款静物负片饱和色卷间辨识度：饱和四色与 CIE 224 高彩度色样（C*≥35）卷间平均 ΔE00（Phase 2 门禁；CIE 224 和真光谱比）"
                .into(),
            passed: quad_mean >= MIN_MEAN_DE00
                && true_mean >= MIN_TRUE_MEAN_DE00
                && rgb_to_true >= MIN_RGB_TO_SPECTRUM,
            limit: format!(
                "饱和四色卷间平均 ΔE00 ≥ {MIN_MEAN_DE00}；CIE 224 真光谱的卷间平均 ≥ {MIN_TRUE_MEAN_DE00}，按 RGB 走的 ≥ 真光谱的 {MIN_RGB_TO_SPECTRUM}"
            ),
            measured: measured(&[
                ("saturated_quad_mean_de00", quad_mean),
                ("cie224_high_chroma_mean_de00", cie_mean),
                ("cie224_high_chroma_true_mean_de00", true_mean),
                ("cie224_rgb_to_true", rgb_to_true),
                ("cie224_min_pair_de00", min_pair_de),
                ("cie224_max_pair_de00", max_pair_de),
                ("high_chroma_sample_count", high_chroma.len() as f64),
            ]),
            notes: vec![
                "7 款静物负片：Portra 400、Portra 160、Ektar 100、Gold 200、UltraMax 400、Pro 400H、Superia X-TRA 400（21 组两两卷间配对）。".into(),
            ],
        }
    };

    let mut out = Vec::new();
    // 1. 同款物理相纸 Endura Premier 下的 7 款静物负片辨识度（优先复用 pairs 里已建好的模型，仅对未配对者建表）。
    if let Some(endura) = pairs.iter().find_map(|p| {
        p.paper
            .as_ref()
            .filter(|paper| paper.id == "kodak-endura-premier")
    }) {
        let mut group = Vec::new();
        for id in SEVEN_STILLS {
            if let Some(existing) = pairs.iter().find(|p| {
                p.negative.id == id
                    && p.paper
                        .as_ref()
                        .is_some_and(|paper| paper.id == "kodak-endura-premier")
            }) {
                group.push(Pair {
                    negative: existing.negative.clone(),
                    paper: existing.paper.clone(),
                    direct_scan: None,
                    model: existing.model.clone(),
                });
            } else if let Some(neg) = pairs
                .iter()
                .find(|p| p.negative.id == id)
                .map(|p| p.negative.clone())
                && let Ok(model) = FilmModel::build(&neg, endura)
            {
                group.push(Pair {
                    negative: neg,
                    paper: Some(endura.clone()),
                    direct_scan: None,
                    model,
                });
            }
        }
        if group.len() == SEVEN_STILLS.len() {
            out.push(eval_group(
                "7-still-negatives → kodak-endura-premier",
                &group,
            ));
        }
    }
    // 2. 底片直扫（标准）下的 7 款静物负片辨识度。
    let mut scan_group = Vec::new();
    for id in SEVEN_STILLS {
        if let Some(p) = pairs
            .iter()
            .find(|p| p.negative.id == id && p.direct_scan == Some(DirectScanProfile::Standard))
        {
            scan_group.push(Pair {
                negative: p.negative.clone(),
                paper: None,
                direct_scan: Some(DirectScanProfile::Standard),
                model: p.model.clone(),
            });
        }
    }
    if scan_group.len() == SEVEN_STILLS.len() {
        out.push(eval_group(
            "7-still-negatives → direct-scan-standard",
            &scan_group,
        ));
    }
    out
}
