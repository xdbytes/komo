//! 照片条缩略图的常规照片退路：TIFF 里没有内嵌预览时整张解码出 sRGB 小图（桌面与 Web 共用，同一条规则）。
//!
//! 1. 整张解码（[`crate::decode_bytes`]，和打开照片同一条路：转正、ICC → 引擎色彩空间说明）；
//! 2. 引擎的线性化查表（输入转换规格 3.1）逐像素转成线性值，同时按 `n × n` 的块求平均缩小，
//!    免得为 4500 万像素先摊开一整幅 f64 图；
//! 3. 引擎的面积平均与工作空间矩阵（规格 3.2、3.3，[`trace_pixel`]）缩到要的长边，再用引擎的 sRGB 显示编码。
//!
//! 常规照片本来就是显示参考的，不做自动测光。

use image::RgbImage;
use spektrum_core::display_encode::DisplaySpace;
use spektrum_core::display_encode::reference::encode_image;
use spektrum_core::input_transform::reference::{
    linearize_all, linearize_all_8, linearize_scaled, trace_pixel,
};
use spektrum_core::pipeline::Size;

use crate::{DecodedPhoto, PhotoError, PixelFormat, decode_bytes};

/// 照片字节流（常规照片：TIFF、JPEG、PNG）整张解码，出长边不超过 `long_side` 的 sRGB 小图。
pub fn decoded_thumbnail_bytes(bytes: &[u8], long_side: u32) -> Result<RgbImage, PhotoError> {
    Ok(decoded_thumbnail(
        &decode_bytes(bytes, u32::MAX)?,
        long_side,
    ))
}

/// 已解码的照片出长边不超过 `long_side` 的 sRGB 小图（见模块说明）。
pub fn decoded_thumbnail(photo: &DecodedPhoto, long_side: u32) -> RgbImage {
    let long_side = long_side.max(1);
    let (width, height) = (photo.size.width as usize, photo.size.height as usize);
    let factor = (width.max(height) / long_side as usize).clamp(1, width.min(height).max(1));
    let binned = Size::new((width / factor) as u32, (height / factor) as u32);
    let linear = bin_linear(photo, factor, binned);

    let size = fit_long_side(binned, long_side);
    let matrix = photo.color_space.to_working_space_matrix();
    let working: Vec<[f64; 3]> = (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .map(|(x, y)| trace_pixel(&linear, &matrix, binned, size, x, y).output)
        .collect();
    let rgb = encode_image(DisplaySpace::Srgb, size.width, size.height, &working).concat();
    RgbImage::from_raw(size.width, size.height, rgb).expect("像素数和尺寸相符")
}

/// 逐像素线性化（规格 3.1，引擎的查表），按 `factor × factor` 的块求平均，得到 `binned` 那么大的线性图。
fn bin_linear(photo: &DecodedPhoto, factor: usize, binned: Size) -> Vec<[f64; 3]> {
    let width = photo.size.width as usize;
    let (out_w, out_h) = (binned.width as usize, binned.height as usize);
    let curves = photo.color_space.curves();
    let scaled = photo.color_space.alpha_is_denominator();
    let tables = match photo.pixel_format {
        PixelFormat::Rgba16 if !scaled => Some(curves.each_ref().map(linearize_all)),
        PixelFormat::Rgba8 => Some(curves.each_ref().map(linearize_all_8)),
        PixelFormat::Rgba16 => None,
    };
    let bpp = photo.pixel_format.bytes_per_pixel();
    let linear_at = |index: usize| -> [f64; 3] {
        let p = &photo.pixels[index * bpp..(index + 1) * bpp];
        match photo.pixel_format {
            PixelFormat::Rgba8 => {
                let tables = tables.as_ref().expect("8 位有查表");
                [0, 1, 2].map(|k| tables[k][usize::from(p[k])])
            }
            PixelFormat::Rgba16 => {
                let code = |k: usize| u16::from_ne_bytes([p[2 * k], p[2 * k + 1]]);
                match &tables {
                    Some(tables) => [0, 1, 2].map(|k| tables[k][usize::from(code(k))]),
                    None => [0, 1, 2].map(|k| linearize_scaled(code(k), code(3))),
                }
            }
        }
    };
    let mut out = vec![[0f64; 3]; out_w * out_h];
    let count = (factor * factor) as f64;
    for (by, row) in out.chunks_exact_mut(out_w.max(1)).enumerate() {
        for y in by * factor..(by + 1) * factor {
            for (bx, sum) in row.iter_mut().enumerate() {
                for x in bx * factor..(bx + 1) * factor {
                    let value = linear_at(y * width + x);
                    for k in 0..3 {
                        sum[k] += value[k];
                    }
                }
            }
        }
        for sum in row.iter_mut() {
            *sum = sum.map(|v| v / count);
        }
    }
    out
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
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

    use super::decoded_thumbnail_bytes;

    fn encode(image: RgbImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::from(image)
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    /// 没有 ICC 的 sRGB 图：纯色块缩小后码值不变（线性化 → 平均 → 编码回 sRGB 是往返）。
    #[test]
    fn flat_srgb_colors_survive_the_round_trip() {
        let image = RgbImage::from_fn(640, 400, |x, _| {
            if x < 320 {
                Rgb([200, 60, 30])
            } else {
                Rgb([20, 120, 220])
            }
        });
        let thumb = decoded_thumbnail_bytes(&encode(image, ImageFormat::Png), 160).unwrap();
        assert_eq!(thumb.dimensions(), (160, 100));
        let close =
            |got: &Rgb<u8>, want: [u8; 3]| got.0.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 1);
        assert!(
            close(thumb.get_pixel(10, 50), [200, 60, 30]),
            "{:?}",
            thumb.get_pixel(10, 50)
        );
        assert!(
            close(thumb.get_pixel(150, 50), [20, 120, 220]),
            "{:?}",
            thumb.get_pixel(150, 50)
        );
    }

    /// 16 位 TIFF（嵌入 sRGB 的 ICC，就是没有内嵌预览的那种）：转正后的尺寸、颜色都对。
    #[test]
    fn sixteen_bit_tiff_with_icc() {
        let size = spektrum_core::pipeline::Size::new(300, 600);
        let rgb16: Vec<u16> = (0..300 * 600)
            .flat_map(|_| [200 * 257, 60 * 257, 30 * 257])
            .collect();
        let bytes = crate::encode_tiff16_bytes(
            size,
            &rgb16,
            spektrum_core::export_encode::ExportSpace::Srgb,
            &crate::ExifData::default(),
            "test",
            "test",
            None,
        )
        .unwrap();
        let thumb = decoded_thumbnail_bytes(&bytes, 160).unwrap();
        assert_eq!(thumb.dimensions(), (80, 160));
        let got = thumb.get_pixel(40, 80).0;
        assert!(
            got.iter()
                .zip([200u8, 60, 30])
                .all(|(&g, w)| g.abs_diff(w) <= 1),
            "{got:?}"
        );
    }

    #[test]
    fn small_images_are_not_upscaled() {
        let image = RgbImage::from_pixel(90, 30, Rgb([128, 128, 128]));
        let thumb = decoded_thumbnail_bytes(&encode(image, ImageFormat::Png), 160).unwrap();
        assert_eq!(thumb.dimensions(), (90, 30));
    }
}
