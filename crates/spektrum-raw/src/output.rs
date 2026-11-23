//! 最后一步：默认裁切、方向，量化成交给引擎的 16 位码值（胶片模型规格第 3.1 节）。

use rayon::prelude::*;

use crate::Orientation;
use crate::planes::Planes;

/// 交给引擎的像素：R、G、B、A 交错的 16 位码值（本机字节序），A 是 65535。
pub(crate) struct Output {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// 线性参考值 → 16 位码值：round(65535 · v)，v 先裁到 [0, 1]（黑电平以下的裁成 0）。
pub(crate) fn quantize(value: f32) -> u16 {
    (f64::from(value).clamp(0.0, 1.0) * 65_535.0).round() as u16
}

/// `crop` 是默认裁切 [左, 上, 宽, 高]（相对有效区），`trim` 是 TrimBounds 已经裁掉的左、上边。
pub(crate) fn finish(
    image: &Planes,
    crop: [usize; 4],
    trim: [usize; 2],
    orientation: Orientation,
) -> Output {
    debug_assert_eq!(image.planes, 3);
    // 默认裁切按有效区的坐标给，TrimBounds 裁过的要扣掉，再限制在图里。
    let left = crop[0].saturating_sub(trim[0]).min(image.width - 1);
    let top = crop[1].saturating_sub(trim[1]).min(image.height - 1);
    let width = crop[2].min(image.width - left);
    let height = crop[3].min(image.height - top);
    let (out_width, out_height) = if orientation.transposes() {
        (height, width)
    } else {
        (width, height)
    };
    let mut bytes = vec![0u8; out_width * out_height * 8];
    bytes
        .par_chunks_mut(out_width * 8)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..out_width {
                let (sx, sy) = orientation.source(x, y, width, height);
                let index = image.index(left + sx, top + sy, 0);
                let pixel = &mut row[x * 8..x * 8 + 8];
                for k in 0..3 {
                    pixel[2 * k..2 * k + 2]
                        .copy_from_slice(&quantize(image.data[index + k]).to_ne_bytes());
                }
                pixel[6..8].copy_from_slice(&u16::MAX.to_ne_bytes());
            }
        });
    Output {
        width: out_width,
        height: out_height,
        bytes,
    }
}
