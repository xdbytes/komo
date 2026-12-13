//! 无损构图与单张裁剪（规格 `docs/specs/composition.md` v1，EDIT-01 / D-46）。
//!
//! 职责边界：
//! - 描述转正原片与构图有效区之间的精确几何关系（不改变胶片的物理画幅、颗粒与光晕尺度）；
//! - 提供 f64 参考实现（[`reference`]）与 GPU 计算着色器（[`gpu::CompositionComposer`]）：
//!   1:1 纯裁剪、直角旋转与水平镜像走精确整数像素直通，水平校正与亚像素缩放采用线性 Rec.2020 归一化 Lanczos-3；
//! - 提供跨桌面 / Web / 移动端复用的裁剪舞台布局（[`CropStageLayout`]）与手柄拖拽求解。

pub mod gpu;
pub mod reference;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::film::spatial;
use crate::pipeline::Size;
use crate::schedule::RenderRegion;

pub use gpu::{CompositionComposer, CompositionDispatch};

/// 水平校正允许的最大绝对角度（度）。
pub const STRAIGHTEN_LIMIT: f64 = 45.0;

/// Lanczos-3 重采样核的单侧整数像素半径（支持域 6×6）。
pub const LANCZOS_RADIUS: u32 = 3;

/// 交互拖拽允许保留的最小构图有效边长（像素，极小原图自动放宽至原图尺寸）。
const MIN_DRAG_PIXELS: f64 = 16.0;

/// 内置固定宽高比预设（EDIT-01）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AspectPreset {
    Free,
    Original,
    Ratio1x1,
    Ratio3x2,
    Ratio4x3,
    Ratio4x5,
    Ratio16x9,
    Ratio65x24,
}

impl AspectPreset {
    /// 界面展示顺序（两行四列）。
    pub const ALL: [Self; 8] = [
        Self::Free,
        Self::Original,
        Self::Ratio1x1,
        Self::Ratio3x2,
        Self::Ratio4x3,
        Self::Ratio4x5,
        Self::Ratio16x9,
        Self::Ratio65x24,
    ];

    /// 稳定的机器标识（供 Web / 移动端序列化与本地化键对齐）。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Original => "original",
            Self::Ratio1x1 => "1:1",
            Self::Ratio3x2 => "3:2",
            Self::Ratio4x3 => "4:3",
            Self::Ratio4x5 => "4:5",
            Self::Ratio16x9 => "16:9",
            Self::Ratio65x24 => "65:24",
        }
    }

    /// 按固定整数比解析预设；`Original` 需传入转正原片尺寸与当前是否竖向。
    pub fn ratio_for(self, source: Size, portrait: bool) -> Option<Size> {
        let base = match self {
            Self::Free => return None,
            Self::Original => {
                let r = reduced_ratio(source.width.max(1), source.height.max(1));
                let is_src_portrait = r.height > r.width;
                return Some(if is_src_portrait == portrait {
                    r
                } else {
                    Size::new(r.height, r.width)
                });
            }
            Self::Ratio1x1 => return Some(Size::new(1, 1)),
            Self::Ratio3x2 => Size::new(3, 2),
            Self::Ratio4x3 => Size::new(4, 3),
            Self::Ratio4x5 => {
                return Some(if portrait {
                    Size::new(4, 5)
                } else {
                    Size::new(5, 4)
                });
            }
            Self::Ratio16x9 => Size::new(16, 9),
            Self::Ratio65x24 => Size::new(65, 24),
        };
        Some(if portrait {
            Size::new(base.height, base.width)
        } else {
            base
        })
    }

    /// 将当前 `aspect` 反向识别为匹配的预设（方向无关）。
    pub fn detect(aspect: Option<Size>, source: Size) -> Option<Self> {
        let Some(ratio) = aspect else {
            return Some(Self::Free);
        };
        if ratio.pixels() == 0 {
            return None;
        }
        let r = reduced_ratio(ratio.width, ratio.height);
        let (hi, lo) = if r.width >= r.height {
            (r.width, r.height)
        } else {
            (r.height, r.width)
        };
        // 优先匹配原图自身比例（当原图不是标准整数比时，保证“原比例”正确点亮）。
        let orig = reduced_ratio(source.width.max(1), source.height.max(1));
        let (ohi, olo) = if orig.width >= orig.height {
            (orig.width, orig.height)
        } else {
            (orig.height, orig.width)
        };
        let fixed = match (hi, lo) {
            (1, 1) => Some(Self::Ratio1x1),
            (3, 2) => Some(Self::Ratio3x2),
            (4, 3) => Some(Self::Ratio4x3),
            (5, 4) => Some(Self::Ratio4x5),
            (16, 9) => Some(Self::Ratio16x9),
            (65, 24) => Some(Self::Ratio65x24),
            _ => None,
        };
        if let Some(preset) = fixed {
            Some(preset)
        } else if (hi, lo) == (ohi, olo) {
            Some(Self::Original)
        } else {
            None
        }
    }
}

/// 约分非零正整数宽高比。
pub fn reduced_ratio(w: u32, h: u32) -> Size {
    let g = gcd(w.max(1), h.max(1));
    Size::new(w.max(1) / g, h.max(1) / g)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

mod option_aspect_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::pipeline::Size;

    pub fn serialize<S>(value: &Option<Size>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        value.map(|s| [s.width, s.height]).serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Size>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Option::<[u32; 2]>::deserialize(deserializer)?;
        Ok(raw.map(|[w, h]| Size::new(w, h)))
    }
}

fn default_crop() -> [f64; 4] {
    [0.0, 0.0, 1.0, 1.0]
}

/// 以转正原片为基准的非破坏性构图。默认值为完整原图。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Composition {
    /// 原片归一化边界 [左, 上, 右, 下]。
    #[serde(default = "default_crop")]
    pub crop: [f64; 4],
    /// 先沿原片左右镜像，再顺时针转若干个直角。
    pub mirror_x: bool,
    pub quarter_turns: u8,
    /// 当前画面的顺时针水平校正，单位度（[-45.0, +45.0]）。
    pub straighten_degrees: f64,
    /// 最终宽高比，None 表示自由裁剪。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "option_aspect_serde"
    )]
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
    /// 顺时针旋转 90°（同步交换固定宽高比，保持构图内容随画面一起旋转）。
    pub fn rotate_clockwise(&mut self) {
        self.quarter_turns = self.quarter_turns.wrapping_add(1) % 4;
        if let Some(ratio) = &mut self.aspect {
            std::mem::swap(&mut ratio.width, &mut ratio.height);
        }
    }

    /// 逆时针旋转 90°（[`Self::rotate_clockwise`] 的严格逆操作）。
    pub fn rotate_counterclockwise(&mut self) {
        self.quarter_turns = (self.quarter_turns % 4 + 3) % 4;
        if let Some(ratio) = &mut self.aspect {
            std::mem::swap(&mut ratio.width, &mut ratio.height);
        }
    }

    /// 在当前画面上做水平镜像，旋转方向与校正角度随之反转。
    pub fn flip_horizontal(&mut self) {
        self.mirror_x = !self.mirror_x;
        self.quarter_turns = self.quarter_turns.wrapping_neg() % 4;
        self.straighten_degrees = normalize_zero(-self.straighten_degrees);
    }

    /// 复位构图至默认完整原图。
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 是否处于默认未改动状态（含自由比例）。
    pub fn is_default(&self) -> bool {
        self.crop == [0.0, 0.0, 1.0, 1.0]
            && !self.mirror_x
            && self.quarter_turns == 0
            && self.straighten_degrees == 0.0
            && self.aspect.is_none()
    }

    /// 对原片 `source` 是否严格等价于恒等未裁剪完整原图（用于渲染零开销旁路）。
    pub fn is_identity_for(self, source: Size) -> bool {
        self.layout(source)
            .is_some_and(|layout| layout.is_identity(source))
    }

    /// 校验参数合法性（供 `EditState::validate` 调用）。
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        let [l, t, r, b] = self.crop;
        for v in self.crop {
            if !v.is_finite() {
                return Err(("composition.crop", format!("{v} 不是有限数")));
            }
            if !(0.0..=1.0).contains(&v) {
                return Err(("composition.crop", format!("{v} 超出范围 [0, 1]")));
            }
        }
        if r <= l || b <= t {
            return Err((
                "composition.crop",
                format!("裁剪窗口 [{l}, {t}, {r}, {b}] 为空或反向"),
            ));
        }
        if self.quarter_turns > 3 {
            return Err((
                "composition.quarter_turns",
                format!("{} 超出范围 0..=3", self.quarter_turns),
            ));
        }
        if !self.straighten_degrees.is_finite() {
            return Err((
                "composition.straighten_degrees",
                format!("{} 不是有限数", self.straighten_degrees),
            ));
        }
        if !(-STRAIGHTEN_LIMIT..=STRAIGHTEN_LIMIT).contains(&self.straighten_degrees) {
            return Err((
                "composition.straighten_degrees",
                format!("{} 超出范围 ±{STRAIGHTEN_LIMIT}", self.straighten_degrees),
            ));
        }
        if let Some(ratio) = self.aspect
            && (ratio.width == 0 || ratio.height == 0)
        {
            return Err((
                "composition.aspect",
                format!("宽高比 {}×{} 必须为正整数", ratio.width, ratio.height),
            ));
        }
        Ok(())
    }

    /// 按原片分辨率求解一次，所有视口与图块共用。无效输入或输出不足一像素返回 None。
    pub fn layout(self, source: Size) -> Option<CompositionLayout> {
        let [l, t, r, b] = self.crop;
        if !self.crop.into_iter().all(|v| (0.0..=1.0).contains(&v))
            || !(-STRAIGHTEN_LIMIT..=STRAIGHTEN_LIMIT).contains(&self.straighten_degrees)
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
        let dx = [normalize_zero(sign * c), normalize_zero(-s)];
        let dy = [normalize_zero(sign * s), normalize_zero(c)];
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

    /// 求解构图布局；极小原图或非法状态导致输出不足 1 像素时安全回落为完整原图。
    pub fn layout_or_full(self, source: Size) -> CompositionLayout {
        self.layout(source)
            .unwrap_or_else(|| CompositionLayout::identity(source))
    }

    /// 构图后的最终有效图像尺寸（不含外扩边框）；不可解时回落为 `source`。
    pub fn effective_size(self, source: Size) -> Size {
        self.layout_or_full(source).image_size
    }

    /// 原片经 `quarter_turns` 后的外框尺寸（不含水平校正）。
    pub const fn oriented_source_size(self, source: Size) -> Size {
        if self.quarter_turns % 2 == 1 {
            Size::new(source.height, source.width)
        } else {
            source
        }
    }

    /// 原片归一化裁剪窗口映射到经 `mirror_x` + `quarter_turns` 后的方向空间 `[ol, ot, or, ob]`。
    pub fn oriented_crop(self) -> [f64; 4] {
        let [l, t, r, b] = self.crop;
        let p0 = map_source_to_oriented([l, t], self.mirror_x, self.quarter_turns % 4);
        let p1 = map_source_to_oriented([r, b], self.mirror_x, self.quarter_turns % 4);
        [
            p0[0].min(p1[0]).clamp(0.0, 1.0),
            p0[1].min(p1[1]).clamp(0.0, 1.0),
            p0[0].max(p1[0]).clamp(0.0, 1.0),
            p0[1].max(p1[1]).clamp(0.0, 1.0),
        ]
    }

    /// 由方向空间 `[ol, ot, or, ob]` 写回原片归一化裁剪窗口。
    pub fn set_oriented_crop(&mut self, oriented: [f64; 4]) {
        let [ol, ot, or, ob] = oriented;
        let p0 = map_oriented_to_source([ol, ot], self.mirror_x, self.quarter_turns % 4);
        let p1 = map_oriented_to_source([or, ob], self.mirror_x, self.quarter_turns % 4);
        self.crop = [
            p0[0].min(p1[0]).clamp(0.0, 1.0),
            p0[1].min(p1[1]).clamp(0.0, 1.0),
            p0[0].max(p1[0]).clamp(0.0, 1.0),
            p0[1].max(p1[1]).clamp(0.0, 1.0),
        ];
    }

    /// 切换固定宽高比或解除自由比例（交互入口：自动收紧 `crop` 以便立即在画面内平滑平移，
    /// 并在当前窗口贴满任一边时优先以满画幅比例展开，避免连切比例导致裁剪框越缩越小）。
    pub fn with_aspect(self, source: Size, aspect: Option<Size>) -> Self {
        let cur_layout = self.layout_or_full(source);
        let ori = self.oriented_source_size(source);
        let ow = f64::from(ori.width.max(1));
        let oh = f64::from(ori.height.max(1));

        let mut next = self;
        next.aspect = aspect;

        // 切换为自由比例：把 `crop` 收紧到当前有效框的外接原片窗，视觉上保持纹丝不动。
        let Some(ratio) = aspect else {
            let tighter = tight_oriented_crop_for_effective(
                self.oriented_crop(),
                cur_layout.image_size,
                self.straighten_degrees,
                None,
                ori,
            );
            next.set_oriented_crop(tighter);
            return if next.layout(source).is_some() {
                next
            } else {
                self
            };
        };
        if ratio.pixels() == 0 {
            return self;
        }

        let [ol, ot, or, ob] = self.oriented_crop();
        let touches_edge = ol <= 1e-3 && or >= 1.0 - 1e-3 || ot <= 1e-3 && ob >= 1.0 - 1e-3;
        let cx = ((ol + or) * 0.5) * ow;
        let cy = ((ot + ob) * 0.5) * oh;

        let rw = f64::from(ratio.width);
        let rh = f64::from(ratio.height);
        let (sin, cos) = self.straighten_degrees.to_radians().sin_cos();
        let abs_sin = sin.abs();

        // 目标有效尺寸 (tw, th)：若当前至少一个方向贴满原图则取以中心对称的最大外接；
        // 否则保持与当前有效框相近的尺度（以对角线/长边基准），再夹到原片边界内。
        let max_a = if touches_edge {
            ow
        } else {
            (2.0 * cx.min(ow - cx)).max(1.0)
        };
        let max_b = if touches_edge {
            oh
        } else {
            (2.0 * cy.min(oh - cy)).max(1.0)
        };

        // 在 (max_a, max_b) 中按比例 ratio 与倾角 θ 可容纳的最大 (w, h)。
        let denom_w = cos * rw + abs_sin * rh;
        let denom_h = abs_sin * rw + cos * rh;
        let max_unit = (max_a / denom_w).min(max_b / denom_h);
        let target_unit = if touches_edge {
            max_unit
        } else {
            let cur_diag = (f64::from(cur_layout.image_size.width).powi(2)
                + f64::from(cur_layout.image_size.height).powi(2))
            .sqrt();
            let ratio_diag = (rw * rw + rh * rh).sqrt();
            (cur_diag / ratio_diag).min(max_unit)
        };
        let tw = (rw * target_unit).max(1.0);
        let th = (rh * target_unit).max(1.0);
        let req_a = (cos * tw + abs_sin * th).min(ow);
        let req_b = (abs_sin * tw + cos * th).min(oh);

        let center_x = if touches_edge { ow * 0.5 } else { cx };
        let center_y = if touches_edge { oh * 0.5 } else { cy };
        let half_a = req_a * 0.5;
        let half_b = req_b * 0.5;
        let clamped_cx = center_x.clamp(half_a, (ow - half_a).max(half_a));
        let clamped_cy = center_y.clamp(half_b, (oh - half_b).max(half_b));

        next.set_oriented_crop([
            ((clamped_cx - half_a) / ow).clamp(0.0, 1.0),
            ((clamped_cy - half_b) / oh).clamp(0.0, 1.0),
            ((clamped_cx + half_a) / ow).clamp(0.0, 1.0),
            ((clamped_cy + half_b) / oh).clamp(0.0, 1.0),
        ]);
        if next.layout(source).is_some() {
            next
        } else {
            let mut fallback = self;
            fallback.aspect = Some(ratio);
            if fallback.layout(source).is_some() {
                fallback
            } else {
                self
            }
        }
    }

    /// 切换横/竖构图方向：固定比例直接交换分子分母（1:1 不变）；自由比例绕中心交换裁剪窗宽高。
    pub fn toggle_orientation(self, source: Size) -> Self {
        if let Some(ratio) = self.aspect {
            if ratio.width == ratio.height {
                return self;
            }
            return self.with_aspect(source, Some(Size::new(ratio.height, ratio.width)));
        }
        let ori = self.oriented_source_size(source);
        let ow = f64::from(ori.width.max(1));
        let oh = f64::from(ori.height.max(1));
        let [ol, ot, or, ob] = self.oriented_crop();
        let w_px = (or - ol) * ow;
        let h_px = (ob - ot) * oh;
        if (w_px - h_px).abs() < 1.0 {
            return self;
        }
        let cx = (ol + or) * 0.5 * ow;
        let cy = (ot + ob) * 0.5 * oh;
        let scale = (ow / h_px).min(oh / w_px).min(1.0);
        let nw = (h_px * scale).clamp(1.0, ow);
        let nh = (w_px * scale).clamp(1.0, oh);
        let half_w = nw * 0.5;
        let half_h = nh * 0.5;
        let cx = cx.clamp(half_w, (ow - half_w).max(half_w));
        let cy = cy.clamp(half_h, (oh - half_h).max(half_h));
        let mut next = self;
        next.set_oriented_crop([
            ((cx - half_w) / ow).clamp(0.0, 1.0),
            ((cy - half_h) / oh).clamp(0.0, 1.0),
            ((cx + half_w) / ow).clamp(0.0, 1.0),
            ((cy + half_h) / oh).clamp(0.0, 1.0),
        ]);
        if next.layout(source).is_some() {
            next
        } else {
            self
        }
    }

    /// 计算裁剪模式下的完整旋转舞台布局：全图按 `mirror_x + quarter_turns + straighten_degrees` 旋转，
    /// 有效裁剪框在舞台上始终保持水平轴对齐。
    pub fn crop_stage_layout(self, source: Size) -> CropStageLayout {
        let layout = self.layout_or_full(source);
        let (w, h) = (
            f64::from(source.width.max(1)),
            f64::from(source.height.max(1)),
        );
        let (dx, dy) = (layout.dx, layout.dy);
        let stage_w = (w * dx[0].abs() + h * dx[1].abs()).ceil().max(1.0);
        let stage_h = (w * dy[0].abs() + h * dy[1].abs()).ceil().max(1.0);
        let canvas_size = Size::new(stage_w as u32, stage_h as u32);
        let sc = [w * 0.5, h * 0.5];
        let dc = [stage_w * 0.5, stage_h * 0.5];
        let stage_origin = [
            sc[0] - dc[0] * dx[0] - dc[1] * dy[0],
            sc[1] - dc[0] * dx[1] - dc[1] * dy[1],
        ];
        let to_stage = |p: [f64; 2]| -> [f64; 2] {
            let rx = p[0] - stage_origin[0];
            let ry = p[1] - stage_origin[1];
            [rx * dx[0] + ry * dx[1], rx * dy[0] + ry * dy[1]]
        };
        let to_norm = |p: [f64; 2]| -> [f64; 2] {
            let s = to_stage(p);
            [s[0] / stage_w, s[1] / stage_h]
        };
        let photo_quad = [
            to_norm([0.0, 0.0]),
            to_norm([w, 0.0]),
            to_norm([w, h]),
            to_norm([0.0, h]),
        ];
        let c0 = to_stage(layout.origin);
        let ew = f64::from(layout.image_size.width);
        let eh = f64::from(layout.image_size.height);
        let crop_rect = [
            (c0[0] / stage_w).clamp(0.0, 1.0),
            (c0[1] / stage_h).clamp(0.0, 1.0),
            ((c0[0] + ew) / stage_w).clamp(0.0, 1.0),
            ((c0[1] + eh) / stage_h).clamp(0.0, 1.0),
        ];
        CropStageLayout {
            canvas_size,
            photo_quad,
            crop_rect,
            image_size: layout.image_size,
            stage_origin,
            dx,
            dy,
        }
    }

    /// 交互拖拽求解：从拖拽起始构图 `self` 与舞台归一化位移 `delta_stage_norm = [du, dv]` 求解新构图。
    ///
    /// 无累积误差（始终基于拖拽起点求解），自动锁定固定比例并保证输出严格落在原片内。
    pub fn apply_stage_drag(
        self,
        source: Size,
        handle: CropHandle,
        delta_stage_norm: [f64; 2],
    ) -> Self {
        let stage = self.crop_stage_layout(source);
        let du = delta_stage_norm[0] * f64::from(stage.canvas_size.width);
        let dv = delta_stage_norm[1] * f64::from(stage.canvas_size.height);
        let sw = f64::from(source.width.max(1));
        let sh = f64::from(source.height.max(1));

        if handle == CropHandle::Move {
            let d_src_x = du * stage.dx[0] + dv * stage.dy[0];
            let d_src_y = du * stage.dx[1] + dv * stage.dy[1];
            let [l, t, r, b] = self.crop;
            let cw = r - l;
            let ch = b - t;
            let nl = (l + d_src_x / sw).clamp(0.0, (1.0 - cw).max(0.0));
            let nt = (t + d_src_y / sh).clamp(0.0, (1.0 - ch).max(0.0));
            let mut next = self;
            next.crop = [nl, nt, (nl + cw).min(1.0), (nt + ch).min(1.0)];
            return if next.layout(source).is_some() {
                next
            } else {
                self
            };
        }

        // 无水平校正：直接在方向空间精确拖拽，锚定对侧边/角零漂移。
        if self.straighten_degrees == 0.0 {
            return self.drag_aligned(source, handle, du, dv);
        }

        // 带水平校正：在舞台空间调整水平矩形并反算所需最小原片窗口。
        self.drag_straightened(source, stage, handle, du, dv)
    }

    /// 取景窗缩放求解：以当前裁剪框内归一化锚点 `anchor_in_crop = [fx, fy]`（`[0.5, 0.5]` 为中心）
    /// 按底图缩放倍率 `factor` 求解新构图（`factor > 1` 放大底图/收缩裁剪框，`factor < 1` 缩小底图/扩大裁剪框）。
    ///
    /// 严格保持当前裁剪框的宽高比，最小边长不小于 [`MIN_DRAG_PIXELS`]，且输出永不越出原片边界（含 90° 旋转、镜像与水平校正）。
    pub fn apply_stage_zoom(self, source: Size, factor: f64, anchor_in_crop: [f64; 2]) -> Self {
        if !factor.is_finite()
            || factor <= 0.0
            || (factor - 1.0).abs() < 1e-6
            || !anchor_in_crop[0].is_finite()
            || !anchor_in_crop[1].is_finite()
        {
            return self;
        }
        let stage = self.crop_stage_layout(source);
        let ori = self.oriented_source_size(source);
        let ow = f64::from(ori.width.max(1));
        let oh = f64::from(ori.height.max(1));
        let ew = f64::from(stage.image_size.width.max(1));
        let eh = f64::from(stage.image_size.height.max(1));
        let min_side = MIN_DRAG_PIXELS.min(ow).min(oh).max(1.0);
        let s_min = (min_side / ew.min(eh)).min(1.0);

        let (sin, cos) = self.straighten_degrees.to_radians().sin_cos();
        let abs_sin = sin.abs();
        let (unit_a, unit_b) = if self.aspect.is_some() || self.straighten_degrees == 0.0 {
            (cos * ew + abs_sin * eh, abs_sin * ew + cos * eh)
        } else {
            let t = ((cos * ew + abs_sin * eh) / ew).max((abs_sin * ew + cos * eh) / eh);
            (t * ew, t * eh)
        };
        let s_max = (ow / unit_a.max(1e-6)).min(oh / unit_b.max(1e-6)).max(1.0);
        let s = (1.0 / factor).clamp(s_min, s_max);
        if (s - 1.0).abs() < 1e-6 {
            return self;
        }

        let nw = ew * s;
        let nh = eh * s;
        let cw = f64::from(stage.canvas_size.width);
        let ch = f64::from(stage.canvas_size.height);
        let x0 = stage.crop_rect[0] * cw;
        let y0 = stage.crop_rect[1] * ch;
        let ax_s = x0 + anchor_in_crop[0] * ew;
        let ay_s = y0 + anchor_in_crop[1] * eh;
        let ncx_s = ax_s + (0.5 - anchor_in_crop[0]) * nw;
        let ncy_s = ay_s + (0.5 - anchor_in_crop[1]) * nh;

        let center_src = stage.stage_to_source([ncx_s, ncy_s]);
        let center_ori = map_source_to_oriented(
            [
                center_src[0] / f64::from(source.width.max(1)),
                center_src[1] / f64::from(source.height.max(1)),
            ],
            self.mirror_x,
            self.quarter_turns % 4,
        );

        let req_a = (s * unit_a).min(ow);
        let req_b = (s * unit_b).min(oh);
        let half_a = req_a * 0.5;
        let half_b = req_b * 0.5;
        let cx = (center_ori[0] * ow).clamp(half_a, (ow - half_a).max(half_a));
        let cy = (center_ori[1] * oh).clamp(half_b, (oh - half_b).max(half_b));

        let mut next = self;
        next.set_oriented_crop([
            ((cx - half_a) / ow).clamp(0.0, 1.0),
            ((cy - half_b) / oh).clamp(0.0, 1.0),
            ((cx + half_a) / ow).clamp(0.0, 1.0),
            ((cy + half_b) / oh).clamp(0.0, 1.0),
        ]);
        if next.layout(source).is_some() {
            next
        } else {
            self
        }
    }

    fn drag_aligned(self, source: Size, handle: CropHandle, du: f64, dv: f64) -> Self {
        let ori = self.oriented_source_size(source);
        let ow = f64::from(ori.width.max(1));
        let oh = f64::from(ori.height.max(1));
        let min_side = MIN_DRAG_PIXELS.min(ow).min(oh).max(1.0);

        let cur = self.crop_stage_layout(source);
        let cw = f64::from(cur.canvas_size.width);
        let ch = f64::from(cur.canvas_size.height);
        let x0 = cur.crop_rect[0] * cw;
        let y0 = cur.crop_rect[1] * ch;
        let x1 = cur.crop_rect[2] * cw;
        let y1 = cur.crop_rect[3] * ch;

        let [nx0, ny0, nx1, ny1] = solve_rect_resize(
            [x0, y0, x1, y1],
            [0.0, 0.0, ow, oh],
            handle,
            du,
            dv,
            self.aspect,
            min_side,
        );

        let mut next = self;
        next.set_oriented_crop([
            (nx0 / ow).clamp(0.0, 1.0),
            (ny0 / oh).clamp(0.0, 1.0),
            (nx1 / ow).clamp(0.0, 1.0),
            (ny1 / oh).clamp(0.0, 1.0),
        ]);
        if next.layout(source).is_some() {
            next
        } else {
            self
        }
    }

    fn drag_straightened(
        self,
        source: Size,
        stage: CropStageLayout,
        handle: CropHandle,
        du: f64,
        dv: f64,
    ) -> Self {
        let ori = self.oriented_source_size(source);
        let ow = f64::from(ori.width.max(1));
        let oh = f64::from(ori.height.max(1));
        let min_side = MIN_DRAG_PIXELS.min(ow).min(oh).max(1.0);

        let cw = f64::from(stage.canvas_size.width);
        let ch = f64::from(stage.canvas_size.height);
        let x0 = stage.crop_rect[0] * cw;
        let y0 = stage.crop_rect[1] * ch;
        let x1 = stage.crop_rect[2] * cw;
        let y1 = stage.crop_rect[3] * ch;

        let [nx0, ny0, nx1, ny1] = solve_rect_resize(
            [x0, y0, x1, y1],
            [0.0, 0.0, cw, ch],
            handle,
            du,
            dv,
            self.aspect,
            min_side,
        );

        let nw = (nx1 - nx0).max(1.0);
        let nh = (ny1 - ny0).max(1.0);
        let center_stage = [(nx0 + nx1) * 0.5, (ny0 + ny1) * 0.5];
        let center_src = stage.stage_to_source(center_stage);
        let center_ori = map_source_to_oriented(
            [
                center_src[0] / f64::from(source.width.max(1)),
                center_src[1] / f64::from(source.height.max(1)),
            ],
            self.mirror_x,
            self.quarter_turns % 4,
        );
        let cx = center_ori[0] * ow;
        let cy = center_ori[1] * oh;

        let (sin, cos) = self.straighten_degrees.to_radians().sin_cos();
        let abs_sin = sin.abs();
        let (mut req_a, mut req_b) = if self.aspect.is_some() {
            (cos * nw + abs_sin * nh, abs_sin * nw + cos * nh)
        } else {
            let t = ((cos * nw + abs_sin * nh) / nw).max((abs_sin * nw + cos * nh) / nh);
            (t * nw, t * nh)
        };
        // 按边界余量等比收窄，确保保持比例且永不出原图边界。
        let fit = (ow / req_a).min(oh / req_b).min(1.0);
        req_a *= fit;
        req_b *= fit;
        let half_a = req_a * 0.5;
        let half_b = req_b * 0.5;
        let cx = cx.clamp(half_a, (ow - half_a).max(half_a));
        let cy = cy.clamp(half_b, (oh - half_b).max(half_b));

        let mut next = self;
        next.set_oriented_crop([
            ((cx - half_a) / ow).clamp(0.0, 1.0),
            ((cy - half_b) / oh).clamp(0.0, 1.0),
            ((cx + half_a) / ow).clamp(0.0, 1.0),
            ((cy + half_b) / oh).clamp(0.0, 1.0),
        ]);
        if next.layout(source).is_some() {
            next
        } else {
            self
        }
    }
}

/// 裁剪交互手柄。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CropHandle {
    Move,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// 裁剪模式下的完整旋转画布几何（桌面、Web 与移动端共享）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropStageLayout {
    /// 旋转后完整原片的外接画布尺寸（以 1 原片像素为单位）。
    pub canvas_size: Size,
    /// 旋转后完整原片四角 `[TL, TR, BR, BL]` 在 `canvas_size` 中的归一化坐标 `[0..1, 0..1]`。
    pub photo_quad: [[f64; 2]; 4],
    /// 当前有效裁剪框在 `canvas_size` 中的归一化轴对齐矩形 `[x0, y0, x1, y1]`。
    pub crop_rect: [f64; 4],
    /// 当前构图后的有效输出像素尺寸（不含边框）。
    pub image_size: Size,
    /// 舞台画布原点 `(0, 0)` 在原片像素坐标系中的位置。
    pub stage_origin: [f64; 2],
    /// 舞台 X / Y 单位向量在原片像素坐标系中的方向。
    pub dx: [f64; 2],
    pub dy: [f64; 2],
}

impl CropStageLayout {
    /// 舞台像素坐标 `[u, v]` → 转正原片像素坐标 `[sx, sy]`。
    pub fn stage_to_source(self, [u, v]: [f64; 2]) -> [f64; 2] {
        [
            self.stage_origin[0] + self.dx[0] * u + self.dy[0] * v,
            self.stage_origin[1] + self.dx[1] * u + self.dy[1] * v,
        ]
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

/// 一次构图采样的精确计划：覆盖目标图块所需的虚拟原片区域与重采样参数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceSamplePlan {
    /// 是否可走精确整数像素直通（1:1 纯裁剪 / 直角旋转 / 镜像，零插值）。
    pub exact_grid: bool,
    /// 在 `virtual_source` 中需提供的源像素核心区域（Lanczos-3 已含单侧 3 px 半径）。
    pub src_core: RenderRegion,
    /// 目标图块局部像素 `(0, 0)` 中心在 `virtual_source` 中的坐标。
    pub v_origin_00: [f64; 2],
    /// 目标图块 X / Y 每步在 `virtual_source` 中的增量。
    pub v_dx: [f64; 2],
    pub v_dy: [f64; 2],
}

impl CompositionLayout {
    /// 完整未裁剪原图的恒等布局。
    pub const fn identity(source: Size) -> Self {
        Self {
            image_size: source,
            origin: [0.0, 0.0],
            dx: [1.0, 0.0],
            dy: [0.0, 1.0],
        }
    }

    /// 是否严格等价于原片 `source` 的恒等映射。
    pub fn is_identity(self, source: Size) -> bool {
        self.image_size == source
            && self.origin == [0.0, 0.0]
            && self.dx == [1.0, 0.0]
            && self.dy == [0.0, 1.0]
    }

    /// 是否为轴对齐精确整数网格（无水平校正且原点在整数像素边界）。
    pub fn is_exact_grid(self) -> bool {
        let is_unit_axis =
            |v: [f64; 2]| (v[0].abs() == 1.0 && v[1] == 0.0) || (v[0] == 0.0 && v[1].abs() == 1.0);
        is_unit_axis(self.dx)
            && is_unit_axis(self.dy)
            && self.origin[0].fract() == 0.0
            && self.origin[1].fract() == 0.0
    }

    pub fn image_to_source(self, [x, y]: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|i| self.origin[i] + self.dx[i] * x + self.dy[i] * y)
    }

    pub fn source_to_image(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (x, y) = (x - self.origin[0], y - self.origin[1]);
        [self.dx, self.dy].map(|axis| x * axis[0] + y * axis[1])
    }

    /// 推导与构图输出尺寸 `out_size`（`≤ self.image_size`）等像素步距的未裁虚拟原片尺寸：
    /// 满分辨率时严格等于 `source`；缩小预览时等比缩小 `source` 并对齐 `spatial::halation_size(source)`，
    /// 保证颗粒物理尺度与全图光晕低频图一致且无需重建光晕输入。
    pub fn virtual_source_size(self, source: Size, out_size: Size) -> Size {
        if out_size == self.image_size {
            return source;
        }
        let sx = f64::from(out_size.width.max(1)) / f64::from(self.image_size.width.max(1));
        let sy = f64::from(out_size.height.max(1)) / f64::from(self.image_size.height.max(1));
        let scale = sx.max(sy).min(1.0);
        let w = ((f64::from(source.width) * scale).round() as u32).clamp(1, source.width.max(1));
        let h = ((f64::from(source.height) * scale).round() as u32).clamp(1, source.height.max(1));
        let target = spatial::halation_size(source);
        [(0i64, 0i64), (0, 1), (0, -1), (1, 0), (-1, 0)]
            .into_iter()
            .map(|(dw, dh)| {
                Size::new(
                    (i64::from(w) + dw).clamp(1, i64::from(source.width.max(1))) as u32,
                    (i64::from(h) + dh).clamp(1, i64::from(source.height.max(1))) as u32,
                )
            })
            .find(|sz| spatial::halation_size(*sz) == target)
            .unwrap_or(Size::new(w, h))
    }

    /// 规划整幅 `full_out` 中子区域 `(tile_origin, tile_size)` 对应的 `virtual_source` 采样计划。
    pub fn sample_plan(
        self,
        source: Size,
        virtual_source: Size,
        full_out: Size,
        tile_origin: [u32; 2],
        tile_size: Size,
    ) -> SourceSamplePlan {
        let cw = f64::from(self.image_size.width.max(1));
        let ch = f64::from(self.image_size.height.max(1));
        let ow = f64::from(full_out.width.max(1));
        let oh = f64::from(full_out.height.max(1));
        let sw = f64::from(source.width.max(1));
        let sh = f64::from(source.height.max(1));
        let vw = f64::from(virtual_source.width.max(1));
        let vh = f64::from(virtual_source.height.max(1));

        let scale_cx = cw / ow;
        let scale_cy = ch / oh;
        let scale_vx = vw / sw;
        let scale_vy = vh / sh;

        let cx0 = (f64::from(tile_origin[0]) + 0.5) * scale_cx;
        let cy0 = (f64::from(tile_origin[1]) + 0.5) * scale_cy;
        let [sx0, sy0] = self.image_to_source([cx0, cy0]);
        let v_origin_00 = [sx0 * scale_vx, sy0 * scale_vy];
        let v_dx = [
            self.dx[0] * scale_cx * scale_vx,
            self.dx[1] * scale_cx * scale_vy,
        ];
        let v_dy = [
            self.dy[0] * scale_cy * scale_vx,
            self.dy[1] * scale_cy * scale_vy,
        ];

        let exact_grid =
            self.is_exact_grid() && full_out == self.image_size && virtual_source == source;

        let max_lx = f64::from(tile_size.width.saturating_sub(1));
        let max_ly = f64::from(tile_size.height.saturating_sub(1));
        let corners = [
            v_origin_00,
            [
                v_origin_00[0] + v_dx[0] * max_lx,
                v_origin_00[1] + v_dx[1] * max_lx,
            ],
            [
                v_origin_00[0] + v_dy[0] * max_ly,
                v_origin_00[1] + v_dy[1] * max_ly,
            ],
            [
                v_origin_00[0] + v_dx[0] * max_lx + v_dy[0] * max_ly,
                v_origin_00[1] + v_dx[1] * max_lx + v_dy[1] * max_ly,
            ],
        ];
        let vx_min = corners.iter().map(|c| c[0]).fold(f64::INFINITY, f64::min);
        let vx_max = corners
            .iter()
            .map(|c| c[0])
            .fold(f64::NEG_INFINITY, f64::max);
        let vy_min = corners.iter().map(|c| c[1]).fold(f64::INFINITY, f64::min);
        let vy_max = corners
            .iter()
            .map(|c| c[1])
            .fold(f64::NEG_INFINITY, f64::max);

        let max_x = i64::from(virtual_source.width.max(1)) - 1;
        let max_y = i64::from(virtual_source.height.max(1)) - 1;
        let (x0, x1, y0, y1) = if exact_grid {
            let x0 = ((vx_min - 0.5).round() as i64).clamp(0, max_x) as u32;
            let x1 = (((vx_max - 0.5).round() as i64).clamp(0, max_x) + 1) as u32;
            let y0 = ((vy_min - 0.5).round() as i64).clamp(0, max_y) as u32;
            let y1 = (((vy_max - 0.5).round() as i64).clamp(0, max_y) + 1) as u32;
            (x0, x1, y0, y1)
        } else {
            let x0 = ((vx_min - 0.5).floor() as i64 - 2).clamp(0, max_x) as u32;
            let x1 = (((vx_max - 0.5).floor() as i64 + 3).clamp(0, max_x) + 1) as u32;
            let y0 = ((vy_min - 0.5).floor() as i64 - 2).clamp(0, max_y) as u32;
            let y1 = (((vy_max - 0.5).floor() as i64 + 3).clamp(0, max_y) + 1) as u32;
            (x0, x1, y0, y1)
        };

        SourceSamplePlan {
            exact_grid,
            src_core: RenderRegion {
                origin: [x0, y0],
                size: Size::new((x1 - x0).max(1), (y1 - y0).max(1)),
            },
            v_origin_00,
            v_dx,
            v_dy,
        }
    }

    /// 给定标称输出分块尺寸 `tile_size`，计算满分辨率分块导出时任意块所需源核心的最大尺寸，
    /// 供 `Scheduler::render_tiled` 跨块锁定统一 `ext_size`、复用 100% 中间纹理。
    pub fn max_tiled_source_core(self, source: Size, tile_size: u32) -> Size {
        let t = f64::from(
            tile_size
                .min(self.image_size.width.max(self.image_size.height))
                .max(1),
        );
        if self.is_exact_grid() {
            let w = (t * self.dx[0].abs() + t * self.dy[0].abs()).ceil() as u32;
            let h = (t * self.dx[1].abs() + t * self.dy[1].abs()).ceil() as u32;
            return Size::new(w.clamp(1, source.width), h.clamp(1, source.height));
        }
        let span_x = ((t - 1.0) * (self.dx[0].abs() + self.dy[0].abs())).ceil() as u32
            + 2 * LANCZOS_RADIUS
            + 2;
        let span_y = ((t - 1.0) * (self.dx[1].abs() + self.dy[1].abs())).ceil() as u32
            + 2 * LANCZOS_RADIUS
            + 2;
        Size::new(
            span_x.clamp(1, source.width),
            span_y.clamp(1, source.height),
        )
    }
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

fn map_source_to_oriented([x, y]: [f64; 2], mirror_x: bool, turns: u8) -> [f64; 2] {
    let mx = if mirror_x { 1.0 - x } else { x };
    match turns % 4 {
        0 => [mx, y],
        1 => [1.0 - y, mx],
        2 => [1.0 - mx, 1.0 - y],
        _ => [y, 1.0 - mx],
    }
}

fn map_oriented_to_source([ox, oy]: [f64; 2], mirror_x: bool, turns: u8) -> [f64; 2] {
    let [mx, my] = match turns % 4 {
        0 => [ox, oy],
        1 => [oy, 1.0 - ox],
        2 => [1.0 - ox, 1.0 - oy],
        _ => [1.0 - oy, ox],
    };
    let x = if mirror_x { 1.0 - mx } else { mx };
    [x, my]
}

fn tight_oriented_crop_for_effective(
    oriented_crop: [f64; 4],
    eff: Size,
    straighten_degrees: f64,
    aspect: Option<Size>,
    ori: Size,
) -> [f64; 4] {
    let ow = f64::from(ori.width.max(1));
    let oh = f64::from(ori.height.max(1));
    let cx = (oriented_crop[0] + oriented_crop[2]) * 0.5 * ow;
    let cy = (oriented_crop[1] + oriented_crop[3]) * 0.5 * oh;
    let ew = f64::from(eff.width.max(1));
    let eh = f64::from(eff.height.max(1));
    let (sin, cos) = straighten_degrees.to_radians().sin_cos();
    let abs_sin = sin.abs();
    let (req_a, req_b) = if aspect.is_some() || straighten_degrees == 0.0 {
        (cos * ew + abs_sin * eh, abs_sin * ew + cos * eh)
    } else {
        let t = ((cos * ew + abs_sin * eh) / ew).max((abs_sin * ew + cos * eh) / eh);
        (t * ew, t * eh)
    };
    let req_a = req_a.min(ow);
    let req_b = req_b.min(oh);
    let half_a = req_a * 0.5;
    let half_b = req_b * 0.5;
    let cx = cx.clamp(half_a, (ow - half_a).max(half_a));
    let cy = cy.clamp(half_b, (oh - half_b).max(half_b));
    [
        ((cx - half_a) / ow).clamp(0.0, 1.0),
        ((cy - half_b) / oh).clamp(0.0, 1.0),
        ((cx + half_a) / ow).clamp(0.0, 1.0),
        ((cy + half_b) / oh).clamp(0.0, 1.0),
    ]
}

/// 在边界 `bounds = [bx0, by0, bx1, by1]` 内求解八向手柄缩放矩形（可选锁定固定比例）。
fn solve_rect_resize(
    rect: [f64; 4],
    bounds: [f64; 4],
    handle: CropHandle,
    du: f64,
    dv: f64,
    aspect: Option<Size>,
    min_side: f64,
) -> [f64; 4] {
    let [x0, y0, x1, y1] = rect;
    let [bx0, by0, bx1, by1] = bounds;

    let Some(ratio) = aspect.filter(|r| r.pixels() > 0) else {
        // 自由比例：各拖拽边独立移动，对边锚定。
        let mut nx0 = x0;
        let mut ny0 = y0;
        let mut nx1 = x1;
        let mut ny1 = y1;
        match handle {
            CropHandle::Left | CropHandle::TopLeft | CropHandle::BottomLeft => {
                nx0 = (x0 + du).clamp(bx0, (x1 - min_side).max(bx0));
            }
            CropHandle::Right | CropHandle::TopRight | CropHandle::BottomRight => {
                nx1 = (x1 + du).clamp((x0 + min_side).min(bx1), bx1);
            }
            _ => {}
        }
        match handle {
            CropHandle::Top | CropHandle::TopLeft | CropHandle::TopRight => {
                ny0 = (y0 + dv).clamp(by0, (y1 - min_side).max(by0));
            }
            CropHandle::Bottom | CropHandle::BottomLeft | CropHandle::BottomRight => {
                ny1 = (y1 + dv).clamp((y0 + min_side).min(by1), by1);
            }
            _ => {}
        }
        return [nx0, ny0, nx1, ny1];
    };

    let k = f64::from(ratio.width) / f64::from(ratio.height);
    let min_w = min_side.max(min_side * k);
    let min_h = min_w / k;

    match handle {
        CropHandle::TopLeft
        | CropHandle::TopRight
        | CropHandle::BottomRight
        | CropHandle::BottomLeft => {
            let (ax, ay, sx, sy) = match handle {
                CropHandle::TopLeft => (x1, y1, -1.0, -1.0),
                CropHandle::TopRight => (x0, y1, 1.0, -1.0),
                CropHandle::BottomRight => (x0, y0, 1.0, 1.0),
                CropHandle::BottomLeft => (x1, y0, -1.0, 1.0),
                _ => unreachable!(),
            };
            let drag_x = if sx > 0.0 { x1 + du } else { x0 + du };
            let drag_y = if sy > 0.0 { y1 + dv } else { y0 + dv };
            let cand_w = ((drag_x - ax) * sx).max(min_w);
            let cand_h = ((drag_y - ay) * sy).max(min_h);
            // 取与拖拽方向最贴合的尺度（按相对变化幅度择主轴），再严格夹在 bounds 内。
            let max_w = if sx > 0.0 { bx1 - ax } else { ax - bx0 };
            let max_h = if sy > 0.0 { by1 - ay } else { ay - by0 };
            let limit_w = max_w.min(max_h * k).max(1.0);
            let dw_rel = (cand_w - (x1 - x0)).abs() / (x1 - x0).max(1.0);
            let dh_rel = (cand_h - (y1 - y0)).abs() / (y1 - y0).max(1.0);
            let w = if dw_rel >= dh_rel { cand_w } else { cand_h * k }
                .clamp(min_w.min(limit_w), limit_w);
            let h = w / k;
            let (nx0, nx1) = if sx > 0.0 { (ax, ax + w) } else { (ax - w, ax) };
            let (ny0, ny1) = if sy > 0.0 { (ay, ay + h) } else { (ay - h, ay) };
            [nx0, ny0, nx1, ny1]
        }
        CropHandle::Left | CropHandle::Right => {
            let (ax, sx) = if handle == CropHandle::Right {
                (x0, 1.0)
            } else {
                (x1, -1.0)
            };
            let cy = (y0 + y1) * 0.5;
            let drag_x = if sx > 0.0 { x1 + du } else { x0 + du };
            let max_w = if sx > 0.0 { bx1 - ax } else { ax - bx0 };
            let max_h = (by1 - by0).max(1.0);
            let limit_w = max_w.min(max_h * k).max(1.0);
            let w = ((drag_x - ax) * sx).clamp(min_w.min(limit_w), limit_w);
            let h = w / k;
            let (nx0, nx1) = if sx > 0.0 { (ax, ax + w) } else { (ax - w, ax) };
            let half_h = h * 0.5;
            let cy = cy.clamp(by0 + half_h, (by1 - half_h).max(by0 + half_h));
            [nx0, cy - half_h, nx1, cy + half_h]
        }
        CropHandle::Top | CropHandle::Bottom => {
            let (ay, sy) = if handle == CropHandle::Bottom {
                (y0, 1.0)
            } else {
                (y1, -1.0)
            };
            let cx = (x0 + x1) * 0.5;
            let drag_y = if sy > 0.0 { y1 + dv } else { y0 + dv };
            let max_h = if sy > 0.0 { by1 - ay } else { ay - by0 };
            let max_w = (bx1 - bx0).max(1.0);
            let limit_h = max_h.min(max_w / k).max(1.0);
            let h = ((drag_y - ay) * sy).clamp(min_h.min(limit_h), limit_h);
            let w = h * k;
            let (ny0, ny1) = if sy > 0.0 { (ay, ay + h) } else { (ay - h, ay) };
            let half_w = w * 0.5;
            let cx = cx.clamp(bx0 + half_w, (bx1 - half_w).max(bx0 + half_w));
            [cx - half_w, ny0, cx + half_w, ny1]
        }
        CropHandle::Move => rect,
    }
}
