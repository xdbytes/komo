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
//! 引擎的颗粒按 Selwyn 定律随像素面积缩放（规格第 19.4 节的 A_eff），这里除以同一个缩放系数折回 48 μm
//! 孔径：查的是染料量和密度计之间的换算，不是像素尺度上的相关。真的用 48 μm 圆孔径在渲染图上平均、再量
//! 的值也记下来（`aperture_*`，只记录）：相关核和像素面积的近似另有偏差。

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use spektrum_core::densitometry::STATUS_M;
use spektrum_core::film::reference::trace_negative_image;
use spektrum_core::film::spectral::{self, Spectrum};
use spektrum_core::film::{FilmParams, FilmStock, integral_densities, spatial, spectral_density};
use spektrum_core::pipeline::Size;

use super::{Outcome, Pair, measured};
use crate::check::read_csv;
use crate::pack::grain::{Dyes, at_visual_density, visual_product};
use crate::pack::{Curve, at};

/// 灰块的净密度（VISION3，绿层 Status M）。
const NET_DENSITIES: [f64; 3] = [0.5, 1.0, 1.5];
/// 灰块的大小（px）：宽 8192 px 是 4500 万像素出图的尺度（4.39 μm/px）。
const SIZE: Size = Size::new(8192, 64);
/// 换成密度的像素：隔这么多个取一个（换一个要积分 81 个波长）。
const SAMPLE_EVERY: usize = 16;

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
    /// 手册的单个 RMS（×1000）。
    Visual(f64),
}

/// 按 `films/stocks.toml` 找每款负片的颗粒度：自己有曲线的、写了 `rms_at_1` 的；只有 PGI 的跳过。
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
        let kind = if let Some(rms) = granularity.get("rms_at_1").and_then(toml::Value::as_float) {
            Kind::Visual(rms)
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
    Dyes {
        dye: stock.dye,
        dmin: stock.dmin.expect("负片的胶片包校验过最小密度"),
    }
}

/// 净密度（每个光谱乘积各一个）。
fn net_densities(products: &[Spectrum; 3], dyes: &Dyes, c: [f64; 3]) -> [f64; 3] {
    let density = |c| integral_densities(products, &spectral_density(&dyes.dmin, &dyes.dye, c));
    let base = density([0.0; 3]);
    let d = density(c);
    std::array::from_fn(|k| d[k] - base[k])
}

/// 中灰曲线上第一个满足 `net(c) ≥ target` 的地方的 lg H（相邻两点线性插值）。
fn gray_at(pair: &Pair, net: impl Fn([f64; 3]) -> f64, target: f64) -> Option<f64> {
    let curve = &pair.model.negative_curve;
    let last = (curve.values.len() - 1) as f64;
    let x = |n: usize| curve.range[0] + (curve.range[1] - curve.range[0]) * n as f64 / last;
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

/// 引擎渲染一块 lg H 处的均匀灰，按三个光谱乘积读密度：三个通道的净密度均值、折回 48 μm 孔径的 σ、
/// 真的用 48 μm 圆孔径量的 σ。
struct Reading {
    density: [f64; 3],
    sigma: [f64; 3],
    aperture: [f64; 3],
}

fn read_gray(pair: &Pair, products: &[Spectrum; 3], log_h: f64) -> Reading {
    let model = &pair.model;
    let gray = 0.18 * 10f64.powf(log_h - model.log_h_ref);
    // 均匀的灰上散射、光晕、DIR 都是恒等，关掉省时间。
    let params = FilmParams {
        halation: 0.0,
        dir: 0.0,
        ..FilmParams::default()
    };
    let pixels = vec![[gray; 3]; SIZE.pixels() as usize];
    let trace = trace_negative_image(model, &params, SIZE, &pixels);
    let dyes = dyes(&pair.negative);
    let g = &model.granularity;
    let px_um = spatial::pixel_um(SIZE);
    let scale = spatial::grain_scale(g.aperture_um, g.cloud_diameter_um, px_um, 1.0);
    let densities: Vec<[f64; 3]> = trace
        .c_out
        .iter()
        .step_by(SAMPLE_EVERY)
        .map(|&c| net_densities(products, &dyes, c))
        .collect();
    // 48 μm 圆孔径：孔里各像素染料量的平均。
    let radius = 0.5 * g.aperture_um / px_um;
    let reach = radius.ceil() as i64;
    let (w, h) = (i64::from(SIZE.width), i64::from(SIZE.height));
    let mut apertures = Vec::new();
    let mut cy = reach;
    while cy + reach < h {
        let mut cx = reach;
        while cx + reach < w {
            let mut sum = [0.0; 3];
            let mut count = 0.0;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    if ((dx * dx + dy * dy) as f64).sqrt() <= radius {
                        let c = trace.c_out[((cy + dy) * w + cx + dx) as usize];
                        for k in 0..3 {
                            sum[k] += c[k];
                        }
                        count += 1.0;
                    }
                }
            }
            apertures.push(net_densities(products, &dyes, sum.map(|v| v / count)));
            cx += 2 * reach;
        }
        cy += 2 * reach;
    }
    let column = |values: &[[f64; 3]], k: usize| -> (f64, f64) {
        mean_std(&values.iter().map(|v| v[k]).collect::<Vec<_>>())
    };
    Reading {
        density: std::array::from_fn(|k| column(&densities, k).0),
        sigma: std::array::from_fn(|k| column(&densities, k).1 / scale),
        aperture: std::array::from_fn(|k| column(&apertures, k).1),
    }
}

pub fn check(pair: &Pair, target: &Target) -> Outcome {
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    let mut max_relative: f64 = 0.0;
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
                    values.insert(format!("{name}_aperture"), 1000.0 * reading.aperture[k]);
                }
            }
            format!(
                "负片的颗粒度：引擎的 Status M σ（×1000，折回 48 μm 孔径）对手册 {}（绿层净密度 {NET_DENSITIES:?} 处的灰）",
                target.datasheet
            )
        }
        Kind::Visual(rms) => {
            let products = [visual_product(); 3];
            let c = at_visual_density(&dyes, pair.model.negative_curve.values.iter(), 1.0);
            match (
                c,
                gray_at(pair, |c| net_densities(&products, &dyes, c)[0], 1.0),
            ) {
                (Some(_), Some(log_h)) => {
                    let reading = read_gray(pair, &products, log_h);
                    record(&mut values, "visual", reading.sigma[0], rms / 1000.0);
                    values.insert("visual_aperture".into(), 1000.0 * reading.aperture[0]);
                }
                _ => record(&mut values, "visual", f64::NAN, f64::NAN),
            }
            format!(
                "负片的颗粒度：引擎的视觉密度 σ（×1000，折回 48 μm 孔径，视觉净密度 1.0 处的灰）对手册 {} 的单个 RMS（按视觉密度理解是推断，D-35 补充）",
                target.datasheet
            )
        }
    };
    let mut all: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    all.push(("max_relative", max_relative));
    Outcome {
        check: "negative_granularity",
        subject: target.negative.clone(),
        title,
        passed: max_relative <= MAX_RELATIVE,
        limit: format!("最大相对差 ≤ {:.0}%", 100.0 * MAX_RELATIVE),
        measured: measured(&all),
        notes: vec![
            "*_aperture：在 4.39 μm/px 的渲染图上真的用 48 μm 圆孔径平均后量的 σ（×1000），只记录。"
                .into(),
        ],
    }
}
