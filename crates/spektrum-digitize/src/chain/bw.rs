//! 第三层校验的黑白部分（胶片模型规格第 22 节，D-39）：每一对黑白负片和黑白相纸
//!
//! - **中灰锁定**：任何号数（−1 到 5，每半号）、任何镜头滤镜下，正常曝光点的中灰都印成 0.18（第 22.7 节）；
//! - **灰阶**：场景的灰从以下 3 档到以上 3 档，00、2、5 号印出来随曝光单调变亮，R = G = B；
//! - **镜头滤镜**（有 CIE 色样时）：按真光谱和按 RGB 重建算出的 lg H 差多少（同彩色的光谱重建检查），
//!   以及 CIE 13.3 的强红（TCS 09）、强绿（TCS 11）、强蓝（TCS 12）在各滤镜下变亮、变暗的方向；
//! - **场景光源**：各光源、各滤镜下中灰的 lg H 偏移对直接光谱积分（第 4.5、22.2 节，2026-11-26 合并第 3 批时加）。
//!
//! 锐度（`negative_mtf`）、颗粒度（`negative_granularity`）和彩色一样走 [`super::mtf`]、[`super::grain`]。

use spektrum_core::film::bw::{BwFilter, filter_transmittance};
use spektrum_core::film::reference::{
    FilmParams, bw_print, develop_uniform_patch, negative_exposure_filtered, print_offsets,
};
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{BW_GRADE_MAX, BW_GRADE_MIN, MIDDLE_GRAY, SceneLight};

use super::color::{delta_e00, lab};
use super::light::MAX_SHIFT_ERROR;
use super::samples::{SampleSet, working_rgb};
use super::{LIMITS, LIMITS_SAMPLES, Outcome, Pair, measured};

/// 要查的黑白负片和黑白相纸：三款负片都配默认的 Multigrade V RC，Tri-X 再配 FB Warmtone。
pub const BW_PAIRS: &[(&str, &str)] = &[
    ("kodak-tri-x-400", "ilford-multigrade-v-rc"),
    ("kodak-t-max-100", "ilford-multigrade-v-rc"),
    ("kodak-t-max-400", "ilford-multigrade-v-rc"),
    ("kodak-tri-x-400", "ilford-multigrade-fb-warmtone"),
];

fn params(filter: BwFilter, grade: f64, ev: f64) -> FilmParams {
    FilmParams {
        exposure: ev,
        bw_filter: filter,
        bw_grade: grade,
        ..FilmParams::default()
    }
}

/// 均匀的反射率 `rgb`（工作空间）按 RGB 走完整条链，返回 (lg H, 反射率 ρ)。
fn print_rgb(pair: &Pair, rgb: [f64; 3], p: &FilmParams) -> (f64, f64) {
    let model = &pair.model;
    let log_h = negative_exposure_filtered(model, p.light, p.exposure, p.bw_filter, rgb);
    let c = develop_uniform_patch(model, p.dir, log_h);
    (
        log_h[0],
        bw_print(model, print_offsets(model, p), c[0]).reflectance,
    )
}

/// 真光谱 `reflectance` 不经重建：在标定光源 × 滤镜 × 感光度下的 lg H（第 22.2 节的定义）和 ρ。
fn print_spectrum(pair: &Pair, reflectance: &Spectrum, p: &FilmParams) -> (f64, f64) {
    let stock = &pair.negative;
    let exposure = stock.exposure.expect("黑白负片有 [exposure]");
    let light = exposure.illuminant.spectrum();
    let tau = filter_transmittance(stock, p.bw_filter);
    let (mut num, mut den) = (0.0, 0.0);
    for i in 0..COUNT {
        let w = light[i] * tau[i] * 10f64.powf(stock.sensitivity[0][i]);
        num += reflectance[i] * w;
        den += w;
    }
    let log_h = (p.exposure.exp2() * num / den).max(1e-10).log10() + exposure.log_h_ref
        - MIDDLE_GRAY.log10();
    let model = &pair.model;
    let c = develop_uniform_patch(model, p.dir, [log_h; 3]);
    (
        log_h,
        bw_print(model, print_offsets(model, p), c[0]).reflectance,
    )
}

/// 中灰锁定（第 22.7 节）。
pub fn gray_lock(pair: &Pair) -> Outcome {
    let white = pair.white();
    let target = lab(white.map(|w| w * MIDDLE_GRAY), white);
    let mut worst = (0.0f64, 0.0f64);
    let mut steps = 0;
    let mut grade = BW_GRADE_MIN;
    while grade <= BW_GRADE_MAX + 1e-9 {
        for filter in BwFilter::ALL {
            let (_, rho) = print_rgb(pair, [MIDDLE_GRAY; 3], &params(filter, grade, 0.0));
            let de = delta_e00(lab(white.map(|w| w * rho), white), target);
            worst.0 = worst.0.max(de);
            worst.1 = worst.1.max((rho - MIDDLE_GRAY).abs());
            steps += 1;
        }
        grade += 0.5;
    }
    Outcome {
        check: "bw_gray_lock",
        subject: pair.subject(),
        title: "黑白：任何号数（00 到 5 号，每半号）、任何镜头滤镜下，正常曝光点的中灰都印成 0.18".into(),
        passed: worst.0 <= LIMITS.balance_de00,
        limit: format!("ΔE00 ≤ {}", LIMITS.balance_de00),
        measured: measured(&[
            ("max_de00", worst.0),
            ("max_reflectance_error", worst.1),
            ("cases", f64::from(steps)),
        ]),
        notes: vec![
            "号数表按中灰对齐，自动平衡 b = 正常曝光点中灰的负片净密度（闭式解）；号数插值不改变中灰".into(),
        ],
    }
}

/// 灰阶（第 22.7 节）：00、2、5 号，场景的灰以下 3 档到以上 3 档。
pub fn gray_scale(pair: &Pair) -> Outcome {
    let white = pair.white();
    let mut values = Vec::new();
    let mut monotone = true;
    for (name, grade) in [("00", -1.0), ("2", 2.0), ("5", 5.0)] {
        let mut previous = 0.0;
        let mut ev = -3.0;
        while ev <= 3.0 + 1e-9 {
            let (_, rho) = print_rgb(pair, [MIDDLE_GRAY; 3], &params(BwFilter::None, grade, ev));
            monotone &= rho >= previous;
            previous = rho;
            ev += 0.25;
        }
        for ev in [-2.0, 2.0] {
            let (_, rho) = print_rgb(pair, [MIDDLE_GRAY; 3], &params(BwFilter::None, grade, ev));
            let l = lab(white.map(|w| w * rho), white)[0];
            values.push((format!("grade_{name}_lstar_{ev:+}"), l));
        }
    }
    let all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Outcome {
        check: "bw_gray_scale",
        subject: pair.subject(),
        title: "黑白：00、2、5 号上场景的灰（以下 3 档到以上 3 档）印出来随曝光单调变亮，输出 R = G = B".into(),
        passed: monotone,
        limit: "单调".into(),
        measured: measured(&all),
        notes: vec![
            "中灰（0 档）恒为 L* 49.5；lstar_±2 是正常曝光点以下、以上 2 档的灰印出来的明度，号数越高两头拉得越开".into(),
        ],
    }
}

/// 镜头滤镜（第 22.2 节）：光谱重建的 lg H 差（每种滤镜一项），和 CIE 13.3 强红、强绿、强蓝的方向。
pub fn filters(pair: &Pair, set: &SampleSet) -> Vec<Outcome> {
    let mut out = Vec::new();
    let mut means = Vec::new();
    let mut passed = true;
    for filter in BwFilter::ALL {
        let p = params(filter, 2.0, 0.0);
        let diffs: Vec<f64> = set
            .samples
            .iter()
            .map(|s| {
                let rgb = working_rgb(pair, s);
                (print_rgb(pair, rgb, &p).0 - print_spectrum(pair, s, &p).0).abs()
            })
            .collect();
        let mean = diffs.iter().sum::<f64>() / diffs.len() as f64;
        let max = diffs.iter().copied().fold(0.0, f64::max);
        passed &= mean <= LIMITS_SAMPLES.reconstruction_layer_mean;
        means.push((format!("{}_mean", filter.id()), mean));
        means.push((format!("{}_max", filter.id()), max));
    }
    let all: Vec<(&str, f64)> = means.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    out.push(Outcome {
        check: "bw_filter_reconstruction",
        subject: format!("{} / {}", pair.subject(), set.id),
        title: format!(
            "黑白：{}在各镜头滤镜下按 RGB 重建和按真光谱算出的 lg H 差多少",
            set.title
        ),
        passed,
        limit: format!(
            "每种滤镜的平均 ≤ {}（同彩色负片的光谱重建检查）",
            LIMITS_SAMPLES.reconstruction_layer_mean
        ),
        measured: measured(&all),
        notes: vec![
            "最大差只记录：红镜只看 580 nm 以后，RGB 里这一段的信息最少（规格第 4.3 节）".into(),
        ],
    });
    if set.id == "cie-13.3" && set.samples.len() >= 12 {
        let lum = |index: usize, filter: BwFilter| {
            print_spectrum(pair, &set.samples[index], &params(filter, 2.0, 0.0)).1
        };
        let order = [
            BwFilter::None,
            BwFilter::Yellow,
            BwFilter::Orange,
            BwFilter::Red,
        ];
        let blue: Vec<f64> = order.iter().map(|&f| lum(11, f)).collect();
        let red: Vec<f64> = order.iter().map(|&f| lum(8, f)).collect();
        let green = [lum(10, BwFilter::None), lum(10, BwFilter::Green)];
        // 无 → 黄 → 橙 依次变暗（变亮），红不比黄亮（暗）。橙、红两镜之间不排先后：深蓝色样印到 2 号
        // 已到纸的最大黑度，而且 TCS 12 在 650 nm 以后反射率回升，红镜的 TTL 补偿会把这一段放大。
        let passed = blue[1] < blue[0]
            && blue[2] < blue[1]
            && blue[3] < blue[1]
            && red[1] > red[0]
            && red[2] > red[1]
            && red[3] > red[1]
            && green[1] > green[0];
        let mut values = Vec::new();
        for (name, list) in [("tcs12_blue", &blue), ("tcs09_red", &red)] {
            for (f, v) in order.iter().zip(list.iter()) {
                values.push((format!("{name}_{}", f.id()), *v));
            }
        }
        values.push(("tcs11_green_none".into(), green[0]));
        values.push(("tcs11_green_green".into(), green[1]));
        let all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        out.push(Outcome {
            check: "bw_filter_direction",
            subject: pair.subject(),
            title: "黑白：CIE 13.3 的强蓝（TCS 12）在 无 → 黄 → 橙 下依次变暗、红镜不比黄镜亮，强红（TCS 09）反过来，强绿（TCS 11）在绿镜下变亮（按真光谱，2 号相纸的反射率）".into(),
            passed,
            limit: "方向对".into(),
            measured: measured(&all),
            notes: vec!["橙、红两镜之间不排先后：深蓝色样印到 2 号已到纸的最大黑度（反射率约 0.010），TCS 12 在 650 nm 以后反射率回升，红镜的 TTL 补偿会把这一段放大（T-Max 400 红镜比橙镜亮 0.0004）".into()],
        });
    }
    out
}

/// 场景光源（第 4.5、22.2 节）：每种和标定光源不同的光源、每片镜头滤镜，引擎曝光表算出的中灰 lg H 偏移对直接
/// 光谱积分 lg[(Y_film / Y_s) · Σ W_s τ_f S / Σ W_film τ_f S]（分母按标定光源，滤镜按日光下的因数补）。
/// 黑白三层相同、不偏色，不查印放滤色，只记偏移。
pub fn scene_light(pair: &Pair) -> Outcome {
    let stock = &pair.negative;
    let illuminant = stock.exposure.expect("黑白负片有 [exposure]").illuminant;
    let cmf = spectral::cmf();
    let film = illuminant.spectrum();
    let luminance = |w: &Spectrum| -> f64 { (0..COUNT).map(|i| w[i] * cmf[i][1]).sum() };
    let mut values: Vec<(String, f64)> = Vec::new();
    let mut worst = 0.0f64;
    for light in SceneLight::ALL {
        // 匹配胶片，或者就是标定光源本身：没有偏移（引擎测试守住逐位相同）。
        let scene = light.spectrum(illuminant);
        if scene == film {
            continue;
        }
        let gain = luminance(&film) / luminance(&scene);
        for filter in BwFilter::ALL {
            let tau = filter_transmittance(stock, filter);
            let weighted = |w: &Spectrum| -> f64 {
                (0..COUNT)
                    .map(|i| w[i] * tau[i] * 10f64.powf(stock.sensitivity[0][i]))
                    .sum()
            };
            let direct = (gain * weighted(&scene) / weighted(&film)).log10();
            let gray =
                |l| negative_exposure_filtered(&pair.model, l, 0.0, filter, [MIDDLE_GRAY; 3])[0];
            let shift = gray(light) - gray(SceneLight::Matched);
            worst = worst.max((shift - direct).abs());
            values.push((format!("{}_{}_shift", light.id(), filter.id()), shift));
        }
    }
    values.push(("max_shift_error".into(), worst));
    let all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Outcome {
        check: "bw_scene_light",
        subject: pair.subject(),
        title: "黑白：场景光源（规格第 4.5、22.2 节）下各镜头滤镜的中灰 lg H 偏移，曝光表对直接光谱积分".into(),
        passed: worst <= MAX_SHIFT_ERROR,
        limit: format!("偏移的差 ≤ {MAX_SHIFT_ERROR:e}"),
        measured: measured(&all),
        notes: vec![
            "shift：中灰在这种光源、这片滤镜下的 lg H 减匹配胶片时的（亮度已对齐，滤镜按日光下的因数补，挂滤镜比不挂多出的是 lg(日光因数 / 该光源下的因数)）；黑白三层相同、不偏色，不查印放滤色".into(),
        ],
    }
}
