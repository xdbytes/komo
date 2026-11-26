//! 染料拆分：手册只给了中灰和最小密度时，结合 C-41 有色成色剂（橘色色罩）副吸收抵消物理模型，
//! 从本款手册自有的 `dmin` 与中灰光谱联合拆出净青、品、黄三条染料（胶片模型规格第 12、24.1 节，修订 D-31）。

use anyhow::{Result, bail};

use super::{Curve, at};
use spektrum_core::densitometry::STATUS_M;
use spektrum_core::film::spectral::{self, COUNT, Spectrum};

/// 有色成色剂红橙/黄分账常数（规格第 24.1 节，Hunt §15.3）。
const CYAN_BLUE_SHARE: f64 = 0.25;
const MASK_SPLIT_NM: f64 = 495.0;
const MASK_SPLIT_WIDTH_NM: f64 = 12.0;
/// 中灰有色成色剂消耗系数上界：保证最高密度 c_max 处消耗率 ≤ 100%，不跌破底雾。
const THETA_MAX: f64 = 0.38;
/// ISO Status M 副吸收抵消正则权重（C→G, C→B, M→B）。
const REG_WEIGHTS: [f64; 3] = [2.5, 1.25, 2.5];

/// 拆分的结果。
pub struct Split {
    /// 拆出的净染料三条（青、品、黄），网格上，已扣除中灰消耗的色罩并补齐，还没有峰值归一（中灰里之和严格等于 N − D_min）。
    pub dyes: [Spectrum; 3],
    /// 拟合的模板参数：每条 (a_j, δ_j)，δ 的单位是 μm⁻¹。
    pub params: [[f64; 2]; 3],
    /// 拟合的中灰有色成色剂消耗系数 [θ_C, θ_M]。
    pub theta: [f64; 2],
    /// 从 dmin 红端 [640, 700] nm 提取的非反应性底雾基准 D_fog。
    pub d_fog: f64,
    /// 按比例分配前，中灰光谱拟合的均方根残差（密度，不含副吸收正则项）。
    pub rms: f64,
    /// 范围 [λ_a, λ_b] 在网格上的下标。
    pub range: [usize; 2],
    /// λ_b 处（扣除色罩前）的原料分配系数 d_j^raw(λ_b) / d̂_j(λ_b)。
    pub ratio_at_end: [f64; 3],
}

/// 第 2 步：平移后的模板 d̂_j(λ) = a · T(λ′)，1/λ′ = 1/λ − δ（λ 用 μm）。模板范围外取端点值。
pub fn warped(template: &Curve, a: f64, delta: f64, lambda: f64) -> f64 {
    let shifted = 1000.0 / (1000.0 / lambda - delta);
    a * at(template, shifted)
}

/// 规格第 24.1 节：从最小密度光谱中分离非反应性底雾 D_fog 与短波 UV 吸收剂，
/// 并将净有色成色剂总包络按物理分账权重拆为红橙成色剂 M_C(λ) 与黄成色剂 M_M(λ)（M_C + M_M ≡ M_tot）。
pub fn extract_mask_envelopes(dmin: &Spectrum, lo: usize, hi: usize) -> (f64, Spectrum, Spectrum) {
    let i640 = ((640.0 - 380.0) / 5.0) as usize;
    let i700 = ((700.0 - 380.0) / 5.0) as usize;
    let mut d_fog = f64::INFINITY;
    for &v in &dmin[i640.max(lo)..=i700.min(hi)] {
        d_fog = d_fog.min(v);
    }
    let m_raw: Spectrum = std::array::from_fn(|i| (dmin[i] - d_fog).max(0.0));
    let i430 = ((430.0 - 380.0) / 5.0) as usize;
    let i465 = ((465.0 - 380.0) / 5.0) as usize;
    let mut peak_b = i430.max(lo);
    for i in i430.max(lo)..=i465.min(hi) {
        if m_raw[i] >= m_raw[peak_b] {
            peak_b = i;
        }
    }
    let mut m_tot = m_raw;
    for i in (0..peak_b).rev() {
        m_tot[i] = m_tot[i].min(m_tot[i + 1]);
    }
    let mut m_c = [0.0; COUNT];
    let mut m_m = [0.0; COUNT];
    for i in 0..COUNT {
        let lam = spectral::lambda(i);
        let s = 1.0 / (1.0 + (-(lam - MASK_SPLIT_NM) / MASK_SPLIT_WIDTH_NM).exp());
        let w_c = CYAN_BLUE_SHARE + (1.0 - CYAN_BLUE_SHARE) * s;
        m_c[i] = w_c * m_tot[i];
        m_m[i] = (1.0 - w_c) * m_tot[i];
    }
    (d_fog, m_c, m_m)
}

/// 规格第 12.1、24.1 节（修订 D-31）：`neutral`、`dmin` 是手册的中灰和最小密度，
/// `templates` 是模板的三条染料（青、品、黄）。
pub fn split(neutral: &Curve, dmin: &Curve, templates: &[Curve; 3]) -> Result<Split> {
    // 第 1 步：画出的范围里每 5 nm 取 R = N − D_min，并从 dmin 提取色罩包络 M_C、M_M。
    let first = neutral[0][0].max(dmin[0][0]);
    let last = neutral[neutral.len() - 1][0].min(dmin[dmin.len() - 1][0]);
    let lo = (0..COUNT).find(|&i| spectral::lambda(i) >= first - 1e-9);
    let hi = (0..COUNT)
        .rev()
        .find(|&i| spectral::lambda(i) <= last + 1e-9);
    let (Some(lo), Some(hi)) = (lo, hi) else {
        bail!("中灰和最小密度的范围在网格外");
    };
    if hi < lo + 6 {
        bail!("中灰和最小密度共同的范围太窄");
    }
    let indices: Vec<usize> = (lo..=hi).collect();
    let target: Vec<f64> = indices
        .iter()
        .map(|&i| {
            let lambda = spectral::lambda(i);
            at(neutral, lambda) - at(dmin, lambda)
        })
        .collect();
    let dmin_spec: Spectrum = std::array::from_fn(|i| at(dmin, spectral::lambda(i)));
    let (d_fog, m_c, m_m) = extract_mask_envelopes(&dmin_spec, lo, hi);

    let status_m = spectral::products(&STATUS_M);
    let band_w: [Vec<f64>; 3] = std::array::from_fn(|k| {
        let sum: f64 = indices.iter().map(|&i| status_m[k][i]).sum();
        indices.iter().map(|&i| status_m[k][i] / sum).collect()
    });
    let sigmoid = |u: f64| THETA_MAX / (1.0 + (-u).exp());

    // 第 2 步：8 参数联合最小二乘（6 个模板参数 + 2 个色罩消耗系数 θ_C、θ_M）与 ISO Status M 副吸收正则项。
    let model = |p: &[f64], lambda: f64| -> [f64; 3] {
        std::array::from_fn(|j| warped(&templates[j], p[2 * j], p[2 * j + 1], lambda))
    };
    let residuals = |p: &[f64]| -> Vec<f64> {
        let th_c = sigmoid(p[6]);
        let th_m = sigmoid(p[7]);
        let mut res = Vec::with_capacity(indices.len() + 3);
        let (mut cg, mut cb, mut mb) = (0.0, 0.0, 0.0);
        for (pos, (&i, &t)) in indices.iter().zip(&target).enumerate() {
            let h = model(p, spectral::lambda(i));
            res.push((h[0] + h[1] + h[2]) - (t + th_c * m_c[i] + th_m * m_m[i]));
            let dc = h[0] - th_c * m_c[i];
            let dm = h[1] - th_m * m_m[i];
            cg += band_w[1][pos] * dc;
            cb += band_w[2][pos] * dc;
            mb += band_w[2][pos] * dm;
        }
        res.push(REG_WEIGHTS[0] * cg);
        res.push(REG_WEIGHTS[1] * cb);
        res.push(REG_WEIGHTS[2] * mb);
        res
    };
    let p = levenberg_marquardt(
        vec![0.6, 0.0, 0.6, 0.0, 0.6, 0.0, -1.0, -1.0],
        &residuals,
        500,
    );
    let th_c = sigmoid(p[6]);
    let th_m = sigmoid(p[7]);
    let sq: f64 = indices
        .iter()
        .zip(&target)
        .map(|(&i, &t)| {
            let h = model(&p, spectral::lambda(i));
            let d = (h[0] + h[1] + h[2]) - (t + th_c * m_c[i] + th_m * m_m[i]);
            d * d
        })
        .sum();
    let rms = (sq / indices.len() as f64).sqrt();

    // 第 3 步：范围里对正值原料总量 R_raw 按比例分配；第 4 步：范围外补齐并扣除消耗的有色成色剂。
    let hat: Vec<[f64; 3]> = (0..COUNT).map(|i| model(&p, spectral::lambda(i))).collect();
    let mut dyes = [[0.0; COUNT]; 3];
    for (&i, &t) in indices.iter().zip(&target) {
        let sum: f64 = hat[i].iter().sum();
        if sum.abs() < 1e-12 {
            bail!("{} nm 处模板的和为 0，没法按比例分配", spectral::lambda(i));
        }
        let r_raw = t + th_c * m_c[i] + th_m * m_m[i];
        for j in 0..3 {
            dyes[j][i] = hat[i][j] * r_raw / sum;
        }
    }
    let mut ratio_at_end = [0.0; 3];
    for j in 0..3 {
        ratio_at_end[j] = dyes[j][hi] / hat[hi][j];
        for i in 0..lo {
            dyes[j][i] = dyes[j][lo];
        }
        for i in hi + 1..COUNT {
            dyes[j][i] = if hat[hi][j].abs() < 1e-12 {
                dyes[j][hi]
            } else {
                dyes[j][hi] * hat[i][j] / hat[hi][j]
            };
        }
    }
    for i in 0..COUNT {
        dyes[0][i] -= th_c * m_c[i];
        dyes[1][i] -= th_m * m_m[i];
    }
    for dye in &mut dyes {
        for i in 0..lo {
            dye[i] = dye[lo];
        }
    }
    Ok(Split {
        dyes,
        params: std::array::from_fn(|j| [p[2 * j], p[2 * j + 1]]),
        theta: [th_c, th_m],
        d_fog,
        rms,
        range: [lo, hi],
        ratio_at_end,
    })
}

/// Levenberg–Marquardt，数值雅可比。返回参数。
fn levenberg_marquardt(
    mut p: Vec<f64>,
    residuals: &dyn Fn(&[f64]) -> Vec<f64>,
    iterations: usize,
) -> Vec<f64> {
    let n = p.len();
    let mut r = residuals(&p);
    let mut cost: f64 = r.iter().map(|v| v * v).sum();
    let mut lambda = 1e-3;
    for _ in 0..iterations {
        let m = r.len();
        let mut jacobian = vec![vec![0.0; n]; m];
        for k in 0..n {
            let h = 1e-6 * (1.0 + p[k].abs());
            let mut q = p.clone();
            q[k] += h;
            let rq = residuals(&q);
            for i in 0..m {
                jacobian[i][k] = (rq[i] - r[i]) / h;
            }
        }
        let mut jtj = vec![vec![0.0; n]; n];
        let mut jtr = vec![0.0; n];
        for i in 0..m {
            for a in 0..n {
                jtr[a] += jacobian[i][a] * r[i];
                for b in 0..n {
                    jtj[a][b] += jacobian[i][a] * jacobian[i][b];
                }
            }
        }
        let mut improved = false;
        for _ in 0..10 {
            let mut a = jtj.clone();
            for k in 0..n {
                a[k][k] += lambda * (jtj[k][k] + 1e-12);
            }
            let Some(step) = solve(a, jtr.iter().map(|v| -v).collect()) else {
                lambda *= 10.0;
                continue;
            };
            let q: Vec<f64> = p.iter().zip(&step).map(|(a, b)| a + b).collect();
            let rq = residuals(&q);
            let cq: f64 = rq.iter().map(|v| v * v).sum();
            if cq.is_finite() && cq < cost {
                let relative = (cost - cq) / cost.max(1e-300);
                p = q;
                r = rq;
                cost = cq;
                lambda = (lambda * 0.3).max(1e-12);
                improved = true;
                if relative < 1e-12 {
                    return p;
                }
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    p
}

/// 高斯消元（部分选主元）解 a·x = b；奇异时 `None`。
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let pivot = (col..n).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs()))?;
        if a[pivot][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..n {
            let factor = a[row][col] / a[col][col];
            for k in col..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let sum: f64 = (row + 1..n).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - sum) / a[row][row];
    }
    Some(x)
}
