//! 胶片包格式第 2 版的空间参数离线拟合（MTF → Frieser 散射半径 + Nelson DIR 化学扩散）
//! 与颗粒度曲线提取（`docs/specs/film-model.md` 第 19 节、`docs/specs/film-data.md` 第 3.1 节）。

use std::f64::consts::PI;

use anyhow::{Result, bail};

use super::{Curve, at};

/// 单层 MTF 的离线拟合结果。
#[derive(Clone, Copy, Debug)]
pub struct ChannelMtfFit {
    /// Frieser 指数乳剂散射半径（μm）。
    pub scatter_um: f64,
    /// Nelson 高斯化学扩散标准差（μm）。
    pub dir_sigma_um: f64,
    /// 高频 DIR 增益系数 a_dir。
    pub a_dir: f64,
    /// 拟合均方根误差（MTF 百分点）。
    pub rmse: f64,
}

/// 三层 MTF 拟合结果（红/绿/蓝）。
#[derive(Clone, Copy, Debug)]
pub struct MtfFit {
    pub channels: [ChannelMtfFit; 3],
}

/// Frieser (1955/1960) 指数光学 MTF × Nelson (1971) 高斯化学扩散 MTF 预测（百分点）。
/// `f` 为空间频率（cycles/mm）。
fn mtf_model(f: f64, scatter_um: f64, a_dir: f64, sigma_um: f64) -> f64 {
    let r_mm = scatter_um * 1e-3;
    let s_mm = sigma_um * 1e-3;
    let x = 2.0 * PI * r_mm * f;
    let m_opt = 1.0 / (1.0 + x * x);
    let m_chem = 1.0 + a_dir * (1.0 - (-2.0 * PI * PI * s_mm * s_mm * f * f).exp());
    100.0 * m_opt * m_chem
}

fn mtf_rmse(curve: &Curve, scatter_um: f64, a_dir: f64, sigma_um: f64) -> f64 {
    let sum: f64 = curve
        .iter()
        .map(|&[f, y]| {
            let diff = mtf_model(f, scatter_um, a_dir, sigma_um) - y;
            diff * diff
        })
        .sum();
    (sum / curve.len() as f64).sqrt()
}

/// 确定性拟合单层 MTF（粗网格全局搜索 + 多轮步长减半的坐标精化，保证跨平台结果完全一致）。
pub fn fit_channel_mtf(curve: &Curve) -> Result<ChannelMtfFit> {
    if curve.len() < 4 {
        bail!("MTF 曲线点数太少（{}）", curve.len());
    }
    let mut best = (4.0f64, 0.15f64, 25.0f64, f64::INFINITY);
    // 粗网格搜索覆盖全部合理物理范围：r ∈ [1.5, 12.0] μm, a ∈ [0.0, 0.6], σ ∈ [8.0, 60.0] μm。
    for ir in 0..=21 {
        let r = 1.5 + ir as f64 * 0.5;
        for ia in 0..=15 {
            let a = ia as f64 * 0.04;
            for is in 0..=13 {
                let s = 8.0 + is as f64 * 4.0;
                let e = mtf_rmse(curve, r, a, s);
                if e < best.3 {
                    best = (r, a, s, e);
                }
            }
        }
    }
    // 确定性坐标精化（四轮步长减半），精到 0.05 μm / 0.002 / 0.25 μm。
    let (mut r, mut a, mut s, mut e) = best;
    let (mut dr, mut da, mut ds) = (0.5, 0.04, 4.0);
    for _ in 0..6 {
        let mut improved = true;
        while improved {
            improved = false;
            for &(nr, na, ns) in &[
                ((r - dr).max(0.5), a, s),
                ((r + dr).min(25.0), a, s),
                (r, (a - da).max(0.0), s),
                (r, (a + da).min(1.0), s),
                (r, a, (s - ds).max(3.0)),
                (r, a, (s + ds).min(120.0)),
            ] {
                let ne = mtf_rmse(curve, nr, na, ns);
                if ne + 1e-12 < e {
                    r = nr;
                    a = na;
                    s = ns;
                    e = ne;
                    improved = true;
                }
            }
        }
        dr *= 0.5;
        da *= 0.5;
        ds *= 0.5;
    }
    Ok(ChannelMtfFit {
        scatter_um: (r * 100.0).round() / 100.0,
        dir_sigma_um: (s * 10.0).round() / 10.0,
        a_dir: (a * 1000.0).round() / 1000.0,
        rmse: e,
    })
}

/// 拟合红、绿、蓝三层 MTF。
pub fn fit_mtf(curves: &[Curve; 3]) -> Result<MtfFit> {
    Ok(MtfFit {
        channels: [
            fit_channel_mtf(&curves[0])?,
            fit_channel_mtf(&curves[1])?,
            fit_channel_mtf(&curves[2])?,
        ],
    })
}

/// 将手册颗粒度图（同横轴 `log_relative_exposure` 上的 `density_*` 与 `granularity_*`）
/// 映射为严格递增的 `[净染料密度, sigma_48um]` 折线（32 点），并乘以缩放系数 `scale`。
pub fn extract_granularity(
    density_curves: &[Curve; 3],
    sigma_curves: &[Curve; 3],
    scale: f64,
) -> Result<[Curve; 3]> {
    const SAMPLES: usize = 32;
    let mut out: [Curve; 3] = Default::default();
    for k in 0..3 {
        let dens = &density_curves[k];
        let sig = &sigma_curves[k];
        let x0 = dens[0][0].max(sig[0][0]);
        let x1 = dens[dens.len() - 1][0].min(sig[sig.len() - 1][0]);
        if x1 <= x0 {
            bail!("颗粒度曲线第 {k} 通道的横轴没有重叠区间");
        }
        let d_min = dens.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let d_max = dens.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        let net_max = (d_max - d_min).max(1e-6);

        // 先在 [x0, x1] 上致密采样建立单调非降的 (net_density, sigma) 表，再用等间隔净密度查表。
        let dense_n = 512usize;
        let mut mono: Vec<[f64; 2]> = Vec::with_capacity(dense_n + 1);
        let mut best_d = -1.0f64;
        for i in 0..=dense_n {
            let x = x0 + (x1 - x0) * i as f64 / dense_n as f64;
            let net_d = (at(dens, x) - d_min).max(0.0);
            let s = (at(sig, x) * scale).max(0.0);
            if net_d > best_d + 1e-6 {
                mono.push([net_d, s]);
                best_d = net_d;
            }
        }
        if mono.len() < 2 {
            bail!("颗粒度曲线第 {k} 通道的净密度没有上升段");
        }
        // 确保起点恰好在 0.0。
        if mono[0][0] > 0.0 {
            let first_s = mono[0][1];
            mono.insert(0, [0.0, first_s]);
        }
        let max_d = mono[mono.len() - 1][0].min(net_max);
        let mut resampled = Vec::with_capacity(SAMPLES);
        for i in 0..SAMPLES {
            let d = max_d * i as f64 / (SAMPLES - 1) as f64;
            let s = at(&mono, d);
            resampled.push([(d * 1e5).round() / 1e5, (s * 1e6).round() / 1e6]);
        }
        out[k] = resampled;
    }
    Ok(out)
}

/// Kodak E-58 感知步长换算：每 4 个 PGI 单位 = 1 JND ≈ 6.5% 颗粒度变化。
pub fn pgi_scale(pgi: f64, template_pgi: f64) -> f64 {
    1.065_f64.powf((pgi - template_pgi) / 4.0)
}
