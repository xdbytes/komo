//! 从 DNG 与主流拜耳 RAW 文件提取需要保留的 EXIF 元数据（OUT-01，D-36 第 7 条）。

use rawler::decoders::RawMetadata;
use rawler::exif::{Exif, ExifGPS};
use rawler::formats::tiff::{IFD, Rational, SRational};
use serde::{Deserialize, Serialize};

use crate::tags;

/// 提取出的拍摄 EXIF 元数据（与具体文件格式无关，供桌面与 Web 导出写回 JPEG / TIFF）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawExif {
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
    pub gps: Option<RawExifGps>,
}

/// 保留的 GPS EXIF 标签（D-36 第 7 条：保留原图 EXIF，不设去除 GPS 选项）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawExifGps {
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

fn rat(r: Rational) -> (u32, u32) {
    (r.n, r.d)
}

fn srat(r: SRational) -> (i32, i32) {
    (r.n, r.d)
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn from_gps(gps: &ExifGPS) -> RawExifGps {
    RawExifGps {
        version_id: gps.gps_version_id,
        latitude_ref: non_empty(gps.gps_latitude_ref.clone()),
        latitude: gps.gps_latitude.map(|a| a.map(rat)),
        longitude_ref: non_empty(gps.gps_longitude_ref.clone()),
        longitude: gps.gps_longitude.map(|a| a.map(rat)),
        altitude_ref: gps.gps_altitude_ref,
        altitude: gps.gps_altitude.map(rat),
        timestamp: gps.gps_timestamp.map(|a| a.map(rat)),
        date_stamp: non_empty(gps.gps_date_stamp.clone()),
    }
}

fn from_rawler_exif(
    exif: &Exif,
    make: Option<String>,
    model: Option<String>,
    focal_length_35mm: Option<u16>,
) -> RawExif {
    let iso = exif
        .iso_speed_ratings
        .or_else(|| exif.iso_speed.and_then(|v| u16::try_from(v).ok()))
        .or_else(|| {
            exif.recommended_exposure_index
                .and_then(|v| u16::try_from(v).ok())
        });
    RawExif {
        make: non_empty(make),
        model: non_empty(model),
        artist: non_empty(exif.artist.clone()),
        copyright: non_empty(exif.copyright.clone()),
        date_time: non_empty(exif.modify_date.clone()),
        date_time_original: non_empty(exif.date_time_original.clone()),
        create_date: non_empty(exif.create_date.clone()),
        offset_time: non_empty(exif.offset_time.clone()),
        offset_time_original: non_empty(exif.offset_time_original.clone()),
        offset_time_digitized: non_empty(exif.offset_time_digitized.clone()),
        sub_sec_time: non_empty(exif.sub_sec_time.clone()),
        sub_sec_time_original: non_empty(exif.sub_sec_time_original.clone()),
        sub_sec_time_digitized: non_empty(exif.sub_sec_time_digitized.clone()),
        exposure_time: exif.exposure_time.map(rat),
        f_number: exif.fnumber.map(rat),
        iso_speed_ratings: iso,
        exposure_bias: exif.exposure_bias.map(srat),
        focal_length: exif.focal_length.map(rat),
        focal_length_35mm,
        exposure_program: exif.exposure_program,
        metering_mode: exif.metering_mode,
        light_source: exif.light_source,
        flash: exif.flash,
        exposure_mode: exif.exposure_mode,
        white_balance: exif.white_balance,
        scene_capture_type: exif.scene_capture_type,
        lens_make: non_empty(exif.lens_make.clone()),
        lens_model: non_empty(exif.lens_model.clone()),
        lens_spec: exif.lens_spec.map(|a| a.map(rat)),
        gps: exif.gps.as_ref().map(from_gps),
    }
}

/// 从 DNG 的根 IFD 提取 EXIF（包含 ExifIFD 与 GPSInfo）。
pub(crate) fn from_dng_ifd(root: &IFD) -> RawExif {
    let make = tags::ascii_str(root, tags::MAKE);
    let model = tags::ascii_str(root, tags::MODEL);
    let focal_35 = root
        .sub
        .get(&0x8769)
        .and_then(|ifds| ifds.first())
        .and_then(|exif_ifd| tags::uint(exif_ifd, 0xA405))
        .and_then(|v| u16::try_from(v).ok());
    match Exif::new(root) {
        Ok(exif) => from_rawler_exif(&exif, make, model, focal_35),
        Err(_) => RawExif {
            make: non_empty(make),
            model: non_empty(model),
            focal_length_35mm: focal_35,
            ..RawExif::default()
        },
    }
}

/// 从 rawler 6 品牌 RAW 解码器返回的 `RawMetadata` 提取 EXIF。
pub(crate) fn from_rawler_metadata(meta: &RawMetadata, focal_length_35mm: Option<u16>) -> RawExif {
    from_rawler_exif(
        &meta.exif,
        Some(meta.make.clone()),
        Some(meta.model.clone()),
        focal_length_35mm,
    )
}
