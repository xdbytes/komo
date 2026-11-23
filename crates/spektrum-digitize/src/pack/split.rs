//! 染料拆分：手册只给了中灰和最小密度时，用模板拆成青、品、黄三条（胶片模型规格第 12.1 节，D-31）。

use anyhow::{Result, bail};

use super::{Curve, at};
use spektrum_core::film::spectral::{self, COUNT, Spectrum};

/// 拆分的结果。
pub struct Split {
    /// 拆出的三条（青、品、黄），网格上，已经补齐（第 4 步），还没有峰值归一（就是中灰里的那一份）。
    pub dyes: [Spectrum; 3],
    /// 拟合的参数：每条 (a_j, δ_j)，δ 的单位是 μm⁻¹。
    pub params: [[f64; 2]; 3],
    /// 按比例分配前，中灰拟合的均方根残差（密度）。
    pub rms: f64,
    /// 范围 [λ_a, λ_b] 在网格上的下标。
    pub range: [usize; 2],
    /// λ_b 处的分配系数 d_j(λ_b) / d̂_j(λ_b)。
    pub ratio_at_end: [f64; 3],
}

/// 第 2 步：平移后的模板 d̂_j(λ) = a · T(λ′)，1/λ′ = 1/λ − δ（λ 用 μm）。模板范围外取端点值。
pub fn warped(template: &Curve, a: f64, delta: f64, lambda: f64) -> f64 {
    let shifted = 1000.0 / (1000.0 / lambda - delta);
    a * at(template, shifted)
}

/// 规格 12.1：`neutral`、`dmin` 是手册的中灰和最小密度，`templates` 是模板的三条染料（青、品、黄）。
pub fn split(neutral: &Curve, dmin: &Curve, templates: &[Curve; 3]) -> Result<Split> {
    // 第 1 步：画出的范围里每 5 nm 取 R = N − D_min。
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

    // 第 2 步：六个参数 (a_j, δ_j) 最小二乘，初值 a = 0.6、δ = 0。
    let model = |p: &[f64], lambda: f64| -> [f64; 3] {
        std::array::from_fn(|j| warped(&templates[j], p[2 * j], p[2 * j + 1], lambda))
    };
    let residuals = |p: &[f64]| -> Vec<f64> {
        indices
            .iter()
            .zip(&target)
            .map(|(&i, &t)| model(p, spectral::lambda(i)).iter().sum::<f64>() - t)
            .collect()
    };
    let p = levenberg_marquardt(vec![0.6, 0.0, 0.6, 0.0, 0.6, 0.0], &residuals, 500);
    let fit = residuals(&p);
    let rms = (fit.iter().map(|r| r * r).sum::<f64>() / fit.len() as f64).sqrt();

    // 第 3 步：范围里按比例分配；第 4 步：范围外补齐。
    let hat: Vec<[f64; 3]> = (0..COUNT).map(|i| model(&p, spectral::lambda(i))).collect();
    let mut dyes = [[0.0; COUNT]; 3];
    for (&i, &t) in indices.iter().zip(&target) {
        let sum: f64 = hat[i].iter().sum();
        if sum.abs() < 1e-12 {
            bail!("{} nm 处模板的和为 0，没法按比例分配", spectral::lambda(i));
        }
        for j in 0..3 {
            dyes[j][i] = hat[i][j] * t / sum;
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
    Ok(Split {
        dyes,
        params: std::array::from_fn(|j| [p[2 * j], p[2 * j + 1]]),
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
