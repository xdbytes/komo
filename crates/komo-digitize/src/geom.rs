//! 平面几何：点、仿射矩阵（PDF 的 [a b c d e f]，行向量右乘）、贝塞尔曲线展平。

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

impl Pt {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Pt) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    pub fn lerp(self, other: Pt, t: f64) -> Pt {
        Pt::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
        )
    }
}

/// PDF 的变换矩阵 [a b c d e f]：(x, y) ↦ (a x + c y + e, b x + d y + f)（第 8.3.3 节）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translate(x: f64, y: f64) -> Self {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// 先做 `self` 再做 `then`（PDF 的 `cm` 是 新 CTM = M × 旧 CTM）。
    pub fn then(self, then: Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = then.0;
        Matrix([
            a * a2 + b * c2,
            a * b2 + b * d2,
            c * a2 + d * c2,
            c * b2 + d * d2,
            e * a2 + f * c2 + e2,
            e * b2 + f * d2 + f2,
        ])
    }

    pub fn apply(self, p: Pt) -> Pt {
        let [a, b, c, d, e, f] = self.0;
        Pt::new(a * p.x + c * p.y + e, b * p.x + d * p.y + f)
    }

    /// 只变换方向（不加平移）。
    pub fn apply_vector(self, p: Pt) -> Pt {
        let [a, b, c, d, _, _] = self.0;
        Pt::new(a * p.x + c * p.y, b * p.x + d * p.y)
    }

    /// 线宽之类长度的缩放：行列式绝对值的平方根。
    pub fn scale(self) -> f64 {
        let [a, b, c, d, _, _] = self.0;
        (a * d - b * c).abs().sqrt()
    }
}

/// 路径的一段。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Line(Pt),
    /// 三次贝塞尔：两个控制点、终点。
    Cubic(Pt, Pt, Pt),
}

impl Segment {
    pub fn end(self) -> Pt {
        match self {
            Segment::Line(p) | Segment::Cubic(_, _, p) => p,
        }
    }
}

/// 子路径：起点和各段，页面坐标（PDF 点）。
#[derive(Clone, Debug, PartialEq)]
pub struct Subpath {
    pub start: Pt,
    pub segments: Vec<Segment>,
    pub closed: bool,
}

impl Subpath {
    /// 所有锚点和控制点（算范围用：贝塞尔曲线在控制点的凸包里）。
    pub fn points(&self) -> impl Iterator<Item = Pt> + '_ {
        std::iter::once(self.start).chain(self.segments.iter().flat_map(|s| match *s {
            Segment::Line(p) => vec![p],
            Segment::Cubic(a, b, p) => vec![a, b, p],
        }))
    }

    /// 只由横线、竖线组成（框、网格、刻度）。
    pub fn is_axis_aligned(&self, tolerance: f64) -> bool {
        let mut from = self.start;
        for segment in &self.segments {
            let Segment::Line(to) = *segment else {
                return false;
            };
            if (to.x - from.x).abs() > tolerance && (to.y - from.y).abs() > tolerance {
                return false;
            }
            from = to;
        }
        !(self.closed
            && (self.start.x - from.x).abs() > tolerance
            && (self.start.y - from.y).abs() > tolerance)
    }

    /// 展平成折线：贝塞尔曲线细分到离真曲线不超过 `tolerance`（同一单位）。
    pub fn flatten(&self, tolerance: f64) -> Vec<Pt> {
        let mut out = vec![self.start];
        let mut from = self.start;
        for segment in &self.segments {
            match *segment {
                Segment::Line(to) => out.push(to),
                Segment::Cubic(c1, c2, to) => flatten_cubic(from, c1, c2, to, tolerance, &mut out),
            }
            from = segment.end();
        }
        if self.closed && from != self.start {
            out.push(self.start);
        }
        out
    }
}

/// 三次贝塞尔展平：控制点离弦的距离给出偏差的上界，按它定均匀细分的段数。
fn flatten_cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, tolerance: f64, out: &mut Vec<Pt>) {
    // 二阶差分的上界：max |p0 − 2p1 + p2|、|p1 − 2p2 + p3|；均匀分 n 段的误差 ≤ (3/4)·d/n²。
    let dd = |a: Pt, b: Pt, c: Pt| (a.x - 2.0 * b.x + c.x).hypot(a.y - 2.0 * b.y + c.y);
    let d = dd(p0, p1, p2).max(dd(p1, p2, p3));
    let n = ((0.75 * d / tolerance.max(1e-9)).sqrt().ceil() as usize).clamp(1, 4096);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        out.push(cubic_at(p0, p1, p2, p3, t));
    }
}

pub fn cubic_at(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f64) -> Pt {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Pt::new(
        a * p0.x + b * p1.x + c * p2.x + d * p3.x,
        a * p0.y + b * p1.y + c * p2.y + d * p3.y,
    )
}

/// 点到线段的距离。
pub fn distance_to_segment(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length2 = dx * dx + dy * dy;
    if length2 == 0.0 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / length2).clamp(0.0, 1.0);
    p.distance(a.lerp(b, t))
}

/// 点到折线的距离。
pub fn distance_to_polyline(p: Pt, line: &[Pt]) -> f64 {
    match line {
        [] => f64::INFINITY,
        [only] => p.distance(*only),
        _ => line
            .windows(2)
            .map(|w| distance_to_segment(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

/// 轴对齐的矩形 [x0, y0, x1, y1]，x0 ≤ x1，y0 ≤ y1。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }

    pub fn bounding(points: impl IntoIterator<Item = Pt>) -> Option<Rect> {
        let mut iter = points.into_iter();
        let first = iter.next()?;
        Some(
            iter.fold(Rect::new(first.x, first.y, first.x, first.y), |r, p| {
                Rect::new(r.x0.min(p.x), r.y0.min(p.y), r.x1.max(p.x), r.y1.max(p.y))
            }),
        )
    }

    pub fn contains(&self, p: Pt, margin: f64) -> bool {
        p.x >= self.x0 - margin
            && p.x <= self.x1 + margin
            && p.y >= self.y0 - margin
            && p.y <= self.y1 + margin
    }

    pub fn contains_rect(&self, other: &Rect, margin: f64) -> bool {
        self.contains(Pt::new(other.x0, other.y0), margin)
            && self.contains(Pt::new(other.x1, other.y1), margin)
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}
