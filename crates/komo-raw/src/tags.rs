//! 读 DNG 的标签：原始图的布局（第 5 章要的）和相机色彩标签（第 6 章，原样交给引擎）。
//!
//! 标签号照 DNG 规范 1.7.1 第 4 章和 TIFF/EP，写成数字，和规范对得上。

use komo_core::input_transform::reference::Mat3;
use komo_core::input_transform::{CameraColor, Illuminant};
use rawler::formats::tiff::{Entry, IFD, Value};

use crate::demosaic::CfaPattern;
use crate::demosaic::xtrans;
use crate::{RawError, Unsupported};

pub(crate) const NEW_SUBFILE_TYPE: u16 = 254;
pub(crate) const IMAGE_WIDTH: u16 = 256;
pub(crate) const IMAGE_LENGTH: u16 = 257;
pub(crate) const BITS_PER_SAMPLE: u16 = 258;
pub(crate) const COMPRESSION: u16 = 259;
pub(crate) const PHOTOMETRIC: u16 = 262;
pub(crate) const MAKE: u16 = 271;
pub(crate) const MODEL: u16 = 272;
pub(crate) const STRIP_OFFSETS: u16 = 273;
pub(crate) const ORIENTATION: u16 = 274;
pub(crate) const SAMPLES_PER_PIXEL: u16 = 277;
pub(crate) const ROWS_PER_STRIP: u16 = 278;
pub(crate) const STRIP_BYTE_COUNTS: u16 = 279;
pub(crate) const PLANAR_CONFIGURATION: u16 = 284;
pub(crate) const TILE_WIDTH: u16 = 322;
pub(crate) const TILE_LENGTH: u16 = 323;
pub(crate) const TILE_OFFSETS: u16 = 324;
pub(crate) const TILE_BYTE_COUNTS: u16 = 325;
pub(crate) const SUB_IFDS: u16 = 330;
pub(crate) const SAMPLE_FORMAT: u16 = 339;
pub(crate) const CFA_REPEAT_PATTERN_DIM: u16 = 33421;
pub(crate) const CFA_PATTERN: u16 = 33422;
pub(crate) const DNG_VERSION: u16 = 50706;
pub(crate) const CFA_PLANE_COLOR: u16 = 50710;
pub(crate) const CFA_LAYOUT: u16 = 50711;
pub(crate) const LINEARIZATION_TABLE: u16 = 50712;
pub(crate) const BLACK_LEVEL_REPEAT_DIM: u16 = 50713;
pub(crate) const BLACK_LEVEL: u16 = 50714;
pub(crate) const BLACK_LEVEL_DELTA_H: u16 = 50715;
pub(crate) const BLACK_LEVEL_DELTA_V: u16 = 50716;
pub(crate) const WHITE_LEVEL: u16 = 50717;
pub(crate) const DEFAULT_SCALE: u16 = 50718;
pub(crate) const DEFAULT_CROP_ORIGIN: u16 = 50719;
pub(crate) const DEFAULT_CROP_SIZE: u16 = 50720;
pub(crate) const COLOR_MATRIX: [u16; 2] = [50721, 50722];
pub(crate) const CAMERA_CALIBRATION: [u16; 2] = [50723, 50724];
pub(crate) const ANALOG_BALANCE: u16 = 50727;
pub(crate) const AS_SHOT_NEUTRAL: u16 = 50728;
pub(crate) const AS_SHOT_WHITE_XY: u16 = 50729;
pub(crate) const BASELINE_EXPOSURE: u16 = 50730;
pub(crate) const CALIBRATION_ILLUMINANT: [u16; 2] = [50778, 50779];
pub(crate) const ACTIVE_AREA: u16 = 50829;
pub(crate) const CAMERA_CALIBRATION_SIGNATURE: u16 = 50931;
pub(crate) const PROFILE_CALIBRATION_SIGNATURE: u16 = 50932;
pub(crate) const PROFILE_HUE_SAT_MAP_DATA: [u16; 2] = [50938, 50939];
pub(crate) const FORWARD_MATRIX: [u16; 2] = [50964, 50965];
pub(crate) const SUB_TILE_BLOCK_SIZE: u16 = 50974;
pub(crate) const ROW_INTERLEAVE_FACTOR: u16 = 50975;
pub(crate) const PROFILE_LOOK_TABLE_DATA: u16 = 50982;
pub(crate) const OPCODE_LIST: [u16; 3] = [51008, 51009, 51022];
pub(crate) const BASELINE_EXPOSURE_OFFSET: u16 = 51109;
pub(crate) const ILLUMINANT_DATA: [u16; 2] = [52533, 52534];
pub(crate) const PROFILE_HUE_SAT_MAP_DATA_3: u16 = 52538;
pub(crate) const COLUMN_INTERLEAVE_FACTOR: u16 = 52547;

/// Compression 1：不压缩。
pub(crate) const COMPRESSION_NONE: u32 = 1;

/// Compression 7：JPEG。原始图（CFA、LinearRaw）用它时是无损 JPEG（DNG 规范第 21 页）。
pub(crate) const COMPRESSION_JPEG: u32 = 7;

/// PhotometricInterpretation 的两个原始图取值。
pub(crate) const PHOTOMETRIC_CFA: u32 = 32803;
pub(crate) const PHOTOMETRIC_LINEAR_RAW: u32 = 34892;

pub(crate) fn entry(ifd: &IFD, tag: u16) -> Option<&Entry> {
    ifd.entries.get(&tag)
}

/// 标签的全部数值，按 f64 读。有理数按分子 / 分母算（分母是 0 时得到非有限数，留给调用方判断）。
/// 不是数值类型的（ASCII、UNDEFINED）返回 `None`。
pub(crate) fn numbers(entry: &Entry) -> Option<Vec<f64>> {
    Some(match &entry.value {
        Value::Byte(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::Short(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::Long(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::SByte(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::SShort(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::SLong(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::Rational(values) => values
            .iter()
            .map(|v| f64::from(v.n) / f64::from(v.d))
            .collect(),
        Value::SRational(values) => values
            .iter()
            .map(|v| f64::from(v.n) / f64::from(v.d))
            .collect(),
        Value::Float(values) => values.iter().map(|&v| f64::from(v)).collect(),
        Value::Double(values) => values.clone(),
        _ => return None,
    })
}

pub(crate) fn numbers_of(ifd: &IFD, tag: u16) -> Option<Vec<f64>> {
    entry(ifd, tag).and_then(numbers)
}

/// 标签的第一个数，按无符号整数读。
pub(crate) fn uint(ifd: &IFD, tag: u16) -> Option<u64> {
    let value = *numbers_of(ifd, tag)?.first()?;
    (value.is_finite() && value >= 0.0 && value.fract() == 0.0).then_some(value as u64)
}

pub(crate) fn ascii_str(ifd: &IFD, tag: u16) -> Option<String> {
    ascii(ifd, tag)
}

fn ascii(ifd: &IFD, tag: u16) -> Option<String> {
    match &entry(ifd, tag)?.value {
        Value::Ascii(text) => text.first().map(|s| s.trim_end_matches('\0').to_string()),
        // 有的写法把签名存成 BYTE。
        Value::Byte(bytes) | Value::Undefined(bytes) => Some(
            String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_string(),
        ),
        _ => None,
    }
}

/// UNDEFINED / BYTE 类型的原始字节（OpcodeList、IlluminantData）。
pub(crate) fn bytes(ifd: &IFD, tag: u16) -> Option<&[u8]> {
    match &entry(ifd, tag)?.value {
        Value::Undefined(bytes) | Value::Byte(bytes) => Some(bytes),
        _ => None,
    }
}

fn malformed(text: impl Into<String>) -> RawError {
    RawError::Malformed(text.into())
}

/// DNGVersion 早于 1.1.0.0：无损 JPEG 的差值类别 16 后面还跟 16 位（规范第 123 页，兼容问题 2）。
pub(crate) fn old_16bit_ljpeg(root: &IFD) -> bool {
    bytes(root, DNG_VERSION).is_some_and(|version| version < [1, 1, 0, 0].as_slice())
}

// ---------------------------------------------------------------------------
// 原始图的布局
// ---------------------------------------------------------------------------

/// 原始图的颜色排列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mosaic {
    /// 单平面 CFA 阵列（2×2 拜耳或 6×6 富士 X-Trans），原点在有效区的左上角。
    Cfa(CfaPattern),
    /// LinearRaw：每像素三个平面 R、G、B。
    Linear,
}

/// 第 5 章要的布局信息，都按原始图 IFD 读。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub width: usize,
    pub height: usize,
    pub samples: usize,
    pub bits: u32,
    /// Compression。
    pub compression: u32,
    pub mosaic: Mosaic,
    /// 有效区 [上, 左, 下, 右)，原始图坐标。
    pub active: [usize; 4],
    /// LinearizationTable。
    pub linearization: Option<Vec<u16>>,
    /// BlackLevel：行数、列数、每格的每个采样，按行 – 列 – 采样的顺序。
    pub black_repeat: [usize; 2],
    pub black: Vec<f64>,
    /// BlackLevelDeltaH（有效区的每一列）、BlackLevelDeltaV（每一行）。
    pub black_delta_h: Option<Vec<f64>>,
    pub black_delta_v: Option<Vec<f64>>,
    /// WhiteLevel，每个采样一个。
    pub white: Vec<f64>,
    /// DefaultCropOrigin、DefaultCropSize（相对有效区）。
    pub crop_origin: [f64; 2],
    pub crop_size: [f64; 2],
    /// OpcodeList1–3 的原始字节。
    pub opcode_lists: [Option<Vec<u8>>; 3],
}

impl Layout {
    /// 读布局并检查是不是这一版支持的写法（胶片模型规格第 3.1 节：颜色通道 3 个、整数采样）。
    pub fn read(ifd: &IFD) -> Result<Self, RawError> {
        let required = |tag: u16, name: &str| {
            uint(ifd, tag).ok_or_else(|| malformed(format!("原始图缺少 {name}")))
        };
        let width = required(IMAGE_WIDTH, "ImageWidth")? as usize;
        let height = required(IMAGE_LENGTH, "ImageLength")? as usize;
        if width == 0 || height == 0 {
            return Err(malformed(format!("原始图的尺寸是 {width}×{height}")));
        }
        let samples = uint(ifd, SAMPLES_PER_PIXEL).unwrap_or(1) as usize;
        let bits = uint(ifd, BITS_PER_SAMPLE).unwrap_or(1) as u32;
        let photometric = required(PHOTOMETRIC, "PhotometricInterpretation")? as u32;

        match uint(ifd, SAMPLE_FORMAT).unwrap_or(1) {
            1 => {}
            3 => return Err(RawError::Unsupported(Unsupported::FloatingPoint)),
            other => return Err(malformed(format!("SampleFormat 是 {other}"))),
        }
        if bits == 0 || bits > 16 {
            return Err(RawError::Unsupported(Unsupported::BitDepth(bits)));
        }
        if uint(ifd, PLANAR_CONFIGURATION).unwrap_or(1) != 1 {
            return Err(RawError::Unsupported(Unsupported::Planar));
        }
        let compression = uint(ifd, COMPRESSION).unwrap_or(1) as u32;
        // 分块、交错存放（规范第 56、96 页）：无损 JPEG 自己解，都不支持；别的压缩方式交给 rawler，
        // 它只会还原 2×2 的交错（JPEG XL 的 CFA 图这样存）。
        let sub_tile = numbers_of(ifd, SUB_TILE_BLOCK_SIZE).unwrap_or_default();
        let interleave = (
            uint(ifd, ROW_INTERLEAVE_FACTOR).unwrap_or(1),
            uint(ifd, COLUMN_INTERLEAVE_FACTOR).unwrap_or(1),
        );
        let interleave_ok = match interleave {
            (1, 1) => true,
            (2, 2) => compression != COMPRESSION_JPEG,
            _ => false,
        };
        if sub_tile.iter().any(|&size| size != 1.0) || !interleave_ok {
            return Err(RawError::Unsupported(Unsupported::Interleaved));
        }

        let mosaic = match photometric {
            PHOTOMETRIC_CFA => {
                if samples != 1 {
                    return Err(malformed(format!("CFA 图每像素有 {samples} 个采样")));
                }
                read_cfa(ifd)?
            }
            PHOTOMETRIC_LINEAR_RAW => {
                if samples != 3 {
                    return Err(RawError::Unsupported(Unsupported::ColorChannels(
                        samples as u32,
                    )));
                }
                Mosaic::Linear
            }
            other => return Err(RawError::Unsupported(Unsupported::Photometric(other))),
        };

        let active = match numbers_of(ifd, ACTIVE_AREA) {
            Some(area) if area.len() == 4 => {
                let [top, left, bottom, right] =
                    [area[0], area[1], area[2], area[3]].map(|v| v as usize);
                if top >= bottom || left >= right || bottom > height || right > width {
                    return Err(malformed(format!("ActiveArea {area:?} 不在图内")));
                }
                [top, left, bottom, right]
            }
            Some(area) => return Err(malformed(format!("ActiveArea 有 {} 个值", area.len()))),
            None => [0, 0, height, width],
        };
        let active_width = active[3] - active[1];
        let active_height = active[2] - active[0];

        let linearization = match entry(ifd, LINEARIZATION_TABLE) {
            None => None,
            Some(entry) => {
                let table =
                    numbers(entry).ok_or_else(|| malformed("LinearizationTable 的类型不对"))?;
                if table.is_empty() {
                    None
                } else {
                    Some(
                        table
                            .into_iter()
                            .map(|v| v.clamp(0.0, 65_535.0) as u16)
                            .collect(),
                    )
                }
            }
        };

        let black_repeat = match numbers_of(ifd, BLACK_LEVEL_REPEAT_DIM) {
            Some(dim) if dim.len() == 2 && dim[0] >= 1.0 && dim[1] >= 1.0 => {
                [dim[0] as usize, dim[1] as usize]
            }
            Some(dim) => return Err(malformed(format!("BlackLevelRepeatDim 是 {dim:?}"))),
            None => [1, 1],
        };
        let black_count = black_repeat[0] * black_repeat[1] * samples;
        let black = match numbers_of(ifd, BLACK_LEVEL) {
            None => vec![0.0; black_count],
            // 只给一个值时用于全部（常见的简写，SDK 也这样读）。
            Some(levels) if levels.len() == 1 => vec![levels[0]; black_count],
            Some(levels) if levels.len() == black_count => levels,
            Some(levels) => {
                return Err(malformed(format!(
                    "BlackLevel 有 {} 个值，应有 {black_count} 个",
                    levels.len()
                )));
            }
        };
        let deltas = |tag: u16, count: usize, name: &str| -> Result<Option<Vec<f64>>, RawError> {
            match numbers_of(ifd, tag) {
                None => Ok(None),
                Some(values) if values.len() == count => Ok(Some(values)),
                Some(values) => Err(malformed(format!(
                    "{name} 有 {} 个值，有效区是 {count}",
                    values.len()
                ))),
            }
        };
        let black_delta_h = deltas(BLACK_LEVEL_DELTA_H, active_width, "BlackLevelDeltaH")?;
        let black_delta_v = deltas(BLACK_LEVEL_DELTA_V, active_height, "BlackLevelDeltaV")?;

        let default_white = f64::from((1u32 << bits) - 1);
        let white = match numbers_of(ifd, WHITE_LEVEL) {
            None => vec![default_white; samples],
            Some(levels) if levels.len() == 1 => vec![levels[0]; samples],
            Some(levels) if levels.len() == samples => levels,
            Some(levels) => {
                return Err(malformed(format!(
                    "WhiteLevel 有 {} 个值，应有 {samples} 个",
                    levels.len()
                )));
            }
        };

        if let Some(scale) = numbers_of(ifd, DEFAULT_SCALE)
            && scale.iter().any(|&s| s != 1.0)
        {
            return Err(RawError::Unsupported(Unsupported::NonSquarePixels));
        }
        let pair = |tag: u16| {
            numbers_of(ifd, tag)
                .filter(|values| values.len() == 2 && values.iter().all(|v| v.is_finite()))
                .map(|values| [values[0], values[1]])
        };
        let crop_origin = pair(DEFAULT_CROP_ORIGIN).unwrap_or([0.0, 0.0]);
        let crop_size =
            pair(DEFAULT_CROP_SIZE).unwrap_or([active_width as f64, active_height as f64]);

        let opcode_lists = OPCODE_LIST.map(|tag| bytes(ifd, tag).map(<[u8]>::to_vec));

        Ok(Self {
            width,
            height,
            samples,
            bits,
            compression,
            mosaic,
            active,
            linearization,
            black_repeat,
            black,
            black_delta_h,
            black_delta_v,
            white,
            crop_origin,
            crop_size,
            opcode_lists,
        })
    }

    pub fn active_size(&self) -> (usize, usize) {
        (
            self.active[3] - self.active[1],
            self.active[2] - self.active[0],
        )
    }

    /// 默认裁切（相对有效区），取整并限制在有效区里：[左, 上, 宽, 高]。
    pub fn default_crop(&self) -> [usize; 4] {
        let (width, height) = self.active_size();
        let left = (self.crop_origin[0].round().max(0.0) as usize).min(width - 1);
        let top = (self.crop_origin[1].round().max(0.0) as usize).min(height - 1);
        let crop_width = (self.crop_size[0].round().max(1.0) as usize).min(width - left);
        let crop_height = (self.crop_size[1].round().max(1.0) as usize).min(height - top);
        [left, top, crop_width, crop_height]
    }
}

/// 读取单平面 CFA 阵列：支持 2×2 RGB 拜耳阵列与 6×6 富士 X-Trans 阵列。
/// CFAPlaneColor 须为 `[0, 1, 2]`（R、G、B），CFALayout 须为 1（方格排列）。
fn read_cfa(ifd: &IFD) -> Result<Mosaic, RawError> {
    if let Some(layout) = uint(ifd, CFA_LAYOUT)
        && layout != 1
    {
        return Err(RawError::Unsupported(Unsupported::CfaLayout(layout as u32)));
    }
    if let Some(colors) = numbers_of(ifd, CFA_PLANE_COLOR)
        && colors != [0.0, 1.0, 2.0]
    {
        return Err(RawError::Unsupported(Unsupported::ColorChannels(
            colors.len() as u32,
        )));
    }
    let dim = numbers_of(ifd, CFA_REPEAT_PATTERN_DIM)
        .ok_or_else(|| malformed("CFA 图缺少 CFARepeatPatternDim"))?;
    let pattern = numbers_of(ifd, CFA_PATTERN).ok_or_else(|| malformed("CFA 图缺少 CFAPattern"))?;
    let describe = || {
        if dim.len() == 2 {
            format!("{}×{}", dim[0] as u32, dim[1] as u32)
        } else {
            format!("{dim:?}")
        }
    };
    if dim == [2.0, 2.0] && pattern.len() == 4 {
        let colors: Vec<u8> = pattern.iter().map(|&v| v as u8).collect();
        let count = |color: u8| colors.iter().filter(|&&c| c == color).count();
        if colors.iter().any(|&c| c > 2) || count(0) != 1 || count(1) != 2 || count(2) != 1 {
            return Err(RawError::Unsupported(Unsupported::CfaPattern(describe())));
        }
        return Ok(Mosaic::Cfa(CfaPattern::Bayer([
            [colors[0], colors[1]],
            [colors[2], colors[3]],
        ])));
    }
    if dim == [6.0, 6.0] && pattern.len() == 36 {
        let mut grid = [[0u8; 6]; 6];
        for (idx, &v) in pattern.iter().enumerate() {
            if !(0.0..=2.0).contains(&v) || v.fract() != 0.0 {
                return Err(RawError::Unsupported(Unsupported::CfaPattern(describe())));
            }
            grid[idx / 6][idx % 6] = v as u8;
        }
        if xtrans::find_shift(&grid).is_none() {
            return Err(RawError::Unsupported(Unsupported::CfaPattern(describe())));
        }
        return Ok(Mosaic::Cfa(CfaPattern::XTrans(grid)));
    }
    Err(RawError::Unsupported(Unsupported::CfaPattern(describe())))
}

// ---------------------------------------------------------------------------
// 相机色彩标签（第 6 章）
// ---------------------------------------------------------------------------

fn matrix(ifd: &IFD, tag: u16, name: &str) -> Result<Option<Mat3>, RawError> {
    match numbers_of(ifd, tag) {
        None => Ok(None),
        Some(values) if values.len() == 9 => {
            Ok(Some([0, 1, 2].map(|row| {
                [0, 1, 2].map(|column| values[row * 3 + column])
            })))
        }
        // 色彩矩阵是 通道数 × 3（前向矩阵是 3 × 通道数）：不是 9 个说明颜色通道不是 3 个。
        Some(values) if values.len() % 3 == 0 => Err(RawError::Unsupported(
            Unsupported::ColorChannels((values.len() / 3) as u32),
        )),
        Some(values) => Err(malformed(format!("{name} 有 {} 个值", values.len()))),
    }
}

fn triple(ifd: &IFD, tag: u16, name: &str) -> Result<Option<[f64; 3]>, RawError> {
    match numbers_of(ifd, tag) {
        None => Ok(None),
        Some(values) if values.len() == 3 => Ok(Some([values[0], values[1], values[2]])),
        Some(values) => Err(malformed(format!("{name} 有 {} 个值", values.len()))),
    }
}

/// IlluminantData（DNG 规范第 83–84 页）：先是 SHORT 的类型，0 是 xy（两个 RATIONAL），
/// 1 是光谱（LONG 个数、RATIONAL 起点、RATIONAL 间隔、各值 RATIONAL）。按文件的字节序。
fn illuminant_data(bytes: &[u8], big_endian: bool) -> Option<Illuminant> {
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
        Some(if big_endian {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let rational_at =
        |at: usize| -> Option<f64> { Some(f64::from(u32_at(at)?) / f64::from(u32_at(at + 4)?)) };
    match u16_at(0)? {
        0 => Some(Illuminant::Xy([rational_at(2)?, rational_at(10)?])),
        1 => {
            let count = u32_at(2)? as usize;
            let min_lambda = rational_at(6)?;
            let spacing = rational_at(14)?;
            let values = (0..count)
                .map(|k| rational_at(22 + 8 * k))
                .collect::<Option<Vec<f64>>>()?;
            Some(Illuminant::Spectrum {
                min_lambda,
                spacing,
                values,
            })
        }
        _ => None,
    }
}

/// 判断 IFD 0 是否带有非单位的 `ProfileHueSatMapData1/2/3` 或 `ProfileLookTableData` 配置表。
///
/// Lightroom / Adobe Camera Raw 导出的 DNG（尤其是富士 X-Trans 转线性 DNG）会内嵌 Adobe DCP
/// 配置文件：其 `ForwardMatrix1/2` 刻意保留较保守的低饱和线性底色，依赖上述 3D HSV 查找表把
/// 色相与饱和度拉回。本引擎不应用 Adobe 观感表（胶片模型规格第 3.1 节），因此在检测到这些表
/// 含非单位调整时跳过与之耦合的 `ForwardMatrix1/2`，回退使用 `ColorMatrix1/2` 以提供纯净线性的
/// 相机色度输入（与原厂拜耳 RAW 一致）。
fn has_profile_color_tables(root: &IFD) -> bool {
    const TABLE_TAGS: [u16; 4] = [
        PROFILE_HUE_SAT_MAP_DATA[0],
        PROFILE_HUE_SAT_MAP_DATA[1],
        PROFILE_HUE_SAT_MAP_DATA_3,
        PROFILE_LOOK_TABLE_DATA,
    ];
    TABLE_TAGS.into_iter().any(|tag| {
        let Some(tag_entry) = entry(root, tag) else {
            return false;
        };
        if let Some(values) = numbers(tag_entry) {
            // 每项为 (HueShift, SatScale, ValScale)，单位映射为 (0, 1, 1)。
            values.as_chunks::<3>().0.iter().any(|triple| {
                triple[0].abs() > 1e-4
                    || (triple[1] - 1.0).abs() > 1e-4
                    || (triple[2] - 1.0).abs() > 1e-4
            })
        } else {
            // 非标准实现把表写成 UNDEFINED/BYTE 块时，只要至少含一个 3×f32 表项即视为存在。
            bytes(root, tag).is_some_and(|raw| raw.len() >= 12)
        }
    })
}

/// 读 IFD 0 里的相机色彩标签，原样放进引擎的 [`CameraColor`]（胶片模型规格第 3.1 节的表）。
/// 第 3 组标定不读（D-24 的补充）。
pub(crate) fn camera_color(root: &IFD) -> Result<CameraColor, RawError> {
    let big_endian = matches!(root.endian, rawler::bits::Endian::Big);
    let mut camera = CameraColor::default();
    for k in 0..2 {
        camera.color_matrix[k] = matrix(root, COLOR_MATRIX[k], "ColorMatrix")?;
        camera.forward_matrix[k] = matrix(root, FORWARD_MATRIX[k], "ForwardMatrix")?;
        camera.camera_calibration[k] = matrix(root, CAMERA_CALIBRATION[k], "CameraCalibration")?;
        camera.calibration_illuminant[k] = uint(root, CALIBRATION_ILLUMINANT[k]).map(|code| {
            let code = code as u16;
            if code == 255
                && let Some(data) = bytes(root, ILLUMINANT_DATA[k])
                && let Some(illuminant) = illuminant_data(data, big_endian)
            {
                illuminant
            } else {
                Illuminant::LightSource(code)
            }
        });
    }
    if camera.color_matrix[0].is_some()
        && camera.forward_matrix.iter().any(Option::is_some)
        && has_profile_color_tables(root)
    {
        log::info!(
            "DNG 含 ProfileHueSatMap / ProfileLookTable 配置表，跳过依赖该表的 ForwardMatrix，回退使用 ColorMatrix1/2"
        );
        camera.forward_matrix = [None, None];
    }
    camera.camera_calibration_signature = ascii(root, CAMERA_CALIBRATION_SIGNATURE);
    camera.profile_calibration_signature = ascii(root, PROFILE_CALIBRATION_SIGNATURE);
    camera.analog_balance = triple(root, ANALOG_BALANCE, "AnalogBalance")?;
    camera.as_shot_neutral = triple(root, AS_SHOT_NEUTRAL, "AsShotNeutral")?;
    camera.as_shot_white_xy = match numbers_of(root, AS_SHOT_WHITE_XY) {
        Some(values) if values.len() == 2 => Some([values[0], values[1]]),
        Some(values) => {
            return Err(malformed(format!("AsShotWhiteXY 有 {} 个值", values.len())));
        }
        None => None,
    };
    // 分母是 0 的（小蚁 M1 的 BaselineExposure 是 0/0）当作没有这个标签；别的色彩标签不这样放过，
    // 由引擎检查（输入转换规格 4.5.1）。
    let exposure = |tag: u16| {
        numbers_of(root, tag)
            .and_then(|v| v.first().copied())
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
    };
    camera.baseline_exposure = exposure(BASELINE_EXPOSURE);
    camera.baseline_exposure_offset = exposure(BASELINE_EXPOSURE_OFFSET);
    Ok(camera)
}

/// 日志里用的相机名。
pub(crate) fn camera_name(root: &IFD) -> String {
    let make = ascii(root, MAKE).unwrap_or_default();
    let model = ascii(root, MODEL).unwrap_or_default();
    format!("{} {}", make.trim(), model.trim())
        .trim()
        .to_string()
}
