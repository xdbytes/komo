//! 逐像素的操作：MapTable、MapPolynomial、GainMap、DeltaPerRow/Column、ScalePerRow/Column
//! （DNG 规范 1.7.1 第 113–119 页）。

use super::{Area, Reader, Stage};
use crate::RawError;
use crate::planes::Planes;

/// 对区域里的每个受影响的采样做 `f(行, 列, 平面在区域里的序号, 值)`，结果按阶段裁剪。
fn for_each_in_area(
    image: &mut Planes,
    area: &Area,
    stage: Stage,
    mut f: impl FnMut(usize, usize, usize, f32) -> f32,
) {
    let planes = area.plane_range(image);
    let rows: Vec<usize> = area.rows(image).collect();
    let cols: Vec<usize> = area.cols(image).collect();
    for &row in &rows {
        for &col in &cols {
            for plane in planes.clone() {
                let index = image.index(col, row, plane);
                let value = image.data[index];
                image.data[index] = stage.store(f(row, col, plane - area.plane, value));
            }
        }
    }
}

/// MapTable（第 113 页）：区域里的值查 16 位表。第 2、3 阶段的值先换成 16 位整数
/// （round(65535 · x)）查表、再除回去（照 SDK：这个操作按 16 位整数的缓冲处理）。超出表长的
/// 取最后一项（照 SDK 的 `ReplicateLastEntry`）。
pub(super) fn map_table(image: &mut Planes, params: &[u8], stage: Stage) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "MapTable");
    let area = Area::read(&mut reader)?;
    let count = reader.u32()? as usize;
    if count == 0 || count > 0x1_0000 {
        return Err(reader.error(format!("表有 {count} 项")));
    }
    let table = (0..count)
        .map(|_| reader.u16())
        .collect::<Result<Vec<u16>, _>>()?;
    reader.finish()?;
    let lookup = |code: f32| f32::from(table[(code as usize).min(count - 1)]);
    for_each_in_area(image, &area, stage, |_, _, _, value| match stage {
        Stage::One => lookup(value.clamp(0.0, 65_535.0)),
        Stage::Two | Stage::Three => lookup((value.clamp(0.0, 1.0) * 65_535.0).round()) / 65_535.0,
    });
    Ok(true)
}

/// MapPolynomial（第 114 页）：y = Σ cⱼ xʲ，次数不超过 8。第 1 阶段的 x、y 是原始整数
/// （照 SDK，系数按整数单位用），第 2、3 阶段是 0–1。
pub(super) fn map_polynomial(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "MapPolynomial");
    let area = Area::read(&mut reader)?;
    let degree = reader.u32()? as usize;
    if degree > 8 {
        return Err(reader.error(format!("次数 {degree} 超过 8")));
    }
    let coefficients = (0..=degree)
        .map(|_| reader.finite())
        .collect::<Result<Vec<f64>, _>>()?;
    reader.finish()?;
    for_each_in_area(image, &area, stage, |_, _, _, value| {
        let x = f64::from(value);
        coefficients.iter().rev().fold(0.0, |acc, &c| acc * x + c) as f32
    });
    Ok(true)
}

/// DeltaPerRow 等四个操作的区别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// 加一个数（第 1 阶段按原始整数单位）。
    Delta,
    /// 乘一个数。
    Scale,
}

fn per_line_values(reader: &mut Reader<'_>, expected: usize) -> Result<Vec<f32>, RawError> {
    let count = reader.u32()? as usize;
    // 规范要求 Count 和受影响的行（列）数相等（第 117 页）；少了就不知道后面的行用什么。
    if count < expected {
        return Err(reader.error(format!("有 {count} 个值，受影响的有 {expected} 个")));
    }
    let values = (0..count)
        .map(|_| reader.f32())
        .collect::<Result<Vec<f32>, _>>()?;
    reader.finish()?;
    if values.iter().any(|v| !v.is_finite()) {
        return Err(reader.error("有非有限数"));
    }
    Ok(values)
}

fn combine(kind: Kind, value: f32, parameter: f32) -> f32 {
    match kind {
        Kind::Delta => value + parameter,
        Kind::Scale => value * parameter,
    }
}

/// DeltaPerRow（第 116 页）、ScalePerRow（第 118 页）。第 k 个值给区域里的第 k 个受影响的行。
pub(super) fn per_row(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
    kind: Kind,
) -> Result<bool, RawError> {
    let name = match kind {
        Kind::Delta => "DeltaPerRow",
        Kind::Scale => "ScalePerRow",
    };
    let mut reader = Reader::new(params, name);
    let area = Area::read(&mut reader)?;
    let values = per_line_values(&mut reader, area.row_count(image))?;
    let [top, _] = area.origin(image);
    for_each_in_area(image, &area, stage, |row, _, _, value| {
        combine(kind, value, values[(row - top) / area.row_pitch])
    });
    Ok(true)
}

/// DeltaPerColumn（第 117 页）、ScalePerColumn（第 119 页）。
pub(super) fn per_column(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
    kind: Kind,
) -> Result<bool, RawError> {
    let name = match kind {
        Kind::Delta => "DeltaPerColumn",
        Kind::Scale => "ScalePerColumn",
    };
    let mut reader = Reader::new(params, name);
    let area = Area::read(&mut reader)?;
    let values = per_line_values(&mut reader, area.col_count(image))?;
    let [_, left] = area.origin(image);
    for_each_in_area(image, &area, stage, |_, col, _, value| {
        combine(kind, value, values[(col - left) / area.col_pitch])
    });
    Ok(true)
}

/// GainMap 的增益图（第 115–116 页）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GainTable {
    pub points: [usize; 2],
    pub spacing: [f64; 2],
    pub origin: [f64; 2],
    pub planes: usize,
    /// 先纵向、再横向、再平面。
    pub gains: Vec<f32>,
}

impl GainTable {
    /// 一个方向上的插值位置：(下标 1, 下标 2, 小数部分)。在第一个点之前、最后一个点之后取边上的点
    /// （第 116 页“Outside the gain map bounds, values are replicated from the edges”）。
    fn axis(&self, axis: usize, relative: f64) -> (usize, usize, f64) {
        let last = self.points[axis] - 1;
        let index = (relative - self.origin[axis]) / self.spacing[axis];
        if index.is_nan() || index <= 0.0 || last == 0 {
            (0, 0, 0.0)
        } else if index >= last as f64 {
            (last, last, 0.0)
        } else {
            let lower = index.floor() as usize;
            (lower, lower + 1, index - lower as f64)
        }
    }

    fn at(&self, v: usize, h: usize, plane: usize) -> f64 {
        f64::from(self.gains[(v * self.points[1] + h) * self.planes + plane])
    }

    /// 相对坐标 (纵, 横) 处第 `plane` 个平面的增益，双线性插值。
    pub fn gain(&self, relative_v: f64, relative_h: f64, plane: usize) -> f64 {
        let (v1, v2, fv) = self.axis(0, relative_v);
        let (h1, h2, fh) = self.axis(1, relative_h);
        let top = self.at(v1, h1, plane) * (1.0 - fh) + self.at(v1, h2, plane) * fh;
        let bottom = self.at(v2, h1, plane) * (1.0 - fh) + self.at(v2, h2, plane) * fh;
        top * (1.0 - fv) + bottom * fv
    }
}

/// GainMap（第 115–116 页）：区域里的值乘增益图双线性插值出的增益。
///
/// 增益图的原点和间隔是相对坐标，1.0 是整幅图的高或宽。像素的相对坐标取像素中心：
/// ((行 + 0.5) / 高, (列 + 0.5) / 宽)（照 SDK 的 `dng_gain_map_interpolator`）。受影响的平面比
/// 增益图的平面多时，多出来的用增益图的最后一个平面（规范）。
pub(super) fn gain_map(image: &mut Planes, params: &[u8], stage: Stage) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "GainMap");
    let area = Area::read(&mut reader)?;
    let points = [reader.u32()? as usize, reader.u32()? as usize];
    let spacing = [reader.finite()?, reader.finite()?];
    let origin = [reader.finite()?, reader.finite()?];
    let planes = reader.u32()? as usize;
    if points[0] == 0 || points[1] == 0 || planes == 0 {
        return Err(reader.error(format!("增益图是 {points:?} × {planes}")));
    }
    for axis in 0..2 {
        if points[axis] > 1 && (spacing[axis].is_nan() || spacing[axis] <= 0.0) {
            return Err(reader.error(format!("间隔是 {spacing:?}")));
        }
    }
    let count = points[0] * points[1] * planes;
    let gains = (0..count)
        .map(|_| reader.f32())
        .collect::<Result<Vec<f32>, _>>()?;
    reader.finish()?;
    if gains.iter().any(|g| !g.is_finite()) {
        return Err(reader.error("增益里有非有限数"));
    }
    let table = GainTable {
        points,
        spacing,
        origin,
        planes,
        gains,
    };
    let (height, width) = (image.height as f64, image.width as f64);
    for_each_in_area(image, &area, stage, |row, col, plane, value| {
        let gain = table.gain(
            (row as f64 + 0.5) / height,
            (col as f64 + 0.5) / width,
            plane.min(planes - 1),
        );
        (f64::from(value) * gain) as f32
    });
    Ok(true)
}
