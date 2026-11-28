//! W0 验证用的合成测试图、金样图输入构造、PNG 编解码及 QA-02 逐像素误差比对工具。
//!
//! 合成输入与参数严格对齐 `spektrum-core::chain::tests`（`film_256x128` 与 `film_151x75`）及
//! `perf03_and_checkpoint2_engine_bench`（45 MP `8192×5464`）。

use std::io::Cursor;

use image::ImageFormat;
use spektrum_core::display_encode::reference::srgb_encode;
use spektrum_core::edit::EditState;
use spektrum_core::film::FilmParams;
use spektrum_core::pipeline::Size;

/// 8 位金样图误差阈值（对齐 `spektrum-core::chain::tests::CHAIN_TOLERANCE`）。
pub const MAX_ABS_DIFF_8BIT: u8 = 1;
pub const MAX_MISMATCH_FRACTION_8BIT: f64 = 1e-3;

/// QA-02 10 位工作空间码值阈值（D-22：全链 ≤ 1.0，输入转换 + 胶片分配 0.11）。
pub const QA02_ALLOCATED_CODES: f64 = 0.11;
pub const QA02_HARD_LIMIT_CODES: f64 = 1.0;

/// 金样图固定输入 `256×128`（与 `spektrum-core::input_transform::tests::golden_codes` 逐位一致）：
/// - 第 0–95 行：灰、红、绿、蓝四条横向渐变（各 24 行），码值 0..=65535；
/// - 第 96–127 行：8 块 32×32 色块（黑、白、中灰、红、绿、蓝、黄、混合色）。
pub fn golden_input_codes() -> (Size, Vec<[u16; 4]>) {
    let size = Size::new(256, 128);
    let patches: [[u16; 3]; 8] = [
        [0, 0, 0],
        [65_535; 3],
        [32_768; 3],
        [65_535, 0, 0],
        [0, 65_535, 0],
        [0, 0, 65_535],
        [65_535, 65_535, 0],
        [12_000, 30_000, 50_000],
    ];
    let mut codes = Vec::with_capacity(size.pixels() as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let s = (f64::from(x) / f64::from(size.width - 1) * 65_535.0).round() as u16;
            let [r, g, b] = match y / 24 {
                0 => [s, s, s],
                1 => [s, 0, 0],
                2 => [0, s, 0],
                3 => [0, 0, s],
                _ => patches[(x / 32) as usize],
            };
            codes.push([r, g, b, u16::MAX]);
        }
    }
    (size, codes)
}

/// 将 `[u16; 4]` 像素转为小端字节流，供 `Rgba16Uint` 纹理上传。
pub fn codes_to_rgba16_le(codes: &[[u16; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(codes.len() * 8);
    for px in codes {
        for &ch in px {
            out.extend_from_slice(&ch.to_le_bytes());
        }
    }
    out
}

/// 生成合成 16 位基准测试图的第 `y_start..y_start + rows` 条带（`Rgba16Uint` 小端字节），
/// 公式与桌面 `perf03_and_checkpoint2_engine_bench` 一致，分条带生成避免在 32 位 WASM 堆上一次性分配 358 MiB。
pub fn fill_synthetic_16bit_strip(buf: &mut [u8], full: Size, y_start: u32, rows: u32) {
    debug_assert_eq!(buf.len(), (full.width as usize) * (rows as usize) * 8);
    for dy in 0..rows {
        let y = y_start + dy;
        let g_base = ((u64::from(y) * 50_000) / u64::from(full.height)) as u16;
        let row_off = (dy as usize) * (full.width as usize) * 8;
        for x in 0..full.width {
            let r = ((u64::from(x) * 55_000) / u64::from(full.width)) as u16;
            let b = 65_535u16.saturating_sub(r / 2);
            let off = row_off + (x as usize) * 8;
            buf[off..off + 2].copy_from_slice(&r.to_le_bytes());
            buf[off + 2..off + 4].copy_from_slice(&g_base.to_le_bytes());
            buf[off + 4..off + 6].copy_from_slice(&b.to_le_bytes());
            buf[off + 6..off + 8].copy_from_slice(&65_535u16.to_le_bytes());
        }
    }
}

/// W0 金样图用例定义（对齐 `spektrum-core::chain::tests::golden_cases`）。
pub struct GoldenCase {
    pub name: &'static str,
    pub size: Size,
    pub params: FilmParams,
    pub state: EditState,
}

pub fn golden_cases() -> [GoldenCase; 2] {
    let params_0 = FilmParams {
        exposure: 1.0,
        ..FilmParams::default()
    };
    let mut state_0 = EditState::default();
    state_0.film.exposure = params_0.exposure;

    let params_1 = FilmParams {
        exposure: -0.5,
        print_exposure: 0.3,
        filters: [0.0, 10.0, -15.0],
        ..FilmParams::default()
    };
    let mut state_1 = EditState::default();
    state_1.film.exposure = params_1.exposure;
    state_1.print.exposure = params_1.print_exposure;
    state_1.print.cyan = params_1.filters[0];
    state_1.print.magenta = params_1.filters[1];
    state_1.print.yellow = params_1.filters[2];

    [
        GoldenCase {
            name: "film_256x128",
            size: Size::new(256, 128),
            params: params_0,
            state: state_0,
        },
        GoldenCase {
            name: "film_151x75",
            size: Size::new(151, 75),
            params: params_1,
            state: state_1,
        },
    ]
}

/// D-22 / QA-02：把工作空间线性值按 sRGB 传递函数编码后乘以 1023。
pub fn qa02_code(linear: f64) -> f64 {
    srgb_encode(linear.clamp(0.0, 1.0)) * 1023.0
}

/// 计算 GPU 线性输出（`Rgba32Float`）与 f64 参考输出按 QA-02 口径的最大 10 位码值误差。
pub fn max_qa02_diff(actual_rgba32f: &[[f32; 4]], expected_rgb: &[[f64; 3]]) -> f64 {
    assert_eq!(actual_rgba32f.len(), expected_rgb.len());
    actual_rgba32f
        .iter()
        .zip(expected_rgb)
        .flat_map(|(a, e)| {
            (0..3).map(move |k| (qa02_code(e[k]) - qa02_code(f64::from(a[k]))).abs())
        })
        .fold(0.0f64, f64::max)
}

/// 8 位 RGB 逐像素对比统计（与 `spektrum-core::testing::golden::Comparison` 同口径）。
#[derive(Clone, Copy, Debug)]
pub struct Rgb8Diff {
    pub max_abs_diff: u8,
    pub mismatched: usize,
    pub total: usize,
}

impl Rgb8Diff {
    pub fn mismatch_fraction(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.mismatched as f64 / self.total as f64
        }
    }

    pub fn within_tolerance(self) -> bool {
        self.max_abs_diff <= MAX_ABS_DIFF_8BIT
            && self.mismatch_fraction() <= MAX_MISMATCH_FRACTION_8BIT
    }
}

/// 比较两幅 8 位 RGB 图像（每像素 3 字节）。
pub fn compare_rgb8(expected: &[u8], actual: &[u8]) -> Rgb8Diff {
    assert_eq!(expected.len(), actual.len());
    let mut max_abs_diff = 0u8;
    let mut mismatched = 0usize;
    for (&e, &a) in expected.iter().zip(actual) {
        let d = e.abs_diff(a);
        if d > 0 {
            mismatched += 1;
            if d > max_abs_diff {
                max_abs_diff = d;
            }
        }
    }
    Rgb8Diff {
        max_abs_diff,
        mismatched,
        total: expected.len(),
    }
}

/// 解码常规 JPEG/PNG 为紧凑 RGBA8（8 位）或 RGBA16（16 位）纹理像素。
pub enum DecodedImage {
    Rgba8 {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
    Rgba16 {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
}

pub fn decode_photo_bytes(bytes: &[u8]) -> Result<DecodedImage, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("图片解码失败：{e}"))?;
    match img {
        image::DynamicImage::ImageRgb16(_) | image::DynamicImage::ImageRgba16(_) => {
            let rgba16 = img.to_rgba16();
            let (width, height) = rgba16.dimensions();
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 8);
            for sample in rgba16.as_raw() {
                out.extend_from_slice(&sample.to_le_bytes());
            }
            Ok(DecodedImage::Rgba16 {
                width,
                height,
                bytes: out,
            })
        }
        other => {
            let rgba8 = other.to_rgba8();
            let (width, height) = rgba8.dimensions();
            Ok(DecodedImage::Rgba8 {
                width,
                height,
                bytes: rgba8.into_raw(),
            })
        }
    }
}

/// 解码金样图 PNG 为紧凑 RGB8（与 `spektrum-core/testdata/golden/*.png` 一致）。
pub fn decode_golden_png(bytes: &[u8]) -> Result<(Size, Vec<u8>), String> {
    let img = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map_err(|e| format!("金样图 PNG 解码失败：{e}"))?;
    let rgb = img.to_rgb8();
    let (width, height) = rgb.dimensions();
    Ok((Size::new(width, height), rgb.into_raw()))
}

/// 把紧凑 RGB8 像素编码为无损 PNG，供验证页导出检查。
pub fn encode_rgb8_png(size: Size, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::RgbImage::from_raw(size.width, size.height, rgb.to_vec())
        .ok_or_else(|| "RGB 像素缓冲长度与尺寸不匹配".to_string())?;
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败：{e}"))?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_input_dimensions_and_corners() {
        let (size, codes) = golden_input_codes();
        assert_eq!(size, Size::new(256, 128));
        assert_eq!(codes.len(), 256 * 128);
        assert_eq!(codes[0], [0, 0, 0, u16::MAX]);
        assert_eq!(codes[255], [u16::MAX, u16::MAX, u16::MAX, u16::MAX]);
        // 第 96 行第 0 列是黑色块，第 32 列是白色块。
        assert_eq!(codes[96 * 256], [0, 0, 0, u16::MAX]);
        assert_eq!(
            codes[96 * 256 + 32],
            [u16::MAX, u16::MAX, u16::MAX, u16::MAX]
        );
    }
}
