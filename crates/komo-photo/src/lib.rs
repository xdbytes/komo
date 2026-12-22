//! Komo 常规照片编解码、EXIF、内嵌预览秒提与成品导出打包（桌面与 Web 共用，D-42）。
//!
//! 职责边界：
//! - 常规图片（JPEG / PNG / 8&16 位 TIFF）内存字节流与文件流解码，原样提取 ICC 交给引擎
//!   [`SourceColorSpace::from_icc`]（D-14），解析原图 EXIF；
//! - RAW / DNG / TIFF 内嵌预览图秒提（[`embedded`]）；
//! - 成品导出打包：JPEG 8 位（质量 50–100 可调、默认 95）、TIFF 16 位无损 Deflate + 水平预测，嵌入引擎自生成
//!   ICC.1:2022 与合并 EXIF（[`export`]）；
//! - 32 MiB 分块 GPU 纹理上传（[`upload_pixels`]）；
//! - **严禁依赖 `komo-raw` / `rawler` 或任何界面库**，确保 `komo-web-render` 常驻 WASM
//!   不含 RAW 解码器与界面依赖。

pub mod decode;
pub mod embedded;
pub mod exif;
pub mod export;

#[cfg(test)]
mod tests;

use std::fmt;
use std::io;

use komo_core::input_transform::{self, IccError, SourceColorSpace};
use komo_core::pipeline::Size;
use komo_core::raw_denoise;
use serde::{Deserialize, Serialize};

pub use exif::{ExifData, ExifGps};
pub use export::{
    ExportEncodeError, ExportFormat, JPEG_QUALITY, JPEG_QUALITY_MAX, JPEG_QUALITY_MIN,
    clamp_jpeg_quality, encode_jpeg_bytes, encode_jpeg_to_writer, encode_tiff16_bytes,
    encode_tiff16_to_writer, unpack_rgba8_tile_to_rgb8, unpack_rgba16_tile_to_rgb16,
};

/// 16 位像素每像素的字节数：R、G、B、A 各 16 位；A 只有 RAW 的引擎会读（高光恢复的分母）。
pub const BYTES_PER_PIXEL: usize = 8;

/// 8 位像素每像素的字节数：R、G、B、A 各 8 位，A 引擎不读（IN-03）。
pub const BYTES_PER_PIXEL_8: usize = 4;

/// 上传时每次 `write_texture` 最多写多少字节。分成几段写，免得一次要一块和原图一样大的中转缓冲
/// （4500 万像素约 360 MB）。
pub const UPLOAD_CHUNK_BYTES: usize = 32 << 20;

/// 照片像素缓冲与 GPU 上传纹理格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelFormat {
    /// 16 位无符号整数 RGBA（RAW、16 位 TIFF、16 位 PNG），对应 `rgba16uint`。
    Rgba16,
    /// 8 位无符号整数 RGBA（JPEG、8 位 PNG、8 位 TIFF），对应 `rgba8uint`（IN-03）。
    Rgba8,
}

impl PixelFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba16 => BYTES_PER_PIXEL,
            Self::Rgba8 => BYTES_PER_PIXEL_8,
        }
    }

    pub fn texture_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Rgba16 => input_transform::INPUT_FORMAT,
            Self::Rgba8 => input_transform::INPUT_FORMAT_8,
        }
    }
}

/// 色彩空间说明的来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSource {
    /// 文件里嵌入的 ICC 配置。
    Embedded,
    /// 文件里没有 ICC 配置，按 sRGB 处理（界面要提示）。
    AssumedSrgb,
    /// RAW / DNG 的相机色彩标签，白平衡用拍摄时的值。
    Camera,
    /// RAW / DNG 的相机色彩标签，但拍摄时的白平衡标签都没有，白点按 D65（界面要提示，D-24 的补充）。
    CameraAssumedD65,
}

/// 解码好的常规照片（JPEG / PNG / 8&16 位 TIFF）：已转正、已构造引擎色彩空间说明并提取 EXIF。
pub struct DecodedPhoto {
    pub size: Size,
    /// R、G、B、A 交错码值，格式由 [`Self::pixel_format`] 决定（行优先，无行间填充）。
    pub pixels: Vec<u8>,
    pub pixel_format: PixelFormat,
    /// 是否为 8 位图片（JPEG、8 位 PNG、8 位 TIFF）：界面需提示画质有限（IN-03）。
    pub is_8bit: bool,
    pub color_space: SourceColorSpace,
    /// 色彩空间说明是从哪来的。
    pub color_source: ColorSource,
    /// 从原图提取的 EXIF 元数据（供导出保留，OUT-01）。
    pub exif: ExifData,
}

impl DecodedPhoto {
    /// 从已解码像素、原始 ICC 与 EXIF 组装 [`DecodedPhoto`]（调用引擎 [`SourceColorSpace::from_icc`]）。
    pub fn from_decoded(decoded: decode::Decoded) -> Result<Self, PhotoError> {
        let (color_space, color_source) = match &decoded.icc {
            Some(icc) => (
                SourceColorSpace::from_icc(icc).map_err(PhotoError::Icc)?,
                ColorSource::Embedded,
            ),
            None => (SourceColorSpace::srgb(), ColorSource::AssumedSrgb),
        };
        let is_8bit = decoded.pixel_format == PixelFormat::Rgba8;
        Ok(Self {
            size: decoded.size,
            pixels: decoded.pixels,
            pixel_format: decoded.pixel_format,
            is_8bit,
            color_space,
            color_source,
            exif: decoded.exif,
        })
    }
}

/// 从内存字节流解码常规照片（JPEG / PNG / 8&16 位 TIFF）。
///
/// 按文件头魔数自动分流，支持 Web 端与桌面端内存测试直接调用。
pub fn decode_bytes(bytes: &[u8], max_dimension: u32) -> Result<DecodedPhoto, PhotoError> {
    let decoded = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode::decode_jpeg_from(io::Cursor::new(bytes), max_dimension)?
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        decode::decode_png_from(io::Cursor::new(bytes), max_dimension)?
    } else {
        decode::decode_tiff_bytes(bytes, max_dimension)?
    };
    DecodedPhoto::from_decoded(decoded)
}

/// 把像素缓冲按 32 MiB 分块上传成引擎要的原图纹理（`rgba16uint` 或 `rgba8uint`，用途 `TEXTURE_BINDING`）。
pub fn upload_pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: Size,
    pixel_format: PixelFormat,
    pixels: &[u8],
) -> wgpu::Texture {
    upload_pixels_in_chunks(
        device,
        queue,
        size,
        pixel_format,
        pixels,
        UPLOAD_CHUNK_BYTES,
    )
}

/// [`upload_pixels`]，每次 `write_texture` 最多写 `chunk_bytes`（至少一行）。测试用小段检查分段。
pub fn upload_pixels_in_chunks(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: Size,
    pixel_format: PixelFormat,
    pixels: &[u8],
    chunk_bytes: usize,
) -> wgpu::Texture {
    let Size { width, height } = size;
    let bpp = pixel_format.bytes_per_pixel();
    assert_eq!(
        pixels.len(),
        width as usize * height as usize * bpp,
        "像素字节数和尺寸不符"
    );
    // COPY_SRC 是给测试读回检查用的，不影响性能。
    let mut usage = wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_DST
        | wgpu::TextureUsages::COPY_SRC;
    if pixel_format == PixelFormat::Rgba16 {
        // RAW 上传之后在这张纹理上原地降噪
        usage |= raw_denoise::IMAGE_USAGES;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photo"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: pixel_format.texture_format(),
        usage,
        view_formats: &[],
    });

    let row_bytes = width as usize * bpp;
    let rows_per_chunk = (chunk_bytes / row_bytes).max(1);
    for (index, chunk) in pixels.chunks(rows_per_chunk * row_bytes).enumerate() {
        let rows = (chunk.len() / row_bytes) as u32;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: (index * rows_per_chunk) as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            chunk,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes as u32),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}

/// 常规照片解码打不开的原因（无 UI 翻译依赖；桌面与 Web 分别本地化展示）。
#[derive(Debug)]
pub enum PhotoError {
    /// 读数据出错。
    Io(io::Error),
    /// 不是 TIFF 文件。
    NotTiff,
    /// 文件损坏或者写法不对。
    Malformed(String),
    /// 像素格式不支持。
    Unsupported(Unsupported),
    /// 宽或高超过 GPU 纹理的上限。
    TooLarge { size: Size, max: u32 },
    /// 嵌入的 ICC 配置引擎读不了。
    Icc(IccError),
}

/// 不支持的像素格式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// RGB，但每通道不是 8 或 16 位。
    BitDepth(u8),
    /// 位深合法，但不是无符号整数。
    SampleFormat(SampleKind),
    /// 不是 RGB。
    ColorModel(ColorModel),
    /// 其他（压缩方式等），带解码库的说明。
    Other(String),
}

/// 采样的数值类型（无符号整数以外的）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleKind {
    SignedInteger,
    Float,
    Unknown(u16),
}

/// 颜色模型（RGB 以外的）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorModel {
    Gray,
    Palette,
    Cmyk,
    YCbCr,
    Lab,
    Multiband,
}

impl From<io::Error> for PhotoError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for PhotoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "读取图片数据失败：{error}"),
            Self::NotTiff => write!(f, "不是支持的 JPEG / PNG / TIFF 图片格式"),
            Self::Malformed(detail) => write!(f, "图片文件损坏或格式异常：{detail}"),
            Self::Unsupported(what) => write!(f, "{what}"),
            Self::TooLarge { size, max } => {
                write!(
                    f,
                    "图片尺寸 {}×{} 超过 GPU 上限 {max}",
                    size.width, size.height
                )
            }
            Self::Icc(error) => write!(f, "嵌入的 ICC 色彩配置无法读取：{error}"),
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BitDepth(bits) => write!(f, "不支持 {bits} 位通道深度的图片"),
            Self::SampleFormat(SampleKind::SignedInteger) => write!(f, "不支持有符号整数采样"),
            Self::SampleFormat(SampleKind::Float) => write!(f, "不支持浮点采样"),
            Self::SampleFormat(SampleKind::Unknown(code)) => {
                write!(f, "不支持的采样格式代码 {code}")
            }
            Self::ColorModel(ColorModel::Gray) => write!(f, "不支持灰度 TIFF 图片"),
            Self::ColorModel(ColorModel::Palette) => write!(f, "不支持调色板索引颜色图片"),
            Self::ColorModel(ColorModel::Cmyk) => write!(f, "不支持 CMYK 色彩模型"),
            Self::ColorModel(ColorModel::YCbCr) => write!(f, "不支持 YCbCr 色彩模型"),
            Self::ColorModel(ColorModel::Lab) => write!(f, "不支持 Lab 色彩模型"),
            Self::ColorModel(ColorModel::Multiband) => write!(f, "不支持多通道光谱/专色色彩模型"),
            Self::Other(detail) => write!(f, "不支持的图片写法：{detail}"),
        }
    }
}

impl std::error::Error for PhotoError {}
