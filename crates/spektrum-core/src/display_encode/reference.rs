//! 显示编码的 f64 CPU 参考实现。
//!
//! 这是规格（`docs/specs/display-encode.md`）的可执行版本，GPU 版本的对错以它为准。
//! 这里只求清楚、精确，不求快；每个函数对应规格里的一节，名字也一样。

use std::sync::LazyLock;

use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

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
/// 规格 3.3：G、B 通道的种子相对 R 通道的增量。
pub const SEED_CHANNEL_SALT: [u32; 3] = [0, 0x1b87_3593, 0x2c1b_3c6d];
/// 规格 3.3：第二个均匀随机数的种子 = 第一个种子 XOR 这个常数。
pub const SEED_PAIR_XOR: u32 = 0x9e37_79b9;

/// 规格 3.4：8 位码值的最大值。
pub const CODE_MAX: f64 = 255.0;

/// 规格 3.0：工作空间（线性 Rec.2020，D65）→ 线性 sRGB（BT.709，D65）的矩阵。
/// 两边白点相同，不做色适应；矩阵按输入转换规格 4.1 的方法由色度坐标算出。
pub fn display_matrix() -> Mat3 {
    mat_mul(
        &mat_inv(&rgb_to_xyz(SRGB_PRIMARIES, D65)),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    )
}

static DISPLAY_MATRIX: LazyLock<Mat3> = LazyLock::new(display_matrix);

/// 规格 3.0：工作空间的线性值 x → 线性 sRGB 值 c = M_d · x。
pub fn to_display_primaries(x: [f64; 3]) -> [f64; 3] {
    mat_vec(&DISPLAY_MATRIX, x)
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
    let seed = lowbias32(x ^ lowbias32(y.wrapping_add(SEED_ROW_SALT)));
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
    /// 规格 3.0 的输出 c（线性 sRGB，裁剪前）。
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

/// 按规格第 3 节完整算一个像素，保留每一级的中间结果。`linear_rgb` 是工作空间里的线性值。
pub fn trace_pixel(linear_rgb: [f64; 3], x: u32, y: u32) -> PixelTrace {
    let display = to_display_primaries(linear_rgb);
    let encoded = display.map(|value| srgb_encode(clip(value)));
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

/// 编码一个像素，返回 R、G、B 码值（A 恒为 255，不在这里返回）。
pub fn encode_pixel(linear_rgb: [f64; 3], x: u32, y: u32) -> [u8; 3] {
    trace_pixel(linear_rgb, x, y).code
}

/// 编码整幅图。`linear_rgb` 按行优先存放，长度必须是 `width × height`。
pub fn encode_image(width: u32, height: u32, linear_rgb: &[[f64; 3]]) -> Vec<[u8; 3]> {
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
            encode_pixel(rgb, x, y)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        PixelTrace, SRGB_THRESHOLD, clip, display_matrix, dither_noise, encode_image, lowbias32,
        quantize, srgb_encode, to_display_primaries, trace_pixel,
    };

    /// 规格 3.0 的矩阵和规格里的六位数一致；每行加起来是 1（灰还是灰，白还是白）。
    #[test]
    fn display_matrix_matches_spec() {
        let expected = [
            [1.660491, -0.587641, -0.072850],
            [-0.124550, 1.132900, -0.008349],
            [-0.018151, -0.100579, 1.118730],
        ];
        let actual = display_matrix();
        for row in 0..3 {
            for column in 0..3 {
                assert!((actual[row][column] - expected[row][column]).abs() < 5e-7);
            }
            let sum: f64 = actual[row].iter().sum();
            assert!((sum - 1.0).abs() < 1e-12, "第 {row} 行加起来是 {sum}");
        }
        let gray = to_display_primaries([0.18; 3]);
        assert!(gray.iter().all(|v| (v - 0.18).abs() < 1e-12));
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
            let codes = encode_image(width as u32, height as u32, &pixels);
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
        let PixelTrace {
            display,
            encoded,
            noise,
            pre_quantize,
            code,
        } = trace_pixel([0.18, -0.2, 2.0], 7, 11);
        assert_eq!(display, to_display_primaries([0.18, -0.2, 2.0]));
        assert!(display[1] < 0.0 && display[2] > 1.0);
        assert_eq!(encoded[1], 0.0);
        // f64 里 1.055 · 1 − 0.055 = 0.9999999999999999，不是正好 1。
        assert!((encoded[2] - 1.0).abs() < 1e-15);
        // 抖动后 1.0 可能落到 254 或 255（规格 3.4），不会更低。
        assert!(code[2] >= 254);
        for k in 0..3 {
            assert_eq!(pre_quantize[k], 255.0 * encoded[k] + 0.5 + noise[k]);
            assert_eq!(code[k], quantize(pre_quantize[k]));
        }
    }
}
