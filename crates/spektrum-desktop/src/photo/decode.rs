//! 解码 16 位/8 位 RGB TIFF、JPEG 与 PNG（IN-02、IN-03）。
//!
//! 外壳只解码：取出 R、G、B 码值、嵌入的 ICC 字节、方向与原图 EXIF，不做颜色运算。

use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek};
use std::path::Path;

use ::tiff::decoder::{Decoder, DecodingResult, Limits};
use ::tiff::tags::Tag;
use ::tiff::{TiffError, TiffFormatError};
use image::ImageDecoder;
use image::codecs::jpeg::JpegDecoder;
use spektrum_core::pipeline::Size;

use super::exif::{self, ExifData};
use super::{
    BYTES_PER_PIXEL, BYTES_PER_PIXEL_8, ColorModel, ImportError, PixelFormat, SampleKind,
    Unsupported,
};

/// 读标签时单个值最多多大。tiff 库默认 1 MiB；带查找表的 ICC 配置可能更大，放宽到 64 MiB。
const IFD_VALUE_LIMIT: usize = 64 << 20;

/// 解码的结果，还没解析 ICC。
pub(super) struct Decoded {
    /// 按方向标签转正以后的尺寸。
    pub size: Size,
    /// 像素字节（格式由 `pixel_format` 指定）。
    pub pixels: Vec<u8>,
    pub pixel_format: PixelFormat,
    /// 嵌入的 ICC 配置，原样的字节。
    pub icc: Option<Vec<u8>>,
    /// 原图提取的 EXIF 元数据。
    pub exif: ExifData,
}

// ---------------------------------------------------------------------------
// TIFF（16 位与 8 位无符号整数 RGB）
// ---------------------------------------------------------------------------

pub(super) fn decode_tiff(path: &Path, max_dimension: u32) -> Result<Decoded, ImportError> {
    let raw_bytes = std::fs::read(path)?;
    let (exif, _) = exif::parse_exif_tiff(&raw_bytes);
    let mut decoded = decode_from(Cursor::new(raw_bytes), max_dimension)?;
    decoded.exif = exif;
    Ok(decoded)
}

/// 只读第一幅图（多页 TIFF 的其余页不看）。支持 16 位与 8 位无符号整数 RGB。
pub(super) fn decode_from<R: Read + Seek>(
    reader: R,
    max_dimension: u32,
) -> Result<Decoded, ImportError> {
    let mut decoder = Decoder::new(reader).map_err(from_tiff)?;

    let (width, height) = decoder.dimensions().map_err(from_tiff)?;
    let stored = Size::new(width, height);
    if width == 0 || height == 0 {
        return Err(ImportError::Malformed(format!("尺寸是 {width}×{height}")));
    }
    if width > max_dimension || height > max_dimension {
        return Err(ImportError::TooLarge {
            size: stored,
            max: max_dimension,
        });
    }

    let bits = check_pixel_format(&mut decoder)?;
    let samples = usize::from(tag_or(&mut decoder, Tag::SamplesPerPixel, 1)?);
    if samples < 3 {
        return Err(ImportError::Malformed(format!(
            "RGB 图片只有 {samples} 个通道"
        )));
    }
    let planar = tag_or(&mut decoder, Tag::PlanarConfiguration, 1)? == 2;
    let orientation = tag_or(&mut decoder, Tag::Orientation, 1)?;

    let bytes_per_sample = if bits == 16 { 2 } else { 1 };
    let total_samples = width as usize * height as usize * samples;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = limits
        .decoding_buffer_size
        .max(total_samples * bytes_per_sample);
    limits.ifd_value_size = IFD_VALUE_LIMIT;
    let mut decoder = decoder.with_limits(limits);

    let icc = decoder
        .find_tag(Tag::IccProfile)
        .and_then(|value| value.map(|value| value.into_u8_vec()).transpose())
        .map_err(from_tiff)?;

    if bits == 16 {
        let mut result = DecodingResult::U16(Vec::new());
        decoder
            .read_image_to_buffer(&mut result)
            .map_err(from_tiff)?;
        let DecodingResult::U16(data) = result else {
            return Err(ImportError::Malformed("解码出来的不是 16 位整数".into()));
        };
        if data.len() < total_samples {
            return Err(ImportError::Malformed(format!(
                "像素数据不完整：应有 {total_samples} 个采样，只读出 {}",
                data.len()
            )));
        }
        let (size, pixels) = assemble_u16(&data, stored, samples, planar, orientation);
        Ok(Decoded {
            size,
            pixels,
            pixel_format: PixelFormat::Rgba16,
            icc,
            exif: ExifData::default(),
        })
    } else {
        let mut result = DecodingResult::U8(Vec::new());
        decoder
            .read_image_to_buffer(&mut result)
            .map_err(from_tiff)?;
        let DecodingResult::U8(data) = result else {
            return Err(ImportError::Malformed("解码出来的不是 8 位整数".into()));
        };
        if data.len() < total_samples {
            return Err(ImportError::Malformed(format!(
                "像素数据不完整：应有 {total_samples} 个采样，只读出 {}",
                data.len()
            )));
        }
        let (size, pixels) = assemble_u8(&data, stored, samples, planar, orientation);
        Ok(Decoded {
            size,
            pixels,
            pixel_format: PixelFormat::Rgba8,
            icc,
            exif: ExifData::default(),
        })
    }
}

/// 收 16 位或 8 位无符号整数的 RGB（IN-02、IN-03）。返回位深（8 或 16）。
fn check_pixel_format<R: Read + Seek>(decoder: &mut Decoder<R>) -> Result<u16, ImportError> {
    let photometric = decoder
        .find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
        .map_err(from_tiff)?
        .ok_or_else(|| ImportError::Malformed("缺少 PhotometricInterpretation 标签".into()))?;
    let model = match photometric {
        2 => None,
        0 | 1 => Some(ColorModel::Gray),
        3 => Some(ColorModel::Palette),
        5 => Some(ColorModel::Cmyk),
        6 => Some(ColorModel::YCbCr),
        8..=10 => Some(ColorModel::Lab),
        _ => Some(ColorModel::Multiband),
    };
    if let Some(model) = model {
        return Err(ImportError::Unsupported(Unsupported::ColorModel(model)));
    }

    let bits = decoder
        .find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)
        .map_err(from_tiff)?
        .unwrap_or_else(|| vec![1]);
    let first_bits = *bits.first().unwrap_or(&1);
    if !matches!(first_bits, 8 | 16) || bits.iter().any(|&b| b != first_bits) {
        let bad = bits
            .iter()
            .copied()
            .find(|&b| !matches!(b, 8 | 16))
            .unwrap_or(first_bits);
        return Err(ImportError::Unsupported(Unsupported::BitDepth(
            u8::try_from(bad).unwrap_or(u8::MAX),
        )));
    }

    let formats = decoder
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .map_err(from_tiff)?
        .unwrap_or_else(|| vec![1]);
    if let Some(&other) = formats.iter().find(|&&format| format != 1) {
        let kind = match other {
            2 => SampleKind::SignedInteger,
            3 => SampleKind::Float,
            code => SampleKind::Unknown(code),
        };
        return Err(ImportError::Unsupported(Unsupported::SampleFormat(kind)));
    }
    Ok(first_bits)
}

fn tag_or<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    tag: Tag,
    default: u16,
) -> Result<u16, ImportError> {
    Ok(decoder
        .find_tag_unsigned::<u16>(tag)
        .map_err(from_tiff)?
        .unwrap_or(default))
}

// ---------------------------------------------------------------------------
// JPEG（8 位，zune-jpeg，含 ICC 与 EXIF / 方向）
// ---------------------------------------------------------------------------

pub(super) fn decode_jpeg(path: &Path, max_dimension: u32) -> Result<Decoded, ImportError> {
    decode_jpeg_from(BufReader::new(File::open(path)?), max_dimension)
}

pub(super) fn decode_jpeg_from<R: io::BufRead + Seek>(
    reader: R,
    max_dimension: u32,
) -> Result<Decoded, ImportError> {
    let mut decoder =
        JpegDecoder::new(reader).map_err(|e| ImportError::Malformed(e.to_string()))?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(ImportError::Malformed(format!("尺寸是 {width}×{height}")));
    }
    let stored = Size::new(width, height);
    if width > max_dimension || height > max_dimension {
        return Err(ImportError::TooLarge {
            size: stored,
            max: max_dimension,
        });
    }
    let color_type = decoder.color_type();
    let samples = match color_type {
        image::ColorType::Rgb8 => 3,
        image::ColorType::Rgba8 => 4,
        image::ColorType::L8 => 1,
        _ => {
            return Err(ImportError::Unsupported(Unsupported::ColorModel(
                ColorModel::Cmyk,
            )));
        }
    };

    let icc = decoder
        .icc_profile()
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    let exif_bytes = decoder
        .exif_metadata()
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    let (exif, orientation) = exif_bytes
        .as_deref()
        .map(exif::parse_exif_tiff)
        .unwrap_or_else(|| (ExifData::default(), 1));

    let total_bytes = decoder.total_bytes() as usize;
    let mut raw = vec![0u8; total_bytes];
    decoder
        .read_image(&mut raw)
        .map_err(|e| ImportError::Malformed(e.to_string()))?;

    let (size, pixels) = if samples == 1 {
        assemble_gray_u8(&raw, stored, orientation)
    } else {
        assemble_u8(&raw, stored, samples, false, orientation)
    };
    Ok(Decoded {
        size,
        pixels,
        pixel_format: PixelFormat::Rgba8,
        icc,
        exif,
    })
}

// ---------------------------------------------------------------------------
// PNG（8 位与 16 位 RGB/RGBA/调色板/灰度，含 iCCP 与 eXIf）
// ---------------------------------------------------------------------------

pub(super) fn decode_png(path: &Path, max_dimension: u32) -> Result<Decoded, ImportError> {
    decode_png_from(BufReader::new(File::open(path)?), max_dimension)
}

pub(super) fn decode_png_from<R: io::BufRead + Seek>(
    reader: R,
    max_dimension: u32,
) -> Result<Decoded, ImportError> {
    let mut decoder = png::Decoder::new(reader);
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.set_limits(png::Limits { bytes: 512 << 20 });

    let mut png_reader = decoder
        .read_info()
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    let header_width = png_reader.info().width;
    let header_height = png_reader.info().height;
    if header_width == 0 || header_height == 0 {
        return Err(ImportError::Malformed(format!(
            "尺寸是 {header_width}×{header_height}"
        )));
    }
    let stored = Size::new(header_width, header_height);
    if header_width > max_dimension || header_height > max_dimension {
        return Err(ImportError::TooLarge {
            size: stored,
            max: max_dimension,
        });
    }

    let icc = png_reader.info().icc_profile.as_ref().map(|b| b.to_vec());
    let (exif, orientation) = png_reader
        .info()
        .exif_metadata
        .as_ref()
        .map(|b| exif::parse_exif_tiff(b))
        .unwrap_or_else(|| (ExifData::default(), 1));

    let buf_size = png_reader
        .output_buffer_size()
        .ok_or_else(|| ImportError::Malformed("PNG 解码缓冲溢出".into()))?;
    let mut buf = vec![0u8; buf_size];
    let info = png_reader
        .next_frame(&mut buf)
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    let data = &buf[..info.buffer_size()];

    match info.bit_depth {
        png::BitDepth::Eight => {
            let (size, pixels) = match info.color_type {
                png::ColorType::Rgb => assemble_u8(data, stored, 3, false, orientation),
                png::ColorType::Rgba => assemble_u8(data, stored, 4, false, orientation),
                png::ColorType::Grayscale => assemble_gray_u8(data, stored, orientation),
                png::ColorType::GrayscaleAlpha => {
                    let gray: Vec<u8> = data.as_chunks::<2>().0.iter().map(|c| c[0]).collect();
                    assemble_gray_u8(&gray, stored, orientation)
                }
                png::ColorType::Indexed => {
                    return Err(ImportError::Unsupported(Unsupported::ColorModel(
                        ColorModel::Palette,
                    )));
                }
            };
            Ok(Decoded {
                size,
                pixels,
                pixel_format: PixelFormat::Rgba8,
                icc,
                exif,
            })
        }
        png::BitDepth::Sixteen => {
            // PNG 16 位采样是大端，转为本机 u16。
            let u16_data: Vec<u16> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_be_bytes(pair))
                .collect();
            let (size, pixels) = match info.color_type {
                png::ColorType::Rgb => assemble_u16(&u16_data, stored, 3, false, orientation),
                png::ColorType::Rgba => assemble_u16(&u16_data, stored, 4, false, orientation),
                png::ColorType::Grayscale => {
                    let rgb: Vec<u16> = u16_data.iter().flat_map(|&v| [v, v, v]).collect();
                    assemble_u16(&rgb, stored, 3, false, orientation)
                }
                png::ColorType::GrayscaleAlpha => {
                    let rgb: Vec<u16> = u16_data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .flat_map(|c| [c[0], c[0], c[0]])
                        .collect();
                    assemble_u16(&rgb, stored, 3, false, orientation)
                }
                png::ColorType::Indexed => {
                    return Err(ImportError::Unsupported(Unsupported::ColorModel(
                        ColorModel::Palette,
                    )));
                }
            };
            Ok(Decoded {
                size,
                pixels,
                pixel_format: PixelFormat::Rgba16,
                icc,
                exif,
            })
        }
        other => Err(ImportError::Unsupported(Unsupported::BitDepth(other as u8))),
    }
}

// ---------------------------------------------------------------------------
// 像素重排与方向转正
// ---------------------------------------------------------------------------

fn oriented_size(stored: Size, orientation: u16) -> Size {
    if matches!(orientation, 5..=8) {
        Size::new(stored.height, stored.width)
    } else {
        stored
    }
}

fn source_coord(
    x_out: usize,
    y_out: usize,
    w: usize,
    h: usize,
    orientation: u16,
) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - x_out, y_out),
        3 => (w - 1 - x_out, h - 1 - y_out),
        4 => (x_out, h - 1 - y_out),
        5 => (y_out, x_out),
        6 => (y_out, h - 1 - x_out),
        7 => (w - 1 - y_out, h - 1 - x_out),
        8 => (w - 1 - y_out, x_out),
        _ => (x_out, y_out),
    }
}

fn assemble_u16(
    data: &[u16],
    stored: Size,
    samples: usize,
    planar: bool,
    orientation: u16,
) -> (Size, Vec<u8>) {
    let (w, h) = (stored.width as usize, stored.height as usize);
    let plane = w * h;
    let size = oriented_size(stored, orientation);
    let width_out = size.width as usize;
    let mut pixels = vec![0u8; plane * BYTES_PER_PIXEL];
    for (index, out) in pixels
        .as_chunks_mut::<BYTES_PER_PIXEL>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (x, y) = source_coord(index % width_out, index / width_out, w, h, orientation);
        let at = y * w + x;
        let rgb = if planar {
            [data[at], data[plane + at], data[2 * plane + at]]
        } else {
            let base = at * samples;
            [data[base], data[base + 1], data[base + 2]]
        };
        for (channel, value) in rgb.into_iter().chain([u16::MAX]).enumerate() {
            out[channel * 2..channel * 2 + 2].copy_from_slice(&value.to_ne_bytes());
        }
    }
    (size, pixels)
}

fn assemble_u8(
    data: &[u8],
    stored: Size,
    samples: usize,
    planar: bool,
    orientation: u16,
) -> (Size, Vec<u8>) {
    let (w, h) = (stored.width as usize, stored.height as usize);
    let plane = w * h;
    let size = oriented_size(stored, orientation);
    let width_out = size.width as usize;
    let mut pixels = vec![0u8; plane * BYTES_PER_PIXEL_8];
    for (index, out) in pixels
        .as_chunks_mut::<BYTES_PER_PIXEL_8>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (x, y) = source_coord(index % width_out, index / width_out, w, h, orientation);
        let at = y * w + x;
        let rgb = if planar {
            [data[at], data[plane + at], data[2 * plane + at]]
        } else {
            let base = at * samples;
            [data[base], data[base + 1], data[base + 2]]
        };
        *out = [rgb[0], rgb[1], rgb[2], u8::MAX];
    }
    (size, pixels)
}

fn assemble_gray_u8(data: &[u8], stored: Size, orientation: u16) -> (Size, Vec<u8>) {
    let (w, h) = (stored.width as usize, stored.height as usize);
    let plane = w * h;
    let size = oriented_size(stored, orientation);
    let width_out = size.width as usize;
    let mut pixels = vec![0u8; plane * BYTES_PER_PIXEL_8];
    for (index, out) in pixels
        .as_chunks_mut::<BYTES_PER_PIXEL_8>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (x, y) = source_coord(index % width_out, index / width_out, w, h, orientation);
        let v = data[y * w + x];
        *out = [v, v, v, u8::MAX];
    }
    (size, pixels)
}

fn from_tiff(error: TiffError) -> ImportError {
    match error {
        TiffError::FormatError(
            TiffFormatError::TiffSignatureNotFound | TiffFormatError::TiffSignatureInvalid,
        ) => ImportError::NotTiff,
        TiffError::IoError(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            ImportError::Malformed("文件不完整".into())
        }
        TiffError::IoError(error) => ImportError::Io(error),
        TiffError::UnsupportedError(error) => {
            ImportError::Unsupported(Unsupported::Other(error.to_string()))
        }
        other => ImportError::Malformed(other.to_string()),
    }
}
