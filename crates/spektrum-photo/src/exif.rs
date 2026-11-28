//! 统一 EXIF 元数据的结构定义、解析与写出（OUT-01，D-36 第 7 条、D-42）。
//!
//! 独立于 `spektrum-raw::RawExif`（保持逐字段同构并实现 `Serialize`/`Deserialize`），
//! 确保 `spektrum-photo` 与常驻 `spektrum-web-render` 零 `rawler` 依赖。

use std::borrow::Cow;
use std::io::{Seek, Write};

use ::tiff::encoder::{
    DirectoryEncoder, Rational, SRational, TiffEncoder, TiffKindStandard, TiffValue,
};
use ::tiff::tags::{Tag, Type};
use serde::{Deserialize, Serialize};

/// 统一的拍摄 EXIF 元数据（与具体文件格式无关，供桌面与 Web 导出写回 JPEG / TIFF）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExifData {
    pub make: Option<String>,
    pub model: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub date_time: Option<String>,
    pub date_time_original: Option<String>,
    pub create_date: Option<String>,
    pub offset_time: Option<String>,
    pub offset_time_original: Option<String>,
    pub offset_time_digitized: Option<String>,
    pub sub_sec_time: Option<String>,
    pub sub_sec_time_original: Option<String>,
    pub sub_sec_time_digitized: Option<String>,
    pub exposure_time: Option<(u32, u32)>,
    pub f_number: Option<(u32, u32)>,
    pub iso_speed_ratings: Option<u16>,
    pub exposure_bias: Option<(i32, i32)>,
    pub focal_length: Option<(u32, u32)>,
    pub focal_length_35mm: Option<u16>,
    pub exposure_program: Option<u16>,
    pub metering_mode: Option<u16>,
    pub light_source: Option<u16>,
    pub flash: Option<u16>,
    pub exposure_mode: Option<u16>,
    pub white_balance: Option<u16>,
    pub scene_capture_type: Option<u16>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    pub lens_spec: Option<[(u32, u32); 4]>,
    pub gps: Option<ExifGps>,
}

/// 保留的 GPS EXIF 标签（D-36 第 7 条：保留原图 EXIF，不设去除 GPS 选项）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExifGps {
    pub version_id: Option<[u8; 4]>,
    pub latitude_ref: Option<String>,
    pub latitude: Option<[(u32, u32); 3]>,
    pub longitude_ref: Option<String>,
    pub longitude: Option<[(u32, u32); 3]>,
    pub altitude_ref: Option<u8>,
    pub altitude: Option<(u32, u32)>,
    pub timestamp: Option<[(u32, u32); 3]>,
    pub date_stamp: Option<String>,
}

// 标准 TIFF / EXIF / GPS 标签号。
const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_ORIENTATION: u16 = 0x0112;
const TAG_DATE_TIME: u16 = 0x0132;
const TAG_ARTIST: u16 = 0x013B;
const TAG_COPYRIGHT: u16 = 0x8298;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_GPS_IFD: u16 = 0x8825;

// ExifIFD 标签号。
const TAG_EXPOSURE_TIME: u16 = 0x829A;
const TAG_F_NUMBER: u16 = 0x829D;
const TAG_EXPOSURE_PROGRAM: u16 = 0x8822;
const TAG_ISO_SPEED_RATINGS: u16 = 0x8827;
const TAG_EXIF_VERSION: u16 = 0x9000;
const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;
const TAG_CREATE_DATE: u16 = 0x9004;
const TAG_OFFSET_TIME: u16 = 0x9010;
const TAG_OFFSET_TIME_ORIGINAL: u16 = 0x9011;
const TAG_OFFSET_TIME_DIGITIZED: u16 = 0x9012;
const TAG_EXPOSURE_BIAS: u16 = 0x9204;
const TAG_METERING_MODE: u16 = 0x9207;
const TAG_LIGHT_SOURCE: u16 = 0x9208;
const TAG_FLASH: u16 = 0x9209;
const TAG_FOCAL_LENGTH: u16 = 0x920A;
const TAG_SUB_SEC_TIME: u16 = 0x9290;
const TAG_SUB_SEC_TIME_ORIGINAL: u16 = 0x9291;
const TAG_SUB_SEC_TIME_DIGITIZED: u16 = 0x9292;
const TAG_EXPOSURE_MODE: u16 = 0xA402;
const TAG_WHITE_BALANCE: u16 = 0xA403;
const TAG_FOCAL_LENGTH_35MM: u16 = 0xA405;
const TAG_SCENE_CAPTURE_TYPE: u16 = 0xA406;
const TAG_LENS_SPEC: u16 = 0xA432;
const TAG_LENS_MAKE: u16 = 0xA433;
const TAG_LENS_MODEL: u16 = 0xA434;

// GPSInfo 标签号。
const TAG_GPS_VERSION_ID: u16 = 0x0000;
const TAG_GPS_LATITUDE_REF: u16 = 0x0001;
const TAG_GPS_LATITUDE: u16 = 0x0002;
const TAG_GPS_LONGITUDE_REF: u16 = 0x0003;
const TAG_GPS_LONGITUDE: u16 = 0x0004;
const TAG_GPS_ALTITUDE_REF: u16 = 0x0005;
const TAG_GPS_ALTITUDE: u16 = 0x0006;
const TAG_GPS_TIMESTAMP: u16 = 0x0007;
const TAG_GPS_DATE_STAMP: u16 = 0x001D;

/// 格式化导出写入的 `Software` 与 `ImageDescription` 字符串（OUT-01，D-36 第 7 条、D-39）。
///
/// 彩色负片附带 `| Print: <印放介质>`；彩色正片（反转片）直接透射扫描，不写印放字段。
pub fn format_export_tags(
    app_version: &str,
    film_name: &str,
    paper_name: Option<&str>,
) -> (String, String) {
    let software = format!("Spektrum {app_version}");
    let description = match paper_name {
        Some(paper) => format!("Film: {film_name} | Print: {paper}"),
        None => format!("Film: {film_name}"),
    };
    (software, description)
}

/// 格式化暗房舞台页头显示的精炼拍摄参数摘要（如 `26mm · f/1.6 · 1/1200s · ISO 32`）。
///
/// 相机镜头优先显示物理焦段；手机等极短物理焦段（`< 10 mm`）若有 35 mm 等效焦段则优先显示等效焦段。
pub fn format_shooting_summary(exif: &ExifData) -> Option<String> {
    let mut parts = Vec::with_capacity(4);

    if let Some(focal) = format_focal_length(exif.focal_length, exif.focal_length_35mm) {
        parts.push(focal);
    }
    if let Some((n, d)) = exif.f_number
        && d > 0
        && n > 0
    {
        let f = f64::from(n) / f64::from(d);
        if (f - f.round()).abs() < 0.05 {
            parts.push(format!("f/{:.0}", f.round()));
        } else {
            parts.push(format!("f/{f:.1}"));
        }
    }
    if let Some((n, d)) = exif.exposure_time
        && d > 0
        && n > 0
    {
        let secs = f64::from(n) / f64::from(d);
        if secs >= 1.0 {
            if (secs - secs.round()).abs() < 0.05 {
                parts.push(format!("{:.0}s", secs.round()));
            } else {
                parts.push(format!("{secs:.1}s"));
            }
        } else {
            let denom = (1.0 / secs).round().max(1.0) as u32;
            parts.push(format!("1/{denom}s"));
        }
    }
    if let Some(iso) = exif.iso_speed_ratings
        && iso > 0
    {
        parts.push(format!("ISO {iso}"));
    }

    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn format_focal_length(focal: Option<(u32, u32)>, eq35: Option<u16>) -> Option<String> {
    let physical = focal.and_then(|(n, d)| (d > 0 && n > 0).then(|| f64::from(n) / f64::from(d)));
    match (physical, eq35.filter(|&v| v > 0)) {
        (Some(p), Some(e)) if p < 10.0 => Some(format!("{e}mm")),
        (Some(p), _) => Some(format!("{:.0}mm", p.round().max(1.0))),
        (None, Some(e)) => Some(format!("{e}mm")),
        (None, None) => None,
    }
}

// ---------------------------------------------------------------------------
// 轻量纯 Rust EXIF TIFF 块解析（读 JPEG APP1 / PNG eXIf / TIFF）
// ---------------------------------------------------------------------------

/// 从 TIFF 字节流解析 [`ExifData`] 与 IFD0 `Orientation`（1–8）。
/// 数据损坏或不含 EXIF 时静默返回默认值，不阻断照片打开。
pub fn parse_exif_tiff(bytes: &[u8]) -> (ExifData, u16) {
    let bytes = bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes);
    let mut exif = ExifData::default();
    let mut orientation = 1u16;
    if bytes.len() < 8 {
        return (exif, orientation);
    }
    let big = match &bytes[..4] {
        [b'I', b'I', 42, 0] => false,
        [b'M', b'M', 0, 42] => true,
        _ => return (exif, orientation),
    };
    let reader = TiffBuf { bytes, big };
    let ifd0_offset = reader.u32_at(4).unwrap_or(0) as usize;

    let mut exif_ifd_offset = None;
    let mut gps_ifd_offset = None;

    for entry in reader.read_ifd(ifd0_offset) {
        match entry.tag {
            TAG_MAKE => exif.make = reader.ascii(&entry),
            TAG_MODEL => exif.model = reader.ascii(&entry),
            TAG_ORIENTATION => {
                if let Some(v) = reader.first_u16(&entry) {
                    orientation = v;
                }
            }
            TAG_DATE_TIME => exif.date_time = reader.ascii(&entry),
            TAG_ARTIST => exif.artist = reader.ascii(&entry),
            TAG_COPYRIGHT => exif.copyright = reader.ascii(&entry),
            TAG_EXIF_IFD => exif_ifd_offset = reader.first_u32(&entry).map(|v| v as usize),
            TAG_GPS_IFD => gps_ifd_offset = reader.first_u32(&entry).map(|v| v as usize),
            _ => {}
        }
    }

    if let Some(offset) = exif_ifd_offset {
        for entry in reader.read_ifd(offset) {
            match entry.tag {
                TAG_EXPOSURE_TIME => exif.exposure_time = reader.first_rational(&entry),
                TAG_F_NUMBER => exif.f_number = reader.first_rational(&entry),
                TAG_EXPOSURE_PROGRAM => exif.exposure_program = reader.first_u16(&entry),
                TAG_ISO_SPEED_RATINGS => exif.iso_speed_ratings = reader.first_u16(&entry),
                TAG_DATE_TIME_ORIGINAL => exif.date_time_original = reader.ascii(&entry),
                TAG_CREATE_DATE => exif.create_date = reader.ascii(&entry),
                TAG_OFFSET_TIME => exif.offset_time = reader.ascii(&entry),
                TAG_OFFSET_TIME_ORIGINAL => exif.offset_time_original = reader.ascii(&entry),
                TAG_OFFSET_TIME_DIGITIZED => exif.offset_time_digitized = reader.ascii(&entry),
                TAG_EXPOSURE_BIAS => exif.exposure_bias = reader.first_srational(&entry),
                TAG_METERING_MODE => exif.metering_mode = reader.first_u16(&entry),
                TAG_LIGHT_SOURCE => exif.light_source = reader.first_u16(&entry),
                TAG_FLASH => exif.flash = reader.first_u16(&entry),
                TAG_FOCAL_LENGTH => exif.focal_length = reader.first_rational(&entry),
                TAG_SUB_SEC_TIME => exif.sub_sec_time = reader.ascii(&entry),
                TAG_SUB_SEC_TIME_ORIGINAL => exif.sub_sec_time_original = reader.ascii(&entry),
                TAG_SUB_SEC_TIME_DIGITIZED => exif.sub_sec_time_digitized = reader.ascii(&entry),
                TAG_EXPOSURE_MODE => exif.exposure_mode = reader.first_u16(&entry),
                TAG_WHITE_BALANCE => exif.white_balance = reader.first_u16(&entry),
                TAG_FOCAL_LENGTH_35MM => exif.focal_length_35mm = reader.first_u16(&entry),
                TAG_SCENE_CAPTURE_TYPE => exif.scene_capture_type = reader.first_u16(&entry),
                TAG_LENS_SPEC => exif.lens_spec = reader.rationals_4(&entry),
                TAG_LENS_MAKE => exif.lens_make = reader.ascii(&entry),
                TAG_LENS_MODEL => exif.lens_model = reader.ascii(&entry),
                _ => {}
            }
        }
    }

    if let Some(offset) = gps_ifd_offset {
        let mut gps = ExifGps::default();
        let mut any = false;
        for entry in reader.read_ifd(offset) {
            match entry.tag {
                TAG_GPS_VERSION_ID => {
                    if let Some(b) = reader.entry_slice(&entry)
                        && b.len() >= 4
                    {
                        gps.version_id = Some([b[0], b[1], b[2], b[3]]);
                        any = true;
                    }
                }
                TAG_GPS_LATITUDE_REF => {
                    gps.latitude_ref = reader.ascii(&entry);
                    any |= gps.latitude_ref.is_some();
                }
                TAG_GPS_LATITUDE => {
                    gps.latitude = reader.rationals_3(&entry);
                    any |= gps.latitude.is_some();
                }
                TAG_GPS_LONGITUDE_REF => {
                    gps.longitude_ref = reader.ascii(&entry);
                    any |= gps.longitude_ref.is_some();
                }
                TAG_GPS_LONGITUDE => {
                    gps.longitude = reader.rationals_3(&entry);
                    any |= gps.longitude.is_some();
                }
                TAG_GPS_ALTITUDE_REF => {
                    if let Some(b) = reader.entry_slice(&entry)
                        && !b.is_empty()
                    {
                        gps.altitude_ref = Some(b[0]);
                        any = true;
                    }
                }
                TAG_GPS_ALTITUDE => {
                    gps.altitude = reader.first_rational(&entry);
                    any |= gps.altitude.is_some();
                }
                TAG_GPS_TIMESTAMP => {
                    gps.timestamp = reader.rationals_3(&entry);
                    any |= gps.timestamp.is_some();
                }
                TAG_GPS_DATE_STAMP => {
                    gps.date_stamp = reader.ascii(&entry);
                    any |= gps.date_stamp.is_some();
                }
                _ => {}
            }
        }
        if any {
            exif.gps = Some(gps);
        }
    }

    (exif, orientation)
}

struct TiffEntry {
    tag: u16,
    ty: u16,
    count: usize,
    value_field: [u8; 4],
}

struct TiffBuf<'a> {
    bytes: &'a [u8],
    big: bool,
}

impl<'a> TiffBuf<'a> {
    fn u16_at(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.bytes.get(at..at + 2)?.try_into().ok()?;
        Some(if self.big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if self.big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn i32_at(&self, at: usize) -> Option<i32> {
        self.u32_at(at).map(|v| v as i32)
    }

    fn read_ifd(&self, offset: usize) -> Vec<TiffEntry> {
        let Some(count) = self.u16_at(offset) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut pos = offset + 2;
        for _ in 0..count {
            if pos + 12 > self.bytes.len() {
                break;
            }
            let tag = self.u16_at(pos).unwrap();
            let ty = self.u16_at(pos + 2).unwrap();
            let cnt = self.u32_at(pos + 4).unwrap() as usize;
            let value_field: [u8; 4] = self.bytes[pos + 8..pos + 12].try_into().unwrap();
            out.push(TiffEntry {
                tag,
                ty,
                count: cnt,
                value_field,
            });
            pos += 12;
        }
        out
    }

    fn type_size(ty: u16) -> Option<usize> {
        match ty {
            1 | 2 | 6 | 7 => Some(1),
            3 | 8 => Some(2),
            4 | 9 | 11 => Some(4),
            5 | 10 | 12 => Some(8),
            _ => None,
        }
    }

    fn raw_bytes(&self, entry: &TiffEntry) -> Option<&[u8]> {
        let elem = Self::type_size(entry.ty)?;
        let total = entry.count.checked_mul(elem)?;
        if total <= 4 {
            return None;
        }
        let off = if self.big {
            u32::from_be_bytes(entry.value_field)
        } else {
            u32::from_le_bytes(entry.value_field)
        } as usize;
        self.bytes.get(off..off.checked_add(total)?)
    }

    fn entry_slice<'b>(&'a self, entry: &'b TiffEntry) -> Option<&'b [u8]>
    where
        'a: 'b,
    {
        let elem = Self::type_size(entry.ty)?;
        let total = entry.count.checked_mul(elem)?;
        if total <= 4 {
            Some(&entry.value_field[..total])
        } else {
            self.raw_bytes(entry)
        }
    }

    fn ascii(&self, entry: &TiffEntry) -> Option<String> {
        if entry.ty != 2 {
            return None;
        }
        let slice = self.entry_slice(entry)?;
        let text = String::from_utf8_lossy(slice)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        (!text.is_empty()).then_some(text)
    }

    fn first_u16(&self, entry: &TiffEntry) -> Option<u16> {
        let slice = self.entry_slice(entry)?;
        match entry.ty {
            3 if slice.len() >= 2 => {
                let b = [slice[0], slice[1]];
                Some(if self.big {
                    u16::from_be_bytes(b)
                } else {
                    u16::from_le_bytes(b)
                })
            }
            4 if slice.len() >= 4 => {
                let b = [slice[0], slice[1], slice[2], slice[3]];
                let v = if self.big {
                    u32::from_be_bytes(b)
                } else {
                    u32::from_le_bytes(b)
                };
                u16::try_from(v).ok()
            }
            _ => None,
        }
    }

    fn first_u32(&self, entry: &TiffEntry) -> Option<u32> {
        let slice = self.entry_slice(entry)?;
        match entry.ty {
            4 if slice.len() >= 4 => {
                let b = [slice[0], slice[1], slice[2], slice[3]];
                Some(if self.big {
                    u32::from_be_bytes(b)
                } else {
                    u32::from_le_bytes(b)
                })
            }
            3 if slice.len() >= 2 => {
                let b = [slice[0], slice[1]];
                Some(u32::from(if self.big {
                    u16::from_be_bytes(b)
                } else {
                    u16::from_le_bytes(b)
                }))
            }
            _ => None,
        }
    }

    fn first_rational(&self, entry: &TiffEntry) -> Option<(u32, u32)> {
        if entry.ty != 5 || entry.count < 1 {
            return None;
        }
        let off = if self.big {
            u32::from_be_bytes(entry.value_field)
        } else {
            u32::from_le_bytes(entry.value_field)
        } as usize;
        Some((self.u32_at(off)?, self.u32_at(off + 4)?))
    }

    fn first_srational(&self, entry: &TiffEntry) -> Option<(i32, i32)> {
        if entry.ty != 10 || entry.count < 1 {
            return None;
        }
        let off = if self.big {
            u32::from_be_bytes(entry.value_field)
        } else {
            u32::from_le_bytes(entry.value_field)
        } as usize;
        Some((self.i32_at(off)?, self.i32_at(off + 4)?))
    }

    fn rationals_3(&self, entry: &TiffEntry) -> Option<[(u32, u32); 3]> {
        if entry.ty != 5 || entry.count < 3 {
            return None;
        }
        let off = if self.big {
            u32::from_be_bytes(entry.value_field)
        } else {
            u32::from_le_bytes(entry.value_field)
        } as usize;
        Some([
            (self.u32_at(off)?, self.u32_at(off + 4)?),
            (self.u32_at(off + 8)?, self.u32_at(off + 12)?),
            (self.u32_at(off + 16)?, self.u32_at(off + 20)?),
        ])
    }

    fn rationals_4(&self, entry: &TiffEntry) -> Option<[(u32, u32); 4]> {
        if entry.ty != 5 || entry.count < 4 {
            return None;
        }
        let off = if self.big {
            u32::from_be_bytes(entry.value_field)
        } else {
            u32::from_le_bytes(entry.value_field)
        } as usize;
        Some([
            (self.u32_at(off)?, self.u32_at(off + 4)?),
            (self.u32_at(off + 8)?, self.u32_at(off + 12)?),
            (self.u32_at(off + 16)?, self.u32_at(off + 20)?),
            (self.u32_at(off + 24)?, self.u32_at(off + 28)?),
        ])
    }
}

// ---------------------------------------------------------------------------
// 构造标准小端 TIFF EXIF 块（供 JPEG APP1 嵌入）
// ---------------------------------------------------------------------------

/// 拼装小端 TIFF 格式的 EXIF 数据块（不含 `"Exif\0\0"` 前缀，由 `JpegEncoder` 自动补写）。
/// `Orientation` 固定写 `1`（导出像素已转正），写入 `Software` 和 `ImageDescription`。
pub fn build_exif_tiff_block(exif: &ExifData, software: &str, description: &str) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut tiff = TiffEncoder::new(&mut out).expect("内存 TIFF 编码器不会失败");
    let exif_offset = write_exif_sub_ifd(&mut tiff, exif).ok().flatten();
    let gps_offset = write_gps_sub_ifd(&mut tiff, exif).ok().flatten();

    let mut ifd0 = tiff.image_directory().expect("内存 IFD0 不会失败");
    let _ = ifd0.write_tag(Tag::ImageDescription, description);
    if let Some(make) = &exif.make {
        let _ = ifd0.write_tag(Tag::Make, make.as_str());
    }
    if let Some(model) = &exif.model {
        let _ = ifd0.write_tag(Tag::Model, model.as_str());
    }
    let _ = ifd0.write_tag(Tag::Orientation, 1u16);
    let _ = ifd0.write_tag(Tag::Software, software);
    if let Some(dt) = &exif.date_time {
        let _ = ifd0.write_tag(Tag::DateTime, dt.as_str());
    }
    if let Some(artist) = &exif.artist {
        let _ = ifd0.write_tag(Tag::Artist, artist.as_str());
    }
    if let Some(copyright) = &exif.copyright {
        let _ = ifd0.write_tag(Tag::Copyright, copyright.as_str());
    }
    if let Some(off) = exif_offset {
        let _ = ifd0.write_tag(Tag::Unknown(TAG_EXIF_IFD), off);
    }
    if let Some(off) = gps_offset {
        let _ = ifd0.write_tag(Tag::Unknown(TAG_GPS_IFD), off);
    }
    let _ = ifd0.finish();
    out.into_inner()
}

/// 在 16 位 TIFF 导出时，先写出独立的 ExifIFD / GPSInfo 子目录并返回偏移。
pub fn write_tiff_sub_ifds<W: Write + Seek>(
    tiff: &mut TiffEncoder<W, TiffKindStandard>,
    exif: &ExifData,
) -> ::tiff::TiffResult<(Option<u32>, Option<u32>)> {
    let exif_off = write_exif_sub_ifd(tiff, exif)?;
    let gps_off = write_gps_sub_ifd(tiff, exif)?;
    Ok((exif_off, gps_off))
}

/// 把主图元数据（ICC、Software、ImageDescription、IFD0 EXIF 字段及子目录指针）写进主图目录。
pub fn write_tiff_main_tags<W: Write + Seek>(
    dir: &mut DirectoryEncoder<'_, W, TiffKindStandard>,
    exif: &ExifData,
    software: &str,
    description: &str,
    icc: &[u8],
    exif_ifd_offset: Option<u32>,
    gps_ifd_offset: Option<u32>,
) -> ::tiff::TiffResult<()> {
    dir.write_tag(Tag::ImageDescription, description)?;
    if let Some(make) = &exif.make {
        dir.write_tag(Tag::Make, make.as_str())?;
    }
    if let Some(model) = &exif.model {
        dir.write_tag(Tag::Model, model.as_str())?;
    }
    dir.write_tag(Tag::Orientation, 1u16)?;
    dir.write_tag(Tag::Software, software)?;
    if let Some(dt) = &exif.date_time {
        dir.write_tag(Tag::DateTime, dt.as_str())?;
    }
    if let Some(artist) = &exif.artist {
        dir.write_tag(Tag::Artist, artist.as_str())?;
    }
    if let Some(copyright) = &exif.copyright {
        dir.write_tag(Tag::Copyright, copyright.as_str())?;
    }
    dir.write_tag(Tag::IccProfile, icc)?;
    if let Some(off) = exif_ifd_offset {
        dir.write_tag(Tag::Unknown(TAG_EXIF_IFD), off)?;
    }
    if let Some(off) = gps_ifd_offset {
        dir.write_tag(Tag::Unknown(TAG_GPS_IFD), off)?;
    }
    Ok(())
}

fn write_exif_sub_ifd<W: Write + Seek>(
    tiff: &mut TiffEncoder<W, TiffKindStandard>,
    exif: &ExifData,
) -> ::tiff::TiffResult<Option<u32>> {
    let has_any = exif.exposure_time.is_some()
        || exif.f_number.is_some()
        || exif.exposure_program.is_some()
        || exif.iso_speed_ratings.is_some()
        || exif.date_time_original.is_some()
        || exif.create_date.is_some()
        || exif.offset_time.is_some()
        || exif.offset_time_original.is_some()
        || exif.offset_time_digitized.is_some()
        || exif.exposure_bias.is_some()
        || exif.metering_mode.is_some()
        || exif.light_source.is_some()
        || exif.flash.is_some()
        || exif.focal_length.is_some()
        || exif.sub_sec_time.is_some()
        || exif.sub_sec_time_original.is_some()
        || exif.sub_sec_time_digitized.is_some()
        || exif.exposure_mode.is_some()
        || exif.white_balance.is_some()
        || exif.focal_length_35mm.is_some()
        || exif.scene_capture_type.is_some()
        || exif.lens_spec.is_some()
        || exif.lens_make.is_some()
        || exif.lens_model.is_some();
    if !has_any {
        return Ok(None);
    }

    let mut dir = tiff.extra_directory()?;
    // EXIF 2.32 版本标识（4 字节 UNDEFINED "0232"）。
    write_undefined(&mut dir, TAG_EXIF_VERSION, b"0232")?;
    if let Some((n, d)) = exif.exposure_time {
        write_rationals(&mut dir, TAG_EXPOSURE_TIME, &[(n, d)])?;
    }
    if let Some((n, d)) = exif.f_number {
        write_rationals(&mut dir, TAG_F_NUMBER, &[(n, d)])?;
    }
    if let Some(v) = exif.exposure_program {
        dir.write_tag(Tag::Unknown(TAG_EXPOSURE_PROGRAM), v)?;
    }
    if let Some(v) = exif.iso_speed_ratings {
        dir.write_tag(Tag::Unknown(TAG_ISO_SPEED_RATINGS), v)?;
    }
    if let Some(s) = &exif.date_time_original {
        dir.write_tag(Tag::Unknown(TAG_DATE_TIME_ORIGINAL), s.as_str())?;
    }
    if let Some(s) = &exif.create_date {
        dir.write_tag(Tag::Unknown(TAG_CREATE_DATE), s.as_str())?;
    }
    if let Some(s) = &exif.offset_time {
        dir.write_tag(Tag::Unknown(TAG_OFFSET_TIME), s.as_str())?;
    }
    if let Some(s) = &exif.offset_time_original {
        dir.write_tag(Tag::Unknown(TAG_OFFSET_TIME_ORIGINAL), s.as_str())?;
    }
    if let Some(s) = &exif.offset_time_digitized {
        dir.write_tag(Tag::Unknown(TAG_OFFSET_TIME_DIGITIZED), s.as_str())?;
    }
    if let Some((n, d)) = exif.exposure_bias {
        write_srationals(&mut dir, TAG_EXPOSURE_BIAS, &[(n, d)])?;
    }
    if let Some(v) = exif.metering_mode {
        dir.write_tag(Tag::Unknown(TAG_METERING_MODE), v)?;
    }
    if let Some(v) = exif.light_source {
        dir.write_tag(Tag::Unknown(TAG_LIGHT_SOURCE), v)?;
    }
    if let Some(v) = exif.flash {
        dir.write_tag(Tag::Unknown(TAG_FLASH), v)?;
    }
    if let Some((n, d)) = exif.focal_length {
        write_rationals(&mut dir, TAG_FOCAL_LENGTH, &[(n, d)])?;
    }
    if let Some(s) = &exif.sub_sec_time {
        dir.write_tag(Tag::Unknown(TAG_SUB_SEC_TIME), s.as_str())?;
    }
    if let Some(s) = &exif.sub_sec_time_original {
        dir.write_tag(Tag::Unknown(TAG_SUB_SEC_TIME_ORIGINAL), s.as_str())?;
    }
    if let Some(s) = &exif.sub_sec_time_digitized {
        dir.write_tag(Tag::Unknown(TAG_SUB_SEC_TIME_DIGITIZED), s.as_str())?;
    }
    if let Some(v) = exif.exposure_mode {
        dir.write_tag(Tag::Unknown(TAG_EXPOSURE_MODE), v)?;
    }
    if let Some(v) = exif.white_balance {
        dir.write_tag(Tag::Unknown(TAG_WHITE_BALANCE), v)?;
    }
    if let Some(v) = exif.focal_length_35mm {
        dir.write_tag(Tag::Unknown(TAG_FOCAL_LENGTH_35MM), v)?;
    }
    if let Some(v) = exif.scene_capture_type {
        dir.write_tag(Tag::Unknown(TAG_SCENE_CAPTURE_TYPE), v)?;
    }
    if let Some(spec) = exif.lens_spec {
        write_rationals(&mut dir, TAG_LENS_SPEC, &spec)?;
    }
    if let Some(s) = &exif.lens_make {
        dir.write_tag(Tag::Unknown(TAG_LENS_MAKE), s.as_str())?;
    }
    if let Some(s) = &exif.lens_model {
        dir.write_tag(Tag::Unknown(TAG_LENS_MODEL), s.as_str())?;
    }
    let off = dir.finish_with_offsets()?;
    Ok(Some(off.offset))
}

fn write_gps_sub_ifd<W: Write + Seek>(
    tiff: &mut TiffEncoder<W, TiffKindStandard>,
    exif: &ExifData,
) -> ::tiff::TiffResult<Option<u32>> {
    let Some(gps) = &exif.gps else {
        return Ok(None);
    };
    let mut dir = tiff.extra_directory()?;
    let ver = gps.version_id.unwrap_or([2, 3, 0, 0]);
    dir.write_tag(Tag::Unknown(TAG_GPS_VERSION_ID), &ver[..])?;
    if let Some(s) = &gps.latitude_ref {
        dir.write_tag(Tag::Unknown(TAG_GPS_LATITUDE_REF), s.as_str())?;
    }
    if let Some(r) = gps.latitude {
        write_rationals(&mut dir, TAG_GPS_LATITUDE, &r)?;
    }
    if let Some(s) = &gps.longitude_ref {
        dir.write_tag(Tag::Unknown(TAG_GPS_LONGITUDE_REF), s.as_str())?;
    }
    if let Some(r) = gps.longitude {
        write_rationals(&mut dir, TAG_GPS_LONGITUDE, &r)?;
    }
    if let Some(v) = gps.altitude_ref {
        dir.write_tag(Tag::Unknown(TAG_GPS_ALTITUDE_REF), v)?;
    }
    if let Some(r) = gps.altitude {
        write_rationals(&mut dir, TAG_GPS_ALTITUDE, &[r])?;
    }
    if let Some(r) = gps.timestamp {
        write_rationals(&mut dir, TAG_GPS_TIMESTAMP, &r)?;
    }
    if let Some(s) = &gps.date_stamp {
        dir.write_tag(Tag::Unknown(TAG_GPS_DATE_STAMP), s.as_str())?;
    }
    let off = dir.finish_with_offsets()?;
    Ok(Some(off.offset))
}

struct Undefined<'a>(&'a [u8]);

impl TiffValue for Undefined<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: Type = Type::UNDEFINED;

    fn count(&self) -> usize {
        self.0.len()
    }

    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.0)
    }
}

fn write_undefined<W: Write + Seek>(
    dir: &mut DirectoryEncoder<'_, W, TiffKindStandard>,
    tag: u16,
    bytes: &[u8],
) -> ::tiff::TiffResult<()> {
    dir.write_tag(Tag::Unknown(tag), Undefined(bytes))
}

fn write_rationals<W: Write + Seek>(
    dir: &mut DirectoryEncoder<'_, W, TiffKindStandard>,
    tag: u16,
    values: &[(u32, u32)],
) -> ::tiff::TiffResult<()> {
    let rs: Vec<Rational> = values.iter().map(|&(n, d)| Rational { n, d }).collect();
    dir.write_tag(Tag::Unknown(tag), &rs[..])
}

fn write_srationals<W: Write + Seek>(
    dir: &mut DirectoryEncoder<'_, W, TiffKindStandard>,
    tag: u16,
    values: &[(i32, i32)],
) -> ::tiff::TiffResult<()> {
    let rs: Vec<SRational> = values.iter().map(|&(n, d)| SRational { n, d }).collect();
    dir.write_tag(Tag::Unknown(tag), &rs[..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_tiff_block_round_trips_shooting_and_gps_tags() {
        let original = ExifData {
            make: Some("Nikon".into()),
            model: Some("Zf".into()),
            artist: Some("Photographer".into()),
            copyright: Some("CC0".into()),
            date_time: Some("2026:11:24 16:00:00".into()),
            date_time_original: Some("2026:11:24 15:30:00".into()),
            create_date: Some("2026:11:24 15:30:00".into()),
            exposure_time: Some((1, 250)),
            f_number: Some((28, 10)),
            iso_speed_ratings: Some(400),
            exposure_bias: Some((-1, 3)),
            focal_length: Some((50, 1)),
            focal_length_35mm: Some(50),
            lens_make: Some("NIKON".into()),
            lens_model: Some("NIKKOR Z 50mm f/1.8 S".into()),
            gps: Some(ExifGps {
                version_id: Some([2, 3, 0, 0]),
                latitude_ref: Some("N".into()),
                latitude: Some([(35, 1), (41, 1), (2200, 100)]),
                longitude_ref: Some("E".into()),
                longitude: Some([(139, 1), (41, 1), (3000, 100)]),
                altitude_ref: Some(0),
                altitude: Some((40, 1)),
                timestamp: Some([(6, 1), (30, 1), (0, 1)]),
                date_stamp: Some("2026:11:24".into()),
            }),
            ..ExifData::default()
        };

        let (sw, desc) =
            format_export_tags("0.1.0", "Kodak Portra 400", Some("Kodak Portra Endura"));
        let block = build_exif_tiff_block(&original, &sw, &desc);
        let (parsed, orientation) = parse_exif_tiff(&block);
        assert_eq!(orientation, 1);
        assert_eq!(parsed, original);
        // 验证 Software（0x0131）和 ImageDescription（0x010E）写进了 IFD0。
        let reader = TiffBuf {
            bytes: &block,
            big: false,
        };
        let ifd0_off = reader.u32_at(4).unwrap() as usize;
        let ifd0 = reader.read_ifd(ifd0_off);
        let got_sw = ifd0
            .iter()
            .find(|e| e.tag == 0x0131)
            .and_then(|e| reader.ascii(e));
        let got_desc = ifd0
            .iter()
            .find(|e| e.tag == 0x010E)
            .and_then(|e| reader.ascii(e));
        assert_eq!(got_sw.as_deref(), Some(sw.as_str()));
        assert_eq!(got_desc.as_deref(), Some(desc.as_str()));

        // 彩色正片（反转片）直扫不写 Print 字段。
        let (rev_sw, rev_desc) = format_export_tags("0.1.0", "Fujichrome Velvia 50", None);
        assert_eq!(rev_sw, "Spektrum 0.1.0");
        assert_eq!(rev_desc, "Film: Fujichrome Velvia 50");
    }

    #[test]
    fn shooting_summary_formats_camera_and_phone_exif() {
        let phone = ExifData {
            focal_length: Some((42, 10)),
            focal_length_35mm: Some(26),
            f_number: Some((16, 10)),
            exposure_time: Some((1, 1200)),
            iso_speed_ratings: Some(32),
            ..ExifData::default()
        };
        assert_eq!(
            super::format_shooting_summary(&phone).as_deref(),
            Some("26mm · f/1.6 · 1/1200s · ISO 32")
        );

        let camera = ExifData {
            focal_length: Some((50, 1)),
            f_number: Some((80, 10)),
            exposure_time: Some((2, 1)),
            iso_speed_ratings: Some(100),
            ..ExifData::default()
        };
        assert_eq!(
            super::format_shooting_summary(&camera).as_deref(),
            Some("50mm · f/8 · 2s · ISO 100")
        );

        assert_eq!(super::format_shooting_summary(&ExifData::default()), None);
    }
}
