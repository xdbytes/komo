//! 颗粒度曲线（胶片模型规格第 19.4 节、film-data.md 第 3.1 节）：把手册的 Status M 颗粒度换成染料量的
//! 颗粒度，以及单个视觉密度颗粒度的换算。
//!
//! 引擎的颗粒加在负片的染料量 c 上（三层各自独立的噪声），手册给的是密度计读出的积分密度的噪声。密度计
//! 的每个通道看到的是三层染料加在一起的，所以先由密度反解染料量，再用雅可比把密度的方差分回三层。

use anyhow::{Context, Result, bail};
use spektrum_core::densitometry::STATUS_M;
use spektrum_core::film::reference::curve_lookup;
use spektrum_core::film::spectral::{self, Spectrum};
use spektrum_core::film::{FilmModel, integral_densities, invert, spectral_density};

use super::{Curve, at};
use crate::chain::solve3;

/// 写进胶片包的每条颗粒度曲线的点数。
const SAMPLES: usize = 32;
/// 沿中灰取样的点数（换算在这些点上做）。
const NEUTRAL_SAMPLES: usize = 512;

/// 引擎里大面积中灰的染料量，按染料量曲线的节点 `s` 排（胶片模型规格第 21.1 节）：场景的灰在第 k 层落在
/// `s + δ_k`。反转片三层锚点不同时三层的 lg H 跟着错开；别的种类 δ = 0，原样是曲线的节点值。
pub fn gray_line(model: &FilmModel) -> Vec<[f64; 3]> {
    let curve = &model.negative_curve;
    if model.layer_shift == [0.0; 3] {
        return curve.values.clone();
    }
    let last = (curve.values.len() - 1) as f64;
    let [x0, x1] = curve.range;
    (0..curve.values.len())
        .map(|n| {
            let s = x0 + (x1 - x0) * n as f64 / last;
            curve_lookup(curve, std::array::from_fn(|k| s + model.layer_shift[k]))
        })
        .collect()
}

/// 一款负片的三种染料（峰值归一）和最小密度。
#[derive(Clone, Debug)]
pub struct Dyes {
    pub dye: [Spectrum; 3],
    pub dmin: Spectrum,
}

/// 沿中灰的一个点：染料量和它的标准差（48 μm 孔径）。
#[derive(Clone, Copy, Debug)]
pub struct Neutral {
    pub c: [f64; 3],
    pub sigma: [f64; 3],
}

/// 光谱乘积 `product`（Status M 的一个通道，或视觉）的净积分密度对染料量的偏导：
/// ∂D/∂c_j = Σ Π 10^(−D) d_j / Σ Π 10^(−D)。
pub fn density_gradient(product: &Spectrum, dyes: &Dyes, c: [f64; 3]) -> [f64; 3] {
    let density = spectral_density(&dyes.dmin, &dyes.dye, c);
    let weight: Spectrum = std::array::from_fn(|i| product[i] * 10f64.powf(-density[i]));
    let total: f64 = weight.iter().sum();
    std::array::from_fn(|j| {
        weight
            .iter()
            .zip(&dyes.dye[j])
            .map(|(w, d)| w * d)
            .sum::<f64>()
            / total
    })
}

/// 视觉密度的光谱乘积（ISO 5-3 的 Visual density：CIE 标准光源 A × 光谱光视效率 V(λ)）：2856 K 黑体乘
/// CIE 1931 ȳ，只用形状。
pub fn visual_product() -> Spectrum {
    let light = spectral::blackbody(2856.0);
    let cmf = spectral::cmf();
    std::array::from_fn(|i| light[i] * cmf[i][1])
}

/// 视觉净密度（减去最小密度自己的）。
pub fn visual_net_density(dyes: &Dyes, c: [f64; 3]) -> f64 {
    let product = visual_product();
    let density =
        |c| integral_densities(&[product; 3], &spectral_density(&dyes.dmin, &dyes.dye, c))[0];
    density(c) - density([0.0; 3])
}

/// 三层染料量各有独立的噪声 `sigma` 时视觉密度的标准差。
pub fn visual_sigma(dyes: &Dyes, c: [f64; 3], sigma: [f64; 3]) -> f64 {
    let g = density_gradient(&visual_product(), dyes, c);
    (0..3)
        .map(|j| (g[j] * sigma[j]).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// Status M 的净密度和 σ → 染料量和染料量的 σ。反解同 L2（规格第 11.2 节），从 `init` 开始；雅可比
/// J_kj = ∂D_M,k/∂c_j；三层颗粒独立时 σ_M,k² = Σ_j J_kj² σ_c,j²，解这个线性方程。解出负的方差说明数据和
/// “三层独立”对不上，报错，不夹成 0。
pub fn from_status_m(
    dyes: &Dyes,
    net: [f64; 3],
    sigma_m: [f64; 3],
    init: [f64; 3],
) -> Result<Neutral> {
    let products = spectral::products(&STATUS_M);
    let c = invert(&products, &dyes.dye, &dyes.dmin, net, init)
        .with_context(|| format!("Status M 净密度 {net:.3?} 反解不出染料量"))?;
    let squared: [[f64; 3]; 3] =
        std::array::from_fn(|k| density_gradient(&products[k], dyes, c).map(|g| g * g));
    let variance = solve3(squared, sigma_m.map(|s| s * s)).context("密度对染料量的雅可比奇异")?;
    for (j, v) in variance.iter().enumerate() {
        if v.is_nan() || *v < 0.0 {
            bail!(
                "净密度 {net:.3?}、σ_M = {:.3?} × 10⁻³ 处解出第 {j} 层染料量的方差 {v:.3e} < 0：和三层颗粒独立对不上",
                sigma_m.map(|s| 1e3 * s)
            );
        }
    }
    Ok(Neutral {
        c,
        sigma: variance.map(f64::sqrt),
    })
}

/// 手册颗粒度图（同横轴上的三条 Status M 密度和三条 48 μm σD）沿中灰换成染料量和染料量的 σ（密度减去自己
/// 的最低点，见 [`from_status_m`]）。
pub fn neutral(
    dyes: &Dyes,
    density_curves: &[Curve; 3],
    sigma_curves: &[Curve; 3],
) -> Result<Vec<Neutral>> {
    let curves = || density_curves.iter().chain(sigma_curves);
    let x0 = curves().map(|c| c[0][0]).fold(f64::MIN, f64::max);
    let x1 = curves().map(|c| c[c.len() - 1][0]).fold(f64::MAX, f64::min);
    if x0.is_nan() || x1.is_nan() || x1 <= x0 {
        bail!("颗粒度图的各条曲线横轴没有重叠区间");
    }
    let minimum = density_curves
        .clone()
        .map(|c| c.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min));
    let mut out: Vec<Neutral> = Vec::with_capacity(NEUTRAL_SAMPLES + 1);
    for i in 0..=NEUTRAL_SAMPLES {
        let x = x0 + (x1 - x0) * i as f64 / NEUTRAL_SAMPLES as f64;
        let net: [f64; 3] = std::array::from_fn(|k| at(&density_curves[k], x) - minimum[k]);
        let sigma_m: [f64; 3] = std::array::from_fn(|k| at(&sigma_curves[k], x));
        let init = out.last().map_or([0.0; 3], |n| n.c);
        out.push(
            from_status_m(dyes, net, sigma_m, init)
                .with_context(|| format!("颗粒度图的横轴 {x:.3} 处"))?,
        );
    }
    Ok(out)
}

/// 沿中灰的染料量和 σ → 每层一条 `[染料量, σ_c]` 折线（染料量等间隔 32 点，σ 乘 `scale`）。趾部染料量
/// 不是严格递增的几个点跳过。
pub fn curves(neutral: &[Neutral], scale: f64) -> Result<[Curve; 3]> {
    let mut out: [Curve; 3] = Default::default();
    for (k, slot) in out.iter_mut().enumerate() {
        let mut table: Curve = Vec::with_capacity(neutral.len() + 1);
        for n in neutral {
            let c = n.c[k].max(0.0);
            if table.last().is_none_or(|last| c > last[0] + 1e-6) {
                table.push([c, n.sigma[k] * scale]);
            }
        }
        if table.len() < 2 {
            bail!("颗粒度曲线第 {k} 层的染料量没有上升段");
        }
        if table[0][0] > 0.0 {
            table.insert(0, [0.0, table[0][1]]);
        }
        let max = table[table.len() - 1][0];
        *slot = (0..SAMPLES)
            .map(|i| {
                let c = max * i as f64 / (SAMPLES - 1) as f64;
                [(c * 1e5).round() / 1e5, (at(&table, c) * 1e6).round() / 1e6]
            })
            .collect();
    }
    Ok(out)
}

/// 沿中灰（染料量递增的一串点）找视觉净密度 = `target` 的地方，线性插值；找不到时 `None`。
pub fn at_visual_density<'a>(
    dyes: &Dyes,
    points: impl Iterator<Item = &'a [f64; 3]>,
    target: f64,
) -> Option<[f64; 3]> {
    let mut previous: Option<([f64; 3], f64)> = None;
    for &c in points {
        let d = visual_net_density(dyes, c);
        if let Some((c0, d0)) = previous
            && d0 <= target
            && target <= d
            && d > d0
        {
            let t = (target - d0) / (d - d0);
            return Some(std::array::from_fn(|j| c0[j] + t * (c[j] - c0[j])));
        }
        previous = Some((c, d));
    }
    None
}

/// 每层的 σ_c（折线插值，范围外取端点值，同引擎）。
pub fn sigma_at(curves: &[Curve; 3], c: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| at(&curves[k], c[k]))
}

/// 规格 21.4（D-39）：反转片 Siedentopf 平方根颗粒度模型 `σ_{c,j}(c_j) = k · √(max(c_j, 0))`，
/// 沿中灰在目标视觉净密度 `target_net` 处令视觉密度标准差精确等于 `rms / 1000`，再按平方加密网格
/// `c_i = c_max,j · (i / 31)²`（32 点）输出三层 `[染料量, σ_c]` 折线。
/// 返回 `(三层曲线, 标定点染料量 c*, 共享系数 k)`。
pub fn siedentopf_reversal<'a>(
    dyes: &Dyes,
    neutral_increasing: impl Iterator<Item = &'a [f64; 3]> + Clone,
    target_net: f64,
    rms: f64,
) -> Result<([Curve; 3], [f64; 3], f64)> {
    let c_star = at_visual_density(dyes, neutral_increasing.clone(), target_net)
        .with_context(|| format!("反转片中灰到不了视觉净密度 {target_net:.3}"))?;
    let g = density_gradient(&visual_product(), dyes, c_star);
    let denom: f64 = (0..3)
        .map(|j| g[j] * g[j] * c_star[j].max(0.0))
        .sum::<f64>()
        .sqrt();
    if !denom.is_finite() || denom <= 1e-12 {
        bail!("反转片颗粒度标定点视觉密度梯度奇异（c* = {c_star:.3?}）");
    }
    let k = (rms / 1000.0) / denom;
    let mut c_max = [0.0f64; 3];
    for c in neutral_increasing {
        for j in 0..3 {
            c_max[j] = c_max[j].max(c[j]);
        }
    }
    let curves: [Curve; 3] = std::array::from_fn(|j| {
        let hi = c_max[j].max(1.0);
        (0..SAMPLES)
            .map(|i| {
                let frac = i as f64 / (SAMPLES - 1) as f64;
                let c = hi * frac * frac;
                let sigma = k * c.sqrt();
                [(c * 1e5).round() / 1e5, (sigma * 1e6).round() / 1e6]
            })
            .collect()
    });
    Ok((curves, c_star, k))
}
