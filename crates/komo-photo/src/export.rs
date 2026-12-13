//! 成品导出打包（OUT-01，D-36 第 7 条及补充三、D-42）：
//! - JPEG 8 位（质量可调 50–100，默认 95；支持 sRGB / Display P3）；
//! - TIFF 16 位（无损 Deflate + 水平预测；支持 sRGB / Display P3 / Adobe RGB）；
//! - 嵌入引擎自生成的 ICC.1:2022 Matrix-TRC ICC 配置文件；
//! - 保留原图 EXIF（含 GPS，导出像素已转正故固定 `Orientation = 1`），写入 `Software` 与所用胶片/相纸名。

use std::fmt;
use std::io::{Cursor, Seek, Write};

use ::tiff::encoder::{Compression, DeflateLevel, TiffEncoder, colortype};
use ::tiff::tags::Predictor;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use komo_core::export_encode::{self, ExportBitDepth, ExportSpace};
use komo_core::pipeline::Size;
use serde::{Deserialize, Serialize};

use crate::exif::{self, ExifData};

/// JPEG 导出默认质量（默认 95）。
pub const JPEG_QUALITY: u8 = 95;
/// JPEG 导出质量滑块下限。
pub const JPEG_QUALITY_MIN: u8 = 50;
/// JPEG 导出质量滑块上限。
pub const JPEG_QUALITY_MAX: u8 = 100;

/// 将 JPEG 导出质量限幅到有效范围 `[JPEG_QUALITY_MIN, JPEG_QUALITY_MAX]`。
pub const fn clamp_jpeg_quality(quality: u8) -> u8 {
    if quality < JPEG_QUALITY_MIN {
        JPEG_QUALITY_MIN
    } else if quality > JPEG_QUALITY_MAX {
        JPEG_QUALITY_MAX
    } else {
        quality
    }
}

/// 导出文件格式（OUT-01）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// JPEG 8 位，质量 50–100 可调、默认 95（仅支持 sRGB / Display P3）。
    Jpeg8,
    /// TIFF 16 位无损 Deflate 压缩（支持 sRGB / Display P3 / Adobe RGB）。
    Tiff16,
}

impl ExportFormat {
    pub fn bit_depth(self) -> ExportBitDepth {
        match self {
            Self::Jpeg8 => ExportBitDepth::Bit8,
            Self::Tiff16 => ExportBitDepth::Bit16,
        }
    }

    pub fn supports_space(self, space: ExportSpace) -> bool {
        match self {
            Self::Jpeg8 => matches!(space, ExportSpace::Srgb | ExportSpace::DisplayP3),
            Self::Tiff16 => true,
        }
    }
}

/// 导出编码打包错误。
#[derive(Debug)]
pub enum ExportEncodeError {
    UnsupportedSpace {
        format: ExportFormat,
        space: ExportSpace,
    },
    Encode(String),
}

impl fmt::Display for ExportEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSpace { format, space } => {
                write!(f, "{format:?} 导出不支持 {space:?} 色彩空间")
            }
            Self::Encode(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ExportEncodeError {}

/// 将 GPU 读回的单个 8 位 RGBA 图块（含行对齐填充）解包写入整图 RGB8 缓冲。
pub fn unpack_rgba8_tile_to_rgb8(
    tile_bytes: &[u8],
    padded_row: usize,
    origin: [u32; 2],
    core_size: Size,
    full_width: u32,
    dst: &mut [u8],
) {
    let w = core_size.width as usize;
    let tight_row = w * 4;
    let ox = origin[0] as usize;
    let oy = origin[1] as usize;
    let full_w = full_width as usize;
    for (row_idx, src_row) in tile_bytes.chunks_exact(padded_row).enumerate() {
        let dst_start = ((oy + row_idx) * full_w + ox) * 3;
        let dst_row = &mut dst[dst_start..dst_start + w * 3];
        for (x, px) in src_row[..tight_row].as_chunks::<4>().0.iter().enumerate() {
            dst_row[x * 3] = px[0];
            dst_row[x * 3 + 1] = px[1];
            dst_row[x * 3 + 2] = px[2];
        }
    }
}

/// 将 GPU 读回的单个 16 位 RGBA 图块（含行对齐填充）解包写入整图 RGB16 缓冲。
pub fn unpack_rgba16_tile_to_rgb16(
    tile_bytes: &[u8],
    padded_row: usize,
    origin: [u32; 2],
    core_size: Size,
    full_width: u32,
    dst: &mut [u16],
) {
    let w = core_size.width as usize;
    let tight_row = w * 8;
    let ox = origin[0] as usize;
    let oy = origin[1] as usize;
    let full_w = full_width as usize;
    for (row_idx, src_row) in tile_bytes.chunks_exact(padded_row).enumerate() {
        let dst_start = ((oy + row_idx) * full_w + ox) * 3;
        let dst_row = &mut dst[dst_start..dst_start + w * 3];
        for (x, px) in src_row[..tight_row].as_chunks::<8>().0.iter().enumerate() {
            dst_row[x * 3] = u16::from_le_bytes([px[0], px[1]]);
            dst_row[x * 3 + 1] = u16::from_le_bytes([px[2], px[3]]);
            dst_row[x * 3 + 2] = u16::from_le_bytes([px[4], px[5]]);
        }
    }
}

/// 将 RGB8 像素编码为 JPEG 8 位（质量按 `50..=100` 限幅，默认 95）并嵌入自生成 ICC 与合并 EXIF，写入任意 `Write`。
#[allow(clippy::too_many_arguments)]
pub fn encode_jpeg_to_writer<W: Write>(
    mut writer: W,
    size: Size,
    rgb8: &[u8],
    space: ExportSpace,
    quality: u8,
    exif: &ExifData,
    app_version: &str,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<(), ExportEncodeError> {
    if !ExportFormat::Jpeg8.supports_space(space) {
        return Err(ExportEncodeError::UnsupportedSpace {
            format: ExportFormat::Jpeg8,
            space,
        });
    }
    let quality = clamp_jpeg_quality(quality);
    let icc = export_encode::icc_profile(space);
    let (software, description) = exif::format_export_tags(app_version, film_name, paper_name);
    let exif_block = exif::build_exif_tiff_block(exif, &software, &description);

    let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality);
    encoder
        .set_icc_profile(icc)
        .map_err(|e| ExportEncodeError::Encode(format!("设置 JPEG ICC 配置失败：{e}")))?;
    encoder
        .set_exif_metadata(exif_block)
        .map_err(|e| ExportEncodeError::Encode(format!("设置 JPEG EXIF 元数据失败：{e}")))?;
    encoder
        .write_image(rgb8, size.width, size.height, ExtendedColorType::Rgb8)
        .map_err(|e| ExportEncodeError::Encode(format!("编码 JPEG 失败：{e}")))?;
    writer
        .flush()
        .map_err(|e| ExportEncodeError::Encode(format!("刷新 JPEG 输出失败：{e}")))
}

/// 将 RGB8 像素编码为内存 JPEG 字节（供 Web 端导出）。
#[allow(clippy::too_many_arguments)]
pub fn encode_jpeg_bytes(
    size: Size,
    rgb8: &[u8],
    space: ExportSpace,
    quality: u8,
    exif: &ExifData,
    app_version: &str,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<Vec<u8>, ExportEncodeError> {
    let mut out = Vec::new();
    encode_jpeg_to_writer(
        &mut out,
        size,
        rgb8,
        space,
        quality,
        exif,
        app_version,
        film_name,
        paper_name,
    )?;
    Ok(out)
}

/// 将 RGB16 像素编码为 TIFF 16 位（无损 Deflate Fast 档 + 水平预测）并嵌入自生成 ICC 与合并 EXIF，写入任意 `Write + Seek`。
#[allow(clippy::too_many_arguments)]
pub fn encode_tiff16_to_writer<W: Write + Seek>(
    mut writer: W,
    size: Size,
    rgb16: &[u16],
    space: ExportSpace,
    exif: &ExifData,
    app_version: &str,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<(), ExportEncodeError> {
    let icc = export_encode::icc_profile(space);
    let (software, description) = exif::format_export_tags(app_version, film_name, paper_name);

    let mut tiff = TiffEncoder::new(&mut writer)
        .map_err(|e| ExportEncodeError::Encode(format!("创建 TIFF 编码器失败：{e}")))?
        // Fast 档（zlib 1 级）：带颗粒的 16 位成品低位基本是噪声，Balanced 档压不动还慢 7–12 倍
        // （45 MP 6.6–16 s 对 1.0–1.4 s）；代价是颗粒关掉、画面很干净时体积最多大约 28%
        // （D-36 补充二，2026-12-03 引擎性能审计第 4 条）。
        .with_compression(Compression::Deflate(DeflateLevel::Fast))
        .with_predictor(Predictor::Horizontal);
    let (exif_off, gps_off) = exif::write_tiff_sub_ifds(&mut tiff, exif)
        .map_err(|e| ExportEncodeError::Encode(format!("写 TIFF EXIF 子目录失败：{e}")))?;
    let mut image = tiff
        .new_image::<colortype::RGB16>(size.width, size.height)
        .map_err(|e| ExportEncodeError::Encode(format!("创建 TIFF 主图目录失败：{e}")))?;
    exif::write_tiff_main_tags(
        image.encoder(),
        exif,
        &software,
        &description,
        &icc,
        exif_off,
        gps_off,
    )
    .map_err(|e| ExportEncodeError::Encode(format!("写 TIFF 元数据标签失败：{e}")))?;
    image
        .write_data(rgb16)
        .map_err(|e| ExportEncodeError::Encode(format!("写 16 位 TIFF 像素失败：{e}")))?;
    writer
        .flush()
        .map_err(|e| ExportEncodeError::Encode(format!("刷新 TIFF 输出失败：{e}")))
}

/// 将 RGB16 像素编码为内存 16 位无损 TIFF 字节（供 Web 端导出）。
pub fn encode_tiff16_bytes(
    size: Size,
    rgb16: &[u16],
    space: ExportSpace,
    exif: &ExifData,
    app_version: &str,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<Vec<u8>, ExportEncodeError> {
    // 按未压缩的像素字节数（宽 × 高 × 6）预留，免得输出缓冲倍增扩容时最后一次拷一百多 MB、
    // 抬高 WASM 内存的高水位（WASM 内存只涨不缩）。压缩后一般更小，带颗粒时接近这个数；
    // 另留 1/256 加 1 MiB 余量，盖住压不动时 Deflate 存储块的开销和 ICC、EXIF 等元数据。
    let pixel_bytes = size.width as usize * size.height as usize * 6;
    let capacity = pixel_bytes + pixel_bytes / 256 + (1 << 20);
    let mut cursor = Cursor::new(Vec::with_capacity(capacity));
    encode_tiff16_to_writer(
        &mut cursor,
        size,
        rgb16,
        space,
        exif,
        app_version,
        film_name,
        paper_name,
    )?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use komo_core::export_encode::ExportSpace;
    use komo_core::input_transform::SourceColorSpace;
    use komo_core::pipeline::Size;

    use super::{
        ExportFormat, JPEG_QUALITY, JPEG_QUALITY_MAX, JPEG_QUALITY_MIN, clamp_jpeg_quality,
        encode_jpeg_bytes, encode_tiff16_bytes,
    };
    use crate::exif::{ExifData, ExifGps};
    use crate::{ColorSource, PixelFormat, decode_bytes};

    fn sample_exif() -> ExifData {
        ExifData {
            make: Some("Canon".into()),
            model: Some("EOS 5D Mark III".into()),
            artist: Some("Tester".into()),
            date_time_original: Some("2026:11:24 12:34:56".into()),
            exposure_time: Some((1, 500)),
            f_number: Some((20, 10)),
            iso_speed_ratings: Some(200),
            focal_length: Some((35, 1)),
            gps: Some(ExifGps {
                version_id: Some([2, 3, 0, 0]),
                latitude_ref: Some("N".into()),
                latitude: Some([(31, 1), (13, 1), (4900, 100)]),
                longitude_ref: Some("E".into()),
                longitude: Some([(121, 1), (28, 1), (2500, 100)]),
                ..ExifGps::default()
            }),
            ..ExifData::default()
        }
    }

    #[test]
    fn jpeg_bytes_round_trip_icc_and_exif() {
        let size = Size::new(32, 24);
        let rgb8: Vec<u8> = (0..(size.width * size.height * 3) as usize)
            .map(|i| ((i * 7) % 256) as u8)
            .collect();
        let exif = sample_exif();
        let bytes = encode_jpeg_bytes(
            size,
            &rgb8,
            ExportSpace::DisplayP3,
            JPEG_QUALITY,
            &exif,
            "0.1.0",
            "Kodak Portra 400",
            Some("Kodak Portra Endura"),
        )
        .unwrap();

        let opened = decode_bytes(&bytes, 16_384).unwrap();
        assert_eq!(opened.size, size);
        assert_eq!(opened.pixel_format, PixelFormat::Rgba8);
        assert!(opened.is_8bit);
        assert_eq!(opened.color_source, ColorSource::Embedded);
        assert_eq!(
            opened.color_space,
            SourceColorSpace::from_icc(&komo_core::export_encode::icc_profile(
                ExportSpace::DisplayP3
            ))
            .unwrap()
        );
        assert_eq!(opened.exif.make, exif.make);
        assert_eq!(opened.exif.model, exif.model);
        assert_eq!(opened.exif.iso_speed_ratings, exif.iso_speed_ratings);
        assert_eq!(opened.exif.gps, exif.gps);
    }

    #[test]
    fn tiff16_bytes_round_trip_losslessly_with_icc_and_exif() {
        let size = Size::new(24, 16);
        let rgb16: Vec<u16> = (0..(size.width * size.height * 3) as usize)
            .map(|i| ((i * 257) % 65_536) as u16)
            .collect();
        let exif = sample_exif();
        let bytes = encode_tiff16_bytes(
            size,
            &rgb16,
            ExportSpace::AdobeRgb,
            &exif,
            "0.1.0",
            "Kodak VISION3 250D",
            Some("Kodak VISION 2383"),
        )
        .unwrap();

        let opened = decode_bytes(&bytes, 16_384).unwrap();
        let mut dec = ::tiff::decoder::Decoder::new(Cursor::new(&bytes)).unwrap();
        let sw = dec
            .get_tag_ascii_string(::tiff::tags::Tag::Software)
            .unwrap();
        let desc = dec
            .get_tag_ascii_string(::tiff::tags::Tag::ImageDescription)
            .unwrap();

        assert_eq!(opened.size, size);
        assert_eq!(opened.pixel_format, PixelFormat::Rgba16);
        assert!(!opened.is_8bit);
        assert_eq!(opened.color_source, ColorSource::Embedded);
        assert_eq!(
            opened.color_space,
            SourceColorSpace::from_icc(&komo_core::export_encode::icc_profile(
                ExportSpace::AdobeRgb
            ))
            .unwrap()
        );
        assert_eq!(opened.exif.make, exif.make);
        assert_eq!(opened.exif.gps, exif.gps);
        assert_eq!(sw, "Komo 0.1.0");
        assert_eq!(desc, "Film: Kodak VISION3 250D | Print: Kodak VISION 2383");

        for (px_idx, chunk) in opened.pixels.as_chunks::<8>().0.iter().enumerate() {
            for ch in 0..3 {
                let got = u16::from_ne_bytes([chunk[ch * 2], chunk[ch * 2 + 1]]);
                assert_eq!(got, rgb16[px_idx * 3 + ch]);
            }
        }
    }

    #[test]
    fn jpeg_rejects_adobe_rgb() {
        assert!(!ExportFormat::Jpeg8.supports_space(ExportSpace::AdobeRgb));
        assert!(ExportFormat::Tiff16.supports_space(ExportSpace::AdobeRgb));
    }

    #[test]
    fn jpeg_quality_scales_output_size_and_clamps() {
        assert_eq!(clamp_jpeg_quality(0), JPEG_QUALITY_MIN);
        assert_eq!(clamp_jpeg_quality(75), 75);
        assert_eq!(clamp_jpeg_quality(120), JPEG_QUALITY_MAX);

        let size = Size::new(64, 64);
        let rgb8: Vec<u8> = (0..(size.width * size.height * 3) as usize)
            .map(|i| ((i.wrapping_mul(73) ^ (i >> 3)) & 0xFF) as u8)
            .collect();
        let exif = ExifData::default();
        let q60 = encode_jpeg_bytes(
            size,
            &rgb8,
            ExportSpace::Srgb,
            60,
            &exif,
            "0.1.0",
            "Kodak Portra 400",
            None,
        )
        .unwrap();
        let q95 = encode_jpeg_bytes(
            size,
            &rgb8,
            ExportSpace::Srgb,
            JPEG_QUALITY,
            &exif,
            "0.1.0",
            "Kodak Portra 400",
            None,
        )
        .unwrap();
        let q100 = encode_jpeg_bytes(
            size,
            &rgb8,
            ExportSpace::Srgb,
            100,
            &exif,
            "0.1.0",
            "Kodak Portra 400",
            None,
        )
        .unwrap();
        assert!(
            q60.len() < q95.len(),
            "q60 ({}) < q95 ({})",
            q60.len(),
            q95.len()
        );
        assert!(
            q95.len() < q100.len(),
            "q95 ({}) < q100 ({})",
            q95.len(),
            q100.len()
        );
    }
}
