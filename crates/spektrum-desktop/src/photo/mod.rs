//! 照片导入（IN-01、IN-02）：外壳只解码，交给引擎像素值和色彩空间说明（`docs/architecture.md`
//! 第 3、4 节）。
//!
//! - DNG（IN-01，M3）：文件里有 DNGVersion 标签就当 DNG，由 `spektrum-raw` 解码（rawler 加自己写的
//!   OpcodeList，D-20）。交给引擎相机原生的线性 RGB（没有白平衡）和 DNG 的色彩标签，色彩空间说明
//!   由引擎的 [`SourceColorSpace::from_camera`] 按 DNG 第 6 章构造（D-24）。拍摄时的白平衡标签都
//!   没有时按 D65，界面提示一句。高光由引擎的 [`recover_highlights`] 恢复（输入转换规格第 4.6 节），
//!   在上传之前做一次，就地写回像素。
//! - 16 位无符号整数的 RGB TIFF（`decode.rs`）。带 Alpha 或其他附加通道的也收，只取
//!   R、G、B。8 位、浮点、灰度、CMYK 等打不开，说明原因（2026-11-22 定；8 位在 M5，IN-03）。
//! - 文件里嵌入的 ICC 配置原样交给引擎的 [`SourceColorSpace::from_icc`]，外壳自己不读 ICC（D-14）。
//!   配置引擎读不了（例如只有查找表），照片打不开，不悄悄换成别的色彩空间。
//! - 没有 ICC 配置时按 sRGB 处理，界面提示一句（2026-11-22 定，输入转换规格第 2 节）。
//! - 宽或高超过 GPU 的 `max_texture_dimension_2d` 时打不开（输入转换规格第 2 节）。
//! - 像素上传成 `rgba16uint` 纹理（[`upload`]），交给引擎的渲染调度。

mod decode;
pub mod embedded;
pub mod exif;

#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rust_i18n::t;
use spektrum_core::input_transform::{
    self, CameraColorError, IccError, SourceColorSpace, recover_highlights,
};
use spektrum_core::pipeline::Size;
use spektrum_raw::{RawError, Unsupported as RawUnsupported};

pub use exif::ExifData;

/// 16 位像素每像素的字节数：R、G、B、A 各 16 位；A 只有 RAW 的引擎会读（高光恢复的分母）。
pub const BYTES_PER_PIXEL: usize = 8;

/// 8 位像素每像素的字节数：R、G、B、A 各 8 位，A 引擎不读（IN-03）。
pub const BYTES_PER_PIXEL_8: usize = 4;

/// 照片像素缓冲与 GPU 上传纹理格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// 上传时每次 `write_texture` 最多写多少字节。分成几段写，免得一次要一块和原图一样大的中转缓冲
/// （4500 万像素约 360 MB）。
const UPLOAD_CHUNK_BYTES: usize = 32 << 20;

/// 解码好的照片：交给引擎的像素、色彩空间说明和原图 EXIF。
pub struct Photo {
    pub path: PathBuf,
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

/// 色彩空间说明的来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

fn sniff_magic(path: &Path) -> io::Result<[u8; 8]> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 8];
    let n = file.read(&mut magic)?;
    if n < 8 {
        magic[n..].fill(0);
    }
    Ok(magic)
}

impl Photo {
    /// 打开一张照片：DNG、6 品牌拜耳 RAW、16/8 位 TIFF、JPEG 或 PNG。
    /// `max_dimension` 是 GPU 纹理宽高的上限（`max_texture_dimension_2d`）。
    pub fn open(path: &Path, max_dimension: u32) -> Result<Self, ImportError> {
        let magic = sniff_magic(path)?;
        if magic.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Self::from_decoded(path, decode::decode_jpeg(path, max_dimension)?);
        }
        if magic == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
            return Self::from_decoded(path, decode::decode_png(path, max_dimension)?);
        }
        if spektrum_raw::is_raw_file(path)? {
            return Self::open_raw(path, max_dimension);
        }
        Self::from_decoded(path, decode::decode_tiff(path, max_dimension)?)
    }

    fn from_decoded(path: &Path, decoded: decode::Decoded) -> Result<Self, ImportError> {
        let (color_space, color_source) = match &decoded.icc {
            Some(icc) => (
                SourceColorSpace::from_icc(icc).map_err(ImportError::Icc)?,
                ColorSource::Embedded,
            ),
            None => (SourceColorSpace::srgb(), ColorSource::AssumedSrgb),
        };
        let is_8bit = decoded.pixel_format == PixelFormat::Rgba8;
        Ok(Self {
            path: path.to_path_buf(),
            size: decoded.size,
            pixels: decoded.pixels,
            pixel_format: decoded.pixel_format,
            is_8bit,
            color_space,
            color_source,
            exif: decoded.exif,
        })
    }

    fn open_raw(path: &Path, max_dimension: u32) -> Result<Self, ImportError> {
        let mut raw = spektrum_raw::decode_file(path, max_dimension).map_err(ImportError::Raw)?;
        let color_space =
            SourceColorSpace::from_camera(&raw.camera).map_err(ImportError::CameraColor)?;
        let recovery = recover_highlights(&mut raw.pixels, raw.width as usize, &raw.camera)
            .map_err(ImportError::CameraColor)?;
        if let Some(recovery) = recovery {
            log::info!(
                "高光恢复：饱和电平 {:.3?}，余量 {:.2} 档，改动 {} 个像素",
                recovery.saturation,
                recovery.white.log2(),
                recovery.pixels
            );
        }
        let color_source = if raw.camera.white_balance_assumed() {
            ColorSource::CameraAssumedD65
        } else {
            ColorSource::Camera
        };
        log::info!(
            "RAW {}：{}，{}×{}，跳过 {} 个可选的 OpcodeList 操作",
            path.display(),
            raw.camera_name,
            raw.width,
            raw.height,
            raw.skipped.len()
        );
        Ok(Self {
            path: path.to_path_buf(),
            size: Size::new(raw.width, raw.height),
            pixels: raw.pixels,
            pixel_format: PixelFormat::Rgba16,
            is_8bit: false,
            color_space,
            color_source,
            exif: raw.exif,
        })
    }
}

/// 把照片上传成引擎要的原图纹理（`rgba16uint` 或 `rgba8uint`，用途 `TEXTURE_BINDING`）。
pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, photo: &Photo) -> wgpu::Texture {
    upload_in_chunks(device, queue, photo, UPLOAD_CHUNK_BYTES)
}

/// [`upload`]，每次 `write_texture` 最多写 `chunk_bytes`（至少一行）。测试用小段检查分段。
fn upload_in_chunks(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    photo: &Photo,
    chunk_bytes: usize,
) -> wgpu::Texture {
    let Size { width, height } = photo.size;
    let bpp = photo.pixel_format.bytes_per_pixel();
    assert_eq!(
        photo.pixels.len(),
        width as usize * height as usize * bpp,
        "像素字节数和尺寸不符"
    );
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
        format: photo.pixel_format.texture_format(),
        // COPY_SRC 是给测试读回检查用的，不影响性能。
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let row_bytes = width as usize * bpp;
    let rows_per_chunk = (chunk_bytes / row_bytes).max(1);
    for (index, chunk) in photo.pixels.chunks(rows_per_chunk * row_bytes).enumerate() {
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

/// 照片打不开的原因。
#[derive(Debug)]
pub enum ImportError {
    /// 读文件出错。
    Io(io::Error),
    /// 不是 TIFF 文件。
    NotTiff,
    /// 是 TIFF，但文件损坏或者写法不对。
    Malformed(String),
    /// 像素格式不支持。
    Unsupported(Unsupported),
    /// 宽或高超过 GPU 纹理的上限。
    TooLarge { size: Size, max: u32 },
    /// 嵌入的 ICC 配置引擎读不了。
    Icc(IccError),
    /// RAW 打不开（`spektrum-raw` 给的原因）。
    Raw(RawError),
    /// RAW 的相机色彩标签引擎用不了。
    CameraColor(CameraColorError),
}

/// 不支持的像素格式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// RGB，但每通道不是 16 位（例如 8 位）。
    BitDepth(u8),
    /// 16 位，但不是无符号整数。
    SampleFormat(SampleKind),
    /// 不是 RGB。
    ColorModel(ColorModel),
    /// 其他（压缩方式等），带 tiff 库的说明。
    Other(String),
}

/// 采样的数值类型（16 位无符号整数以外的）。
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

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// 界面上显示的说明（UX-08，`locales/app.yml` 的 `photo_error`），是完整的句子。
/// tiff 库和引擎给的细节原样附在里面。
impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Io(error) => t!("photo_error.io", detail = error),
            Self::NotTiff => t!("photo_error.not_tiff"),
            Self::Malformed(detail) => t!("photo_error.malformed", detail = detail),
            Self::Unsupported(what) => return write!(f, "{what}"),
            Self::TooLarge { size, max } => t!(
                "photo_error.too_large",
                width = size.width,
                height = size.height,
                max = max
            ),
            Self::Icc(error) => t!("photo_error.icc", detail = error),
            Self::Raw(error) => return write_raw_error(f, error),
            Self::CameraColor(error) => t!("photo_error.camera_color", detail = error),
        };
        f.write_str(&text)
    }
}

/// RAW 打不开的原因，每种一条界面文字（UX-08）。`spektrum-raw` 给的细节原样填进 `%{detail}`。
fn write_raw_error(f: &mut fmt::Formatter<'_>, error: &RawError) -> fmt::Result {
    let text = match error {
        RawError::Io(error) => t!("photo_error.io", detail = error),
        RawError::NotDng => t!("photo_error.not_dng"),
        RawError::Malformed(detail) => t!("photo_error.raw_malformed", detail = detail),
        RawError::TooLarge { width, height, max } => t!(
            "photo_error.too_large",
            width = width,
            height = height,
            max = max
        ),
        RawError::Unsupported(what) => match what {
            RawUnsupported::FloatingPoint => t!("photo_error.raw_float"),
            RawUnsupported::ColorChannels(count) => {
                t!("photo_error.raw_color_channels", count = count)
            }
            RawUnsupported::CfaPattern(pattern) => {
                t!("photo_error.raw_cfa_pattern", detail = pattern)
            }
            RawUnsupported::CfaLayout(layout) => {
                t!("photo_error.dng_cfa_layout", value = layout)
            }
            RawUnsupported::Photometric(value) => {
                t!("photo_error.dng_photometric", value = value)
            }
            RawUnsupported::BitDepth(bits) => t!("photo_error.dng_bit_depth", bits = bits),
            RawUnsupported::Planar => t!("photo_error.dng_planar"),
            RawUnsupported::NonSquarePixels => t!("photo_error.raw_non_square"),
            RawUnsupported::RequiredOpcode { list, id } => {
                t!("photo_error.dng_required_opcode", list = list, id = id)
            }
            RawUnsupported::Interleaved => t!("photo_error.dng_interleaved"),
            RawUnsupported::CameraFormat(format) => {
                t!("photo_error.raw_camera_format", format = format)
            }
            RawUnsupported::CameraSubformat { camera, detail } => t!(
                "photo_error.raw_camera_subformat",
                camera = camera,
                detail = detail
            ),
            RawUnsupported::ReducedRaw { camera } => {
                t!("photo_error.raw_reduced", camera = camera)
            }
        },
    };
    f.write_str(&text)
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::BitDepth(bits) => t!("photo_error.bit_depth", bits = bits),
            Self::SampleFormat(SampleKind::SignedInteger) => t!("photo_error.signed_integer"),
            Self::SampleFormat(SampleKind::Float) => t!("photo_error.float"),
            Self::SampleFormat(SampleKind::Unknown(code)) => {
                t!("photo_error.unknown_sample_format", code = code)
            }
            Self::ColorModel(ColorModel::Gray) => t!("photo_error.gray"),
            Self::ColorModel(ColorModel::Palette) => t!("photo_error.palette"),
            Self::ColorModel(ColorModel::Cmyk) => t!("photo_error.cmyk"),
            Self::ColorModel(ColorModel::YCbCr) => t!("photo_error.ycbcr"),
            Self::ColorModel(ColorModel::Lab) => t!("photo_error.lab"),
            Self::ColorModel(ColorModel::Multiband) => t!("photo_error.multiband"),
            Self::Other(detail) => t!("photo_error.other", detail = detail),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for ImportError {}
