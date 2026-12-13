//! 转正原片与构图有效区的几何关系（`docs/specs/composition.md`）。不改变胶片的物理画幅。

use crate::pipeline::Size;

#[cfg(test)]
mod tests;

/// 以转正原片为基准的非破坏性构图。默认值为完整原图。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Composition {
    /// 原片归一化边界 [左, 上, 右, 下]。
    pub crop: [f64; 4],
    /// 先沿原片左右镜像，再顺时针转若干个直角。
    pub mirror_x: bool,
    pub quarter_turns: u8,
    /// 当前画面的顺时针水平校正，单位度。
    pub straighten_degrees: f64,
    /// 最终宽高比，None 表示自由裁剪。
    pub aspect: Option<Size>,
}

impl Default for Composition {
    fn default() -> Self {
        Self {
            crop: [0.0, 0.0, 1.0, 1.0],
            mirror_x: false,
            quarter_turns: 0,
            straighten_degrees: 0.0,
            aspect: None,
        }
    }
}

impl Composition {
    pub fn rotate_clockwise(&mut self) {
        self.quarter_turns = self.quarter_turns.wrapping_add(1) % 4;
        if let Some(ratio) = &mut self.aspect {
            std::mem::swap(&mut ratio.width, &mut ratio.height);
        }
    }

    /// 在当前画面上做水平镜像，旋转方向随之反转。
    pub fn flip_horizontal(&mut self) {
        self.mirror_x = !self.mirror_x;
        self.quarter_turns = self.quarter_turns.wrapping_neg() % 4;
        self.straighten_degrees = -self.straighten_degrees;
    }

    /// 按原片分辨率求解一次，所有视口与图块共用。无效输入或输出不足一像素返回 None。
    pub fn layout(self, source: Size) -> Option<CompositionLayout> {
        let [l, t, r, b] = self.crop;
        if !self.crop.into_iter().all(|v| (0.0..=1.0).contains(&v))
            || !(-45.0..=45.0).contains(&self.straighten_degrees)
        {
            return None;
        }
        let (w, h) = (f64::from(source.width), f64::from(source.height));
        let (left, top) = ((l * w).round(), (t * h).round());
        let (width, height) = ((r * w).round() - left, (b * h).round() - top);
        if width < 1.0 || height < 1.0 {
            return None;
        }

        let (sin, cos) = self.straighten_degrees.to_radians().sin_cos();
        let (a, b, c, s) = match self.quarter_turns {
            0 => (width, height, cos, sin),
            1 => (height, width, -sin, cos),
            2 => (width, height, -cos, -sin),
            3 => (height, width, sin, -cos),
            _ => return None,
        };
        let (w, h) = match self.aspect {
            None => (a, b),
            Some(ratio) if ratio.pixels() == 0 => return None,
            Some(ratio) => {
                let (rw, rh) = (f64::from(ratio.width), f64::from(ratio.height));
                (a.min(b * rw / rh), b.min(a * rh / rw))
            }
        };
        let scale = (a / (cos * w + sin.abs() * h))
            .min(b / (sin.abs() * w + cos * h))
            .min(1.0);
        let (w, h) = ((w * scale).floor(), (h * scale).floor());
        if w < 1.0 || h < 1.0 {
            return None;
        }

        // 逆变换的两列。直角无残角时精确为 0 或 ±1。
        let sign = if self.mirror_x { -1.0 } else { 1.0 };
        let dx = [sign * c, -s];
        let dy = [sign * s, c];
        let mut origin = [
            left + (width - w * dx[0] - h * dy[0]) * 0.5,
            top + (height - w * dx[1] - h * dy[1]) * 0.5,
        ];
        if self.straighten_degrees == 0.0 {
            origin = origin.map(f64::floor);
        }
        Some(CompositionLayout {
            image_size: Size::new(w as u32, h as u32),
            origin,
            dx,
            dy,
        })
    }
}

/// 有效区左上角与两条单位轴在原片上的位置和方向，不含外扩边框。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompositionLayout {
    pub image_size: Size,
    pub origin: [f64; 2],
    pub dx: [f64; 2],
    pub dy: [f64; 2],
}

impl CompositionLayout {
    pub fn image_to_source(self, [x, y]: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|i| self.origin[i] + self.dx[i] * x + self.dy[i] * y)
    }

    pub fn source_to_image(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (x, y) = (x - self.origin[0], y - self.origin[1]);
        [self.dx, self.dy].map(|axis| x * axis[0] + y * axis[1])
    }
}
