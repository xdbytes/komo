//! macOS 原生 `.heic` / `.heif` 解码模块（仅 `#[cfg(target_os = "macos")]` 编译）。
//!
//! 职责与平台边界：
//! - 直接调用 macOS 系统内置 C 框架 `ImageIO` / `CoreGraphics` / `CoreFoundation`（零第三方依赖、
//!   零 `CoreImage` / Objective-C 运行时桥接）；
//! - 仅解码 `.heic` / `.heif` 的 SDR 基图（不展开 HDR Gain Map，避免 SDR 暗房高光漂白，HDR 增益图留待
//!   D-02 真 HDR 显示与导出阶段统一接入）；
//! - 8 位 sRGB HEIC 输出 `PixelFormat::Rgba8`（sRGB），8 位广色域 HEIC 输出 `PixelFormat::Rgba8`
//!   （Display P3），10 位及以上 HEIC（如相机 10 位 HLG/PQ）输出 `PixelFormat::Rgba16`（Display P3）；
//!   目标色彩空间的 ICC 字节原样交给引擎 [`SourceColorSpace::from_icc`] 解析（遵循 D-14）；
//! - 通过 `CGContextConcatCTM` 单遍应用全部 8 种 EXIF 方向（1–8），同步提取完整 EXIF / GPS 元数据，
//!   并提供 `CGImageSourceCreateThumbnailAtIndex` 秒提照片条 BGRA8 缩略图。

use std::ffi::{c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use spektrum_core::input_transform::SourceColorSpace;
use spektrum_core::pipeline::Size;
use spektrum_photo::DecodedPhoto;

use super::{ColorSource, ExifData, ExifGps, ImportError, PixelFormat};

// ---------------------------------------------------------------------------
// 系统框架 C ABI 声明（全部为 macOS 系统内置框架，零外部 crate 依赖）
// ---------------------------------------------------------------------------

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFURLRef = *const c_void;
type CFStringRef = *const c_void;
type CFDataRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFArrayRef = *const c_void;
type CFNumberRef = *const c_void;
type CFBooleanRef = *const c_void;
type CFIndex = isize;
type CFNumberType = isize;
type CFStringEncoding = u32;

type CGImageSourceRef = *const c_void;
type CGImageRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGContextRef = *mut c_void;

const K_CF_NUMBER_SINT32_TYPE: CFNumberType = 3;
const K_CF_NUMBER_FLOAT64_TYPE: CFNumberType = 6;
const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;

/// `kCGImageAlphaNoneSkipLast`（不透明像素 A 通道恒为最大值）。
const BITMAP_INFO_RGBA8_NONE_SKIP_LAST: u32 = 5;

/// 本机字节序 16 位无符号整数 RGBA（`kCGImageByteOrder16Host | kCGImageAlphaNoneSkipLast`）。
#[cfg(target_endian = "little")]
const BITMAP_INFO_RGBA16_HOST: u32 = (1 << 12) | 5;
#[cfg(target_endian = "big")]
const BITMAP_INFO_RGBA16_HOST: u32 = (3 << 12) | 5;

/// `kCGImageByteOrder32Little | kCGImageAlphaPremultipliedFirst` → 内存字节序 `[B, G, R, A]`。
const BITMAP_INFO_BGRA8_PREMUL: u32 = (2 << 12) | 2;

/// `kCGInterpolationNone`（整数像素旋转/翻转不做重采样模糊）。
const K_CG_INTERPOLATION_NONE: c_int = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGAffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorDefault: CFAllocatorRef;
    static kCFBooleanTrue: CFBooleanRef;
    static kCFBooleanFalse: CFBooleanRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    fn CFRelease(cf: CFTypeRef);
    fn CFEqual(cf1: CFTypeRef, cf2: CFTypeRef) -> u8;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;

    fn CFURLCreateFromFileSystemRepresentation(
        allocator: CFAllocatorRef,
        buffer: *const u8,
        buf_len: CFIndex,
        is_directory: u8,
    ) -> CFURLRef;

    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;

    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, idx: CFIndex) -> *const c_void;

    fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
    fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;

    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        the_type: CFNumberType,
        value_ptr: *const c_void,
    ) -> CFNumberRef;
    fn CFNumberGetValue(number: CFNumberRef, the_type: CFNumberType, value_ptr: *mut c_void) -> u8;

    fn CFStringGetLength(string: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: CFStringEncoding) -> CFIndex;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: CFStringRef;
    static kCGColorSpaceDisplayP3: CFStringRef;

    fn CGColorSpaceCreateWithName(name: CFStringRef) -> CGColorSpaceRef;
    fn CGColorSpaceGetName(space: CGColorSpaceRef) -> CFStringRef;
    fn CGColorSpaceCopyICCData(space: CGColorSpaceRef) -> CFDataRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);

    fn CGImageGetWidth(image: CGImageRef) -> usize;
    fn CGImageGetHeight(image: CGImageRef) -> usize;
    fn CGImageGetBitsPerComponent(image: CGImageRef) -> usize;
    fn CGImageGetColorSpace(image: CGImageRef) -> CGColorSpaceRef;
    fn CGImageRelease(image: CGImageRef);

    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGContextSetInterpolationQuality(ctx: CGContextRef, quality: c_int);
    fn CGContextConcatCTM(ctx: CGContextRef, transform: CGAffineTransform);
    fn CGContextDrawImage(ctx: CGContextRef, rect: CGRect, image: CGImageRef);
    fn CGContextRelease(ctx: CGContextRef);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImagePropertyPixelWidth: CFStringRef;
    static kCGImagePropertyPixelHeight: CFStringRef;
    static kCGImagePropertyOrientation: CFStringRef;
    static kCGImagePropertyDepth: CFStringRef;
    static kCGImagePropertyProfileName: CFStringRef;
    static kCGImagePropertyTIFFDictionary: CFStringRef;
    static kCGImagePropertyExifDictionary: CFStringRef;
    static kCGImagePropertyGPSDictionary: CFStringRef;

    static kCGImageSourceShouldCache: CFStringRef;
    static kCGImageSourceCreateThumbnailFromImageIfAbsent: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;

    static kCGImagePropertyTIFFMake: CFStringRef;
    static kCGImagePropertyTIFFModel: CFStringRef;
    static kCGImagePropertyTIFFArtist: CFStringRef;
    static kCGImagePropertyTIFFCopyright: CFStringRef;
    static kCGImagePropertyTIFFDateTime: CFStringRef;

    static kCGImagePropertyExifDateTimeOriginal: CFStringRef;
    static kCGImagePropertyExifDateTimeDigitized: CFStringRef;
    static kCGImagePropertyExifOffsetTime: CFStringRef;
    static kCGImagePropertyExifOffsetTimeOriginal: CFStringRef;
    static kCGImagePropertyExifOffsetTimeDigitized: CFStringRef;
    static kCGImagePropertyExifSubsecTime: CFStringRef;
    static kCGImagePropertyExifSubsecTimeOriginal: CFStringRef;
    static kCGImagePropertyExifSubsecTimeDigitized: CFStringRef;
    static kCGImagePropertyExifExposureTime: CFStringRef;
    static kCGImagePropertyExifFNumber: CFStringRef;
    static kCGImagePropertyExifISOSpeedRatings: CFStringRef;
    static kCGImagePropertyExifExposureBiasValue: CFStringRef;
    static kCGImagePropertyExifFocalLength: CFStringRef;
    static kCGImagePropertyExifFocalLenIn35mmFilm: CFStringRef;
    static kCGImagePropertyExifExposureProgram: CFStringRef;
    static kCGImagePropertyExifMeteringMode: CFStringRef;
    static kCGImagePropertyExifLightSource: CFStringRef;
    static kCGImagePropertyExifFlash: CFStringRef;
    static kCGImagePropertyExifExposureMode: CFStringRef;
    static kCGImagePropertyExifWhiteBalance: CFStringRef;
    static kCGImagePropertyExifSceneCaptureType: CFStringRef;
    static kCGImagePropertyExifLensMake: CFStringRef;
    static kCGImagePropertyExifLensModel: CFStringRef;
    static kCGImagePropertyExifLensSpecification: CFStringRef;

    static kCGImagePropertyGPSVersion: CFStringRef;
    static kCGImagePropertyGPSLatitudeRef: CFStringRef;
    static kCGImagePropertyGPSLatitude: CFStringRef;
    static kCGImagePropertyGPSLongitudeRef: CFStringRef;
    static kCGImagePropertyGPSLongitude: CFStringRef;
    static kCGImagePropertyGPSAltitudeRef: CFStringRef;
    static kCGImagePropertyGPSAltitude: CFStringRef;
    static kCGImagePropertyGPSTimeStamp: CFStringRef;
    static kCGImagePropertyGPSDateStamp: CFStringRef;

    fn CGImageSourceCreateWithURL(url: CFURLRef, options: CFDictionaryRef) -> CGImageSourceRef;
    fn CGImageSourceGetCount(isrc: CGImageSourceRef) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(
        isrc: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CFDictionaryRef;
    fn CGImageSourceCreateImageAtIndex(
        isrc: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CGImageRef;
    fn CGImageSourceCreateThumbnailAtIndex(
        isrc: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CGImageRef;
}

// ---------------------------------------------------------------------------
// RAII 资源守卫
// ---------------------------------------------------------------------------

struct CfOwned(CFTypeRef);

impl CfOwned {
    fn new(ptr: CFTypeRef) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }

    fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        // SAFETY: `self.0` 由 Create/Copy 族 CF/ImageIO 函数返回且非空，所有权归本守卫。
        unsafe { CFRelease(self.0) };
    }
}

struct CgColorSpaceOwned(CGColorSpaceRef);

impl CgColorSpaceOwned {
    fn from_name(name: CFStringRef) -> Option<Self> {
        // SAFETY: `name` 为 CoreGraphics 全局常量。
        let ptr = unsafe { CGColorSpaceCreateWithName(name) };
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }

    fn as_ptr(&self) -> CGColorSpaceRef {
        self.0
    }
}

impl Drop for CgColorSpaceOwned {
    fn drop(&mut self) {
        // SAFETY: 由 `CGColorSpaceCreateWithName` 创建且非空。
        unsafe { CGColorSpaceRelease(self.0) };
    }
}

struct CgImageOwned(CGImageRef);

impl CgImageOwned {
    fn new(ptr: CGImageRef) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }

    fn as_ptr(&self) -> CGImageRef {
        self.0
    }
}

impl Drop for CgImageOwned {
    fn drop(&mut self) {
        // SAFETY: 由 ImageIO 创建且非空。
        unsafe { CGImageRelease(self.0) };
    }
}

struct CgContextOwned(CGContextRef);

impl CgContextOwned {
    fn new(ptr: CGContextRef) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }

    fn as_ptr(&self) -> CGContextRef {
        self.0
    }
}

impl Drop for CgContextOwned {
    fn drop(&mut self) {
        // SAFETY: 由 `CGBitmapContextCreate` 创建且非空。
        unsafe { CGContextRelease(self.0) };
    }
}

// ---------------------------------------------------------------------------
// CoreFoundation 轻量构造工具
// ---------------------------------------------------------------------------

fn url_for_path(path: &Path) -> Option<CfOwned> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() {
        return None;
    }
    // SAFETY: `bytes` 指向有效 POSIX 路径字节切片，长度为 `bytes.len()`。
    let ptr = unsafe {
        CFURLCreateFromFileSystemRepresentation(
            kCFAllocatorDefault,
            bytes.as_ptr(),
            bytes.len() as CFIndex,
            0,
        )
    };
    CfOwned::new(ptr)
}

fn make_cf_dict(pairs: &[(CFTypeRef, CFTypeRef)]) -> Option<CfOwned> {
    let keys: Vec<*const c_void> = pairs.iter().map(|&(k, _)| k).collect();
    let vals: Vec<*const c_void> = pairs.iter().map(|&(_, v)| v).collect();
    // SAFETY: `keys` 与 `vals` 等长且元素均为有效 CF 对象指针。
    let ptr = unsafe {
        CFDictionaryCreate(
            kCFAllocatorDefault,
            keys.as_ptr(),
            vals.as_ptr(),
            pairs.len() as CFIndex,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    };
    CfOwned::new(ptr)
}

fn make_cf_i32(value: i32) -> Option<CfOwned> {
    // SAFETY: `value` 在栈上有效，按 `kCFNumberSInt32Type` 复制进 CFNumber。
    let ptr = unsafe {
        CFNumberCreate(
            kCFAllocatorDefault,
            K_CF_NUMBER_SINT32_TYPE,
            (&raw const value).cast(),
        )
    };
    CfOwned::new(ptr)
}

// ---------------------------------------------------------------------------
// 魔数识别与主解码路径（纯 ImageIO + CoreGraphics）
// ---------------------------------------------------------------------------

/// 通过 ISO BMFF `ftyp` 盒子识别 HEIC / HEIF 静态图像文件（明确排除 Canon CR3 与 AVIF）。
pub fn is_heif_header(header: &[u8]) -> bool {
    if header.len() < 16 || &header[4..8] != b"ftyp" {
        return false;
    }
    let box_size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if box_size < 16 {
        return false;
    }
    let major = &header[8..12];
    if matches!(major, b"heic" | b"heix" | b"hevc" | b"hevx") {
        return true;
    }
    if matches!(major, b"crx " | b"avif" | b"avis") {
        return false;
    }
    let end = box_size.min(header.len());
    let compat = &header[16..end];
    let mut has_heic = false;
    let mut has_excluded = false;
    for brand in compat.as_chunks::<4>().0 {
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx") {
            has_heic = true;
        } else if matches!(brand, b"crx " | b"avif" | b"avis") {
            has_excluded = true;
        }
    }
    if has_heic {
        return true;
    }
    matches!(major, b"mif1" | b"msf1") && !has_excluded
}

/// 经 macOS 原生 `ImageIO` / `CoreGraphics` 解码 `.heic` / `.heif` 为转正后的 `Rgba8` 或 `Rgba16`。
pub fn decode_file(path: &Path, max_dimension: u32) -> Result<DecodedPhoto, ImportError> {
    let url = url_for_path(path).ok_or_else(|| ImportError::Malformed("无效的文件路径".into()))?;
    // SAFETY: `url` 为有效 CFURLRef。
    let src = CfOwned::new(unsafe { CGImageSourceCreateWithURL(url.as_ptr(), ptr::null()) })
        .ok_or_else(|| ImportError::Malformed("ImageIO 无法打开图像文件".into()))?;
    // SAFETY: `src` 非空。
    if unsafe { CGImageSourceGetCount(src.as_ptr()) } == 0 {
        return Err(ImportError::Malformed("文件不包含有效图像帧".into()));
    }

    // 1. 先读属性检查转正后尺寸与提取 EXIF，超限在像素解码之前拒绝。
    let props =
        CfOwned::new(unsafe { CGImageSourceCopyPropertiesAtIndex(src.as_ptr(), 0, ptr::null()) });
    let (orientation, prop_depth, has_profile_name, exif) = if let Some(props) = &props {
        let p = props.as_ptr();
        // SAFETY: `p` 为有效 CFDictionaryRef。
        let ori = unsafe { dict_u16(p, kCGImagePropertyOrientation) }.unwrap_or(1);
        let prop_w = unsafe { dict_u32(p, kCGImagePropertyPixelWidth) };
        let prop_h = unsafe { dict_u32(p, kCGImagePropertyPixelHeight) };
        if let (Some(w), Some(h)) = (prop_w, prop_h) {
            let expected = oriented_size(Size::new(w, h), ori);
            check_dimensions(expected, max_dimension)?;
        }
        let depth = unsafe { dict_u32(p, kCGImagePropertyDepth) }.unwrap_or(8);
        let has_prof = unsafe { dict_string(p, kCGImagePropertyProfileName).is_some() };
        let exif = unsafe { extract_exif(p) };
        (ori, depth, has_prof, exif)
    } else {
        (1, 8, false, ExifData::default())
    };

    // 2. 解码主图像帧（禁用 ImageIO 内部解码缓存，避免长驻内存）。
    let decode_opts = unsafe { make_cf_dict(&[(kCGImageSourceShouldCache, kCFBooleanFalse)]) }
        .ok_or_else(|| ImportError::Malformed("创建 ImageIO 解码选项失败".into()))?;
    // SAFETY: `src` 与 `decode_opts` 均有效。
    let cg = CgImageOwned::new(unsafe {
        CGImageSourceCreateImageAtIndex(src.as_ptr(), 0, decode_opts.as_ptr())
    })
    .ok_or_else(|| ImportError::Malformed("ImageIO 无法解码 HEIC 图像".into()))?;

    // SAFETY: `cg` 非空。
    let (src_w, src_h, bpc, src_cs) = unsafe {
        (
            CGImageGetWidth(cg.as_ptr()),
            CGImageGetHeight(cg.as_ptr()),
            CGImageGetBitsPerComponent(cg.as_ptr()),
            CGImageGetColorSpace(cg.as_ptr()),
        )
    };
    let stored = Size::new(
        u32::try_from(src_w).unwrap_or(u32::MAX),
        u32::try_from(src_h).unwrap_or(u32::MAX),
    );
    let size = oriented_size(stored, orientation);
    check_dimensions(size, max_dimension)?;

    // 3. 选择目标像素格式与色彩空间：
    //    - 8 位 sRGB / 未标记色域 → 8 位 sRGB（零色彩重量化、半数内存与 GPU 上传）；
    //    - 8 位 Display P3 或其他广色域 → 8 位 Display P3；
    //    - 10 位及以上（如相机 10 位 HLG/PQ HEIC）→ 16 位 Display P3（保留高位深层次）。
    let is_8bit = if bpc > 0 { bpc <= 8 } else { prop_depth <= 8 };
    let src_is_srgb = unsafe { is_named_color_space(src_cs, kCGColorSpaceSRGB) };
    let use_srgb = is_8bit && (src_cs.is_null() || src_is_srgb);

    let (target_cs, color_source, color_space) = if use_srgb {
        let cs = CgColorSpaceOwned::from_name(unsafe { kCGColorSpaceSRGB })
            .ok_or_else(|| ImportError::Malformed("无法创建 sRGB 色彩空间".into()))?;
        if src_cs.is_null() && !has_profile_name {
            (cs, ColorSource::AssumedSrgb, SourceColorSpace::srgb())
        } else {
            let parsed = color_space_from_cg(cs.as_ptr())?;
            (cs, ColorSource::Embedded, parsed)
        }
    } else {
        let cs = CgColorSpaceOwned::from_name(unsafe { kCGColorSpaceDisplayP3 })
            .ok_or_else(|| ImportError::Malformed("无法创建 Display P3 色彩空间".into()))?;
        let parsed = color_space_from_cg(cs.as_ptr())?;
        (cs, ColorSource::Embedded, parsed)
    };

    let (pixel_format, bits_per_component, bitmap_info) = if is_8bit {
        (PixelFormat::Rgba8, 8usize, BITMAP_INFO_RGBA8_NONE_SKIP_LAST)
    } else {
        (PixelFormat::Rgba16, 16usize, BITMAP_INFO_RGBA16_HOST)
    };

    // 4. 在 CGBitmapContext 中单遍完成色域转换与 EXIF 方向转正，直接写入输出缓冲。
    let (out_w, out_h) = (size.width as usize, size.height as usize);
    let row_bytes = out_w
        .checked_mul(pixel_format.bytes_per_pixel())
        .ok_or_else(|| ImportError::Malformed("图像行字节数溢出".into()))?;
    let total_bytes = row_bytes
        .checked_mul(out_h)
        .ok_or_else(|| ImportError::Malformed("图像缓冲大小溢出".into()))?;
    let mut pixels = vec![0u8; total_bytes];

    // SAFETY: `pixels` 在 `ctx` 析构前保持固定地址且长度严格等于 `row_bytes * out_h`。
    let ctx = CgContextOwned::new(unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            out_w,
            out_h,
            bits_per_component,
            row_bytes,
            target_cs.as_ptr(),
            bitmap_info,
        )
    })
    .ok_or_else(|| ImportError::Malformed("无法创建 CoreGraphics 位图上下文".into()))?;

    let rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: src_w as f64,
            height: src_h as f64,
        },
    };
    let transform = quartz_orientation_transform(orientation, src_w as f64, src_h as f64);
    // SAFETY: `ctx` 与 `cg` 均有效；绘制完毕后显式 `drop(ctx)` 再交出 `pixels`。
    unsafe {
        CGContextSetInterpolationQuality(ctx.as_ptr(), K_CG_INTERPOLATION_NONE);
        CGContextConcatCTM(ctx.as_ptr(), transform);
        CGContextDrawImage(ctx.as_ptr(), rect, cg.as_ptr());
    }
    drop(ctx);

    Ok(DecodedPhoto {
        size,
        pixels,
        pixel_format,
        is_8bit,
        color_space,
        color_source,
        exif,
    })
}

/// 为照片条快速提取转正后的 `.heic` / `.heif` 缩略图（直接输出 sRGB BGRA8 字节序，适配 GPUI `RenderImage`）。
pub fn load_thumbnail_bgra(path: &Path, max_side: u32) -> Option<(Vec<u8>, Size)> {
    let url = url_for_path(path)?;
    // SAFETY: `url` 有效。
    let src = CfOwned::new(unsafe { CGImageSourceCreateWithURL(url.as_ptr(), ptr::null()) })?;
    let max_num = make_cf_i32(max_side.max(1) as i32)?;
    let opts = unsafe {
        make_cf_dict(&[
            (
                kCGImageSourceCreateThumbnailFromImageIfAbsent,
                kCFBooleanTrue,
            ),
            (kCGImageSourceThumbnailMaxPixelSize, max_num.as_ptr()),
            (kCGImageSourceCreateThumbnailWithTransform, kCFBooleanTrue),
            (kCGImageSourceShouldCache, kCFBooleanFalse),
        ])
    }?;

    // SAFETY: `src` 与 `opts` 有效。
    let cg = CgImageOwned::new(unsafe {
        CGImageSourceCreateThumbnailAtIndex(src.as_ptr(), 0, opts.as_ptr())
    })?;

    // SAFETY: `cg` 非空。
    let (w, h) = unsafe { (CGImageGetWidth(cg.as_ptr()), CGImageGetHeight(cg.as_ptr())) };
    if w == 0 || h == 0 {
        return None;
    }
    let srgb = CgColorSpaceOwned::from_name(unsafe { kCGColorSpaceSRGB })?;
    let row_bytes = w.checked_mul(4)?;
    let mut bgra = vec![0u8; row_bytes.checked_mul(h)?];
    // SAFETY: `bgra` 生命周期覆盖 `ctx` 使用全程，字节数严格等于 `row_bytes * h`。
    let ctx = CgContextOwned::new(unsafe {
        CGBitmapContextCreate(
            bgra.as_mut_ptr().cast(),
            w,
            h,
            8,
            row_bytes,
            srgb.as_ptr(),
            BITMAP_INFO_BGRA8_PREMUL,
        )
    })?;
    let rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: w as f64,
            height: h as f64,
        },
    };
    // SAFETY: `ctx` 与 `cg` 均有效；绘制完成后先析构 `ctx` 再返回 `bgra`。
    unsafe { CGContextDrawImage(ctx.as_ptr(), rect, cg.as_ptr()) };
    drop(ctx);

    Some((bgra, Size::new(w as u32, h as u32)))
}

// ---------------------------------------------------------------------------
// 尺寸校验、EXIF 方向 Quartz 仿射变换与 ICC 解析（D-14）
// ---------------------------------------------------------------------------

fn oriented_size(stored: Size, orientation: u16) -> Size {
    if matches!(orientation, 5..=8) {
        Size::new(stored.height, stored.width)
    } else {
        stored
    }
}

fn check_dimensions(size: Size, max_dimension: u32) -> Result<(), ImportError> {
    if size.width == 0 || size.height == 0 {
        return Err(ImportError::Malformed(format!(
            "尺寸是 {}×{}",
            size.width, size.height
        )));
    }
    if size.width > max_dimension || size.height > max_dimension {
        return Err(ImportError::TooLarge {
            size,
            max: max_dimension,
        });
    }
    Ok(())
}

/// 将 EXIF 方向 1–8 映射到 Quartz `CGBitmapContext` 坐标系（y 轴向上），与 `spektrum-photo::decode` 逐像素一致。
fn quartz_orientation_transform(orientation: u16, sw: f64, sh: f64) -> CGAffineTransform {
    match orientation {
        2 => CGAffineTransform {
            a: -1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: sw,
            ty: 0.0,
        },
        3 => CGAffineTransform {
            a: -1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            tx: sw,
            ty: sh,
        },
        4 => CGAffineTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            tx: 0.0,
            ty: sh,
        },
        5 => CGAffineTransform {
            a: 0.0,
            b: -1.0,
            c: -1.0,
            d: 0.0,
            tx: sh,
            ty: sw,
        },
        6 => CGAffineTransform {
            a: 0.0,
            b: -1.0,
            c: 1.0,
            d: 0.0,
            tx: 0.0,
            ty: sw,
        },
        7 => CGAffineTransform {
            a: 0.0,
            b: 1.0,
            c: 1.0,
            d: 0.0,
            tx: 0.0,
            ty: 0.0,
        },
        8 => CGAffineTransform {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            tx: sh,
            ty: 0.0,
        },
        _ => CGAffineTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        },
    }
}

unsafe fn is_named_color_space(space: CGColorSpaceRef, expected_name: CFStringRef) -> bool {
    if space.is_null() {
        return false;
    }
    // SAFETY: `space` 非空，`expected_name` 为 CoreGraphics 全局常量。
    unsafe {
        let name = CGColorSpaceGetName(space);
        !name.is_null() && CFEqual(name, expected_name) != 0
    }
}

/// 取出系统色彩空间的 ICC 字节并交给引擎 [`SourceColorSpace::from_icc`] 解析（D-14）。
fn color_space_from_cg(space: CGColorSpaceRef) -> Result<SourceColorSpace, ImportError> {
    // SAFETY: `space` 为有效 CGColorSpaceRef。
    let data = CfOwned::new(unsafe { CGColorSpaceCopyICCData(space) })
        .ok_or_else(|| ImportError::Malformed("无法读取目标色彩空间 ICC 数据".into()))?;
    // SAFETY: `data` 为有效 CFDataRef，长度非负。
    let len = unsafe { CFDataGetLength(data.as_ptr()) };
    if len <= 0 {
        return Err(ImportError::Malformed("目标色彩空间 ICC 数据为空".into()));
    }
    let ptr = unsafe { CFDataGetBytePtr(data.as_ptr()) };
    if ptr.is_null() {
        return Err(ImportError::Malformed("目标色彩空间 ICC 指针为空".into()));
    }
    // SAFETY: `ptr` 指向长度为 `len` 的有效只读字节，在 `data` 存活期间有效。
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    SourceColorSpace::from_icc(bytes).map_err(ImportError::Icc)
}

// ---------------------------------------------------------------------------
// CoreFoundation 字典读取与 EXIF / GPS 提取
// ---------------------------------------------------------------------------

unsafe fn dict_subdict(dict: CFDictionaryRef, key: CFStringRef) -> Option<CFDictionaryRef> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    unsafe {
        let val = CFDictionaryGetValue(dict, key);
        if val.is_null() || CFGetTypeID(val) != CFDictionaryGetTypeID() {
            return None;
        }
        Some(val)
    }
}

unsafe fn cf_to_string(val: CFTypeRef) -> Option<String> {
    // SAFETY: 调用方保证 `val` 为有效 CF 对象（或空指针）。
    unsafe {
        if val.is_null() {
            return None;
        }
        let tid = CFGetTypeID(val);
        if tid == CFStringGetTypeID() {
            let len = CFStringGetLength(val);
            if len <= 0 {
                return None;
            }
            let max_bytes = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
            let mut buf = vec![0u8; max_bytes as usize];
            if CFStringGetCString(
                val,
                buf.as_mut_ptr().cast(),
                max_bytes,
                K_CF_STRING_ENCODING_UTF8,
            ) == 0
            {
                return None;
            }
            let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let s = String::from_utf8_lossy(&buf[..nul]).trim().to_owned();
            return (!s.is_empty()).then_some(s);
        }
        if tid == CFNumberGetTypeID() {
            let mut n = 0.0f64;
            if CFNumberGetValue(val, K_CF_NUMBER_FLOAT64_TYPE, (&raw mut n).cast()) != 0
                && n.is_finite()
            {
                if (n - n.round()).abs() < 1e-6 {
                    return Some(format!("{}", n.round() as i64));
                }
                return Some(format!("{n}"));
            }
        }
        None
    }
}

unsafe fn dict_string(dict: CFDictionaryRef, key: CFStringRef) -> Option<String> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    unsafe { cf_to_string(CFDictionaryGetValue(dict, key)) }
}

unsafe fn cf_to_f64(val: CFTypeRef) -> Option<f64> {
    // SAFETY: 调用方保证 `val` 为有效 CF 对象（或空指针）。
    unsafe {
        if val.is_null() || CFGetTypeID(val) != CFNumberGetTypeID() {
            return None;
        }
        let mut out = 0.0f64;
        if CFNumberGetValue(val, K_CF_NUMBER_FLOAT64_TYPE, (&raw mut out).cast()) != 0
            && out.is_finite()
        {
            Some(out)
        } else {
            None
        }
    }
}

unsafe fn dict_f64(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    unsafe { cf_to_f64(CFDictionaryGetValue(dict, key)) }
}

unsafe fn dict_u32(dict: CFDictionaryRef, key: CFStringRef) -> Option<u32> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    let v = unsafe { dict_f64(dict, key)? };
    (v >= 0.0 && v <= f64::from(u32::MAX)).then_some(v.round() as u32)
}

unsafe fn dict_u16(dict: CFDictionaryRef, key: CFStringRef) -> Option<u16> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    let v = unsafe { dict_f64(dict, key)? };
    (v >= 0.0 && v <= f64::from(u16::MAX)).then_some(v.round() as u16)
}

unsafe fn dict_f64_array(dict: CFDictionaryRef, key: CFStringRef) -> Option<Vec<f64>> {
    // SAFETY: 调用方保证 `dict` 与 `key` 有效。
    unsafe {
        let val = CFDictionaryGetValue(dict, key);
        if val.is_null() || CFGetTypeID(val) != CFArrayGetTypeID() {
            return None;
        }
        let count = CFArrayGetCount(val);
        if count <= 0 {
            return None;
        }
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count {
            out.push(cf_to_f64(CFArrayGetValueAtIndex(val, idx))?);
        }
        Some(out)
    }
}

/// 从 `CGImageSourceCopyPropertiesAtIndex` 返回的属性字典提取完整 [`ExifData`]（含 GPS）。
unsafe fn extract_exif(props: CFDictionaryRef) -> ExifData {
    let mut exif = ExifData::default();

    // SAFETY: 调用方保证 `props` 有效；所有键均为 ImageIO 全局常量。
    unsafe {
        if let Some(tiff) = dict_subdict(props, kCGImagePropertyTIFFDictionary) {
            exif.make = dict_string(tiff, kCGImagePropertyTIFFMake);
            exif.model = dict_string(tiff, kCGImagePropertyTIFFModel);
            exif.artist = dict_string(tiff, kCGImagePropertyTIFFArtist);
            exif.copyright = dict_string(tiff, kCGImagePropertyTIFFCopyright);
            exif.date_time = dict_string(tiff, kCGImagePropertyTIFFDateTime);
        }

        if let Some(ex) = dict_subdict(props, kCGImagePropertyExifDictionary) {
            exif.date_time_original = dict_string(ex, kCGImagePropertyExifDateTimeOriginal);
            exif.create_date = dict_string(ex, kCGImagePropertyExifDateTimeDigitized);
            exif.offset_time = dict_string(ex, kCGImagePropertyExifOffsetTime);
            exif.offset_time_original = dict_string(ex, kCGImagePropertyExifOffsetTimeOriginal);
            exif.offset_time_digitized = dict_string(ex, kCGImagePropertyExifOffsetTimeDigitized);
            exif.sub_sec_time = dict_string(ex, kCGImagePropertyExifSubsecTime);
            exif.sub_sec_time_original = dict_string(ex, kCGImagePropertyExifSubsecTimeOriginal);
            exif.sub_sec_time_digitized = dict_string(ex, kCGImagePropertyExifSubsecTimeDigitized);
            exif.exposure_time =
                dict_f64(ex, kCGImagePropertyExifExposureTime).and_then(f64_to_urational);
            exif.f_number = dict_f64(ex, kCGImagePropertyExifFNumber).and_then(f64_to_urational);
            exif.iso_speed_ratings = dict_f64_array(ex, kCGImagePropertyExifISOSpeedRatings)
                .and_then(|arr| arr.first().copied())
                .filter(|&v| v > 0.0 && v <= f64::from(u16::MAX))
                .map(|v| v.round() as u16);
            exif.exposure_bias =
                dict_f64(ex, kCGImagePropertyExifExposureBiasValue).and_then(f64_to_srational);
            exif.focal_length =
                dict_f64(ex, kCGImagePropertyExifFocalLength).and_then(f64_to_urational);
            exif.focal_length_35mm = dict_u16(ex, kCGImagePropertyExifFocalLenIn35mmFilm);
            exif.exposure_program = dict_u16(ex, kCGImagePropertyExifExposureProgram);
            exif.metering_mode = dict_u16(ex, kCGImagePropertyExifMeteringMode);
            exif.light_source = dict_u16(ex, kCGImagePropertyExifLightSource);
            exif.flash = dict_u16(ex, kCGImagePropertyExifFlash);
            exif.exposure_mode = dict_u16(ex, kCGImagePropertyExifExposureMode);
            exif.white_balance = dict_u16(ex, kCGImagePropertyExifWhiteBalance);
            exif.scene_capture_type = dict_u16(ex, kCGImagePropertyExifSceneCaptureType);
            exif.lens_make = dict_string(ex, kCGImagePropertyExifLensMake);
            exif.lens_model = dict_string(ex, kCGImagePropertyExifLensModel);
            exif.lens_spec =
                dict_f64_array(ex, kCGImagePropertyExifLensSpecification).and_then(|arr| {
                    if arr.len() < 4 {
                        return None;
                    }
                    Some([
                        f64_to_urational(arr[0])?,
                        f64_to_urational(arr[1])?,
                        f64_to_urational(arr[2])?,
                        f64_to_urational(arr[3])?,
                    ])
                });
        }

        if let Some(gps_dict) = dict_subdict(props, kCGImagePropertyGPSDictionary) {
            let mut gps = ExifGps::default();
            let mut any = false;

            if let Some(ver) = dict_f64_array(gps_dict, kCGImagePropertyGPSVersion)
                && ver.len() >= 4
            {
                gps.version_id = Some([
                    ver[0].clamp(0.0, 255.0).round() as u8,
                    ver[1].clamp(0.0, 255.0).round() as u8,
                    ver[2].clamp(0.0, 255.0).round() as u8,
                    ver[3].clamp(0.0, 255.0).round() as u8,
                ]);
                any = true;
            }
            if let Some(s) = dict_string(gps_dict, kCGImagePropertyGPSLatitudeRef) {
                gps.latitude_ref = Some(s);
                any = true;
            }
            if let Some(lat) = dict_f64(gps_dict, kCGImagePropertyGPSLatitude).and_then(deg_to_dms)
            {
                gps.latitude = Some(lat);
                any = true;
            }
            if let Some(s) = dict_string(gps_dict, kCGImagePropertyGPSLongitudeRef) {
                gps.longitude_ref = Some(s);
                any = true;
            }
            if let Some(lon) = dict_f64(gps_dict, kCGImagePropertyGPSLongitude).and_then(deg_to_dms)
            {
                gps.longitude = Some(lon);
                any = true;
            }
            if let Some(alt_ref) = dict_u32(gps_dict, kCGImagePropertyGPSAltitudeRef)
                && alt_ref <= 255
            {
                gps.altitude_ref = Some(alt_ref as u8);
                any = true;
            }
            if let Some(alt) =
                dict_f64(gps_dict, kCGImagePropertyGPSAltitude).and_then(f64_to_urational)
            {
                gps.altitude = Some(alt);
                any = true;
            }
            if let Some(ts) = dict_string(gps_dict, kCGImagePropertyGPSTimeStamp)
                .and_then(|s| parse_gps_timestamp(&s))
            {
                gps.timestamp = Some(ts);
                any = true;
            }
            if let Some(ds) = dict_string(gps_dict, kCGImagePropertyGPSDateStamp) {
                gps.date_stamp = Some(ds);
                any = true;
            }
            if any {
                exif.gps = Some(gps);
            }
        }
    }

    exif
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

fn f64_to_urational(v: f64) -> Option<(u32, u32)> {
    if !v.is_finite() || v <= 0.0 {
        return None;
    }
    if v < 1.0 {
        let inv = 1.0 / v;
        if inv <= 1_000_000.0 && (inv - inv.round()).abs() < 1e-3 * inv.max(1.0) {
            return Some((1, inv.round().max(1.0) as u32));
        }
    }
    for &den in &[1u32, 10, 100, 1_000, 10_000, 1_000_000] {
        let num = v * f64::from(den);
        if num > f64::from(u32::MAX) {
            break;
        }
        if (num - num.round()).abs() < 1e-3 || den == 1_000_000 {
            let n = num.round() as u32;
            if n == 0 {
                return None;
            }
            let g = gcd_u32(n, den);
            return Some((n / g, den / g));
        }
    }
    (v <= f64::from(u32::MAX)).then_some((v.round().max(1.0) as u32, 1))
}

fn f64_to_srational(v: f64) -> Option<(i32, i32)> {
    if !v.is_finite() {
        return None;
    }
    if v.abs() < 1e-6 {
        return Some((0, 1));
    }
    let sign = if v < 0.0 { -1 } else { 1 };
    let (n, d) = f64_to_urational(v.abs())?;
    let ni = i32::try_from(n).ok()?;
    let di = i32::try_from(d).ok()?;
    Some((sign * ni, di))
}

fn deg_to_dms(deg: f64) -> Option<[(u32, u32); 3]> {
    if !deg.is_finite() || deg.abs() > 360.0 {
        return None;
    }
    let abs = deg.abs();
    let mut d = abs.floor() as u32;
    let rem_m = (abs - f64::from(d)) * 60.0;
    let mut m = rem_m.floor() as u32;
    let mut s_scaled = ((rem_m - f64::from(m)) * 60.0 * 10_000.0).round() as u32;
    if s_scaled >= 600_000 {
        s_scaled -= 600_000;
        m += 1;
    }
    if m >= 60 {
        m -= 60;
        d += 1;
    }
    Some([(d, 1), (m, 1), (s_scaled, 10_000)])
}

fn parse_gps_timestamp(s: &str) -> Option<[(u32, u32); 3]> {
    let mut parts = s.trim().split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let sec_f: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() || !sec_f.is_finite() || sec_f < 0.0 {
        return None;
    }
    let s_scaled = (sec_f * 100.0).round() as u32;
    let g = gcd_u32(s_scaled, 100);
    Some([(h, 1), (m, 1), (s_scaled / g, 100 / g)])
}

#[cfg(test)]
pub(crate) mod tests {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use super::{
        BITMAP_INFO_RGBA8_NONE_SKIP_LAST, CFArrayRef, CFDictionaryRef, CFIndex, CFNumberCreate,
        CFNumberRef, CFStringEncoding, CFStringRef, CFTypeRef, CFURLRef, CGBitmapContextCreate,
        CGImageRef, CfOwned, CgColorSpaceOwned, CgContextOwned, CgImageOwned,
        K_CF_NUMBER_FLOAT64_TYPE, K_CF_STRING_ENCODING_UTF8, decode_file, deg_to_dms,
        f64_to_srational, f64_to_urational, is_heif_header, kCFAllocatorDefault,
        kCGColorSpaceDisplayP3, kCGColorSpaceSRGB, kCGImagePropertyExifDictionary,
        kCGImagePropertyExifExposureTime, kCGImagePropertyExifFNumber,
        kCGImagePropertyExifFocalLenIn35mmFilm, kCGImagePropertyExifISOSpeedRatings,
        kCGImagePropertyOrientation, kCGImagePropertyTIFFDictionary, kCGImagePropertyTIFFMake,
        kCGImagePropertyTIFFModel, load_thumbnail_bgra, make_cf_dict, make_cf_i32,
        parse_gps_timestamp, url_for_path,
    };
    use crate::photo::{ColorSource, ImportError, Photo, PixelFormat};
    use spektrum_core::pipeline::Size;

    type CGImageDestinationRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFArrayCreate(
            allocator: *const c_void,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
        fn CFStringCreateWithBytes(
            allocator: *const c_void,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: CFStringEncoding,
            is_external_representation: u8,
        ) -> CFStringRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGBitmapContextCreateImage(ctx: *mut c_void) -> CGImageRef;
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(
            url: CFURLRef,
            uti: CFStringRef,
            count: usize,
            options: CFDictionaryRef,
        ) -> CGImageDestinationRef;
        fn CGImageDestinationAddImage(
            idst: CGImageDestinationRef,
            image: CGImageRef,
            properties: CFDictionaryRef,
        );
        fn CGImageDestinationFinalize(idst: CGImageDestinationRef) -> u8;
    }

    fn make_cf_string(text: &str) -> CfOwned {
        // SAFETY: `text` 为合法 UTF-8 字节序列。
        let ptr = unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                text.as_ptr(),
                text.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        CfOwned::new(ptr).expect("CFStringCreateWithBytes")
    }

    fn make_cf_f64(value: f64) -> CfOwned {
        // SAFETY: `value` 在栈上有效。
        let ptr: CFNumberRef = unsafe {
            CFNumberCreate(
                kCFAllocatorDefault,
                K_CF_NUMBER_FLOAT64_TYPE,
                (&raw const value).cast(),
            )
        };
        CfOwned::new(ptr).expect("CFNumberCreate(f64)")
    }

    fn make_cf_array(items: &[CFTypeRef]) -> CfOwned {
        // SAFETY: `items` 元素均为有效 CF 对象指针。
        let ptr = unsafe {
            CFArrayCreate(
                kCFAllocatorDefault,
                items.as_ptr(),
                items.len() as isize,
                &raw const kCFTypeArrayCallBacks,
            )
        };
        CfOwned::new(ptr).expect("CFArrayCreate")
    }

    /// 用纯 ImageIO `CGImageDestination` 生成测试 `.heic`（零外部进程依赖）。
    pub(crate) fn write_synthetic_heic(dir: &Path, name: &str, orientation: u16) -> PathBuf {
        write_synthetic_heic_in_space(dir, name, orientation, false)
    }

    fn write_synthetic_heic_in_space(
        dir: &Path,
        name: &str,
        orientation: u16,
        use_display_p3: bool,
    ) -> PathBuf {
        let (w, h) = (24usize, 12usize);
        // 24×12 横图四象限：上左红、上右绿、下左蓝、下右白。
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let px = match (x < w / 2, y < h / 2) {
                    (true, true) => [240u8, 20, 20, 255],
                    (false, true) => [20, 240, 20, 255],
                    (true, false) => [20, 20, 240, 255],
                    (false, false) => [240, 240, 240, 255],
                };
                let off = (y * w + x) * 4;
                rgba[off..off + 4].copy_from_slice(&px);
            }
        }

        let cs = CgColorSpaceOwned::from_name(unsafe {
            if use_display_p3 {
                kCGColorSpaceDisplayP3
            } else {
                kCGColorSpaceSRGB
            }
        })
        .expect("创建测试色彩空间");
        let ctx = CgContextOwned::new(unsafe {
            CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                cs.as_ptr(),
                BITMAP_INFO_RGBA8_NONE_SKIP_LAST,
            )
        })
        .expect("CGBitmapContextCreate");
        let cg = CgImageOwned::new(unsafe { CGBitmapContextCreateImage(ctx.as_ptr()) })
            .expect("CGBitmapContextCreateImage");

        let path = dir.join(format!("{name}.heic"));
        let url = url_for_path(&path).expect("CFURL");
        let uti = make_cf_string("public.heic");
        let dst = CfOwned::new(unsafe {
            CGImageDestinationCreateWithURL(url.as_ptr(), uti.as_ptr(), 1, ptr::null())
        })
        .expect("CGImageDestinationCreateWithURL");

        let make_str = make_cf_string("Apple");
        let model_str = make_cf_string("iPhone 16 Pro");
        let tiff_dict = unsafe {
            make_cf_dict(&[
                (kCGImagePropertyTIFFMake, make_str.as_ptr()),
                (kCGImagePropertyTIFFModel, model_str.as_ptr()),
            ])
        }
        .expect("tiff dict");

        let exp_num = make_cf_f64(1.0 / 250.0);
        let fnum = make_cf_f64(1.78);
        let iso_val = make_cf_i32(64).expect("iso");
        let iso_arr = make_cf_array(&[iso_val.as_ptr()]);
        let focal35 = make_cf_i32(24).expect("focal35");
        let exif_dict = unsafe {
            make_cf_dict(&[
                (kCGImagePropertyExifExposureTime, exp_num.as_ptr()),
                (kCGImagePropertyExifFNumber, fnum.as_ptr()),
                (kCGImagePropertyExifISOSpeedRatings, iso_arr.as_ptr()),
                (kCGImagePropertyExifFocalLenIn35mmFilm, focal35.as_ptr()),
            ])
        }
        .expect("exif dict");

        let ori_num = make_cf_i32(i32::from(orientation)).expect("orientation");
        let props = unsafe {
            make_cf_dict(&[
                (kCGImagePropertyOrientation, ori_num.as_ptr()),
                (kCGImagePropertyTIFFDictionary, tiff_dict.as_ptr()),
                (kCGImagePropertyExifDictionary, exif_dict.as_ptr()),
            ])
        }
        .expect("props");

        unsafe {
            CGImageDestinationAddImage(dst.as_ptr(), cg.as_ptr(), props.as_ptr());
            assert_ne!(
                CGImageDestinationFinalize(dst.as_ptr()),
                0,
                "写入合成 HEIC 失败"
            );
        }
        path
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spektrum-macos-heic-{tag}-{unique}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_rgb_u8(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
        let off = (y as usize * width as usize + x as usize) * 4;
        [pixels[off], pixels[off + 1], pixels[off + 2]]
    }

    fn source_coord_ref(
        x_out: usize,
        y_out: usize,
        w: usize,
        h: usize,
        ori: u16,
    ) -> (usize, usize) {
        match ori {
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

    fn expected_quadrant_color(sx: usize, sy: usize, w: usize, h: usize) -> [u8; 3] {
        match (sx < w / 2, sy < h / 2) {
            (true, true) => [240, 20, 20],
            (false, true) => [20, 240, 20],
            (true, false) => [20, 20, 240],
            (false, false) => [240, 240, 240],
        }
    }

    #[test]
    fn is_heif_header_matches_heic_and_excludes_cr3_and_avif() {
        let mut heic = vec![0u8; 24];
        heic[..4].copy_from_slice(&24u32.to_be_bytes());
        heic[4..8].copy_from_slice(b"ftyp");
        heic[8..12].copy_from_slice(b"heic");
        heic[16..20].copy_from_slice(b"mif1");
        assert!(is_heif_header(&heic));

        // mif1 + 兼容品牌 heic
        let mut mif_heic = vec![0u8; 28];
        mif_heic[..4].copy_from_slice(&28u32.to_be_bytes());
        mif_heic[4..8].copy_from_slice(b"ftyp");
        mif_heic[8..12].copy_from_slice(b"mif1");
        mif_heic[16..20].copy_from_slice(b"miaf");
        mif_heic[20..24].copy_from_slice(b"heic");
        assert!(is_heif_header(&mif_heic));

        // Canon CR3（major = "crx "）必须排除
        let mut cr3 = vec![0u8; 24];
        cr3[..4].copy_from_slice(&24u32.to_be_bytes());
        cr3[4..8].copy_from_slice(b"ftyp");
        cr3[8..12].copy_from_slice(b"crx ");
        cr3[16..20].copy_from_slice(b"isom");
        assert!(!is_heif_header(&cr3));

        // AVIF（major = "mif1"，compat 含 "avif"）必须排除
        let mut avif = vec![0u8; 24];
        avif[..4].copy_from_slice(&24u32.to_be_bytes());
        avif[4..8].copy_from_slice(b"ftyp");
        avif[8..12].copy_from_slice(b"mif1");
        avif[16..20].copy_from_slice(b"avif");
        assert!(!is_heif_header(&avif));

        // 普通 JPEG / PNG / 太短数据
        assert!(!is_heif_header(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(!is_heif_header(b"\x89PNG\r\n\x1a\n"));
        assert!(!is_heif_header(&[]));
    }

    #[test]
    fn exif_rational_and_gps_helpers() {
        assert_eq!(f64_to_urational(1.0 / 125.0), Some((1, 125)));
        assert_eq!(f64_to_urational(2.8), Some((14, 5)));
        assert_eq!(f64_to_srational(-0.5), Some((-1, 2)));
        assert_eq!(f64_to_srational(0.0), Some((0, 1)));
        assert_eq!(deg_to_dms(35.5), Some([(35, 1), (30, 1), (0, 10_000)]));
        assert_eq!(
            parse_gps_timestamp("12:34:56.5"),
            Some([(12, 1), (34, 1), (113, 2)])
        );
    }

    #[test]
    fn decodes_synthetic_heic_all_eight_orientations() {
        let dir = temp_dir("orientations");
        for ori in 1u16..=8 {
            let path =
                write_synthetic_heic_in_space(&dir, &format!("ori_{ori}"), ori, ori % 2 == 0);
            let photo = Photo::open(&path, 8192).expect("应能解码合成 HEIC");
            let expected_size = if matches!(ori, 5..=8) {
                Size::new(12, 24)
            } else {
                Size::new(24, 12)
            };
            assert_eq!(photo.size, expected_size, "orientation={ori}");
            assert_eq!(photo.pixel_format, PixelFormat::Rgba8);
            assert!(photo.is_8bit);
            assert_eq!(photo.color_source, ColorSource::Embedded);
            assert_eq!(photo.exif.make.as_deref(), Some("Apple"));
            assert_eq!(photo.exif.model.as_deref(), Some("iPhone 16 Pro"));
            assert_eq!(photo.exif.iso_speed_ratings, Some(64));
            assert_eq!(photo.exif.focal_length_35mm, Some(24));

            // 校验四个象限中心与 spektrum-photo::decode 的转正坐标定义一致（容忍 HEVC 压缩色差）。
            let (ow, oh) = (photo.size.width as usize, photo.size.height as usize);
            for &(qx, qy) in &[
                (ow / 4, oh / 4),
                (ow * 3 / 4, oh / 4),
                (ow / 4, oh * 3 / 4),
                (ow * 3 / 4, oh * 3 / 4),
            ] {
                let (sx, sy) = source_coord_ref(qx, qy, 24, 12, ori);
                let want = expected_quadrant_color(sx, sy, 24, 12);
                let got = sample_rgb_u8(&photo.pixels, photo.size.width, qx as u32, qy as u32);
                for c in 0..3 {
                    let diff = got[c].abs_diff(want[c]);
                    assert!(
                        diff <= 35,
                        "ori={ori} ({qx},{qy}) ch={c}: got={got:?} want={want:?}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_heic_exceeding_max_dimension() {
        let dir = temp_dir("too-large");
        let path = write_synthetic_heic(&dir, "large_ori6", 6);
        let err = decode_file(&path, 16).err().expect("超限时应返回 TooLarge");
        match err {
            ImportError::TooLarge { size, max } => {
                assert_eq!(size, Size::new(12, 24));
                assert_eq!(max, 16);
            }
            other => panic!("期望 TooLarge，实际为 {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_thumbnail_bgra_with_orientation() {
        let dir = temp_dir("thumb");
        let path = write_synthetic_heic(&dir, "thumb_ori6", 6);
        let (bgra, size) = load_thumbnail_bgra(&path, 16).expect("应成功提取 HEIC 缩略图");
        assert!(size.height > size.width);
        assert!(size.height <= 16);
        assert_eq!(bgra.len(), size.width as usize * size.height as usize * 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_jpeg_still_uses_spektrum_photo_path() {
        let dir = temp_dir("plain-jpeg");
        let path = dir.join("plain.jpg");
        let rgb = vec![128u8; 16 * 16 * 3];
        let jpeg = spektrum_photo::encode_jpeg_bytes(
            Size::new(16, 16),
            &rgb,
            spektrum_core::export_encode::ExportSpace::Srgb,
            &crate::photo::ExifData::default(),
            "0.1.0",
            "test",
            None,
        )
        .expect("编码普通 JPEG");
        std::fs::write(&path, jpeg).unwrap();

        let photo = Photo::open(&path, 4096).expect("打开普通 JPEG");
        assert_eq!(photo.pixel_format, PixelFormat::Rgba8);
        assert!(photo.is_8bit);
        assert_eq!(photo.size, Size::new(16, 16));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_real_local_heic_samples_if_present() {
        let samples =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench-out/step1-macos-hdr/samples");
        if !samples.is_dir() {
            return;
        }

        // 1. iPhone 8 位 Display P3 + ori=6 + EXIF + GPS
        let iphone = samples.join("heicdigital_classic_car.heic");
        if iphone.is_file() {
            let p = Photo::open(&iphone, 16384).expect("解码 iPhone HEIC");
            assert_eq!(p.size, Size::new(3024, 4032));
            assert_eq!(p.pixel_format, PixelFormat::Rgba8);
            assert!(p.is_8bit);
            assert_eq!(p.color_source, ColorSource::Embedded);
            assert!(p.exif.make.is_some());
            assert!(p.exif.gps.is_some());
        }

        // 2. Samsung 8 位 sRGB + EXIF 位于文件尾
        let samsung = samples.join("heicdigital_christmas.heic");
        if samsung.is_file() {
            let p = Photo::open(&samsung, 16384).expect("解码 Samsung HEIC");
            assert_eq!(p.size, Size::new(4000, 3000));
            assert_eq!(p.pixel_format, PixelFormat::Rgba8);
            assert!(p.is_8bit);
            assert_eq!(p.color_source, ColorSource::Embedded);
            assert!(p.exif.make.is_some());
        }

        // 3. Sony 10 位 HLG HEIC + ori=8 → 自动提升为 16 位 Display P3
        let sony10 = samples.join("hdr_heic_3_DSC06294.heic");
        if sony10.is_file() {
            let p = Photo::open(&sony10, 16384).expect("解码 Sony 10-bit HEIC");
            assert_eq!(p.size, Size::new(3448, 5168));
            assert_eq!(p.pixel_format, PixelFormat::Rgba16);
            assert!(!p.is_8bit);
            assert_eq!(p.color_source, ColorSource::Embedded);
        }
    }
}
