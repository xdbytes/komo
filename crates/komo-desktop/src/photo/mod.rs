//! 照片导入（IN-01、IN-02、IN-03）：桌面端薄封装。
//!
//! 常规图片（JPEG / PNG / 8&16 位 TIFF）解码、EXIF、内嵌预览与 32 MiB 分块 GPU 上传由
//! 共享 crate `komo-photo` 提供；DNG 与 7 品牌 RAW 解码由 `komo-raw` 提供；
//! macOS 桌面端额外通过系统框架 `ImageIO` / `CoreGraphics`（[`macos_heic`]）原生支持 `.heic`/`.heif`。
//! 本模块只保留本地文件打开、RAW EXIF 转换以及 `rust_i18n` 多语错误翻译。

#[cfg(target_os = "macos")]
pub(crate) mod macos_heic;

use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use komo_core::border;
use komo_core::date_stamp::CaptureDateTime;
use komo_core::input_transform::{CameraColorError, IccError, SourceColorSpace};
use komo_core::pipeline::Size;
use komo_core::raw_denoise::RawNoise;
use komo_photo::{DecodedPhoto, PhotoError};
use komo_raw::{RawError, RawExif, RawExifGps, Unsupported as RawUnsupported};
use rust_i18n::t;

pub use komo_photo::embedded;
pub use komo_photo::exif;
pub use komo_photo::{
    ColorModel, ColorSource, ExifData, ExifGps, PixelFormat, SampleKind, Unsupported,
};

/// 解码好的照片：交给引擎的像素、色彩空间说明和原图 EXIF。
pub struct Photo {
    pub path: PathBuf,
    pub size: Size,
    /// R、G、B、A 交错码值，格式由 [`Self::pixel_format`] 决定（行优先，无行间填充）。
    pub pixels: Vec<u8>,
    pub pixel_format: PixelFormat,
    /// 是否为 8 位图片（JPEG、8 位 PNG、8 位 TIFF、8 位 HEIC）：界面需提示画质有限（IN-03）。
    pub is_8bit: bool,
    pub color_space: SourceColorSpace,
    /// 色彩空间说明是从哪来的。
    pub color_source: ColorSource,
    /// 从原图提取的 EXIF 元数据（供导出保留，OUT-01）。
    pub exif: ExifData,
    /// 基于原图尺寸与像素均匀抽样算出的跨端确定性 32 位指纹（用于胶片边框帧号与毛边全自动生成）。
    pub fingerprint: u32,
    /// RAW 的噪声参数：上传之后按它降噪（IN-01、D-55）。JPEG、TIFF、LinearRaw 等没有，不处理。
    pub noise: Option<RawNoise>,
}

fn sniff_header(path: &Path) -> io::Result<([u8; 64], usize)> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 64];
    let n = file.read(&mut header)?;
    Ok((header, n))
}

impl Photo {
    /// 提取经校验的照片原始拍摄当地墙钟时间（仅认 EXIF `DateTimeOriginal`，绝不回退到文件修改时间或系统时钟）。
    pub fn capture_time(&self) -> Option<CaptureDateTime> {
        CaptureDateTime::from_exif_fields(
            self.exif.date_time_original.as_deref(),
            self.exif.offset_time_original.as_deref(),
        )
    }

    /// 打开一张照片：DNG、7 品牌 RAW（含富士 X-Trans/RAF）、16/8 位 TIFF、JPEG、PNG，以及 macOS 原生 `.heic`/`.heif`。
    /// `max_dimension` 是 GPU 纹理宽高的上限（`max_texture_dimension_2d`）。
    pub fn open(path: &Path, max_dimension: u32) -> Result<Self, ImportError> {
        let (header, n) = sniff_header(path)?;
        let magic = &header[..n];
        if magic.starts_with(&[0xFF, 0xD8, 0xFF]) {
            let decoded = komo_photo::decode::decode_jpeg_from(
                BufReader::new(File::open(path)?),
                max_dimension,
            )?;
            return Ok(Self::from_photo(path, DecodedPhoto::from_decoded(decoded)?));
        }
        if magic.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            let decoded = komo_photo::decode::decode_png_from(
                BufReader::new(File::open(path)?),
                max_dimension,
            )?;
            return Ok(Self::from_photo(path, DecodedPhoto::from_decoded(decoded)?));
        }
        if komo_raw::is_raw_file(path)? {
            return Self::open_raw(path, max_dimension);
        }
        #[cfg(target_os = "macos")]
        if macos_heic::is_heif_header(magic) {
            return Ok(Self::from_photo(
                path,
                macos_heic::decode_file(path, max_dimension)?,
            ));
        }
        let raw_bytes = std::fs::read(path)?;
        let decoded = komo_photo::decode::decode_tiff_bytes(&raw_bytes, max_dimension)?;
        Ok(Self::from_photo(path, DecodedPhoto::from_decoded(decoded)?))
    }

    fn from_photo(path: &Path, decoded: DecodedPhoto) -> Self {
        let fingerprint = border::photo_fingerprint_u8(decoded.size, &decoded.pixels);
        Self {
            path: path.to_path_buf(),
            size: decoded.size,
            pixels: decoded.pixels,
            pixel_format: decoded.pixel_format,
            is_8bit: decoded.is_8bit,
            color_space: decoded.color_space,
            color_source: decoded.color_source,
            exif: decoded.exif,
            fingerprint,
            noise: None,
        }
    }

    fn open_raw(path: &Path, max_dimension: u32) -> Result<Self, ImportError> {
        // 高光恢复已在 `komo-raw` 的解码流水线里做过（裁切量化 → 高光恢复 → 转向，D-42 补充三）。
        let raw = komo_raw::decode_file(path, max_dimension).map_err(ImportError::Raw)?;
        let color_space =
            SourceColorSpace::from_camera(&raw.camera).map_err(ImportError::CameraColor)?;
        if let Some(recovery) = &raw.highlights {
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
            "RAW {}：{}，{}×{}，跳过 {} 个可选的 OpcodeList 操作，噪声参数 {}",
            path.display(),
            raw.camera_name,
            raw.width,
            raw.height,
            raw.skipped.len(),
            raw.noise.map_or("没有（不降噪）".into(), |noise| format!(
                "a = {:.2e}，b = {:.2e}",
                noise.a, noise.b
            ))
        );
        let size = Size::new(raw.width, raw.height);
        let fingerprint = border::photo_fingerprint_u8(size, &raw.pixels);
        Ok(Self {
            path: path.to_path_buf(),
            size,
            pixels: raw.pixels,
            pixel_format: PixelFormat::Rgba16,
            is_8bit: false,
            color_space,
            color_source,
            exif: exif_from_raw(raw.exif),
            fingerprint,
            noise: raw.noise,
        })
    }
}

/// 将 `komo_raw::RawExif` 显式转为共享 `komo_photo::ExifData`（保持两 crate 零耦合）。
fn exif_from_raw(raw: RawExif) -> ExifData {
    let RawExif {
        make,
        model,
        artist,
        copyright,
        date_time,
        date_time_original,
        create_date,
        offset_time,
        offset_time_original,
        offset_time_digitized,
        sub_sec_time,
        sub_sec_time_original,
        sub_sec_time_digitized,
        exposure_time,
        f_number,
        iso_speed_ratings,
        exposure_bias,
        focal_length,
        focal_length_35mm,
        exposure_program,
        metering_mode,
        light_source,
        flash,
        exposure_mode,
        white_balance,
        scene_capture_type,
        lens_make,
        lens_model,
        lens_spec,
        gps,
    } = raw;
    ExifData {
        make,
        model,
        artist,
        copyright,
        date_time,
        date_time_original,
        create_date,
        offset_time,
        offset_time_original,
        offset_time_digitized,
        sub_sec_time,
        sub_sec_time_original,
        sub_sec_time_digitized,
        exposure_time,
        f_number,
        iso_speed_ratings,
        exposure_bias,
        focal_length,
        focal_length_35mm,
        exposure_program,
        metering_mode,
        light_source,
        flash,
        exposure_mode,
        white_balance,
        scene_capture_type,
        lens_make,
        lens_model,
        lens_spec,
        gps: gps.map(|g| {
            let RawExifGps {
                version_id,
                latitude_ref,
                latitude,
                longitude_ref,
                longitude,
                altitude_ref,
                altitude,
                timestamp,
                date_stamp,
            } = g;
            ExifGps {
                version_id,
                latitude_ref,
                latitude,
                longitude_ref,
                longitude,
                altitude_ref,
                altitude,
                timestamp,
                date_stamp,
            }
        }),
    }
}

/// 把照片上传成引擎要的原图纹理（`rgba16uint` 或 `rgba8uint`，用途 `TEXTURE_BINDING`）。
pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, photo: &Photo) -> wgpu::Texture {
    komo_photo::upload_pixels(device, queue, photo.size, photo.pixel_format, &photo.pixels)
}

/// 照片打不开的原因。
#[derive(Debug)]
pub enum ImportError {
    /// 读文件出错。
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
    /// RAW 打不开（`komo-raw` 给的原因）。
    Raw(RawError),
    /// RAW 的相机色彩标签引擎用不了。
    CameraColor(CameraColorError),
}

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<PhotoError> for ImportError {
    fn from(error: PhotoError) -> Self {
        match error {
            PhotoError::Io(e) => Self::Io(e),
            PhotoError::NotTiff => Self::NotTiff,
            PhotoError::Malformed(s) => Self::Malformed(s),
            PhotoError::Unsupported(u) => Self::Unsupported(u),
            PhotoError::TooLarge { size, max } => Self::TooLarge { size, max },
            PhotoError::Icc(e) => Self::Icc(e),
        }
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
            Self::Unsupported(what) => return write_unsupported(f, what),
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

/// RAW 打不开的原因，每种一条界面文字（UX-08）。`komo-raw` 给的细节原样填进 `%{detail}`。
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

fn write_unsupported(f: &mut fmt::Formatter<'_>, what: &Unsupported) -> fmt::Result {
    let text = match what {
        Unsupported::BitDepth(bits) => t!("photo_error.bit_depth", bits = bits),
        Unsupported::SampleFormat(SampleKind::SignedInteger) => t!("photo_error.signed_integer"),
        Unsupported::SampleFormat(SampleKind::Float) => t!("photo_error.float"),
        Unsupported::SampleFormat(SampleKind::Unknown(code)) => {
            t!("photo_error.unknown_sample_format", code = code)
        }
        Unsupported::ColorModel(ColorModel::Gray) => t!("photo_error.gray"),
        Unsupported::ColorModel(ColorModel::Palette) => t!("photo_error.palette"),
        Unsupported::ColorModel(ColorModel::Cmyk) => t!("photo_error.cmyk"),
        Unsupported::ColorModel(ColorModel::YCbCr) => t!("photo_error.ycbcr"),
        Unsupported::ColorModel(ColorModel::Lab) => t!("photo_error.lab"),
        Unsupported::ColorModel(ColorModel::Multiband) => t!("photo_error.multiband"),
        Unsupported::Other(detail) => t!("photo_error.other", detail = detail),
    };
    f.write_str(&text)
}

impl std::error::Error for ImportError {}
