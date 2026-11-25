//! M4 空间算子、大半径光晕、DIR 化学扩散与物理颗粒的 f64 参考实现与共享核计算
//! （`docs/specs/film-model.md` 第 19 节，D-35）。
//!
//! 卷积核、降采样尺寸、物理尺度和颗粒权重在 CPU 上由本模块算好，参考实现和 GPU 共用同一套数值，
//! 边界延拓统一为 `clamp-to-edge`，确保 f64 参考、整幅 GPU、按图块 GPU 严格对齐。

use std::f64::consts::FRAC_PI_4;

use crate::display_encode::reference::lowbias32;
use crate::pipeline::Size;

/// 固定 135 全画幅长边（mm，ISO 1007，规格第 19.1 节）。
pub const FILM_LONG_EDGE_MM: f64 = 36.0;
/// 片基反射光晕降采样图的最大长边（px，规格第 19.2 节）。
pub const HALATION_MAX_LONG_EDGE: u32 = 512;
/// 1D 可分离卷积核的最大半宽（px），每通道最多 `2 * 64 + 1 = 129` 个采样。
pub const MAX_KERNEL_RADIUS: usize = 64;

/// 光晕有效权重上限，保持能量守恒且避免原图完全被替换（规格第 19.2 节）。
pub const MAX_HALATION_WEIGHT: f64 = 0.95;

/// 颗粒哈希常数（与 WGSL 严格一致）。
pub const GRAIN_ROW_SALT: u32 = 0x632b_e5ab;
pub const GRAIN_CHANNEL_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_SAMPLE_MUL: u32 = 0x85eb_ca6b;

/// 单个像素的物理边长（μm/px，规格第 19.1 节）。
pub fn pixel_um(full_size: Size) -> f64 {
    let long_edge = full_size.width.max(full_size.height).max(1) as f64;
    (FILM_LONG_EDGE_MM * 1000.0) / long_edge
}

/// 光晕低频图的固定尺寸（长边 ≤ 512 px，规格第 19.2 节）。
pub fn halation_size(full_size: Size) -> Size {
    let long_edge = full_size.width.max(full_size.height);
    if long_edge <= HALATION_MAX_LONG_EDGE {
        return full_size;
    }
    let scale = f64::from(HALATION_MAX_LONG_EDGE) / f64::from(long_edge);
    let w = (f64::from(full_size.width) * scale).round().max(1.0) as u32;
    let h = (f64::from(full_size.height) * scale).round().max(1.0) as u32;
    Size::new(w.min(HALATION_MAX_LONG_EDGE), h.min(HALATION_MAX_LONG_EDGE))
}

/// 1D 对称卷积核：每隔 `step` 个像素取一个样，两边各 `radius` 个，非负对称权重 `weights[0..=radius]`
/// 满足 `w[0] + 2 Σ w[d] = 1`。只有光晕的后两级 `step > 1`。
#[derive(Clone, Copy, Debug)]
pub struct Kernel1D {
    pub radius: usize,
    pub step: usize,
    pub weights: [f64; MAX_KERNEL_RADIUS + 1],
}

impl Kernel1D {
    pub const fn identity() -> Self {
        let mut weights = [0.0; MAX_KERNEL_RADIUS + 1];
        weights[0] = 1.0;
        Self {
            radius: 0,
            step: 1,
            weights,
        }
    }
}

/// 规格 19.2：乳剂散射的 Frieser 指数核，每个权重是连续核 `exp(-|x| / r) / (2 r)` 在那个像素区间上的
/// 积分：`w_0 = 1 − e^(−0.5 / r)`、`w_d = e^(−d / r) · sinh(0.5 / r)`，再归一；半宽 `ceil(3.5 r)`。
/// 当 `r_px < 0.05` 时退化为单位冲激。
///
/// 不取格点上的值（点采样）：核在原点是个尖，`r` 小于一两个像素时点采样把中心的权重取得太高，
/// 各尺度都比连续的核锐（规格 19.2 的实测）。
pub fn exp_kernel_1d(radius_px: f64) -> Kernel1D {
    if !radius_px.is_finite() || radius_px < 0.05 {
        return Kernel1D::identity();
    }
    let r = ((3.5 * radius_px).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS);
    let half = 0.5 / radius_px;
    let mut weights = [0.0; MAX_KERNEL_RADIUS + 1];
    weights[0] = 1.0 - (-half).exp();
    let mut sum = weights[0];
    for (d, w) in weights.iter_mut().enumerate().take(r + 1).skip(1) {
        *w = (-(d as f64) / radius_px).exp() * half.sinh();
        sum += 2.0 * *w;
    }
    for w in weights.iter_mut().take(r + 1) {
        *w /= sum;
    }
    Kernel1D {
        radius: r,
        step: 1,
        weights,
    }
}

/// 规格 19.2：片基光晕的径向剖面 `exp(−ρ / r)`（ρ 是到光点的距离）用几个圆对称的高斯叠加：
/// `(权重, σ / r)`，权重之和是 1，σ 从小到大。每个高斯各自可分离，叠加起来仍是圆的。
///
/// 拟合办法（规格 19.2）：ρ ∈ [0.1 r, 7 r]，最小二乘，误差是相对误差、按那一圈的能量
/// `ρ e^(−ρ / r)` 加权，约束权重之和为 1；σ 用确定性的坐标搜索。残差由测试
/// `halation_gaussians_fit_radial_exponential` 守住。
pub const HALATION_GAUSSIANS: [(f64, f64); 3] =
    [(0.1190, 0.5384), (0.4975, 1.2606), (0.3835, 2.3172)];

/// 光晕后两级的取样间隔：前一级的 σ 除以这个数，向下取整（规格 19.2）。前一级已经把间隔以上的频率
/// 压到 e^(−2π² · 0.6²) ≈ 8 × 10⁻⁴ 以下，隔着取样看不出来。
const HALATION_STEP_SIGMA: f64 = 0.6;

/// 误差函数：全是正项的级数 `erf(x) = 2 / √π · e^(−x²) Σ 2ⁿ x^(2n+1) / (2n+1)!!`，各平台结果一样。
fn erf(x: f64) -> f64 {
    let a = x.abs();
    if a > 6.0 {
        return x.signum();
    }
    let mut term = a;
    let mut sum = a;
    let mut n = 1.0;
    while term > 1e-18 * sum {
        term *= 2.0 * a * a / (2.0 * n + 1.0);
        sum += term;
        n += 1.0;
    }
    x.signum() * std::f64::consts::FRAC_2_SQRT_PI * (-a * a).exp() * sum
}

/// 规格 19.2：光晕第一级的高斯核，每个权重是连续高斯在那个像素区间上的积分（小图上 σ 不到一个像素，
/// 点采样会偏），再归一；半宽 `ceil(3.5 σ)`。`σ_px < 0.05` 时退化为单位冲激。
pub fn gaussian_interval_kernel_1d(sigma_px: f64) -> Kernel1D {
    if !sigma_px.is_finite() || sigma_px < 0.05 {
        return Kernel1D::identity();
    }
    let r = ((3.5 * sigma_px).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS);
    let scale = 1.0 / (std::f64::consts::SQRT_2 * sigma_px);
    let mut weights = [0.0; MAX_KERNEL_RADIUS + 1];
    let mut sum = 0.0;
    for (d, w) in weights.iter_mut().enumerate().take(r + 1) {
        let x = d as f64;
        *w = 0.5 * (erf((x + 0.5) * scale) - erf((x - 0.5) * scale));
        sum += if d == 0 { *w } else { 2.0 * *w };
    }
    for w in weights.iter_mut().take(r + 1) {
        *w /= sum;
    }
    Kernel1D {
        radius: r,
        step: 1,
        weights,
    }
}

/// 规格 19.2：光晕后两级的高斯核，每隔 `step` 个像素取一个样 `exp(−(d · step)² / (2 σ²))`，再归一；
/// 半宽 `ceil(3.5 σ / step)` 个样（最远不超过 [`MAX_KERNEL_RADIUS`] 个像素）。`σ_px < 0.05` 时退化为单位冲激。
fn gaussian_step_kernel_1d(sigma_px: f64, step: usize) -> Kernel1D {
    if !sigma_px.is_finite() || sigma_px < 0.05 {
        return Kernel1D::identity();
    }
    let sigma = sigma_px / step as f64;
    let r = ((3.5 * sigma).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS / step);
    let mut weights = [0.0; MAX_KERNEL_RADIUS + 1];
    let mut sum = 0.0;
    for (d, w) in weights.iter_mut().enumerate().take(r + 1) {
        let x = d as f64;
        *w = (-0.5 * x * x / (sigma * sigma)).exp();
        sum += if d == 0 { *w } else { 2.0 * *w };
    }
    for w in weights.iter_mut().take(r + 1) {
        *w /= sum;
    }
    Kernel1D {
        radius: r,
        step,
        weights,
    }
}

/// 规格 19.2：半径 `radius_px` 的光晕在光晕网格上的三级核。第一级把曝光模糊成 σ₁；第二级在第一级的
/// 结果上再模糊 √(σ₂² − σ₁²)，合起来是 σ₂；第三级同理。后两级的图已经平滑，隔着取样。
pub fn halation_kernels(radius_px: f64) -> [Kernel1D; HALATION_GAUSSIANS.len()] {
    let sigma = HALATION_GAUSSIANS.map(|(_, s)| s * radius_px);
    std::array::from_fn(|i| {
        if i == 0 {
            return gaussian_interval_kernel_1d(sigma[0]);
        }
        let step =
            ((sigma[i - 1] / HALATION_STEP_SIGMA).floor() as usize).clamp(1, MAX_KERNEL_RADIUS);
        let residual = (sigma[i] * sigma[i] - sigma[i - 1] * sigma[i - 1]).sqrt();
        gaussian_step_kernel_1d(residual, step)
    })
}

/// 规格 19.3：Nelson 高斯化学扩散核 `w(d) ∝ exp(-d² / (2 σ_px²))`，半宽 `ceil(3.0 * σ_px)`。
/// 当 `σ_px < 0.05` 时退化为单位冲激。
pub fn gaussian_kernel_1d(sigma_px: f64) -> Kernel1D {
    if !sigma_px.is_finite() || sigma_px < 0.05 {
        return Kernel1D::identity();
    }
    let r = ((3.0 * sigma_px).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS);
    let inv_2s2 = 0.5 / (sigma_px * sigma_px);
    let mut weights = [0.0; MAX_KERNEL_RADIUS + 1];
    let mut sum = 1.0;
    weights[0] = 1.0;
    for (d, w) in weights.iter_mut().enumerate().take(r + 1).skip(1) {
        let df = d as f64;
        let v = (-(df * df) * inv_2s2).exp();
        *w = v;
        sum += 2.0 * v;
    }
    for w in weights.iter_mut().take(r + 1) {
        *w /= sum;
    }
    Kernel1D {
        radius: r,
        step: 1,
        weights,
    }
}

/// 规格 19.4：3×3 染料云空间相关核（L2 归一化保持单位方差），返回 `[w_center, w_edge, w_corner]`。
pub fn grain_kernel_3x3(cloud_diameter_um: f64, pixel_um: f64) -> [f64; 3] {
    let tau = 0.35 * cloud_diameter_um / pixel_um;
    // τ < 0.32 时邻像素权重 exp(-1 / (2 τ²)) < 0.8%，退化为单像素可省去 8/9 的哈希运算且不影响 100% 视图与 UX-06 统计。
    if !tau.is_finite() || tau < 0.32 {
        return [1.0, 0.0, 0.0];
    }
    let inv_2t2 = 0.5 / (tau * tau);
    let wc = 1.0;
    let we = (-inv_2t2).exp();
    let wk = (-2.0 * inv_2t2).exp();
    let l2 = (wc * wc + 4.0 * we * we + 4.0 * wk * wk).sqrt();
    [wc / l2, we / l2, wk / l2]
}

/// 规格 19.4：Selwyn 面积缩放系数 `s_grain * sqrt(A_ap / (pixel_um² + π/4 · d_cloud²))`，
/// 满足 UX-06 缩放统计一致性（全分辨率渲染后经 m×m 面积平均缩小与直接缩小渲染一致）。
pub fn grain_scale(aperture_um: f64, cloud_diameter_um: f64, pixel_um: f64, strength: f64) -> f64 {
    if strength <= 0.0 {
        return 0.0;
    }
    let a_ap = FRAC_PI_4 * aperture_um * aperture_um;
    let a_eff = pixel_um * pixel_um + FRAC_PI_4 * cloud_diameter_um * cloud_diameter_um;
    strength * (a_ap / a_eff).sqrt()
}

/// 规格 19.4：纯 `u32` 整数哈希输出（高 24 位，跨后端逐位相同）。
#[inline]
pub fn grain_u32(gx: u32, gy: u32, channel: u32, sample: u32) -> u32 {
    let base = lowbias32(
        gx ^ lowbias32(gy.wrapping_add(GRAIN_ROW_SALT)) ^ channel.wrapping_mul(GRAIN_CHANNEL_MUL),
    );
    lowbias32(base.wrapping_add(sample.wrapping_mul(GRAIN_SAMPLE_MUL))) >> 8
}

/// 规格 19.4：4 路独立均匀随机数之和构成的零均值、单位方差类高斯变量 `z = √3 (u0 + u1 + u2 + u3 - 2)`。
#[inline]
pub fn grain_z(gx: u32, gy: u32, channel: u32) -> f64 {
    const INV_2_24: f64 = 1.0 / 16_777_216.0;
    let s = f64::from(grain_u32(gx, gy, channel, 0))
        + f64::from(grain_u32(gx, gy, channel, 1))
        + f64::from(grain_u32(gx, gy, channel, 2))
        + f64::from(grain_u32(gx, gy, channel, 3));
    3.0_f64.sqrt() * (s * INV_2_24 - 2.0)
}

/// 规格 19.4：3×3 空间相关噪声（对相邻全局坐标使用 `wrapping_add` 避免边界截断畸变与分块接缝）。
pub fn grain_correlated(gx: u32, gy: u32, channel: u32, w: [f64; 3]) -> f64 {
    let mut acc = w[0] * grain_z(gx, gy, channel);
    if w[1] != 0.0 {
        let xm = gx.wrapping_sub(1);
        let xp = gx.wrapping_add(1);
        let ym = gy.wrapping_sub(1);
        let yp = gy.wrapping_add(1);
        acc += w[1]
            * (grain_z(xm, gy, channel)
                + grain_z(xp, gy, channel)
                + grain_z(gx, ym, channel)
                + grain_z(gx, yp, channel));
        acc += w[2]
            * (grain_z(xm, ym, channel)
                + grain_z(xp, ym, channel)
                + grain_z(xm, yp, channel)
                + grain_z(xp, yp, channel));
    }
    acc
}

// ---------------------------------------------------------------------------
// 2D 图像空间算子（f64 参考实现，clamp-to-edge）
// ---------------------------------------------------------------------------

/// 1D 水平可分离卷积（三通道各自独立对称核，`clamp-to-edge`）。
pub fn convolve_h_3ch(src: &[[f64; 3]], size: Size, kernels: &[Kernel1D; 3]) -> Vec<[f64; 3]> {
    let (w, h) = (size.width as usize, size.height as usize);
    let mut dst = vec![[0.0; 3]; w * h];
    let max_x = (w - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut out = [0.0; 3];
            for (k, slot) in out.iter_mut().enumerate() {
                let ker = &kernels[k];
                let mut sum = ker.weights[0] * src[row + x][k];
                for (d, &weight) in ker.weights.iter().enumerate().take(ker.radius + 1).skip(1) {
                    let di = (d * ker.step) as isize;
                    let xl = (x as isize - di).clamp(0, max_x) as usize;
                    let xr = (x as isize + di).clamp(0, max_x) as usize;
                    sum += weight * (src[row + xl][k] + src[row + xr][k]);
                }
                *slot = sum;
            }
            dst[row + x] = out;
        }
    }
    dst
}

/// 1D 垂直可分离卷积（三通道各自独立对称核，`clamp-to-edge`）。
pub fn convolve_v_3ch(src: &[[f64; 3]], size: Size, kernels: &[Kernel1D; 3]) -> Vec<[f64; 3]> {
    let (w, h) = (size.width as usize, size.height as usize);
    let mut dst = vec![[0.0; 3]; w * h];
    let max_y = (h - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut out = [0.0; 3];
            for (k, slot) in out.iter_mut().enumerate() {
                let ker = &kernels[k];
                let mut sum = ker.weights[0] * src[row + x][k];
                for (d, &weight) in ker.weights.iter().enumerate().take(ker.radius + 1).skip(1) {
                    let di = (d * ker.step) as isize;
                    let yu = (y as isize - di).clamp(0, max_y) as usize;
                    let yd = (y as isize + di).clamp(0, max_y) as usize;
                    sum += weight * (src[yu * w + x][k] + src[yd * w + x][k]);
                }
                *slot = sum;
            }
            dst[row + x] = out;
        }
    }
    dst
}

/// 规格 19.2：光晕低频图 = Σ 权重 · 各级模糊的结果（级联，见 [`halation_kernels`]）。
pub fn halation_blur(src: &[[f64; 3]], size: Size, radius_px: f64) -> Vec<[f64; 3]> {
    let mut out = vec![[0.0; 3]; src.len()];
    let mut level = src.to_vec();
    for ((weight, _), kernel) in HALATION_GAUSSIANS.iter().zip(halation_kernels(radius_px)) {
        let kernels = [kernel; 3];
        let tmp = convolve_h_3ch(&level, size, &kernels);
        level = convolve_v_3ch(&tmp, size, &kernels);
        for (acc, value) in out.iter_mut().zip(&level) {
            for k in 0..3 {
                acc[k] += weight * value[k];
            }
        }
    }
    out
}

/// 与 `spatial.wgsl` 的 `area_overlap` 完全一致的面积重叠权重表。
fn area_overlaps(x: u32, source: u32, size: u32) -> Vec<(u32, f64)> {
    let i0 = (u64::from(x) * u64::from(source)) / u64::from(size);
    let i1 = ((u64::from(x) + 1) * u64::from(source) - 1) / u64::from(size);
    let src64 = u64::from(source);
    let sz64 = u64::from(size);
    let mut out = Vec::with_capacity((i1 - i0 + 1) as usize);
    for i in i0..=i1 {
        let lo = (i * sz64).max(u64::from(x) * src64);
        let hi = ((i + 1) * sz64).min((u64::from(x) + 1) * src64);
        let o = hi.saturating_sub(lo);
        let w = if o == src64 {
            1.0
        } else {
            o as f64 / src64 as f64
        };
        out.push((i as u32, w));
    }
    out
}

/// 精确面积平均降采样（与 `input_transform` 规格及 `spatial.wgsl` 严格一致）。
pub fn downsample_area_rgb(src: &[[f64; 3]], src_size: Size, dst_size: Size) -> Vec<[f64; 3]> {
    if src_size == dst_size {
        return src.to_vec();
    }
    let sw = src_size.width as usize;
    let (dw, dh) = (dst_size.width as usize, dst_size.height as usize);
    let mut dst = vec![[0.0; 3]; dw * dh];
    let xs: Vec<_> = (0..dst_size.width)
        .map(|x| area_overlaps(x, src_size.width, dst_size.width))
        .collect();
    for dy in 0..dst_size.height {
        let ys = area_overlaps(dy, src_size.height, dst_size.height);
        let row = dy as usize * dw;
        for dx in 0..dst_size.width {
            let mut acc = [0.0; 3];
            for &(sy, wy) in &ys {
                let srow = sy as usize * sw;
                let mut row_acc = [0.0; 3];
                for &(sx, wx) in &xs[dx as usize] {
                    let p = src[srow + sx as usize];
                    row_acc[0] += wx * p[0];
                    row_acc[1] += wx * p[1];
                    row_acc[2] += wx * p[2];
                }
                acc[0] += wy * row_acc[0];
                acc[1] += wy * row_acc[1];
                acc[2] += wy * row_acc[2];
            }
            dst[row + dx as usize] = acc;
        }
    }
    dst
}

/// 中心对齐双线性采样（`clamp-to-edge`，规格第 19.2 节）。
pub fn bilinear_sample_rgb(
    src: &[[f64; 3]],
    src_size: Size,
    full_size: Size,
    gx: u32,
    gy: u32,
) -> [f64; 3] {
    let sw = src_size.width as i64;
    let sh = src_size.height as i64;
    let u = (f64::from(gx) + 0.5) * f64::from(src_size.width) / f64::from(full_size.width) - 0.5;
    let v = (f64::from(gy) + 0.5) * f64::from(src_size.height) / f64::from(full_size.height) - 0.5;
    let x0 = u.floor() as i64;
    let y0 = v.floor() as i64;
    let fx = u - x0 as f64;
    let fy = v - y0 as f64;
    let cx = |x: i64| x.clamp(0, sw - 1) as usize;
    let cy = |y: i64| y.clamp(0, sh - 1) as usize;
    let stride = src_size.width as usize;
    let p00 = src[cy(y0) * stride + cx(x0)];
    let p10 = src[cy(y0) * stride + cx(x0 + 1)];
    let p01 = src[cy(y0 + 1) * stride + cx(x0)];
    let p11 = src[cy(y0 + 1) * stride + cx(x0 + 1)];
    std::array::from_fn(|k| {
        (p00[k] * (1.0 - fx) + p10[k] * fx) * (1.0 - fy) + (p01[k] * (1.0 - fx) + p11[k] * fx) * fy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同半径轴向和对角的最大相对差（规格 19.2）：离光点 4 r 以内、4 r 到 6 r。
    const MAX_ANISOTROPY: f64 = 0.02;
    const MAX_ANISOTROPY_FAR: f64 = 0.05;

    #[test]
    fn kernels_are_normalized() {
        for r in [0.01, 0.25, 1.0, 4.5, 15.0] {
            let k = exp_kernel_1d(r);
            let sum = k.weights[0] + 2.0 * k.weights[1..=k.radius].iter().sum::<f64>();
            assert!((sum - 1.0).abs() < 1e-12, "exp r={r}: sum={sum}");
        }
        for s in [0.01, 0.5, 2.5, 10.0, 25.0] {
            let k = gaussian_kernel_1d(s);
            let sum = k.weights[0] + 2.0 * k.weights[1..=k.radius].iter().sum::<f64>();
            assert!((sum - 1.0).abs() < 1e-12, "gauss s={s}: sum={sum}");
            let k = gaussian_interval_kernel_1d(s);
            let sum = k.weights[0] + 2.0 * k.weights[1..=k.radius].iter().sum::<f64>();
            assert!((sum - 1.0).abs() < 1e-12, "interval gauss s={s}: sum={sum}");
        }
        for r in [0.01, 0.25, 1.0, 3.556, 15.0] {
            for k in halation_kernels(r) {
                let sum = k.weights[0] + 2.0 * k.weights[1..=k.radius].iter().sum::<f64>();
                assert!((sum - 1.0).abs() < 1e-12, "光晕 r={r}: sum={sum}");
                assert!(k.radius * k.step <= MAX_KERNEL_RADIUS);
            }
        }
        let total: f64 = HALATION_GAUSSIANS.iter().map(|&(w, _)| w).sum();
        assert!((total - 1.0).abs() < 1e-12, "光晕各高斯的权重之和 {total}");
    }

    /// 规格 19.2：乳剂散射核是连续的 `exp(−|x| / r) / (2 r)` 在像素区间上的积分（再归一，截断在 3.5 r）。
    #[test]
    fn exp_kernel_integrates_pixel_intervals() {
        for r in [0.1, 0.32, 1.0, 2.5] {
            let k = exp_kernel_1d(r);
            let integral = |d: usize| {
                // 指数在原点是个尖，从像素区间里把原点分开积分。
                const STEPS: usize = 20_000;
                let (lo, hi) = (d as f64 - 0.5, d as f64 + 0.5);
                (0..STEPS)
                    .map(|i| {
                        let x = lo + (hi - lo) * (i as f64 + 0.5) / STEPS as f64;
                        (-x.abs() / r).exp() / (2.0 * r) / STEPS as f64
                    })
                    .sum::<f64>()
            };
            let raw: Vec<f64> = (0..=k.radius).map(integral).collect();
            let total = raw[0] + 2.0 * raw[1..].iter().sum::<f64>();
            for (d, value) in raw.iter().enumerate() {
                let expected = value / total;
                assert!(
                    (k.weights[d] - expected).abs() < 2e-5,
                    "r={r} d={d}: {} 对 {expected}",
                    k.weights[d]
                );
            }
        }
    }

    /// 连续的径向剖面：归一的 `exp(−ρ)`（ρ 以 r 为单位）和它的多高斯拟合。
    fn radial_exponential(rho: f64) -> f64 {
        (-rho).exp() / std::f64::consts::TAU
    }

    fn radial_gaussians(rho: f64) -> f64 {
        HALATION_GAUSSIANS
            .iter()
            .map(|&(w, s)| w * (-0.5 * rho * rho / (s * s)).exp() / (std::f64::consts::TAU * s * s))
            .sum()
    }

    /// 规格 19.2：多高斯对径向指数的残差。`exp(−ρ / r)` 在 0.3 r 到 6 r 之间跨 300 倍；中心 0.3 r 以内
    /// （135 画幅约 1 个光晕网格像素）高斯叠加比尖峰低，光点本身盖住，不要求。
    #[test]
    fn halation_gaussians_fit_radial_exponential() {
        let mut worst = (0.0f64, 0.0);
        for n in 0..=570 {
            let rho = 0.3 + f64::from(n) * 0.01;
            let e = radial_gaussians(rho) / radial_exponential(rho) - 1.0;
            if e.abs() > worst.0.abs() {
                worst = (e, rho);
            }
        }
        // 包围能量：半径 ρ 以内的光占多少。
        let mut energy = 0.0f64;
        for n in 1..=1200 {
            let rho = f64::from(n) * 0.01;
            let exact = 1.0 - (1.0 + rho) * (-rho).exp();
            let fit: f64 = HALATION_GAUSSIANS
                .iter()
                .map(|&(w, s)| w * (1.0 - (-0.5 * rho * rho / (s * s)).exp()))
                .sum();
            energy = energy.max((fit - exact).abs());
        }
        let moment: f64 = HALATION_GAUSSIANS
            .iter()
            .map(|&(w, s)| 2.0 * w * s * s)
            .sum();
        eprintln!(
            "光晕径向剖面：0.3–6 r 相对残差最大 {:+.2}%（{:.2} r 处，阈值 6%），包围能量最大差 {:.2}%（阈值 0.5%），均方半径 {:.3} r²（指数 6）",
            100.0 * worst.0,
            worst.1,
            100.0 * energy,
            moment
        );
        assert!(worst.0.abs() <= 0.06);
        assert!(energy <= 0.005);
    }

    /// 规格 19.2：点光源的光晕是圆的。光晕网格上放一个点，同半径的轴向和对角（轴向在 ln 上按三点抛物线
    /// 插到对角的半径）之比；能量守恒。半径取胶片包的范围（220–260 μm，光晕网格 70.3 μm/px）。
    #[test]
    fn halation_is_round() {
        let size = Size::new(161, 161);
        let c = 80usize;
        let mut point = vec![[0.0; 3]; size.pixels() as usize];
        point[c * 161 + c] = [1.0; 3];
        for radius_um in [220.0, 250.0, 260.0] {
            let radius_px = radius_um / (36_000.0 / 512.0);
            let blurred = halation_blur(&point, size, radius_px);
            let total: f64 = blurred.iter().map(|v| v[0]).sum();
            assert!((total - 1.0).abs() < 1e-9, "能量守恒：{total}");
            let at = |x: usize, y: usize| blurred[(c + y) * 161 + c + x][1];
            let mut worst = (0.0f64, 0.0);
            let mut far = (0.0f64, 0.0);
            let mut step = 1;
            loop {
                let rho = step as f64 * std::f64::consts::SQRT_2;
                if rho > 6.0 * radius_px {
                    break;
                }
                let i = rho.floor() as usize;
                let f = rho - i as f64;
                let [p0, p1, p2] = [i - 1, i, i + 1].map(|x| at(x, 0).ln());
                let axis = (p1 + 0.5 * f * (p2 - p0) + 0.5 * f * f * (p2 - 2.0 * p1 + p0)).exp();
                let e = axis / at(step, step) - 1.0;
                let slot = if rho <= 4.0 * radius_px {
                    &mut worst
                } else {
                    &mut far
                };
                if e.abs() > slot.0.abs() {
                    *slot = (e, rho / radius_px);
                }
                step += 1;
            }
            eprintln!(
                "光晕 {radius_um} μm（{radius_px:.2} px）：同半径轴向比对角，4 r 以内最大 {:+.2}%（{:.1} r，阈值 {:.0}%），4–6 r {:+.2}%（{:.1} r，阈值 {:.0}%）",
                100.0 * worst.0,
                worst.1,
                100.0 * MAX_ANISOTROPY,
                100.0 * far.0,
                far.1,
                100.0 * MAX_ANISOTROPY_FAR,
            );
            assert!(worst.0.abs() <= MAX_ANISOTROPY);
            assert!(far.0.abs() <= MAX_ANISOTROPY_FAR);
        }
    }

    #[test]
    fn grain_z_has_zero_mean_and_unit_variance() {
        let mut sum = 0.0;
        let mut sum2 = 0.0;
        let n = 100_000u32;
        for i in 0..n {
            let z = grain_z(i % 500, i / 500, i % 3);
            sum += z;
            sum2 += z * z;
        }
        let mean = sum / f64::from(n);
        let var = sum2 / f64::from(n) - mean * mean;
        assert!(mean.abs() < 0.01, "mean={mean}");
        assert!((var - 1.0).abs() < 0.02, "var={var}");
    }

    /// UX-06 缩放一致性验收判据（规格第 19.4 节）：
    /// 全分辨率渲染均匀灰块颗粒后按 m×m（m = 2、4）面积平均缩小，与直接在缩小分辨率下渲染的统计比对：
    /// 均值差 ≤ 0.002，标准差相对误差 ≤ 10%。
    #[test]
    fn ux06_grain_downscale_statistical_consistency() {
        let full = Size::new(512, 512);
        let base_c = 0.70;
        let sigma_48 = 0.0065;
        let aperture_um = 48.0;
        let cloud_um = 12.0;

        // 模拟 6000 px 满幅（pixel_um = 6 μm）局部 512×512 块，分别缩小 2×（12 μm）与 4×（24 μm）。
        let px_full = 6.0;
        let w_full = grain_kernel_3x3(cloud_um, px_full);
        let scale_full = grain_scale(aperture_um, cloud_um, px_full, 1.0);
        let full_img: Vec<f64> = (0..full.height)
            .flat_map(|y| {
                (0..full.width).map(move |x| {
                    (base_c + scale_full * sigma_48 * grain_correlated(x, y, 1, w_full)).max(0.0)
                })
            })
            .collect();

        for m in [2u32, 4u32] {
            let dw = full.width / m;
            let dh = full.height / m;
            // 路径 A：全分辨率经 m×m 面积平均缩小。
            let mut down_a = Vec::with_capacity((dw * dh) as usize);
            for y in 0..dh {
                for x in 0..dw {
                    let mut acc = 0.0;
                    for dy in 0..m {
                        for dx in 0..m {
                            acc += full_img[((y * m + dy) * full.width + (x * m + dx)) as usize];
                        }
                    }
                    down_a.push(acc / f64::from(m * m));
                }
            }
            // 路径 B：直接在缩小 m 倍的尺度渲染。
            let px_down = px_full * f64::from(m);
            let w_down = grain_kernel_3x3(cloud_um, px_down);
            let scale_down = grain_scale(aperture_um, cloud_um, px_down, 1.0);
            let down_b: Vec<f64> = (0..dh)
                .flat_map(|y| {
                    (0..dw).map(move |x| {
                        (base_c + scale_down * sigma_48 * grain_correlated(x, y, 1, w_down))
                            .max(0.0)
                    })
                })
                .collect();

            let stats = |vals: &[f64]| {
                let mean = vals.iter().sum::<f64>() / vals.len() as f64;
                let var =
                    vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / vals.len() as f64;
                (mean, var.sqrt())
            };
            let (ma, sa) = stats(&down_a);
            let (mb, sb) = stats(&down_b);
            let mean_diff = (ma - mb).abs();
            let std_rel = (sa - sb).abs() / sa.max(1e-12);
            eprintln!(
                "UX-06 颗粒缩放一致性（{m}×，{px_full}→{px_down} μm）：均值差 {mean_diff:.5}（≤0.002），标准差 A={sa:.5} B={sb:.5} 相对差 {:.2}%（≤10%）",
                std_rel * 100.0
            );
            assert!(mean_diff <= 0.002, "m={m} mean_diff={mean_diff}");
            assert!(std_rel <= 0.10, "m={m} std_rel={std_rel}");
        }
    }
}
