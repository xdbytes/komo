//! 光谱重建（L1 的前半，`docs/specs/film-model.md` 第 4.1 节，D-23）：Jakob & Hanika 2019 的反射率
//! 模型，固定一个亮度切片 α₀ = 0.1（D-28）。
//!
//! - 系数表 3 × 65² 个节点，每个节点三个系数，离线生成后作为数据放进仓库（`jh_coefficients.bin`，
//!   f64 小端，按 [`node_index`] 的顺序）。重新生成要显式运行（同金样图）：
//!   `cargo test -p spektrum-core --release --lib -- --ignored update_jh_coefficients`。
//! - 节点的颜色：最大分量是第 i 个（R、G、B 三个分表），值为 α₀；另两个分量按
//!   (i+1) mod 3、(i+2) mod 3 的顺序是 α₀·u、α₀·v，u、v 在 [0, 1] 上等间隔 65 个（论文算法 2）。
//! - 拟合（[`fit_table`]，只在测试里编译）：系数使反射率在 D65 下的颜色和节点颜色的 CIE76 ΔE 最小
//!   （论文式 1），Levenberg–Marquardt，从中灰节点开始、用相邻节点的解当初值逐个延伸（论文第 3.1 节）。
//! - 建曝光表用的不是这里的光谱本身，而是统计校正以后的（[`super::residual`]，第 4.6 节，D-45）。

use std::sync::OnceLock;

use super::spectral::{self, COUNT, Spectrum};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, mat_inv, mat_vec, rgb_to_xyz,
};

/// 固定的亮度切片：节点颜色的最大分量（D-28）。
pub const ALPHA0: f64 = 0.1;
/// 每个分表每边的节点数（D-28：曝光表 3 × 65²）。
pub const SIZE: usize = 65;
/// 节点总数。
pub const NODES: usize = 3 * SIZE * SIZE;

/// 一个节点的三个系数 (c₀, c₁, c₂)：f(λ) = S(c₀ t² + c₁ t + c₂)，t = (λ − 380 nm) / 400 nm。
pub type Coefficients = [f64; 3];

static TABLE_BYTES: &[u8] = include_bytes!("jh_coefficients.bin");

/// 分表 `table`（最大分量是 R、G、B）里第 `a` 列（u = a / 64）、第 `b` 行（v = b / 64）的节点下标。
pub const fn node_index(table: usize, a: usize, b: usize) -> usize {
    (table * SIZE + b) * SIZE + a
}

/// 节点的颜色（工作空间线性 RGB，最大分量是 α₀）。
pub fn node_color(table: usize, a: usize, b: usize) -> [f64; 3] {
    let step = (SIZE - 1) as f64;
    let mut rgb = [0.0; 3];
    rgb[table] = ALPHA0;
    rgb[(table + 1) % 3] = ALPHA0 * a as f64 / step;
    rgb[(table + 2) % 3] = ALPHA0 * b as f64 / step;
    rgb
}

/// 仓库里的系数表。
pub fn coefficients() -> &'static [Coefficients] {
    static TABLE: OnceLock<Vec<Coefficients>> = OnceLock::new();
    TABLE.get_or_init(|| {
        assert_eq!(
            TABLE_BYTES.len(),
            NODES * 3 * 8,
            "jh_coefficients.bin 的大小不对，重新生成：见 film/jh.rs 开头"
        );
        TABLE_BYTES
            .as_chunks::<24>()
            .0
            .iter()
            .map(|node| {
                std::array::from_fn(|k| {
                    f64::from_le_bytes(node[8 * k..8 * k + 8].try_into().expect("8 字节"))
                })
            })
            .collect()
    })
}

/// 论文式 3：S(x) = 1/2 + x / (2√(1 + x²))。
pub fn sigmoid(x: f64) -> f64 {
    if x.is_infinite() {
        return if x > 0.0 { 1.0 } else { 0.0 };
    }
    0.5 + x / (2.0 * (1.0 + x * x).sqrt())
}

/// 论文式 2：系数 `c` 的反射率在网格上的值。
pub fn reflectance(c: Coefficients) -> Spectrum {
    std::array::from_fn(|i| {
        let t = i as f64 / (COUNT - 1) as f64;
        sigmoid((c[0] * t + c[1]) * t + c[2])
    })
}

/// 全部 3 × 65² 个节点预计算好的反射率光谱（全局常量缓存，避免 26 款相机胶片重复算百万次 `sqrt`）。
pub fn reflectances() -> &'static [Spectrum] {
    static REFLECTANCES: OnceLock<Vec<Spectrum>> = OnceLock::new();
    REFLECTANCES.get_or_init(|| coefficients().iter().map(|&c| reflectance(c)).collect())
}

/// 规格 4.1 的色度约定：反射率在 D65 下的颜色，按 CIE 1931 2°、5 nm 求和。
pub struct Colorimetry {
    /// D65 × x̄、ȳ、z̄ / Σ D65 ȳ：反射率 1 的 Y = 1。
    weights: [Spectrum; 3],
    /// 反射率 1（白）的 XYZ。
    pub white_xyz: [f64; 3],
    /// 工作空间 RGB → XYZ：Rec.2020（D65）的矩阵再按列乘白的 RGB，使 (1, 1, 1) 正好是反射率 1 的
    /// XYZ（第 15 节同样逐通道归一）。
    pub rgb_to_xyz: Mat3,
}

impl Colorimetry {
    pub fn new() -> Self {
        let d65 = spectral::d65();
        let cmf = spectral::cmf();
        let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
        let weights: [Spectrum; 3] =
            std::array::from_fn(|k| std::array::from_fn(|i| d65[i] * cmf[i][k] / norm));
        let white_xyz = weights.map(|w| w.iter().sum());
        let matrix = rgb_to_xyz(REC2020_PRIMARIES, D65);
        let white_rgb = mat_vec(&mat_inv(&matrix), white_xyz);
        let rgb_to_xyz =
            [0, 1, 2].map(|row| [0, 1, 2].map(|col| matrix[row][col] * white_rgb[col]));
        Self {
            weights,
            white_xyz,
            rgb_to_xyz,
        }
    }

    /// 求 XYZ 的三条权重 D65 × x̄、ȳ、z̄ / Σ D65 ȳ（反射率乘上它求和就是 XYZ）。
    pub fn weights(&self) -> &[Spectrum; 3] {
        &self.weights
    }

    /// 反射率 `f` 在 D65 下的 XYZ。
    pub fn xyz(&self, f: &Spectrum) -> [f64; 3] {
        self.weights
            .map(|w| w.iter().zip(f).map(|(w, f)| w * f).sum())
    }

    /// CIELAB（白是反射率 1）。
    pub fn lab(&self, xyz: [f64; 3]) -> [f64; 3] {
        let f = |t: f64| {
            let delta: f64 = 6.0 / 29.0;
            if t > delta.powi(3) {
                t.cbrt()
            } else {
                t / (3.0 * delta * delta) + 4.0 / 29.0
            }
        };
        let [fx, fy, fz] = [0, 1, 2].map(|k| f(xyz[k] / self.white_xyz[k]));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    }

    /// 工作空间颜色的 CIELAB。
    pub fn rgb_lab(&self, rgb: [f64; 3]) -> [f64; 3] {
        self.lab(mat_vec(&self.rgb_to_xyz, rgb))
    }

    /// 系数 `c` 的反射率和颜色 `rgb` 的 CIE76 ΔE（规格 4.1 的往返误差）。
    pub fn round_trip(&self, c: Coefficients, rgb: [f64; 3]) -> f64 {
        let a = self.lab(self.xyz(&reflectance(c)));
        let b = self.rgb_lab(rgb);
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }
}

impl Default for Colorimetry {
    fn default() -> Self {
        Self::new()
    }
}

/// 中灰（三个分量都是 α₀）的系数：平坦的 f = α₀，c₂ = S⁻¹(α₀)。
pub fn gray_coefficients() -> Coefficients {
    // S(x) = y ⇔ x = (2y − 1) / √(1 − (2y − 1)²)。
    let s = 2.0 * ALPHA0 - 1.0;
    [0.0, 0.0, s / (1.0 - s * s).sqrt()]
}

/// 解一个节点：LM 拟合 Lab，从 `init` 开始。返回系数和往返误差（ΔE76）。
#[cfg(test)]
pub fn fit_node(
    colorimetry: &Colorimetry,
    rgb: [f64; 3],
    init: Coefficients,
) -> (Coefficients, f64) {
    let target = colorimetry.rgb_lab(rgb);
    let residual = |c: Coefficients| -> [f64; 3] {
        let lab = colorimetry.lab(colorimetry.xyz(&reflectance(c)));
        [0, 1, 2].map(|k| lab[k] - target[k])
    };
    let norm = |r: [f64; 3]| r.iter().map(|v| v * v).sum::<f64>();
    let mut c = init;
    let mut r = residual(c);
    let mut cost = norm(r);
    let mut lambda = 1e-3;
    for _ in 0..200 {
        if cost < 1e-24 {
            break;
        }
        let mut jacobian = [[0.0; 3]; 3];
        for k in 0..3 {
            let h = 1e-7 * (1.0 + c[k].abs());
            let mut d = c;
            d[k] += h;
            let rd = residual(d);
            for m in 0..3 {
                jacobian[m][k] = (rd[m] - r[m]) / h;
            }
        }
        let mut jtj = [[0.0; 3]; 3];
        let mut jtr = [0.0; 3];
        for m in 0..3 {
            for a in 0..3 {
                jtr[a] += jacobian[m][a] * r[m];
                for b in 0..3 {
                    jtj[a][b] += jacobian[m][a] * jacobian[m][b];
                }
            }
        }
        let mut improved = false;
        for _ in 0..12 {
            let mut a = jtj;
            for k in 0..3 {
                a[k][k] += lambda * (jtj[k][k] + 1e-12);
            }
            let Some(step) = super::linear::solve3(a, jtr) else {
                lambda *= 10.0;
                continue;
            };
            let next = [0, 1, 2].map(|k| c[k] - step[k]);
            let rn = residual(next);
            let cn = norm(rn);
            if cn.is_finite() && cn < cost {
                c = next;
                r = rn;
                cost = cn;
                lambda = (lambda * 0.2).max(1e-15);
                improved = true;
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    (c, cost.sqrt())
}

/// 生成系数表（规格 4.1）：每个分表从中灰节点 (u, v) = (1, 1) 开始，按到它的距离由近到远逐个解，
/// 初值取已经解过的相邻节点里最近的那个。分表相接的边上（两个分量相等，同一个颜色在两个分表里各有
/// 一个节点）以 (i, 64, b) 为准抄到 ((i+1) mod 3, b, 64)，中灰节点取解析解，跨分表时完全相同。
#[cfg(test)]
pub fn fit_table() -> Vec<Coefficients> {
    let colorimetry = Colorimetry::new();
    let last = SIZE - 1;
    let mut table = vec![[f64::NAN; 3]; NODES];
    for t in 0..3 {
        let mut order: Vec<(usize, usize)> = (0..SIZE)
            .flat_map(|b| (0..SIZE).map(move |a| (a, b)))
            .collect();
        order.sort_by_key(|&(a, b)| ((last - a).pow(2) + (last - b).pow(2), a, b));
        let mut solved = vec![false; SIZE * SIZE];
        for (a, b) in order {
            let init = if (a, b) == (last, last) {
                gray_coefficients()
            } else {
                let mut best: Option<(usize, Coefficients)> = None;
                for db in -1i64..=1 {
                    for da in -1i64..=1 {
                        let (na, nb) = (a as i64 + da, b as i64 + db);
                        if na < 0 || nb < 0 || na > last as i64 || nb > last as i64 {
                            continue;
                        }
                        let (na, nb) = (na as usize, nb as usize);
                        if solved[nb * SIZE + na] {
                            let distance = (da * da + db * db) as usize;
                            if best.is_none_or(|(d, _)| distance < d) {
                                best = Some((distance, table[node_index(t, na, nb)]));
                            }
                        }
                    }
                }
                best.expect("按距离排序，总有解过的相邻节点").1
            };
            let (c, _) = fit_node(&colorimetry, node_color(t, a, b), init);
            table[node_index(t, a, b)] = c;
            solved[b * SIZE + a] = true;
        }
    }
    for t in 0..3 {
        for b in 0..SIZE {
            table[node_index((t + 1) % 3, b, last)] = table[node_index(t, last, b)];
        }
    }
    for t in 0..3 {
        table[node_index(t, last, last)] = gray_coefficients();
    }
    table
}

/// 系数表写成 `jh_coefficients.bin` 的字节。
#[cfg(test)]
pub fn table_bytes(table: &[Coefficients]) -> Vec<u8> {
    table
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}
