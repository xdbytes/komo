//! 导出编码的 f64 CPU 参考实现（规格 `docs/specs/export-encode.md`）。

use std::sync::LazyLock;

use crate::display_encode::reference::{
    DISPLAY_P3_PRIMARIES, clip, dither_noise, dither_noise_for_frame, gamut_compress,
    pre_quantize as pre_quantize_8, quantize as quantize_8, srgb_encode,
};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// Adobe RGB (1998) 原色 (x, y)（Adobe RGB 1998 Color Image Encoding §4.3.1.1）。
pub const ADOBE_RGB_PRIMARIES: [[f64; 2]; 3] = [[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]];

/// Adobe RGB (1998) 伽马指数 γ = 563 / 256 = 2.19921875（编码指数为 1/γ = 256 / 563）。
pub const ADOBE_RGB_GAMMA: f64 = 563.0 / 256.0;

/// 10 位码值最大值（视频 10-bit 输出，v2）。
pub const CODE_MAX_10: f64 = 1023.0;
/// 16 位码值最大值。
pub const CODE_MAX_16: f64 = 65_535.0;

/// 导出目标色彩空间（OUT-01）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportSpace {
    /// sRGB（BT.709 原色、D65、IEC 61966-2-1 传递函数）。
    Srgb,
    /// Display P3（P3 原色、D65、IEC 61966-2-1 传递函数）。
    DisplayP3,
    /// Adobe RGB (1998)（Adobe 原色、D65、γ = 563/256）。
    AdobeRgb,
}

impl ExportSpace {
    pub const ALL: [Self; 3] = [Self::Srgb, Self::DisplayP3, Self::AdobeRgb];

    /// 原色 (x, y)，依次是 R、G、B。
    pub fn primaries(self) -> [[f64; 2]; 3] {
        match self {
            Self::Srgb => SRGB_PRIMARIES,
            Self::DisplayP3 => DISPLAY_P3_PRIMARIES,
            Self::AdobeRgb => ADOBE_RGB_PRIMARIES,
        }
    }

    /// 配置文件描述名（写入生成的 ICC `desc` 标签）。
    pub fn profile_name(self) -> &'static str {
        match self {
            Self::Srgb => "Komo sRGB",
            Self::DisplayP3 => "Komo Display P3",
            Self::AdobeRgb => "Komo Adobe RGB (1998)",
        }
    }
}

/// 导出编码位深（OUT-01 / 视频 v2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportBitDepth {
    /// 8 位无符号整数（`rgba8unorm`，带 TPDF 抖动，供 JPEG 导出）。
    Bit8,
    /// 10 位无符号整数（`rgba16uint` 存 `0..=1023`，带 10 位 TPDF 抖动，供 10-bit 视频编码导出）。
    Bit10,
    /// 16 位无符号整数（`rgba16uint`，无抖动就近取整，供 TIFF 16 位导出）。
    Bit16,
}

/// 规格 3.0：工作空间（线性 Rec.2020，D65）→ 导出原色线性 RGB（D65）的 3×3 矩阵。
pub fn export_matrix(space: ExportSpace) -> Mat3 {
    mat_mul(
        &mat_inv(&rgb_to_xyz(space.primaries(), D65)),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    )
}

/// 规格 3.0.1：导出色彩空间的归一化亮度权重（之和为 1）。
pub fn export_luma(space: ExportSpace) -> [f64; 3] {
    let row = rgb_to_xyz(space.primaries(), D65)[1];
    let sum = row[0] + row[1] + row[2];
    [row[0] / sum, row[1] / sum, row[2] / sum]
}

static SRGB_MATRIX: LazyLock<Mat3> = LazyLock::new(|| export_matrix(ExportSpace::Srgb));
static P3_MATRIX: LazyLock<Mat3> = LazyLock::new(|| export_matrix(ExportSpace::DisplayP3));
static ADOBE_MATRIX: LazyLock<Mat3> = LazyLock::new(|| export_matrix(ExportSpace::AdobeRgb));

static SRGB_LUMA: LazyLock<[f64; 3]> = LazyLock::new(|| export_luma(ExportSpace::Srgb));
static P3_LUMA: LazyLock<[f64; 3]> = LazyLock::new(|| export_luma(ExportSpace::DisplayP3));
static ADOBE_LUMA: LazyLock<[f64; 3]> = LazyLock::new(|| export_luma(ExportSpace::AdobeRgb));

/// 规格 3.0：工作空间线性 RGB → 导出原色线性 RGB。
pub fn to_export_primaries(space: ExportSpace, x: [f64; 3]) -> [f64; 3] {
    let matrix = match space {
        ExportSpace::Srgb => &*SRGB_MATRIX,
        ExportSpace::DisplayP3 => &*P3_MATRIX,
        ExportSpace::AdobeRgb => &*ADOBE_MATRIX,
    };
    mat_vec(matrix, x)
}

fn cached_luma(space: ExportSpace) -> [f64; 3] {
    match space {
        ExportSpace::Srgb => *SRGB_LUMA,
        ExportSpace::DisplayP3 => *P3_LUMA,
        ExportSpace::AdobeRgb => *ADOBE_LUMA,
    }
}

/// 规格 3.2：Adobe RGB (1998) 传递函数编码 `V = c^(256/563)`，c ∈ [0, 1]。
pub fn adobe_rgb_encode(c: f64) -> f64 {
    if c <= 0.0 {
        0.0
    } else {
        c.powf(1.0 / ADOBE_RGB_GAMMA)
    }
}

/// 规格 3.2：按目标导出空间做传递函数编码，输入为裁剪后线性值 c ∈ [0, 1]。
pub fn transfer_encode(space: ExportSpace, c: f64) -> f64 {
    match space {
        ExportSpace::Srgb | ExportSpace::DisplayP3 => srgb_encode(c),
        ExportSpace::AdobeRgb => adobe_rgb_encode(c),
    }
}

/// 规格 3.3（10 位视频导出，v2）：量化前的值 t = 1023·V + 0.5 + n（TPDF 抖动消除暗部 10-bit 断层）。
pub fn pre_quantize_10(encoded: f64, noise: f64) -> f64 {
    CODE_MAX_10 * encoded + 0.5 + noise
}

/// 规格 3.3（10 位视频导出，v2）：码值 q = clamp(⌊t⌋, 0, 1023)。
pub fn quantize_10(t: f64) -> u16 {
    t.floor().clamp(0.0, CODE_MAX_10) as u16
}

/// 规格 3.3（16 位）：量化前的值 t = 65535·V + 0.5。
pub fn pre_quantize_16(encoded: f64) -> f64 {
    CODE_MAX_16 * encoded + 0.5
}

/// 规格 3.3（16 位）：码值 q = clamp(⌊t⌋, 0, 65535)。
pub fn quantize_16(t: f64) -> u16 {
    t.floor().clamp(0.0, CODE_MAX_16) as u16
}

/// 单像素 8 位导出中间结果（逐级对比测试用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace8 {
    pub linear: [f64; 3],
    pub encoded: [f64; 3],
    pub noise: [f64; 3],
    pub pre_quantize: [f64; 3],
    pub code: [u8; 3],
}

/// 单像素 10 位视频导出中间结果（逐级对比测试用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace10 {
    pub linear: [f64; 3],
    pub encoded: [f64; 3],
    pub noise: [f64; 3],
    pub pre_quantize: [f64; 3],
    pub code: [u16; 3],
}

/// 单像素 16 位导出中间结果（逐级对比测试用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace16 {
    pub linear: [f64; 3],
    pub encoded: [f64; 3],
    pub pre_quantize: [f64; 3],
    pub code: [u16; 3],
}

/// 按规格第 3 节算单个像素的 8 位导出结果（含 TPDF 抖动）。
pub fn trace_pixel_8(space: ExportSpace, linear_rgb: [f64; 3], x: u32, y: u32) -> Trace8 {
    let linear = to_export_primaries(space, linear_rgb);
    let compressed = gamut_compress(linear, cached_luma(space));
    let encoded = compressed.map(|v| transfer_encode(space, clip(v)));
    let noise = dither_noise(x, y);
    let pre_quantize = [0, 1, 2].map(|k| pre_quantize_8(encoded[k], noise[k]));
    let code = pre_quantize.map(quantize_8);
    Trace8 {
        linear,
        encoded,
        noise,
        pre_quantize,
        code,
    }
}

/// 按规格第 3 节算单个像素的 10 位视频导出结果（含带 `frame_seed` 的 TPDF 抖动）。
pub fn trace_pixel_10(
    space: ExportSpace,
    linear_rgb: [f64; 3],
    x: u32,
    y: u32,
    frame_seed: u32,
) -> Trace10 {
    let linear = to_export_primaries(space, linear_rgb);
    let compressed = gamut_compress(linear, cached_luma(space));
    let encoded = compressed.map(|v| transfer_encode(space, clip(v)));
    let noise = dither_noise_for_frame(x, y, frame_seed);
    let pre_quantize = [0, 1, 2].map(|k| pre_quantize_10(encoded[k], noise[k]));
    let code = pre_quantize.map(quantize_10);
    Trace10 {
        linear,
        encoded,
        noise,
        pre_quantize,
        code,
    }
}

/// 按规格第 3 节算单个像素的 16 位导出结果（无抖动就近取整）。
pub fn trace_pixel_16(space: ExportSpace, linear_rgb: [f64; 3]) -> Trace16 {
    let linear = to_export_primaries(space, linear_rgb);
    let compressed = gamut_compress(linear, cached_luma(space));
    let encoded = compressed.map(|v| transfer_encode(space, clip(v)));
    let pre_quantize = encoded.map(pre_quantize_16);
    let code = pre_quantize.map(quantize_16);
    Trace16 {
        linear,
        encoded,
        pre_quantize,
        code,
    }
}

/// 编码整幅 8 位图。
pub fn encode_image_8(
    space: ExportSpace,
    width: u32,
    height: u32,
    linear_rgb: &[[f64; 3]],
) -> Vec<[u8; 3]> {
    assert_eq!(linear_rgb.len(), width as usize * height as usize);
    linear_rgb
        .iter()
        .enumerate()
        .map(|(i, &rgb)| {
            let x = (i % width as usize) as u32;
            let y = (i / width as usize) as u32;
            trace_pixel_8(space, rgb, x, y).code
        })
        .collect()
}

/// 编码整幅 10 位视频帧（输出码值 `0..=1023`）。
pub fn encode_image_10(
    space: ExportSpace,
    width: u32,
    height: u32,
    linear_rgb: &[[f64; 3]],
    frame_seed: u32,
) -> Vec<[u16; 3]> {
    assert_eq!(linear_rgb.len(), width as usize * height as usize);
    linear_rgb
        .iter()
        .enumerate()
        .map(|(i, &rgb)| {
            let x = (i % width as usize) as u32;
            let y = (i / width as usize) as u32;
            trace_pixel_10(space, rgb, x, y, frame_seed).code
        })
        .collect()
}

/// 编码整幅 16 位图。
pub fn encode_image_16(
    space: ExportSpace,
    width: u32,
    height: u32,
    linear_rgb: &[[f64; 3]],
) -> Vec<[u16; 3]> {
    assert_eq!(linear_rgb.len(), width as usize * height as usize);
    linear_rgb
        .iter()
        .map(|&rgb| trace_pixel_16(space, rgb).code)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_matrices_preserve_gray() {
        for space in ExportSpace::ALL {
            let m = export_matrix(space);
            for row in m {
                let sum: f64 = row.iter().sum();
                assert!((sum - 1.0).abs() < 1e-12, "{space:?} 行和 {sum}");
            }
            let luma = export_luma(space);
            assert!((luma.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            assert!(luma.iter().all(|&w| w > 0.0));
        }
    }

    #[test]
    fn adobe_rgb_transfer_matches_gamma() {
        assert_eq!(adobe_rgb_encode(0.0), 0.0);
        assert!((adobe_rgb_encode(1.0) - 1.0).abs() < 1e-15);
        // 往返：V^(563/256) 回到原线性值。
        for i in 1..100 {
            let c = f64::from(i) / 100.0;
            let v = adobe_rgb_encode(c);
            let back = v.powf(ADOBE_RGB_GAMMA);
            assert!((back - c).abs() < 1e-14);
        }
    }

    #[test]
    fn srgb_and_p3_8bit_match_display_encode() {
        use crate::display_encode::reference::{DisplaySpace, trace_pixel};
        for (exp, disp) in [
            (ExportSpace::Srgb, DisplaySpace::Srgb),
            (ExportSpace::DisplayP3, DisplaySpace::DisplayP3),
        ] {
            for &(rgb, x, y) in &[
                ([0.18, 0.18, 0.18], 3, 5),
                ([0.8, 0.2, 0.05], 17, 42),
                ([0.9, 0.0, 0.0], 11, 29),
            ] {
                assert_eq!(
                    trace_pixel_8(exp, rgb, x, y).code,
                    trace_pixel(disp, rgb, x, y).code
                );
            }
        }
    }
}
