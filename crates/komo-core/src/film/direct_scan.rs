//! 彩色负片底片直扫 / 数字反转（`docs/specs/film-model.md` 第 23 节，Phase 1 / D-41）。
//!
//! 与暗房光学印放（`Optical`）、反转片直扫（`DirectScan`）、黑白印放（`Bw`）并列：
//! 1. 窄带 RGB 扫描通道（中心 655 / 545 / 450 nm，FWHM 22 nm）透射读取负片净光谱密度；
//! 2. 固定解析参考 C-41 染料基（中性单位增益归一，全胶片共用、零厂商曲线内嵌）宽带牛顿反解去串色，
//!    再折回标准负片的层间效应（扫描仪的换算按常见彩负校准，D-54），存为 33³ 四面体表 `unmix`；不做分通道
//!    反差矫正，忠实保留每款负片的红/绿/蓝曲线差异与个性；
//! 3. 复用印放曝光（档）与 CMY 滤色（CC）物理密度偏移，经确定性 Grade-2 S 曲线与建表期一次性
//!    精确黑点补偿（未曝光片基 c = 0 严格归 0，中灰严格归 0.18，零每帧直方图漂移）输出至工作空间
//!    线性 Rec.2020 RGB。

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

use super::model::{
    InvertContext, Lut3, MIDDLE_GRAY, ModelError, PRINT_TABLE_SIZE, integral_densities, invert,
    node_value, spectral_density,
};
use super::reference;
use super::spectral::{COUNT, LAMBDA_MIN, STEP, Spectrum};
use super::stock::{FilmStock, INTERLAYER};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// 内置底片直扫（标准）的内部编号（存于 `[print] paper`，`EditState` 格式第 7 版）。
pub const DIRECT_SCAN_STANDARD_ID: &str = "direct-scan-standard";
/// 内置底片直扫（柔顺）的内部编号（存于 `[print] paper`，`EditState` 格式第 7 版）。
pub const DIRECT_SCAN_SOFT_ID: &str = "direct-scan-soft";

/// 窄带 RGB 扫描通道中心波长（nm，规格第 23.2 节）。
const SCANNER_CENTERS_NM: [f64; 3] = [655.0, 545.0, 450.0];
/// 窄带 RGB 扫描通道半高全宽（nm，规格第 23.2 节）。
const SCANNER_FWHM_NM: f64 = 22.0;

/// Grade-2 S 曲线常数 `a0 = 0.18^(-1/2) - 1`（规格第 23.3 节）。
pub const S_CURVE_A0: f64 = 1.357_022_603_955_158_5;
/// S 曲线 `exp2` 指数钳位上限（防止极端印放曝光/滤色参数下 f32 溢出，规格第 23.3 节）。
pub const S_CURVE_EXP_LIMIT: f64 = 80.0;

/// 彩色负片底片直扫的内置反差档案（规格第 23.1 节）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectScanProfile {
    /// 标准（Grade-2，$\Gamma = 2.20$）：暗部扎实、自然通透的商业扫描仪观感。
    Standard,
    /// 柔顺（宽容度优先，$\Gamma = 1.75$）：暗部层次舒展、高光过渡柔和。
    Soft,
}

impl DirectScanProfile {
    /// 全部内置档案，按界面展示顺序排列。
    pub const ALL: [Self; 2] = [Self::Standard, Self::Soft];

    /// 由编辑状态 `[print] paper` 的内部编号识别内置底片直扫档案。
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            DIRECT_SCAN_STANDARD_ID => Some(Self::Standard),
            DIRECT_SCAN_SOFT_ID => Some(Self::Soft),
            _ => None,
        }
    }

    /// 写入编辑状态与附属文件的稳定内部编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Standard => DIRECT_SCAN_STANDARD_ID,
            Self::Soft => DIRECT_SCAN_SOFT_ID,
        }
    }

    /// S 曲线在物理密度单位上的反差斜率 $\Gamma$（规格第 23.1、23.3 节）。
    pub const fn gamma(self) -> f64 {
        match self {
            Self::Standard => 2.20,
            Self::Soft => 1.75,
        }
    }

    /// 导出 EXIF `ImageDescription` 与英文界面用的 ASCII 名称。
    pub const fn ascii_name(self) -> &'static str {
        match self {
            Self::Standard => "Direct Scan (Standard)",
            Self::Soft => "Direct Scan (Soft)",
        }
    }
}

/// 给定印放介质编号是否为内置底片直扫档案。
pub fn is_direct_scan_id(id: &str) -> bool {
    DirectScanProfile::from_id(id).is_some()
}

/// 规格 23.2：窄带 RGB 扫描仪通道光谱权重 $W_k(\lambda)$（三通道各自总和为 1）。
pub fn scanner_channels() -> &'static [Spectrum; 3] {
    static CHANNELS: OnceLock<[Spectrum; 3]> = OnceLock::new();
    CHANNELS.get_or_init(|| {
        let sigma = SCANNER_FWHM_NM / (2.0 * (2.0 * std::f64::consts::LN_2).sqrt());
        SCANNER_CENTERS_NM.map(|center| {
            let mut raw = [0.0; COUNT];
            let mut sum = 0.0;
            for (i, slot) in raw.iter_mut().enumerate() {
                let lam = f64::from(LAMBDA_MIN + STEP * i as u32);
                let z = (lam - center) / sigma;
                let v = (-0.5 * z * z).exp();
                *slot = v;
                sum += v;
            }
            raw.map(|v| v / sum)
        })
    })
}

/// 规格 23.2：固定解析参考 C-41 染料基（洁净室高斯叠加，并经中性单位增益归一，使等密度中性灰
/// `ΔD = (d, d, d)` 去串色后恒为 `u = (d, d, d)`）。
pub fn reference_dyes() -> &'static [Spectrum; 3] {
    static DYES: OnceLock<[Spectrum; 3]> = OnceLock::new();
    DYES.get_or_init(|| {
        let gauss = |lam: f64, mu: f64, sigma: f64| -> f64 {
            let z = (lam - mu) / sigma;
            (-0.5 * z * z).exp()
        };
        let mut raw = [[0.0; COUNT]; 3];
        for i in 0..COUNT {
            let lam = f64::from(LAMBDA_MIN + STEP * i as u32);
            raw[0][i] = gauss(lam, 685.0, 58.0)
                + 0.030 * gauss(lam, 430.0, 45.0)
                + 0.010 * gauss(lam, 555.0, 40.0);
            raw[1][i] = gauss(lam, 548.0, 36.0)
                + 0.008 * gauss(lam, 435.0, 35.0)
                + 0.012 * gauss(lam, 635.0, 45.0);
            raw[2][i] = gauss(lam, 445.0, 38.0) + 0.016 * gauss(lam, 510.0, 28.0);
        }
        for curve in &mut raw {
            let peak = curve.iter().copied().fold(0.0_f64, f64::max);
            for v in curve.iter_mut() {
                *v /= peak;
            }
        }
        let channels = scanner_channels();
        let zero = [0.0; COUNT];
        let scales = invert(channels, &raw, &zero, [1.0; 3], [1.0; 3])
            .expect("固定解析参考 C-41 染料基必可解出中性单位增益");
        std::array::from_fn(|j| raw[j].map(|v| scales[j] * v))
    })
}

/// 规格 23.3：线性 sRGB → 工作空间线性 Rec.2020 的固定 3×3 变换矩阵（均以 D65 为白点）。
pub fn srgb_to_rec2020() -> Mat3 {
    let xyz_to_2020 = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
    let srgb_to_xyz = rgb_to_xyz(SRGB_PRIMARIES, D65);
    mat_mul(&xyz_to_2020, &srgb_to_xyz)
}

/// 规格 23.2：标准负片层间响应的逆 M = L⁻¹。标准负片就是层间强度 q = 1、图样 [`INTERLAYER`] 的负片，
/// L[j][j] = 1 + Σ_k T[j][k]，L[j][k] = −T[j][k]。每行之和是 1，三层相等的灰不变。
pub fn interlayer_unfold() -> Mat3 {
    mat_inv(&std::array::from_fn(|j| {
        std::array::from_fn(|k| {
            if j == k {
                1.0 + INTERLAYER[j].iter().sum::<f64>()
            } else {
                -INTERLAYER[j][k]
            }
        })
    }))
}

/// 规格 23.2：单点精确窄带读取 + 参考染料基宽带去串色 + 折回标准负片的层间（离散误差测试用）。
pub fn unmix_exact(negative: &FilmStock, c: [f64; 3]) -> Option<[f64; 3]> {
    let base = negative.dmin?;
    let channels = scanner_channels();
    let ref_dyes = reference_dyes();
    let base_scan = integral_densities(channels, &base);
    let total_scan = integral_densities(channels, &spectral_density(&base, &negative.dye, c));
    let net = [0, 1, 2].map(|k| total_scan[k] - base_scan[k]);
    let u = invert(channels, ref_dyes, &[0.0; COUNT], net, net)?;
    Some(mat_vec(&interlayer_unfold(), u))
}

/// 规格 23.2：为彩色负片建 33³ 四面体去串色表 `c → u(c)`（已折回标准负片的层间）。按 `k` 切片并行，并沿 `i` 方向续接牛顿初值。
pub fn unmix_table(negative: &FilmStock, range: [[f64; 2]; 3]) -> Result<Lut3, ModelError> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(PRINT_TABLE_SIZE);
    unmix_table_with_threads(negative, range, threads)
}

/// 同 [`unmix_table`]，线程数由调用方指定：`threads <= 1` 走纯串行退路（不调用 `std::thread::scope`，
/// 兼容单线程 `wasm32`，D-42），结果与多线程并行逐位相同。
pub(crate) fn unmix_table_with_threads(
    negative: &FilmStock,
    range: [[f64; 2]; 3],
    threads: usize,
) -> Result<Lut3, ModelError> {
    let size = PRINT_TABLE_SIZE;
    let base = negative.dmin.expect("彩色负片的胶片包校验过最小密度");
    let channels = scanner_channels();
    let ref_dyes = reference_dyes();
    let base_scan = integral_densities(channels, &base);
    let base_trans: Spectrum = std::array::from_fn(|i| 10f64.powf(-base[i]));
    let factors: [Vec<Spectrum>; 3] = std::array::from_fn(|axis| {
        (0..size)
            .map(|n| {
                let v = node_value(range[axis], size, n);
                std::array::from_fn(|i| 10f64.powf(-v * negative.dye[axis][i]))
            })
            .collect()
    });
    let zero = [0.0; COUNT];
    let solver = InvertContext::new(channels, ref_dyes, &zero);
    let mut nodes = vec![[0.0; 3]; size * size * size];
    let threads = threads.min(size);
    let slab = size * size;
    let fill_chunk = |k_start: usize, chunk: &mut [[f64; 3]]| -> bool {
        let mut jk_trans = [0.0; COUNT];
        let (ch0, ch1, ch2) = (&channels[0], &channels[1], &channels[2]);
        for (offset, k_slab) in chunk.chunks_mut(slab).enumerate() {
            let k = k_start + offset;
            let fk = &factors[2][k];
            for j in 0..size {
                let fj = &factors[1][j];
                for l in 0..COUNT {
                    jk_trans[l] = base_trans[l] * fj[l] * fk[l];
                }
                let mut init = [0.0; 3];
                for i in 0..size {
                    let fi = &factors[0][i];
                    let (mut t0, mut t1, mut t2) = (0.0, 0.0, 0.0);
                    for l in 0..COUNT {
                        let t = fi[l] * jk_trans[l];
                        t0 += ch0[l] * t;
                        t1 += ch1[l] * t;
                        t2 += ch2[l] * t;
                    }
                    let net = [
                        -t0.log10() - base_scan[0],
                        -t1.log10() - base_scan[1],
                        -t2.log10() - base_scan[2],
                    ];
                    let start = if i == 0 { net } else { init };
                    match solver
                        .invert(net, start)
                        .or_else(|| solver.invert(net, net))
                    {
                        Some(u) => {
                            k_slab[j * size + i] = u;
                            init = u;
                        }
                        None => return false,
                    }
                }
            }
        }
        true
    };
    let ok = if threads <= 1 {
        fill_chunk(0, &mut nodes)
    } else {
        let per_thread = size.div_ceil(threads);
        let failed = std::sync::atomic::AtomicBool::new(false);
        let qos = crate::worker::CallerQos::current();
        std::thread::scope(|scope| {
            for (chunk_index, chunk) in nodes.chunks_mut(slab * per_thread).enumerate() {
                let k_start = chunk_index * per_thread;
                let fill_chunk = &fill_chunk;
                let failed = &failed;
                scope.spawn(move || {
                    qos.apply();
                    if !fill_chunk(k_start, chunk) {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        !failed.load(std::sync::atomic::Ordering::Relaxed)
    };
    if !ok {
        return Err(ModelError::Inversion {
            id: negative.id.clone(),
            log_h: 0.0,
        });
    }
    let unfold = interlayer_unfold();
    for node in &mut nodes {
        *node = mat_vec(&unfold, *node);
    }
    Ok(Lut3 { size, range, nodes })
}

/// 规格 23.3：确定性 $C^\infty$ Grade-2 摄影 S 曲线（$p = 2$，零 `pow`、防溢出钳位）。
pub fn s_curve(gamma: f64, x: f64) -> f64 {
    let exp = (-gamma * std::f64::consts::LOG2_10 * x).clamp(-S_CURVE_EXP_LIMIT, S_CURVE_EXP_LIMIT);
    let inv = 1.0 / (1.0 + S_CURVE_A0 * exp.exp2());
    inv * inv
}

/// 彩色负片底片直扫后段的查找表与精确黑点补偿常数（规格第 23 节）。
#[derive(Clone, Debug, PartialEq)]
pub struct DirectNegScanPrint {
    pub profile: DirectScanProfile,
    /// 33³ 四面体去串色表 `c → u(c)`（标准/柔顺共享同一份 `Arc<Lut3>`）。
    pub unmix: Arc<Lut3>,
    /// 正常曝光点中灰经 `unmix` 查表所得净密度 `u_mid`（仅偏移，不做分通道斜率缩放）。
    pub u_mid: [f64; 3],
    /// 未曝光片基（c = 0）经 `unmix` 查表所得净密度 `u_zero`（第 27.2 节影调重算黑点补偿用）。
    pub u_zero: [f64; 3],
    /// 建表期一次性求解的黑点补偿微偏移 $\delta_k$，使 `c = 0 → 0` 与 `c = c_mid → 0.18` 同时精确成立。
    pub deltas: [f64; 3],
    /// 未曝光片基处 S 曲线值 `y_base[k] = S(u_zero[k] - u_mid[k] + deltas[k])`。
    pub y_base: [f64; 3],
    /// 归一化跨度倒数 `1 / (1 - y_base[k])`。
    pub inv_span: [f64; 3],
    /// 线性 sRGB → 工作空间线性 Rec.2020 矩阵。
    pub srgb_to_2020: Mat3,
}

impl DirectNegScanPrint {
    /// 由已建好的 33³ 去串色表、正常曝光点中灰染料量 `c_mid` 与档案构建后段常数（无需重建 33³ 表）。
    pub fn build(unmix: Arc<Lut3>, c_mid: [f64; 3], profile: DirectScanProfile) -> Self {
        let gamma = profile.gamma();
        let u_mid = reference::tetrahedral(&unmix, c_mid);
        let u_zero = reference::tetrahedral(&unmix, [0.0; 3]);
        let mut deltas = [0.0; 3];
        let mut y_base = [0.0; 3];
        let mut inv_span = [1.0; 3];
        for k in 0..3 {
            let d_base = u_zero[k] - u_mid[k];
            let (mut lo, mut hi) = (-0.5, 0.5);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                let yb = s_curve(gamma, d_base + mid);
                let ym = (s_curve(gamma, mid) - yb) / (1.0 - yb);
                if ym < MIDDLE_GRAY {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let delta = 0.5 * (lo + hi);
            let yb = s_curve(gamma, d_base + delta);
            deltas[k] = delta;
            y_base[k] = yb;
            inv_span[k] = 1.0 / (1.0 - yb);
        }
        Self {
            profile,
            unmix,
            u_mid,
            u_zero,
            deltas,
            y_base,
            inv_span,
            srgb_to_2020: srgb_to_rec2020(),
        }
    }

    /// 规格 23.3：合成到去串色密度 `u` 上的三通道偏移 `−u_mid − lg 2 · E_p + F / 100 + δ`。
    pub fn offsets(&self, print_exposure: f64, filters: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| {
            -self.u_mid[k] - 2f64.log10() * print_exposure + filters[k] / 100.0 + self.deltas[k]
        })
    }

    /// 规格 27.2 路径 ②：影调后的黑点补偿 `(y_base_eff, inv_span_eff)`：片基 `d_base = u_zero − u_mid`
    /// 经同一 `tone_shape_3`，未曝光片基 c = 0 仍严格输出 0。
    pub fn toned_black_point(&self, tone: &reference::Tone) -> ([f64; 3], [f64; 3]) {
        let gamma = self.profile.gamma();
        let d_base: [f64; 3] = std::array::from_fn(|k| self.u_zero[k] - self.u_mid[k]);
        let out = reference::tone_shape_3(tone, d_base, reference::TONE_KNEE);
        let y_base: [f64; 3] = std::array::from_fn(|k| s_curve(gamma, out[k] + self.deltas[k]));
        (y_base, y_base.map(|y| 1.0 / (1.0 - y)))
    }

    /// 规格 23.3、27.2：同 [`Self::tone_map`]，S 曲线之前在 `d_rel = (u + 偏移) − δ`（中灰为 0）上加影调
    /// `tone`，再用影调后的黑点补偿（[`Self::toned_black_point`]）；`None` 就是 [`Self::tone_map`]。
    pub fn tone_map_toned(
        &self,
        offsets: [f64; 3],
        u: [f64; 3],
        tone: Option<&reference::Tone>,
    ) -> [f64; 3] {
        let Some(tone) = tone else {
            return self.tone_map(offsets, u);
        };
        let gamma = self.profile.gamma();
        let (y_base, inv_span) = self.toned_black_point(tone);
        let d_rel: [f64; 3] = std::array::from_fn(|k| u[k] + offsets[k] - self.deltas[k]);
        let out = reference::tone_shape_3(tone, d_rel, reference::TONE_KNEE);
        let y: [f64; 3] = std::array::from_fn(|k| {
            ((s_curve(gamma, out[k] + self.deltas[k]) - y_base[k]) * inv_span[k]).max(0.0)
        });
        mat_vec(&self.srgb_to_2020, y)
    }

    /// 规格 23.3：去串色净密度 `u` + 偏移 → Grade-2 S 曲线 + 精确黑点补偿 → 工作空间线性 Rec.2020 RGB。
    pub fn tone_map(&self, offsets: [f64; 3], u: [f64; 3]) -> [f64; 3] {
        let gamma = self.profile.gamma();
        let y: [f64; 3] = std::array::from_fn(|k| {
            ((s_curve(gamma, u[k] + offsets[k]) - self.y_base[k]) * self.inv_span[k]).max(0.0)
        });
        mat_vec(&self.srgb_to_2020, y)
    }
}
