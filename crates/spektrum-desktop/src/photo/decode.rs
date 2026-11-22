//! 解码 16 位 RGB TIFF。只解码：取出 R、G、B 码值、嵌入的 ICC 字节和方向，不做颜色运算。

use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;

use ::tiff::decoder::{Decoder, DecodingResult, Limits};
use ::tiff::tags::Tag;
use ::tiff::{TiffError, TiffFormatError};
use spektrum_core::pipeline::Size;

use super::{BYTES_PER_PIXEL, ColorModel, ImportError, SampleKind, Unsupported};

/// 读标签时单个值最多多大。tiff 库默认 1 MiB；带查找表的 ICC 配置可能更大，放宽到 64 MiB。
const IFD_VALUE_LIMIT: usize = 64 << 20;

/// 解码的结果，还没解析 ICC。
pub(super) struct Decoded {
    /// 按方向标签转正以后的尺寸。
    pub size: Size,
    /// 见 [`super::Photo::pixels`]。
    pub pixels: Vec<u8>,
    /// 嵌入的 ICC 配置，原样的字节。
    pub icc: Option<Vec<u8>>,
}

pub(super) fn decode_tiff(path: &Path, max_dimension: u32) -> Result<Decoded, ImportError> {
    decode_from(BufReader::new(File::open(path)?), max_dimension)
}

/// 只读第一幅图（多页 TIFF 的其余页不看）。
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

    check_pixel_format(&mut decoder)?;
    let samples = usize::from(tag_or(&mut decoder, Tag::SamplesPerPixel, 1)?);
    if samples < 3 {
        return Err(ImportError::Malformed(format!(
            "RGB 图片只有 {samples} 个通道"
        )));
    }
    let planar = tag_or(&mut decoder, Tag::PlanarConfiguration, 1)? == 2;
    let orientation = tag_or(&mut decoder, Tag::Orientation, 1)?;

    // 整幅图一次解码：放宽解码缓冲的上限到正好装下它（tiff 库默认 256 MiB，4500 万像素的
    // 16 位 RGB 就超了）。宽高都不超过 GPU 纹理上限，乘出来放得进 usize。
    let total_samples = width as usize * height as usize * samples;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = limits.decoding_buffer_size.max(total_samples * 2);
    limits.ifd_value_size = IFD_VALUE_LIMIT;
    let mut decoder = decoder.with_limits(limits);

    let icc = decoder
        .find_tag(Tag::IccProfile)
        .and_then(|value| value.map(|value| value.into_u8_vec()).transpose())
        .map_err(from_tiff)?;

    let mut result = DecodingResult::U16(Vec::new());
    decoder
        .read_image_to_buffer(&mut result)
        .map_err(from_tiff)?;
    let DecodingResult::U16(data) = result else {
        // 采样格式已经检查过是无符号整数、16 位。
        return Err(ImportError::Malformed("解码出来的不是 16 位整数".into()));
    };
    if data.len() < total_samples {
        return Err(ImportError::Malformed(format!(
            "像素数据不完整：应有 {total_samples} 个采样，只读出 {}",
            data.len()
        )));
    }

    let (size, pixels) = assemble(&data, stored, samples, planar, orientation);
    Ok(Decoded { size, pixels, icc })
}

/// 只收 16 位无符号整数的 RGB（2026-11-22 定）。按颜色模型、位深、采样格式的顺序查，
/// 第一项不对就报哪一项。
fn check_pixel_format<R: Read + Seek>(decoder: &mut Decoder<R>) -> Result<(), ImportError> {
    // TIFF 6.0 第 3、5、6 部分和 TIFF-F/Lab 扩展里的 PhotometricInterpretation 取值。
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
    if let Some(&other) = bits.iter().find(|&&bits| bits != 16) {
        return Err(ImportError::Unsupported(Unsupported::BitDepth(
            u8::try_from(other).unwrap_or(u8::MAX),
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
    Ok(())
}

/// 一个 SHORT 标签的值，没有时取 `default`。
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

/// 把解码出的采样排成 RGBA（A 填 65535），同时按方向标签（TIFF 6.0 第 8 部分 Orientation）转正。
///
/// `data` 是 `stored` 那么大的图：交错存放时每像素 `samples` 个采样；分通道存放（`planar`）时
/// 依次是各通道的整幅平面。只取前三个通道（R、G、B），其余（Alpha 等）不读。
fn assemble(
    data: &[u16],
    stored: Size,
    samples: usize,
    planar: bool,
    orientation: u16,
) -> (Size, Vec<u8>) {
    let (w, h) = (stored.width as usize, stored.height as usize);
    let plane = w * h;
    // 第 5–8 种方向宽高互换。
    let transposed = matches!(orientation, 5..=8);
    let size = if transposed {
        Size::new(stored.height, stored.width)
    } else {
        stored
    };

    // 显示的 (X, Y) 对应存储的哪个像素。方向值的含义：第 0 行在画面的哪一边、第 0 列在哪一边。
    // 不认识的值按 1（不转）处理。
    let source = |x_out: usize, y_out: usize| -> (usize, usize) {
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
    };

    let width_out = size.width as usize;
    let mut pixels = vec![0u8; plane * BYTES_PER_PIXEL];
    for (index, out) in pixels
        .as_chunks_mut::<BYTES_PER_PIXEL>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (x, y) = source(index % width_out, index / width_out);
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
