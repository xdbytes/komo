//! 照片导入（IN-02）：外壳只解码，交给引擎像素值和色彩空间说明（`docs/architecture.md` 第 3、4 节）。
//!
//! - 现在只收 16 位无符号整数的 RGB TIFF（`decode.rs`）。带 Alpha 或其他附加通道的也收，只取
//!   R、G、B。8 位、浮点、灰度、CMYK 等打不开，说明原因（2026-11-22 定；8 位在 M5，IN-03）。
//! - 文件里嵌入的 ICC 配置原样交给引擎的 [`SourceColorSpace::from_icc`]，外壳自己不读 ICC（D-14）。
//!   配置引擎读不了（例如只有查找表），照片打不开，不悄悄换成别的色彩空间。
//! - 没有 ICC 配置时按 sRGB 处理，界面提示一句（2026-11-22 定，输入转换规格第 2 节）。
//! - 宽或高超过 GPU 的 `max_texture_dimension_2d` 时打不开（输入转换规格第 2 节）。
//! - 像素上传成 `rgba16uint` 纹理（[`upload`]），交给引擎的渲染调度。

mod decode;

#[cfg(test)]
mod tests;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use spektrum_core::input_transform::{self, IccError, SourceColorSpace};
use spektrum_core::pipeline::Size;

/// 每像素的字节数：R、G、B、A 各 16 位，A 引擎不读。
pub const BYTES_PER_PIXEL: usize = 8;

/// 上传时每次 `write_texture` 最多写多少字节。分成几段写，免得一次要一块和原图一样大的中转缓冲
/// （4500 万像素约 360 MB）。
const UPLOAD_CHUNK_BYTES: usize = 32 << 20;

/// 解码好的照片：交给引擎的像素和色彩空间说明。
pub struct Photo {
    pub path: PathBuf,
    pub size: Size,
    /// R、G、B、A 交错的 16 位码值（本机字节序），每像素 [`BYTES_PER_PIXEL`] 字节，行优先，
    /// 没有行间填充。A 填 65535，引擎不读。
    pub pixels: Vec<u8>,
    pub color_space: SourceColorSpace,
    /// 色彩空间说明是从哪来的。
    pub color_source: ColorSource,
}

/// 色彩空间说明的来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSource {
    /// 文件里嵌入的 ICC 配置。
    Embedded,
    /// 文件里没有 ICC 配置，按 sRGB 处理（界面要提示）。
    AssumedSrgb,
}

impl Photo {
    /// 打开一张照片。`max_dimension` 是 GPU 纹理宽高的上限（`max_texture_dimension_2d`），
    /// 超过就打不开，不白白解码。
    pub fn open(path: &Path, max_dimension: u32) -> Result<Self, ImportError> {
        let decoded = decode::decode_tiff(path, max_dimension)?;
        let (color_space, color_source) = match &decoded.icc {
            Some(icc) => (
                SourceColorSpace::from_icc(icc).map_err(ImportError::Icc)?,
                ColorSource::Embedded,
            ),
            None => (SourceColorSpace::srgb(), ColorSource::AssumedSrgb),
        };
        Ok(Self {
            path: path.to_path_buf(),
            size: decoded.size,
            pixels: decoded.pixels,
            color_space,
            color_source,
        })
    }
}

/// 把照片上传成引擎要的原图纹理（[`input_transform::INPUT_FORMAT`]，用途 `TEXTURE_BINDING`）。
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
    assert_eq!(
        photo.pixels.len(),
        width as usize * height as usize * BYTES_PER_PIXEL,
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
        format: input_transform::INPUT_FORMAT,
        // COPY_SRC 是给测试读回检查用的，不影响性能。
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let row_bytes = width as usize * BYTES_PER_PIXEL;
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

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "读文件出错：{error}"),
            Self::NotTiff => write!(f, "不是 TIFF 文件"),
            Self::Malformed(detail) => write!(f, "TIFF 文件损坏或者写法不对：{detail}"),
            Self::Unsupported(what) => write!(f, "{what}"),
            Self::TooLarge { size, max } => write!(
                f,
                "照片是 {}×{}，超过了这块 GPU 能处理的 {max}×{max}",
                size.width, size.height
            ),
            Self::Icc(error) => write!(f, "嵌入的色彩配置用不了：{error}"),
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BitDepth(bits) => write!(f, "这是 {bits} 位 TIFF，现在只能打开 16 位 TIFF"),
            Self::SampleFormat(kind) => {
                let kind = match kind {
                    SampleKind::SignedInteger => "有符号整数".to_string(),
                    SampleKind::Float => "浮点数".to_string(),
                    SampleKind::Unknown(code) => format!("未知的采样格式 {code}"),
                };
                write!(
                    f,
                    "这张 TIFF 的像素是{kind}，现在只能打开 16 位无符号整数的 TIFF"
                )
            }
            Self::ColorModel(model) => {
                let model = match model {
                    ColorModel::Gray => "灰度",
                    ColorModel::Palette => "调色板",
                    ColorModel::Cmyk => "CMYK",
                    ColorModel::YCbCr => "YCbCr",
                    ColorModel::Lab => "Lab",
                    ColorModel::Multiband => "多通道",
                };
                write!(f, "这是{model}图片，现在只能打开 RGB 的 TIFF")
            }
            Self::Other(detail) => write!(f, "不支持这种 TIFF：{detail}"),
        }
    }
}

impl std::error::Error for ImportError {}
