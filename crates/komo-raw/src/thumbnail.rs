//! 照片条缩略图的 RAW 退路：文件里没有内嵌预览时（安卓手机 Camera2 写的 DNG、Blackmagic 电影机的 CinemaDNG
//! 等只存原始数据），从原始数据直接出一张 sRGB 小图。桌面和 Web 端的照片条都先取内嵌预览
//! （`komo-photo::embedded`），取不到才走这里。
//!
//! 只为认图，不求和暗房画面一致，所以尽量省：
//!
//! 1. 解包、OpcodeList1、线性化、OpcodeList2 照整图路径做（[`crate::dng_stage_two`]；厂商 RAW 走
//!    `vendor`）；OpcodeList3（镜头畸变之类）跳过。
//! 2. **不去马赛克**：拜耳阵列按 `n × n` 的块（`n` 是偶数）各颜色分别求平均，直接得到三平面的小图；
//!    LinearRaw 按块求平均。块的大小让小图长边不小于要的长边。
//! 3. 小图照整图路径做裁切量化 → 高光恢复 → 转向（[`develop::develop_image`]）。
//! 4. 颜色全用引擎：输入转换（相机色 → 工作空间，含面积平均缩到要的尺寸）、确定性自动测光（规格第 20 节）、
//!    sRGB 显示编码，都是 `komo-core` 的 f64 参考实现，不另写一份。

use std::path::Path;

use komo_core::display_encode::DisplaySpace;
use komo_core::display_encode::reference::encode_image;
use komo_core::film::auto_exposure;
use komo_core::input_transform::SourceColorSpace;
use komo_core::input_transform::reference::transform_image;
use komo_core::pipeline::Size;
use rawler::rawsource::RawSource;
use rayon::prelude::*;

use crate::demosaic::Cfa;
use crate::develop::{Crop, PreparedBayer, develop_image};
use crate::planes::Planes;
use crate::tags::Mosaic;
use crate::{DngStageTwo, Prepared, RawError, RawPhoto, dng_stage_two, is_dng_bytes, is_dng_file};

/// sRGB 的 8 位小图，R、G、B 交错，行优先，已按文件的方向转正。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// 从 RAW 文件的原始数据出一张长边不超过 `long_side` 的小图（见模块说明）。
pub fn thumbnail_file(path: &Path, long_side: u32) -> Result<Thumbnail, RawError> {
    let source = RawSource::new(path).map_err(RawError::Io)?;
    let quick = if is_dng_file(path).map_err(RawError::Io)? {
        quick_dng(&source)?
    } else {
        Quick::from_prepared(crate::vendor::prepare_vendor_raw(path, &source, u32::MAX)?)?
    };
    finish(quick, long_side)
}

/// 同 [`thumbnail_file`]，文件在内存里（Web 端）。`file_name` 用来认厂商 RAW 的扩展名。
pub fn thumbnail_bytes(
    bytes: &[u8],
    file_name: &str,
    long_side: u32,
) -> Result<Thumbnail, RawError> {
    let source = RawSource::new_from_slice(bytes);
    let quick = if is_dng_bytes(bytes) {
        quick_dng(&source)?
    } else {
        Quick::from_prepared(crate::vendor::prepare_vendor_raw_with_name(
            file_name,
            &source,
            u32::MAX,
        )?)?
    };
    finish(quick, long_side)
}

/// 去马赛克之前的图。
enum Quick {
    Bayer(Box<PreparedBayer>),
    /// LinearRaw：三平面，不用去马赛克。
    Linear(Box<DngStageTwo>),
}

impl Quick {
    fn from_prepared(prepared: Prepared) -> Result<Self, RawError> {
        match prepared {
            Prepared::Bayer(bayer) => Ok(Self::Bayer(Box::new(bayer))),
            // 厂商 RAW 一律是拜耳阵列；扩展名不像 DNG 的 DNG 才会到这里，已经整图解完，不值得再缩。
            Prepared::Finished(_) => Err(RawError::Malformed(
                "缩略图：这个文件按整图路径解码，不出小图".into(),
            )),
        }
    }
}

fn quick_dng(source: &RawSource) -> Result<Quick, RawError> {
    let stage = dng_stage_two(source, u32::MAX)?;
    Ok(match stage.layout.mosaic {
        Mosaic::Cfa(pattern) => Quick::Bayer(Box::new(PreparedBayer::new(
            stage.image,
            pattern,
            stage.trim,
            stage.layout.default_crop(),
            stage.orientation,
            stage.info,
        ))),
        Mosaic::Linear => Quick::Linear(Box::new(stage)),
    })
}

fn finish(quick: Quick, long_side: u32) -> Result<Thumbnail, RawError> {
    let photo = small_photo(quick, long_side.max(1) as usize)?;
    colorize(&photo, long_side.max(1))
}

/// 第 2、3 步：按块求平均缩小，再裁切量化 → 高光恢复 → 转向。
fn small_photo(quick: Quick, long_side: usize) -> Result<RawPhoto, RawError> {
    let (image, cfa, crop, orientation, info) = match quick {
        Quick::Bayer(bayer) => (
            bayer.cfa,
            Some(Cfa::new(bayer.pattern, bayer.trim)),
            bayer.crop,
            bayer.orientation,
            bayer.info,
        ),
        Quick::Linear(stage) => {
            let crop = Crop::resolve(&stage.image, stage.layout.default_crop(), stage.trim);
            (stage.image, None, crop, stage.orientation, stage.info)
        }
    };
    let period = cfa.map_or(1, Cfa::period);
    let factor = bin_factor(crop.width.max(crop.height), long_side, period);
    let binned = bin(&image, cfa, factor);
    drop(image);
    if binned.width == 0 || binned.height == 0 {
        return Err(RawError::Malformed("缩略图：图太小".into()));
    }
    let left = (crop.left / factor).min(binned.width - 1);
    let top = (crop.top / factor).min(binned.height - 1);
    let crop = Crop {
        left,
        top,
        width: (crop.width / factor).clamp(1, binned.width - left),
        height: (crop.height / factor).clamp(1, binned.height - top),
    };
    Ok(develop_image(binned, crop, orientation, info, true))
}

/// 块的边长：小图长边不小于 `long_side`；CFA 阵列需为周期的整数倍（拜耳 2、X-Trans 6，每块含整数个色块周期）。
fn bin_factor(crop_long: usize, long_side: usize, period: usize) -> usize {
    let factor = (crop_long / long_side).max(1);
    if period <= 1 {
        factor
    } else {
        ((factor / period) * period).max(period)
    }
}

/// 按 `factor × factor` 的块求平均，得到三平面的图（宽高向下取整，多出的边不要）。拜耳阵列每块里各颜色分别
/// 平均；`cfa` 是 `None` 时 `image` 已是三平面。
fn bin(image: &Planes, cfa: Option<Cfa>, factor: usize) -> Planes {
    let (width, height) = (image.width / factor, image.height / factor);
    let mut out = Planes::new(width, height, 3);
    if width == 0 || height == 0 {
        return out;
    }
    out.data
        .par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(by, row)| {
            for (bx, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let mut sum = [0f64; 3];
                let mut count = [0u32; 3];
                for y in by * factor..(by + 1) * factor {
                    let samples = image.row(y);
                    for x in bx * factor..(bx + 1) * factor {
                        match cfa {
                            Some(cfa) => {
                                let c = cfa.color(y, x);
                                sum[c] += f64::from(samples[x]);
                                count[c] += 1;
                            }
                            None => {
                                for c in 0..3 {
                                    sum[c] += f64::from(samples[x * 3 + c]);
                                    count[c] += 1;
                                }
                            }
                        }
                    }
                }
                for c in 0..3 {
                    pixel[c] = (sum[c] / f64::from(count[c].max(1))) as f32;
                }
            }
        });
    out
}

/// 第 4 步：引擎的输入转换（缩到长边 `long_side`）→ 自动测光 → sRGB 显示编码。
fn colorize(photo: &RawPhoto, long_side: u32) -> Result<Thumbnail, RawError> {
    let color_space = SourceColorSpace::from_camera(&photo.camera)
        .map_err(|error| RawError::Malformed(format!("缩略图：相机色彩标签算不出来：{error}")))?;
    let codes: Vec<[u16; 4]> = photo
        .pixels
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| [0, 1, 2, 3].map(|k| u16::from_ne_bytes([p[2 * k], p[2 * k + 1]])))
        .collect();
    let source = Size::new(photo.width, photo.height);
    let size = fit_long_side(source, long_side);
    let linear: Vec<[f64; 3]> = transform_image(&color_space, &codes, source, size)
        .into_iter()
        .map(|trace| trace.output)
        .collect();
    let gain = auto_exposure(size, &linear).exp2();
    let exposed: Vec<[f64; 3]> = linear.iter().map(|c| c.map(|v| v * gain)).collect();
    let rgb = encode_image(DisplaySpace::Srgb, size.width, size.height, &exposed).concat();
    Ok(Thumbnail {
        width: size.width,
        height: size.height,
        rgb,
    })
}

/// 等比缩到长边不超过 `long_side`，不放大。
fn fit_long_side(source: Size, long_side: u32) -> Size {
    let longest = source.width.max(source.height).max(1);
    if longest <= long_side {
        return source;
    }
    let scale = f64::from(long_side) / f64::from(longest);
    Size::new(
        ((f64::from(source.width) * scale).round() as u32).clamp(1, long_side),
        ((f64::from(source.height) * scale).round() as u32).clamp(1, long_side),
    )
}

#[cfg(test)]
mod tests {
    use super::{Cfa, Planes, bin, bin_factor, fit_long_side};
    use crate::demosaic::CfaPattern;
    use komo_core::pipeline::Size;

    #[test]
    fn bin_factor_keeps_the_long_side_and_bayer_blocks_even() {
        assert_eq!(bin_factor(4032, 160, 2), 24);
        assert_eq!(bin_factor(4000, 160, 2), 24);
        assert_eq!(bin_factor(4000, 160, 1), 25);
        assert_eq!(bin_factor(200, 160, 2), 2);
        assert_eq!(bin_factor(200, 160, 1), 1);
        assert_eq!(bin_factor(6240, 160, 6), 36);
        assert_eq!(bin_factor(200, 160, 6), 6);
    }

    #[test]
    fn bayer_blocks_average_each_color_separately() {
        // RGGB，红 1、绿 2、蓝 3；4×4 的图按 2 合并成 2×2。
        let pattern = CfaPattern::Bayer([[0, 1], [1, 2]]);
        let mut image = Planes::new(4, 4, 1);
        for y in 0..4 {
            for x in 0..4 {
                let value = [[1.0, 2.0], [2.0, 3.0]][y % 2][x % 2];
                image.data[y * 4 + x] = value;
            }
        }
        let out = bin(&image, Some(Cfa::new(pattern, [0, 0])), 2);
        assert_eq!((out.width, out.height, out.planes), (2, 2, 3));
        for pixel in out.data.as_chunks::<3>().0 {
            assert_eq!(*pixel, [1.0, 2.0, 3.0]);
        }
        // TrimBounds 裁掉 1 列：图案跟着移，结果不变。
        let shifted = Planes {
            width: 3,
            height: 4,
            planes: 1,
            data: (0..4).flat_map(|y| image.row(y)[1..].to_vec()).collect(),
        };
        let out = bin(&shifted, Some(Cfa::new(pattern, [1, 0])), 2);
        assert_eq!((out.width, out.height), (1, 2));
        assert_eq!(&out.data[..3], [1.0, 2.0, 3.0]);
    }

    #[test]
    fn linear_blocks_average_every_plane() {
        let image = Planes {
            width: 2,
            height: 1,
            planes: 3,
            data: vec![0.0, 0.2, 0.4, 1.0, 0.4, 0.0],
        };
        let out = bin(&image, None, 1);
        assert_eq!(out.data, image.data);
        let image = Planes {
            width: 2,
            height: 2,
            planes: 3,
            data: [0.0, 0.2, 0.4, 1.0, 0.4, 0.0].repeat(2),
        };
        let out = bin(&image, None, 2);
        assert_eq!(out.data.len(), 3);
        for (got, want) in out.data.iter().zip([0.5, 0.3, 0.2]) {
            assert!((got - want).abs() < 1e-6, "{got} ≠ {want}");
        }
    }

    #[test]
    fn fit_long_side_keeps_aspect_without_upscaling() {
        assert_eq!(
            fit_long_side(Size::new(4032, 3024), 160),
            Size::new(160, 120)
        );
        assert_eq!(fit_long_side(Size::new(100, 50), 160), Size::new(100, 50));
    }

    /// 对照真文件：`KOMO_THUMB_FILES=a.dng:b.dng KOMO_THUMB_OUT=bench-out/thumbs
    /// cargo test --release -p komo-raw -- --ignored real_thumbnails --nocapture`。
    #[test]
    #[ignore = "要真 RAW：设 KOMO_THUMB_FILES、KOMO_THUMB_OUT"]
    fn real_thumbnails() {
        let files = std::env::var("KOMO_THUMB_FILES").expect("设 KOMO_THUMB_FILES");
        let out =
            std::path::PathBuf::from(std::env::var("KOMO_THUMB_OUT").expect("设 KOMO_THUMB_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        for path in std::env::split_paths(&files) {
            let start = std::time::Instant::now();
            let thumb = super::thumbnail_file(&path, 320)
                .unwrap_or_else(|error| panic!("{}：{error}", path.display()));
            println!(
                "{}：{}×{}，{:.0} ms",
                path.file_name().unwrap().display(),
                thumb.width,
                thumb.height,
                start.elapsed().as_secs_f64() * 1e3
            );
            let name = path.file_stem().unwrap().to_string_lossy().into_owned() + ".png";
            let file = std::fs::File::create(out.join(name)).unwrap();
            let mut encoder = png::Encoder::new(file, thumb.width, thumb.height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&thumb.rgb)
                .unwrap();
        }
    }
}
