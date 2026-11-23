//! 胶片环节的 f64 CPU 参考实现：逐像素的 L1–L5（`docs/specs/film-model.md`）。
//!
//! 这是规格的可执行版本，GPU 版本的对错以它为准。查找表是模型的一部分（D-22）：这里用
//! [`FilmModel`] 里 f64 的表，插值方法和 GPU 一样。函数名和规格的小节对应。

use super::jh::{self, ALPHA0, SIZE};
use super::model::{DYE_CURVE_POINTS, DyeCurve, FilmModel, Lut3, MIDDLE_GRAY};
use crate::input_transform::reference::mat_vec;

/// 负片曝光、印放曝光的有效范围（档，第 1.5、13.2 节）。
pub const EXPOSURE_LIMIT: f64 = 20.0;
/// 印放滤色的有效范围（CC，第 13.2 节）。
pub const FILTER_LIMIT: f64 = 200.0;
/// 三层有效曝光的下限：黑（E = 0）的 lg 按它取（第 4.4 节）。
pub const MIN_EXPOSURE: f64 = 1e-10;

/// 编辑状态里胶片环节读的参数（第 1.2 节）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FilmParams {
    /// 负片曝光，档（`[film] exposure`）。
    pub exposure: f64,
    /// 印放曝光，档（`[print] exposure`）。
    pub print_exposure: f64,
    /// 印放滤色，CC：青、品、黄（`[print] cyan、magenta、yellow`）。
    pub filters: [f64; 3],
}

/// 一个像素在每一级的中间结果，逐级对比测试用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    /// L1：负片三层 lg H。
    pub log_h: [f64; 3],
    /// L2：负片染料量 c。
    pub c: [f64; 3],
    /// L3：相纸三层 lg H′（含平衡、印放曝光、滤色）。
    pub log_h_print: [f64; 3],
    /// L4：相纸染料量 p。
    pub p: [f64; 3],
    /// L5：XYZ（D65 下，片基白的 Y = 1）。
    pub xyz: [f64; 3],
    /// L5：输出的工作空间线性 RGB（片基白 = 1）。
    pub rgb: [f64; 3],
}

// ---------------------------------------------------------------------------
// 第 4 节 L1 负片曝光
// ---------------------------------------------------------------------------

/// 规格 4.1 第 2 条的亮度：Y = 0.2627 R + 0.6780 G + 0.0593 B。
pub fn luminance(x: [f64; 3]) -> f64 {
    0.2627 * x[0] + 0.6780 * x[1] + 0.0593 * x[2]
}

/// 规格 4.1 第 2 条：色域外的颜色沿着到同亮度中灰的直线往里收，收到所有分量 ≥ 0 为止：
/// x′ = Y·(1, 1, 1) + t·(x − Y·(1, 1, 1))，t ∈ [0, 1] 取最大的。Y ≤ 0 的当成全黑（`None`）。
pub fn gamut_map(x: [f64; 3]) -> Option<[f64; 3]> {
    let y = luminance(x);
    if y.is_nan() || y <= 0.0 {
        return None;
    }
    let mut t: f64 = 1.0;
    for value in x {
        if value < 0.0 {
            t = t.min(y / (y - value));
        }
    }
    Some(x.map(|value| (y + t * (value - y)).max(0.0)))
}

/// 规格 4.1 第 1 条（论文算法 2）：x = s · x̂，x̂ 的最大分量是 α₀；分表 i 是最大分量，
/// (u, v) 是第 (i+1) mod 3、(i+2) mod 3 个分量除以最大分量。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Normalized {
    pub scale: f64,
    pub table: usize,
    pub u: f64,
    pub v: f64,
}

/// 规格 4.1：色域内的颜色 `x`（分量都 ≥ 0）的 (s, i, u, v)；最大分量是 0 时 `None`（全黑）。
/// 最大分量有几个相等时取靠前的那个（接缝上两个分表的节点相同，取哪个都一样）。
pub fn normalize(x: [f64; 3]) -> Option<Normalized> {
    let mut table = 0;
    for k in 1..3 {
        if x[k] > x[table] {
            table = k;
        }
    }
    let max = x[table];
    if max.is_nan() || max <= 0.0 {
        return None;
    }
    Some(Normalized {
        scale: max / ALPHA0,
        table,
        u: x[(table + 1) % 3] / max,
        v: x[(table + 2) % 3] / max,
    })
}

/// 规格 4.1：曝光表的双线性插值 bilerp(T_k, i, u, v)。
pub fn exposure_lookup(table: &[[f64; 3]], n: Normalized) -> [f64; 3] {
    let last = (SIZE - 1) as f64;
    let (ga, gb) = ((n.u * last).clamp(0.0, last), (n.v * last).clamp(0.0, last));
    let (a, b) = (
        (ga.floor() as usize).min(SIZE - 2),
        (gb.floor() as usize).min(SIZE - 2),
    );
    let (fa, fb) = (ga - a as f64, gb - b as f64);
    let at = |a: usize, b: usize| table[jh::node_index(n.table, a, b)];
    let (n00, n10, n01, n11) = (at(a, b), at(a + 1, b), at(a, b + 1), at(a + 1, b + 1));
    std::array::from_fn(|k| {
        (n00[k] * (1.0 - fa) + n10[k] * fa) * (1.0 - fb) + (n01[k] * (1.0 - fa) + n11[k] * fa) * fb
    })
}

/// 规格 4.1、4.4：负片三层的 lg H。E_k = 2^ev · s · bilerp(T_k)，lgH_k = lg E_k + lgH_ref − lg 0.18；
/// E_k 不小于 [`MIN_EXPOSURE`]。
pub fn negative_exposure(model: &FilmModel, exposure: f64, x: [f64; 3]) -> [f64; 3] {
    let offset = model.log_h_ref - MIDDLE_GRAY.log10();
    let e = match gamut_map(x).and_then(normalize) {
        Some(n) => {
            let t = exposure_lookup(&model.exposure, n);
            let gain = exposure.exp2() * n.scale;
            t.map(|t| gain * t)
        }
        None => [0.0; 3],
    };
    e.map(|e| e.max(MIN_EXPOSURE).log10() + offset)
}

// ---------------------------------------------------------------------------
// 第 11 节 L2、第 14 节 L4：查染料量曲线
// ---------------------------------------------------------------------------

/// 规格 11.2：每层按自己的 lg H 线性插值，范围外取端点值；第 j 层取曲线的第 j 个分量。
pub fn curve_lookup(curve: &DyeCurve, log_h: [f64; 3]) -> [f64; 3] {
    let last = (DYE_CURVE_POINTS - 1) as f64;
    let [x0, x1] = curve.range;
    std::array::from_fn(|j| {
        let g = ((log_h[j] - x0) / (x1 - x0) * last).clamp(0.0, last);
        let i = (g.floor() as usize).min(DYE_CURVE_POINTS - 2);
        let f = g - i as f64;
        curve.values[i][j] * (1.0 - f) + curve.values[i + 1][j] * f
    })
}

// ---------------------------------------------------------------------------
// 第 13 节 L3 印放
// ---------------------------------------------------------------------------

/// 第 1.4 节：三维表的四面体插值。坐标换成节点单位并夹在表的范围里，取所在的格子；按小数部分
/// (f₀, f₁, f₂) 的大小顺序走格子的对角线（(0,0,0) → (1,1,1)），沿途三个顶点加上两端共四个顶点：
/// 值 = (1 − f_a) · v₀ + (f_a − f_b) · v_a + (f_b − f_c) · v_ab + f_c · v₁，f_a ≥ f_b ≥ f_c。
pub fn tetrahedral(lut: &Lut3, x: [f64; 3]) -> [f64; 3] {
    let last = (lut.size - 1) as f64;
    let mut base = [0usize; 3];
    let mut fraction = [0.0; 3];
    for axis in 0..3 {
        let [lo, hi] = lut.range[axis];
        let g = ((x[axis] - lo) / (hi - lo) * last).clamp(0.0, last);
        base[axis] = (g.floor() as usize).min(lut.size - 2);
        fraction[axis] = g - base[axis] as f64;
    }
    // 小数部分从大到小的轴序；相等时按轴号（相等时几种走法的值一样）。
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| fraction[b].total_cmp(&fraction[a]));
    let node = |offset: [usize; 3]| {
        lut.nodes[lut.index(
            base[0] + offset[0],
            base[1] + offset[1],
            base[2] + offset[2],
        )]
    };
    let mut offset = [0usize; 3];
    let mut weights = [0.0; 4];
    let mut corners = [[0.0; 3]; 4];
    corners[0] = node(offset);
    let f = [fraction[order[0]], fraction[order[1]], fraction[order[2]]];
    weights[0] = 1.0 - f[0];
    for step in 0..3 {
        offset[order[step]] = 1;
        corners[step + 1] = node(offset);
        weights[step + 1] = if step < 2 {
            f[step] - f[step + 1]
        } else {
            f[2]
        };
    }
    std::array::from_fn(|k| (0..4).map(|n| weights[n] * corners[n][k]).sum())
}

/// 规格 13.2：印放表外面加的数 b_k + lg 2 · E_p − F_k / 100。
pub fn print_offsets(model: &FilmModel, params: &FilmParams) -> [f64; 3] {
    std::array::from_fn(|k| {
        model.balance[k] + 2f64.log10() * params.print_exposure - params.filters[k] / 100.0
    })
}

/// 规格 13.1、13.2：lgH′_k = lgH′⁰_k(c) + 偏移。
pub fn print_exposure(model: &FilmModel, offsets: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let printed = tetrahedral(&model.print, c);
    std::array::from_fn(|k| printed[k] + offsets[k])
}

// ---------------------------------------------------------------------------
// 第 15 节 L5 扫描
// ---------------------------------------------------------------------------

/// L5 的两个中间结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scanned {
    pub xyz: [f64; 3],
    pub rgb: [f64; 3],
}

/// 规格 15：查扫描表得 lg XYZ，取 10 的幂，乘 XYZ → 工作空间的矩阵，逐通道除以片基白的 RGB。
pub fn scan(model: &FilmModel, p: [f64; 3]) -> Scanned {
    let log_xyz = tetrahedral(&model.scan, p);
    let xyz = log_xyz.map(|v| 10f64.powf(v));
    let rgb = mat_vec(&model.xyz_to_rgb, xyz);
    Scanned {
        xyz,
        rgb: std::array::from_fn(|k| rgb[k] / model.white_rgb[k]),
    }
}

// ---------------------------------------------------------------------------
// 整个环节
// ---------------------------------------------------------------------------

/// 一个像素走完 L1–L5，记下每一级。
pub fn trace(model: &FilmModel, params: &FilmParams, x: [f64; 3]) -> Trace {
    let log_h = negative_exposure(model, params.exposure, x);
    let c = curve_lookup(&model.negative_curve, log_h);
    let log_h_print = print_exposure(model, print_offsets(model, params), c);
    let p = curve_lookup(&model.paper_curve, log_h_print);
    let Scanned { xyz, rgb } = scan(model, p);
    Trace {
        log_h,
        c,
        log_h_print,
        p,
        xyz,
        rgb,
    }
}

/// 整幅图走胶片环节，输出工作空间线性 RGB。
pub fn apply_image(model: &FilmModel, params: &FilmParams, pixels: &[[f64; 3]]) -> Vec<[f64; 3]> {
    pixels
        .iter()
        .map(|&x| trace(model, params, x).rgb)
        .collect()
}
