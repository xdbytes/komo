//! M4 空间算子、大半径光晕、DIR 化学扩散与物理颗粒的 f64 参考实现与共享核计算
//! （`docs/specs/film-model.md` 第 19 节，D-35）。
//!
//! 卷积核、降采样尺寸、物理尺度和颗粒权重在 CPU 上由本模块算好，参考实现和 GPU 共用同一套数值，
//! 边界延拓统一为 `clamp-to-edge`，确保 f64 参考、整幅 GPU、按图块 GPU 严格对齐。

use std::f64::consts::{FRAC_2_SQRT_PI, PI, SQRT_2, TAU};

use super::frame::Frame;
use crate::display_encode::reference::lowbias32;
use crate::pipeline::Size;

/// 片基反射光晕降采样图的最大长边（px，规格第 19.2 节）。
pub const HALATION_MAX_LONG_EDGE: u32 = 512;
/// 1D 可分离卷积核的最大半宽（个样），每通道最多 `2 * 64 + 1 = 129` 个采样。
pub const MAX_KERNEL_RADIUS: usize = 64;
/// DIR 化学扩散的降采样倍数上限（规格第 19.3 节）。
pub const DIR_MAX_STEP: usize = 8;
/// DIR 低分辨率格子在图的每一边多留的格数：最外面那格的支撑全在图外（规格第 19.3 节）。
pub const DIR_GRID_PAD: i64 = 3;
/// 颗粒相关核的最大半宽（px，规格第 19.4 节）：工作组共享内存 `(8 + 2 · 8)² = 576` 个样。
pub const GRAIN_MAX_RADIUS: usize = 8;

/// 光晕高光软阈值 ψ 的零起晕阈值 E_thr（线性曝光，含 2^曝光；规格第 19.2 节）。
pub const HALATION_THRESHOLD: f64 = 0.48;
/// ψ 的归一化尺度 w（规格第 19.2 节；令 t = max(v − E_thr, 0) / w，在截顶白 v = 1 处对齐原定稿强度）。
pub const HALATION_SCALE: f64 = 0.38;
/// 跨卷背层反射因子 ρ_stock = clamp(h_R / 0.04, 0, 1) 的参考权重（规格第 19.2 节）。
pub const HALATION_REFERENCE_WEIGHT: f64 = 0.04;
/// 本卷默认档增益 g₀ = 0.18 ρ_stock（规格第 19.2 节；方案原稿 0.35，2026-12-01 项目所有者看实拍后定）。
pub const HALATION_DEFAULT_GAIN: f64 = 0.18;
/// 全库统一的强光晕增益上限 g_max（规格第 19.2 节；方案原稿 2.6，2026-12-01 项目所有者看实拍后定）。
pub const HALATION_MAX_GAIN: f64 = 1.3;
/// 滑块默认值对应的 u₀ = 25 / 100（规格第 19.2 节）。
pub const HALATION_DEFAULT_FRACTION: f64 = 0.25;

/// 规格 19.2：单段光滑高光软阈值 `ψ(v) = ln(1 + t³ / (t² + 1))`，其中 `t = max(v − E_thr, 0) / w`。
/// 阈值处严格 `C²`（`ψ = ψ′ = ψ″ = 0`），阈值以上 `C∞` 且严格递增，高曝光下每多 1 档渐近增量 `ln 2`。
pub fn halation_source(v: f64) -> f64 {
    if v <= HALATION_THRESHOLD {
        return 0.0;
    }
    let t = (v - HALATION_THRESHOLD) / HALATION_SCALE;
    let t2 = t * t;
    (t * (t2 / (t2 + 1.0))).ln_1p()
}

/// 规格 19.2：滑块 `halation`（0–100）、胶片包红层的光晕权重 `weight_r` 下的叠加增益：
/// 单段光滑幂函数 `g(u) = g_max · u^p`，其中 `p = ln(g₀ / g_max) / ln(u₀)`，
/// 精确通过 `(0, 0)`、`(0.25, g₀)`（`g₀ = 0.18 ρ_stock`）与 `(1, g_max)`（`g_max = 1.3`），无分段折点。
pub fn halation_gain(halation: f64, weight_r: f64) -> f64 {
    let rho = (weight_r / HALATION_REFERENCE_WEIGHT).clamp(0.0, 1.0);
    let g0 = HALATION_DEFAULT_GAIN * rho;
    let u = (halation / 100.0).clamp(0.0, 1.0);
    if u <= 0.0 || g0 <= 0.0 {
        return 0.0;
    }
    let p = (g0 / HALATION_MAX_GAIN).ln() / HALATION_DEFAULT_FRACTION.ln();
    HALATION_MAX_GAIN * u.powf(p)
}

/// 规格 19.2：光晕叠回的通道色比 c_ref：彩色是胶片包 `halation_weight` 的比 (1, h_G / h_R, h_B / h_R)
/// （h_R 为 0 时只有红层），黑白三通道相同。
pub fn halation_color(weight: [f64; 3], mono: bool) -> [f64; 3] {
    if mono {
        [1.0; 3]
    } else if weight[0] > 0.0 {
        [1.0, weight[1] / weight[0], weight[2] / weight[0]]
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// 颗粒哈希常数（与 WGSL 严格一致）。
pub const GRAIN_ROW_SALT: u32 = 0x632b_e5ab;
pub const GRAIN_CHANNEL_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_FRAME_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_FRAME_SALT: u32 = 0x85eb_ca6b;
/// 颗粒的 4 个字节之和的均值（规格第 19.4 节）。
pub const GRAIN_SUM_MEAN: f64 = 510.0;
/// 颗粒的 4 个字节之和的方差：`4 · (256² − 1) / 12`（规格第 19.4 节）。
pub const GRAIN_SUM_VARIANCE: f64 = 21_845.0;

/// 单个像素的物理边长（μm/px，规格第 19.1 节）。
pub fn pixel_um(full_size: Size, frame: Frame) -> f64 {
    let long_edge = full_size.width.max(full_size.height).max(1) as f64;
    (frame.long_edge_mm() * 1000.0) / long_edge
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

/// 光晕后两级取样间隔的上限（像素）。135 到 6×9 用不到；画幅小、半径大时不限制的话，隔着取样的残余在
/// Super 16 上让同半径的轴向和对角差到 3%（规格 19.2）。
const HALATION_MAX_STEP: usize = 8;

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
    x.signum() * FRAC_2_SQRT_PI * (-a * a).exp() * sum
}

/// 规格 19.2：光晕第一级的高斯核，每个权重是连续高斯在那个像素区间上的积分（小图上 σ 不到一个像素，
/// 点采样会偏），再归一；半宽 `ceil(3.5 σ)`。`σ_px < 0.05` 时退化为单位冲激。
pub fn gaussian_interval_kernel_1d(sigma_px: f64) -> Kernel1D {
    if !sigma_px.is_finite() || sigma_px < 0.05 {
        return Kernel1D::identity();
    }
    let r = ((3.5 * sigma_px).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS);
    let scale = 1.0 / (SQRT_2 * sigma_px);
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
/// 半宽 `ceil(3.5 σ / step)` 个样。`σ_px < 0.05` 时退化为单位冲激。DIR 的低分辨率格子也用它（`step = 1`）。
fn gaussian_step_kernel_1d(sigma_px: f64, step: usize) -> Kernel1D {
    if !sigma_px.is_finite() || sigma_px < 0.05 {
        return Kernel1D::identity();
    }
    let sigma = sigma_px / step as f64;
    let r = ((3.5 * sigma).ceil() as usize).clamp(1, MAX_KERNEL_RADIUS);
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
            ((sigma[i - 1] / HALATION_STEP_SIGMA).floor() as usize).clamp(1, HALATION_MAX_STEP);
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

/// 规格 19.3：DIR 化学扩散的算法。`step = 1` 是逐像素的直接卷积；`step ≥ 2` 是每 `step` 个像素一格的低
/// 分辨率格子上的卷积（三次 B 样条降采样、高斯、三次 B 样条插值），格子按整图坐标对齐。
#[derive(Clone, Copy, Debug)]
pub struct DirBlur {
    pub step: usize,
    /// `step = 1` 时是逐像素的核，否则是格子上的核。
    pub kernels: [Kernel1D; 3],
}

impl DirBlur {
    /// `sigma_px` 是三层的扩散标准差（像素）。
    pub fn new(sigma_px: [f64; 3]) -> Self {
        let smallest = sigma_px.iter().copied().fold(f64::INFINITY, f64::min);
        let step = if smallest.is_finite() {
            (((smallest + 0.4) / 1.5).floor() as usize).clamp(1, DIR_MAX_STEP)
        } else {
            1
        };
        if step == 1 {
            return Self {
                step,
                kernels: sigma_px.map(gaussian_kernel_1d),
            };
        }
        let cells = step as f64;
        // 降采样、插值两次三次 B 样条各有方差 1/3（格²），剩下的由格子上的高斯补。
        let residual = sigma_px.map(|s| ((s / cells) * (s / cells) - 2.0 / 3.0).max(0.0).sqrt());
        Self {
            step,
            kernels: residual.map(|s| gaussian_step_kernel_1d(s, 1)),
        }
    }

    /// 什么也不用模糊（三层都退化成单位冲激）。
    pub fn is_identity(&self) -> bool {
        self.step == 1 && self.kernels.iter().all(|k| k.radius == 0)
    }

    fn radius(&self) -> usize {
        self.kernels.iter().map(|k| k.radius).max().unwrap_or(0)
    }

    /// 单侧边距（像素）：一个输出像素最远用到多远的输入像素。
    pub fn halo(&self) -> usize {
        if self.step == 1 {
            self.radius()
        } else {
            // 插值 2 格、卷积 radius 格、降采样 2 格。
            (self.radius() + 4) * self.step
        }
    }
}

/// 三次 B 样条 `β(u)`。
fn cubic_b_spline(u: f64) -> f64 {
    let a = u.abs();
    if a < 1.0 {
        2.0 / 3.0 - a * a + 0.5 * a * a * a
    } else if a < 2.0 {
        (2.0 - a).powi(3) / 6.0
    } else {
        0.0
    }
}

/// 规格 19.3：降采样的抽头。第 `j` 格用整图坐标 `j · step + first + n` 处的像素，权重是返回的第 `n` 个
/// （和恒为 1）。`step` 是偶数时 `4 · step` 个，奇数时 `4 · step − 1` 个。
pub fn dir_decimation(step: usize) -> (i64, Vec<f64>) {
    let m = step as f64;
    let center = (m - 1.0) / 2.0;
    let first = (center - 2.0 * m).floor() as i64 + 1;
    let last = (center + 2.0 * m).ceil() as i64 - 1;
    let weights = (first..=last)
        .map(|x| cubic_b_spline((x as f64 - center) / m) / m)
        .collect();
    (first, weights)
}

/// 规格 19.3：整图坐标 `x ≡ phase (mod step)` 的像素的插值：用第 `⌊x / step⌋ + shift + n` 格（n = 0–3），
/// 权重是返回的第 `n` 个（和恒为 1）。
pub fn dir_interpolation(step: usize, phase: usize) -> (i64, [f64; 4]) {
    let m = step as f64;
    let u = (phase as f64 - (m - 1.0) / 2.0) / m;
    let base = u.floor();
    let shift = base as i64 - 1;
    (
        shift,
        std::array::from_fn(|n| cubic_b_spline(u - (base - 1.0 + n as f64))),
    )
}

/// 低分辨率格子盖住整图坐标 `[origin, origin + length)` 的那一段：第一格的编号和格数（两边各多留
/// [`DIR_GRID_PAD`] 格）。格数只由 `length` 定，不随对齐变：图块的纹理尺寸相同就能复用，多出来的那一格
/// 全在范围外，值是边上的常数。
pub fn dir_grid(origin: u32, length: u32, step: usize) -> (i64, u32) {
    let m = step as u32;
    let first = i64::from(origin / m) - DIR_GRID_PAD;
    let count = (length - 1) / m + 2 + 2 * DIR_GRID_PAD as u32;
    (first, count)
}

/// 规格 19.4：颗粒的一维相关核，`weights[|i|]`（`i ∈ [−radius, radius]`，对称，可正可负）。二维核是
/// `weights[|i|] · weights[|j|]`，加权和的标准差是 48 μm 孔径 σ 的 [`GrainKernel::gain`] 倍。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainKernel {
    pub radius: usize,
    pub weights: [f64; GRAIN_MAX_RADIUS + 1],
}

impl GrainKernel {
    /// 一维核的自相关 `A(m) = Σ k_i k_(i+m)`。
    pub fn autocorrelation(&self, m: usize) -> f64 {
        let r = self.radius as i64;
        let at = |i: i64| {
            if i.abs() <= r {
                self.weights[i.unsigned_abs() as usize]
            } else {
                0.0
            }
        };
        (-r..=r).map(|i| at(i) * at(i + m as i64)).sum()
    }

    /// 单像素的标准差是 48 μm 孔径 σ 的几倍（`√ΣΣ (k_i k_j)² = Σ k_i²`）。
    pub fn gain(&self) -> f64 {
        self.autocorrelation(0)
    }
}

/// 规格 19.4：高斯染料云的标准差（μm）：和直径 `d` 的均匀圆盘二阶矩相同。
fn cloud_sigma(cloud_diameter_um: f64) -> f64 {
    cloud_diameter_um / 4.0
}

/// 规格 19.4：一维协方差 `c(m)`（1/μm）：宽 2 p 的三角形（两个像素面积的互相关）和方差 `s² = 2 σ_c²` 的
/// 高斯的卷积，在 `m · p` 处的值。
pub fn grain_covariance(cloud_diameter_um: f64, pixel_um: f64, m: usize) -> f64 {
    let s = SQRT_2 * cloud_sigma(cloud_diameter_um);
    let p = pixel_um;
    if s < 1e-6 * p {
        // 没有云：只剩三角形，m = 0 是 1 / p，其余是 0。
        return if m == 0 { 1.0 / p } else { 0.0 };
    }
    let f = |x: f64| {
        0.5 * x * (1.0 + erf(x / (SQRT_2 * s))) + s / TAU.sqrt() * (-0.5 * x * x / (s * s)).exp()
    };
    let x = m as f64 * p;
    (f(x + p) - 2.0 * f(x) + f(x - p)) / (p * p)
}

/// 规格 19.4：直径 `aperture_um` 的圆孔径量到的方差（除以噪声的谱密度 `S₀`，1/μm²）：
/// `V = 4 / (π D²) · [1 − e^(−x) (I₀(x) + I₁(x))]`，`x = D² / (4 s²)`。贝塞尔函数用积分式
/// `e^(−x) (I₀ + I₁) = 1/π ∫₀^π e^(x (cos θ − 1)) (1 + cos θ) dθ`，梯形法（周期函数，收敛很快）。
pub fn grain_aperture_variance(aperture_um: f64, cloud_diameter_um: f64) -> f64 {
    const STEPS: usize = 2048;
    let area = PI / 4.0 * aperture_um * aperture_um;
    let s2 = 2.0 * cloud_sigma(cloud_diameter_um).powi(2);
    if s2 < 1e-6 * aperture_um * aperture_um {
        return 1.0 / area;
    }
    let x = aperture_um * aperture_um / (4.0 * s2);
    let integrand = |n: usize| {
        let c = (PI * n as f64 / STEPS as f64).cos();
        (x * (c - 1.0)).exp() * (1.0 + c)
    };
    let sum = 0.5 * (integrand(0) + integrand(STEPS)) + (1..STEPS).map(integrand).sum::<f64>();
    (1.0 - sum / STEPS as f64) / area
}

/// 规格 19.4：颗粒的一维相关核，由“白噪声 ⊗ 高斯染料云 ⊗ 像素面积”的协方差定，幅度按
/// `aperture_um` 的圆孔径归一（σ 正好是手册的 48 μm 值）。
pub fn grain_kernel(aperture_um: f64, cloud_diameter_um: f64, pixel_um: f64) -> GrainKernel {
    let norm = grain_aperture_variance(aperture_um, cloud_diameter_um).sqrt();
    let c = |m: usize| grain_covariance(cloud_diameter_um, pixel_um, m) / norm;
    // Σ k：零频功率 (Σ k)² = Σ c(m) = 1 / (p √V)。
    let sum = (1.0 / (pixel_um * norm)).sqrt();
    let q = cloud_diameter_um / pixel_um;
    let mut weights = [0.0; GRAIN_MAX_RADIUS + 1];
    if q <= GRAIN_RADIUS_1_LIMIT {
        let k1 = (2.0 * sum - (6.0 * c(0) - 2.0 * sum * sum).max(0.0).sqrt()) / 6.0;
        weights[0] = sum - 2.0 * k1;
        weights[1] = k1;
        return GrainKernel { radius: 1, weights };
    }
    let sigma = (q * q / 16.0 + 1.0 / 12.0).sqrt();
    let radius = if q <= GRAIN_RADIUS_2_LIMIT {
        2
    } else {
        ((3.0 * sigma).ceil() as usize).min(GRAIN_MAX_RADIUS)
    };
    let mut total = 0.0;
    for (i, w) in weights.iter_mut().enumerate().take(radius + 1) {
        let x = i as f64;
        *w = (-0.5 * x * x / (sigma * sigma)).exp();
        total += if i == 0 { *w } else { 2.0 * *w };
    }
    for w in weights.iter_mut().take(radius + 1) {
        *w *= sum / total;
    }
    if radius == 2 {
        let [k0, k1, k2] = fit_radius_2([weights[0], weights[1], weights[2]], sum, c(0), c(1));
        weights[..3].copy_from_slice(&[k0, k1, k2]);
    }
    GrainKernel { radius, weights }
}

/// 核半宽是 1、2 的 `q = d / p` 上限（规格第 19.4 节）。
const GRAIN_RADIUS_1_LIMIT: f64 = 1.1;
const GRAIN_RADIUS_2_LIMIT: f64 = 3.25;

/// 规格 19.4：`R = 2` 的核，解 `k₀ + 2 k₁ + 2 k₂ = sum`、`A(0) = c0`、`A(1) = c1`。`k₀` 用第一式消掉，
/// 剩下两个未知数用牛顿法，从 `start` 起步。
fn fit_radius_2(start: [f64; 3], sum: f64, c0: f64, c1: f64) -> [f64; 3] {
    const STEPS: usize = 16;
    let [_, mut k1, mut k2] = start;
    for _ in 0..STEPS {
        let k0 = sum - 2.0 * k1 - 2.0 * k2;
        let f0 = k0 * k0 + 2.0 * k1 * k1 + 2.0 * k2 * k2 - c0;
        let f1 = 2.0 * k0 * k1 + 2.0 * k1 * k2 - c1;
        // ∂k₀/∂k₁ = ∂k₀/∂k₂ = −2。
        let j00 = -4.0 * k0 + 4.0 * k1;
        let j01 = -4.0 * k0 + 4.0 * k2;
        let j10 = 2.0 * k0 - 4.0 * k1 + 2.0 * k2;
        let j11 = -4.0 * k1 + 2.0 * k1;
        let det = j00 * j11 - j01 * j10;
        if det.abs() < 1e-300 {
            break;
        }
        k1 -= (f0 * j11 - f1 * j01) / det;
        k2 -= (f1 * j00 - f0 * j10) / det;
    }
    [sum - 2.0 * k1 - 2.0 * k2, k1, k2]
}

/// 规格 19.4：一个像素三个通道的哈希字（纯 `u32`，跨后端逐位相同；`frame_seed = 0` 为静态照片基线）。
#[inline]
pub fn grain_words(gx: u32, gy: u32) -> [u32; 3] {
    grain_words_for_frame(gx, gy, 0)
}

/// 规格 19.4（视频扩展）：带时域帧种子 `frame_seed` 的像素三通道哈希字。
///
/// `frame_seed == 0` 时与 [`grain_words`] 逐位一致；`frame_seed != 0` 时将帧种子混入像素种子，
/// 使相邻视频帧颗粒统计独立。
#[inline]
pub fn grain_words_for_frame(gx: u32, gy: u32, frame_seed: u32) -> [u32; 3] {
    let mut h = gx ^ lowbias32(gy.wrapping_add(GRAIN_ROW_SALT));
    if frame_seed != 0 {
        h ^= lowbias32(
            frame_seed
                .wrapping_mul(GRAIN_FRAME_MUL)
                .wrapping_add(GRAIN_FRAME_SALT),
        );
    }
    let base = lowbias32(h);
    std::array::from_fn(|k| {
        lowbias32(base.wrapping_add((k as u32).wrapping_mul(GRAIN_CHANNEL_MUL)))
    })
}

/// 规格 19.4：一个像素三个通道的 4 字节之和 `S_k`（纯整数，0–1020）。
#[inline]
pub fn grain_sums(gx: u32, gy: u32) -> [u32; 3] {
    grain_sums_for_frame(gx, gy, 0)
}

/// 规格 19.4（视频扩展）：带帧种子的 4 字节之和 `S_k`（纯整数，0–1020）。
#[inline]
pub fn grain_sums_for_frame(gx: u32, gy: u32, frame_seed: u32) -> [u32; 3] {
    grain_words_for_frame(gx, gy, frame_seed)
        .map(|w| w.to_le_bytes().iter().map(|&b| u32::from(b)).sum())
}

/// 规格 19.4：零均值、单位方差的类高斯变量 `z = (S − 510) / √21845`（三个通道各自独立）。
#[inline]
pub fn grain_z(gx: u32, gy: u32) -> [f64; 3] {
    grain_z_for_frame(gx, gy, 0)
}

/// 规格 19.4（视频扩展）：带帧种子的零均值、单位方差类高斯变量 `z`。
#[inline]
pub fn grain_z_for_frame(gx: u32, gy: u32, frame_seed: u32) -> [f64; 3] {
    let scale = 1.0 / GRAIN_SUM_VARIANCE.sqrt();
    grain_sums_for_frame(gx, gy, frame_seed).map(|s| (f64::from(s) - GRAIN_SUM_MEAN) * scale)
}

/// 规格 19.4：整图坐标 `origin` 起、`size` 那么大的一块相关噪声 `z̃ = ΣΣ k_i k_j z`（横竖各一遍）。
/// 图外的坐标按 `u32` 回绕，和 GPU 一样，所以只由整图坐标决定。
pub fn grain_field(origin: [u32; 2], size: Size, kernel: &GrainKernel) -> Vec<[f64; 3]> {
    grain_field_for_frame(origin, size, kernel, 0)
}

/// 规格 19.4（视频扩展）：带帧种子 `frame_seed` 的相关噪声场。
pub fn grain_field_for_frame(
    origin: [u32; 2],
    size: Size,
    kernel: &GrainKernel,
    frame_seed: u32,
) -> Vec<[f64; 3]> {
    let r = kernel.radius;
    let (w, h) = (size.width as usize, size.height as usize);
    let (ew, eh) = (w + 2 * r, h + 2 * r);
    let start = origin.map(|v| v.wrapping_sub(r as u32));
    let mut z = Vec::with_capacity(ew * eh);
    for y in 0..eh as u32 {
        for x in 0..ew as u32 {
            z.push(grain_z_for_frame(
                start[0].wrapping_add(x),
                start[1].wrapping_add(y),
                frame_seed,
            ));
        }
    }
    let combine = |at: &dyn Fn(usize) -> [f64; 3]| {
        let mut acc = at(r).map(|v| kernel.weights[0] * v);
        for (i, weight) in kernel.weights.iter().enumerate().take(r + 1).skip(1) {
            let (a, b) = (at(r - i), at(r + i));
            for k in 0..3 {
                acc[k] += weight * (a[k] + b[k]);
            }
        }
        acc
    };
    let mut rows = Vec::with_capacity(w * eh);
    for y in 0..eh {
        for x in 0..w {
            rows.push(combine(&|i| z[y * ew + x + i]));
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            out.push(combine(&|i| rows[(y + i) * w + x]));
        }
    }
    out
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

/// 1D 水平可分离卷积（单通道对称核，`clamp-to-edge`，供第 4 青感层光学散射）。
pub fn convolve_h_1ch(src: &[f64], size: Size, ker: &Kernel1D) -> Vec<f64> {
    let (w, h) = (size.width as usize, size.height as usize);
    let mut dst = vec![0.0; w * h];
    let max_x = (w - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = ker.weights[0] * src[row + x];
            for (d, &weight) in ker.weights.iter().enumerate().take(ker.radius + 1).skip(1) {
                let di = (d * ker.step) as isize;
                let xl = (x as isize - di).clamp(0, max_x) as usize;
                let xr = (x as isize + di).clamp(0, max_x) as usize;
                sum += weight * (src[row + xl] + src[row + xr]);
            }
            dst[row + x] = sum;
        }
    }
    dst
}

/// 1D 垂直可分离卷积（单通道对称核，`clamp-to-edge`，供第 4 青感层光学散射）。
pub fn convolve_v_1ch(src: &[f64], size: Size, ker: &Kernel1D) -> Vec<f64> {
    let (w, h) = (size.width as usize, size.height as usize);
    let mut dst = vec![0.0; w * h];
    let max_y = (h - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = ker.weights[0] * src[row + x];
            for (d, &weight) in ker.weights.iter().enumerate().take(ker.radius + 1).skip(1) {
                let di = (d * ker.step) as isize;
                let yu = (y as isize - di).clamp(0, max_y) as usize;
                let yd = (y as isize + di).clamp(0, max_y) as usize;
                sum += weight * (src[yu * w + x] + src[yd * w + x]);
            }
            dst[row + x] = sum;
        }
    }
    dst
}

/// 规格 19.3：DIR 的化学扩散（整幅，`clamp-to-edge`）。
pub fn dir_blur(src: &[[f64; 3]], size: Size, blur: &DirBlur) -> Vec<[f64; 3]> {
    if blur.is_identity() {
        return src.to_vec();
    }
    if blur.step == 1 {
        let tmp = convolve_h_3ch(src, size, &blur.kernels);
        return convolve_v_3ch(&tmp, size, &blur.kernels);
    }
    let step = blur.step;
    let (w, h) = (size.width as i64, size.height as i64);
    let (first_x, grid_w) = dir_grid(0, size.width, step);
    let (first_y, grid_h) = dir_grid(0, size.height, step);
    let grid = Size::new(grid_w, grid_h);
    let (offset, taps) = dir_decimation(step);
    let gather = |taps: &[f64], at: &dyn Fn(i64) -> [f64; 3]| {
        let mut acc = [0.0; 3];
        for (n, &weight) in taps.iter().enumerate() {
            let v = at(n as i64);
            for k in 0..3 {
                acc[k] += weight * v[k];
            }
        }
        acc
    };
    // 降采样：先横后竖。
    let mut rows = Vec::with_capacity((i64::from(grid_w) * h) as usize);
    for y in 0..h {
        for i in 0..i64::from(grid_w) {
            let x0 = (first_x + i) * step as i64 + offset;
            rows.push(gather(&taps, &|n| {
                src[(y * w + (x0 + n).clamp(0, w - 1)) as usize]
            }));
        }
    }
    let mut cells = Vec::with_capacity(grid.pixels() as usize);
    for j in 0..i64::from(grid_h) {
        let y0 = (first_y + j) * step as i64 + offset;
        for i in 0..i64::from(grid_w) {
            cells.push(gather(&taps, &|n| {
                rows[((y0 + n).clamp(0, h - 1) * i64::from(grid_w) + i) as usize]
            }));
        }
    }
    // 格子上的高斯。
    let tmp = convolve_h_3ch(&cells, grid, &blur.kernels);
    let cells = convolve_v_3ch(&tmp, grid, &blur.kernels);
    // 插值：先竖后横。
    let mut rows = Vec::with_capacity((i64::from(grid_w) * h) as usize);
    for y in 0..h {
        let (shift, weights) = dir_interpolation(step, (y % step as i64) as usize);
        let j0 = y / step as i64 + shift - first_y;
        for i in 0..i64::from(grid_w) {
            rows.push(gather(&weights, &|n| {
                cells[((j0 + n) * i64::from(grid_w) + i) as usize]
            }));
        }
    }
    let mut out = Vec::with_capacity(size.pixels() as usize);
    for y in 0..h {
        for x in 0..w {
            let (shift, weights) = dir_interpolation(step, (x % step as i64) as usize);
            let i0 = x / step as i64 + shift - first_x;
            out.push(gather(&weights, &|n| {
                rows[(y * i64::from(grid_w) + i0 + n) as usize]
            }));
        }
    }
    out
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
        for r in [0.01, 0.25, 1.0, 3.556, 10.8, 15.0] {
            for (i, k) in halation_kernels(r).into_iter().enumerate() {
                let sum = k.weights[0] + 2.0 * k.weights[1..=k.radius].iter().sum::<f64>();
                assert!((sum - 1.0).abs() < 1e-12, "光晕 r={r}: sum={sum}");
                // 三级都不截断：半宽盖住 3.5 σ（Super 16 的第三级 84 px）。
                let sigma = |i: usize| HALATION_GAUSSIANS[i].1 * r;
                let level = if i == 0 {
                    sigma(0)
                } else {
                    (sigma(i).powi(2) - sigma(i - 1).powi(2)).sqrt()
                };
                assert!(
                    level < 0.05 || (k.radius * k.step) as f64 >= 3.5 * level,
                    "光晕 r={r} 第 {i} 级"
                );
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
    /// 插到对角的半径）之比；能量守恒。半径取胶片包的范围（220–260 μm），135、半格、Super 16（光晕网格 70.3、46.9、24.1 μm/px）。
    #[test]
    fn halation_is_round() {
        for (radius_um, frame) in [220.0, 250.0, 260.0]
            .into_iter()
            .flat_map(|r| [Frame::F135, Frame::Half, Frame::Super16].map(|f| (r, f)))
        {
            // 图开得够大，光晕的尾巴（三级的半宽加起来）不碰边。
            let n = if frame == Frame::Super16 {
                321usize
            } else {
                161
            };
            let size = Size::new(n as u32, n as u32);
            let c = n / 2;
            let mut point = vec![[0.0; 3]; size.pixels() as usize];
            point[c * n + c] = [1.0; 3];
            let radius_px = radius_um / pixel_um(Size::new(512, 1), frame);
            let blurred = halation_blur(&point, size, radius_px);
            let total: f64 = blurred.iter().map(|v| v[0]).sum();
            assert!((total - 1.0).abs() < 1e-9, "能量守恒：{total}");
            let at = |x: usize, y: usize| blurred[(c + y) * n + c + x][1];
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
                "光晕 {radius_um} μm，{}（{radius_px:.2} px）：同半径轴向比对角，4 r 以内最大 {:+.2}%（{:.1} r，阈值 {:.0}%），4–6 r {:+.2}%（{:.1} r，阈值 {:.0}%）",
                frame.id(),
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

    // -----------------------------------------------------------------------
    // 第 19.3 节：DIR 化学扩散
    // -----------------------------------------------------------------------

    /// 阶跃边上 c̄ 和精确高斯的最大差（阶跃幅度 1）、白噪声图上的最大差（幅度 1 的均匀噪声）、任意频率的传递
    /// 函数最大差（规格 19.3）。
    const MAX_DIR_STEP: f64 = 1.2e-3;
    const MAX_DIR_NOISE: f64 = 4e-3;
    const MAX_DIR_MTF: f64 = 4e-3;

    /// 不截断的高斯（半宽 8 σ，f64，`clamp-to-edge`），一行。
    fn exact_gaussian_row(src: &[f64], sigma: f64) -> Vec<f64> {
        let r = (8.0 * sigma).ceil() as i64 + 1;
        let weights: Vec<f64> = (0..=r)
            .map(|d| (-0.5 * (d * d) as f64 / (sigma * sigma)).exp())
            .collect();
        let total = weights[0] + 2.0 * weights[1..].iter().sum::<f64>();
        let last = src.len() as i64 - 1;
        (0..=last)
            .map(|x| {
                let mut sum = weights[0] * src[x as usize];
                for (d, w) in weights.iter().enumerate().skip(1) {
                    let d = d as i64;
                    let at = |x: i64| src[x.clamp(0, last) as usize];
                    sum += w * (at(x - d) + at(x + d));
                }
                sum / total
            })
            .collect()
    }

    fn blur_row(src: &[f64], sigma: f64) -> (Vec<f64>, usize) {
        let blur = DirBlur::new([sigma; 3]);
        let pixels: Vec<[f64; 3]> = src.iter().map(|&v| [v; 3]).collect();
        let size = Size::new(src.len() as u32, 1);
        let out = dir_blur(&pixels, size, &blur);
        (out.iter().map(|v| v[0]).collect(), blur.step)
    }

    fn max_abs_diff(a: &[f64], b: &[f64]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max)
    }

    /// 规格 19.3：DIR 的化学扩散和不截断的精确高斯比。σ 从直接卷积的小值到 16 mm、1 亿像素的 Pro 400H
    /// （118 px）；阶跃边放在格子的每个相位上，含贴着图边的。
    #[test]
    fn dir_blur_matches_exact_gaussian() {
        let mut worst = [0.0f64; 3];
        for sigma in [
            1.0, 1.7, 2.55, 2.6, 3.0, 4.1, 5.4, 6.2, 8.4, 11.6, 12.1, 15.5, 19.2, 28.7, 82.5, 118.0,
        ] {
            let n = (16.0 * sigma) as usize + 400;
            let step = DirBlur::new([sigma; 3]).step;
            let mut errors = [0.0f64; 3];
            let edges = (0..step).map(|p| n / 2 + p).chain([1, 2, step, n - 2]);
            for edge in edges {
                let src: Vec<f64> = (0..n).map(|x| if x < edge { 0.0 } else { 1.0 }).collect();
                let diff = max_abs_diff(&blur_row(&src, sigma).0, &exact_gaussian_row(&src, sigma));
                errors[0] = errors[0].max(diff);
            }
            let src: Vec<f64> = (0..n)
                .map(|x| f64::from(lowbias32(x as u32 ^ 0x5bd1_e995)) / 4_294_967_296.0)
                .collect();
            errors[1] = max_abs_diff(&blur_row(&src, sigma).0, &exact_gaussian_row(&src, sigma));
            // 传递函数：单位振幅的正弦，去掉两头受图边影响的一段，取每个像素的差（含混叠的像）。
            let margin = (6.0 * sigma) as usize + 100;
            for i in 0..60 {
                let f = 0.002 + 0.498 * f64::from(i) / 59.0;
                let wave = |x: usize, phase: f64| (TAU * f * x as f64 + phase).sin();
                let gain = (-2.0 * PI * PI * sigma * sigma * f * f).exp();
                for phase in [0.0, 1.1] {
                    let src: Vec<f64> = (0..n).map(|x| wave(x, phase)).collect();
                    let out = blur_row(&src, sigma).0;
                    // 点采样的高斯本身的传递函数和连续高斯差 e^(−2π²σ²(1−f)²)，σ ≥ 1 时 ≤ 0.72%（只在
                    // 奈奎斯特附近），和连续的比没有意义；和精确的离散高斯比。
                    let exact = if sigma < 2.0 {
                        exact_gaussian_row(&src, sigma)
                    } else {
                        src.iter().map(|v| gain * v).collect()
                    };
                    let diff = max_abs_diff(&out[margin..n - margin], &exact[margin..n - margin]);
                    errors[2] = errors[2].max(diff);
                }
            }
            eprintln!(
                "DIR 化学扩散 σ = {sigma} px（m = {step}，半宽 {}，边距 {}）对精确高斯：阶跃 {:.2e}（≤ {MAX_DIR_STEP:.1e}），白噪声 {:.2e}（≤ {MAX_DIR_NOISE:.1e}），正弦 {:.2e}（≤ {MAX_DIR_MTF:.1e}）",
                DirBlur::new([sigma; 3]).radius(),
                DirBlur::new([sigma; 3]).halo(),
                errors[0],
                errors[1],
                errors[2],
            );
            for (w, e) in worst.iter_mut().zip(errors) {
                *w = w.max(e);
            }
        }
        eprintln!(
            "DIR 化学扩散最大误差：阶跃 {:.2e}，白噪声 {:.2e}，正弦 {:.2e}",
            worst[0], worst[1], worst[2]
        );
        assert!(worst[0] <= MAX_DIR_STEP);
        assert!(worst[1] <= MAX_DIR_NOISE);
        assert!(worst[2] <= MAX_DIR_MTF);
    }

    /// 规格 19.3：二维的化学扩散可分离，三层各自的 σ；均匀的图不变（DIR 的灰阶守恒靠它）。
    #[test]
    fn dir_blur_is_separable_and_keeps_uniform() {
        let size = Size::new(97, 61);
        let sigmas = [12.1, 6.2, 8.4];
        let blur = DirBlur::new(sigmas);
        assert_eq!(blur.step, 4);
        let uniform = dir_blur(&vec![[0.7, 1.1, 0.2]; size.pixels() as usize], size, &blur);
        for v in uniform {
            for (a, b) in v.iter().zip([0.7, 1.1, 0.2]) {
                assert!((a - b).abs() < 1e-12, "{a}");
            }
        }
        let mut src = vec![[0.0; 3]; size.pixels() as usize];
        for (i, v) in src.iter_mut().enumerate() {
            let (x, y) = (i % 97, i / 97);
            *v = [f64::from(u8::from(x > 40 && y > 20)); 3];
        }
        let out = dir_blur(&src, size, &blur);
        for k in 0..3 {
            let row: Vec<f64> = (0..97).map(|x| f64::from(u8::from(x > 40))).collect();
            let column: Vec<f64> = (0..61).map(|y| f64::from(u8::from(y > 20))).collect();
            let (h, v) = (
                exact_gaussian_row(&row, sigmas[k]),
                exact_gaussian_row(&column, sigmas[k]),
            );
            for y in 0..61 {
                for x in 0..97 {
                    let e = out[y * 97 + x][k] - h[x] * v[y];
                    assert!(e.abs() <= 2.0 * MAX_DIR_STEP, "({x}, {y}) 层 {k}：{e}");
                }
            }
        }
    }

    /// 规格 19.3：降采样、插值的权重和恒为 1、方差恒为 1/3 格²；格子够盖住插值用到的格。
    #[test]
    fn dir_grid_weights_have_unit_sum_and_fixed_variance() {
        for step in 2..=DIR_MAX_STEP {
            let m = step as f64;
            let center = (m - 1.0) / 2.0;
            let (first, taps) = dir_decimation(step);
            assert!(taps.len() <= 4 * step, "抽头 {}", taps.len());
            let sum: f64 = taps.iter().sum();
            let variance: f64 = taps
                .iter()
                .enumerate()
                .map(|(n, w)| w * ((first + n as i64) as f64 - center).powi(2))
                .sum::<f64>()
                / (m * m);
            assert!((sum - 1.0).abs() < 1e-12, "m={step} 和 {sum}");
            assert!(
                (variance - 1.0 / 3.0).abs() < 1e-12,
                "m={step} 方差 {variance}"
            );
            for phase in 0..step {
                let (shift, weights) = dir_interpolation(step, phase);
                let u = (phase as f64 - center) / m;
                let sum: f64 = weights.iter().sum();
                let variance: f64 = (0..4)
                    .map(|n| weights[n] * ((shift + n as i64) as f64 - u).powi(2))
                    .sum();
                assert!((sum - 1.0).abs() < 1e-12, "m={step} 相位 {phase} 和 {sum}");
                assert!(
                    (variance - 1.0 / 3.0).abs() < 1e-12,
                    "m={step} 相位 {phase} 方差 {variance}"
                );
            }
            for (origin, length) in [(0u32, 1u32), (5, 17), (1536, 1700), (8191, 1)] {
                let (first, count) = dir_grid(origin, length, step);
                let cell = |x: u32| i64::from(x / step as u32);
                let lowest = cell(origin) - 2;
                let highest = cell(origin + length - 1) + 2;
                assert!(first <= lowest && highest < first + i64::from(count));
            }
        }
    }

    // -----------------------------------------------------------------------
    // 第 19.4 节：物理颗粒
    // -----------------------------------------------------------------------

    /// 验收的像素尺度（μm/px）和染料云直径（μm）。
    const GRAIN_SCALES: [f64; 7] = [1.53, 3.09, 4.39, 6.0, 9.0, 14.06, 23.4375];
    const GRAIN_CLOUDS: [f64; 3] = [9.0, 12.0, 14.0];
    /// 核的自相关对模型的最大差（除以方差）、单像素标准差的相对差、缩放比和 48 μm 孔径 σ 的相对差。
    const MAX_GRAIN_CORRELATION: f64 = 0.01;
    const MAX_GRAIN_STD: f64 = 0.005;
    const MAX_GRAIN_SCALING: f64 = 0.01;

    /// 规格 19.4：噪声的统计性质：零均值、单位方差，像素之间、通道之间不相关，峰度接近正态。
    #[test]
    fn grain_noise_statistics() {
        const N: u32 = 512;
        let z: Vec<[f64; 3]> = (0..N * N).map(|i| grain_z(i % N, i / N)).collect();
        let count = f64::from(N * N);
        let mean: [f64; 3] = std::array::from_fn(|k| z.iter().map(|v| v[k]).sum::<f64>() / count);
        let correlation = |dx: u32, dy: u32, a: usize, b: usize| {
            let mut sum = 0.0;
            for y in 0..N - dy {
                for x in 0..N - dx {
                    sum += z[(y * N + x) as usize][a] * z[((y + dy) * N + x + dx) as usize][b];
                }
            }
            sum / f64::from((N - dx) * (N - dy))
        };
        let mut worst = [0.0f64; 4];
        for k in 0..3 {
            worst[0] = worst[0].max(mean[k].abs());
            worst[1] = worst[1].max((correlation(0, 0, k, k) - 1.0).abs());
            for (dx, dy) in [(1, 0), (0, 1), (1, 1), (2, 0), (0, 2)] {
                worst[2] = worst[2].max(correlation(dx, dy, k, k).abs());
            }
            worst[2] = worst[2].max(correlation(0, 0, k, (k + 1) % 3).abs());
            let fourth = z.iter().map(|v| v[k].powi(4)).sum::<f64>() / count;
            worst[3] = worst[3].max((fourth - 3.0).abs());
        }
        eprintln!(
            "颗粒噪声 512×512×3：均值 {:.4}（≤ 0.01），方差差 {:.4}（≤ 0.01），相关 {:.4}（≤ 0.01），峰度差 {:.3}（≤ 0.35，4 个均匀数之和是 0.3）",
            worst[0], worst[1], worst[2], worst[3]
        );
        assert!(worst[0] <= 0.01 && worst[1] <= 0.01 && worst[2] <= 0.01 && worst[3] <= 0.35);
    }

    /// 规格 19.4：解析式和直接数值积分一致：`c(m)` 是三角形和高斯的卷积，`V` 是圆孔径的自相关和高斯的积分。
    #[test]
    fn grain_model_formulas_match_quadrature() {
        for (d, p) in [(9.0, 23.4), (12.0, 4.39), (14.0, 1.53)] {
            let s = SQRT_2 * d / 4.0;
            let gauss = |x: f64| (-0.5 * x * x / (s * s)).exp() / (TAU.sqrt() * s);
            for m in 0..4 {
                const STEPS: usize = 4000;
                let exact: f64 = (0..STEPS)
                    .map(|i| {
                        let u = -p + 2.0 * p * (i as f64 + 0.5) / STEPS as f64;
                        (1.0 - u.abs() / p) / p * gauss(m as f64 * p + u) * 2.0 * p / STEPS as f64
                    })
                    .sum();
                let c = grain_covariance(d, p, m);
                assert!(
                    (c - exact).abs() <= 1e-6 / p,
                    "d={d} p={p} m={m}：{c} 对 {exact}"
                );
            }
            let total: f64 = grain_covariance(d, p, 0)
                + 2.0 * (1..60).map(|m| grain_covariance(d, p, m)).sum::<f64>();
            assert!((total * p - 1.0).abs() < 1e-9, "Σ c(m) = 1 / p：{total}");
            for aperture in [24.0, 48.0] {
                const STEPS: usize = 20_000;
                let exact: f64 = (0..STEPS)
                    .map(|i| {
                        let r = aperture * (i as f64 + 0.5) / STEPS as f64;
                        let t: f64 = r / aperture;
                        // 两个圆重叠的面积占圆的几分之几。
                        let overlap = 2.0 / PI * (t.acos() - t * (1.0 - t * t).sqrt());
                        let area = PI / 4.0 * aperture * aperture;
                        overlap / area * (-0.5 * r * r / (s * s)).exp() / (TAU * s * s)
                            * TAU
                            * r
                            * aperture
                            / STEPS as f64
                    })
                    .sum();
                let v = grain_aperture_variance(aperture, d);
                assert!(
                    (v / exact - 1.0).abs() < 1e-5,
                    "D={aperture} d={d}：{v} 对 {exact}"
                );
            }
        }
    }

    /// 一维自相关（或模型的 `c`）按 `m` 个像素平均后的值。
    fn averaged(correlation: &dyn Fn(usize) -> f64, m: usize) -> f64 {
        let mut sum = m as f64 * correlation(0);
        for lag in 1..m {
            sum += 2.0 * (m - lag) as f64 * correlation(lag);
        }
        sum / (m * m) as f64
    }

    /// 圆孔径（μm）落在像素网格上的面积覆盖权重，圆心在像素中心偏 `offset` 个像素处；归一。
    fn aperture_weights(diameter_px: f64, offset: [f64; 2]) -> (usize, Vec<f64>) {
        const SUB: usize = 24;
        let radius = 0.5 * diameter_px;
        let reach = radius.ceil() as usize + 1;
        let side = 2 * reach + 1;
        let mut weights = vec![0.0; side * side];
        for (i, w) in weights.iter_mut().enumerate() {
            let (px, py) = ((i % side) as f64, (i / side) as f64);
            for s in 0..SUB * SUB {
                let x = px - reach as f64 - 0.5 + ((s % SUB) as f64 + 0.5) / SUB as f64;
                let y = py - reach as f64 - 0.5 + ((s / SUB) as f64 + 0.5) / SUB as f64;
                if (x - offset[0]).hypot(y - offset[1]) <= radius {
                    *w += 1.0;
                }
            }
        }
        let total: f64 = weights.iter().sum();
        for w in &mut weights {
            *w /= total;
        }
        (side, weights)
    }

    /// 在可分离的协方差 `c(m) c(n)` 上用圆孔径量到的标准差。
    fn aperture_std(correlation: &dyn Fn(usize) -> f64, side: usize, weights: &[f64]) -> f64 {
        let lags: Vec<f64> = (0..side).map(correlation).collect();
        let mut variance = 0.0;
        for (i, a) in weights.iter().enumerate().filter(|(_, w)| **w != 0.0) {
            for (j, b) in weights.iter().enumerate().filter(|(_, w)| **w != 0.0) {
                let dx = (i % side).abs_diff(j % side);
                let dy = (i / side).abs_diff(j / side);
                variance += a * b * lags[dx] * lags[dy];
            }
        }
        variance.sqrt()
    }

    /// 规格 19.4 的验收（解析，确定性）：核的自相关对模型“白噪声 ⊗ 高斯染料云 ⊗ 像素面积”，单像素标准差、
    /// 邻像素相关、2×/4×/8× 平均、48 μm 圆孔径量到的 σ。
    #[test]
    fn grain_kernel_matches_model() {
        let mut worst = [0.0f64; 4];
        for d in GRAIN_CLOUDS {
            for p in GRAIN_SCALES {
                let kernel = grain_kernel(48.0, d, p);
                let norm = grain_aperture_variance(48.0, d).sqrt();
                let model = |m: usize| grain_covariance(d, p, m) / norm;
                let engine = |m: usize| kernel.autocorrelation(m);
                let mut correlation = 0.0f64;
                for m in 0..24 {
                    for n in 0..24 {
                        let e = engine(m) * engine(n) - model(m) * model(n);
                        correlation = correlation.max((e / (model(0) * model(0))).abs());
                    }
                }
                let std = (kernel.gain() / model(0) - 1.0).abs();
                let scaling: Vec<f64> = [2, 4, 8]
                    .iter()
                    .map(|&m| averaged(&engine, m) / averaged(&model, m))
                    .collect();
                let mut aperture = [0.0f64; 2];
                let mut aperture_error = 0.0f64;
                for offset in [[0.0, 0.0], [0.5, 0.5], [0.25, 0.1]] {
                    let (side, weights) = aperture_weights(48.0 / p, offset);
                    let e = aperture_std(&engine, side, &weights);
                    let m = aperture_std(&model, side, &weights);
                    aperture[0] += e / 3.0;
                    aperture[1] += m / 3.0;
                    aperture_error = aperture_error.max((e / m - 1.0).abs());
                }
                eprintln!(
                    "颗粒核 d = {d} μm，{p} μm/px（q = {:.2}，R = {}）：单像素 σ 引擎 {:.3} / 模型 {:.3}，邻像素相关 {:.3} / {:.3}，对角 {:.3} / {:.3}，隔一个 {:.3} / {:.3}；2×/4×/8× 平均 {:.4} {:.4} {:.4}；48 μm 圆孔径 σ ÷ 手册 {:.3} / {:.3}",
                    d / p,
                    kernel.radius,
                    kernel.gain(),
                    model(0),
                    engine(1) / engine(0),
                    model(1) / model(0),
                    (engine(1) / engine(0)).powi(2),
                    (model(1) / model(0)).powi(2),
                    engine(2) / engine(0),
                    model(2) / model(0),
                    scaling[0],
                    scaling[1],
                    scaling[2],
                    aperture[0],
                    aperture[1],
                );
                worst[0] = worst[0].max(correlation);
                worst[1] = worst[1].max(std);
                for s in scaling {
                    worst[2] = worst[2].max((s - 1.0).abs());
                }
                worst[3] = worst[3].max(aperture_error);
            }
        }
        eprintln!(
            "颗粒核最大误差：相关 {:.4}（≤ {MAX_GRAIN_CORRELATION}），单像素 σ {:.4}（≤ {MAX_GRAIN_STD}），缩放 {:.4}、孔径 {:.4}（≤ {MAX_GRAIN_SCALING}）",
            worst[0], worst[1], worst[2], worst[3]
        );
        assert!(worst[0] <= MAX_GRAIN_CORRELATION);
        assert!(worst[1] <= MAX_GRAIN_STD);
        assert!(worst[2] <= MAX_GRAIN_SCALING && worst[3] <= MAX_GRAIN_SCALING);
    }

    /// UX-06 缩放一致性（规格第 19.4 节）：全分辨率渲染均匀灰块的颗粒后按 m×m（m = 2、4、8）面积平均缩小，
    /// 与直接在缩小分辨率下渲染的统计比对：均值差 ≤ 0.002，标准差相对误差 ≤ 10%。
    #[test]
    fn ux06_grain_downscale_statistical_consistency() {
        const N: u32 = 1024;
        const MAX_STD: f64 = 0.04;
        let (base, sigma) = (0.70, 0.0065);
        let stats = |values: &[f64]| {
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let variance =
                values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / values.len() as f64;
            (mean, variance.sqrt())
        };
        let render = |size: u32, cloud: f64, p: f64| -> Vec<f64> {
            let kernel = grain_kernel(48.0, cloud, p);
            grain_field([0, 0], Size::new(size, size), &kernel)
                .iter()
                .map(|z| (base + sigma * z[1]).max(0.0))
                .collect()
        };
        let mut worst = [0.0f64; 2];
        let pixel = |long_edge, frame| pixel_um(Size::new(long_edge, 1), frame);
        for (cloud, p) in [
            (12.0, 1.53),
            (12.0, 3.09),
            // 真画幅：Super 16 的 4500 万、2400 万像素，半格的 4500 万像素。
            (12.0, pixel(8192, Frame::Super16)),
            (14.0, pixel(8192, Frame::Super16)),
            (14.0, pixel(6000, Frame::Super16)),
            (9.0, pixel(8192, Frame::Half)),
            (14.0, 4.39),
            (9.0, 4.39),
            (12.0, 6.0),
        ] {
            let full = render(N, cloud, p);
            for m in [2u32, 4, 8] {
                let size = N / m;
                let mut down = vec![0.0; (size * size) as usize];
                for (i, v) in full.iter().enumerate() {
                    let (x, y) = (i as u32 % N, i as u32 / N);
                    down[(y / m * size + x / m) as usize] += v / f64::from(m * m);
                }
                let (mean_a, std_a) = stats(&down);
                // 直接渲染用一样大的图，统计误差小。
                let (mean_b, std_b) = stats(&render(N, cloud, p * f64::from(m)));
                let (mean_diff, std_rel) = ((mean_a - mean_b).abs(), (std_a / std_b - 1.0).abs());
                eprintln!(
                    "UX-06 颗粒缩放一致性（云 {cloud} μm，{p} → {:.2} μm，{m}×）：均值差 {mean_diff:.5}（≤ 0.002），标准差 {std_a:.5} 对 {std_b:.5}，差 {:+.2}%（≤ {:.0}%，验收 10%）",
                    p * f64::from(m),
                    100.0 * (std_a / std_b - 1.0),
                    100.0 * MAX_STD
                );
                worst[0] = worst[0].max(mean_diff);
                worst[1] = worst[1].max(std_rel);
            }
        }
        assert!(worst[0] <= 0.002 && worst[1] <= MAX_STD, "{worst:?}");
    }

    /// 颗粒场只由整图坐标决定：一块一块算和整幅算逐位相同（分块零接缝）。
    #[test]
    fn grain_field_depends_only_on_global_coordinates() {
        for p in [23.4, 6.0, 1.53] {
            let kernel = grain_kernel(48.0, 12.0, p);
            let full = grain_field([0, 0], Size::new(64, 48), &kernel);
            let part = grain_field([17, 9], Size::new(20, 21), &kernel);
            for y in 0..21 {
                for x in 0..20 {
                    assert_eq!(
                        part[y * 20 + x],
                        full[(y + 9) * 64 + x + 17],
                        "R = {}",
                        kernel.radius
                    );
                }
            }
        }
    }
}
