//! 四通道色调曲线（规格 `docs/specs/film-model.md` 第 27.4 节，格式第 12 版）：
//! 主曲线 `RGB` 与分通道 `R / G / B`，在感知域（精确 sRGB 传递函数 `[0, 1]`，与实时直方图横轴
//! 一一对应）上使用 Fritsch–Carlson (1980) 单调分段三次埃尔米特插值，烘焙为 1024 点合并查找表
//! 接入印放环节末尾。
//!
//! - 拖动曲线控制点 100% 命中 `NegativeStage` 负片缓存；
//! - 四通道全为默认直线 `[[0, 0], [1, 1]]` 时完全旁路（黑白负片在主曲线为默认直线时旁路，
//!   `R / G / B` 原值保留且不生效），对既有输出逐位恒等；
//! - 界面绘线与引擎渲染共用本模块的 [`MonotoneSpline`]，全端（桌面与 Web）曲线形状严丝合缝。

use serde::{Deserialize, Serialize};

/// 单通道曲线控制点数上限（含首尾两点）。
pub const CURVE_MAX_POINTS: usize = 16;

/// 曲线 1D 查找表节点数（感知域 `[0, 1]` 均匀采样，线性插值误差远小于 16 位精度）。
pub const CURVE_LUT_SIZE: usize = 1024;

/// 默认恒等曲线的两个端点。
pub const DEFAULT_CURVE_POINTS: [[f64; 2]; 2] = [[0.0, 0.0], [1.0, 1.0]];

/// 控制点之间允许的最小横向间隔（界面交互与校验一致的防重叠下限）。
pub const CURVE_MIN_X_GAP: f64 = 1e-4;

/// 四通道曲线的通道标识。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveChannel {
    /// 复合主曲线（同时作用于 R、G、B；黑白负片唯一生效的曲线通道）。
    #[default]
    Rgb,
    /// 红通道曲线（黑白负片忽略并保留原值）。
    R,
    /// 绿通道曲线（黑白负片忽略并保留原值）。
    G,
    /// 蓝通道曲线（黑白负片忽略并保留原值）。
    B,
}

impl CurveChannel {
    /// 界面按此顺序列出四个曲线通道。
    pub const ALL: [Self; 4] = [Self::Rgb, Self::R, Self::G, Self::B];

    /// 稳定的通道键名。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::R => "r",
            Self::G => "g",
            Self::B => "b",
        }
    }
}

fn default_channel_points() -> Vec<[f64; 2]> {
    DEFAULT_CURVE_POINTS.to_vec()
}

/// `[curve]`：四通道色调曲线控制点（格式第 12 版）。
///
/// 每条通道为按横坐标严格递增排列的 `[x, y]` 控制点列表（`x, y ∈ [0, 1]`，2–16 个点）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToneCurve {
    /// 复合主曲线（默认 `[[0.0, 0.0], [1.0, 1.0]]`）。
    #[serde(default = "default_channel_points")]
    pub rgb: Vec<[f64; 2]>,
    /// 红通道曲线（默认 `[[0.0, 0.0], [1.0, 1.0]]`）。
    #[serde(default = "default_channel_points")]
    pub r: Vec<[f64; 2]>,
    /// 绿通道曲线（默认 `[[0.0, 0.0], [1.0, 1.0]]`）。
    #[serde(default = "default_channel_points")]
    pub g: Vec<[f64; 2]>,
    /// 蓝通道曲线（默认 `[[0.0, 0.0], [1.0, 1.0]]`）。
    #[serde(default = "default_channel_points")]
    pub b: Vec<[f64; 2]>,
}

impl Default for ToneCurve {
    fn default() -> Self {
        Self {
            rgb: default_channel_points(),
            r: default_channel_points(),
            g: default_channel_points(),
            b: default_channel_points(),
        }
    }
}

impl ToneCurve {
    /// 读取指定通道的控制点切片。
    pub fn channel(&self, ch: CurveChannel) -> &[[f64; 2]] {
        match ch {
            CurveChannel::Rgb => &self.rgb,
            CurveChannel::R => &self.r,
            CurveChannel::G => &self.g,
            CurveChannel::B => &self.b,
        }
    }

    /// 获取指定通道的可变控制点列表。
    pub fn channel_mut(&mut self, ch: CurveChannel) -> &mut Vec<[f64; 2]> {
        match ch {
            CurveChannel::Rgb => &mut self.rgb,
            CurveChannel::R => &mut self.r,
            CurveChannel::G => &mut self.g,
            CurveChannel::B => &mut self.b,
        }
    }

    /// 复位单条通道为默认直线 `[[0.0, 0.0], [1.0, 1.0]]`。
    pub fn reset_channel(&mut self, ch: CurveChannel) {
        *self.channel_mut(ch) = default_channel_points();
    }

    /// 单条通道是否为默认恒等直线（两点 `(0, 0)` 与 `(1, 1)`）。
    pub fn is_channel_identity(points: &[[f64; 2]]) -> bool {
        points.len() == 2
            && points[0][0] == 0.0
            && points[0][1] == 0.0
            && points[1][0] == 1.0
            && points[1][1] == 1.0
    }

    /// 指定通道是否为默认恒等直线。
    pub fn channel_is_identity(&self, ch: CurveChannel) -> bool {
        Self::is_channel_identity(self.channel(ch))
    }

    /// 四条通道是否全部为默认恒等直线。
    pub fn is_identity(&self) -> bool {
        Self::is_channel_identity(&self.rgb)
            && Self::is_channel_identity(&self.r)
            && Self::is_channel_identity(&self.g)
            && Self::is_channel_identity(&self.b)
    }

    /// 对当前胶片（`mono` 为黑白）是否有需要执行的非恒等曲线。
    /// 黑白负片仅看主曲线 `rgb`，`r/g/b` 原值保留但不触发曲线管线。
    pub fn is_active_for(&self, mono: bool) -> bool {
        if mono {
            !Self::is_channel_identity(&self.rgb)
        } else {
            !self.is_identity()
        }
    }

    /// 校验四条通道的控制点是否合法：点数 ∈ `[2, CURVE_MAX_POINTS]`、坐标有限且 ∈ `[0, 1]`、
    /// 横坐标严格递增。
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        for (key, pts) in [
            ("curve.rgb", self.rgb.as_slice()),
            ("curve.r", self.r.as_slice()),
            ("curve.g", self.g.as_slice()),
            ("curve.b", self.b.as_slice()),
        ] {
            validate_channel(key, pts)?;
        }
        Ok(())
    }
}

fn validate_channel(key: &'static str, points: &[[f64; 2]]) -> Result<(), (&'static str, String)> {
    if points.len() < 2 {
        return Err((
            key,
            format!("至少需要 2 个控制点，当前只有 {} 个", points.len()),
        ));
    }
    if points.len() > CURVE_MAX_POINTS {
        return Err((
            key,
            format!(
                "最多允许 {CURVE_MAX_POINTS} 个控制点，当前有 {} 个",
                points.len()
            ),
        ));
    }
    let mut prev_x = f64::NEG_INFINITY;
    for (idx, &[x, y]) in points.iter().enumerate() {
        if !x.is_finite() || !y.is_finite() {
            return Err((key, format!("第 {idx} 个控制点 [{x}, {y}] 不是有限数")));
        }
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err((
                key,
                format!("第 {idx} 个控制点 [{x}, {y}] 超出 [0, 1] 范围"),
            ));
        }
        if x <= prev_x {
            return Err((
                key,
                format!("第 {idx} 个控制点横坐标 {x} 不大于前一点 {prev_x}（须严格递增）"),
            ));
        }
        prev_x = x;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Fritsch–Carlson (1980) 单调分段三次埃尔米特样条
// ---------------------------------------------------------------------------

/// 单通道单调分段三次埃尔米特样条（Fritsch & Carlson 1980，SIAM J. Numer. Anal. 17(2):238–246）。
///
/// 性质：
/// - 严格穿过所有控制点；
/// - 区间内 $C^1$ 连续，单调段绝不过冲或振铃；
/// - 首点左侧水平延拓 `y_0`，末点右侧水平延拓 `y_{n-1}`，支持抬黑点/压白点与拉黑/提白裁切；
/// - 输出始终钳位在 `[0, 1]`。
#[derive(Clone, Debug)]
pub struct MonotoneSpline {
    points: Vec<[f64; 2]>,
    tangents: Vec<f64>,
}

impl MonotoneSpline {
    /// 由已按 `x` 严格递增排列的控制点构建单调三次样条。
    /// 若输入不足 2 点或含退化重复 `x`，安全退回恒等映射，绝不 panic。
    pub fn build(points: &[[f64; 2]]) -> Self {
        let mut clean: Vec<[f64; 2]> = Vec::with_capacity(points.len().max(2));
        for &[x, y] in points {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            let x = x.clamp(0.0, 1.0);
            let y = y.clamp(0.0, 1.0);
            if let Some(last) = clean.last()
                && x <= last[0]
            {
                continue;
            }
            clean.push([x, y]);
        }
        if clean.len() < 2 {
            clean = DEFAULT_CURVE_POINTS.to_vec();
        }

        let n = clean.len();
        if n == 2 {
            let slope = (clean[1][1] - clean[0][1]) / (clean[1][0] - clean[0][0]);
            return Self {
                points: clean,
                tangents: vec![slope, slope],
            };
        }

        let m_count = n - 1;
        let mut h = Vec::with_capacity(m_count);
        let mut delta = Vec::with_capacity(m_count);
        for i in 0..m_count {
            let hi = clean[i + 1][0] - clean[i][0];
            h.push(hi);
            delta.push((clean[i + 1][1] - clean[i][1]) / hi);
        }

        let mut tangents = vec![0.0; n];
        // 端点切线取相邻割线斜率；内部点在同号时用加权调和平均（Brodlie / Fritsch–Butland），异号或平段置 0。
        tangents[0] = delta[0];
        tangents[n - 1] = delta[m_count - 1];
        for i in 1..n - 1 {
            if delta[i - 1] * delta[i] > 0.0 {
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                tangents[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
            } else {
                tangents[i] = 0.0;
            }
        }

        // Fritsch–Carlson 单调约束：每个子区间 (α, β) 落在半径 3 的圆内，消除任何三次过冲。
        for i in 0..m_count {
            let d = delta[i];
            if d.abs() < 1e-12 {
                tangents[i] = 0.0;
                tangents[i + 1] = 0.0;
                continue;
            }
            let mut alpha = tangents[i] / d;
            let mut beta = tangents[i + 1] / d;
            if alpha < 0.0 {
                alpha = 0.0;
                tangents[i] = 0.0;
            }
            if beta < 0.0 {
                beta = 0.0;
                tangents[i + 1] = 0.0;
            }
            let r2 = alpha * alpha + beta * beta;
            if r2 > 9.0 {
                let tau = 3.0 / r2.sqrt();
                tangents[i] = tau * alpha * d;
                tangents[i + 1] = tau * beta * d;
            }
        }

        Self {
            points: clean,
            tangents,
        }
    }

    /// 在 `x ∈ [0, 1]` 处求曲线值，结果钳位在 `[0, 1]`。
    pub fn eval(&self, x: f64) -> f64 {
        let first = self.points[0];
        if x <= first[0] {
            return first[1];
        }
        let last_idx = self.points.len() - 1;
        let last = self.points[last_idx];
        if x >= last[0] {
            return last[1];
        }
        // 控制点最多 16 个，顺序扫描比二分更快且分支可预测。
        let mut seg = 0;
        while seg + 1 < last_idx && x > self.points[seg + 1][0] {
            seg += 1;
        }
        let x0 = self.points[seg][0];
        let x1 = self.points[seg + 1][0];
        let y0 = self.points[seg][1];
        let y1 = self.points[seg + 1][1];
        let h = x1 - x0;
        let t = (x - x0) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        (h00 * y0 + h10 * h * self.tangents[seg] + h01 * y1 + h11 * h * self.tangents[seg + 1])
            .clamp(0.0, 1.0)
    }
}

/// 在 `[0, 1]` 上均匀采样 `samples` 个点（含首尾 0 与 1），供桌面端与 Web 端绘制与引擎完全一致的曲线。
pub fn sample_channel(points: &[[f64; 2]], samples: usize) -> Vec<f64> {
    if samples == 0 {
        return Vec::new();
    }
    if samples == 1 {
        return vec![MonotoneSpline::build(points).eval(0.0)];
    }
    let spline = MonotoneSpline::build(points);
    let denom = (samples - 1) as f64;
    (0..samples)
        .map(|i| spline.eval(i as f64 / denom))
        .collect()
}

// ---------------------------------------------------------------------------
// 感知域传递函数（精确 sRGB OETF / EOTF，与实时直方图横轴一一对齐）
// ---------------------------------------------------------------------------

/// 线性光 `[0, 1]` → 感知域 `[0, 1]`（IEC 61966-2-1 sRGB OETF）。
#[inline]
pub fn linear_to_perceptual(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// 感知域 `[0, 1]` → 线性光 `[0, 1]`（IEC 61966-2-1 sRGB EOTF）。
#[inline]
pub fn perceptual_to_linear(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.040_45 {
        t / 12.92
    } else {
        ((t + 0.055) / 1.055).powf(2.4)
    }
}

// ---------------------------------------------------------------------------
// 合并四通道的 1D 感知查找表（CPU f64 参考与 GPU WGSL 共享同一份节点数据）
// ---------------------------------------------------------------------------

/// 复合主曲线与 R/G/B 分通道合成后的 1024 点感知域查找表：
/// 彩色胶片为 $F_k(t) = f_k(f_{\text{RGB}}(t))$；黑白胶片三通道均为 $f_{\text{RGB}}(t)$（严格灰度）。
#[derive(Clone, Debug, PartialEq)]
pub struct ToneCurveLut {
    pub values: Box<[[f64; 3]; CURVE_LUT_SIZE]>,
}

impl ToneCurveLut {
    /// 由 [`ToneCurve`] 构建合成 1D 感知查找表。
    pub fn build(curve: &ToneCurve, mono: bool) -> Self {
        let master = MonotoneSpline::build(&curve.rgb);
        let mut values = Box::new([[0.0; 3]; CURVE_LUT_SIZE]);
        let denom = (CURVE_LUT_SIZE - 1) as f64;
        if mono {
            for (i, slot) in values.iter_mut().enumerate() {
                let y = master.eval(i as f64 / denom);
                *slot = [y, y, y];
            }
        } else {
            let sr = MonotoneSpline::build(&curve.r);
            let sg = MonotoneSpline::build(&curve.g);
            let sb = MonotoneSpline::build(&curve.b);
            for (i, slot) in values.iter_mut().enumerate() {
                let m = master.eval(i as f64 / denom);
                *slot = [sr.eval(m), sg.eval(m), sb.eval(m)];
            }
        }
        Self { values }
    }

    /// 恒等 1D 感知查找表（GPU 缓冲初始化占位用）。
    pub fn identity_gpu_bytes() -> Vec<u8> {
        let denom = (CURVE_LUT_SIZE - 1) as f32;
        let mut bytes = Vec::with_capacity(CURVE_LUT_SIZE * 16);
        for i in 0..CURVE_LUT_SIZE {
            let v = i as f32 / denom;
            for c in [v, v, v, 0.0f32] {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        bytes
    }

    /// 转为 GPU 只读存储缓冲字节（1024 个 `vec4<f32>`，共 16 KiB）。
    pub fn to_gpu_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(CURVE_LUT_SIZE * 16);
        for &[r, g, b] in self.values.iter() {
            for c in [r as f32, g as f32, b as f32, 0.0f32] {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        bytes
    }

    #[inline]
    fn lookup_channel(&self, ch: usize, t: f64) -> f64 {
        let last = (CURVE_LUT_SIZE - 1) as f64;
        let g = (t.clamp(0.0, 1.0)) * last;
        let i = (g.floor() as usize).min(CURVE_LUT_SIZE - 2);
        let f = g - i as f64;
        self.values[i][ch] * (1.0 - f) + self.values[i + 1][ch] * f
    }

    /// 对线性 Rec.2020 RGB 施加合成曲线（规格第 27.4 节）。
    pub fn apply_rgb(&self, rgb: [f64; 3]) -> [f64; 3] {
        [
            perceptual_to_linear(self.lookup_channel(0, linear_to_perceptual(rgb[0]))),
            perceptual_to_linear(self.lookup_channel(1, linear_to_perceptual(rgb[1]))),
            perceptual_to_linear(self.lookup_channel(2, linear_to_perceptual(rgb[2]))),
        ]
    }

    /// 对黑白反射率施加主曲线（严格单通道标量，输出 `R = G = B` 逐位一致）。
    pub fn apply_mono(&self, rho: f64) -> f64 {
        perceptual_to_linear(self.lookup_channel(0, linear_to_perceptual(rho)))
    }
}
