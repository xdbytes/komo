//! 光谱重建（L1 的前半，`docs/specs/film-model.md` 第 4.1 节，D-54）：由工作空间的颜色得到场景光谱，
//! 用对数域的张力样条。
//!
//! 颜色 x = s · x̂（x̂ 的最大分量是 1，亮度 Y），场景光谱是 s · Y · exp(g(λ))，g 是下面问题的唯一解：
//!
//! ```text
//! 最小化  ½ Σ (g[i+1] − g[i])²  +  ½ q Σ (g[i+2] − 2g[i+1] + g[i])²        q = (ℓ / Δλ)²
//! 约束    Σ_i w[k][i] · exp(g[i]) = t[k] / Y        k = X、Y、Z
//! ```
//!
//! w 是 D65 × CIE 1931 2°、按反射率恒为 1 时三项都是 1 归一（[`color_weights`]），t 是 x̂ 的 XYZ、按同一个
//! 白归一。光谱恒为正，和光量严格成比例；中性灰严格平坦。
//!
//! - 节点表 3 × 65²，所有胶片共用，离线生成后作为数据放进仓库（`reconstruct_nodes.bin`，f64 小端，
//!   [`Node`] 的五个量各一段、每段按 [`node_index`] 的顺序）。重新生成要显式运行（同金样图）：
//!   `cargo test -p komo-core --release --lib -- --ignored update_reconstruction_nodes`。
//! - 节点的颜色：最大分量是第 i 个（R、G、B 三个分表），值为 1；另两个分量按 (i+1) mod 3、(i+2) mod 3
//!   的顺序是 u、v，在 [0, 1] 上等间隔 65 个（[`node_color`]）。
//! - 求解（[`solve`]，只在测试里编译）：KKT 方程的牛顿法。

use std::sync::OnceLock;

use super::spectral::{self, COUNT, STEP, Spectrum};

/// 张力样条的尺度 ℓ（nm）：平坦和不弯两项平分的地方，唯一的参数（第 4.2 节）。
pub const TENSION_NM: f64 = 80.0;
/// 目标函数里二阶差分项的权重 q = (ℓ / Δλ)²。
const BENDING: f64 = (TENSION_NM / STEP as f64) * (TENSION_NM / STEP as f64);
/// 节点颜色的分量下限：更小的按它求解，正好是网格的第二条线（第 4.1 节）。
pub const NODE_FLOOR: f64 = 1.0 / (SIZE - 1) as f64;
/// 每个分表每边的节点数（D-28：曝光表 3 × 65²）。
pub const SIZE: usize = 65;
/// 节点总数。
pub const NODES: usize = 3 * SIZE * SIZE;

/// 一个节点：g₀ + ln Y、第一步的斜率 s₀ = g₁ − g₀、三个乘子 λ（除以 Y）。[`spectrum`] 由它递推出光谱。
pub type Node = [f64; 5];

static TABLE_BYTES: &[u8] = include_bytes!("reconstruct_nodes.bin");

/// 分表 `table`（最大分量是 R、G、B）里第 `a` 列（u = a / 64）、第 `b` 行（v = b / 64）的节点下标。
pub const fn node_index(table: usize, a: usize, b: usize) -> usize {
    (table * SIZE + b) * SIZE + a
}

/// 节点的颜色（工作空间线性 RGB，最大分量是 1）。
pub fn node_color(table: usize, a: usize, b: usize) -> [f64; 3] {
    let step = (SIZE - 1) as f64;
    let mut rgb = [0.0; 3];
    rgb[table] = 1.0;
    rgb[(table + 1) % 3] = a as f64 / step;
    rgb[(table + 2) % 3] = b as f64 / step;
    rgb
}

/// 颜色约束的权重 w[k][i]：D65 × x̄、ȳ、z̄，各自按总和归一（反射率恒为 1 时三项都是 1）。
pub fn color_weights() -> [Spectrum; 3] {
    let d65 = spectral::d65();
    let cmf = spectral::cmf();
    std::array::from_fn(|k| {
        let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][k]).sum();
        std::array::from_fn(|i| d65[i] * cmf[i][k] / norm)
    })
}

/// 仓库里的节点表。
pub fn nodes() -> Vec<Node> {
    assert_eq!(
        TABLE_BYTES.len(),
        NODES * size_of::<Node>(),
        "reconstruct_nodes.bin 的大小不对，重新生成：见 film/reconstruct.rs 开头"
    );
    let values = TABLE_BYTES.as_chunks::<8>().0;
    (0..NODES)
        .map(|n| std::array::from_fn(|part| f64::from_le_bytes(values[part * NODES + n])))
        .collect()
}

/// 由节点递推出 81 个波长的光谱（第 4.1 节“节点表”）：驻点方程沿波长逐个走一遍。
pub fn spectrum(weights: &[Spectrum; 3], node: &Node) -> Spectrum {
    let [mut g, mut slope, lx, ly, lz] = *node;
    let (mut force, mut bend) = (0.0, 0.0);
    std::array::from_fn(|i| {
        let value = g.exp();
        force -= value * (weights[0][i] * lx + weights[1][i] * ly + weights[2][i] * lz);
        bend += (slope - force) / BENDING;
        g += slope;
        slope += bend;
        value
    })
}

/// 全部 3 × 65² 个节点的光谱（x̂ 的最大分量是 1），下标同 [`node_index`]。各款胶片的曝光表共用，只展开一次。
pub fn spectra() -> &'static [Spectrum] {
    static SPECTRA: OnceLock<Vec<Spectrum>> = OnceLock::new();
    SPECTRA.get_or_init(|| {
        let weights = color_weights();
        nodes()
            .iter()
            .map(|node| spectrum(&weights, node))
            .collect()
    })
}

/// 单独求解一个颜色（分量 ≥ 0，不全为 0）的结果。
#[cfg(test)]
pub struct Solution {
    /// 场景光谱 Y · exp(g)。
    pub spectrum: Spectrum,
    pub node: Node,
    pub iterations: usize,
    /// 颜色约束的最大残差（按 Y 归一）。
    pub residual: f64,
}

/// 解第 4.1 节的约束最小化：g 和三个乘子 λ 一起用牛顿法，从平坦的 g = 0 开始，每步 |Δg| 不超过 1。
/// 不收敛时 `None`。分量下限 [`NODE_FLOOR`] 由调用方加（[`solve_table`]）。
#[cfg(test)]
pub fn solve(weights: &[Spectrum; 3], rgb: [f64; 3]) -> Option<Solution> {
    use crate::input_transform::reference::{D65, REC2020_PRIMARIES, mat_vec, rgb_to_xyz};

    /// 残差要求：驻点方程和颜色约束的每个分量。
    const TOLERANCE: f64 = 1e-11;
    const ITERATIONS: usize = 60;
    /// 未知数：81 个 g、3 个 λ。
    const SIZE: usize = COUNT + 3;

    let to_xyz = rgb_to_xyz(REC2020_PRIMARIES, D65);
    let (xyz, white) = (mat_vec(&to_xyz, rgb), mat_vec(&to_xyz, [1.0; 3]));
    let y = xyz[1] / white[1];
    let target: [f64; 3] = std::array::from_fn(|k| xyz[k] / white[k] / y);

    // 目标函数的二阶导数：一阶、二阶差分的平方和，带宽 2。
    let mut hessian = [[0.0; COUNT]; COUNT];
    let mut add = |weight: f64, stencil: &[(usize, f64)]| {
        for &(row, a) in stencil {
            for &(col, b) in stencil {
                hessian[row][col] += weight * a * b;
            }
        }
    };
    for i in 0..COUNT - 1 {
        add(1.0, &[(i, -1.0), (i + 1, 1.0)]);
    }
    for i in 0..COUNT - 2 {
        add(BENDING, &[(i, 1.0), (i + 1, -2.0), (i + 2, 1.0)]);
    }

    let mut g = [0.0; COUNT];
    let mut lambda = [0.0; 3];
    for iterations in 0..ITERATIONS {
        let e: Spectrum = g.map(f64::exp);
        let pull: Spectrum =
            std::array::from_fn(|i| e[i] * (0..3).map(|k| weights[k][i] * lambda[k]).sum::<f64>());
        let mut rhs = [0.0; SIZE];
        for i in 0..COUNT {
            let near = i.saturating_sub(2)..(i + 3).min(COUNT);
            rhs[i] = pull[i] - near.map(|j| hessian[i][j] * g[j]).sum::<f64>();
        }
        for k in 0..3 {
            rhs[COUNT + k] = target[k] - (0..COUNT).map(|i| weights[k][i] * e[i]).sum::<f64>();
        }
        if rhs.iter().all(|v| v.abs() < TOLERANCE) {
            let l = lambda.map(|v| v / y);
            return Some(Solution {
                spectrum: e.map(|v| y * v),
                node: [g[0] + y.ln(), g[1] - g[0], l[0], l[1], l[2]],
                iterations,
                residual: rhs[COUNT..].iter().fold(0.0, |m, v| m.max(v.abs())),
            });
        }
        let mut matrix = [[0.0; SIZE]; SIZE];
        for i in 0..COUNT {
            matrix[i][..COUNT].copy_from_slice(&hessian[i]);
            matrix[i][i] -= pull[i];
            for k in 0..3 {
                matrix[i][COUNT + k] = -e[i] * weights[k][i];
                matrix[COUNT + k][i] = e[i] * weights[k][i];
            }
        }
        let step = super::linear::solve(matrix, rhs)?;
        let largest = step[..COUNT].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let scale = if largest > 1.0 { 1.0 / largest } else { 1.0 };
        for i in 0..COUNT {
            g[i] += scale * step[i];
        }
        for k in 0..3 {
            lambda[k] += scale * step[COUNT + k];
        }
    }
    None
}

/// 解出整张节点表：小于 [`NODE_FLOOR`] 的分量按它求解，所以最外一圈节点就是里一圈的值；分表相接的边上
/// 两个分表的节点颜色相同，解也逐位相同。
#[cfg(test)]
pub fn solve_table() -> Vec<Solution> {
    let weights = color_weights();
    (0..NODES)
        .map(|n| {
            let (table, a, b) = (n / (SIZE * SIZE), n % SIZE, n / SIZE % SIZE);
            let rgb = node_color(table, a, b).map(|v| v.max(NODE_FLOOR));
            solve(&weights, rgb).unwrap_or_else(|| panic!("节点 ({table}, {a}, {b}) 没有收敛"))
        })
        .collect()
}

/// 节点表写成 `reconstruct_nodes.bin` 的字节：[`Node`] 的五个量各一段。
#[cfg(test)]
pub fn table_bytes(nodes: &[Node]) -> Vec<u8> {
    (0..size_of::<Node>() / 8)
        .flat_map(|part| nodes.iter().flat_map(move |node| node[part].to_le_bytes()))
        .collect()
}
