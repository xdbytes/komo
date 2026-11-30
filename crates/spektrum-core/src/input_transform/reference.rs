//! 输入转换的 f64 CPU 参考实现。
//!
//! 这是规格（`docs/specs/input-transform.md`）的可执行版本，GPU 版本的对错以它为准。
//! 这里只求清楚、精确，不求快；每个函数对应规格里的一节，名字也一样。
//!
//! 第 4 节的矩阵（工作空间、Bradford 色适应）显示编码也用：它要把工作空间转回显示的原色。

use super::color_space::{Curve, Parametric, SourceColorSpace};
use crate::pipeline::Size;

/// 3×3 矩阵，`m[行][列]`。
pub type Mat3 = [[f64; 3]; 3];

/// 规格 3.1：16 位码值的最大值，X = q / 65535。
pub const CODE_MAX: f64 = 65_535.0;
/// 规格 3.1（v4）：8 位码值的最大值，X = q / 255。
pub const CODE_MAX_8: f64 = 255.0;

/// 规格 4.0：工作空间的原色，ITU-R BT.2020 的 R、G、B (x, y)。
pub const REC2020_PRIMARIES: [[f64; 2]; 3] = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]];
/// Display P3 原色（SMPTE EG 432-1），供线性浮点输入与显示编码共用。
pub const DISPLAY_P3_PRIMARIES: [[f64; 2]; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];
/// 规格 4.4：sRGB（BT.709）的原色。
pub const SRGB_PRIMARIES: [[f64; 2]; 3] = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]];
/// D65 白点 (x, y)：工作空间、sRGB、BT.2020 共用。
pub const D65: [f64; 2] = [0.3127, 0.3290];
/// 规格 4.3：ICC 连接空间的白（D50）的 XYZ（ICC.1:2022 第 7.2.16 节）。
pub const D50_PCS: [f64; 3] = [0.9642, 1.0, 0.8249];
/// 规格 4.2：线性 Bradford 矩阵（ICC.1:2022 式 E.1）。
pub const BRADFORD: Mat3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

// ---------------------------------------------------------------------------
// 矩阵运算
// ---------------------------------------------------------------------------

pub fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    [0, 1, 2].map(|row| [0, 1, 2].map(|column| (0..3).map(|k| a[row][k] * b[k][column]).sum()))
}

pub fn mat_vec(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|row| (0..3).map(|k| m[row][k] * v[k]).sum())
}

pub fn det(m: &Mat3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// 逆矩阵（伴随矩阵除以行列式）。调用方保证矩阵可逆。
pub fn mat_inv(m: &Mat3) -> Mat3 {
    let d = det(m);
    assert!(d != 0.0 && d.is_finite(), "矩阵不可逆：行列式 {d}");
    let cofactor =
        |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [
            cofactor(1, 2, 1, 2) / d,
            -cofactor(0, 2, 1, 2) / d,
            cofactor(0, 1, 1, 2) / d,
        ],
        [
            -cofactor(1, 2, 0, 2) / d,
            cofactor(0, 2, 0, 2) / d,
            -cofactor(0, 1, 0, 2) / d,
        ],
        [
            cofactor(1, 2, 0, 1) / d,
            -cofactor(0, 2, 0, 1) / d,
            cofactor(0, 1, 0, 1) / d,
        ],
    ]
}

/// 色度坐标 (x, y) → Y = 1 的 XYZ。
pub fn xy_to_xyz(xy: [f64; 2]) -> [f64; 3] {
    let [x, y] = xy;
    [x / y, 1.0, (1.0 - x - y) / y]
}

// ---------------------------------------------------------------------------
// 规格 3.1 线性化
// ---------------------------------------------------------------------------

/// 规格 3.1：16 位码值 → 曲线的输入 X = q / 65535。
pub fn code_to_x(code: u16) -> f64 {
    f64::from(code) / CODE_MAX
}

/// 规格 3.1（v4）：8 位码值 → 曲线的输入 X = q / 255。
pub fn code_to_x_8(code: u8) -> f64 {
    f64::from(code) / CODE_MAX_8
}

/// 规格 3.1：传递曲线 T(X)，不裁剪。结果无定义（乘方的底数为负）时返回 `None`。
pub fn transfer(curve: &Curve, x: f64) -> Option<f64> {
    match curve {
        Curve::Identity => Some(x),
        Curve::Gamma(gamma) => Some(x.powf(*gamma)),
        Curve::Parametric(parametric) => parametric_value(parametric, x),
        Curve::Table(values) => Some(table_value(values, x)),
    }
}

/// 乘方，底数为负时无定义（ICC.1:2022 第 10.18 节注 1）。
fn power(base: f64, exponent: f64) -> Option<f64> {
    (base >= 0.0).then(|| base.powf(exponent))
}

/// 规格 3.1 的参数曲线（ICC.1:2022 表 68）。
fn parametric_value(parametric: &Parametric, x: f64) -> Option<f64> {
    let [g, a, b, c, d, e, f] = parametric.all_params();
    // 类型 1、2：a > 0 时分支条件 X ≥ −b/a 保证底数不为负，舍入造成的极小负数当成 0；
    // a < 0 时这一支的底数本来就不大于 0，照实判断。
    let base_12 = |x: f64| {
        let base = a * x + b;
        if a > 0.0 { base.max(0.0) } else { base }
    };
    match parametric.function() {
        0 => power(x, g),
        1 => {
            if x >= -b / a {
                power(base_12(x), g)
            } else {
                Some(0.0)
            }
        }
        2 => {
            if x >= -b / a {
                power(base_12(x), g).map(|value| value + c)
            } else {
                Some(c)
            }
        }
        3 => {
            if x >= d {
                power(a * x + b, g)
            } else {
                Some(c * x)
            }
        }
        4 => {
            if x >= d {
                power(a * x + b, g).map(|value| value + e)
            } else {
                Some(c * x + f)
            }
        }
        other => unreachable!("参数曲线类型 {other} 在构造时已经排除"),
    }
}

/// 规格 3.1 的查表曲线：等距节点，线性插值。`values` 至少 2 项。
fn table_value(values: &[u16], x: f64) -> f64 {
    let last = values.len() - 1;
    let p = x * last as f64;
    let k = (p.floor().max(0.0) as usize).min(last - 1);
    let t = p - k as f64;
    let lo = f64::from(values[k]);
    let hi = f64::from(values[k + 1]);
    (lo + t * (hi - lo)) / CODE_MAX
}

/// 规格 3.1：码值 q 的线性值 L = clip(T(q / 65535), 0, 1)。曲线必须来自合法的色彩空间说明。
pub fn linearize(curve: &Curve, code: u16) -> f64 {
    transfer(curve, code_to_x(code))
        .expect("色彩空间说明构造时已经检查过每个码值")
        .clamp(0.0, 1.0)
}

/// 规格 3.1：一条曲线对全部 65536 个码值的线性值，下标就是码值。
pub fn linearize_all(curve: &Curve) -> Vec<f64> {
    (0..=u16::MAX).map(|code| linearize(curve, code)).collect()
}

/// 规格 3.1（v6）：相机说明的线性值 L = q / A，A 是这个像素共用的分母（A = 0 不合法，按 1 算）。
pub fn linearize_scaled(code: u16, denominator: u16) -> f64 {
    f64::from(code) / f64::from(denominator.max(1))
}

/// 规格 3.1：16 位整幅图逐像素线性化。`codes` 是 R、G、B、A，按行优先；A 只有相机说明读（v6）。
pub fn linearize_image(color_space: &SourceColorSpace, codes: &[[u16; 4]]) -> Vec<[f64; 3]> {
    if color_space.alpha_is_denominator() {
        return codes
            .iter()
            .map(|&[r, g, b, a]| [r, g, b].map(|code| linearize_scaled(code, a)))
            .collect();
    }
    let tables = color_space.curves().each_ref().map(linearize_all);
    codes
        .iter()
        .map(|code| [0, 1, 2].map(|k| tables[k][usize::from(code[k])]))
        .collect()
}

/// 规格 3.1（v4）：8 位码值 q 的线性值 L = clip(T(q / 255), 0, 1)。曲线必须来自合法的色彩空间说明。
pub fn linearize_8(curve: &Curve, code: u8) -> f64 {
    transfer(curve, code_to_x_8(code))
        .expect("色彩空间说明构造时已经检查过全部码值")
        .clamp(0.0, 1.0)
}

/// 规格 3.1（v4）：一条曲线对全部 256 个 8 位码值的线性值，下标就是码值。
pub fn linearize_all_8(curve: &Curve) -> Vec<f64> {
    (0..=u8::MAX).map(|code| linearize_8(curve, code)).collect()
}

/// 规格 3.1（v4）：8 位整幅图逐像素线性化。`codes` 按行优先。
pub fn linearize_image_8(color_space: &SourceColorSpace, codes: &[[u8; 3]]) -> Vec<[f64; 3]> {
    let tables = color_space.curves().each_ref().map(linearize_all_8);
    codes
        .iter()
        .map(|code| [0, 1, 2].map(|k| tables[k][usize::from(code[k])]))
        .collect()
}

// ---------------------------------------------------------------------------
// 规格 3.2 面积平均
// ---------------------------------------------------------------------------

/// 规格 3.2：原图第 `i` 个像素和输出第 `x` 个像素在一个方向上的重叠长度（单位 1/size 个原图像素）：
/// o(i) = max(0, min((i+1)·size, (x+1)·source) − max(i·size, x·source))。
pub fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let (i, x, source, size) = (
        u64::from(i),
        u64::from(x),
        u64::from(source),
        u64::from(size),
    );
    let lo = (i * size).max(x * source);
    let hi = ((i + 1) * size).min((x + 1) * source);
    // 重叠长度不超过 size，一定放得进 u32。
    hi.saturating_sub(lo) as u32
}

/// 规格 3.2：输出第 `x` 个像素在一个方向上碰到的原图像素范围 [i₀, i₁]。
pub fn area_span(x: u32, source: u32, size: u32) -> (u32, u32) {
    let (x, source, size) = (u64::from(x), u64::from(source), u64::from(size));
    let first = x * source / size;
    let last = ((x + 1) * source - 1) / size;
    (first as u32, last as u32)
}

/// 规格 3.2：输出像素 (x, y) 的面积平均。`linear` 是原图（`source` 那么大）逐像素的线性值。
pub fn area_average(linear: &[[f64; 3]], source: Size, size: Size, x: u32, y: u32) -> [f64; 3] {
    assert_eq!(linear.len() as u64, source.pixels(), "原图像素数和尺寸不符");
    let (i0, i1) = area_span(x, source.width, size.width);
    let (j0, j1) = area_span(y, source.height, size.height);
    let mut sum = [0.0; 3];
    for j in j0..=j1 {
        let wy =
            f64::from(area_overlap(j, y, source.height, size.height)) / f64::from(source.height);
        for i in i0..=i1 {
            let wx =
                f64::from(area_overlap(i, x, source.width, size.width)) / f64::from(source.width);
            let value = linear[j as usize * source.width as usize + i as usize];
            for k in 0..3 {
                sum[k] += wy * wx * value[k];
            }
        }
    }
    sum
}

// ---------------------------------------------------------------------------
// 规格 3.3 转到工作空间
// ---------------------------------------------------------------------------

/// 规格 3.3：M = M_ws⁻¹ · C。`colorants` 的第 k 列是原色 k 在 D50 连接空间里的 XYZ。
pub fn source_to_working(colorants: &Mat3) -> Mat3 {
    mat_mul(&mat_inv(&working_space_matrix()), colorants)
}

/// 规格 3.3：out = M · A。
pub fn to_working_space(matrix: &Mat3, average: [f64; 3]) -> [f64; 3] {
    mat_vec(matrix, average)
}

// ---------------------------------------------------------------------------
// 规格 3.4 光晕源统计（v7）
// ---------------------------------------------------------------------------

/// 规格 3.4 / 4.1：工作空间的亮度 Y = 0.2627 R + 0.6780 G + 0.0593 B（三个系数加起来是 1）。
pub fn luminance(x: [f64; 3]) -> f64 {
    0.2627 * x[0] + 0.6780 * x[1] + 0.0593 * x[2]
}

/// 规格 3.4：一格里最暗、最亮的差不超过它时全格一组（f_hi = 1）。
pub const HALATION_SPLIT_EPSILON: f64 = 1e-12;

/// 规格 3.4：光晕网格每一格的“两组统计”（v7）。按行优先，`size` 那么大。
#[derive(Clone, Debug, PartialEq)]
pub struct HalationStats {
    /// 光晕网格的尺寸（`film::spatial::halation_size(整幅输出尺寸)`）。
    pub size: Size,
    /// 高组（Y ≥ t）的加权平均颜色和占比 (x̄_hi, f_hi)。
    pub hi: Vec<[f64; 4]>,
    /// 低组的加权平均颜色 x̄_lo（没有低组时是 0）。
    pub lo: Vec<[f64; 3]>,
}

impl HalationStats {
    /// 格 `index` 两组按占比合起来的平均颜色 f_hi x̄_hi + (1 − f_hi) x̄_lo：就是同一网格上第 3.2、3.3 节的结果
    /// （精确运算下）。
    pub fn combined(&self, index: usize) -> [f64; 3] {
        let [r, g, b, f] = self.hi[index];
        let lo = self.lo[index];
        [
            f * r + (1.0 - f) * lo[0],
            f * g + (1.0 - f) * lo[1],
            f * b + (1.0 - f) * lo[2],
        ]
    }
}

/// 规格 3.4：一格的两组统计。`pixels` 是这一格里的 (权重 ω, 工作空间 RGB)。
pub fn halation_cell(pixels: &[(f64, [f64; 3])]) -> ([f64; 4], [f64; 3]) {
    let (y_min, y_max) = pixels
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |acc, p| {
            let y = luminance(p.1);
            (acc.0.min(y), acc.1.max(y))
        });
    let split = y_max - y_min > HALATION_SPLIT_EPSILON;
    let t = 0.5 * (y_min + y_max);
    let (mut hi, mut lo) = ([0.0; 4], [0.0; 4]);
    for &(w, x) in pixels {
        let group = if !split || luminance(x) >= t {
            &mut hi
        } else {
            &mut lo
        };
        for k in 0..3 {
            group[k] += w * x[k];
        }
        group[3] += w;
    }
    let mean = |g: [f64; 4]| -> [f64; 3] {
        if g[3] > 0.0 {
            [g[0] / g[3], g[1] / g[3], g[2] / g[3]]
        } else {
            [0.0; 3]
        }
    };
    let f_hi = if split { hi[3] } else { 1.0 };
    let m = mean(hi);
    ([m[0], m[1], m[2], f_hi], mean(lo))
}

/// 规格 3.4：原图（`source` 那么大，`linear` 是逐像素的线性值，规格 3.1）在光晕网格 `grid` 上的两组统计。
/// 像素归属和权重同第 3.2 节（[`area_span`]、[`area_overlap`]），每个像素先乘矩阵 `matrix`（规格 3.3）。
pub fn halation_stats(
    linear: &[[f64; 3]],
    matrix: &Mat3,
    source: Size,
    grid: Size,
) -> HalationStats {
    assert_eq!(linear.len() as u64, source.pixels(), "原图像素数和尺寸不符");
    assert!(
        grid.width >= 1
            && grid.height >= 1
            && grid.width <= source.width
            && grid.height <= source.height,
        "光晕网格 {grid:?} 必须在 1 和原图尺寸 {source:?} 之间"
    );
    let mut hi = Vec::with_capacity(grid.pixels() as usize);
    let mut lo = Vec::with_capacity(grid.pixels() as usize);
    let mut cell = Vec::new();
    for y in 0..grid.height {
        let (j0, j1) = area_span(y, source.height, grid.height);
        for x in 0..grid.width {
            let (i0, i1) = area_span(x, source.width, grid.width);
            cell.clear();
            for j in j0..=j1 {
                let wy = f64::from(area_overlap(j, y, source.height, grid.height))
                    / f64::from(source.height);
                for i in i0..=i1 {
                    let wx = f64::from(area_overlap(i, x, source.width, grid.width))
                        / f64::from(source.width);
                    let value = linear[j as usize * source.width as usize + i as usize];
                    cell.push((wy * wx, to_working_space(matrix, value)));
                }
            }
            let (h, l) = halation_cell(&cell);
            hi.push(h);
            lo.push(l);
        }
    }
    HalationStats { size: grid, hi, lo }
}

// ---------------------------------------------------------------------------
// 规格第 4 节 矩阵
// ---------------------------------------------------------------------------

/// 规格 4.1：由原色和白点的色度坐标求 RGB → XYZ（SMPTE RP 177）。白的 Y = 1。
pub fn rgb_to_xyz(primaries: [[f64; 2]; 3], white: [f64; 2]) -> Mat3 {
    let columns = primaries.map(xy_to_xyz);
    let p: Mat3 = [0, 1, 2].map(|row| [0, 1, 2].map(|column| columns[column][row]));
    let s = mat_vec(&mat_inv(&p), xy_to_xyz(white));
    [0, 1, 2].map(|row| [0, 1, 2].map(|column| p[row][column] * s[column]))
}

/// 规格 4.2：线性 Bradford 色适应，把白点 `from` 下的 XYZ 换到白点 `to` 下（两个都是 XYZ）。
pub fn bradford(from: [f64; 3], to: [f64; 3]) -> Mat3 {
    let rho_from = mat_vec(&BRADFORD, from);
    let rho_to = mat_vec(&BRADFORD, to);
    let scale: Mat3 = [0, 1, 2].map(|row| {
        [0, 1, 2].map(|column| {
            if row == column {
                rho_to[row] / rho_from[row]
            } else {
                0.0
            }
        })
    });
    mat_mul(&mat_inv(&BRADFORD), &mat_mul(&scale, &BRADFORD))
}

/// 规格 4.3：工作空间（线性 Rec.2020，D65）的 RGB → D50 连接空间的 XYZ。
pub fn working_space_matrix() -> Mat3 {
    mat_mul(
        &bradford(xy_to_xyz(D65), D50_PCS),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    )
}

/// 规格 4.4：由色度坐标求原色矩阵 C（原图的 RGB → D50 连接空间的 XYZ）。
pub fn from_chromaticities(primaries: [[f64; 2]; 3], white: [f64; 2]) -> Mat3 {
    mat_mul(
        &bradford(xy_to_xyz(white), D50_PCS),
        &rgb_to_xyz(primaries, white),
    )
}

// ---------------------------------------------------------------------------
// 整条环节
// ---------------------------------------------------------------------------

/// 一个输出像素在每一级的中间结果，逐级对比测试用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelTrace {
    /// 规格 3.2 的输出 A。
    pub average: [f64; 3],
    /// 规格 3.3 的输出。
    pub output: [f64; 3],
    /// 这个输出像素横向、纵向碰到的原图像素数 n_x、n_y。
    pub span: [u32; 2],
}

/// 按规格第 3 节算输出像素 (x, y)。`linear` 是 [`linearize_image`] 的结果，`matrix` 是规格 3.3 的 M。
pub fn trace_pixel(
    linear: &[[f64; 3]],
    matrix: &Mat3,
    source: Size,
    size: Size,
    x: u32,
    y: u32,
) -> PixelTrace {
    let average = area_average(linear, source, size, x, y);
    let (i0, i1) = area_span(x, source.width, size.width);
    let (j0, j1) = area_span(y, source.height, size.height);
    PixelTrace {
        average,
        output: to_working_space(matrix, average),
        span: [i1 - i0 + 1, j1 - j0 + 1],
    }
}

/// 整幅 16 位图（R、G、B、A）做完输入转换，返回 `size` 那么大的工作空间线性值，按行优先。
pub fn transform_image(
    color_space: &SourceColorSpace,
    codes: &[[u16; 4]],
    source: Size,
    size: Size,
) -> Vec<PixelTrace> {
    assert!(
        size.width >= 1
            && size.height >= 1
            && size.width <= source.width
            && size.height <= source.height,
        "渲染尺寸 {size:?} 必须在 1 和原图尺寸 {source:?} 之间"
    );
    let linear = linearize_image(color_space, codes);
    let matrix = color_space.to_working_space_matrix();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .map(|(x, y)| trace_pixel(&linear, &matrix, source, size, x, y))
        .collect()
}

/// 整幅 8 位图做完输入转换（v4，IN-03），返回 `size` 那么大的工作空间线性值，按行优先。
pub fn transform_image_8(
    color_space: &SourceColorSpace,
    codes: &[[u8; 3]],
    source: Size,
    size: Size,
) -> Vec<PixelTrace> {
    assert!(
        size.width >= 1
            && size.height >= 1
            && size.width <= source.width
            && size.height <= source.height,
        "渲染尺寸 {size:?} 必须在 1 和原图尺寸 {source:?} 之间"
    );
    let linear = linearize_image_8(color_space, codes);
    let matrix = color_space.to_working_space_matrix();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .map(|(x, y)| trace_pixel(&linear, &matrix, source, size, x, y))
        .collect()
}

/// 整幅线性浮点图做完输入转换（v5，D-24）：跳过 3.1 查表线性化，直接保留 `< 0` 或 `> 1.0`
/// 的场景线性值执行面积平均与工作空间矩阵转换。要求 `color_space.is_linear()`。
pub fn transform_image_linear(
    color_space: &SourceColorSpace,
    linear: &[[f64; 3]],
    source: Size,
    size: Size,
) -> Vec<PixelTrace> {
    assert!(
        color_space.is_linear(),
        "线性浮点输入要求色彩空间三条传递曲线均为 Curve::Identity"
    );
    assert!(
        size.width >= 1
            && size.height >= 1
            && size.width <= source.width
            && size.height <= source.height,
        "渲染尺寸 {size:?} 必须在 1 和原图尺寸 {source:?} 之间"
    );
    assert_eq!(linear.len() as u64, source.pixels(), "原图像素数和尺寸不符");
    let matrix = color_space.to_working_space_matrix();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .map(|(x, y)| trace_pixel(linear, &matrix, source, size, x, y))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRGB: Curve = Curve::Parametric(Parametric::SRGB);

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    /// sRGB 曲线在分界两侧（X = 0.04045 落在码值 2650 和 2651 之间）的值，按 IEC 61966-2-1 的公式手算。
    #[test]
    fn srgb_curve_known_values() {
        assert_eq!(linearize(&SRGB, 0), 0.0);
        assert!(close(linearize(&SRGB, 65_535), 1.0, 1e-15));
        let below: f64 = 2650.0 / 65_535.0;
        assert!(below < 0.040_45);
        assert!(close(linearize(&SRGB, 2650), below / 12.92, 1e-15));
        let above: f64 = 2651.0 / 65_535.0;
        assert!(close(
            linearize(&SRGB, 2651),
            ((above + 0.055) / 1.055).powf(2.4),
            1e-15
        ));
        // 18% 灰附近：码值 30_235 → 编码值 0.461356… → 线性约 0.18。
        assert!(close(linearize(&SRGB, 30_235), 0.18, 1e-4));
    }

    /// Adobe RGB 的写法是 curv n = 1、γ = 563/256 = 2.19921875。0.5^2.19921875 用 Python 独立算过。
    #[test]
    fn gamma_curve_known_value() {
        let gamma = Curve::Gamma(563.0 / 256.0);
        assert!(close(
            transfer(&gamma, 0.5).unwrap(),
            0.217_755_528_144_394_56,
            1e-15
        ));
    }

    #[test]
    fn table_curve_interpolates() {
        let identity = Curve::Table(vec![0, 65_535]);
        assert!(close(transfer(&identity, 0.3).unwrap(), 0.3, 1e-15));
        let three = Curve::Table(vec![0, 10_000, 65_535]);
        // 节点上取原值，节点之间线性插值。
        assert_eq!(transfer(&three, 0.5).unwrap(), 10_000.0 / 65_535.0);
        assert_eq!(transfer(&three, 1.0).unwrap(), 1.0);
        assert!(close(
            transfer(&three, 0.25).unwrap(),
            5_000.0 / 65_535.0,
            1e-15
        ));
    }

    /// 参数曲线的五种类型，各取分界两侧的一个点核对公式。
    #[test]
    fn parametric_types() {
        let curve = |function: u16, params: &[f64]| {
            Curve::Parametric(Parametric::new(function, params).unwrap())
        };
        let t0 = curve(0, &[2.0]);
        assert_eq!(transfer(&t0, 0.5).unwrap(), 0.25);
        // 类型 1：−b/a = 0.1。
        let t1 = curve(1, &[2.0, 1.0, -0.1]);
        assert_eq!(transfer(&t1, 0.05).unwrap(), 0.0);
        assert!(close(transfer(&t1, 0.6).unwrap(), 0.25, 1e-15));
        // 类型 2：分界以下取 c。
        let t2 = curve(2, &[1.0, 2.0, -0.2, 0.05]);
        assert_eq!(transfer(&t2, 0.0).unwrap(), 0.05);
        assert!(close(transfer(&t2, 0.5).unwrap(), 0.85, 1e-15));
        // 类型 4：分界以下 cX + f，以上 (aX + b)^g + e。
        let t4 = curve(4, &[2.0, 1.0, 0.0, 0.5, 0.2, 0.01, 0.02]);
        assert!(close(transfer(&t4, 0.1).unwrap(), 0.07, 1e-15));
        assert!(close(transfer(&t4, 0.5).unwrap(), 0.26, 1e-15));
    }

    /// 参数曲线的值超出 [0, 1] 时裁剪（ICC.1:2022 第 10.18 节）。
    #[test]
    fn linearize_clips() {
        let curve = Curve::Parametric(Parametric::new(2, &[1.0, 1.2, -0.1, -0.05]).unwrap());
        assert_eq!(linearize(&curve, 0), 0.0);
        assert_eq!(linearize(&curve, 65_535), 1.0);
    }

    /// 规格 4.1：Rec.2020 的 RGB → XYZ 和规格里的六位数一致。
    #[test]
    fn rec2020_matrix_matches_spec() {
        let expected = [
            [0.636958, 0.144617, 0.168881],
            [0.262700, 0.677998, 0.059302],
            [0.000000, 0.028073, 1.060985],
        ];
        let actual = rgb_to_xyz(REC2020_PRIMARIES, D65);
        for row in 0..3 {
            for column in 0..3 {
                assert!(
                    close(actual[row][column], expected[row][column], 5e-7),
                    "{actual:?}"
                );
            }
        }
    }

    /// 规格 3.3：sRGB → Rec.2020 走 D50 连接空间和直接在 D65 下算，相差不超过 1e-12。
    #[test]
    fn pcs_route_matches_direct_d65() {
        let via_pcs = source_to_working(&from_chromaticities(SRGB_PRIMARIES, D65));
        let direct = mat_mul(
            &mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65)),
            &rgb_to_xyz(SRGB_PRIMARIES, D65),
        );
        for row in 0..3 {
            for column in 0..3 {
                assert!(close(via_pcs[row][column], direct[row][column], 1e-12));
            }
        }
    }

    /// 规格 3.3：原色列按 s15Fixed16 量化后，白 (1, 1, 1) 转出来各分量和 1 相差不超过 3e-5。
    #[test]
    fn quantized_white_stays_white() {
        let spaces: [([[f64; 2]; 3], [f64; 2]); 5] = [
            (SRGB_PRIMARIES, D65),
            ([[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]], D65), // Adobe RGB
            ([[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]], D65), // Display P3
            (
                [[0.7347, 0.2653], [0.1596, 0.8404], [0.0366, 0.0001]],
                [0.3457, 0.3585],
            ), // ProPhoto
            (REC2020_PRIMARIES, D65),
        ];
        for (primaries, white) in spaces {
            let quantized = from_chromaticities(primaries, white)
                .map(|row| row.map(|v| (v * 65_536.0).round() / 65_536.0));
            let out = mat_vec(&source_to_working(&quantized), [1.0; 3]);
            for value in out {
                assert!(close(value, 1.0, 3e-5), "{primaries:?}：白转成 {out:?}");
            }
        }
    }

    fn pseudo_random_linear(count: usize) -> Vec<[f64; 3]> {
        (0..count)
            .map(|i| {
                let i = i as u32;
                [0u32, 1, 2].map(|k| {
                    crate::display_encode::reference::uniform01(i.wrapping_mul(3).wrapping_add(k))
                })
            })
            .collect()
    }

    fn all_averages(linear: &[[f64; 3]], source: Size, size: Size) -> Vec<[f64; 3]> {
        (0..size.height)
            .flat_map(|y| (0..size.width).map(move |x| (x, y)))
            .map(|(x, y)| area_average(linear, source, size, x, y))
            .collect()
    }

    /// 规格 3.2 的四条性质。
    #[test]
    fn area_average_properties() {
        let source = Size::new(37, 23);
        let linear = pseudo_random_linear(source.pixels() as usize);

        // 1. 原尺寸原样通过。
        assert_eq!(all_averages(&linear, source, source), linear);

        // 2. 整数倍：普通平均。
        let big = Size::new(36, 22);
        let big_linear = pseudo_random_linear(big.pixels() as usize);
        let half = Size::new(18, 11);
        let averaged = all_averages(&big_linear, big, half);
        for y in 0..11usize {
            for x in 0..18usize {
                let pixel = |dx: usize, dy: usize| big_linear[(2 * y + dy) * 36 + 2 * x + dx];
                for (k, &value) in averaged[y * 18 + x].iter().enumerate() {
                    let mean =
                        (pixel(0, 0)[k] + pixel(1, 0)[k] + pixel(0, 1)[k] + pixel(1, 1)[k]) / 4.0;
                    assert!(close(value, mean, 1e-15));
                }
            }
        }

        for size in [
            Size::new(10, 7),
            Size::new(36, 5),
            Size::new(1, 1),
            Size::new(13, 23),
        ] {
            let averaged = all_averages(&linear, source, size);
            // 3. 不超出输入的范围（输入在 [0, 1)）。
            assert!(averaged.iter().flatten().all(|&v| (0.0..1.0).contains(&v)));
            // 4. 整幅图的平均值不变。
            for k in 0..3 {
                let mean_in = linear.iter().map(|p| p[k]).sum::<f64>() / linear.len() as f64;
                let mean_out = averaged.iter().map(|p| p[k]).sum::<f64>() / averaged.len() as f64;
                assert!(
                    close(mean_in, mean_out, 1e-13),
                    "{size:?}：{mean_in} vs {mean_out}"
                );
            }
        }
    }

    /// i₀ 到 i₁ 之间的每一项重叠都大于 0，加起来等于原图尺寸。
    #[test]
    fn area_overlaps_cover_the_pixel() {
        for (source, size) in [
            (1027u32, 400u32),
            (1027, 1027),
            (2054, 1027),
            (97, 1),
            (5, 3),
        ] {
            for x in 0..size {
                let (i0, i1) = area_span(x, source, size);
                let total: u32 = (i0..=i1)
                    .map(|i| {
                        let o = area_overlap(i, x, source, size);
                        assert!(o > 0);
                        o
                    })
                    .sum();
                assert_eq!(total, source);
            }
        }
    }
}
