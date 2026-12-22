//! 胶片包格式第 2 版的空间参数离线拟合（MTF → Frieser 散射半径 + Nelson DIR 化学扩散）与 Print Grain
//! Index 的换算（`docs/specs/film-model.md` 第 19 节、`docs/specs/film-data.md` 第 3.1 节）。颗粒度曲线
//! 的换算在 `grain.rs`。

use std::f64::consts::PI;

use anyhow::{Result, bail};

use super::Curve;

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
fn refine(
    curve: &Curve,
    start: (f64, f64, f64),
    sigma_fixed: bool,
    sigma_min: f64,
) -> (f64, f64, f64, f64) {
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
                candidates.push((r, a, (s - ds).max(sigma_min)));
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
/// 若曲线本身无超 100% 化学过冲（如富士 Reala 500D 单调递减 CTF），同反转片走物理化学扩散下界
/// σ ≥ 15 μm 并允许 `a_dir = 0`，避免 `σ ≈ 3 μm` 与光学散射半径共线抵消产生非物理伪解。
pub fn fit_channel_mtf(curve: &Curve) -> Result<ChannelMtfFit> {
    let has_overshoot = curve.iter().any(|&[_, y]| y > 100.0);
    if has_overshoot {
        fit_channel_mtf_bounded(curve, SIGMA_RANGE_UM.0, false)
    } else {
        fit_channel_mtf_bounded(curve, 15.0, true)
    }
}

/// 反转片单层 MTF 拟合：部分反转片（如 Ektachrome E100 / Astia 100F）MTF 无明显超 100% 化学过冲，
/// 若允许 σ 小至 3–10 μm（与光学散射半径 r 同量级），优化器会产生“虚高 r + 超窄高频高增益 a_dir 抵消”
/// 的非物理共线性伪解；限定物理化学扩散下界 σ ≥ 15 μm（与现有 16 款负片实测范围 15–126 μm 一致），
/// 并在最优 a_dir = 0（无过冲、σ 不可辨识）时以 25 μm 作为层间扩散默认尺度。
pub fn fit_channel_mtf_reversal(curve: &Curve) -> Result<ChannelMtfFit> {
    fit_channel_mtf_bounded(curve, 15.0, true)
}

fn fit_channel_mtf_bounded(
    curve: &Curve,
    sigma_min: f64,
    allow_zero_overshoot: bool,
) -> Result<ChannelMtfFit> {
    if curve.len() < 4 {
        bail!("MTF 曲线点数太少（{}）", curve.len());
    }
    let mut best = (4.0f64, 0.15f64, 25.0f64.max(sigma_min), f64::INFINITY);
    // 粗网格搜索覆盖全部合理物理范围：r ∈ [1.5, 12.0] μm, a ∈ [0.0, 0.6], σ ∈ [max(8, sigma_min), 60] μm。
    for ir in 0..=21 {
        let r = 1.5 + ir as f64 * 0.5;
        for ia in 0..=15 {
            let a = ia as f64 * 0.04;
            for is in 0..=13 {
                let s = (8.0 + is as f64 * 4.0).max(sigma_min);
                let e = mtf_rmse(curve, r, a, s);
                if e < best.3 {
                    best = (r, a, s, e);
                }
            }
        }
    }
    let (r, a, s, e) = refine(curve, (best.0, best.1, best.2), false, sigma_min);
    let edge = |v: f64, lo: f64, hi: f64| v <= lo * (1.0 + 1e-9) || v >= hi * (1.0 - 1e-9);
    if edge(r, SCATTER_RANGE_UM.0, SCATTER_RANGE_UM.1) {
        bail!("MTF 拟合的散射半径 {r:.2} μm 落在搜索边界上（{SCATTER_RANGE_UM:?}）");
    }
    if a >= A_DIR_MAX * (1.0 - 1e-9) {
        bail!("MTF 拟合的 DIR 增益 {a:.3} 落在搜索上界 {A_DIR_MAX} 上");
    }
    if allow_zero_overshoot && a <= 1e-6 {
        // 无化学过冲（a_dir = 0），MTF 曲线不含 σ 信息，取典型化学扩散尺度 25 μm 供层间项使用。
        return Ok(ChannelMtfFit {
            scatter_um: (r * 100.0).round() / 100.0,
            dir_sigma_um: 25.0,
            a_dir: 0.0,
            rmse: e,
            sigma_lower_bound_only: true,
        });
    }
    // σ 趋于无穷的极限：化学 MTF 在全部频率上都是 1 + a。
    let (_, _, _, e_inf) = refine(curve, (r, a, SIGMA_RANGE_UM.1), true, sigma_min);
    let (r, a, s, e, lower_bound_only) = if e_inf <= e + SIGMA_TOLERANCE {
        let target = e + SIGMA_TOLERANCE;
        let (mut lo, mut hi) = (sigma_min, SIGMA_RANGE_UM.1);
        let mut at_hi = refine(curve, (r, a, hi), true, sigma_min);
        for _ in 0..40 {
            let mid = (lo * hi).sqrt();
            let trial = refine(curve, (at_hi.0, at_hi.1, mid), true, sigma_min);
            if trial.3 <= target {
                hi = mid;
                at_hi = trial;
            } else {
                lo = mid;
            }
        }
        (at_hi.0, at_hi.1, hi, at_hi.3, true)
    } else {
        if edge(s, sigma_min, SIGMA_RANGE_UM.1) {
            bail!(
                "MTF 拟合的化学扩散 σ {s:.1} μm 落在搜索边界上（({sigma_min}, {})）",
                SIGMA_RANGE_UM.1
            );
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

/// 引擎解耦 DIR + 前向中性补偿模型（胶片模型规格第 24.2 节）在中性正弦靶下第 `j` 层的
/// 小信号 MTF（百分点）：
/// 对角自抑制 `A_jj` 经高斯扩散核 `G_j(f) = exp(−2π²σ_j²f²)` 作用在 `r̄_j` 上；非对角层间项
/// `A_jk (k≠j)` 与富士第 4 青感捐助层 `B_j` 作用于局域释放率 `r_k`、`r_CL`（CL 复用绿层光学散射）。
/// 记中灰正常曝光点处的释放斜率 `β_k = |dr_k/dx|`（释放量 r = a），小信号线性化得
/// M_j(f) = 100 · [m_opt,j·(1 + A_jj β_j (1 − G_j)) + Σ_{k≠j} A_jk β_k (m_opt,j − m_opt,k) + B_j β_CL (m_opt,j − m_opt,G)]。
/// 与 Frieser × Nelson 手册公式形式完全一致，无分母 `(1 − Σ Aγ)` 耦合畸变。
#[allow(clippy::too_many_arguments)]
pub fn engine_mtf(
    f: f64,
    j: usize,
    scatter_um: [f64; 3],
    row: [f64; 3],
    beta: [f64; 3],
    sigma_um: [f64; 3],
    donor_weight: f64,
    beta_cl: f64,
) -> f64 {
    let m_opt = scatter_um.map(|r| {
        let x = 2.0 * PI * r * 1e-3 * f;
        1.0 / (1.0 + x * x)
    });
    let s_mm = sigma_um[j] * 1e-3;
    let g_j = (-2.0 * PI * PI * s_mm * s_mm * f * f).exp();
    let mut resp = m_opt[j] * (1.0 + row[j] * beta[j] * (1.0 - g_j));
    for k in 0..3 {
        if k != j {
            resp += row[k] * beta[k] * (m_opt[j] - m_opt[k]);
        }
    }
    resp += donor_weight * beta_cl * (m_opt[j] - m_opt[1]);
    100.0 * resp
}

/// 由手册 MTF 拟合出的 DIR 对角项（修订 D-35：仅拟合对角自抑制项，与非对角层间先验及第 4 层彻底解耦）。
#[derive(Clone, Copy, Debug)]
pub struct DirRowFit {
    /// 这一行的抑制系数（对角项由 MTF 拟合，非对角的层间项原样保留）。
    pub row: [f64; 3],
    /// 引擎 MTF 对手册 MTF 的均方根（百分点）。
    pub rmse: f64,
}

/// 第 j 行：给定三层散射半径、各层 σ、中灰正常曝光点处的释放斜率 `β_k = |dr_k/dx|`、
/// 非对角层间项与第 4 青感层耦合 `(donor_weight, beta_cl)`，最小二乘拟合对角自抑制项 `A_jj ≥ 0`
/// 使 [`engine_mtf`] 贴合手册的这条 MTF；非对角层间项与第 4 层项原样保留、绝不缩减。
#[allow(clippy::too_many_arguments)]
pub fn fit_dir_row(
    curve: &Curve,
    j: usize,
    scatter_um: [f64; 3],
    interlayer: [f64; 3],
    beta: [f64; 3],
    sigma_um: [f64; 3],
    donor_weight: f64,
    beta_cl: f64,
) -> Result<DirRowFit> {
    let with_diag = |d: f64| {
        let mut row = interlayer;
        row[j] = d;
        row
    };
    let rmse_of = |row: [f64; 3]| {
        let sum: f64 = curve
            .iter()
            .map(|&[f, y]| {
                (engine_mtf(f, j, scatter_um, row, beta, sigma_um, donor_weight, beta_cl) - y)
                    .powi(2)
            })
            .sum();
        (sum / curve.len() as f64).sqrt()
    };
    let diag_hi = 3.0 / beta[j].max(0.05);
    let n = 400;
    let mut best = (0.0, rmse_of(with_diag(0.0)));
    for k in 1..=n {
        let v = diag_hi * f64::from(k) / f64::from(n);
        let e = rmse_of(with_diag(v));
        if e < best.1 {
            best = (v, e);
        }
    }
    let mut step = diag_hi / f64::from(n);
    for _ in 0..30 {
        step *= 0.5;
        for v in [(best.0 - step).max(0.0), (best.0 + step).min(diag_hi)] {
            let e = rmse_of(with_diag(v));
            if e + 1e-12 < best.1 {
                best = (v, e);
            }
        }
    }
    let d_round = (best.0 * 1e4).round() / 1e4;
    let row = with_diag(d_round);
    Ok(DirRowFit {
        row,
        rmse: rmse_of(row),
    })
}

/// 三层散射半径连同层间项重新拟合（胶片模型规格第 24.2 节，D-54）：层间项按局域释放作用，各层散射不同时会
/// 改变 MTF。从逐层单独拟合的 `start` 出发做坐标下降，步长 0.32 → 0.01 μm，半径取 0.01 μm、不小于 0.5 μm；
/// 每一步的对角项由 [`fit_dir_row`] 给出，目标是三层均方根的平方和。扩散 σ 不变。
pub fn fit_scatter(
    curves: &[Curve; 3],
    start: [f64; 3],
    interlayer: [[f64; 3]; 3],
    beta: [f64; 3],
    sigma_um: [f64; 3],
    donor_weights: [f64; 3],
    beta_cl: f64,
) -> Result<[f64; 3]> {
    const FIRST_STEP: f64 = 0.32;
    const LAST_STEP: f64 = 0.01;
    const MIN_RADIUS: f64 = 0.5;
    /// 改进小于它就不动，免得在平坦处漂移。
    const MIN_GAIN: f64 = 1e-4;
    let cost = |scatter: [f64; 3]| -> Result<f64> {
        let mut sum = 0.0;
        for j in 0..3 {
            sum += fit_dir_row(
                &curves[j],
                j,
                scatter,
                interlayer[j],
                beta,
                sigma_um,
                donor_weights[j],
                beta_cl,
            )?
            .rmse
            .powi(2);
        }
        Ok(sum)
    };
    let mut best = (start, cost(start)?);
    let mut step = FIRST_STEP;
    while step > 0.9 * LAST_STEP {
        let mut improved = false;
        for k in 0..3 {
            for delta in [-step, step] {
                let mut scatter = best.0;
                scatter[k] = ((scatter[k] + delta) * 100.0).round() / 100.0;
                if scatter[k] < MIN_RADIUS {
                    continue;
                }
                let e = cost(scatter)?;
                if e < best.1 - MIN_GAIN {
                    best = (scatter, e);
                    improved = true;
                }
            }
        }
        if !improved {
            step *= 0.5;
        }
    }
    Ok(best.0)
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

/// 拟合反转片红、绿、蓝三层 MTF（物理扩散下界 σ ≥ 15 μm，避免无过冲曲线的高频共线性伪解）。
pub fn fit_mtf_reversal(curves: &[Curve; 3]) -> Result<MtfFit> {
    Ok(MtfFit {
        channels: [
            fit_channel_mtf_reversal(&curves[0])?,
            fit_channel_mtf_reversal(&curves[1])?,
            fit_channel_mtf_reversal(&curves[2])?,
        ],
    })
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
