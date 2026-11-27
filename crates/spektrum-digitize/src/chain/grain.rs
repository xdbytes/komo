//! 负片的颗粒度：引擎（物理颗粒，胶片模型规格第 19.4 节）对手册（第三层校验）。
//!
//! 引擎把颗粒加在染料量上；手册给的是密度计读出的颗粒度。这里用引擎的 f64 参考实现
//! （`trace_negative_image`）渲染均匀的灰块，把每个像素的染料量换成密度计读到的密度，和手册比：
//!
//! - VISION3 三款手册给了 48 μm 孔径的 Status M σD 曲线：取绿层净密度 0.5、1.0、1.5 处的灰，三个通道
//!   的 σ 各自和手册同一密度处的 σ 比；
//! - 富士三款手册只给一个 48 μm 的 RMS（净密度 1.0），按视觉密度理解（推断，D-35 补充）：取视觉净密度
//!   1.0 处的灰，视觉密度的 σ 和它比；
//! - 柯达静物片手册只有 Print Grain Index，没有能比的颗粒度，不查。
//!
//! 两种量法：
//!
//! - **基准 48 μm 孔径测量**：在 4500 万像素 135 画幅尺度（4.39 μm/px）的渲染灰块上直接以 48 μm 精确圆孔径
//!   采集上万个互不重叠孔径读数，将孔径内平均染料量换算为密度计积分密度（Status M / 视觉密度），检验引擎与手册对齐；
//! - **跨 7 尺度孔径一致性**：在七个像素尺度的渲染图上用 48 μm 圆孔径（按面积覆盖的权重）平均、再量标准差。像素
//!   本身是面积平均，粗的尺度上量到的本来就比手册小（14 μm/px 约 0.91、23 μm/px 约 0.83），所以和“白噪声 ⊗
//!   染料云 ⊗ 像素面积”的模型在同一张网格、同样的权重下的值比；6 μm/px 以下再直接和手册比。

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use spektrum_core::densitometry::STATUS_M;
use spektrum_core::film::reference::trace_negative_image;
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{
    FilmParams, FilmStock, Frame, integral_densities, spatial, spectral_density,
};
use spektrum_core::pipeline::Size;

use super::{Outcome, Pair, measured};
use crate::check::read_csv;
use crate::pack::grain::{Dyes, at_visual_density, visual_product};
use crate::pack::{Curve, at};

/// 灰块的净密度（VISION3，绿层 Status M）。
const NET_DENSITIES: [f64; 3] = [0.5, 1.0, 1.5];
/// 基准 48 μm 圆孔径测量的灰块大小（px）：宽 8192 px 是 4500 万像素 135 画幅尺度（4.39 μm/px），
/// 高 704 px 可排布 744 × 64 = 47,616 个互不重叠 48 μm 圆孔径，统计标准误差约 0.32%（含单纯形顶点抽样起伏 < 0.5%）。
const SIZE: Size = Size::new(8192, 704);

/// 真的用孔径量的尺度：135 画幅的渲染宽度（px），依次是 1.53（16 mm 画幅 4500 万像素的尺度）、3.09、4.39、
/// 6.0、9.0、14.06、23.4 μm/px，和各自渲染的高度（孔径的个数约 4500–16000，σ 的统计误差 ≤ 1.0%）。
const APERTURE_SCALES: [(u32, u32); 7] = [
    (23_529, 192),
    (11_648, 128),
    (8192, 110),
    (6000, 100),
    (4000, 100),
    (2560, 100),
    (1536, 100),
];
/// 用孔径量的 σ 和模型差多少算通过（相对差，三个通道的均方根）；像素不大于 [`DIRECT_PIXEL_UM`] 时和手册也
/// 比一次。
pub const MAX_APERTURE: f64 = 0.05;
const DIRECT_PIXEL_UM: f64 = 6.5;

/// 引擎和手册差多少算通过（相对差）。2026-11-25 实测 6 款 30 个数最大 0.8%（取样的统计误差约 0.6%、折线
/// 重采样和颗粒度图与特性曲线图的小差别）。原来把 Status M 的 σ 当成染料量的 σ，同样的量法 VISION3 只有
/// 手册的 0.81–0.97 倍；富士的倍数按模板绿层的 Status M σ 换算，视觉密度的 σ 只有手册的 0.43–0.52 倍。
pub const MAX_RELATIVE: f64 = 0.02;

/// 一款负片要比的颗粒度。
pub struct Target {
    pub negative: String,
    pub datasheet: String,
    pub kind: Kind,
}

pub enum Kind {
    /// 手册的 Status M 曲线：三个通道的 [净密度, σ]。
    StatusM([Curve; 3]),
    /// 手册的单个 RMS（×1000）以及视觉密度 1.0 口径（`gross = true` 表示总视觉密度 1.0，需扣绿层 D-min）。
    Visual { rms: f64, gross: bool },
}

/// 按 `films/stocks.toml` 找每款负片/反转片的颗粒度：自己有曲线的、写了 `rms_at_1` 的；只有 PGI 的跳过。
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
    let mut out = Vec::new();
    for &id in negatives {
        let entry = stocks
            .iter()
            .filter_map(|s| s.as_table())
            .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(id))
            .with_context(|| format!("stocks.toml 里没有 {id}"))?;
        let sheet = entry
            .get("datasheet")
            .and_then(|v| v.as_str())
            .with_context(|| format!("{id} 没写 datasheet"))?;
        let granularity = entry
            .get("granularity")
            .and_then(|v| v.as_table())
            .with_context(|| format!("{id} 没写 granularity"))?;
        let kind = if let Some(rms) = granularity
            .get("rms_at_1")
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
        {
            let gross = granularity.get("rms_basis").and_then(toml::Value::as_str) == Some("gross");
            Kind::Visual { rms, gross }
        } else if granularity.contains_key("template") {
            continue;
        } else {
            Kind::StatusM(status_m_curves(
                &datasheets.join(sheet).join("granularity.csv"),
            )?)
        };
        out.push(Target {
            negative: id.to_string(),
            datasheet: sheet.to_string(),
            kind,
        });
    }
    Ok(out)
}

/// 手册颗粒度图的三条密度、三条 σ 合成三条 [净密度, σ]（密度减去自己的最低点，按横轴致密取样，只取
/// 密度上升的段）。
fn status_m_curves(path: &Path) -> Result<[Curve; 3]> {
    const SAMPLES: usize = 1024;
    let curves =
        read_csv(&std::fs::read_to_string(path).with_context(|| format!("读 {}", path.display()))?)
            .with_context(|| format!("解析 {}", path.display()))?;
    let get = |name: String| {
        curves
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p.clone())
            .with_context(|| format!("{} 没有 {name}", path.display()))
    };
    let mut out: [Curve; 3] = Default::default();
    for (slot, layer) in out.iter_mut().zip(["red", "green", "blue"]) {
        let density = get(format!("density_{layer}"))?;
        let sigma = get(format!("granularity_{layer}"))?;
        let x0 = density[0][0].max(sigma[0][0]);
        let x1 = density[density.len() - 1][0].min(sigma[sigma.len() - 1][0]);
        let minimum = density.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        for i in 0..=SAMPLES {
            let x = x0 + (x1 - x0) * i as f64 / SAMPLES as f64;
            let net = at(&density, x) - minimum;
            if slot.last().is_none_or(|last| net > last[0] + 1e-6) {
                slot.push([net, at(&sigma, x)]);
            }
        }
    }
    Ok(out)
}

fn dyes(stock: &FilmStock) -> Dyes {
    if stock.kind.is_bw_negative() {
        // 黑白（第 22.6 节）：三层相同，“染料”是中性的银；只让第 0 层带一个平坦的密度，视觉密度就正好
        // 是净银密度 d。
        return Dyes {
            dye: [[1.0; COUNT], [0.0; COUNT], [0.0; COUNT]],
            dmin: [0.0; COUNT],
        };
    }
    Dyes {
        dye: stock.dye,
        dmin: stock.dmin.unwrap_or([0.0; COUNT]),
    }
}

/// 净密度（每个光谱乘积各一个）。
fn net_densities(products: &[Spectrum; 3], dyes: &Dyes, c: [f64; 3]) -> [f64; 3] {
    let density = |c| integral_densities(products, &spectral_density(&dyes.dmin, &dyes.dye, c));
    let base = density([0.0; 3]);
    let d = density(c);
    std::array::from_fn(|k| d[k] - base[k])
}

/// 中灰曲线上第一个满足 `net(c) ≥ target` 的地方的 lg H（相邻两点线性插值）；反转片反向遍历（从高曝光 c = 0 起）。
fn gray_at(pair: &Pair, net: impl Fn([f64; 3]) -> f64, target: f64) -> Option<f64> {
    let curve = &pair.model.negative_curve;
    let last = (curve.values.len() - 1) as f64;
    let x = |n: usize| curve.range[0] + (curve.range[1] - curve.range[0]) * n as f64 / last;
    if pair.negative.kind.is_reversal() {
        let mut previous: Option<(usize, f64)> = None;
        for (n, &c) in curve.values.iter().enumerate().rev() {
            let d = net(c);
            if let Some((n0, d0)) = previous
                && d0 <= target
                && target <= d
                && d > d0
            {
                return Some(x(n0) + (x(n) - x(n0)) * (target - d0) / (d - d0));
            }
            previous = Some((n, d));
        }
        return None;
    }
    let mut previous: Option<f64> = None;
    for (n, &c) in curve.values.iter().enumerate() {
        let d = net(c);
        if let Some(d0) = previous
            && d0 <= target
            && target <= d
            && d > d0
        {
            return Some(x(n - 1) + (x(n) - x(n - 1)) * (target - d0) / (d - d0));
        }
        previous = Some(d);
    }
    None
}

fn mean_std(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
    (mean, variance.sqrt())
}

/// 引擎渲染一块 lg H 处的均匀灰（负片染料量）。
fn render_gray(pair: &Pair, size: Size, log_h: f64) -> Vec<[f64; 3]> {
    let model = &pair.model;
    let gray = 0.18 * 10f64.powf(log_h - model.log_h_ref);
    // 均匀的灰上散射、光晕、DIR 都是恒等，关掉省时间。
    let params = FilmParams {
        halation: 0.0,
        dir: 0.0,
        ..FilmParams::default()
    };
    let pixels = vec![[gray; 3]; size.pixels() as usize];
    trace_negative_image(model, &params, size, &pixels).c_out
}

/// 48 μm 圆孔径读数：按三个光谱乘积读密度，三个通道的净密度均值与 48 μm 圆孔径 σ。
struct Reading {
    density: [f64; 3],
    sigma: [f64; 3],
}

fn read_gray(pair: &Pair, products: &[Spectrum; 3], log_h: f64) -> Reading {
    let dyes = dyes(&pair.negative);
    let g = &pair.model.granularity;
    let px_um = spatial::pixel_um(SIZE, Frame::F135);
    let (side, weights) = aperture_weights(g.aperture_um / px_um);
    let expected =
        aperture_window_factor(g.aperture_um, g.cloud_diameter_um, px_um, side, &weights);
    let image = render_gray(pair, SIZE, log_h);
    let (w, h) = (SIZE.width as usize, SIZE.height as usize);
    let mut densities = Vec::new();
    for y in (0..=h - side).step_by(side) {
        for x in (0..=w - side).step_by(side) {
            // 按微密度计光学定义在光透射率域面积平均各染料层透射率 10^{-c_k}，再取 -log10 回到有效染料量。
            let mut trans = [0.0; 3];
            for (i, &weight) in weights.iter().enumerate() {
                if weight == 0.0 {
                    continue;
                }
                let c = image[(y + i / side) * w + x + i % side];
                for k in 0..3 {
                    trans[k] += weight * 10f64.powf(-c[k]);
                }
            }
            let c_eff = trans.map(|t| -t.max(1e-12).log10());
            densities.push(net_densities(products, &dyes, c_eff));
        }
    }
    let column = |k: usize| mean_std(&densities.iter().map(|v| v[k]).collect::<Vec<_>>());
    Reading {
        density: std::array::from_fn(|k| column(k).0),
        sigma: std::array::from_fn(|k| column(k).1 / expected),
    }
}

/// 像素离散网格（像素边长 `px_um`）与 48 μm 圆孔径核叠加后，相对连续 48 μm 圆孔径的理论标准差比值。
fn aperture_window_factor(
    aperture_um: f64,
    cloud_diameter_um: f64,
    px_um: f64,
    side: usize,
    weights: &[f64],
) -> f64 {
    let lags: Vec<f64> = (0..side)
        .map(|m| spatial::grain_covariance(cloud_diameter_um, px_um, m))
        .collect();
    let mut variance = 0.0;
    for (i, a) in weights.iter().enumerate().filter(|(_, w)| **w != 0.0) {
        for (j, b) in weights.iter().enumerate().filter(|(_, w)| **w != 0.0) {
            variance +=
                a * b * lags[(i % side).abs_diff(j % side)] * lags[(i / side).abs_diff(j / side)];
        }
    }
    let reference = spatial::grain_aperture_variance(aperture_um, cloud_diameter_um);
    (variance / reference).sqrt()
}

/// 圆孔径落在像素网格上的面积覆盖权重（边长 `side`，归一），圆心在中间那个像素的中心。
fn aperture_weights(diameter_px: f64) -> (usize, Vec<f64>) {
    const SUB: usize = 24;
    let radius = 0.5 * diameter_px;
    let reach = (radius - 0.5).ceil().max(0.0) as usize;
    let side = 2 * reach + 1;
    let mut weights = vec![0.0; side * side];
    for (i, w) in weights.iter_mut().enumerate() {
        let (px, py) = ((i % side) as f64, (i / side) as f64);
        for s in 0..SUB * SUB {
            let x = px - reach as f64 - 0.5 + ((s % SUB) as f64 + 0.5) / SUB as f64;
            let y = py - reach as f64 - 0.5 + ((s / SUB) as f64 + 0.5) / SUB as f64;
            if x.hypot(y) <= radius {
                *w += 1.0;
            }
        }
    }
    let total: f64 = weights.iter().sum();
    for w in &mut weights {
        *w /= total;
    }
    (side, weights)
}

/// 在一个像素尺度上真的用圆孔径量：三个通道的 σ，和模型在同样的网格、权重下该量到手册的几倍。
fn read_apertures(
    pair: &Pair,
    products: &[Spectrum; 3],
    log_h: f64,
    size: Size,
) -> ([f64; 3], f64) {
    let dyes = dyes(&pair.negative);
    let g = &pair.model.granularity;
    let px_um = spatial::pixel_um(size, Frame::F135);
    let (side, weights) = aperture_weights(g.aperture_um / px_um);
    let image = render_gray(pair, size, log_h);
    let (w, h) = (size.width as usize, size.height as usize);
    let mut readings = Vec::new();
    for y in (0..=h - side).step_by(side) {
        for x in (0..=w - side).step_by(side) {
            let mut trans = [0.0; 3];
            for (i, &weight) in weights.iter().enumerate() {
                if weight == 0.0 {
                    continue;
                }
                let c = image[(y + i / side) * w + x + i % side];
                for k in 0..3 {
                    trans[k] += weight * 10f64.powf(-c[k]);
                }
            }
            let c_eff = trans.map(|t| -t.max(1e-12).log10());
            readings.push(net_densities(products, &dyes, c_eff));
        }
    }
    let sigma =
        std::array::from_fn(|k| mean_std(&readings.iter().map(|v| v[k]).collect::<Vec<_>>()).1);
    let expected =
        aperture_window_factor(g.aperture_um, g.cloud_diameter_um, px_um, side, &weights);
    (sigma, expected)
}

/// 一块灰在各个像素尺度上用孔径量的 σ：记下引擎 ÷ 手册、模型该有的比值，返回最大的相对差。
fn check_apertures(
    values: &mut BTreeMap<String, f64>,
    pair: &Pair,
    products: &[Spectrum; 3],
    log_h: f64,
    sheet: [f64; 3],
) -> f64 {
    // 每个尺度一个线程（各自渲染一张图），只为快，结果和顺序无关。
    let readings = std::thread::scope(|scope| {
        let handles = APERTURE_SCALES.map(|(width, height)| {
            let size = Size::new(width, height);
            scope.spawn(move || (size, read_apertures(pair, products, log_h, size)))
        });
        handles.map(|handle| handle.join().expect("渲染灰块"))
    });
    let mut worst: f64 = 0.0;
    for (size, (sigma, expected)) in readings {
        let px_um = spatial::pixel_um(size, Frame::F135);
        // 三个通道合在一起（均方根）：一个尺度一个数。
        let ratio = ((0..3).map(|k| (sigma[k] / sheet[k]).powi(2)).sum::<f64>() / 3.0).sqrt();
        values.insert(format!("aperture_{px_um:.2}um"), ratio);
        values.insert(format!("aperture_{px_um:.2}um_model"), expected);
        let mut record = |difference: f64| {
            worst = if difference.is_nan() {
                f64::NAN
            } else {
                worst.max(difference)
            };
        };
        record((ratio / expected - 1.0).abs());
        if px_um <= DIRECT_PIXEL_UM {
            record((ratio - 1.0).abs());
        }
    }
    worst
}

pub fn check(pair: &Pair, target: &Target) -> Outcome {
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    let mut max_relative: f64 = 0.0;
    let mut max_aperture = f64::NAN;
    let dyes = dyes(&pair.negative);
    let mut record = |values: &mut BTreeMap<String, f64>, name: &str, engine: f64, sheet: f64| {
        let relative = (engine / sheet - 1.0).abs();
        max_relative = if relative.is_nan() {
            f64::NAN
        } else {
            max_relative.max(relative)
        };
        values.insert(format!("{name}_engine"), 1000.0 * engine);
        values.insert(format!("{name}_datasheet"), 1000.0 * sheet);
    };
    let title = match &target.kind {
        Kind::StatusM(curves) => {
            let products = spectral::products(&STATUS_M);
            for net in NET_DENSITIES {
                let Some(log_h) = gray_at(pair, |c| net_densities(&products, &dyes, c)[1], net)
                else {
                    record(&mut values, &format!("net{net}"), f64::NAN, f64::NAN);
                    continue;
                };
                let reading = read_gray(pair, &products, log_h);
                for (k, layer) in ["red", "green", "blue"].iter().enumerate() {
                    let name = format!("{layer}_{net}");
                    record(
                        &mut values,
                        &name,
                        reading.sigma[k],
                        at(&curves[k], reading.density[k]),
                    );
                }
                if net == 1.0 {
                    let sheet = std::array::from_fn(|k| at(&curves[k], reading.density[k]));
                    max_aperture = check_apertures(&mut values, pair, &products, log_h, sheet);
                }
            }
            format!(
                "负片的颗粒度：引擎的 Status M σ（×1000，48 μm 圆孔径实测）对手册 {}（绿层净密度 {NET_DENSITIES:?} 处的灰）",
                target.datasheet
            )
        }
        Kind::Visual { rms, gross } => {
            let products = [visual_product(); 3];
            let target_net = if *gross {
                let dmin_g = pair.negative.characteristic[1]
                    .iter()
                    .map(|p| p[1])
                    .fold(f64::INFINITY, f64::min);
                1.0 - dmin_g
            } else {
                1.0
            };
            let c = if pair.negative.kind.is_reversal() {
                at_visual_density(
                    &dyes,
                    pair.model.negative_curve.values.iter().rev(),
                    target_net,
                )
            } else {
                at_visual_density(&dyes, pair.model.negative_curve.values.iter(), target_net)
            };
            match (
                c,
                gray_at(pair, |c| net_densities(&products, &dyes, c)[0], target_net),
            ) {
                (Some(_), Some(log_h)) => {
                    let reading = read_gray(pair, &products, log_h);
                    record(&mut values, "visual", reading.sigma[0], rms / 1000.0);
                    max_aperture =
                        check_apertures(&mut values, pair, &products, log_h, [rms / 1000.0; 3]);
                }
                _ => record(&mut values, "visual", f64::NAN, f64::NAN),
            }
            if pair.negative.kind.is_reversal() {
                format!(
                    "反转片的颗粒度：引擎的视觉密度 σ（×1000，48 μm 圆孔径实测，视觉净密度 {target_net:.3} 处的灰）对手册 {} 的单个 RMS（Siedentopf 平方根模型，D-39）",
                    target.datasheet
                )
            } else {
                format!(
                    "负片的颗粒度：引擎的视觉密度 σ（×1000，48 μm 圆孔径实测，视觉净密度 1.0 处的灰）对手册 {} 的单个 RMS（按视觉密度理解是推断，D-35 补充）",
                    target.datasheet
                )
            }
        }
    };
    let mut all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    all.push(("max_relative", max_relative));
    all.push(("max_aperture", max_aperture));
    Outcome {
        check: "negative_granularity",
        subject: target.negative.clone(),
        title,
        passed: max_relative <= MAX_RELATIVE && max_aperture <= MAX_APERTURE,
        limit: format!(
            "基准 48 μm 圆孔径实测的最大相对差 ≤ {:.0}%；跨 7 尺度用 48 μm 圆孔径量，对模型（{DIRECT_PIXEL_UM} μm/px 以下也对手册）≤ {:.0}%",
            100.0 * MAX_RELATIVE,
            100.0 * MAX_APERTURE
        ),
        measured: measured(&all),
        notes: vec![
            "aperture_*um：在那个像素尺度的渲染图上真的用 48 μm 圆孔径平均后量的 σ ÷ 手册（三个通道的均方根，净密度 1.0 的灰）；*_model 是“白噪声 ⊗ 高斯染料云 ⊗ 像素面积”在同一张网格上该有的比值（像素是面积平均，粗的尺度上本来就小于 1）。"
                .into(),
        ],
    }
}

/// 规格第 25.3 节（Phase 3 / D-35 补充，方案 3B）：全库 16 款彩色负片在净视觉密度 1.0 处的等效
/// 48 μm 视觉 RMS（×1000）跨品牌一致性检查，防 1.77×–2.41× 断层回归。
pub fn cross_brand_granularity(pairs: &[Pair]) -> Outcome {
    use spektrum_core::film::reference::granularity_lookup;

    let vis_w = visual_product();
    let mut seen = BTreeMap::<String, f64>::new();
    for pair in pairs {
        if pair.negative.kind != spektrum_core::film::StockKind::Negative {
            continue;
        }
        if seen.contains_key(&pair.negative.id) {
            continue;
        }
        let d = dyes(&pair.negative);
        let Some(c0) = at_visual_density(&d, pair.model.negative_curve.values.iter(), 1.0) else {
            continue;
        };
        let spec = spectral_density(&d.dmin, &d.dye, c0);
        let den: f64 = (0..COUNT).map(|i| vis_w[i] * 10f64.powf(-spec[i])).sum();
        let grad: [f64; 3] = std::array::from_fn(|j| {
            (0..COUNT)
                .map(|i| vis_w[i] * 10f64.powf(-spec[i]) * d.dye[j][i])
                .sum::<f64>()
                / den
        });
        let sig = granularity_lookup(&pair.model.granularity, c0);
        let vis_rms = (0..3)
            .map(|j| (grad[j] * sig[j]).powi(2))
            .sum::<f64>()
            .sqrt()
            * 1000.0;
        seen.insert(pair.negative.id.clone(), vis_rms);
    }

    let get = |id: &str| seen.get(id).copied().unwrap_or(f64::NAN);
    let portra400_over_pro400h = get("kodak-portra-400") / get("fujicolor-pro-400h");
    let ultramax400_over_superia400 = get("kodak-ultramax-400") / get("fujicolor-superia-xtra-400");
    let portra160_over_pro160s = get("kodak-portra-160") / get("fujicolor-pro-160s");

    let within = |r: f64| (0.65..=1.45).contains(&r);
    let monotonic = get("kodak-ektar-100") < get("kodak-portra-160")
        && get("kodak-portra-160") < get("kodak-portra-400")
        && get("kodak-portra-400") < get("kodak-portra-800")
        && get("kodak-gold-200") < get("kodak-ultramax-400")
        && get("fujicolor-pro-160s") < get("fujicolor-pro-400h")
        && get("kodak-vision3-50d") < get("kodak-vision3-250d")
        && get("kodak-vision3-250d") < get("kodak-vision3-500t");

    let passed = within(portra400_over_pro400h)
        && within(ultramax400_over_superia400)
        && within(portra160_over_pro160s)
        && monotonic;

    let mut entries: Vec<(String, f64)> = seen
        .iter()
        .map(|(k, v)| (format!("vis_rms_{}", k.replace('-', "_")), *v))
        .collect();
    entries.push((
        "ratio_portra400_over_pro400h".into(),
        portra400_over_pro400h,
    ));
    entries.push((
        "ratio_ultramax400_over_superia400".into(),
        ultramax400_over_superia400,
    ));
    entries.push((
        "ratio_portra160_over_pro160s".into(),
        portra160_over_pro160s,
    ));
    let refs: Vec<(&str, f64)> = entries.iter().map(|(k, v)| (k.as_str(), *v)).collect();

    Outcome {
        check: "cross_brand_granularity",
        subject: "all-color-negatives".into(),
        title: "跨品牌颗粒锚点一致性：16 款彩色负片净视觉密度 1.0 等效 48 μm 视觉 RMS（×1000）与同速跨品牌比值（规格第 25.3 节，D-35 补充）".into(),
        passed,
        limit: "同速跨品牌比值 ∈ [0.65, 1.45] 且各系列随标称感光度单调递增".into(),
        measured: measured(&refs),
        notes: vec![
            "维持 template_pgi = 34.0 经验锚点（无官方双标文献桥，D-35 补充 / 方案 3B）；经第 1 批富士视觉密度换算与 Phase 2 色罩抵消后，同速跨品牌比值收口至摄影常识区间。".into(),
        ],
    }
}
