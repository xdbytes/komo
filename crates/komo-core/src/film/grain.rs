//! 成片域双尺度结构颗粒（D-50，规格 `docs/specs/film-model.md` 第 19.4 节，N 标定）。
//!
//! - 作用在 `PrintStage` 末尾（`[tone]`/`[curve]` 之后、`CompositionStage` 之前）的线性 Rec.2020 成片；
//! - 物理基准锚点：`Kodak VISION3 250D (5207)` @ 固定 135 全画幅 `36.0 mm`；
//! - 两维离散参数：粗糙度（`Off / Weak / Medium / Strong`，默认 `Weak`）× 尺寸（`Small / Medium / Large`，默认 `Small`）；
//! - 双尺度（细微晶粒 + 粗团簇 Clumping）按成片 CIE L* 感知明度 t ∈ [0, 1] 自动分配；
//! - 黑白胶片（`mono = true`）严格逐位 `R = G = B`；彩色胶片仅在细尺度叠加克制有机色度，阴影收敛并保护高饱和单通道；
//! - 零常驻显存、纯整数 `lowbias32` 哈希、整图全局坐标（分块与 100% 视口逐像素零接缝）。

use serde::{Deserialize, Serialize};

use super::spatial::{self, GRAIN_SUM_MEAN, GRAIN_SUM_VARIANCE, GrainKernel};
use crate::display_encode::reference::lowbias32;
use crate::pipeline::Size;

/// 固定标准 135 全画幅长边（mm，移除物理画幅 `Frame` 后的唯一基准尺度）。
pub const FRAME_135_MM: f64 = 36.0;
/// ANSI / Kodak 颗粒度标定圆孔径直径（μm）。
pub const APERTURE_UM: f64 = 48.0;

/// 粗网格预平滑三次 B 样条插值核 `h(u) = 0.25 β(u+1) + 0.5 β(u) + 0.25 β(u-1)` 的固有 2D RMS：
/// 一维在 u = 0 时 √(174/576) = 0.549621，在 u = 0.5 时 √(11052/36864) = 0.547545，均值 0.548583，
/// 二维 RMS = 0.548583² = 0.3009434。
pub const COARSE_BSPLINE_2D_RMS: f64 = 0.300_943_4;

/// 粗尺度从直接相关核切换至连续粗网格 B 样条的 `q_c = d_coarse / p_eff` 阈值。
/// `q_c <= 6.5` 时细核半宽 R <= 4、粗核半宽 R <= 5（`grain_direct` 管线）；
/// `q_c > 6.5` 时切至平滑三次 B 样条粗网格（`grain_bspline` 管线）。
pub const COARSE_DIRECT_LIMIT_Q: f64 = 6.5;

/// `grain_direct` 管线下细核/粗核最大半宽。q_f ≤ 6.5 × 13 / 19.5，
/// 对应细核半宽最大为 4。工作组数组每边须容纳 16 + 2R 个采样点。
pub const DIRECT_FINE_MAX_RADIUS: usize = 4;
pub const DIRECT_COARSE_MAX_RADIUS: usize = 5;

/// `GrainParams` GPU uniform 字节数：4 个 vec4 + 9 个权重 vec4 = 208 字节。
pub const GRAIN_PARAMS_SIZE: u64 = 13 * 16;

/// 颗粒哈希常数（与 `grain.wgsl` 逐位一致）。
pub const GRAIN_ROW_SALT: u32 = 0x632b_e5ab;
pub const GRAIN_CH_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_LAYER_MUL: u32 = 0x85eb_ca6b;
pub const GRAIN_FRAME_MUL: u32 = 0xc2b2_ae35;
pub const GRAIN_FRAME_SALT: u32 = 0x27d4_eb2d;

/// 粗糙度档位（`[grain] roughness`，默认 [`Self::Weak`]）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrainRoughness {
    Off,
    #[default]
    Weak,
    Medium,
    Strong,
}

impl GrainRoughness {
    pub const ALL: [Self; 4] = [Self::Off, Self::Weak, Self::Medium, Self::Strong];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Weak => "weak",
            Self::Medium => "medium",
            Self::Strong => "strong",
        }
    }

    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Weak => 1,
            Self::Medium => 2,
            Self::Strong => 3,
        }
    }
}

/// 颗粒尺寸档位（`[grain] size`，默认 [`Self::Small`]）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrainSize {
    #[default]
    Small,
    Medium,
    Large,
}

impl GrainSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Small => 0,
            Self::Medium => 1,
            Self::Large => 2,
        }
    }
}

/// `[grain]`：成片域双尺度结构颗粒参数（格式第 16 版，默认 `Weak + Small`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grain {
    pub roughness: GrainRoughness,
    pub size: GrainSize,
}

impl Grain {
    /// 关闭颗粒且保持默认尺寸（供缩略图与逐像素隔离测试使用）。
    pub const fn off() -> Self {
        Self {
            roughness: GrainRoughness::Off,
            size: GrainSize::Small,
        }
    }

    pub const fn is_enabled(self) -> bool {
        self.roughness.is_enabled()
    }
}

/// 成片域颗粒 N 标定（基准：`Kodak VISION3 250D (5207)` @ 135 `36.0 mm`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainConfig {
    /// 「弱 + 小」在 18% 中灰、48 μm 孔径上的感知明度 (t = L*/100) 标准差基准。
    pub ref_sigma_48: f64,
    /// 粗糙度档位倍率 [Off, Weak, Medium, Strong]。
    pub roughness_scales: [f64; 4],
    /// 尺寸档位等效光学放大倍率 [Small, Medium, Large]。
    pub size_scales: [f64; 3],
    /// 基准细尺度微云直径（μm，尚未乘尺寸倍率）。
    pub fine_diameter_um: f64,
    /// 基准粗尺度团簇直径（μm，尚未乘尺寸倍率）。
    pub coarse_diameter_um: f64,
    /// 纯黑保护过渡上沿 t_blk（L*/100）。
    pub black_guard_t: f64,
    /// 高光渐隐幂次 (1 - t^p)^q。
    pub hi_power_p: f64,
    pub hi_power_q: f64,
    /// 阴影增强高斯：1 + beta * exp(-((t - center)/width)^2)。
    pub shadow_boost: f64,
    pub shadow_center: f64,
    pub shadow_width: f64,
    /// 粗团簇在阴影区的最大能量占比 α_max，从 t_a 到 t_b 光滑衰减到 0。
    pub coarse_max_weight: f64,
    pub coarse_fade_lo: f64,
    pub coarse_fade_hi: f64,
    /// 彩色色度耦合振幅比例（阴影下限 / 中调上限）。
    pub chroma_shadow: f64,
    pub chroma_mid: f64,
}

impl Default for GrainConfig {
    fn default() -> Self {
        Self {
            ref_sigma_48: 0.0029,
            roughness_scales: [0.0, 1.00, 1.20, 1.44],
            size_scales: [1.25, 2.20, 2.75],
            fine_diameter_um: 13.0,
            coarse_diameter_um: 19.5,
            black_guard_t: 0.07,
            hi_power_p: 3.8,
            hi_power_q: 2.0,
            shadow_boost: 0.32,
            shadow_center: 0.20,
            shadow_width: 0.14,
            coarse_max_weight: 0.56,
            coarse_fade_lo: 0.14,
            coarse_fade_hi: 0.78,
            chroma_shadow: 0.09,
            chroma_mid: 0.20,
        }
    }
}

impl GrainConfig {
    pub const fn roughness_scale(&self, r: GrainRoughness) -> f64 {
        self.roughness_scales[r.index()]
    }

    pub const fn size_scale(&self, s: GrainSize) -> f64 {
        self.size_scales[s.index()]
    }

    fn raw_envelope(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let w_blk = smoothstep(0.0, self.black_guard_t, t);
        let w_hi = (1.0 - t.powf(self.hi_power_p))
            .max(0.0)
            .powf(self.hi_power_q);
        let ds = (t - self.shadow_center) / self.shadow_width;
        let w_sh = 1.0 + self.shadow_boost * (-ds * ds).exp();
        w_blk * w_hi * w_sh
    }

    /// 归一化常数：令 `18%` 中灰（`t = luma_to_t(0.18) ≈ 0.49496`）处包络精确为 `1.0`。
    pub fn envelope_norm(&self) -> f64 {
        self.raw_envelope(luma_to_t(0.18))
    }

    /// 归一化三区影调包络 A(t)。
    pub fn tonal_envelope(&self, t: f64) -> f64 {
        self.raw_envelope(t) / self.envelope_norm()
    }

    /// 粗团簇能量占比 α_c(t) ∈ [0, coarse_max_weight]。
    pub fn coarse_energy_weight(&self, t: f64) -> f64 {
        self.coarse_max_weight * (1.0 - smoothstep(self.coarse_fade_lo, self.coarse_fade_hi, t))
    }

    /// 粗尺度物理单点对比度均衡常数（与渲染像素尺度 p 无关，严格守恒 UX-06 缩放一致性）。
    pub fn coarse_point_balance(&self) -> f64 {
        let vf = spatial::grain_aperture_variance(APERTURE_UM, self.fine_diameter_um);
        let vc = spatial::grain_aperture_variance(APERTURE_UM, self.coarse_diameter_um);
        (self.coarse_diameter_um / self.fine_diameter_um) * (vc / vf).sqrt()
    }

    /// 彩色色度耦合振幅比例 ρ_c(t, s_rough)。
    pub fn chroma_ratio(&self, t: f64, s_rough: f64) -> f64 {
        let u = smoothstep(0.14, 0.48, t);
        let base = self.chroma_shadow + (self.chroma_mid - self.chroma_shadow) * u;
        base / (1.0 + 0.28 * (s_rough - 1.0).max(0.0))
    }

    /// 给定整图尺寸与颗粒尺寸档位，返回有效像素尺度 `p_eff`（μm/px）。
    pub fn effective_pixel_um(&self, full_size: Size, grain_size: GrainSize) -> f64 {
        spatial::pixel_um(full_size) / self.size_scale(grain_size)
    }

    /// 粗网格平滑三次 B 样条的格距 `pitch`（px）与归一化增益 `gain`。
    pub fn coarse_bspline_params(&self, p_eff: f64) -> (f64, f64) {
        let cloud_um = self.coarse_diameter_um;
        let q = cloud_um / p_eff;
        let sigma_px = (q * q / 16.0 + 1.0 / 12.0).sqrt();
        let pitch = sigma_px / (5.0_f64 / 6.0).sqrt();
        let v48 = spatial::grain_aperture_variance(APERTURE_UM, cloud_um);
        let c0 = spatial::grain_covariance(cloud_um, p_eff, 0);
        let target_pixel_gain = c0 / v48.sqrt();
        let gain = target_pixel_gain / COARSE_BSPLINE_2D_RMS;
        (pitch, gain)
    }
}

#[inline]
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let u = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Rec.2020 线性亮度。
#[inline]
pub fn rec2020_luma(rgb: [f64; 3]) -> f64 {
    0.2627 * rgb[0] + 0.6780 * rgb[1] + 0.0593 * rgb[2]
}

const CIE_EPSILON: f64 = 216.0 / 24389.0;
const CIE_KAPPA: f64 = 24389.0 / 2700.0;

/// 线性亮度 Y ∈ [0, 1] → 归一化 CIE L* 感知明度 t ∈ [0, 1]。
#[inline]
pub fn luma_to_t(y: f64) -> f64 {
    let yc = y.clamp(0.0, 1.0);
    if yc <= CIE_EPSILON {
        CIE_KAPPA * yc
    } else {
        1.16 * yc.cbrt() - 0.16
    }
}

/// 归一化 CIE L* 感知明度 t ≥ 0 → 线性亮度 Y。
#[inline]
pub fn t_to_luma(t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t <= 0.08 {
        t / CIE_KAPPA
    } else {
        let f = (t + 0.16) / 1.16;
        f * f * f
    }
}

/// dY / dt 在感知明度 t 处的导数。
#[inline]
pub fn dluma_dt(t: f64) -> f64 {
    if t <= 0.08 {
        1.0 / CIE_KAPPA
    } else {
        let f = (t + 0.16) / 1.16;
        (3.0 / 1.16) * f * f
    }
}

// ---------------------------------------------------------------------------
// 纯整数哈希与双尺度噪声场（4 通道独立细尺度 + 1 通道粗尺度）
// ---------------------------------------------------------------------------

#[inline]
fn hash_base(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> u32 {
    let mut h = gx
        ^ lowbias32(gy.wrapping_add(GRAIN_ROW_SALT))
        ^ lowbias32(layer_salt.wrapping_mul(GRAIN_LAYER_MUL));
    if frame_seed != 0 {
        h ^= lowbias32(
            frame_seed
                .wrapping_mul(GRAIN_FRAME_MUL)
                .wrapping_add(GRAIN_FRAME_SALT),
        );
    }
    lowbias32(h)
}

/// 纯整数 4 通道 4 字节之和 `S_k ∈ [0, 1020]`（跨后端逐位一致，探针核对用）。
#[inline]
pub fn hash_sums4(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> [u32; 4] {
    let base = hash_base(gx, gy, layer_salt, frame_seed);
    std::array::from_fn(|k| {
        let w = lowbias32(base.wrapping_add((k as u32).wrapping_mul(GRAIN_CH_MUL)));
        w.to_le_bytes().iter().map(|&b| u32::from(b)).sum()
    })
}

/// 纯整数单通道（`k = 0`）4 字节之和 `S_0 ∈ [0, 1020]`，与 `hash_sums4(...)[0]` 逐位相同。
#[inline]
pub fn hash_sum1(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> u32 {
    let base = hash_base(gx, gy, layer_salt, frame_seed);
    let w = lowbias32(base);
    w.to_le_bytes().iter().map(|&b| u32::from(b)).sum()
}

/// 零均值、单位方差的类高斯 4 通道随机变量（`layer_salt = 0` 细尺度）。
#[inline]
pub fn hash_z4(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> [f64; 4] {
    let scale = 1.0 / GRAIN_SUM_VARIANCE.sqrt();
    hash_sums4(gx, gy, layer_salt, frame_seed).map(|sum| (f64::from(sum) - GRAIN_SUM_MEAN) * scale)
}

/// 零均值、单位方差的类高斯单通道随机变量（`layer_salt = 1` 粗尺度，与 `hash_z4(...)[0]` 逐位相同）。
#[inline]
pub fn hash_z1(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> f64 {
    let scale = 1.0 / GRAIN_SUM_VARIANCE.sqrt();
    (f64::from(hash_sum1(gx, gy, layer_salt, frame_seed)) - GRAIN_SUM_MEAN) * scale
}

/// 三次 B 样条 β(u)，支撑 |u| < 2。
#[inline]
pub fn bspline3(u: f64) -> f64 {
    let a = u.abs();
    if a < 1.0 {
        2.0 / 3.0 - a * a + 0.5 * a * a * a
    } else if a < 2.0 {
        let t = 2.0 - a;
        t * t * t / 6.0
    } else {
        0.0
    }
}

/// 预平滑三次 B 样条核 `h(u) = 0.25 β(u+1) + 0.5 β(u) + 0.25 β(u-1)`，支撑 |u| < 3。
#[inline]
pub fn smoothed_bspline3(u: f64) -> f64 {
    0.25 * bspline3(u + 1.0) + 0.5 * bspline3(u) + 0.25 * bspline3(u - 1.0)
}

/// 4 通道可分离对称核噪声场（支持整图任意 `origin` 切片零接缝）。
pub fn direct_kernel_field4(
    origin: [u32; 2],
    size: Size,
    kernel: &GrainKernel,
    layer_salt: u32,
    frame_seed: u32,
) -> Vec<[f64; 4]> {
    let r = kernel.radius;
    let (w, h) = (size.width as usize, size.height as usize);
    let (ew, eh) = (w + 2 * r, h + 2 * r);
    let start_x = origin[0].wrapping_sub(r as u32);
    let start_y = origin[1].wrapping_sub(r as u32);

    let mut raw = vec![[0.0; 4]; ew * eh];
    for y in 0..eh {
        let gy = start_y.wrapping_add(y as u32);
        let row = &mut raw[y * ew..(y + 1) * ew];
        for (x, slot) in row.iter_mut().enumerate() {
            *slot = hash_z4(start_x.wrapping_add(x as u32), gy, layer_salt, frame_seed);
        }
    }

    let mut rows = vec![[0.0; 4]; w * eh];
    for y in 0..eh {
        let src_row = &raw[y * ew..(y + 1) * ew];
        let out_row = &mut rows[y * w..(y + 1) * w];
        for (x, out_slot) in out_row.iter_mut().enumerate() {
            let c = src_row[x + r];
            let mut acc = [
                kernel.weights[0] * c[0],
                kernel.weights[0] * c[1],
                kernel.weights[0] * c[2],
                kernel.weights[0] * c[3],
            ];
            for d in 1..=r {
                let wt = kernel.weights[d];
                let a = src_row[x + r - d];
                let b = src_row[x + r + d];
                for k in 0..4 {
                    acc[k] += wt * (a[k] + b[k]);
                }
            }
            *out_slot = acc;
        }
    }

    let mut out = vec![[0.0; 4]; w * h];
    for y in 0..h {
        let out_row = &mut out[y * w..(y + 1) * w];
        for (x, out_slot) in out_row.iter_mut().enumerate() {
            let c = rows[(y + r) * w + x];
            let mut acc = [
                kernel.weights[0] * c[0],
                kernel.weights[0] * c[1],
                kernel.weights[0] * c[2],
                kernel.weights[0] * c[3],
            ];
            for d in 1..=r {
                let wt = kernel.weights[d];
                let a = rows[(y + r - d) * w + x];
                let b = rows[(y + r + d) * w + x];
                for k in 0..4 {
                    acc[k] += wt * (a[k] + b[k]);
                }
            }
            *out_slot = acc;
        }
    }
    out
}

/// 单通道可分离对称核噪声场（粗尺度直接路径，与 `direct_kernel_field4(...)[0]` 逐位等价）。
pub fn direct_kernel_field1(
    origin: [u32; 2],
    size: Size,
    kernel: &GrainKernel,
    layer_salt: u32,
    frame_seed: u32,
) -> Vec<f64> {
    let r = kernel.radius;
    let (w, h) = (size.width as usize, size.height as usize);
    let (ew, eh) = (w + 2 * r, h + 2 * r);
    let start_x = origin[0].wrapping_sub(r as u32);
    let start_y = origin[1].wrapping_sub(r as u32);

    let mut raw = vec![0.0; ew * eh];
    for y in 0..eh {
        let gy = start_y.wrapping_add(y as u32);
        let row = &mut raw[y * ew..(y + 1) * ew];
        for (x, slot) in row.iter_mut().enumerate() {
            *slot = hash_z1(start_x.wrapping_add(x as u32), gy, layer_salt, frame_seed);
        }
    }

    let mut rows = vec![0.0; w * eh];
    for y in 0..eh {
        let src_row = &raw[y * ew..(y + 1) * ew];
        let out_row = &mut rows[y * w..(y + 1) * w];
        for (x, out_slot) in out_row.iter_mut().enumerate() {
            let mut acc = kernel.weights[0] * src_row[x + r];
            for d in 1..=r {
                acc += kernel.weights[d] * (src_row[x + r - d] + src_row[x + r + d]);
            }
            *out_slot = acc;
        }
    }

    let mut out = vec![0.0; w * h];
    for y in 0..h {
        let out_row = &mut out[y * w..(y + 1) * w];
        for (x, out_slot) in out_row.iter_mut().enumerate() {
            let mut acc = kernel.weights[0] * rows[(y + r) * w + x];
            for d in 1..=r {
                acc += kernel.weights[d] * (rows[(y + r - d) * w + x] + rows[(y + r + d) * w + x]);
            }
            *out_slot = acc;
        }
    }
    out
}

/// 连续物理粗网格平滑三次 B 样条单通道噪声场（用于 `q_c > 6.5` 的大尺度粗团簇）。
pub fn coarse_bspline_field1(
    origin: [u32; 2],
    size: Size,
    p_eff: f64,
    cfg: &GrainConfig,
    layer_salt: u32,
    frame_seed: u32,
) -> Vec<f64> {
    let (pitch, gain) = cfg.coarse_bspline_params(p_eff);
    let (w, h) = (size.width as usize, size.height as usize);
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        let gy = f64::from(origin[1]) + y as f64;
        let uy = (gy + 0.5) / pitch;
        let iy = uy.floor() as i64;
        let fy = uy - iy as f64;
        let wy: [f64; 6] = std::array::from_fn(|j| smoothed_bspline3(fy - (j as f64 - 2.0)));
        let cy: [u32; 6] = std::array::from_fn(|j| (iy + j as i64 - 2) as u32);
        let out_row = &mut out[y * w..(y + 1) * w];
        for (x, slot) in out_row.iter_mut().enumerate() {
            let gx = f64::from(origin[0]) + x as f64;
            let ux = (gx + 0.5) / pitch;
            let ix = ux.floor() as i64;
            let fx = ux - ix as f64;
            let wx: [f64; 6] = std::array::from_fn(|i| smoothed_bspline3(fx - (i as f64 - 2.0)));
            let cx: [u32; 6] = std::array::from_fn(|i| (ix + i as i64 - 2) as u32);
            let mut acc = 0.0;
            for j in 0..6 {
                let mut row_acc = 0.0;
                for i in 0..6 {
                    row_acc += wx[i] * hash_z1(cx[i], cy[j], layer_salt, frame_seed);
                }
                acc += wy[j] * row_acc;
            }
            *slot = gain * acc;
        }
    }
    out
}

/// 生成双尺度噪声场：细尺度 4 通道 + 粗尺度单通道（支持整图任意 `origin` 切片渲染零接缝）。
pub fn dual_scale_fields(
    full_size: Size,
    origin: [u32; 2],
    size: Size,
    grain_size: GrainSize,
    cfg: &GrainConfig,
    frame_seed: u32,
) -> (Vec<[f64; 4]>, Vec<f64>) {
    let p_eff = cfg.effective_pixel_um(full_size, grain_size);
    let k_fine = spatial::grain_kernel(APERTURE_UM, cfg.fine_diameter_um, p_eff);
    let fine = direct_kernel_field4(origin, size, &k_fine, 0, frame_seed);

    let q_c = cfg.coarse_diameter_um / p_eff;
    let coarse = if q_c <= COARSE_DIRECT_LIMIT_Q {
        let k_coarse = spatial::grain_kernel(APERTURE_UM, cfg.coarse_diameter_um, p_eff);
        direct_kernel_field1(origin, size, &k_coarse, 1, frame_seed)
    } else {
        coarse_bspline_field1(origin, size, p_eff, cfg, 1, frame_seed)
    };
    (fine, coarse)
}

/// 对线性 Rec.2020 成片施加双尺度结构颗粒（`Off` 原样返回）。
#[allow(clippy::too_many_arguments)]
pub fn apply_grain(
    src: &[[f64; 3]],
    full_size: Size,
    origin: [u32; 2],
    size: Size,
    grain: Grain,
    mono: bool,
    cfg: &GrainConfig,
    frame_seed: u32,
) -> Vec<[f64; 3]> {
    if !grain.is_enabled() {
        return src.to_vec();
    }
    let (fine, coarse) = dual_scale_fields(full_size, origin, size, grain.size, cfg, frame_seed);
    apply_grain_with_fields(src, &fine, &coarse, grain.roughness, mono, cfg)
}

/// 复用已算好的双尺度噪声场 `(fine, coarse)` 施加颗粒。
pub fn apply_grain_with_fields(
    src: &[[f64; 3]],
    fine: &[[f64; 4]],
    coarse: &[f64],
    roughness: GrainRoughness,
    mono: bool,
    cfg: &GrainConfig,
) -> Vec<[f64; 3]> {
    let s_rough = cfg.roughness_scale(roughness);
    if s_rough <= 0.0 {
        return src.to_vec();
    }
    let base_sigma = s_rough * cfg.ref_sigma_48;
    let coarse_bal = cfg.coarse_point_balance();

    src.iter()
        .zip(fine.iter().zip(coarse.iter()))
        .map(|(&rgb, (zf, &zc))| {
            let y = rec2020_luma(rgb);
            if !y.is_finite() || y <= 0.0 {
                return rgb;
            }
            let yc = y.clamp(0.0, 1.0);
            let t = luma_to_t(yc);
            let env = cfg.tonal_envelope(t);
            if env <= 0.0 {
                return rgb;
            }
            let sigma = base_sigma * env;

            // 1. 亮度骨架：双尺度单点对比度均衡混合（严格守恒 UX-06 缩放一致）
            let alpha_l = cfg.coarse_energy_weight(t);
            let wl_f = (1.0 - alpha_l).sqrt();
            let wl_c = alpha_l.sqrt() * coarse_bal;
            let g_l = wl_f * zf[0] + wl_c * zc;

            let dt_l = sigma * g_l;
            let t_new = (t + dt_l).clamp(0.0, 1.5);
            let y_new = t_to_luma(t_new);
            let scale_l = if yc > 1e-7 { y_new / yc } else { 1.0 };
            let x1 = [rgb[0] * scale_l, rgb[1] * scale_l, rgb[2] * scale_l];

            if mono {
                return x1;
            }

            // 2. 彩色有机色度微起伏：严格仅走细尺度染料云（杜绝粗团簇低频彩斑）
            let rho_c = cfg.chroma_ratio(t, s_rough);
            let raw_c = [zf[1], zf[2], zf[3]];
            let raw_c_luma = rec2020_luma(raw_c);
            let dc = [
                raw_c[0] - raw_c_luma,
                raw_c[1] - raw_c_luma,
                raw_c[2] - raw_c_luma,
            ];
            // 保护单通道逼近 0 的高饱和色，避免单边 max(0) 截断产生亮蓝/青噪点
            let min_ch = x1[0].min(x1[1]).min(x1[2]);
            let sat_guard = smoothstep(0.0, 0.035 * y_new.max(1e-5), min_ch);
            let chroma_scale = sigma * rho_c * sat_guard * dluma_dt(t_new.min(1.0));
            [
                (x1[0] + chroma_scale * dc[0]).max(0.0),
                (x1[1] + chroma_scale * dc[1]).max(0.0),
                (x1[2] + chroma_scale * dc[2]).max(0.0),
            ]
        })
        .collect()
}

/// GPU 颗粒核计算结果（细核恒为直接核；粗核按 `q_c <= 6.5` 切直接核或 B 样条）。
#[derive(Clone, Copy, Debug)]
pub struct GrainGpuKernels {
    pub fine: GrainKernel,
    pub coarse_direct: Option<GrainKernel>,
    pub pitch: f64,
    pub coarse_gain: f64,
}

impl GrainGpuKernels {
    pub fn build(full_size: Size, grain_size: GrainSize, cfg: &GrainConfig) -> Self {
        let p_eff = cfg.effective_pixel_um(full_size, grain_size);
        let fine = spatial::grain_kernel(APERTURE_UM, cfg.fine_diameter_um, p_eff);
        let q_c = cfg.coarse_diameter_um / p_eff;
        if q_c <= COARSE_DIRECT_LIMIT_Q {
            let coarse = spatial::grain_kernel(APERTURE_UM, cfg.coarse_diameter_um, p_eff);
            debug_assert!(
                fine.radius <= DIRECT_FINE_MAX_RADIUS,
                "q_c <= 6.5 时细核半宽 {} 不得超过 {DIRECT_FINE_MAX_RADIUS}",
                fine.radius
            );
            debug_assert!(
                coarse.radius <= DIRECT_COARSE_MAX_RADIUS,
                "q_c <= 6.5 时粗核半宽 {} 不得超过 {DIRECT_COARSE_MAX_RADIUS}",
                coarse.radius
            );
            Self {
                fine,
                coarse_direct: Some(coarse),
                pitch: 0.0,
                coarse_gain: 0.0,
            }
        } else {
            let (pitch, coarse_gain) = cfg.coarse_bspline_params(p_eff);
            Self {
                fine,
                coarse_direct: None,
                pitch,
                coarse_gain,
            }
        }
    }

    pub const fn is_bspline(&self) -> bool {
        self.coarse_direct.is_none()
    }
}

/// 打包 `grain.wgsl` 的 uniform 缓冲（208 字节）。
pub fn grain_params_bytes(
    tile_origin: [u32; 2],
    grain: Grain,
    mono: bool,
    frame_seed: u32,
    cfg: &GrainConfig,
    kernels: &GrainGpuKernels,
) -> Vec<u8> {
    let s_rough = cfg.roughness_scale(grain.roughness);
    let base_sigma = s_rough * cfg.ref_sigma_48;
    let inv_env_norm = 1.0 / cfg.envelope_norm();
    let coarse_bal = cfg.coarse_point_balance();
    let r_fine = kernels.fine.radius as u32;
    let r_coarse = kernels.coarse_direct.map_or(0, |k| k.radius as u32);
    let coarse_is_bspline = u32::from(kernels.is_bspline());

    let mut bytes = Vec::with_capacity(GRAIN_PARAMS_SIZE as usize);
    for u in [
        tile_origin[0],
        tile_origin[1],
        frame_seed,
        u32::from(mono),
        r_fine,
        r_coarse,
        coarse_is_bspline,
        0,
    ] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    for v in [
        base_sigma,
        inv_env_norm,
        coarse_bal,
        s_rough,
        kernels.pitch,
        kernels.coarse_gain,
        0.0,
        0.0,
    ] {
        bytes.extend_from_slice(&(v as f32).to_le_bytes());
    }
    for i in 0..=spatial::GRAIN_MAX_RADIUS {
        let wf = kernels.fine.weights[i] as f32;
        let wc = kernels.coarse_direct.map_or(0.0, |k| k.weights[i] as f32);
        for v in [wf, wc, 0.0, 0.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    debug_assert_eq!(bytes.len() as u64, GRAIN_PARAMS_SIZE);
    bytes
}
