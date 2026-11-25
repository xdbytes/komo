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
    /// 手册只给出了 σ 的下限（σ 再大拟合也不变好，见 [`SIGMA_TOLERANCE`]），`dir_sigma_um` 取的是
    /// 这个下限。
    pub sigma_lower_bound_only: bool,
}

/// 拟合的搜索范围。最优值落在边界上说明模型或数据有问题，[`fit_channel_mtf`] 报错，不静默接受。
const SCATTER_RANGE_UM: (f64, f64) = (0.5, 25.0);
const A_DIR_MAX: f64 = 1.0;
const SIGMA_RANGE_UM: (f64, f64) = (3.0, 2000.0);

/// σ 只有下限时的取法：取拟合均方根不超过最优值加这么多（MTF 百分点）的最小 σ。富士三款单条
/// visual MTF 在最低频（约 2.5 c/mm）就到 113%–119%，σ 从 120 μm 加到 2000 μm 均方根只再降
/// 0.04–0.13 个点（拟合本身 1.6%–2.6%），数据分辨不出；0.1 个点约是拟合残差的 5%。柯达各款的最优
/// σ 在 17–54 μm，σ 趋于无穷时均方根差 3 个点以上，不受这条影响。
const SIGMA_TOLERANCE: f64 = 0.1;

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

/// 确定性的坐标精化（六轮步长减半，精到 0.05 μm / 0.002 / 0.25 μm）。`sigma_fixed` 时 σ 不动，
/// 只精化 r、a。
fn refine(curve: &Curve, start: (f64, f64, f64), sigma_fixed: bool) -> (f64, f64, f64, f64) {
    let (mut r, mut a, mut s) = start;
    let mut e = mtf_rmse(curve, r, a, s);
    let (mut dr, mut da, mut ds) = (0.5, 0.04, 4.0);
    for _ in 0..6 {
        let mut improved = true;
        while improved {
            improved = false;
            let mut candidates = vec![
                ((r - dr).max(SCATTER_RANGE_UM.0), a, s),
                ((r + dr).min(SCATTER_RANGE_UM.1), a, s),
                (r, (a - da).max(0.0), s),
                (r, (a + da).min(A_DIR_MAX), s),
            ];
            if !sigma_fixed {
                candidates.push((r, a, (s - ds).max(SIGMA_RANGE_UM.0)));
                candidates.push((r, a, (s + ds).min(SIGMA_RANGE_UM.1)));
            }
            for (nr, na, ns) in candidates {
                let ne = mtf_rmse(curve, nr, na, ns);
                if ne + 1e-12 < e {
                    (r, a, s, e) = (nr, na, ns, ne);
                    improved = true;
                }
            }
        }
        dr *= 0.5;
        da *= 0.5;
        ds *= 0.5;
    }
    (r, a, s, e)
}

/// 确定性拟合单层 MTF（粗网格全局搜索 + 多轮步长减半的坐标精化，保证跨平台结果完全一致）。
///
/// 散射半径、增益落在搜索边界上时报错。σ 只有下限（σ 趋于无穷时均方根也不超过最优值加
/// [`SIGMA_TOLERANCE`]）时，取满足这个容差的最小 σ（按对数二分），并标出 `sigma_lower_bound_only`。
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
    let (r, a, s, e) = refine(curve, (best.0, best.1, best.2), false);
    let edge = |v: f64, lo: f64, hi: f64| v <= lo * (1.0 + 1e-9) || v >= hi * (1.0 - 1e-9);
    if edge(r, SCATTER_RANGE_UM.0, SCATTER_RANGE_UM.1) {
        bail!("MTF 拟合的散射半径 {r:.2} μm 落在搜索边界上（{SCATTER_RANGE_UM:?}）");
    }
    if a >= A_DIR_MAX * (1.0 - 1e-9) {
        bail!("MTF 拟合的 DIR 增益 {a:.3} 落在搜索上界 {A_DIR_MAX} 上");
    }
    // σ 趋于无穷的极限：化学 MTF 在全部频率上都是 1 + a。
    let (_, _, _, e_inf) = refine(curve, (r, a, SIGMA_RANGE_UM.1), true);
    let (r, a, s, e, lower_bound_only) = if e_inf <= e + SIGMA_TOLERANCE {
        let target = e + SIGMA_TOLERANCE;
        let (mut lo, mut hi) = (SIGMA_RANGE_UM.0, SIGMA_RANGE_UM.1);
        let mut at_hi = refine(curve, (r, a, hi), true);
        for _ in 0..40 {
            let mid = (lo * hi).sqrt();
            let trial = refine(curve, (at_hi.0, at_hi.1, mid), true);
            if trial.3 <= target {
                hi = mid;
                at_hi = trial;
            } else {
                lo = mid;
            }
        }
        (at_hi.0, at_hi.1, hi, at_hi.3, true)
    } else {
        if edge(s, SIGMA_RANGE_UM.0, SIGMA_RANGE_UM.1) {
            bail!("MTF 拟合的化学扩散 σ {s:.1} μm 落在搜索边界上（{SIGMA_RANGE_UM:?}）");
        }
        (r, a, s, e, false)
    };
    Ok(ChannelMtfFit {
        scatter_um: (r * 100.0).round() / 100.0,
        dir_sigma_um: (s * 10.0).round() / 10.0,
        a_dir: (a * 1000.0).round() / 1000.0,
        rmse: e,
        sigma_lower_bound_only: lower_bound_only,
    })
}

/// 引擎 DIR 模型（胶片模型规格第 19.3 节）在中性正弦靶下的 MTF（百分点），按小信号线性化：
/// c = C_raw(lgH − A·c̄)、c̄ 是 c₀ 的高斯模糊、C_raw′ = γ / (1 − Σ A γ)，于是第 j 层
/// M_j(f) = m_opt(f) · (1 − Σ_i A_ji γ_i G_i(f)) / (1 − Σ_i A_ji γ_i)，G_i(f) = exp(−2π²σ_i²f²)。
/// 只有一个 σ 时就是 [`mtf_model`] 的形式，a = Σ A γ / (1 − Σ A γ)。
pub fn engine_mtf(
    f: f64,
    scatter_um: f64,
    row: [f64; 3],
    gamma: [f64; 3],
    sigma_um: [f64; 3],
) -> f64 {
    let x = 2.0 * PI * scatter_um * 1e-3 * f;
    let m_opt = 1.0 / (1.0 + x * x);
    let total: f64 = (0..3).map(|i| row[i] * gamma[i]).sum();
    let blurred: f64 = (0..3)
        .map(|i| {
            let s_mm = sigma_um[i] * 1e-3;
            row[i] * gamma[i] * (-2.0 * PI * PI * s_mm * s_mm * f * f).exp()
        })
        .sum();
    100.0 * m_opt * (1.0 - blurred) / (1.0 - total)
}

/// 由手册 MTF 拟合出的 DIR 对角项（D-35：“σ_dir 和对角抑制项由手册 MTF 拟合”）。
#[derive(Clone, Copy, Debug)]
pub struct DirRowFit {
    /// 这一行的抑制系数（对角项是拟合的，非对角项是层间串色的手写值，不够时整体缩小）。
    pub row: [f64; 3],
    /// 非对角项缩小的比例（1 = 没缩）：手写的层间项单独就超过手册 MTF 允许的增益时，对角项取 0，
    /// 改拟合这一行非对角项的比例。
    pub interlayer_scale: f64,
    /// 引擎 MTF 对手册 MTF 的均方根（百分点）。
    pub rmse: f64,
}

/// 第 j 行：给定散射半径、各层 σ、各层中灰处染料量对 lg H 的斜率 γ 和层间项，最小二乘拟合
/// 对角项使 [`engine_mtf`] 贴合手册的这条 MTF。行和 Σ A γ 限制在 0.9 以下（再大反推曲线会不单调）。
pub fn fit_dir_row(
    curve: &Curve,
    j: usize,
    scatter_um: f64,
    interlayer: [f64; 3],
    gamma: [f64; 3],
    sigma_um: [f64; 3],
) -> Result<DirRowFit> {
    const MAX_ROW_GAIN: f64 = 0.9;
    let rmse_of = |row: [f64; 3]| {
        let sum: f64 = curve
            .iter()
            .map(|&[f, y]| (engine_mtf(f, scatter_um, row, gamma, sigma_um) - y).powi(2))
            .sum();
        (sum / curve.len() as f64).sqrt()
    };
    // 一维的确定性搜索：等分扫一遍，再在最好的格子两边逐步缩小。
    let search = |hi: f64, make: &dyn Fn(f64) -> [f64; 3]| -> (f64, f64) {
        let n = 400;
        let mut best = (0.0, rmse_of(make(0.0)));
        for k in 1..=n {
            let v = hi * f64::from(k) / f64::from(n);
            let e = rmse_of(make(v));
            if e < best.1 {
                best = (v, e);
            }
        }
        let mut step = hi / f64::from(n);
        for _ in 0..30 {
            step *= 0.5;
            for v in [(best.0 - step).max(0.0), (best.0 + step).min(hi)] {
                let e = rmse_of(make(v));
                if e + 1e-12 < best.1 {
                    best = (v, e);
                }
            }
        }
        best
    };
    let off: f64 = (0..3)
        .filter(|&i| i != j)
        .map(|i| interlayer[i] * gamma[i])
        .sum();
    if off >= MAX_ROW_GAIN {
        bail!("第 {j} 行的层间项太大（Σ A γ = {off:.3}）");
    }
    let with_diag = |d: f64| {
        let mut row = interlayer;
        row[j] = d;
        row
    };
    let (d, _) = search((MAX_ROW_GAIN - off) / gamma[j], &with_diag);
    if d > 0.0 {
        let row = with_diag((d * 1e4).round() / 1e4);
        return Ok(DirRowFit {
            row,
            interlayer_scale: 1.0,
            rmse: rmse_of(row),
        });
    }
    // 对角取 0 还嫌增益大：缩层间项。
    let scaled = |s: f64| interlayer.map(|v| v * s);
    let (s, _) = search(1.0, &scaled);
    let s = (s * 1e4).round() / 1e4;
    let row = scaled(s).map(|v| (v * 1e4).round() / 1e4);
    Ok(DirRowFit {
        row,
        interlayer_scale: s,
        rmse: rmse_of(row),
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

// ---------------------------------------------------------------------------
// Print Grain Index → 颗粒度的相对大小
// ---------------------------------------------------------------------------

/// 柯达的放大倍率表：同一款胶片在不同放大倍率下印片的 Print Grain Index（4×6、8×10、16×20 英寸
/// 印片，14 英寸观看）。“Less than 25” 不用；4×5 英寸页片是另外的产品，不用。
///
/// - Kodak Publication E-58《Print Grain Index — An Assessment of Print Graininess from Color
///   Negative Films》，2000 年 7 月，第 5 页（135：4.4X、8.8X、17.8X；120：2.6X、4.4X、8.8X）。
///   取自 <https://125px.com/docs/techpubs/kodak/e58-2000_07.pdf>，SHA-256 4afbb47274e3266f4c3f8ede7b103fbc9178ce883fd613d2a19624a1575810af。
/// - Kodak Publication E-182《KODAK Pro Films》，1997 年 2 月，第 7 页（同样的两张表）。
///   取自 <https://125px.com/docs/unsorted/kodak/e182.pdf>，SHA-256 a967040499e9358a918891bf8c329012961d5464017ced2321a36dcc127955ac。
///
/// E-58 第 2–3 页：负片颗粒度和印片颗粒度是线性关系；感觉到的颗粒感和颗粒度的对数成正比。同一款
/// 胶片放大倍率翻倍，14 英寸看到的印片颗粒度也翻倍，所以这些表给出 PGI 和 lg 颗粒度的关系
/// （2026-11-25 项目所有者同意改用，替换原来没有出处的“4 PGI ≈ 6.5%”，D-35 补充）。同一款在
/// 135、120 两张表里同一倍率的数相同的只记一次。
const PGI_TABLES: &[(&str, &[(f64, f64)])] = &[
    // E-58，2000 年 7 月
    (
        "E-58 Portra 160NC",
        &[(4.4, 30.0), (8.8, 52.0), (17.8, 81.0)],
    ),
    (
        "E-58 Portra 160VC",
        &[(4.4, 33.0), (8.8, 55.0), (17.8, 84.0)],
    ),
    (
        "E-58 Portra 400NC",
        &[(2.6, 29.0), (4.4, 41.0), (8.8, 62.0), (17.8, 92.0)],
    ),
    (
        "E-58 Portra 400VC",
        &[(2.6, 31.0), (4.4, 43.0), (8.8, 64.0), (17.8, 94.0)],
    ),
    (
        "E-58 Portra 800",
        &[(2.6, 38.0), (4.4, 50.0), (8.8, 72.0), (17.8, 101.0)],
    ),
    (
        "E-58 Portra 100T",
        &[(4.4, 33.0), (8.8, 55.0), (17.8, 84.0)],
    ),
    ("E-58 Supra 100", &[(4.4, 27.0), (8.8, 49.0), (17.8, 78.0)]),
    ("E-58 Supra 400", &[(4.4, 36.0), (8.8, 58.0), (17.8, 87.0)]),
    ("E-58 Supra 800", &[(4.4, 50.0), (8.8, 72.0), (17.8, 101.0)]),
    // E-182，1997 年 2 月（Pro 400 的 120 表在 4.4X、8.8X 比 135 表各高 1，两组都记）
    ("E-182 Pro 100", &[(4.4, 36.0), (8.8, 56.0), (17.8, 86.0)]),
    (
        "E-182 Pro 400",
        &[
            (4.4, 42.0),
            (8.8, 63.0),
            (17.8, 93.0),
            (2.6, 30.0),
            (4.4, 43.0),
            (8.8, 64.0),
        ],
    ),
    (
        "E-182 Pro 400 MC",
        &[(4.4, 37.0), (8.8, 58.0), (17.8, 88.0)],
    ),
    (
        "E-182 Pro 1000",
        &[(2.6, 46.0), (4.4, 57.0), (8.8, 78.0), (17.8, 107.0)],
    ),
    ("E-182 Pro 100T", &[(4.4, 35.0), (8.8, 55.0)]),
];

/// 135 底片印成各尺寸的放大倍率（E-58、E-182 的表头）。
pub fn print_magnification_135(print: &str) -> Result<f64> {
    Ok(match print {
        "4x6" => 4.4,
        "8x10" => 8.8,
        "16x20" => 17.8,
        other => bail!("认不得的印片尺寸 “{other}”（4x6、8x10、16x20）"),
    })
}

/// PGI 和颗粒度的共同曲线：PGI = a + b·u + c·u²，u = log2(放大倍率) + s，s 是各款胶片自己的
/// 颗粒度（log2，差一个共同的常数）。
#[derive(Clone, Copy, Debug)]
pub struct PgiCurve {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    /// 拟合的均方根残差（PGI）。
    pub rms: f64,
    /// 表里 PGI 的范围：超出这个范围就是外推，不用。
    pub range: [f64; 2],
}

impl PgiCurve {
    /// 用 [`PGI_TABLES`] 拟合（确定性的交替最小二乘：固定各款的 s 时 a、b、c 是线性的；固定 a、b、c
    /// 时每款的 s 用牛顿法）。第一款的 s 固定为 0（曲线只差一个平移，相对大小不受影响）。
    pub fn fit() -> Self {
        let n = PGI_TABLES.len();
        let mut s = vec![0.0; n];
        let (mut a, mut b, mut c) = (0.0, 21.0, 0.0);
        // 初值：每款按每翻一倍 21 PGI 对齐到第一款。
        let mean = |pts: &[(f64, f64)]| {
            let k = pts.len() as f64;
            (
                pts.iter().map(|p| p.0.log2()).sum::<f64>() / k,
                pts.iter().map(|p| p.1).sum::<f64>() / k,
            )
        };
        let (u0, p0) = mean(PGI_TABLES[0].1);
        for (f, (_, pts)) in PGI_TABLES.iter().enumerate().skip(1) {
            let (u, p) = mean(pts);
            s[f] = (p - p0) / b - (u - u0);
        }
        for _ in 0..500 {
            let mut cols = vec![Vec::new(), Vec::new(), Vec::new()];
            let mut target = Vec::new();
            for (f, (_, pts)) in PGI_TABLES.iter().enumerate() {
                for &(m, p) in *pts {
                    let u = m.log2() + s[f];
                    cols[0].push(1.0);
                    cols[1].push(u);
                    cols[2].push(u * u);
                    target.push(p);
                }
            }
            let abc = crate::check::least_squares(&cols, &target).expect("PGI 表的正规方程可解");
            (a, b, c) = (abc[0], abc[1], abc[2]);
            let mut moved: f64 = 0.0;
            for (f, (_, pts)) in PGI_TABLES.iter().enumerate().skip(1) {
                for _ in 0..20 {
                    let (mut g1, mut g2) = (0.0, 0.0);
                    for &(m, p) in *pts {
                        let u = m.log2() + s[f];
                        let r = a + b * u + c * u * u - p;
                        let d = b + 2.0 * c * u;
                        g1 += r * d;
                        g2 += d * d + r * 2.0 * c;
                    }
                    let step = g1 / g2;
                    s[f] -= step;
                    moved = moved.max(step.abs());
                }
            }
            if moved < 1e-13 {
                break;
            }
        }
        let mut sum = 0.0;
        let mut count = 0.0;
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        for (f, (_, pts)) in PGI_TABLES.iter().enumerate() {
            for &(m, p) in *pts {
                let u = m.log2() + s[f];
                sum += (a + b * u + c * u * u - p).powi(2);
                count += 1.0;
                range = [range[0].min(p), range[1].max(p)];
            }
        }
        Self {
            a,
            b,
            c,
            rms: (sum / count).sqrt(),
            range,
        }
    }

    /// 曲线上 PGI = `pgi` 处的 u。
    fn u(&self, pgi: f64) -> f64 {
        if self.c.abs() < 1e-12 {
            return (pgi - self.a) / self.b;
        }
        (-self.b + (self.b * self.b + 4.0 * self.c * (pgi - self.a)).sqrt()) / (2.0 * self.c)
    }

    /// PGI = `pgi` 处颗粒度每翻一倍对应多少 PGI（曲线的局部斜率）。
    pub fn pgi_per_doubling(&self, pgi: f64) -> f64 {
        self.b + 2.0 * self.c * self.u(pgi)
    }

    /// 135 底片印成 `print` 时 PGI 为 `pgi` 的胶片，相对印成 `template_print` 时 PGI 为
    /// `template_pgi` 的胶片的颗粒度倍数（同样的测量孔径下）。PGI 超出表的范围时报错。
    pub fn ratio(
        &self,
        pgi: f64,
        print: &str,
        template_pgi: f64,
        template_print: &str,
    ) -> Result<f64> {
        for value in [pgi, template_pgi] {
            if value < self.range[0] || value > self.range[1] {
                bail!(
                    "PGI {value} 超出柯达放大倍率表的范围 {:?}，换算不了（可以改用别的印片尺寸的值）",
                    self.range
                );
            }
        }
        let v = self.u(pgi) - print_magnification_135(print)?.log2();
        let v_t = self.u(template_pgi) - print_magnification_135(template_print)?.log2();
        Ok(2f64.powf(v - v_t))
    }
}
