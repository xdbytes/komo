//! Komo 桌面版的 RAW 解码（IN-01）。只给桌面版用：依赖 rawler（LGPL-2.1，D-20），不进引擎。
//!
//! 外壳只解码（胶片模型规格第 3.1 节，D-24）：
//!
//! 1. 用 rawler 解析 TIFF 结构；解压原始图：无损 JPEG（压缩方式 7）自己解（`ljpeg`，rawler 不认
//!    重启标记），别的压缩方式交给 rawler（不让它做线性化：它的查表带随机抖动）。
//! 2. OpcodeList1（DNG 规范 1.7.1 第 7 章，`opcode`）。
//! 3. 第 5 章：线性化表、黑电平、白电平，裁到有效区（`linearize`）。
//! 4. OpcodeList2。
//!    到这里量出噪声参数（`noise`，规格 `docs/specs/raw-denoise.md` 第 4 节），随照片交给引擎降噪。
//! 5. 拜耳阵列去马赛克（`demosaic`，规格 `docs/specs/demosaic.md`）；LinearRaw 不用。
//! 6. OpcodeList3。
//! 7. 默认裁切，量化成 16 位（`develop`）：0 是黑电平、65535 是白电平，相机原生的 RGB，没有白平衡。
//! 8. 高光恢复（引擎的 `recover_highlights`，输入转换规格 4.6），在传感器方向上做。
//! 9. 方向（TIFF Orientation）。
//!
//! 第 5–9 步可以按行带分给多个 Worker 做，结果逐位相同（`develop`，D-42 补充三）：[`prepare_bytes`] 做到
//! 去马赛克之前，[`PreparedBayer::band_input`] / [`develop_band`] 是一带的输入和计算。
//!
//! 颜色运算一概不做：DNG 的色彩标签原样放进 [`CameraColor`]，由引擎按 DNG 第 6 章换算
//! （`SourceColorSpace::from_camera`）。
//!
//! 例外是照片条缩略图的退路（[`thumbnail_file`] / [`thumbnail_bytes`]）：没有内嵌预览的 RAW 按块合并出小图，
//! 颜色调引擎的 f64 参考实现出 sRGB（`thumbnail`）。
//!
//! 这一版只收：DNG；颜色通道 3 个（2×2 拜耳阵列或 LinearRaw）；整数采样、位深不超过 16；方形像素。
//! 浮点 DNG、四色 CFA、单色 DNG 打不开，说明原因。厂商 RAW 只收方形像素的拜耳数据（`vendor`）。

mod demosaic;
mod develop;
pub mod exif;
mod linearize;
mod ljpeg;
mod noise;
pub mod opcode;
mod output;
mod planes;
mod tags;
mod thumbnail;
mod vendor;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use komo_core::input_transform::{CameraColor, HighlightRecovery};
use komo_core::raw_denoise::RawNoise;
use rawler::decoders::plain_image_from_ifd;
use rawler::formats::tiff::{GenericTiffReader, IFD, Value, reader::TiffReader};
use rawler::rawimage::RawImageData;
use rawler::rawsource::RawSource;

pub use demosaic::DEMOSAIC_HALO;
pub use develop::{
    DevelopedBand, MIN_BAND_ROWS, OrientedBlock, PhotoInfo, Prepared, PreparedBayer, develop_band,
};
pub use exif::{RawExif, RawExifGps};
use opcode::{Skipped, Stage};
use planes::Planes;
use tags::{Layout, Mosaic};
pub use thumbnail::{Thumbnail, thumbnail_bytes, thumbnail_file};

/// 解码好的 RAW（DNG 或 6 品牌主流拜耳 RAW）：交给引擎的像素、相机色彩标签和原图 EXIF。
pub struct RawPhoto {
    pub width: u32,
    pub height: u32,
    /// R、G、B、A 交错的 16 位码值（本机字节序），每像素 8 字节，行优先，没有行间填充。
    /// 相机原生的线性 RGB，没有白平衡；0 是黑电平，65535 是白电平。已做过高光恢复：A 是分母，没改动的像素是
    /// 65535（输入转换规格第 2 节、4.6.5）。
    pub pixels: Vec<u8>,
    /// DNG / RAW 的相机色彩标签，原样。
    pub camera: CameraColor,
    /// 跳过没执行的可选操作（仅 DNG）。
    pub skipped: Vec<Skipped>,
    /// 相机的厂商和型号，日志用。
    pub camera_name: String,
    /// 从原文件提取的 EXIF 元数据（供导出透传，OUT-01）。
    pub exif: RawExif,
    /// 高光恢复的参数和改动的像素数（日志用）；没有要恢复的、或色彩标签算不出相机白时是 `None`。
    pub highlights: Option<HighlightRecovery>,
    /// 从 CFA 上量出的噪声参数：外壳上传像素之后交给引擎降噪（`komo_core::raw_denoise`）。LinearRaw、色彩标签
    /// 算不出相机白、整幅都不能用来估计时是 `None`，不降噪。
    pub noise: Option<RawNoise>,
}

/// 内存字节流是不是 DNG：TIFF 文件头、IFD 0 里有 DNGVersion 标签。
pub fn is_dng_bytes(bytes: &[u8]) -> bool {
    sniff_dng(&mut Cursor::new(bytes)).unwrap_or(false)
}

/// 内存字节流与文件名是不是应交给 `komo-raw` 处理的 RAW（DNG、6 品牌主流 RAW 或已知不支持 RAW 扩展名）。
pub fn is_raw_bytes(bytes: &[u8], file_name: &str) -> bool {
    if is_dng_bytes(bytes) {
        return true;
    }
    let Some(ext) = Path::new(file_name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    vendor::SUPPORTED_VENDOR_EXTS.contains(&lower.as_str())
        || vendor::UNSUPPORTED_RAW_EXTS.contains(&lower.as_str())
}

/// 文件是不是 DNG：TIFF 文件头、IFD 0 里有 DNGVersion 标签。只读文件头和 IFD 0，不读整个文件。
pub fn is_dng_file(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    Ok(sniff_dng(&mut file).unwrap_or(false))
}

/// 文件是不是应交给 `komo-raw` 处理的 RAW（DNG、6 品牌主流 RAW 或需给出清晰提示的已知 RAW 扩展名）。
pub fn is_raw_file(path: &Path) -> io::Result<bool> {
    if is_dng_file(path)? {
        return Ok(true);
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Ok(false);
    };
    let lower = ext.to_ascii_lowercase();
    Ok(vendor::SUPPORTED_VENDOR_EXTS.contains(&lower.as_str())
        || vendor::UNSUPPORTED_RAW_EXTS.contains(&lower.as_str()))
}

fn sniff_dng<R: Read + Seek>(reader: &mut R) -> io::Result<bool> {
    let mut header = [0u8; 8];
    reader.read_exact(&mut header)?;
    let big = match &header[..4] {
        [b'I', b'I', 42, 0] => false,
        [b'M', b'M', 0, 42] => true,
        _ => return Ok(false),
    };
    let u16_of = |b: [u8; 2]| {
        if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }
    };
    let u32_of = |b: [u8; 4]| {
        if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    };
    let offset = u32_of(header[4..8].try_into().expect("4 字节"));
    reader.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut count = [0u8; 2];
    reader.read_exact(&mut count)?;
    let count = usize::from(u16_of(count));
    let mut entries = vec![0u8; count * 12];
    reader.read_exact(&mut entries)?;
    Ok(entries
        .as_chunks::<12>()
        .0
        .iter()
        .any(|entry| u16_of([entry[0], entry[1]]) == tags::DNG_VERSION))
}

/// 打开一个 RAW 文件（DNG 或 6 品牌主流拜耳 RAW：CR2/CR3、NEF/NRW、ARW、RW2、ORF/ORI、PEF）。
/// `max_dimension` 是 GPU 纹理宽高的上限，输出超过就打不开。
pub fn decode_file(path: &Path, max_dimension: u32) -> Result<RawPhoto, RawError> {
    prepare_file(path, max_dimension)?.develop()
}

/// 从内存字节流解码 RAW（DNG 或 6 品牌主流拜耳 RAW），供 Web 端 WASM 与测试直接调用（D-42）。
///
/// 内部走 `RawSource::new_from_slice` + `Cursor::new(bytes)` 的 `sniff_dng` 探测 + `file_name` 取扩展名，
/// 与 [`decode_file`] 共享同一条解码、线性化、去马赛克与输出链路。
pub fn decode_bytes(
    bytes: &[u8],
    file_name: &str,
    max_dimension: u32,
) -> Result<RawPhoto, RawError> {
    prepare_bytes(bytes, file_name, max_dimension)?.develop()
}

/// [`decode_file`] 做到去马赛克之前（拜耳图可以再分带，见 [`Prepared`]）。
pub fn prepare_file(path: &Path, max_dimension: u32) -> Result<Prepared, RawError> {
    let dng = is_dng_file(path).map_err(RawError::Io)?;
    let source = RawSource::new(path).map_err(RawError::Io)?;
    if dng {
        prepare_dng(&source, max_dimension)
    } else {
        vendor::prepare_vendor_raw(path, &source, max_dimension)
    }
}

/// [`decode_bytes`] 做到去马赛克之前（拜耳图可以再分带，见 [`Prepared`]）。
pub fn prepare_bytes(
    bytes: &[u8],
    file_name: &str,
    max_dimension: u32,
) -> Result<Prepared, RawError> {
    let dng = is_dng_bytes(bytes);
    let source = RawSource::new_from_slice(bytes);
    if dng {
        prepare_dng(&source, max_dimension)
    } else {
        vendor::prepare_vendor_raw_with_name(file_name, &source, max_dimension)
    }
}

/// 解码内存里的 DNG（[`decode_file`] 的 DNG 主体，测试也用）。
pub fn decode(source: &RawSource, max_dimension: u32) -> Result<RawPhoto, RawError> {
    prepare_dng(source, max_dimension)?.develop()
}

pub(crate) fn prepare_dng(source: &RawSource, max_dimension: u32) -> Result<Prepared, RawError> {
    prepare_dng_with(source, max_dimension, true)
}

/// 生成引擎测试数据用：和 [`decode_file`] 一样，只是不做高光恢复（`fixtures` 要恢复之前的码值）。
#[cfg(test)]
pub(crate) fn decode_file_unrecovered(
    path: &Path,
    max_dimension: u32,
) -> Result<RawPhoto, RawError> {
    let source = RawSource::new(path).map_err(RawError::Io)?;
    let prepared = if is_dng_file(path).map_err(RawError::Io)? {
        prepare_dng_with(&source, max_dimension, false)?
    } else {
        vendor::prepare_vendor_raw(path, &source, max_dimension)?
    };
    prepared.develop_with(false)
}

/// 第 1–4 步做完的 DNG：解压、OpcodeList1、第 5 章线性化、OpcodeList2（缩略图也从这里接着做，`thumbnail`）。
pub(crate) struct DngStageTwo {
    /// OpcodeList2 之后的图：拜耳阵列是单平面，LinearRaw 是三平面。
    pub image: Planes,
    pub layout: Layout,
    /// OpcodeList2 的 TrimBounds 裁掉的左、上边。
    pub trim: [usize; 2],
    pub orientation: Orientation,
    pub info: PhotoInfo,
}

pub(crate) fn dng_stage_two(
    source: &RawSource,
    max_dimension: u32,
) -> Result<DngStageTwo, RawError> {
    let tiff = GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[])
        .map_err(|error| RawError::Malformed(error.to_string()))?;
    let root = tiff.root_ifd();
    if !root.entries.contains_key(&tags::DNG_VERSION) {
        return Err(RawError::NotDng);
    }
    let raw_ifd = find_raw_ifd(root).ok_or_else(|| {
        RawError::Malformed("找不到主图（NewSubFileType 0 的 CFA 或 LinearRaw 图）".into())
    })?;
    let layout = Layout::read(raw_ifd)?;
    let camera = tags::camera_color(root)?;
    // 输出尺寸（默认裁切、方向）在解压之前查。
    let orientation = Orientation::from_code(tags::uint(root, tags::ORIENTATION).unwrap_or(1));
    let [_, _, crop_width, crop_height] = layout.default_crop();
    let (out_width, out_height) = orientation.output_size(crop_width, crop_height);
    if out_width > max_dimension as usize || out_height > max_dimension as usize {
        return Err(RawError::TooLarge {
            width: out_width as u32,
            height: out_height as u32,
            max: max_dimension,
        });
    }

    // 每一步的结果替换上一步的，旧的马上释放：4800 万像素的三平面 f32 图一份约 580 MB。
    let mut skipped = Vec::new();
    let mut trim = [0usize; 2];
    let linear = {
        let mut stage1 = decompress(raw_ifd, source, &layout, tags::old_16bit_ljpeg(root))?;
        if let Some(list) = &layout.opcode_lists[0] {
            opcode::apply_list(&mut stage1, list, Stage::One, &mut trim, &mut skipped)?;
            if trim != [0, 0] || stage1.width != layout.width || stage1.height != layout.height {
                // OpcodeList1 里的 TrimBounds 会让第 5 章的有效区、黑电平图案的原点都对不上。
                return Err(RawError::Unsupported(Unsupported::RequiredOpcode {
                    list: 1,
                    id: opcode::id::TRIM_BOUNDS,
                }));
            }
        }
        linearize::linearize(&stage1, &layout)?
    };
    let mut stage2 = linear;
    if let Some(list) = &layout.opcode_lists[1] {
        opcode::apply_list(&mut stage2, list, Stage::Two, &mut trim, &mut skipped)?;
    }
    let info = PhotoInfo {
        camera,
        skipped,
        camera_name: tags::camera_name(root),
        exif: exif::from_dng_ifd(root),
        noise: None,
    };
    Ok(DngStageTwo {
        image: stage2,
        layout,
        trim,
        orientation,
        info,
    })
}

/// `recover` 只管 OpcodeList3 / LinearRaw 在这里就解完的那条路（见 [`develop::develop_image`]）。
fn prepare_dng_with(
    source: &RawSource,
    max_dimension: u32,
    recover: bool,
) -> Result<Prepared, RawError> {
    let DngStageTwo {
        image: stage2,
        layout,
        mut trim,
        orientation,
        mut info,
    } = dng_stage_two(source, max_dimension)?;
    if let Mosaic::Cfa(pattern) = layout.mosaic {
        let white = develop::camera_white(&info.camera);
        info.noise = noise::measure(&stage2, pattern, &layout, white);
    }
    // 去马赛克之后没有操作，或只有逐点的暗角校正（空的 OpcodeList3 也算没有）：可以分带（D-42 补充三
    // 第 4 条，2026-12-04 修订）。
    let row_local = match &layout.opcode_lists[2] {
        None => Some(Vec::new()),
        Some(bytes) => opcode::row_local_stage3(bytes)?,
    };
    if let (Mosaic::Cfa(pattern), Some(stage3)) = (&layout.mosaic, row_local) {
        return Ok(Prepared::Bayer(
            PreparedBayer::new(
                stage2,
                *pattern,
                trim,
                layout.default_crop(),
                orientation,
                info,
            )
            .with_stage3(stage3),
        ));
    }
    let mut image = match layout.mosaic {
        Mosaic::Cfa(pattern) => {
            let white = develop::demosaic_white(develop::camera_white(&info.camera));
            demosaic::demosaic(stage2, pattern, trim, white)?
        }
        Mosaic::Linear => stage2,
    };
    if let Some(list) = &layout.opcode_lists[2] {
        opcode::apply_list(&mut image, list, Stage::Three, &mut trim, &mut info.skipped)?;
    }
    let crop = develop::Crop::resolve(&image, layout.default_crop(), trim);
    Ok(Prepared::Finished(develop::develop_image(
        image,
        crop,
        orientation,
        info,
        recover,
    )))
}

/// 主图：NewSubFileType 是 0（没有这个标签也算 0），PhotometricInterpretation 是 CFA 或
/// LinearRaw。按 IFD 0、它的 SubIFD、IFD 链的顺序找。DNG 1.6 起的增强图、深度图、语义蒙版
/// 的 NewSubFileType 都不是 0，不会被选中。
fn find_raw_ifd(root: &IFD) -> Option<&IFD> {
    fn is_main(ifd: &IFD) -> bool {
        tags::uint(ifd, tags::NEW_SUBFILE_TYPE).unwrap_or(0) == 0
            && matches!(
                tags::uint(ifd, tags::PHOTOMETRIC).map(|p| p as u32),
                Some(tags::PHOTOMETRIC_CFA | tags::PHOTOMETRIC_LINEAR_RAW)
            )
    }
    fn search(ifd: &IFD) -> Option<&IFD> {
        if is_main(ifd) {
            return Some(ifd);
        }
        ifd.sub
            .get(&tags::SUB_IFDS)
            .into_iter()
            .flatten()
            .find_map(search)
    }
    search(root).or_else(|| root.chain.iter().find_map(search))
}

/// 解压原始图。无损 JPEG 自己解（`old_16bit`：DNG 1.1 以前的 16 位差值写法）；别的交给 rawler，
/// 不让它做线性化（去掉 LinearizationTable 标签再交给它）。rawler 遇到不支持的写法有时会 panic
/// （`todo!()`），这里接住，当成解码失败。
fn decompress(
    ifd: &IFD,
    source: &RawSource,
    layout: &Layout,
    old_16bit: bool,
) -> Result<Planes, RawError> {
    let data = if layout.compression == tags::COMPRESSION_JPEG {
        ljpeg::decode_ifd(ifd, source, layout, old_16bit)?
    } else {
        decompress_rawler(ifd, source, layout)?
    };
    let expected = layout.width * layout.height * layout.samples;
    if data.len() != expected {
        return Err(RawError::Malformed(format!(
            "解压出 {} 个采样，应有 {expected} 个",
            data.len()
        )));
    }
    Ok(Planes {
        width: layout.width,
        height: layout.height,
        planes: layout.samples,
        data: data.into_iter().map(f32::from).collect(),
    })
}

fn decompress_rawler(ifd: &IFD, source: &RawSource, layout: &Layout) -> Result<Vec<u16>, RawError> {
    let mut ifd = ifd.clone();
    ifd.entries.remove(&tags::LINEARIZATION_TABLE);
    if layout.compression == tags::COMPRESSION_NONE {
        extend_short_strips(&mut ifd, layout, source.buf().len() as u64);
    }
    let decoded = panic::catch_unwind(AssertUnwindSafe(|| plain_image_from_ifd(&ifd, source)))
        .map_err(|payload| {
            let text = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            RawError::Malformed(format!("rawler 解码时出错：{text}"))
        })?
        .map_err(|error| RawError::Malformed(error.to_string()))?;
    match decoded {
        RawImageData::Integer(data) => Ok(data),
        RawImageData::Float(_) => Err(RawError::Unsupported(Unsupported::FloatingPoint)),
    }
}

/// 不压缩的条带，大小由尺寸和位深定死。有的文件把 StripByteCounts 写小了（大疆 Mavic 3 的哈苏
/// L2D-20c 按有效区的 5280 列算，数据是 5376 列，是完整的），rawler 按标签截断就读不出来。数据确实在
/// 文件里、不和下一条重叠时，把标签改成实际的大小；文件里字节不够的不改，照旧报错。
fn extend_short_strips(ifd: &mut IFD, layout: &Layout, file_len: u64) {
    let uints = |tag: u16| -> Option<Vec<u64>> {
        Some(
            tags::numbers_of(ifd, tag)?
                .into_iter()
                .map(|v| v as u64)
                .collect(),
        )
    };
    let (Some(offsets), Some(mut counts)) =
        (uints(tags::STRIP_OFFSETS), uints(tags::STRIP_BYTE_COUNTS))
    else {
        return;
    };
    if offsets.len() != counts.len() {
        return;
    }
    let height = layout.height as u64;
    let rows_per_strip = tags::uint(ifd, tags::ROWS_PER_STRIP)
        .unwrap_or(height)
        .clamp(1, height);
    let row_bits = layout.width as u64 * layout.samples as u64 * u64::from(layout.bits);
    let mut extended = false;
    for (index, count) in counts.iter_mut().enumerate() {
        let rows = height
            .saturating_sub(index as u64 * rows_per_strip)
            .min(rows_per_strip);
        let need = (rows * row_bits).div_ceil(8);
        let start = offsets[index];
        // 后面最近的一条从哪开始（条带不一定按顺序放），没有就是文件末尾。
        let limit = offsets.iter().filter(|&&other| other > start).fold(
            file_len.saturating_sub(u64::from(ifd.base)),
            |limit, &other| limit.min(other),
        );
        if *count < need && start + need <= limit {
            log::warn!("不压缩的第 {index} 条标称 {count} 字节，实际 {need} 字节，按实际大小读");
            *count = need;
            extended = true;
        }
    }
    if extended && let Some(entry) = ifd.entries.get_mut(&tags::STRIP_BYTE_COUNTS) {
        entry.value = Value::Long(counts.into_iter().map(|count| count as u32).collect());
    }
}

/// TIFF 的 Orientation（1–8），描述存储的第 0 行、第 0 列在画面上的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Orientation(u8);

impl Orientation {
    pub(crate) fn from_code(code: u64) -> Self {
        // 不认识的值按 1（正常）处理，和多数软件一样。
        Self(if (1..=8).contains(&code) {
            code as u8
        } else {
            1
        })
    }

    /// 5–8 要转 90°，宽高互换。
    pub fn transposes(self) -> bool {
        self.0 >= 5
    }

    pub(crate) fn output_size(self, width: usize, height: usize) -> (usize, usize) {
        if self.transposes() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// 输出 (x, y) 对应存储的哪个像素（宽高是存储的）。
    pub fn source(self, x: usize, y: usize, width: usize, height: usize) -> (usize, usize) {
        let (w, h) = (width - 1, height - 1);
        match self.0 {
            2 => (w - x, y),
            3 => (w - x, h - y),
            4 => (x, h - y),
            5 => (y, x),
            6 => (y, h - x),
            7 => (w - y, h - x),
            8 => (w - y, x),
            _ => (x, y),
        }
    }
}

/// RAW 打不开的原因。
#[derive(Debug)]
pub enum RawError {
    /// 读文件出错。
    Io(io::Error),
    /// 是 TIFF，但不是 DNG（没有 DNGVersion）。
    NotDng,
    /// 文件损坏或写法不对，带说明。
    Malformed(String),
    /// 这一版不支持的写法。
    Unsupported(Unsupported),
    /// 输出的宽或高超过 GPU 纹理上限。
    TooLarge { width: u32, height: u32, max: u32 },
}

/// 不支持的写法。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// 浮点 DNG（M3 先不支持，胶片模型规格第 3.1 节）。
    FloatingPoint,
    /// 颜色通道不是 3 个（四色 CFA、单色）。
    ColorChannels(u32),
    /// CFA 图案不是 2×2 的 RGB 拜耳阵列。
    CfaPattern(String),
    /// CFALayout 不是 1（方格排列）。
    CfaLayout(u32),
    /// PhotometricInterpretation 不是 CFA 或 LinearRaw。
    Photometric(u32),
    /// 位深超过 16。
    BitDepth(u32),
    /// 分平面存放（PlanarConfiguration = 2）。
    Planar,
    /// 非方形像素（DNG 的 DefaultScale 不是 1，或 rawler 的机型表里记着比例，如尼康 D1X）。
    NonSquarePixels,
    /// 必需的（不是可选的）OpcodeList 操作本程序做不了。
    RequiredOpcode { list: u8, id: u32 },
    /// 分块或交错存放（SubTileBlockSize、RowInterleaveFactor、ColumnInterleaveFactor）。
    Interleaved,
    /// 现在还不支持的相机 RAW 格式（如富士 RAF/X-Trans），建议转线性 DNG。
    CameraFormat(String),
    /// 6 品牌中尚未支持的特定机型或压缩子格式（如尼康 HE/HE*），建议转线性 DNG。
    CameraSubformat { camera: String, detail: String },
    /// 厂商 RAW 里不是拜耳数据的：佳能 sRAW / mRAW、尼康 sNEF、索尼小尺寸 RAW。机内已经合并、去过
    /// 马赛克，现在还不支持（D-20），按需排期（路线图）。
    ReducedRaw { camera: String },
}

impl fmt::Display for RawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "读文件出错：{error}"),
            Self::NotDng => write!(f, "不是 DNG 文件"),
            Self::Malformed(detail) => write!(f, "RAW 文件解不开（损坏，或写法不支持）：{detail}"),
            Self::Unsupported(what) => write!(f, "{what}"),
            Self::TooLarge { width, height, max } => {
                write!(f, "照片 {width}×{height} 超过 GPU 的上限 {max}")
            }
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FloatingPoint => write!(f, "浮点 RAW 还不支持"),
            Self::ColorChannels(n) => write!(f, "只支持 3 个颜色通道的 RAW，这张有 {n} 个"),
            Self::CfaPattern(pattern) => write!(
                f,
                "只支持 2×2 RGB 拜耳阵列与 6×6 富士 X-Trans 阵列，这张是 {pattern}"
            ),
            Self::CfaLayout(layout) => write!(f, "CFALayout {layout} 还不支持"),
            Self::Photometric(value) => write!(f, "PhotometricInterpretation {value} 还不支持"),
            Self::BitDepth(bits) => write!(f, "{bits} 位的原始数据还不支持"),
            Self::Planar => write!(f, "分平面存放的 DNG 还不支持"),
            Self::NonSquarePixels => write!(f, "非方形像素的 RAW 还不支持"),
            Self::RequiredOpcode { list, id } => {
                write!(f, "OpcodeList{list} 里有必需的操作 {id}，本程序还做不了")
            }
            Self::Interleaved => write!(f, "分块或交错存放的原始图还不支持"),
            Self::CameraFormat(format) => write!(
                f,
                "暂不支持 {format} 格式的 RAW，请先用 Adobe DNG Converter 转换为线性 DNG"
            ),
            Self::CameraSubformat { camera, detail } => write!(
                f,
                "暂不支持此 RAW 子格式（{camera}：{detail}），请先用 Adobe DNG Converter 转换为线性 DNG"
            ),
            Self::ReducedRaw { camera } => write!(
                f,
                "这张 {camera} 的照片是机内缩小的 RAW（如 sRAW、mRAW、sNEF），不是拜耳数据，还不支持"
            ),
        }
    }
}

impl std::error::Error for RawError {}
