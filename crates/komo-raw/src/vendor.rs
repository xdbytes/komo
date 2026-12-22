//! 主流 7 品牌 RAW 解码（IN-01，D-20、D-36 第 3 条）：
//! 佳能（CR2/CR3）、尼康（NEF/NRW）、索尼（ARW）、富士（RAF，含 6×6 X-Trans 与拜耳 GFX/X-A）、
//! 松下（RW2）、奥林巴斯/OM System（ORF/ORI）、宾得（PEF）。
//!
//! rawler 只负责格式解析、原始像素解压和相机标定参数提取；黑/白电平线性化、去马赛克、
//! 裁切方向和 16 位量化复用本 crate 与 DNG 相同的链路，并组装标准 [`CameraColor`] 交给引擎
//! 按 DNG 第 6 章统一换算（D-24）。

use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use komo_core::input_transform::reference::Mat3;
use komo_core::input_transform::{CameraColor, Illuminant};
use rawler::decoders::{FormatHint, RawDecodeParams, RawMetadata, WellKnownIFD};
use rawler::imgop::xyz::Illuminant as RawlerIlluminant;
use rawler::rawimage::{RawImage, RawImageData, RawPhotometricInterpretation};
use rawler::rawsource::RawSource;

use crate::demosaic::{CfaPattern, xtrans};
use crate::develop::{PhotoInfo, Prepared, PreparedBayer, camera_white};
use crate::exif::{self, RawExif};
use crate::planes::Planes;
use crate::tags::{self, Layout, Mosaic};
use crate::{Orientation, RawError, Unsupported, linearize, noise};

/// 支持的 7 品牌 RAW 扩展名（小写，不含 DNG）。
pub(crate) const SUPPORTED_VENDOR_EXTS: &[&str] = &[
    "cr2", "cr3", "nef", "nrw", "arw", "raf", "rw2", "orf", "ori", "pef",
];

/// 现在还不支持的常见 RAW 扩展名（路由到本模块给出“请转线性 DNG”的清晰提示）。
pub(crate) const UNSUPPORTED_RAW_EXTS: &[&str] = &[
    "x3f", "srw", "rwl", "3fr", "fff", "iiq", "dcr", "kdc", "mrw", "mef", "mos", "erf", "crw",
    "ari",
];

fn is_committed_format(hint: FormatHint) -> bool {
    matches!(
        hint,
        FormatHint::CR2
            | FormatHint::CR3
            | FormatHint::NEF
            | FormatHint::NRW
            | FormatHint::ARW
            | FormatHint::RAF
            | FormatHint::RW2
            | FormatHint::ORF
            | FormatHint::PEF
    )
}

fn format_hint_name(hint: FormatHint) -> String {
    format!("{hint:?}")
}

/// 解码非 DNG 的主流相机 RAW 文件，做到去马赛克之前。
pub(crate) fn prepare_vendor_raw(
    path: &Path,
    source: &RawSource,
    max_dimension: u32,
) -> Result<Prepared, RawError> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    prepare_vendor_raw_with_name(file_name, source, max_dimension)
}

/// 按文件名扩展名与内存 [`RawSource`] 解码非 DNG 主流相机 RAW（供桌面与 Web 共享），做到去马赛克之前。
pub(crate) fn prepare_vendor_raw_with_name(
    file_name: &str,
    source: &RawSource,
    max_dimension: u32,
) -> Result<Prepared, RawError> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if UNSUPPORTED_RAW_EXTS.contains(&ext.as_str()) {
        return Err(RawError::Unsupported(Unsupported::CameraFormat(
            ext.to_ascii_uppercase(),
        )));
    }

    let decoder = catch_rawler(|| rawler::get_decoder(source))?;
    let hint = decoder.format_hint();
    if hint == FormatHint::DNG {
        return crate::prepare_dng(source, max_dimension);
    }
    if !is_committed_format(hint) {
        return Err(RawError::Unsupported(Unsupported::CameraFormat(
            format_hint_name(hint),
        )));
    }

    let params = RawDecodeParams::default();
    let metadata = catch_rawler(|| decoder.raw_metadata(source, &params)).ok();
    let focal_35 = decoder
        .ifd(WellKnownIFD::Exif)
        .ok()
        .flatten()
        .and_then(|ifd| tags::uint(&ifd, 0xA405))
        .and_then(|v| u16::try_from(v).ok());
    let raw_image = catch_rawler(|| decoder.raw_image(source, &params, false))
        .map_err(|error| refine_decode_error(error, metadata.as_ref()))?;

    let exif_orientation = metadata.as_ref().and_then(|m| m.exif.orientation);
    let exif = metadata
        .as_ref()
        .map(|m| exif::from_rawler_metadata(m, focal_35))
        .unwrap_or_else(|| RawExif {
            make: (!raw_image.make.trim().is_empty()).then(|| raw_image.make.trim().to_string()),
            model: (!raw_image.model.trim().is_empty()).then(|| raw_image.model.trim().to_string()),
            focal_length_35mm: focal_35,
            ..RawExif::default()
        });

    convert_raw_image(raw_image, exif_orientation, exif, max_dimension)
}

/// 将 `rawler::RawImage` 经本 crate 线性化并组装 `CameraColor`，做到去马赛克之前（之后的一串见 `develop`）。
pub(crate) fn convert_raw_image(
    raw_image: RawImage,
    exif_orientation: Option<u16>,
    exif: RawExif,
    max_dimension: u32,
) -> Result<Prepared, RawError> {
    let width = raw_image.width;
    let height = raw_image.height;
    let cpp = raw_image.cpp;
    if width == 0 || height == 0 {
        return Err(RawError::Malformed(format!(
            "RAW 图像尺寸异常：{width}×{height}"
        )));
    }

    // 先拒收非拜耳的（佳能 sRAW/mRAW、尼康 sNEF、索尼小尺寸 RAW）：rawler 0.8.0 对佳能的多减一次
    // 黑电平（暗部全黑、发黄），另两种没有验证过。再拒收非方形像素的（尼康 D1X），画面会被压扁。
    if cpp == 3
        || matches!(
            raw_image.photometric,
            RawPhotometricInterpretation::LinearRaw
        )
    {
        return Err(RawError::Unsupported(Unsupported::ReducedRaw {
            camera: camera_name(&raw_image.clean_make, &raw_image.clean_model),
        }));
    }
    if raw_image
        .camera
        .default_scale
        .0
        .iter()
        .any(|[numerator, denominator]| numerator != denominator)
    {
        return Err(RawError::Unsupported(Unsupported::NonSquarePixels));
    }

    // 富士老款 SuperCCD 45° 旋转八边形传感器（非正交网格）暂不支持。
    if raw_image.fuji_rotation_width.is_some() {
        return Err(RawError::Unsupported(Unsupported::CameraSubformat {
            camera: camera_name(&raw_image.clean_make, &raw_image.clean_model),
            detail: "SuperCCD 45° 旋转阵列".into(),
        }));
    }

    // 有效区与默认裁切（rawler 的 active_area / crop_area 均为原图坐标，同 rawler/src/dng/writer.rs）。
    let active = match raw_image.active_area {
        Some(rect) => {
            let left = rect.p.x;
            let top = rect.p.y;
            let right = left.saturating_add(rect.d.w).min(width);
            let bottom = top.saturating_add(rect.d.h).min(height);
            if left >= right || top >= bottom {
                return Err(RawError::Malformed(format!("RAW 有效区不合法：{rect:?}")));
            }
            [top, left, bottom, right]
        }
        None => [0, 0, height, width],
    };
    let active_w = active[3] - active[1];
    let active_h = active[2] - active[0];

    // 校验 2×2 RGB 拜耳阵列或 6×6 富士 X-Trans 阵列；拒绝单色、四色等不支持的 CFA。
    let pattern =
        match &raw_image.photometric {
            RawPhotometricInterpretation::Cfa(cfg) => {
                if cpp != 1 {
                    return Err(RawError::Malformed(format!("CFA 图每像素有 {cpp} 个采样")));
                }
                let cfa = cfg.cfa.shift(active[1], active[0]);
                if cfa.width == 2 && cfa.height == 2 {
                    let mut pattern = [[0u8; 2]; 2];
                    let mut counts = [0usize; 3];
                    for (r, row) in pattern.iter_mut().enumerate() {
                        for (c, cell) in row.iter_mut().enumerate() {
                            let color = cfa.color_at(r, c);
                            if color > 2 {
                                return Err(RawError::Unsupported(Unsupported::CfaPattern(
                                    format!("{}×{}", cfa.width, cfa.height),
                                )));
                            }
                            *cell = color as u8;
                            counts[color] += 1;
                        }
                    }
                    if counts != [1, 2, 1] {
                        return Err(RawError::Unsupported(Unsupported::CfaPattern(format!(
                            "{}×{}",
                            cfa.width, cfa.height
                        ))));
                    }
                    CfaPattern::Bayer(pattern)
                } else if cfa.width == 6 && cfa.height == 6 {
                    let mut grid = [[0u8; 6]; 6];
                    for (r, row) in grid.iter_mut().enumerate() {
                        for (c, cell) in row.iter_mut().enumerate() {
                            let color = cfa.color_at(r, c);
                            if color > 2 {
                                return Err(RawError::Unsupported(Unsupported::CfaPattern(
                                    format!("{}×{}", cfa.width, cfa.height),
                                )));
                            }
                            *cell = color as u8;
                        }
                    }
                    if xtrans::find_shift(&grid).is_none() {
                        return Err(RawError::Unsupported(Unsupported::CfaPattern(format!(
                            "{}×{}",
                            cfa.width, cfa.height
                        ))));
                    }
                    CfaPattern::XTrans(grid)
                } else {
                    return Err(RawError::Unsupported(Unsupported::CfaPattern(format!(
                        "{}×{}",
                        cfa.width, cfa.height
                    ))));
                }
            }
            // LinearRaw 上面已经拒收。
            RawPhotometricInterpretation::LinearRaw | RawPhotometricInterpretation::BlackIsZero => {
                return Err(RawError::Unsupported(Unsupported::ColorChannels(1)));
            }
        };

    // 默认裁切转为相对有效区坐标（同 rawler/src/dng/writer.rs 第 212–215 行）。
    let (crop_origin, crop_size) = match raw_image.crop_area {
        Some(crop) => {
            let ox = crop.p.x.saturating_sub(active[1]);
            let oy = crop.p.y.saturating_sub(active[0]);
            let cw = crop.d.w.min(active_w.saturating_sub(ox)).max(1);
            let ch = crop.d.h.min(active_h.saturating_sub(oy)).max(1);
            ([ox as f64, oy as f64], [cw as f64, ch as f64])
        }
        None => ([0.0, 0.0], [active_w as f64, active_h as f64]),
    };

    // rawler 0.8.0 的 RawImage::orientation 常保留 Normal（TODO），优先以 EXIF 方向为准。
    let orientation_code = match raw_image.orientation {
        rawler::Orientation::Normal | rawler::Orientation::Unknown => {
            u64::from(exif_orientation.unwrap_or(1))
        }
        other => u64::from(other.to_u16()),
    };
    let orientation = Orientation::from_code(orientation_code);

    let crop_w = crop_size[0].round().max(1.0) as usize;
    let crop_h = crop_size[1].round().max(1.0) as usize;
    let (out_w, out_h) = orientation.output_size(crop_w, crop_h);
    if out_w > max_dimension as usize || out_h > max_dimension as usize {
        return Err(RawError::TooLarge {
            width: out_w as u32,
            height: out_h as u32,
            max: max_dimension,
        });
    }

    // 组装相机色彩标签（D-24：交给引擎按 DNG 第 6 章换算）。
    let camera = build_camera_color(&raw_image)?;

    // 黑电平按有效区起点移位（同 rawler/src/dng/writer.rs 第 247 行）。
    let shifted_black = raw_image.blacklevel.shift(active[1], active[0]);
    let black_repeat = [shifted_black.height.max(1), shifted_black.width.max(1)];
    let expected_black = black_repeat[0] * black_repeat[1] * cpp;
    let black: Vec<f64> = if shifted_black.levels.len() == expected_black {
        shifted_black
            .levels
            .iter()
            .map(|r| f64::from(r.n) / f64::from(r.d.max(1)))
            .collect()
    } else if let Some(first) = shifted_black.levels.first() {
        vec![f64::from(first.n) / f64::from(first.d.max(1)); expected_black]
    } else {
        vec![0.0; expected_black]
    };

    let white: Vec<f64> = if raw_image.whitelevel.0.len() == cpp {
        raw_image
            .whitelevel
            .0
            .iter()
            .map(|&v| f64::from(v))
            .collect()
    } else if let Some(&first) = raw_image.whitelevel.0.first() {
        vec![f64::from(first); cpp]
    } else {
        let bits = (raw_image.bps as u32).clamp(1, 16);
        vec![f64::from((1u32 << bits) - 1); cpp]
    };
    let white = match known_white_level(&raw_image.clean_make, &raw_image.clean_model) {
        Some(level) => vec![level; cpp],
        None => white,
    };

    let data = match raw_image.data {
        RawImageData::Integer(pixels) => pixels,
        RawImageData::Float(_) => return Err(RawError::Unsupported(Unsupported::FloatingPoint)),
    };
    let expected = width * height * cpp;
    if data.len() != expected {
        return Err(RawError::Malformed(format!(
            "RAW 解码采样数 {} 与 {}×{}×{} 不符",
            data.len(),
            width,
            height,
            cpp
        )));
    }

    let layout = Layout {
        width,
        height,
        samples: cpp,
        bits: (raw_image.bps as u32).clamp(1, 16),
        compression: 1,
        mosaic: Mosaic::Cfa(pattern),
        active,
        linearization: None,
        black_repeat,
        black,
        black_delta_h: None,
        black_delta_v: None,
        white,
        crop_origin,
        crop_size,
        opcode_lists: [None, None, None],
    };

    let raw_planes = Planes {
        width,
        height,
        planes: cpp,
        data: data.into_iter().map(f32::from).collect(),
    };
    let linear = linearize::linearize(&raw_planes, &layout)?;
    let white = camera_white(&camera);
    let info = PhotoInfo {
        noise: noise::measure(&linear, pattern, &layout, white),
        camera,
        skipped: Vec::new(),
        camera_name: camera_name(&raw_image.clean_make, &raw_image.clean_model),
        exif,
    };
    Ok(Prepared::Bayer(PreparedBayer::new(
        linear,
        pattern,
        [0, 0],
        layout.default_crop(),
        orientation,
        info,
    )))
}

/// 从 `rawler::RawImage` 组装引擎标准的 [`CameraColor`]（DNG 第 6 章，D-24）。
pub(crate) fn build_camera_color(raw: &RawImage) -> Result<CameraColor, RawError> {
    let mut camera = CameraColor::default();

    // 按确定顺序选取最多两组标定矩阵（优先 A/钨丝灯 与 D65/D55/D50，同 rawler/src/dng/writer.rs）。
    let mut entries: Vec<(u16, Mat3)> = Vec::new();
    for (&illu, flat) in &raw.color_matrix {
        if flat.len() == 9 {
            let m: Mat3 = [0, 1, 2].map(|r| [0, 1, 2].map(|c| f64::from(flat[r * 3 + c])));
            entries.push((u16::from(illu), m));
        } else if flat.len() % 3 == 0 && !flat.is_empty() {
            return Err(RawError::Unsupported(Unsupported::ColorChannels(
                (flat.len() / 3) as u32,
            )));
        }
    }

    if entries.is_empty() {
        // 退回到 xyz_to_cam（rawler 旧字段，D65 标定）。
        let m: Mat3 = [0, 1, 2].map(|r| [0, 1, 2].map(|c| f64::from(raw.xyz_to_cam[r][c])));
        let non_zero = m.iter().flatten().any(|&v| v != 0.0);
        if non_zero {
            entries.push((u16::from(RawlerIlluminant::D65), m));
        }
    }

    if entries.is_empty() {
        return Err(RawError::Malformed(
            "缺少相机色彩矩阵（ColorMatrix）".into(),
        ));
    }

    // 按光源代码排序，优先挑低色温 + 日光两组。
    entries.sort_by_key(|(code, _)| *code);
    let pick_slot = |list: &mut Vec<(u16, Mat3)>, preferred: &[u16]| -> Option<(u16, Mat3)> {
        for &code in preferred {
            if let Some(pos) = list.iter().position(|(c, _)| *c == code) {
                return Some(list.remove(pos));
            }
        }
        if !list.is_empty() {
            Some(list.remove(0))
        } else {
            None
        }
    };
    if let Some((code1, m1)) = pick_slot(&mut entries, &[17, 3, 24]) {
        camera.calibration_illuminant[0] = Some(Illuminant::LightSource(code1));
        camera.color_matrix[0] = Some(m1);
    }
    if let Some((code2, m2)) = pick_slot(&mut entries, &[21, 20, 23, 1]) {
        camera.calibration_illuminant[1] = Some(Illuminant::LightSource(code2));
        camera.color_matrix[1] = Some(m2);
    }

    // rawler 的 wb_coeffs 为相机增益，DNG 的 AsShotNeutral 是其倒数（同 rawler/src/dng/writer.rs 第 521 行）。
    let wb = raw.wb_coeffs;
    if wb[0].is_finite()
        && wb[1].is_finite()
        && wb[2].is_finite()
        && wb[0] > 0.0
        && wb[1] > 0.0
        && wb[2] > 0.0
    {
        camera.as_shot_neutral = Some([
            1.0 / f64::from(wb[0]),
            1.0 / f64::from(wb[1]),
            1.0 / f64::from(wb[2]),
        ]);
    }

    Ok(camera)
}

/// rawler 给错白电平的机型，按实际值改。佳能 EOS 1000D（Digital Rebel XS、Kiss F）是 12 位，饱和在 4095；
/// 它的 ColorData 和 14 位的 450D 同一个版本，里面写的是 16383，照用会暗两档、过曝处认不出来。
fn known_white_level(make: &str, model: &str) -> Option<f64> {
    let twelve_bit = matches!(model, "EOS 1000D" | "EOS Digital Rebel XS" | "EOS Kiss F");
    (make == "Canon" && twelve_bit).then_some(4095.0)
}

fn camera_name(make: &str, model: &str) -> String {
    format!("{} {}", make.trim(), model.trim())
        .trim()
        .to_string()
}

/// rawler 把“不支持的压缩”也报成解码失败（[`rawler::RawlerError::DecoderFailed`]），认得出的换成
/// 子格式不支持，免得界面说成文件损坏。现在认得出的：尼康高效率压缩（HE / HE*）。
pub(crate) fn refine_decode_error(error: RawError, metadata: Option<&RawMetadata>) -> RawError {
    match error {
        // rawler 0.8.0 的原文是 "NEF compression Some(HighEfficency) is not supported"（拼写如此），
        // HE* 是 HighEfficencyStar。
        RawError::Malformed(detail)
            if detail.starts_with("NEF compression") && detail.contains("HighEffic") =>
        {
            let detail = if detail.contains("Star") { "HE*" } else { "HE" };
            RawError::Unsupported(Unsupported::CameraSubformat {
                camera: metadata
                    .map(|m| camera_name(&m.make, &m.model))
                    .unwrap_or_default(),
                detail: detail.into(),
            })
        }
        other => other,
    }
}

fn catch_rawler<T>(f: impl FnOnce() -> rawler::Result<T>) -> Result<T, RawError> {
    let result = panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        RawError::Malformed(format!("rawler 解码时出错：{text}"))
    })?;
    result.map_err(|err| match err {
        rawler::RawlerError::Unsupported {
            what,
            model,
            make,
            mode,
        } => {
            let camera = format!("{make} {model}").trim().to_string();
            let detail = if mode.is_empty() {
                what
            } else {
                format!("{what} ({mode})")
            };
            RawError::Unsupported(Unsupported::CameraSubformat { camera, detail })
        }
        rawler::RawlerError::DecoderFailed(msg) => RawError::Malformed(msg),
    })
}
