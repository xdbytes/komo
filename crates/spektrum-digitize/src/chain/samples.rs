//! 第三层校验的颜色部分：CIE 公开的色样光谱（`data/validation/cie/`）走整条链（需求第 8 节
//! “用公开的色卡光谱数据走整条链路看颜色”）。
//!
//! 每组色样、每对胶片和相纸做两项：
//!
//! - **光谱重建**（D-23）：照片只给 RGB，L1 按 Jakob & Hanika 2019 重建光谱；色样有真的光谱。
//!   同一块色样，一路按它在 D65 下的 RGB 走引擎（和照片一样），一路直接用真光谱算负片三层的曝光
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

use spektrum_core::film::reference::{
    FilmParams, curve_lookup, develop_uniform_patch, negative_exposure, print_exposure,
    print_offsets, print_pixel, reversal_shoulder, scan,
};
use spektrum_core::film::spectral::{self, COUNT, LAMBDA_MIN, STEP, Spectrum};
use spektrum_core::film::{MIDDLE_GRAY, PrintOutput};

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

/// 色样在 D65 下的 XYZ（完美白的 Y = 1）。
fn xyz_d65(reflectance: &Spectrum) -> [f64; 3] {
    let d65 = spectral::d65();
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
    std::array::from_fn(|k| {
        (0..COUNT)
            .map(|i| reflectance[i] * d65[i] * cmf[i][k])
            .sum::<f64>()
            / norm
    })
}

/// 色样在 D65 下的工作空间 RGB：XYZ → 线性 Rec.2020，按完美白归一（和 L5 的做法一样，规格第 15 节）。
pub(super) fn working_rgb(pair: &Pair, reflectance: &Spectrum) -> [f64; 3] {
    let m = &pair.model.xyz_to_rgb;
    let to_rgb = |xyz: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|k| (0..3).map(|j| m[k][j] * xyz[j]).sum())
    };
    let white = to_rgb(xyz_d65(&[1.0; COUNT]));
    let rgb = to_rgb(xyz_d65(reflectance));
    std::array::from_fn(|k| rgb[k] / white[k])
}

/// 不经重建：真光谱在胶片的标定光源下的三层 lg H（规格第 4.4 节的定义）和走完 L2–L5 的 XYZ。
fn print_from_spectrum(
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
    let offset = exposure.log_h_ref - MIDDLE_GRAY.log10();
    let log_h: [f64; 3] = std::array::from_fn(|k| {
        let s: Vec<f64> = (0..COUNT)
            .map(|i| light[i] * 10f64.powf(pair.negative.sensitivity[k][i]))
            .collect();
        let num: f64 = (0..COUNT).map(|i| reflectance[i] * s[i]).sum();
        let den: f64 = s.iter().sum();
        (params.exposure.exp2() * num / den).max(1e-10).log10() + offset
    });
    let model = &pair.model;
    let c = develop_uniform_patch(model, params.dir, log_h);
    let xyz = match &model.output {
        PrintOutput::Optical(opt) => {
            let log_h_print = print_exposure(model, print_offsets(model, params), c);
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            scan(model, p).xyz
        }
        PrintOutput::DirectScan => rgb_to_xyz(model, reversal_shoulder(scan(model, c).rgb)),
        PrintOutput::DirectNegScan(_) => {
            rgb_to_xyz(model, print_pixel(model, print_offsets(model, params), c))
        }
        PrintOutput::Bw(_) => bw_xyz(model, params, c),
    };
    (log_h, xyz)
}

/// 均匀色块按 RGB 走整条链（含 DIR 层间抑制矩阵，不含随机颗粒）。
fn print_from_rgb(pair: &Pair, rgb: [f64; 3], params: &FilmParams) -> ([f64; 3], [f64; 3]) {
    let model = &pair.model;
    let log_h = negative_exposure(model, params.light, params.exposure, rgb);
    let c = develop_uniform_patch(model, params.dir, log_h);
    let xyz = match &model.output {
        PrintOutput::Optical(opt) => {
            let log_h_print = print_exposure(model, print_offsets(model, params), c);
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            scan(model, p).xyz
        }
        PrintOutput::DirectScan => rgb_to_xyz(model, reversal_shoulder(scan(model, c).rgb)),
        PrintOutput::DirectNegScan(_) => {
            rgb_to_xyz(model, print_pixel(model, print_offsets(model, params), c))
        }
        PrintOutput::Bw(_) => bw_xyz(model, params, c),
    };
    (log_h, xyz)
}

/// 黑白（胶片模型规格第 22.7 节）：中性反射 ρ 的 XYZ（D65 白的 Y = 1 乘 ρ）。
fn bw_xyz(model: &spektrum_core::film::FilmModel, params: &FilmParams, c: [f64; 3]) -> [f64; 3] {
    let rho = spektrum_core::film::reference::bw_print(model, print_offsets(model, params), c[0])
        .reflectance;
    let to_xyz = spektrum_core::input_transform::reference::mat_inv(&model.xyz_to_rgb);
    spektrum_core::input_transform::reference::mat_vec(&to_xyz, [rho; 3])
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
                "光谱重建（D-23）：{}，按 RGB 重建光谱和直接用真光谱，负片三层的 |Δ lg H| 和印出来的 ΔE00（白点是相纸白）",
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
