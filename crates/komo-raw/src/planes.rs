//! 解码途中的图：f32，按像素交错存放的若干个平面。

/// 宽 × 高 × 平面数的 f32 图，`data[(y · width + x) · planes + p]`。
///
/// 第 1 阶段（OpcodeList1 之前和期间）存的是原始的整数值（0–65535）；第 5 章线性化以后是
/// 线性参考值，0 是黑电平、1 是白电平（DNG 规范第 5 章）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Planes {
    pub width: usize,
    pub height: usize,
    pub planes: usize,
    pub data: Vec<f32>,
}

impl Planes {
    pub fn new(width: usize, height: usize, planes: usize) -> Self {
        Self {
            width,
            height,
            planes,
            data: vec![0.0; width * height * planes],
        }
    }

    pub fn index(&self, x: usize, y: usize, plane: usize) -> usize {
        (y * self.width + x) * self.planes + plane
    }

    pub fn get(&self, x: usize, y: usize, plane: usize) -> f32 {
        self.data[self.index(x, y, plane)]
    }

    /// 一行的全部采样（宽 × 平面数个）。
    pub fn row(&self, y: usize) -> &[f32] {
        let stride = self.width * self.planes;
        &self.data[y * stride..(y + 1) * stride]
    }

    /// 裁出 [left, left + width) × [top, top + height)。调用方保证在图内。
    pub fn crop(&self, left: usize, top: usize, width: usize, height: usize) -> Self {
        let mut data = Vec::with_capacity(width * height * self.planes);
        for y in top..top + height {
            let start = self.index(left, y, 0);
            data.extend_from_slice(&self.data[start..start + width * self.planes]);
        }
        Self {
            width,
            height,
            planes: self.planes,
            data,
        }
    }
}
