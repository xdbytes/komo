//! 拜耳阵列去马赛克：用 rawler 的 PPG（D-20 的已知不足：质量中等，M3 先用）。

use rawler::cfa::{CFA, PlaneColor};
use rawler::imgop::sensor::Demosaic;
use rawler::imgop::sensor::bayer::ppg::PPGDemosaic;
use rawler::imgop::{Dim2, Point, Rect};
use rawler::pixarray::PixF32;

use crate::RawError;
use crate::planes::Planes;

/// PPG 在四边各留 3 个像素单独处理，图太小时它的边界循环会越界。
const MIN_SIZE: usize = 8;

/// 单平面的拜耳图 → R、G、B 三个平面。`pattern` 是相对有效区原点的 2×2 图案（平面号），
/// `trim` 是 OpcodeList2 的 TrimBounds 裁掉的左、上边：图案跟着移。
pub(crate) fn demosaic(
    image: Planes,
    pattern: [[u8; 2]; 2],
    trim: [usize; 2],
) -> Result<Planes, RawError> {
    debug_assert_eq!(image.planes, 1);
    if image.width < MIN_SIZE || image.height < MIN_SIZE {
        return Err(RawError::Malformed(format!(
            "有效区只有 {}×{}，太小",
            image.width, image.height
        )));
    }
    let name: String = (0..2)
        .flat_map(|row| (0..2).map(move |col| (row, col)))
        .map(
            |(row, col)| match pattern[(row + trim[1]) % 2][(col + trim[0]) % 2] {
                0 => 'R',
                1 => 'G',
                _ => 'B',
            },
        )
        .collect();
    let cfa = CFA::new(&name);
    let roi = Rect::new(Point::new(0, 0), Dim2::new(image.width, image.height));
    let pixels = PixF32::new_with(image.data, image.width, image.height);
    let rgb = PPGDemosaic::new().demosaic(&pixels, &cfa, &PlaneColor::new("RGB"), roi);
    Ok(Planes {
        width: rgb.width,
        height: rgb.height,
        planes: 3,
        data: rgb.flatten(),
    })
}
