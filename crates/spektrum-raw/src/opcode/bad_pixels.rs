//! 坏点修补：FixBadPixelsConstant、FixBadPixelsList（DNG 规范 1.7.1 第 111–112 页）。
//!
//! 只对拜耳阵列的单平面图有意义（规范：“in a Bayer pattern CFA image”），遇到多平面的图返回
//! `false`（可选的跳过，必需的报不支持）。规范只说“插值盖住坏点”，没规定怎么插；这里取同色
//! 邻居里好像素的平均：绿色取四个斜邻和上下左右隔一个的四个，红、蓝取上下左右和四角隔一个的
//! 八个；一个好邻居都没有时，再往外一圈（距离加倍）找。

use std::collections::HashSet;

use super::{Reader, Stage};
use crate::RawError;
use crate::planes::Planes;

/// BayerPhase（第 112 页）：0 左上是红，1 左上是绿（绿红行），2 左上是绿（绿蓝行），3 左上是蓝。
fn is_green(phase: u32, row: usize, col: usize) -> bool {
    let odd = (row + col) % 2 == 1;
    match phase {
        0 | 3 => odd,
        _ => !odd,
    }
}

/// 同色邻居的偏移（行, 列），`scale` 是 1 或 2（往外一圈）。
fn neighbours(green: bool, scale: isize) -> Vec<(isize, isize)> {
    let near: &[(isize, isize)] = if green {
        &[
            (-1, -1),
            (-1, 1),
            (1, -1),
            (1, 1),
            (-2, 0),
            (2, 0),
            (0, -2),
            (0, 2),
        ]
    } else {
        &[
            (-2, 0),
            (2, 0),
            (0, -2),
            (0, 2),
            (-2, -2),
            (-2, 2),
            (2, -2),
            (2, 2),
        ]
    };
    near.iter().map(|&(r, c)| (r * scale, c * scale)).collect()
}

/// 把 `bad` 里的像素换成同色好邻居的平均。邻居用修补之前的值。
fn patch(image: &mut Planes, phase: u32, bad: &HashSet<(usize, usize)>, stage: Stage) {
    let source = image.clone();
    let (height, width) = (image.height as isize, image.width as isize);
    for &(row, col) in bad {
        let green = is_green(phase, row, col);
        for scale in [1, 2] {
            let mut sum = 0.0f64;
            let mut count = 0u32;
            for (dr, dc) in neighbours(green, scale) {
                let (r, c) = (row as isize + dr, col as isize + dc);
                if r < 0 || c < 0 || r >= height || c >= width {
                    continue;
                }
                let (r, c) = (r as usize, c as usize);
                if bad.contains(&(r, c)) {
                    continue;
                }
                sum += f64::from(source.get(c, r, 0));
                count += 1;
            }
            if count > 0 {
                let index = image.index(col, row, 0);
                image.data[index] = stage.store((sum / f64::from(count)) as f32);
                break;
            }
        }
    }
}

fn read_phase(reader: &mut Reader<'_>) -> Result<u32, RawError> {
    let phase = reader.u32()?;
    if phase > 3 {
        return Err(reader.error(format!("BayerPhase 是 {phase}")));
    }
    Ok(phase)
}

/// FixBadPixelsConstant（第 111 页）：值等于 Constant 的像素是坏点。
pub(super) fn fix_constant(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "FixBadPixelsConstant");
    let constant = reader.u32()?;
    let phase = read_phase(&mut reader)?;
    reader.finish()?;
    if image.planes != 1 {
        return Ok(false);
    }
    // 第 1 阶段是原始整数，直接比；第 2、3 阶段按 16 位码值比。
    let target = match stage {
        Stage::One => constant as f32,
        Stage::Two | Stage::Three => constant as f32 / 65_535.0,
    };
    let mut bad = HashSet::new();
    for row in 0..image.height {
        for col in 0..image.width {
            if image.get(col, row, 0) == target {
                bad.insert((row, col));
            }
        }
    }
    patch(image, phase, &bad, stage);
    Ok(true)
}

/// FixBadPixelsList（第 112 页）：列出的点和矩形 [上, 左, 下, 右) 是坏点。
pub(super) fn fix_list(image: &mut Planes, params: &[u8], stage: Stage) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "FixBadPixelsList");
    let phase = read_phase(&mut reader)?;
    let points = reader.u32()? as usize;
    let rects = reader.u32()? as usize;
    let mut bad = HashSet::new();
    for _ in 0..points {
        let row = reader.u32()? as usize;
        let col = reader.u32()? as usize;
        if row < image.height && col < image.width {
            bad.insert((row, col));
        }
    }
    for _ in 0..rects {
        let top = reader.u32()? as usize;
        let left = reader.u32()? as usize;
        let bottom = (reader.u32()? as usize).min(image.height);
        let right = (reader.u32()? as usize).min(image.width);
        for row in top..bottom {
            for col in left..right {
                bad.insert((row, col));
            }
        }
    }
    reader.finish()?;
    if image.planes != 1 {
        return Ok(false);
    }
    patch(image, phase, &bad, stage);
    Ok(true)
}
