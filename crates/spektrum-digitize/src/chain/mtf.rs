//! 负片的 MTF：引擎（乳剂散射 + DIR，胶片模型规格第 19.2–19.3 节）对手册（第三层校验）。
//!
//! 散射半径、DIR 扩散和 DIR 对角项都是 `spektrum-digitize pack` 由手册 MTF 拟合的（D-35），层间项
//! 是手写的。这里用引擎的 f64 参考实现（`trace_negative_image`）走一遍中性正弦靶，按染料量的调制
//! 换回有效曝光的调制（除以同样幅度的正弦在大面积上给出的染料量振幅），和手册的 MTF 比：拟合用的是线性化的连续模型，
//! 这一项确认引擎在几个渲染尺度上实际给出的锐度和手册一致（2026-11-25 复核前，DIR 强度是手写的，
//! 4500 万像素上引擎比手册锐最多 49 个百分点；同日把散射核改成像素区间积分，规格第 19.2 节）。光晕
//! 不算：它的半径、权重是手定的，不是由 MTF 拟合的。
//!
//! 正弦靶直接取像素中心的值，不做面积平均：量的是引擎从像素到染料量的传递，不含缩小照片时
//! 输入转换自己的面积平均。

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::path::Path;

use anyhow::{Context, Result};
use spektrum_core::film::reference::{curve_lookup, trace_negative_image};
use spektrum_core::film::{FilmModel, FilmParams, Frame, spatial};
use spektrum_core::pipeline::Size;

use super::{Outcome, Pair, measured};
use crate::check::read_csv;

/// 比较的空间频率（c/mm）：低频看 DIR 的边缘效应，高频看乳剂散射。
pub const FREQUENCIES: [f64; 4] = [5.0, 10.0, 20.0, 30.0];

/// 量的尺度：4500 万像素出图（4.39 μm/px）、2400 万像素（6 μm/px）、2560 像素宽的预览（14.1 μm/px，
/// 奈奎斯特 35.6 c/mm）。
///
/// 阈值按 2026-11-25 的实测（12 款的最大值）定：8192 px 6.6（Gold 200，10 c/mm）、6000 px 5.8、2560 px
/// 12.8（Ektar 100，30 c/mm，已是奈奎斯特的 84%，只有一两个像素半宽的核在这里压不下去；20 c/mm
/// 以下最大 8.0）。拟合本身的均方根 1–3 个点，层间项各层的 σ 不同、对角项按一个数拟合带来的形状差
/// 占其余的大部分。散射核原来取格点上的值（点采样），同样的量法 8192 px 最大 12.1、6000 px 15.5、
/// 2560 px 37.6，高频全部偏锐。
pub const SCALES: [Scale; 3] = [
    Scale {
        width: 8192,
        max_diff: 8.0,
    },
    Scale {
        width: 6000,
        max_diff: 8.0,
    },
    Scale {
        width: 2560,
        max_diff: 14.0,
    },
];

/// 正弦靶的宽度（px，按 135 画幅长边 36 mm）和引擎对手册的最大绝对差（百分点，取 [`FREQUENCIES`] 上
/// 三层的最大）。
pub struct Scale {
    pub width: u32,
    pub max_diff: f64,
}

/// lg H 的调制幅度：小到线性化成立。
const AMPLITUDE: f64 = 0.02;
/// 两边不参与拟合的像素（DIR 的边距 8192 px 宽最大约 136 px，散射核更短）。
const MARGIN: u32 = 200;

const LAYERS: [&str; 3] = ["red", "green", "blue"];

/// 一款负片要比的手册 MTF：三层（单条 visual 时三层同一条）。
pub struct Target {
    pub negative: String,
    /// 曲线来自哪份手册（本款的，或 `mtf_template` 借用的）。
    pub datasheet: String,
    pub curves: [Vec<[f64; 2]>; 3],
}

/// 按 `films/stocks.toml` 找每款负片的 MTF 手册（`mtf_template` 优先），读 `datasheets/<编号>/mtf.csv`。
pub fn load(films: &Path, datasheets: &Path, negatives: &[&str]) -> Result<Vec<Target>> {
    let list_path = films.join("stocks.toml");
    let list: toml::Table = toml::from_str(
        &std::fs::read_to_string(&list_path)
            .with_context(|| format!("读 {}", list_path.display()))?,
    )
    .with_context(|| format!("解析 {}", list_path.display()))?;
    let stocks = list
        .get("stock")
        .and_then(|v| v.as_array())
        .context("stocks.toml 里没有 stock")?;
    negatives
        .iter()
        .map(|&id| {
            let entry = stocks
                .iter()
                .filter_map(|s| s.as_table())
                .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(id))
                .with_context(|| format!("stocks.toml 里没有 {id}"))?;
            let sheet = entry
                .get("mtf_template")
                .or_else(|| entry.get("datasheet"))
                .and_then(|v| v.as_str())
                .with_context(|| format!("{id} 没写 datasheet"))?;
            let path = datasheets.join(sheet).join("mtf.csv");
            let curves = read_csv(
                &std::fs::read_to_string(&path)
                    .with_context(|| format!("读 {}", path.display()))?,
            )
            .with_context(|| format!("解析 {}", path.display()))?;
            let get = |name: &str| {
                curves
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, p)| p.clone())
            };
            let curves = match get("visual") {
                Some(v) => [v.clone(), v.clone(), v],
                None => [
                    get("red").context("没有 red")?,
                    get("green").context("没有 green")?,
                    get("blue").context("没有 blue")?,
                ],
            };
            Ok(Target {
                negative: id.to_string(),
                datasheet: sheet.to_string(),
                curves,
            })
        })
        .collect()
}

/// 手册曲线在 `f` 处的值（在 lg f 上线性插值）。
fn datasheet_at(curve: &[[f64; 2]], f: f64) -> Option<f64> {
    curve.windows(2).find_map(|w| {
        let ([x0, y0], [x1, y1]) = (w[0], w[1]);
        (x0 <= f && f <= x1 && x1 > x0)
            .then(|| y0 + (y1 - y0) * (f.ln() - x0.ln()) / (x1.ln() - x0.ln()))
    })
}

/// 最小二乘拟合 y ≈ A sin φ + B cos φ + C，返回振幅 √(A² + B²)。
fn amplitude(samples: &[(f64, f64)]) -> f64 {
    let mut m = [[0.0f64; 3]; 3];
    let mut r = [0.0f64; 3];
    for &(phi, y) in samples {
        let b = [phi.sin(), phi.cos(), 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += b[i] * b[j];
            }
            r[i] += b[i] * y;
        }
    }
    // 高斯–若尔当消元（正规方程是对称正定的，不用选主元）。
    for i in 0..3 {
        let p = m[i][i];
        m[i] = m[i].map(|v| v / p);
        r[i] /= p;
        let (pivot, ri) = (m[i], r[i]);
        for k in (0..3).filter(|&k| k != i) {
            let f = m[k][i];
            m[k] = std::array::from_fn(|j| m[k][j] - f * pivot[j]);
            r[k] -= f * ri;
        }
    }
    r[0].hypot(r[1])
}

/// 引擎在 `f`（c/mm）处的三层 MTF（百分点）：中性正弦靶（场景 0.18 · 10^(A sin)），默认的 DIR，
/// 不加光晕和颗粒。
pub fn engine_mtf(model: &FilmModel, width: u32, f: f64) -> [f64; 3] {
    let size = Size::new(width, 1);
    let px_mm = spatial::pixel_um(size, Frame::F135) / 1000.0;
    let phase = |x: u32| 2.0 * PI * f * (f64::from(x) + 0.5) * px_mm;
    let pixels: Vec<[f64; 3]> = (0..width)
        .map(|x| [0.18 * 10f64.powf(AMPLITUDE * phase(x).sin()); 3])
        .collect();
    let params = FilmParams {
        halation: 0.0,
        grain: 0.0,
        ..FilmParams::default()
    };
    let trace = trace_negative_image(model, &params, size, &pixels);
    let large_area = large_area_amplitude(model);
    std::array::from_fn(|k| {
        let samples: Vec<(f64, f64)> = (MARGIN..width - MARGIN)
            .map(|x| (phase(x), trace.c_out[x as usize][k]))
            .collect();
        100.0 * amplitude(&samples) / large_area[k]
    })
}

/// 同样幅度的正弦曝光在大面积上（没有空间效应）给出的染料量基频振幅：三层同时在各自的锚点上按
/// `AMPLITUDE` 摆动（大面积中灰上 DIR 和前向中性补偿抵消，胶片模型规格第 24.2 节），直接查染料量曲线。
/// 用它换回有效曝光的调制，和手册“按大面积特性曲线换算”的做法一致；中灰处 ±0.005 的中心差分斜率
/// 只是它在幅度趋于 0 时的极限，数字化曲线在锚点附近斜率有变化时两者差 0–2.5%（2026-12-04 实测：
/// 最大是 Fujicolor C200 的红、蓝层；反转片三层锚点错开后 Velvia 100 红层 +0.48%）。
fn large_area_amplitude(model: &FilmModel) -> [f64; 3] {
    const SAMPLES: usize = 1024;
    // 正弦靶的平均是 0 档的灰：第 k 层在它的锚点上（反转片三层各一个，胶片模型规格第 21.1 节）。
    let x = model.log_h_anchors();
    let samples: Vec<(f64, [f64; 3])> = (0..SAMPLES)
        .map(|i| {
            let phi = 2.0 * PI * (i as f64 + 0.5) / SAMPLES as f64;
            let d = AMPLITUDE * phi.sin();
            (phi, curve_lookup(&model.negative_curve, x.map(|v| v + d)))
        })
        .collect();
    std::array::from_fn(|k| {
        let layer: Vec<(f64, f64)> = samples.iter().map(|&(phi, c)| (phi, c[k])).collect();
        amplitude(&layer)
    })
}

pub fn check(pair: &Pair, target: &Target) -> Outcome {
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    let mut passed = true;
    for (k, layer) in LAYERS.iter().enumerate() {
        for f in FREQUENCIES {
            let sheet = datasheet_at(&target.curves[k], f).unwrap_or(f64::NAN);
            values.insert(format!("{layer}_{f:.0}_datasheet"), sheet);
        }
    }
    for scale in &SCALES {
        let mut max_diff: f64 = 0.0;
        for f in FREQUENCIES {
            let engine = engine_mtf(&pair.model, scale.width, f);
            for (k, layer) in LAYERS.iter().enumerate() {
                let diff = (engine[k] - values[&format!("{layer}_{f:.0}_datasheet")]).abs();
                max_diff = if diff.is_nan() {
                    f64::NAN
                } else {
                    max_diff.max(diff)
                };
                values.insert(format!("{layer}_{f:.0}_{}px", scale.width), engine[k]);
            }
        }
        passed &= max_diff <= scale.max_diff;
        values.insert(format!("max_diff_{}px", scale.width), max_diff);
    }
    let all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let limits: Vec<String> = SCALES
        .iter()
        .map(|s| format!("{} px 宽 ≤ {}", s.width, s.max_diff))
        .collect();
    Outcome {
        check: "negative_mtf",
        subject: target.negative.clone(),
        title: format!(
            "负片的 MTF：引擎（散射 + DIR，中性正弦靶，几个渲染宽度）对手册 {} 的 MTF（百分点）",
            target.datasheet
        ),
        passed,
        limit: format!(
            "{FREQUENCIES:?} c/mm 上三层的最大绝对差（百分点）：{}",
            limits.join("，")
        ),
        measured: measured(&all),
        notes: Vec::new(),
    }
}
