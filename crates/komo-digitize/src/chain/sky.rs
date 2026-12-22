//! 第三层校验的天光重建（2026-12-05 加，胶片模型规格第 18 节）：天光、天光照的阴影按 RGB 走引擎，和直接用
//! 真光谱算的比。
//!
//! 天光相对照亮白物体的日光是 (1 − α) + α(λ/550)^−n：n = 4 是瑞利散射的晴空，n 越小气溶胶越多（霾），
//! α 小的就是天光照的中性阴影。光谱重建如果把这一类颜色当成蓝颜料（照颜料在 650 nm 以后回升的样子给红层
//! 加曝光），蓝天印出来会往品红偏：光谱重建的统计校正（D-45，2026-12-05 已撤回）出过这个问题，印片 ΔE00
//! 最大 8.2。这一组留作独立检验，防光谱重建以后再出同样的错。RGB 照真照片的来路算（[`working_rgb`]，D-54）：
//!
//! - 彩色（每对胶片和相纸、底片直扫、反转片）：三种代表内容（晴空、霾天、天光照的白墙，D65 下 Y = 0.30）
//!   和瑞利家族网格（n 1–4 × α 0.1–1 × Y 0.1–0.6），按 RGB 走的印片和真光谱的印片 ΔE00 最大 ≤ 1
//!   （项目所有者 2026-12-04 定的验收标准）。灯光型负片放宽到 3.5（D-54）：这里把天光谱当成相对日光的比值，
//!   再乘 3200 K 灯光，算的不是真实的天空。
//! - 黑白（每对黑白负片和相纸）：同样的光谱在五种镜头滤镜下按 RGB 和按真光谱的 lg H 差，不加滤镜最大 ≤ 0.03
//!   （约 1/10 档），加滤镜 ≤ 0.011（D-54）。

use komo_core::film::Illuminant;
use komo_core::film::bw::BwFilter;
use komo_core::film::reference::FilmParams;
use komo_core::film::spectral::{self, Spectrum};

use super::color::{delta_e00, lab};
use super::samples::{print_from_rgb, print_from_spectrum, working_rgb, xyz_d65};
use super::{Outcome, Pair, measured};

/// 彩色：按 RGB 走和真光谱的印片 ΔE00 上限，日光型胶片和灯光型负片。
const MAX_DE00: f64 = 1.0;
const MAX_DE00_TUNGSTEN: f64 = 3.5;
/// 黑白：按 RGB 和按真光谱的 lg H 差的上限，不加滤镜和加滤镜。
const MAX_BW_LOG_H: f64 = 0.03;
const MAX_BW_LOG_H_FILTERED: f64 = 0.011;

/// 三种代表内容的名字（[`spectra`] 的前三条，`measured` 的键）。
const NAMED: [&str; 3] = ["clear_sky", "haze", "skylit_shadow"];

/// 天光相对日光的光谱 (1 − α) + α(λ/550)^−n。
fn sky(alpha: f64, n: f64) -> Spectrum {
    std::array::from_fn(|i| (1.0 - alpha) + alpha * (spectral::lambda(i) / 550.0).powf(-n))
}

/// 整体缩放到 D65 下 Y = `y`。
fn scaled(r: &Spectrum, y: f64) -> Spectrum {
    let k = y / xyz_d65(r)[1];
    r.map(|v| v * k)
}

/// 要查的光谱：先是晴空（瑞利 λ⁻⁴）、霾天（λ⁻²）、天光照的白墙，都缩放到 Y = 0.30；再是瑞利家族网格
/// n ∈ {1, 2, 3, 4} × α ∈ {0.1, 0.3, 0.6, 1} × Y ∈ {0.1, 0.3, 0.6}。
pub fn spectra() -> Vec<Spectrum> {
    let mut out = vec![
        scaled(&sky(0.6, 4.0), 0.30),
        scaled(&sky(0.6, 2.0), 0.30),
        scaled(&sky(0.25, 4.0), 0.30),
    ];
    for n in [1.0, 2.0, 3.0, 4.0] {
        for alpha in [0.1, 0.3, 0.6, 1.0] {
            for y in [0.1, 0.3, 0.6] {
                out.push(scaled(&sky(alpha, n), y));
            }
        }
    }
    out
}

/// 彩色：每对胶片和相纸（底片直扫、反转片）一项。
pub fn check(pair: &Pair) -> Outcome {
    let params = FilmParams::default();
    let white = pair.white();
    let errors: Vec<f64> = spectra()
        .iter()
        .map(|r| {
            let via_rgb = lab(print_from_rgb(pair, working_rgb(pair, r), &params).1, white);
            let via_spectrum = lab(print_from_spectrum(pair, r, &params).1, white);
            delta_e00(via_rgb, via_spectrum)
        })
        .collect();
    let family = &errors[NAMED.len()..];
    let max = errors.iter().copied().fold(0.0, f64::max);
    let limit = match pair.negative.exposure.map(|e| e.illuminant) {
        Some(Illuminant::Blackbody3200) => MAX_DE00_TUNGSTEN,
        _ => MAX_DE00,
    };
    let mut values: Vec<(&str, f64)> = NAMED.iter().copied().zip(errors.iter().copied()).collect();
    values.push((
        "family_mean_de00",
        family.iter().sum::<f64>() / family.len() as f64,
    ));
    values.push((
        "family_max_de00",
        family.iter().copied().fold(0.0, f64::max),
    ));
    values.push(("max_de00", max));
    Outcome {
        check: "sky_reconstruction",
        subject: pair.subject(),
        title: "天光重建：晴空、霾天、天光照的白墙和瑞利家族网格，按 RGB 走和直接用真光谱，印片 ΔE00（白点是相纸白）".into(),
        passed: max <= limit,
        limit: format!("全部 {} 条光谱 ΔE00 ≤ {limit}", errors.len()),
        measured: measured(&values),
        notes: vec![
            "天光 (1 − α) + α(λ/550)^−n：晴空 n 4 α 0.6、霾天 n 2 α 0.6、白墙 n 4 α 0.25，Y = 0.30；家族 n 1–4 × α 0.1/0.3/0.6/1 × Y 0.1/0.3/0.6。光谱重建的统计校正（D-45，已撤回）不加天光颜色带时最大 8.2（胶片模型规格第 18 节）".into(),
        ],
    }
}

/// 黑白：每对黑白负片和相纸一项，五种镜头滤镜。`log_h` 给出一条光谱在某个滤镜下（按 RGB 走的 lg H,
/// 按真光谱的 lg H），见 [`super::bw::sky`]。
pub fn check_bw(pair: &Pair, log_h: impl Fn(&Spectrum, BwFilter) -> (f64, f64)) -> Outcome {
    let spectra = spectra();
    let mut values = Vec::new();
    let mut passed = true;
    for filter in BwFilter::ALL {
        let worst = spectra
            .iter()
            .map(|r| {
                let (via_rgb, via_spectrum) = log_h(r, filter);
                (via_rgb - via_spectrum).abs()
            })
            .fold(0.0, f64::max);
        passed &= worst
            <= match filter {
                BwFilter::None => MAX_BW_LOG_H,
                _ => MAX_BW_LOG_H_FILTERED,
            };
        values.push((format!("{}_max_log_h", filter.id()), worst));
    }
    let all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Outcome {
        check: "bw_sky_reconstruction",
        subject: pair.subject(),
        title: "黑白天光重建：同彩色的天光光谱，在五种镜头滤镜下按 RGB 和按真光谱算出的 lg H 差".into(),
        passed,
        limit: format!("不加滤镜的最大 ≤ {MAX_BW_LOG_H}，每种滤镜的最大 ≤ {MAX_BW_LOG_H_FILTERED}"),
        measured: measured(&all),
        notes: vec![
            "光谱重建的统计校正（D-45，已撤回）不加天光颜色带时，晴空（Tri-X）无滤镜差 0.040、红镜差 0.042（胶片模型规格第 18 节）".into(),
        ],
    }
}
