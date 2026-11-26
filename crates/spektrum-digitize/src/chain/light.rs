//! 第三层校验的场景光源部分（胶片模型规格第 4.5、18.3 节）。每一对胶片和相纸、每种和标定光源不同的场景光源：
//!
//! - **三层偏移**：引擎的曝光表算出的中灰三层 lg H 偏移，对照直接按光谱积分的定义（不经曝光表）。
//! - **能用印放滤色校回**（只查负片；反转片直扫没有印放，D-39）：把场景的中灰印回 0.18 中性要的印放曝光、滤色，要在界面的范围里（需求第 8 节
//!   “灰阶印出来能调到中性”）。
//! - 有色样数据时另记：色样在这种光源下，按 RGB 重建光谱和直接用真光谱算的三层 |Δ lg H|（光谱重建的代价，
//!   D-23），和匹配胶片时同一个阈值。

use spektrum_core::film::bw::BwFilter;
use spektrum_core::film::reference::{FilmParams, negative_exposure, negative_exposure_with_donor};
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{MIDDLE_GRAY, SceneLight};

use super::samples::{self, SampleSet};
use super::{Outcome, Pair, UI_FILTER, UI_PRINT_EXPOSURE, measured, rebalance_light};

/// 换了光源以后色样光谱重建的 |Δ lg H|（每层平均）的上限。匹配胶片时是 0.17（D-23）；暖光加重 650–700 nm，
/// 按 RGB 重建的光谱正好在这一段最弱（胶片模型规格第 4.3 节），红层感光伸得最长的 Velvia 50 在 3200 K、A 光下
/// 到 0.18–0.19。这里只抓量级上的错，放到 0.20（2026-11-26，合并反转片时定）。
pub const MAX_SAMPLES_LAYER_MEAN: f64 = 0.20;

/// 表对直接积分的三层偏移的最大差（lg）：两边都是 f64，公式相同，只差求和的顺序和重建中灰的舍入。
pub const MAX_SHIFT_ERROR: f64 = 1e-9;

/// 直接按光谱积分的三层有效曝光的 lg（规格第 4.5 节的定义，反射率 `reflectance`，不含曝光和正常曝光点）。
pub fn direct_log_exposure(pair: &Pair, light: SceneLight, reflectance: &Spectrum) -> [f64; 3] {
    let illuminant = pair
        .negative
        .exposure
        .as_ref()
        .expect("负片的胶片包都有 [exposure]")
        .illuminant;
    let cmf = spectral::cmf();
    let (film, scene) = (illuminant.spectrum(), light.spectrum(illuminant));
    let luminance = |w: &Spectrum| -> f64 { (0..COUNT).map(|i| w[i] * cmf[i][1]).sum() };
    let gain = luminance(&film) / luminance(&scene);
    std::array::from_fn(|k| {
        let sensitivity = |i: usize| 10f64.powf(pair.negative.sensitivity[k][i]);
        let num: f64 = (0..COUNT)
            .map(|i| reflectance[i] * scene[i] * sensitivity(i))
            .sum();
        let den: f64 = (0..COUNT).map(|i| film[i] * sensitivity(i)).sum();
        (gain * num / den).max(1e-10).log10()
    })
}

/// 一对胶片和相纸的场景光源检查。
pub fn check(pair: &Pair, sets: &[SampleSet]) -> Outcome {
    let illuminant = pair
        .negative
        .exposure
        .as_ref()
        .expect("负片的胶片包都有 [exposure]")
        .illuminant;
    let mut values: Vec<(String, f64)> = Vec::new();
    let mut worst_shift = 0.0f64;
    let mut max_filter = 0.0f64;
    let mut max_exposure = 0.0f64;
    let mut worst_layer_mean = 0.0f64;
    let mut solved = true;
    for light in SceneLight::ALL {
        // 匹配胶片，或者就是标定光源本身：没有偏移（引擎测试守住逐位相同）。
        if light.spectrum(illuminant) == illuminant.spectrum() {
            continue;
        }
        let gray = |light| {
            negative_exposure_with_donor(&pair.model, light, 0.0, BwFilter::None, [MIDDLE_GRAY; 3])
        };
        let (matched, mismatched) = (gray(SceneLight::Matched), gray(light));
        let direct = direct_log_exposure(pair, light, &[1.0; COUNT]);
        for (k, layer) in ["red", "green", "blue"].iter().enumerate() {
            let shift = mismatched[k] - matched[k];
            worst_shift = worst_shift.max((shift - direct[k]).abs());
            values.push((format!("{}_{layer}_shift", light.id()), shift));
        }
        if let Some(donor_sens) = &pair.negative.donor_sensitivity {
            let cmf = spectral::cmf();
            let (film, scene) = (illuminant.spectrum(), light.spectrum(illuminant));
            let lum = |w: &Spectrum| -> f64 { (0..COUNT).map(|i| w[i] * cmf[i][1]).sum() };
            let gain = lum(&film) / lum(&scene);
            let num: f64 = (0..COUNT)
                .map(|i| scene[i] * 10f64.powf(donor_sens[i]))
                .sum();
            let den: f64 = (0..COUNT)
                .map(|i| film[i] * 10f64.powf(donor_sens[i]))
                .sum();
            let direct_cl = (gain * num / den).max(1e-10).log10();
            let shift_cl = mismatched[3] - matched[3];
            worst_shift = worst_shift.max((shift_cl - direct_cl).abs());
            values.push((format!("{}_donor_shift", light.id()), shift_cl));
        }
        // 反转片直扫没有印放环节（D-39），偏色就留在片上，和真的正片一样（实拍要在镜头前加滤镜），
        // 不查“能用印放滤色校回”。
        if !pair.model.is_direct_scan() {
            match rebalance_light(pair, light, 0.0) {
                Some((exposure, filters)) => {
                    max_exposure = max_exposure.max(exposure.abs());
                    values.push((format!("{}_print_exposure", light.id()), exposure));
                    for (name, f) in ["cyan", "magenta", "yellow"].iter().zip(filters) {
                        max_filter = max_filter.max(f.abs());
                        values.push((format!("{}_{name}", light.id()), f));
                    }
                }
                None => solved = false,
            }
        }
        let mean = sets
            .iter()
            .flat_map(|set| layer_means(pair, set, light))
            .fold(0.0, f64::max);
        if !sets.is_empty() {
            values.push((format!("{}_samples_layer_mean_log_h", light.id()), mean));
        }
        worst_layer_mean = worst_layer_mean.max(mean);
    }
    if !pair.model.is_direct_scan() {
        values.push(("max_filter".into(), max_filter));
        values.push(("max_print_exposure".into(), max_exposure));
    }
    let pairs: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Outcome {
        check: "scene_light",
        subject: pair.subject(),
        title: "场景光源（规格第 4.5 节）：曝光表算出的中灰三层偏移对直接光谱积分，以及校回中性要的印放滤色"
            .into(),
        passed: solved
            && worst_shift <= MAX_SHIFT_ERROR
            && max_filter <= UI_FILTER
            && max_exposure <= UI_PRINT_EXPOSURE
            && worst_layer_mean <= MAX_SAMPLES_LAYER_MEAN,
        limit: format!(
            "三层偏移的差 ≤ {MAX_SHIFT_ERROR:e}；滤色 ≤ ±{UI_FILTER} CC、印放曝光 ≤ ±{UI_PRINT_EXPOSURE} 档；色样每层 |Δ lg H| 的平均 ≤ {}",
            MAX_SAMPLES_LAYER_MEAN
        ),
        measured: measured(&pairs),
        notes: vec![
            "shift：中灰在这种光源下的三层 lg H 减匹配胶片时的（亮度已对齐）；反转片直扫没有印放（D-39），偏色留在片上，不查滤色；cyan、magenta、yellow 三个的平均为 0；samples_layer_mean_log_h：色样在这种光源下，按 RGB 重建和用真光谱的 |Δ lg H| 的平均，三层、各组色样里最大的。".into(),
        ],
    }
}

/// 色样在 `light` 下，按 RGB 重建和直接用真光谱的三层 |Δ lg H| 的平均。
fn layer_means(pair: &Pair, set: &SampleSet, light: SceneLight) -> [f64; 3] {
    let params = FilmParams::default();
    let offset = pair.model.log_h_ref - MIDDLE_GRAY.log10();
    let mut sums = [0.0; 3];
    for reflectance in &set.samples {
        let rgb = samples::working_rgb(pair, reflectance);
        let via_rgb = negative_exposure(&pair.model, light, params.exposure, rgb);
        let direct = direct_log_exposure(pair, light, reflectance);
        for k in 0..3 {
            sums[k] += (via_rgb[k] - offset - direct[k]).abs();
        }
    }
    sums.map(|s| s / set.samples.len() as f64)
}
