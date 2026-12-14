//! 显示编码的 f64 CPU 参考实现。
//!
//! 这是规格（`docs/specs/display-encode.md`）的可执行版本，GPU 版本的对错以它为准。
//! 这里只求清楚、精确，不求快；每个函数对应规格里的一节，名字也一样。

use std::fmt;
use std::sync::LazyLock;

use crate::input_transform::reference::{
    self as input_ref, D65, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec,
    rgb_to_xyz, working_space_matrix,
};
use crate::input_transform::{Curve, IccError, SourceColorSpace};

/// 规格 3.2（v5）：自定义显示器 ICC 反传递曲线查找表的节点数（按 `u = √c` 等距索引）。
pub const INV_TRC_LUT_LEN: usize = 4096;

/// 规格 3.2：线性段和幂函数段的分界（线性值）。
pub const SRGB_THRESHOLD: f64 = 0.003_130_8;
/// 规格 3.2：线性段的斜率。
pub const SRGB_LINEAR_SLOPE: f64 = 12.92;
/// 规格 3.2：幂函数段的指数是 `1 / SRGB_GAMMA`。
pub const SRGB_GAMMA: f64 = 2.4;
/// 规格 3.2：幂函数段的缩放和偏移，`V = 1.055 · c^(1/2.4) − 0.055`。
pub const SRGB_SCALE: f64 = 1.055;
pub const SRGB_OFFSET: f64 = 0.055;

/// 规格 3.3：行坐标进哈希前加的常数。
pub const SEED_ROW_SALT: u32 = 0x632b_e5ab;
pub const SEED_FRAME_MUL: u32 = 0x9e37_79b9;
pub const SEED_FRAME_SALT: u32 = 0x85eb_ca6b;
/// 规格 3.3：G、B 通道的种子相对 R 通道的增量。
pub const SEED_CHANNEL_SALT: [u32; 3] = [0, 0x1b87_3593, 0x2c1b_3c6d];
/// 规格 3.3：第二个均匀随机数的种子 = 第一个种子 XOR 这个常数。
pub const SEED_PAIR_XOR: u32 = 0x9e37_79b9;

/// 规格 3.4：8 位码值的最大值。
pub const CODE_MAX: f64 = 255.0;

/// 规格第 2 节：Display P3 的原色 (x, y)，即 SMPTE EG 432-1 的 P3 原色。
pub const DISPLAY_P3_PRIMARIES: [[f64; 2]; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];

/// 规格第 2 节：输出的显示色彩空间，创建编码器时选。
///
/// 两种的白点（D65）和传递函数（sRGB 的分段曲线，规格 3.2）都相同，只差原色，
/// 也就是规格 3.0 的矩阵。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplaySpace {
    /// sRGB：ITU-R BT.709 原色。
    Srgb,
    /// Display P3（苹果定义）：P3 原色。macOS 的预览用它，窗口图层标的也是它。
    DisplayP3,
}

impl DisplaySpace {
    /// 全部显示色彩空间，测试逐个检查用。
    pub const ALL: [DisplaySpace; 2] = [DisplaySpace::Srgb, DisplaySpace::DisplayP3];

    /// 规格第 2 节表里的原色 (x, y)，依次是 R、G、B。
    pub fn primaries(self) -> [[f64; 2]; 3] {
        match self {
            DisplaySpace::Srgb => SRGB_PRIMARIES,
            DisplaySpace::DisplayP3 => DISPLAY_P3_PRIMARIES,
        }
    }
}

/// 规格 3.0：工作空间（线性 Rec.2020，D65）→ 显示原色下的线性值（D65）的矩阵。
/// 两边白点相同，不做色适应；矩阵按输入转换规格 4.1 的方法由色度坐标算出。
pub fn display_matrix(space: DisplaySpace) -> Mat3 {
    mat_mul(
        &mat_inv(&rgb_to_xyz(space.primaries(), D65)),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    )
}

/// 规格 3.0.1（v5）：预设显示空间的归一化亮度权重（RGB→XYZ 矩阵的第二行，之和为 1）。
pub fn display_luma(space: DisplaySpace) -> [f64; 3] {
    let row = rgb_to_xyz(space.primaries(), D65)[1];
    let sum = row[0] + row[1] + row[2];
    [row[0] / sum, row[1] / sum, row[2] / sum]
}

static SRGB_MATRIX: LazyLock<Mat3> = LazyLock::new(|| display_matrix(DisplaySpace::Srgb));
static DISPLAY_P3_MATRIX: LazyLock<Mat3> =
    LazyLock::new(|| display_matrix(DisplaySpace::DisplayP3));
static SRGB_LUMA: LazyLock<[f64; 3]> = LazyLock::new(|| display_luma(DisplaySpace::Srgb));
static DISPLAY_P3_LUMA: LazyLock<[f64; 3]> =
    LazyLock::new(|| display_luma(DisplaySpace::DisplayP3));

/// 规格 3.0：工作空间的线性值 x → 显示原色下的线性值 c = M_d · x。
pub fn to_display_primaries(space: DisplaySpace, x: [f64; 3]) -> [f64; 3] {
    let matrix = match space {
        DisplaySpace::Srgb => &*SRGB_MATRIX,
        DisplaySpace::DisplayP3 => &*DISPLAY_P3_MATRIX,
    };
    mat_vec(matrix, x)
}

/// 规格 3.0.1（v5，D-36 第 9 条方案 A）：负分量保亮度域内无损收域。
///
/// 域内颜色（三分量均 ≥ 0）逐位原样返回；存在负分量时沿到目标空间同亮度中灰的直线收域。
pub fn gamut_compress(c: [f64; 3], luma: [f64; 3]) -> [f64; 3] {
    let c_min = c[0].min(c[1]).min(c[2]);
    if c_min >= 0.0 {
        return c;
    }
    let y = luma[0] * c[0] + luma[1] * c[1] + luma[2] * c[2];
    if y.is_nan() || y <= 0.0 {
        return [0.0; 3];
    }
    // 代数恒等：y + (y / (y - c_min)) * (v - y) = (y / (y - c_min)) * (v - c_min)，
    // 写成后一种形式避免 v == c_min 时大数相减的灾难性抵消（在 f32 下保证精确为 0）。
    let t = y / (y - c_min);
    c.map(|v| (t * (v - c_min)).max(0.0))
}

/// 自定义显示器 ICC 配置解析错误（v5，COL-01，D-36 第 8 条）。
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayIccError {
    /// 底层 ICC 解析或 Matrix-TRC 标签缺失/不合法（含纯 cLUT / BToA 配置）。
    Icc(IccError),
    /// 显示器原色亮度权重含非正值。
    NonPositiveLuminance,
    /// 显示器传递曲线非单调递增或退化，无法反解。
    NonInvertibleTrc { channel: usize },
}

impl DisplayIccError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Icc(error) => error.code(),
            Self::NonPositiveLuminance => "display_icc.non_positive_luminance",
            Self::NonInvertibleTrc { .. } => "display_icc.non_invertible_trc",
        }
    }
}

impl fmt::Display for DisplayIccError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Icc(error) => write!(f, "{error}"),
            Self::NonPositiveLuminance => write!(f, "显示器 ICC 原色亮度权重非正"),
            Self::NonInvertibleTrc { channel } => {
                write!(f, "显示器 ICC 第 {channel} 通道传递曲线无法反解")
            }
        }
    }
}

impl std::error::Error for DisplayIccError {}

/// 自定义显示器 Matrix-TRC ICC 配置（v5，COL-01，D-36 第 8 条）。
///
/// 由 `input_transform::SourceColorSpace::from_icc` 解析得到前向原色矩阵 `C` 和三条前向 TRC，
/// 离线算出 `M_d = C⁻¹ · M_ws`、归一化亮度权重以及每通道 4096 项 `u = √c` 反 TRC 查找表。
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayProfile {
    matrix: Mat3,
    luma: [f64; 3],
    inv_trc: [Vec<f64>; 3],
}

impl DisplayProfile {
    /// 解析显示器 ICC 字节（仅支持 Matrix-TRC RGB 配置，纯 LUT 配置返回错误由外壳退回 sRGB）。
    pub fn from_icc(bytes: &[u8]) -> Result<Self, DisplayIccError> {
        let source = SourceColorSpace::from_icc(bytes).map_err(DisplayIccError::Icc)?;
        Self::from_source_color_space(&source)
    }

    /// 由已校验的 [`SourceColorSpace`] 构造目标显示配置。
    pub fn from_source_color_space(source: &SourceColorSpace) -> Result<Self, DisplayIccError> {
        let c = source.colorants();
        let raw_luma = [c[1][0], c[1][1], c[1][2]];
        if raw_luma.iter().any(|&w| !w.is_finite() || w <= 0.0) {
            return Err(DisplayIccError::NonPositiveLuminance);
        }
        let sum = raw_luma[0] + raw_luma[1] + raw_luma[2];
        let luma = [raw_luma[0] / sum, raw_luma[1] / sum, raw_luma[2] / sum];
        let matrix = mat_mul(&mat_inv(c), &working_space_matrix());

        let mut inv_trc_vec = Vec::with_capacity(3);
        for (channel, curve) in source.curves().iter().enumerate() {
            inv_trc_vec.push(build_inverse_trc_lut(curve, channel)?);
        }
        let inv_trc: [Vec<f64>; 3] = inv_trc_vec.try_into().expect("3 个通道");
        Ok(Self {
            matrix,
            luma,
            inv_trc,
        })
    }

    /// 工作空间（线性 Rec.2020，D65）→ 显示器原色线性 RGB 的 3×3 矩阵。
    pub fn matrix(&self) -> &Mat3 {
        &self.matrix
    }

    /// 目标显示器归一化亮度权重（之和为 1）。
    pub fn luma(&self) -> [f64; 3] {
        self.luma
    }

    /// 每通道 4096 项 `u = √c` 反传递曲线查找表。
    pub fn inv_trc(&self) -> &[Vec<f64>; 3] {
        &self.inv_trc
    }

    /// 规格 3.2（v5）：用 `u = √c` 反 TRC 查找表编码单个通道的裁剪后线性值 c ∈ [0, 1]。
    pub fn encode_channel(&self, channel: usize, c: f64) -> f64 {
        lut_encode(&self.inv_trc[channel], c)
    }
}

/// 规格 3.2（v5）：对单通道反 TRC 查找表按 `u = √c` 线性插值。
pub fn lut_encode(table: &[f64], c: f64) -> f64 {
    let last = table.len() - 1;
    let u = c.clamp(0.0, 1.0).sqrt();
    let p = u * last as f64;
    let k = (p.floor() as usize).min(last - 1);
    let frac = p - k as f64;
    table[k] + frac * (table[k + 1] - table[k])
}

/// 用 64 步二分法反解前向传递曲线 `T(v) = target`，生成 4096 项 `u = √c` 查找表。
fn build_inverse_trc_lut(curve: &Curve, channel: usize) -> Result<Vec<f64>, DisplayIccError> {
    let eval = |x: f64| -> Option<f64> {
        input_ref::transfer(curve, x)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    };
    let mut prev = eval(0.0).ok_or(DisplayIccError::NonInvertibleTrc { channel })?;
    let y0 = prev;
    for i in 1..=256 {
        let cur =
            eval(f64::from(i) / 256.0).ok_or(DisplayIccError::NonInvertibleTrc { channel })?;
        if cur + 1e-4 < prev {
            return Err(DisplayIccError::NonInvertibleTrc { channel });
        }
        prev = prev.max(cur);
    }
    let y1 = prev;
    if y1 <= y0 + 1e-4 {
        return Err(DisplayIccError::NonInvertibleTrc { channel });
    }
    let last = (INV_TRC_LUT_LEN - 1) as f64;
    let mut lut = Vec::with_capacity(INV_TRC_LUT_LEN);
    for i in 0..INV_TRC_LUT_LEN {
        let u = i as f64 / last;
        let target = u * u;
        if target <= y0 {
            lut.push(0.0);
            continue;
        }
        if target >= y1 {
            lut.push(1.0);
            continue;
        }
        let mut lo = 0.0f64;
        let mut hi = 1.0f64;
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            let y = eval(mid).unwrap_or(0.0);
            if y < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lut.push(0.5 * (lo + hi));
    }
    Ok(lut)
}

/// 显示编码目标：预设显示色彩空间（sRGB / Display P3）或自定义显示器 Matrix-TRC ICC。
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayTarget {
    Preset(DisplaySpace),
    Icc(Box<DisplayProfile>),
}

impl DisplayTarget {
    pub fn matrix(&self) -> Mat3 {
        match self {
            Self::Preset(space) => display_matrix(*space),
            Self::Icc(profile) => *profile.matrix(),
        }
    }

    pub fn luma(&self) -> [f64; 3] {
        match self {
            Self::Preset(space) => display_luma(*space),
            Self::Icc(profile) => profile.luma(),
        }
    }
}

impl From<DisplaySpace> for DisplayTarget {
    fn from(space: DisplaySpace) -> Self {
        Self::Preset(space)
    }
}

/// 规格 3.1：裁剪到 [0, 1]。
pub fn clip(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// 规格 3.2：sRGB 编码（IEC 61966-2-1）。输入是裁剪后的线性值 c ∈ [0, 1]。
pub fn srgb_encode(c: f64) -> f64 {
    if c <= SRGB_THRESHOLD {
        SRGB_LINEAR_SLOPE * c
    } else {
        SRGB_SCALE * c.powf(1.0 / SRGB_GAMMA) - SRGB_OFFSET
    }
}

/// 规格 3.3：lowbias32 整数哈希（Chris Wellons，公有领域）。全部按 32 位无符号整数取模运算。
pub fn lowbias32(x: u32) -> u32 {
    let mut v = x;
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb_352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846c_a68b);
    v ^= v >> 16;
    v
}

/// 规格 3.3：取哈希的高 24 位，得到 [0, 1) 里 2⁻²⁴ 的整数倍。
pub fn uniform01(seed: u32) -> f64 {
    f64::from(lowbias32(seed) >> 8) / 16_777_216.0
}

/// 规格 3.3：像素 (x, y) 三个通道的 TPDF 抖动噪声，每个都在 (−1, 1) 里、单位是 1 个码值。
///
/// 每个值都是 2⁻²⁴ 的整数倍、绝对值小于 1，所以能用 f32 精确表示：GPU 必须逐位一致。
pub fn dither_noise(x: u32, y: u32) -> [f64; 3] {
    dither_noise_for_frame(x, y, 0)
}

/// 规格 3.3（视频扩展）：带时域帧种子 `frame_seed` 的 TPDF 抖动噪声。
///
/// `frame_seed == 0` 时与 [`dither_noise`] 逐位一致；视频逐帧传递增帧号可避免静态抖动纹。
pub fn dither_noise_for_frame(x: u32, y: u32, frame_seed: u32) -> [f64; 3] {
    let mut h = x ^ lowbias32(y.wrapping_add(SEED_ROW_SALT));
    if frame_seed != 0 {
        h ^= lowbias32(
            frame_seed
                .wrapping_mul(SEED_FRAME_MUL)
                .wrapping_add(SEED_FRAME_SALT),
        );
    }
    let seed = lowbias32(h);
    SEED_CHANNEL_SALT.map(|salt| {
        let s = seed.wrapping_add(salt);
        uniform01(s) - uniform01(s ^ SEED_PAIR_XOR)
    })
}

/// 规格 3.4：量化前的值 t = 255·V + 0.5 + n。
pub fn pre_quantize(encoded: f64, noise: f64) -> f64 {
    CODE_MAX * encoded + 0.5 + noise
}

/// 规格 3.4：码值 q = clamp(⌊t⌋, 0, 255)。
pub fn quantize(t: f64) -> u8 {
    // clamp 之后一定在 [0, 255] 里，转换不会截断。
    t.floor().clamp(0.0, CODE_MAX) as u8
}

/// 一个像素在每一级的中间结果，逐级对比测试用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelTrace {
    /// 规格 3.0 的输出 c（显示原色下的线性值，裁剪前）。
    pub display: [f64; 3],
    /// 规格 3.2 的输出 V（R、G、B）。
    pub encoded: [f64; 3],
    /// 规格 3.3 的输出 n。
    pub noise: [f64; 3],
    /// 规格 3.4 的 t。
    pub pre_quantize: [f64; 3],
    /// 规格 3.4 的输出 q。
    pub code: [u8; 3],
}

/// 按规格第 3 节完整算一个像素，保留每一级的中间结果。`linear_rgb` 是工作空间里的线性值，
/// 输出到 `space` 这个显示色彩空间。
pub fn trace_pixel(space: DisplaySpace, linear_rgb: [f64; 3], x: u32, y: u32) -> PixelTrace {
    let display = to_display_primaries(space, linear_rgb);
    let luma = match space {
        DisplaySpace::Srgb => *SRGB_LUMA,
        DisplaySpace::DisplayP3 => *DISPLAY_P3_LUMA,
    };
    let compressed = gamut_compress(display, luma);
    let encoded = compressed.map(|value| srgb_encode(clip(value)));
    let noise = dither_noise(x, y);
    let pre_quantize = [0, 1, 2].map(|k| self::pre_quantize(encoded[k], noise[k]));
    let code = pre_quantize.map(quantize);
    PixelTrace {
        display,
        encoded,
        noise,
        pre_quantize,
        code,
    }
}

/// 按规格第 3 节完整算一个像素，支持预设空间与自定义显示器 Matrix-TRC ICC（v5）。
pub fn trace_pixel_target(
    target: &DisplayTarget,
    linear_rgb: [f64; 3],
    x: u32,
    y: u32,
) -> PixelTrace {
    match target {
        DisplayTarget::Preset(space) => trace_pixel(*space, linear_rgb, x, y),
        DisplayTarget::Icc(profile) => {
            let display = mat_vec(profile.matrix(), linear_rgb);
            let compressed = gamut_compress(display, profile.luma());
            let encoded = [0, 1, 2].map(|k| profile.encode_channel(k, clip(compressed[k])));
            let noise = dither_noise(x, y);
            let pre_quantize = [0, 1, 2].map(|k| self::pre_quantize(encoded[k], noise[k]));
            let code = pre_quantize.map(quantize);
            PixelTrace {
                display,
                encoded,
                noise,
                pre_quantize,
                code,
            }
        }
    }
}

/// 编码一个像素，返回 R、G、B 码值（A 恒为 255，不在这里返回）。
pub fn encode_pixel(space: DisplaySpace, linear_rgb: [f64; 3], x: u32, y: u32) -> [u8; 3] {
    trace_pixel(space, linear_rgb, x, y).code
}

/// 编码整幅图。`linear_rgb` 按行优先存放，长度必须是 `width × height`。
pub fn encode_image(
    space: DisplaySpace,
    width: u32,
    height: u32,
    linear_rgb: &[[f64; 3]],
) -> Vec<[u8; 3]> {
    assert_eq!(
        linear_rgb.len(),
        width as usize * height as usize,
        "像素数和尺寸不符"
    );
    linear_rgb
        .iter()
        .enumerate()
        .map(|(i, &rgb)| {
            let x = (i % width as usize) as u32;
            let y = (i / width as usize) as u32;
            encode_pixel(space, rgb, x, y)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        DisplaySpace, PixelTrace, SRGB_THRESHOLD, clip, display_matrix, dither_noise, encode_image,
        encode_pixel, lowbias32, quantize, srgb_encode, to_display_primaries, trace_pixel,
    };
    use crate::input_transform::reference::{D65, REC2020_PRIMARIES, mat_inv, mat_vec, rgb_to_xyz};

    /// 规格 3.0 的矩阵和规格里的六位数一致；每行加起来是 1（灰还是灰，白还是白）。
    #[test]
    fn display_matrix_matches_spec() {
        let expected = [
            (
                DisplaySpace::Srgb,
                [
                    [1.660491, -0.587641, -0.072850],
                    [-0.124550, 1.132900, -0.008349],
                    [-0.018151, -0.100579, 1.118730],
                ],
            ),
            (
                DisplaySpace::DisplayP3,
                [
                    [1.343578, -0.282180, -0.061399],
                    [-0.065297, 1.075788, -0.010490],
                    [0.002822, -0.019598, 1.016777],
                ],
            ),
        ];
        for (space, expected) in expected {
            let actual = display_matrix(space);
            for row in 0..3 {
                for column in 0..3 {
                    assert!(
                        (actual[row][column] - expected[row][column]).abs() < 5e-7,
                        "{space:?} 第 {row} 行第 {column} 列是 {}",
                        actual[row][column]
                    );
                }
                let sum: f64 = actual[row].iter().sum();
                assert!(
                    (sum - 1.0).abs() < 1e-12,
                    "{space:?} 第 {row} 行加起来是 {sum}"
                );
            }
            let gray = to_display_primaries(space, [0.18; 3]);
            assert!(gray.iter().all(|v| (v - 0.18).abs() < 1e-12));
        }
    }

    /// 规格 3.0 的核对：P3 的纯红转到工作空间是 (0.753833, 0.045744, −0.001210)，
    /// 再转回 Display P3 是 (1, 0, 0)。
    #[test]
    fn display_p3_red_round_trip() {
        let p3_to_xyz = rgb_to_xyz(DisplaySpace::DisplayP3.primaries(), D65);
        let xyz_to_working = mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65));
        let red_xyz = mat_vec(&p3_to_xyz, [1.0, 0.0, 0.0]);
        let red_working = mat_vec(&xyz_to_working, red_xyz);
        let expected = [0.753833, 0.045744, -0.001210];
        for k in 0..3 {
            assert!(
                (red_working[k] - expected[k]).abs() < 5e-7,
                "分量 {k} 是 {}",
                red_working[k]
            );
        }
        let back = to_display_primaries(DisplaySpace::DisplayP3, red_working);
        for (k, expected) in [1.0, 0.0, 0.0].into_iter().enumerate() {
            assert!(
                (back[k] - expected).abs() < 1e-12,
                "分量 {k} 是 {}",
                back[k]
            );
        }
    }

    /// 灰（R = G = B）在两种显示色彩空间里码值相同（规格第 2 节）。
    #[test]
    fn gray_codes_match_across_spaces() {
        for step in 0..=64 {
            let value = f64::from(step) / 64.0;
            for (x, y) in [(0, 0), (5, 9), (300, 17)] {
                assert_eq!(
                    encode_pixel(DisplaySpace::Srgb, [value; 3], x, y),
                    encode_pixel(DisplaySpace::DisplayP3, [value; 3], x, y),
                    "灰 {value}，像素 ({x}, {y})"
                );
            }
        }
    }

    /// sRGB 标准里常引用的几组值（线性 → 编码），自己用公式核对过。
    #[test]
    fn srgb_encode_known_values() {
        assert_eq!(srgb_encode(0.0), 0.0);
        assert!((srgb_encode(1.0) - 1.0).abs() < 1e-15);
        // 18% 灰 → 约 0.4614（8 位约 118）。
        assert!((srgb_encode(0.18) - 0.461_356_129_500_441_64).abs() < 1e-12);
        // 线性段：12.92 · 0.001。
        assert!((srgb_encode(0.001) - 0.012_92).abs() < 1e-15);
    }

    /// 两段在分界处几乎连续：差约 2.9e-8，比 8 位的 1 个码值（3.9e-3）小五个数量级。
    #[test]
    fn srgb_encode_seam_is_tiny() {
        let below = srgb_encode(SRGB_THRESHOLD);
        let above = srgb_encode(SRGB_THRESHOLD + f64::EPSILON);
        assert!((below - above).abs() < 3e-8, "{below} vs {above}");
    }

    #[test]
    fn srgb_encode_is_monotonic_except_at_seam() {
        let mut previous = srgb_encode(0.0);
        for i in 1..=100_000 {
            let value = srgb_encode(f64::from(i) / 100_000.0);
            // 分界处有约 2.9e-8 的回落，其余处处严格递增。
            assert!(value > previous - 3e-8, "第 {i} 个采样点不单调");
            previous = value;
        }
    }

    #[test]
    fn clip_limits_range() {
        assert_eq!(clip(-0.5), 0.0);
        assert_eq!(clip(1.5), 1.0);
        assert_eq!(clip(0.25), 0.25);
    }

    /// lowbias32 的几个固定输出，防止有人“顺手优化”改了常数。
    #[test]
    fn lowbias32_fixed_outputs() {
        assert_eq!(lowbias32(0), 0);
        // 用独立的 Python 实现算出的值。
        assert_eq!(lowbias32(1), 0x6889_90c0);
        assert_eq!(lowbias32(0xdead_beef), 0xe628_c683);
    }

    /// 噪声都是 2⁻²⁴ 的整数倍、落在 (−1, 1)，能用 f32 精确表示。
    #[test]
    fn noise_is_exact_in_f32_and_in_range() {
        for y in 0..64 {
            for x in 0..64 {
                for n in dither_noise(x, y) {
                    assert!(n > -1.0 && n < 1.0);
                    assert_eq!(f64::from(n as f32), n);
                    assert_eq!((n * 16_777_216.0).fract(), 0.0);
                }
            }
        }
    }

    /// TPDF：均值约 0、方差约 1/6（两个独立均匀分布之差）。
    #[test]
    fn noise_statistics_are_tpdf() {
        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        let mut count = 0.0;
        for y in 0..256 {
            for x in 0..256 {
                for n in dither_noise(x, y) {
                    sum += n;
                    sum_sq += n * n;
                    count += 1.0;
                }
            }
        }
        let mean = sum / count;
        let variance = sum_sq / count - mean * mean;
        assert!(mean.abs() < 5e-3, "均值 {mean}");
        assert!((variance - 1.0 / 6.0).abs() < 5e-3, "方差 {variance}");
    }

    /// TPDF 抖动的要点：量化结果的均值等于输入（不随信号偏移）。
    /// 离 0 或 255 不到 1 个码值时，噪声会被裁剪，均值偏向中间（规格 3.4），所以目标值避开两端。
    #[test]
    fn dithered_mean_tracks_input() {
        let (width, height) = (256, 256);
        for target_code in [1.3f64, 17.5, 118.25, 253.6] {
            // 先反求线性值，让编码值正好是 target_code / 255。
            let encoded = target_code / 255.0;
            let linear = if encoded <= 0.040_45 {
                encoded / 12.92
            } else {
                ((encoded + 0.055) / 1.055).powf(2.4)
            };
            let pixels = vec![[linear; 3]; width * height];
            let codes = encode_image(DisplaySpace::Srgb, width as u32, height as u32, &pixels);
            let mean = codes.iter().map(|c| f64::from(c[0])).sum::<f64>() / codes.len() as f64;
            assert!(
                (mean - target_code).abs() < 0.01,
                "目标 {target_code}，均值 {mean}"
            );
        }
    }

    #[test]
    fn quantize_clamps_and_floors() {
        assert_eq!(quantize(-0.7), 0);
        assert_eq!(quantize(0.999), 0);
        assert_eq!(quantize(1.0), 1);
        assert_eq!(quantize(255.4), 255);
        assert_eq!(quantize(256.6), 255);
    }

    #[test]
    fn trace_is_consistent() {
        for space in DisplaySpace::ALL {
            let input = [0.18, -0.2, 2.0];
            let PixelTrace {
                display,
                encoded,
                noise,
                pre_quantize,
                code,
            } = trace_pixel(space, input, 7, 11);
            assert_eq!(display, to_display_primaries(space, input));
            assert!(
                display[1] < 0.0 && display[2] > 1.0,
                "{space:?}：{display:?}"
            );
            let luma = super::display_luma(space);
            let compressed = super::gamut_compress(display, luma);
            // v5 方案 A：有正亮度且存在负分量时，保亮度收域把最负分量收至 0。
            assert_eq!(compressed[1], 0.0);
            assert_eq!(encoded[1], 0.0);
            for k in 0..3 {
                assert!((encoded[k] - srgb_encode(clip(compressed[k]))).abs() < 1e-15);
                assert_eq!(pre_quantize[k], 255.0 * encoded[k] + 0.5 + noise[k]);
                assert_eq!(code[k], quantize(pre_quantize[k]));
            }
            // 纯域内超出 1.0 的高亮仍由 clip 截断为 1.0。
            let bright = trace_pixel(space, [2.0; 3], 7, 11);
            assert!((bright.encoded[2] - 1.0).abs() < 1e-15);
            assert!(bright.code[2] >= 254);
        }
    }

    #[test]
    fn gamut_compress_is_lossless_in_gamut_and_preserves_luminance() {
        let luma = super::display_luma(DisplaySpace::Srgb);
        // 域内像素逐位不变。
        let in_gamut = [0.25, 0.5, 0.75];
        assert_eq!(super::gamut_compress(in_gamut, luma), in_gamut);
        // 负分量超域色：保亮度且所有分量 ≥ 0。
        let out_gamut = [0.9, 0.1, -0.2];
        let y_before = luma[0] * out_gamut[0] + luma[1] * out_gamut[1] + luma[2] * out_gamut[2];
        let compressed = super::gamut_compress(out_gamut, luma);
        let y_after = luma[0] * compressed[0] + luma[1] * compressed[1] + luma[2] * compressed[2];
        assert!(compressed.iter().all(|&v| v >= 0.0));
        assert_eq!(compressed[2], 0.0);
        assert!((y_after - y_before).abs() < 1e-14);
        // 负亮度压到黑。
        assert_eq!(super::gamut_compress([-0.1, -0.2, 0.05], luma), [0.0; 3]);
    }

    #[test]
    fn custom_icc_profile_round_trips_srgb_closely() {
        let icc = crate::input_transform::icc_srgb_for_test();
        let profile = super::DisplayProfile::from_icc(&icc).unwrap();
        // sRGB ICC 查找表编码和解析 sRGB 编码在整个 [0, 1] 上差距极小（远小于 0.05 个 8 位码值）。
        let mut worst = 0.0f64;
        for i in 0..=1000 {
            let c = f64::from(i) / 1000.0;
            let expected = srgb_encode(c);
            let actual = profile.encode_channel(0, c);
            worst = worst.max((actual - expected).abs());
        }
        assert!(worst < 5e-4, "sRGB 反 TRC 查找表最大误差 {worst:e}");
    }
}
