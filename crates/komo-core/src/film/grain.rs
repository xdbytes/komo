//! 成片域双尺度结构颗粒（D-50、D-56、D-57，规格 `docs/specs/film-model.md` 第 19.4 节）。
//!
//! - 作用在 `PrintStage` 末尾（`[tone]`/`[curve]` 之后、`CompositionStage` 之前）的线性 Rec.2020 成片，
//!   固定 135 全画幅 `36.0 mm`；
//! - 只有一个参数：把底片多放大几倍（`Off / Weak / Medium / Strong`，默认 `Weak`；放大 1 倍是这款胶卷的现实颗粒）；
//! - 强弱和影调由底片算：各卷手册的颗粒度 × 从底片到成片的斜率，沿中灰轴摊成一张表（[`GrainTone`]），
//!   参考实现和 GPU 用同一张；
//! - 双尺度（细微晶粒 + 粗团簇 Clumping）按成片 CIE L* 感知明度 t ∈ [0, 1] 自动分配；
//! - 黑白胶片严格逐位 `R = G = B`；彩色胶片仅在细尺度叠加克制有机色度，阴影收敛并保护高饱和单通道；
//! - 零常驻显存、纯整数 `lowbias32` 哈希、整图全局坐标（分块与 100% 视口逐像素零接缝）。

use serde::{Deserialize, Serialize};

use super::model::{FilmModel, MIDDLE_GRAY};
use super::reference::{self, FilmParams, PrintAdjust};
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

/// `grain_direct` 管线下细核/粗核最大半宽。q_f ≤ 6.5 × 16.25 / 24.375，
/// 对应细核半宽最大为 4。工作组数组每边须容纳 16 + 2R 个采样点。
pub const DIRECT_FINE_MAX_RADIUS: usize = 4;
pub const DIRECT_COARSE_MAX_RADIUS: usize = 5;

/// 影调表的格子数：`t = j / 127`（规格第 19.4 节）。
pub const GRAIN_TONE_NODES: usize = 128;
/// 沿中灰轴的取样点数：每 0.1 档一点。
pub(super) const GRAY_AXIS_SAMPLES: usize = 181;
/// 中灰轴的范围：胶片实际受到的曝光，相对 18% 灰的档数。
const GRAY_AXIS_STOPS: [f64; 2] = [-10.0, 8.0];
/// 从底片到成片的斜率取染料量 ±4σ 这一段的平均。
const SLOPE_SPAN: f64 = 4.0;
/// 黑白的强度系数：彩色的彩噪按审片压过，黑白没有彩噪可压，按人眼模型折算后同比例减轻（D-56）。
const MONO_GAIN: f64 = 0.7;

/// `GrainParams` GPU uniform 字节数：3 个 vec4 + 9 个权重 vec4 + 影调表 32 个 vec4 = 704 字节。
pub const GRAIN_PARAMS_SIZE: u64 = (3 + 9 + GRAIN_TONE_NODES as u64 / 4) * 16;

/// 颗粒哈希常数（与 `grain.wgsl` 逐位一致）。
pub const GRAIN_ROW_SALT: u32 = 0x632b_e5ab;
pub const GRAIN_CH_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_LAYER_MUL: u32 = 0x85eb_ca6b;
pub const GRAIN_FRAME_MUL: u32 = 0xc2b2_ae35;
pub const GRAIN_FRAME_SALT: u32 = 0x27d4_eb2d;

/// 颗粒档位（`[grain] roughness`，默认 [`Self::Weak`]）：把底片多放大几倍。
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

    /// 底片的放大倍数 m，1 是这款胶卷的现实颗粒：颗粒大小直接乘 m，48 μm 强度跟着涨
    /// （弱、中、强的中灰是现实的 1.33 / 1.71 / 2.12 倍）。`Off` 不出颗粒。
    pub const fn enlargement(self) -> f64 {
        match self {
            Self::Off => 1.0,
            Self::Weak => std::f64::consts::SQRT_2,
            Self::Medium => 2.0,
            Self::Strong => 2.0 * std::f64::consts::SQRT_2,
        }
    }
}

/// `[grain]`：成片域双尺度结构颗粒参数（格式第 19 版，默认 `Weak`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grain {
    pub roughness: GrainRoughness,
}

impl Grain {
    /// 关闭颗粒（供缩略图与逐像素隔离测试使用）。
    pub const fn off() -> Self {
        Self {
            roughness: GrainRoughness::Off,
        }
    }

    pub const fn is_enabled(self) -> bool {
        self.roughness.is_enabled()
    }
}

/// 双尺度噪声场与彩噪的标定常数（所有胶卷相同，规格第 19.4 节）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainConfig {
    /// 放大 1 倍时的细尺度微云直径（μm）。
    pub fine_diameter_um: f64,
    /// 放大 1 倍时的粗尺度团簇直径（μm）。
    pub coarse_diameter_um: f64,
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
            fine_diameter_um: 16.25,
            coarse_diameter_um: 24.375,
            coarse_max_weight: 0.56,
            coarse_fade_lo: 0.14,
            coarse_fade_hi: 0.78,
            chroma_shadow: 0.09,
            chroma_mid: 0.20,
        }
    }
}

impl GrainConfig {
    /// 粗团簇能量占比 α_c(t) ∈ [0, coarse_max_weight]。
    pub fn coarse_energy_weight(&self, t: f64) -> f64 {
        self.coarse_max_weight * (1.0 - smoothstep(self.coarse_fade_lo, self.coarse_fade_hi, t))
    }

    /// 粗尺度物理单点对比度均衡常数 b（与渲染像素尺度 p 和档位无关，严格守恒 UX-06 缩放一致性）。
    pub fn coarse_point_balance(&self) -> f64 {
        let vf = spatial::grain_aperture_variance(APERTURE_UM, self.fine_diameter_um);
        let vc = spatial::grain_aperture_variance(APERTURE_UM, self.coarse_diameter_um);
        (self.coarse_diameter_um / self.fine_diameter_um) * (vc / vf).sqrt()
    }

    /// 彩色色度耦合振幅比例 ρ_c(t)。
    pub fn chroma_ratio(&self, t: f64) -> f64 {
        self.chroma_shadow + (self.chroma_mid - self.chroma_shadow) * smoothstep(0.14, 0.48, t)
    }

    /// 给定整图尺寸与颗粒档位，返回有效像素尺度 `p_eff = p / m`（μm/px）。
    pub fn effective_pixel_um(&self, full_size: Size, roughness: GrainRoughness) -> f64 {
        spatial::pixel_um(full_size) / roughness.enlargement()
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

/// 颗粒的影调表（规格第 19.4 节）：成片感知明度 `t` 处的亮度调制幅度 σ，由胶片、介质和印放参数算出。
/// 和档位、位置、负片曝光都无关：弱、中、强和所有分块共用一张。
#[derive(Clone, Debug, PartialEq)]
pub struct GrainTone {
    /// 黑白胶片：只调亮度，逐位 `R = G = B`。
    pub mono: bool,
    /// `t = j / 127` 处的 σ，已除掉两层合成的增益，48 μm 孔径量到的强度正好是 [`gray_axis`] 的 S
    /// （黑白再乘 0.7）。
    pub sigma: [f64; GRAIN_TONE_NODES],
}

impl GrainTone {
    pub fn build(model: &FilmModel, params: &FilmParams, cfg: &GrainConfig) -> Self {
        let axis = gray_axis(model, params, GRAY_AXIS_SAMPLES);
        let mut sigma = [0.0; GRAIN_TONE_NODES];
        spread_over_tone(&axis, &mut sigma);
        let gain = if model.mono { MONO_GAIN } else { 1.0 };
        let balance = cfg.coarse_point_balance();
        for (j, s) in sigma.iter_mut().enumerate() {
            let alpha = cfg.coarse_energy_weight(j as f64 / (GRAIN_TONE_NODES - 1) as f64);
            *s *= gain / (1.0 - alpha + alpha * balance * balance).sqrt();
        }
        // 成片的纯白没有颗粒：最后一格是 0，和“亮度到 1 就原样保留”连续地接上，单精度把 1 算成
        // 0.9999999 也不会多出颗粒。
        sigma[GRAIN_TONE_NODES - 1] = 0.0;
        Self {
            mono: model.mono,
            sigma,
        }
    }

    /// 影调表读哪些参数：负片曝光、光晕和档位换成固定值，它们变了不用重建（规格第 19.4 节）。
    pub(super) fn inputs(params: &FilmParams) -> FilmParams {
        FilmParams {
            exposure: 0.0,
            halation: 0.0,
            grain: Grain::off(),
            ..params.clone()
        }
    }

    /// `t ∈ [0, 1]` 处的 σ（相邻两格线性插值）。
    pub fn sigma_at(&self, t: f64) -> f64 {
        let u = t.clamp(0.0, 1.0) * (GRAIN_TONE_NODES - 1) as f64;
        let i = (u as usize).min(GRAIN_TONE_NODES - 2);
        self.sigma[i] + (u - i as f64) * (self.sigma[i + 1] - self.sigma[i])
    }
}

/// 沿中灰轴取 `samples` 点，每点是成片明度 `t` 和 48 μm 孔径的成片颗粒度 `S`（`t` 的单位）：
/// `G_k = [T(c + h_k e_k) − T(c − h_k e_k)] / (2 h_k)`，`h_k = 4 σ_k`，`S = √Σ (G_k σ_k)²`。
/// 往下减到 0 截住，分母用实际的差。取样点是胶片实际受到的曝光，所以结果和负片曝光无关。
pub(super) fn gray_axis(model: &FilmModel, params: &FilmParams, samples: usize) -> Vec<[f64; 2]> {
    let white_balance = reference::white_balance(model, params);
    let gray = reference::apply_white_balance(white_balance.as_ref(), [MIDDLE_GRAY; 3]);
    let offsets = reference::print_offsets(model, params);
    let adjust = PrintAdjust::from_params(model, params);
    let tone = |c: [f64; 3]| {
        luma_to_t(rec2020_luma(reference::print_pixel_adjusted(
            model, offsets, &adjust, c,
        )))
    };
    // 黑白三层是同一层银，印放只看第 0 层：动它就是三层一起动，算一次。
    let layers = if model.mono { 1 } else { 3 };
    let [first, last] = GRAY_AXIS_STOPS;
    (0..samples)
        .map(|i| {
            let stops = first + (last - first) * i as f64 / (samples - 1) as f64;
            let log_h = reference::negative_exposure_filtered(model, stops, params.bw_filter, gray);
            let c = reference::curve_lookup(&model.negative_curve, log_h);
            let sigma = reference::granularity_lookup(&model.granularity, c);
            let mut variance = 0.0;
            for k in 0..layers {
                let h = SLOPE_SPAN * sigma[k];
                if h <= 0.0 {
                    continue;
                }
                let (mut hi, mut lo) = (c, c);
                hi[k] += h;
                lo[k] = (lo[k] - h).max(0.0);
                let slope = (tone(hi) - tone(lo)) / (hi[k] - lo[k]);
                variance += (slope * sigma[k]).powi(2);
            }
            [tone(c), variance.sqrt()]
        })
        .collect()
}

/// 把中灰轴上的 `(t, S)` 摊到等间隔的 `t` 格子上：相邻两点连线，经过的格子各记一次、取平均（色调曲线
/// 先升后降时一个明度对应几处曝光）；没经过的格子取最近的有值格。
pub(super) fn spread_over_tone(axis: &[[f64; 2]], nodes: &mut [f64]) {
    let last = (nodes.len() - 1) as f64;
    let mut hits = vec![0u32; nodes.len()];
    nodes.fill(0.0);
    for pair in axis.windows(2) {
        let (lo, hi) = if pair[0][0] <= pair[1][0] {
            (pair[0], pair[1])
        } else {
            (pair[1], pair[0])
        };
        for j in (lo[0] * last).ceil() as usize..nodes.len() {
            let t = j as f64 / last;
            if t >= hi[0] {
                break;
            }
            nodes[j] += lo[1] + (t - lo[0]) / (hi[0] - lo[0]) * (hi[1] - lo[1]);
            hits[j] += 1;
        }
    }
    let filled: Vec<usize> = (0..nodes.len()).filter(|&j| hits[j] > 0).collect();
    for &j in &filled {
        nodes[j] /= f64::from(hits[j]);
    }
    for j in 0..nodes.len() {
        if hits[j] == 0
            && let Some(&near) = filled.iter().min_by_key(|&&i| i.abs_diff(j))
        {
            nodes[j] = nodes[near];
        }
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
    roughness: GrainRoughness,
    cfg: &GrainConfig,
    frame_seed: u32,
) -> (Vec<[f64; 4]>, Vec<f64>) {
    let p_eff = cfg.effective_pixel_um(full_size, roughness);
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
    tone: &GrainTone,
    cfg: &GrainConfig,
    frame_seed: u32,
) -> Vec<[f64; 3]> {
    if !grain.is_enabled() {
        return src.to_vec();
    }
    let (fine, coarse) =
        dual_scale_fields(full_size, origin, size, grain.roughness, cfg, frame_seed);
    let coarse_bal = cfg.coarse_point_balance();

    src.iter()
        .zip(fine.iter().zip(coarse.iter()))
        .map(|(&rgb, (zf, &zc))| {
            // 纯黑、纯白、高于 1 的高光和非有限值原样保留。
            let y = rec2020_luma(rgb);
            if !(y > 0.0 && y < 1.0) {
                return rgb;
            }
            let t = luma_to_t(y);
            let sigma = tone.sigma_at(t);

            // 1. 亮度骨架：双尺度单点对比度均衡混合（严格守恒 UX-06 缩放一致）
            let alpha_l = cfg.coarse_energy_weight(t);
            let wl_f = (1.0 - alpha_l).sqrt();
            let wl_c = alpha_l.sqrt() * coarse_bal;
            let g_l = wl_f * zf[0] + wl_c * zc;

            let dt_l = sigma * g_l;
            let t_new = (t + dt_l).clamp(0.0, 1.5);
            let y_new = t_to_luma(t_new);
            let scale_l = if y > 1e-7 { y_new / y } else { 1.0 };
            let x1 = [rgb[0] * scale_l, rgb[1] * scale_l, rgb[2] * scale_l];

            if tone.mono {
                return x1;
            }

            // 2. 彩色有机色度微起伏：严格仅走细尺度染料云（杜绝粗团簇低频彩斑）
            let rho_c = cfg.chroma_ratio(t);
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
    pub coarse_balance: f64,
}

impl GrainGpuKernels {
    pub fn build(full_size: Size, roughness: GrainRoughness, cfg: &GrainConfig) -> Self {
        let p_eff = cfg.effective_pixel_um(full_size, roughness);
        let fine = spatial::grain_kernel(APERTURE_UM, cfg.fine_diameter_um, p_eff);
        let coarse_balance = cfg.coarse_point_balance();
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
                coarse_balance,
            }
        } else {
            let (pitch, coarse_gain) = cfg.coarse_bspline_params(p_eff);
            Self {
                fine,
                coarse_direct: None,
                pitch,
                coarse_gain,
                coarse_balance,
            }
        }
    }

    pub const fn is_bspline(&self) -> bool {
        self.coarse_direct.is_none()
    }
}

/// 打包 `grain.wgsl` 的 uniform 缓冲（704 字节）。
pub fn grain_params_bytes(
    tile_origin: [u32; 2],
    frame_seed: u32,
    tone: &GrainTone,
    kernels: &GrainGpuKernels,
) -> Vec<u8> {
    let r_fine = kernels.fine.radius as u32;
    let r_coarse = kernels.coarse_direct.map_or(0, |k| k.radius as u32);

    let mut bytes = Vec::with_capacity(GRAIN_PARAMS_SIZE as usize);
    for u in [
        tile_origin[0],
        tile_origin[1],
        frame_seed,
        u32::from(tone.mono),
        r_fine,
        r_coarse,
        0,
        0,
    ] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut push = |values: [f64; 4]| {
        for v in values {
            bytes.extend_from_slice(&(v as f32).to_le_bytes());
        }
    };
    push([
        kernels.pitch,
        kernels.coarse_gain,
        kernels.coarse_balance,
        0.0,
    ]);
    for i in 0..=spatial::GRAIN_MAX_RADIUS {
        let coarse = kernels.coarse_direct.map_or(0.0, |k| k.weights[i]);
        push([kernels.fine.weights[i], coarse, 0.0, 0.0]);
    }
    for sigma in tone.sigma.as_chunks::<4>().0 {
        push(*sigma);
    }
    debug_assert_eq!(bytes.len() as u64, GRAIN_PARAMS_SIZE);
    bytes
}
