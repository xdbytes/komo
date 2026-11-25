//! ICC 配置的解析（规格第 5 节）：只读矩阵/TRC 模型用到的几样东西，其余标签一概不看。
//!
//! 依据 ICC.1:2022：文件头第 7.2 节，标签表第 7.3 节，`XYZ ` 类型第 10.31 节，
//! `curv` 第 10.6 节，`para` 第 10.18 节。文件里的数一律是大端（第 7.1 节）。

use std::fmt;

use super::color_space::{ColorSpaceError, Curve, Parametric, SourceColorSpace};

/// 文件头 128 字节，后面紧跟 4 字节的标签数。
const HEADER_LEN: usize = 128;
const TAG_ENTRY_LEN: usize = 12;

pub(super) fn parse(bytes: &[u8]) -> Result<SourceColorSpace, IccError> {
    if bytes.len() < HEADER_LEN + 4 {
        return Err(IccError::TooShort { len: bytes.len() });
    }
    if &bytes[36..40] != b"acsp" {
        return Err(IccError::NotIcc);
    }
    let major = bytes[8];
    if !matches!(major, 2 | 4) {
        return Err(IccError::UnsupportedVersion(major));
    }
    let data_space = signature(&bytes[16..20]);
    if &data_space != b"RGB " {
        return Err(IccError::NotRgb(data_space));
    }
    let pcs = signature(&bytes[20..24]);
    if &pcs != b"XYZ " {
        return Err(IccError::NotXyzPcs(pcs));
    }

    let table = TagTable::read(bytes)?;
    let xyz = |tag| read_xyz(table.data(tag)?, tag);
    let colorant_columns = [xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?];
    let curve = |tag| read_curve(table.data(tag)?, tag);
    let curves = [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?];
    SourceColorSpace::new(curves, colorant_columns).map_err(IccError::Invalid)
}

struct TagTable<'a> {
    bytes: &'a [u8],
    /// (签名, 偏移, 长度)
    entries: Vec<([u8; 4], usize, usize)>,
}

impl<'a> TagTable<'a> {
    /// 第 7.3 节：第 128–131 字节是标签数，后面每个标签 12 字节：签名、偏移、长度。
    fn read(bytes: &'a [u8]) -> Result<Self, IccError> {
        let count = be_u32(&bytes[HEADER_LEN..]) as usize;
        let end = count
            .checked_mul(TAG_ENTRY_LEN)
            .and_then(|len| len.checked_add(HEADER_LEN + 4))
            .ok_or(IccError::TagTableOutOfBounds)?;
        if end > bytes.len() {
            return Err(IccError::TagTableOutOfBounds);
        }
        let entries = bytes[HEADER_LEN + 4..end]
            .as_chunks::<TAG_ENTRY_LEN>()
            .0
            .iter()
            .map(|entry| {
                (
                    signature(&entry[0..4]),
                    be_u32(&entry[4..]) as usize,
                    be_u32(&entry[8..]) as usize,
                )
            })
            .collect();
        Ok(Self { bytes, entries })
    }

    /// 标签 `tag` 的数据。几个标签可以指向同一段数据。数据必须整个落在文件里。
    fn data(&self, tag: &'static [u8; 4]) -> Result<&'a [u8], IccError> {
        let &(_, offset, len) = self
            .entries
            .iter()
            .find(|(sig, _, _)| sig == tag)
            .ok_or(IccError::MissingTag(tag))?;
        let end = offset
            .checked_add(len)
            .filter(|&end| end <= self.bytes.len())
            .ok_or(IccError::TagOutOfBounds(tag))?;
        Ok(&self.bytes[offset..end])
    }
}

/// 第 10.31 节：`XYZ `、4 字节保留，然后 X、Y、Z 三个 s15Fixed16。
fn read_xyz(data: &[u8], tag: &'static [u8; 4]) -> Result<[f64; 3], IccError> {
    expect_type(data, tag, &[b"XYZ "])?;
    if data.len() < 20 {
        return Err(IccError::TagOutOfBounds(tag));
    }
    Ok([8, 12, 16].map(|at| s15_fixed16(&data[at..])))
}

/// `curv`（第 10.6 节）或 `para`（第 10.18 节）。
fn read_curve(data: &[u8], tag: &'static [u8; 4]) -> Result<Curve, IccError> {
    let kind = expect_type(data, tag, &[b"curv", b"para"])?;
    if data.len() < 12 {
        return Err(IccError::TagOutOfBounds(tag));
    }
    if &kind == b"curv" {
        // 类型签名、4 字节保留、项数 n（u32），然后 n 个 u16。
        let count = be_u32(&data[8..]) as usize;
        let end = count
            .checked_mul(2)
            .and_then(|len| len.checked_add(12))
            .filter(|&end| end <= data.len())
            .ok_or(IccError::TagOutOfBounds(tag))?;
        let values: Vec<u16> = data[12..end]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        return Ok(match values.as_slice() {
            [] => Curve::Identity,
            // n = 1：u8Fixed8 的幂指数。
            [gamma] => Curve::Gamma(f64::from(*gamma) / 256.0),
            _ => Curve::Table(values),
        });
    }
    // para：类型签名、4 字节保留、函数类型（u16）、2 字节保留，然后若干个 s15Fixed16 参数。
    let function = be_u16(&data[8..]);
    let count = *Parametric::PARAM_COUNTS
        .get(usize::from(function))
        .ok_or(IccError::UnsupportedParametric { tag, function })?;
    if data.len() < 12 + 4 * count {
        return Err(IccError::TagOutOfBounds(tag));
    }
    let params: Vec<f64> = (0..count)
        .map(|k| s15_fixed16(&data[12 + 4 * k..]))
        .collect();
    let parametric = Parametric::new(function, &params)
        .ok_or(IccError::UnsupportedParametric { tag, function })?;
    Ok(Curve::Parametric(parametric))
}

/// 标签数据的前 4 字节是类型签名，必须是 `allowed` 之一。
fn expect_type(
    data: &[u8],
    tag: &'static [u8; 4],
    allowed: &[&[u8; 4]],
) -> Result<[u8; 4], IccError> {
    if data.len() < 4 {
        return Err(IccError::TagOutOfBounds(tag));
    }
    let found = signature(&data[..4]);
    if allowed.iter().any(|kind| **kind == found) {
        Ok(found)
    } else {
        Err(IccError::WrongType { tag, found })
    }
}

fn signature(bytes: &[u8]) -> [u8; 4] {
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

fn be_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(signature(bytes))
}

/// s15Fixed16：有符号 32 位整数除以 65536。
fn s15_fixed16(bytes: &[u8]) -> f64 {
    f64::from(i32::from_be_bytes(signature(bytes))) / 65_536.0
}

/// ICC 配置不能用（规格第 5 节）。
#[derive(Clone, Debug, PartialEq)]
pub enum IccError {
    /// 不到 132 字节，连文件头和标签数都放不下。
    TooShort { len: usize },
    /// 第 36–39 字节不是 `acsp`。
    NotIcc,
    /// 主版本号不是 2 或 4。
    UnsupportedVersion(u8),
    /// 数据色彩空间不是 RGB。
    NotRgb([u8; 4]),
    /// 连接空间不是 XYZ（矩阵/TRC 模型只能用 XYZ）。
    NotXyzPcs([u8; 4]),
    /// 标签表超出文件。
    TagTableOutOfBounds,
    /// 缺矩阵/TRC 模型要的标签（只有查找表的配置也是这样）。
    MissingTag(&'static [u8; 4]),
    /// 标签的数据超出文件，或者比它的类型要求的短。
    TagOutOfBounds(&'static [u8; 4]),
    /// 标签的类型不对。
    WrongType {
        tag: &'static [u8; 4],
        found: [u8; 4],
    },
    /// 参数曲线的函数类型不是 0–4。
    UnsupportedParametric {
        tag: &'static [u8; 4],
        function: u16,
    },
    /// 读出来了，但按规格第 2 节的规则不合法。
    Invalid(ColorSpaceError),
}

fn show(signature: &[u8; 4]) -> String {
    String::from_utf8_lossy(signature).trim_end().to_string()
}

impl IccError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::TooShort { .. } => "icc.too_short",
            Self::NotIcc => "icc.not_icc",
            Self::UnsupportedVersion(_) => "icc.unsupported_version",
            Self::NotRgb(_) => "icc.not_rgb",
            Self::NotXyzPcs(_) => "icc.not_xyz_pcs",
            Self::TagTableOutOfBounds => "icc.tag_table_out_of_bounds",
            Self::MissingTag(_) => "icc.missing_tag",
            Self::TagOutOfBounds(_) => "icc.tag_out_of_bounds",
            Self::WrongType { .. } => "icc.wrong_type",
            Self::UnsupportedParametric { .. } => "icc.unsupported_parametric",
            Self::Invalid(error) => error.code(),
        }
    }
}

impl fmt::Display for IccError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort { len } => write!(f, "ICC 配置只有 {len} 字节，太短"),
            Self::NotIcc => write!(f, "不是 ICC 配置（没有 acsp 标记）"),
            Self::UnsupportedVersion(major) => write!(f, "不支持第 {major} 版的 ICC 配置"),
            Self::NotRgb(space) => write!(f, "ICC 配置的色彩空间是 {}，只支持 RGB", show(space)),
            Self::NotXyzPcs(pcs) => write!(
                f,
                "ICC 配置的连接空间是 {}，矩阵/TRC 模型只能是 XYZ",
                show(pcs)
            ),
            Self::TagTableOutOfBounds => write!(f, "ICC 配置的标签表超出文件"),
            Self::MissingTag(tag) => write!(
                f,
                "ICC 配置缺 {} 标签（只支持矩阵/TRC 模型的配置）",
                show(tag)
            ),
            Self::TagOutOfBounds(tag) => write!(f, "ICC 配置的 {} 标签数据不完整", show(tag)),
            Self::WrongType { tag, found } => write!(
                f,
                "ICC 配置的 {} 标签类型是 {}，不认识",
                show(tag),
                show(found)
            ),
            Self::UnsupportedParametric { tag, function } => write!(
                f,
                "ICC 配置的 {} 标签用了第 {function} 种参数曲线，只支持 0–4",
                show(tag)
            ),
            Self::Invalid(error) => write!(f, "ICC 配置的内容不合法：{error}"),
        }
    }
}

impl std::error::Error for IccError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Invalid(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::IccError;
    use crate::input_transform::color_space::{Curve, Parametric, SourceColorSpace};
    use crate::input_transform::reference;

    /// 测试用的 ICC 字节：按规格第 5 节拼。`data` 是各段标签数据，`tags` 把签名指向其中一段
    /// （几个签名可以指向同一段）。
    pub(crate) fn build_icc(tags: &[(&[u8; 4], usize)], data: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[8] = 4;
        bytes[9] = 0x40;
        bytes[12..16].copy_from_slice(b"mntr");
        bytes[16..20].copy_from_slice(b"RGB ");
        bytes[20..24].copy_from_slice(b"XYZ ");
        bytes[36..40].copy_from_slice(b"acsp");
        bytes.extend_from_slice(&(tags.len() as u32).to_be_bytes());
        let table_at = bytes.len();
        bytes.resize(table_at + 12 * tags.len(), 0);
        let mut offsets = Vec::new();
        for block in data {
            while !bytes.len().is_multiple_of(4) {
                bytes.push(0);
            }
            offsets.push(bytes.len());
            bytes.extend_from_slice(block);
        }
        for (k, (signature, index)) in tags.iter().enumerate() {
            let entry = table_at + 12 * k;
            bytes[entry..entry + 4].copy_from_slice(*signature);
            bytes[entry + 4..entry + 8].copy_from_slice(&(offsets[*index] as u32).to_be_bytes());
            bytes[entry + 8..entry + 12]
                .copy_from_slice(&(data[*index].len() as u32).to_be_bytes());
        }
        let len = bytes.len() as u32;
        bytes[0..4].copy_from_slice(&len.to_be_bytes());
        bytes
    }

    pub(crate) fn s15(value: f64) -> i32 {
        (value * 65_536.0).round() as i32
    }

    pub(crate) fn xyz_tag(xyz: [f64; 3]) -> Vec<u8> {
        let mut data = b"XYZ \0\0\0\0".to_vec();
        for value in xyz {
            data.extend_from_slice(&s15(value).to_be_bytes());
        }
        data
    }

    pub(crate) fn curv_tag(values: &[u16]) -> Vec<u8> {
        let mut data = b"curv\0\0\0\0".to_vec();
        data.extend_from_slice(&(values.len() as u32).to_be_bytes());
        for value in values {
            data.extend_from_slice(&value.to_be_bytes());
        }
        data
    }

    pub(crate) fn para_tag(function: u16, params: &[f64]) -> Vec<u8> {
        let mut data = b"para\0\0\0\0".to_vec();
        data.extend_from_slice(&function.to_be_bytes());
        data.extend_from_slice(&[0, 0]);
        for value in params {
            data.extend_from_slice(&s15(*value).to_be_bytes());
        }
        data
    }

    /// 按 s15Fixed16 量化（ICC 文件能存的精度）。
    pub(crate) fn quantize(value: f64) -> f64 {
        f64::from(s15(value)) / 65_536.0
    }

    /// 由色度坐标算出的原色列，按 s15Fixed16 量化：和做 ICC 配置的程序写进文件的一样。
    pub(crate) fn colorant_columns(primaries: [[f64; 2]; 3], white: [f64; 2]) -> [[f64; 3]; 3] {
        let matrix = reference::from_chromaticities(primaries, white);
        [0, 1, 2].map(|column| [0, 1, 2].map(|row| quantize(matrix[row][column])))
    }

    /// 三条曲线共用一段 `para` 数据的 sRGB 配置。
    pub(crate) fn srgb_icc() -> Vec<u8> {
        let columns = colorant_columns(reference::SRGB_PRIMARIES, reference::D65);
        let data = vec![
            xyz_tag(columns[0]),
            xyz_tag(columns[1]),
            xyz_tag(columns[2]),
            para_tag(3, Parametric::SRGB.params()),
        ];
        build_icc(
            &[
                (b"rXYZ", 0),
                (b"gXYZ", 1),
                (b"bXYZ", 2),
                (b"rTRC", 3),
                (b"gTRC", 3),
                (b"bTRC", 3),
            ],
            &data,
        )
    }

    #[test]
    fn parses_srgb_parametric_profile() {
        let parsed = SourceColorSpace::from_icc(&srgb_icc()).unwrap();
        let params: Vec<f64> = Parametric::SRGB
            .params()
            .iter()
            .map(|&v| quantize(v))
            .collect();
        let curve = Curve::Parametric(Parametric::new(3, &params).unwrap());
        let expected = SourceColorSpace::new(
            [curve.clone(), curve.clone(), curve],
            colorant_columns(reference::SRGB_PRIMARIES, reference::D65),
        )
        .unwrap();
        assert_eq!(parsed, expected);
    }

    /// curv 的三种写法：n = 0 恒等，n = 1 是 u8Fixed8 的幂指数，n ≥ 2 是查表。
    #[test]
    fn parses_curv_variants() {
        let columns = colorant_columns(reference::SRGB_PRIMARIES, reference::D65);
        let data = vec![
            xyz_tag(columns[0]),
            xyz_tag(columns[1]),
            xyz_tag(columns[2]),
            curv_tag(&[]),
            curv_tag(&[563]),
            curv_tag(&[0, 1000, 40_000, 65_535]),
        ];
        let bytes = build_icc(
            &[
                (b"rTRC", 3),
                (b"gTRC", 4),
                (b"bTRC", 5),
                (b"rXYZ", 0),
                (b"gXYZ", 1),
                (b"bXYZ", 2),
            ],
            &data,
        );
        let parsed = SourceColorSpace::from_icc(&bytes).unwrap();
        assert_eq!(
            parsed.curves(),
            &[
                Curve::Identity,
                Curve::Gamma(563.0 / 256.0),
                Curve::Table(vec![0, 1000, 40_000, 65_535]),
            ]
        );
    }

    #[test]
    fn rejects_bad_profiles() {
        let good = srgb_icc();

        let mut not_icc = good.clone();
        not_icc[36] = b'x';
        assert_eq!(SourceColorSpace::from_icc(&not_icc), Err(IccError::NotIcc));

        let mut gray = good.clone();
        gray[16..20].copy_from_slice(b"GRAY");
        assert_eq!(
            SourceColorSpace::from_icc(&gray),
            Err(IccError::NotRgb(*b"GRAY"))
        );

        let mut lab = good.clone();
        lab[20..24].copy_from_slice(b"Lab ");
        assert_eq!(
            SourceColorSpace::from_icc(&lab),
            Err(IccError::NotXyzPcs(*b"Lab "))
        );

        let mut version = good.clone();
        version[8] = 5;
        assert_eq!(
            SourceColorSpace::from_icc(&version),
            Err(IccError::UnsupportedVersion(5))
        );

        assert_eq!(
            SourceColorSpace::from_icc(&good[..100]),
            Err(IccError::TooShort { len: 100 })
        );
        // 截掉最后一段曲线数据：标签越界。
        assert_eq!(
            SourceColorSpace::from_icc(&good[..good.len() - 4]),
            Err(IccError::TagOutOfBounds(b"rTRC"))
        );

        // 只有原色、没有曲线（只有查找表的配置也是这样）。
        let columns = colorant_columns(reference::SRGB_PRIMARIES, reference::D65);
        let no_curves = build_icc(
            &[(b"rXYZ", 0), (b"gXYZ", 1), (b"bXYZ", 2)],
            &[
                xyz_tag(columns[0]),
                xyz_tag(columns[1]),
                xyz_tag(columns[2]),
            ],
        );
        assert_eq!(
            SourceColorSpace::from_icc(&no_curves),
            Err(IccError::MissingTag(b"rTRC"))
        );

        // 第 5 种参数曲线不存在。
        let bad_para = build_icc(
            &[
                (b"rXYZ", 0),
                (b"gXYZ", 1),
                (b"bXYZ", 2),
                (b"rTRC", 3),
                (b"gTRC", 3),
                (b"bTRC", 3),
            ],
            &[
                xyz_tag(columns[0]),
                xyz_tag(columns[1]),
                xyz_tag(columns[2]),
                para_tag(5, &[1.0]),
            ],
        );
        assert_eq!(
            SourceColorSpace::from_icc(&bad_para),
            Err(IccError::UnsupportedParametric {
                tag: b"rTRC",
                function: 5
            })
        );

        // 原色列写成同一个：矩阵奇异，按规格第 2 节拒绝。
        let singular = build_icc(
            &[
                (b"rXYZ", 0),
                (b"gXYZ", 0),
                (b"bXYZ", 0),
                (b"rTRC", 1),
                (b"gTRC", 1),
                (b"bTRC", 1),
            ],
            &[xyz_tag(columns[0]), curv_tag(&[])],
        );
        assert!(matches!(
            SourceColorSpace::from_icc(&singular),
            Err(IccError::Invalid(_))
        ));
    }
}
