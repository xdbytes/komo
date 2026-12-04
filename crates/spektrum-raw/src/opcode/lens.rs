//! 镜头校正：WarpRectilinear、WarpFisheye、WarpRectilinear2、FixVignetteRadial
//! （DNG 规范 1.7.1 第 106–111、120–122 页）。
//!
//! 共同的坐标约定照规范：像素坐标 (x, y) 是整数下标，(x₀, y₀) = (0, 0) 是左上角的像素，
//! (x₁, y₁) = (宽 − 1, 高 − 1) 是右下角的像素；光学中心 c = x₀ + ĉ(x₁ − x₀)；m 是中心到最远像素的
//! 距离，r 是归一化的距离。SDK 取 x₁ = 宽（开区间的右边界），中心差 ĉ 个像素以内，看不出来。

use rayon::prelude::*;

use super::{Reader, Stage};
use crate::RawError;
use crate::planes::Planes;

/// 中心和归一化半径（第 107 页）。
#[derive(Clone, Copy, Debug)]
struct Frame {
    cx: f64,
    cy: f64,
    m: f64,
}

impl Frame {
    fn new(image: &Planes, center: [f64; 2]) -> Self {
        Self::of_size(image.width, image.height, center)
    }

    /// 宽 `width`、高 `height` 的整幅图上的中心和归一化半径（分带时每带拿整图的尺寸算，结果和整图逐位相同）。
    fn of_size(width: usize, height: usize, center: [f64; 2]) -> Self {
        let (x1, y1) = ((width - 1) as f64, (height - 1) as f64);
        let cx = center[0] * x1;
        let cy = center[1] * y1;
        let mx = cx.abs().max((x1 - cx).abs());
        let my = cy.abs().max((y1 - cy).abs());
        // 1×1 的图 m = 0：没有可校正的，取 1 免得除以 0。
        let m = (mx * mx + my * my).sqrt().max(1.0);
        Self { cx, cy, m }
    }
}

fn read_center(reader: &mut Reader<'_>) -> Result<[f64; 2], RawError> {
    let center = [reader.finite()?, reader.finite()?];
    if center.iter().any(|c| !(0.0..=1.0).contains(c)) {
        return Err(reader.error(format!("光学中心 {center:?} 不在 [0, 1] 里")));
    }
    Ok(center)
}

/// 系数组数 N 必须是 1 或者平面数（第 106 页）。
fn read_set_count(reader: &mut Reader<'_>, image: &Planes) -> Result<usize, RawError> {
    let n = reader.u32()? as usize;
    if n != 1 && n != image.planes {
        return Err(reader.error(format!("有 {n} 组系数，图有 {} 个平面", image.planes)));
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// 重采样
// ---------------------------------------------------------------------------

/// Keys 的三次卷积核（a = −0.5，即 Catmull–Rom）在偏移 −1、0、1、2 上的权重。规范建议用三次样条一类的
/// 核（第 108 页），SDK 用的也是三次核。
fn cubic_weights(t: f64) -> [f64; 4] {
    const A: f64 = -0.5;
    let near = |x: f64| ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0;
    let far = |x: f64| ((A * x - 5.0 * A) * x + 8.0 * A) * x - 4.0 * A;
    [far(1.0 + t), near(t), near(1.0 - t), far(2.0 - t)]
}

/// 在源图第 `plane` 个平面的 (x, y) 处双三次插值，超出边界的取边上的像素。
fn sample(source: &Planes, x: f64, y: f64, plane: usize) -> f64 {
    let (fx, fy) = (x.floor(), y.floor());
    let (wx, wy) = (cubic_weights(x - fx), cubic_weights(y - fy));
    let (last_x, last_y) = (source.width as i64 - 1, source.height as i64 - 1);
    let mut total = 0.0;
    for (j, wyj) in wy.iter().enumerate() {
        let sy = (fy as i64 - 1 + j as i64).clamp(0, last_y) as usize;
        let mut row = 0.0;
        for (i, wxi) in wx.iter().enumerate() {
            let sx = (fx as i64 - 1 + i as i64).clamp(0, last_x) as usize;
            row += wxi * f64::from(source.get(sx, sy, plane));
        }
        total += wyj * row;
    }
    total
}

/// 按映射 `map(平面, x, y) → 源图位置` 重采样整幅图，结果按阶段裁剪。`shared` 为真时各平面用同一个
/// 映射（只有一组系数），每个像素只算一次。
fn warp(
    image: &mut Planes,
    stage: Stage,
    shared: bool,
    map: impl Fn(usize, f64, f64) -> (f64, f64) + Sync,
) {
    let source = image.clone();
    let planes = image.planes;
    let width = image.width;
    image
        .data
        .par_chunks_mut(width * planes)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..width {
                let mut position = map(0, x as f64, y as f64);
                for plane in 0..planes {
                    if plane > 0 && !shared {
                        position = map(plane, x as f64, y as f64);
                    }
                    let value = sample(&source, position.0, position.1, plane);
                    row[x * planes + plane] = stage.store(value as f32);
                }
            }
        });
}

/// 切向畸变（第 107 页）：Δx_t = k_t0 (2 Δx Δy) + k_t1 (r² + 2 Δx²)，Δy_t = k_t1 (2 Δx Δy) + k_t0 (r² + 2 Δy²)。
fn tangential(kt: [f64; 2], dx: f64, dy: f64, r2: f64) -> (f64, f64) {
    (
        kt[0] * (2.0 * dx * dy) + kt[1] * (r2 + 2.0 * dx * dx),
        kt[1] * (2.0 * dx * dy) + kt[0] * (r2 + 2.0 * dy * dy),
    )
}

// ---------------------------------------------------------------------------
// WarpRectilinear（ID 1）
// ---------------------------------------------------------------------------

/// WarpRectilinear（第 106–108 页）：f = k_r0 + k_r1 r² + k_r2 r⁴ + k_r3 r⁶，
/// x′ = c_x + m (f Δx + Δx_t)。
pub(super) fn warp_rectilinear(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "WarpRectilinear");
    let n = read_set_count(&mut reader, image)?;
    let mut sets = Vec::with_capacity(n);
    for _ in 0..n {
        let mut k = [0.0; 6];
        for value in &mut k {
            *value = reader.finite()?;
        }
        sets.push(k);
    }
    let center = read_center(&mut reader)?;
    reader.finish()?;
    let frame = Frame::new(image, center);
    warp(image, stage, n == 1, |plane, x, y| {
        let k = &sets[plane.min(n - 1)];
        let dx = (x - frame.cx) / frame.m;
        let dy = (y - frame.cy) / frame.m;
        let r2 = dx * dx + dy * dy;
        let f = k[0] + r2 * (k[1] + r2 * (k[2] + r2 * k[3]));
        let (tx, ty) = tangential([k[4], k[5]], dx, dy, r2);
        (
            frame.cx + frame.m * (f * dx + tx),
            frame.cy + frame.m * (f * dy + ty),
        )
    });
    Ok(true)
}

// ---------------------------------------------------------------------------
// WarpRectilinear2（ID 14）
// ---------------------------------------------------------------------------

/// WarpRectilinear2（第 120–122 页）：f(r) = Σ_{p=0}^{14} k_rp r^p；reciprocalRadial 为 0 时
/// r_real = r · f(clamp(r, min, max))，否则 r_real = r / f(clamp(r, min, max))；切向和 WarpRectilinear
/// 相同。每组系数是 k_r0…k_r14、k_t0、k_t1、min_valid_radius、max_valid_radius；光学中心和
/// reciprocalRadial 全局一份（参数表的缩进）。
pub(super) fn warp_rectilinear_2(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "WarpRectilinear2");
    let n = read_set_count(&mut reader, image)?;
    let mut sets = Vec::with_capacity(n);
    for _ in 0..n {
        let mut radial = [0.0; 15];
        for value in &mut radial {
            *value = reader.finite()?;
        }
        let tangential = [reader.finite()?, reader.finite()?];
        let range = [reader.finite()?, reader.finite()?];
        if !(0.0 <= range[0] && range[0] < range[1] && range[1] <= 1.0) {
            return Err(reader.error(format!("有效半径 {range:?} 不合要求")));
        }
        sets.push((radial, tangential, range));
    }
    let center = read_center(&mut reader)?;
    let reciprocal = reader.u32()? != 0;
    reader.finish()?;
    let frame = Frame::new(image, center);
    warp(image, stage, n == 1, |plane, x, y| {
        let (radial, kt, [min, max]) = &sets[plane.min(n - 1)];
        let dx = (x - frame.cx) / frame.m;
        let dy = (y - frame.cy) / frame.m;
        let r2 = dx * dx + dy * dy;
        let r = r2.sqrt().clamp(*min, *max);
        let f = radial.iter().rev().fold(0.0, |acc, &k| acc * r + k);
        let ratio = if reciprocal { 1.0 / f } else { f };
        let (tx, ty) = tangential(*kt, dx, dy, r2);
        (
            frame.cx + frame.m * (ratio * dx + tx),
            frame.cy + frame.m * (ratio * dy + ty),
        )
    });
    Ok(true)
}

// ---------------------------------------------------------------------------
// WarpFisheye（ID 2）
// ---------------------------------------------------------------------------

/// WarpFisheye（第 108–110 页）：θ = arctan r，f = (k_r0 θ + k_r1 θ³ + k_r2 θ⁵ + k_r3 θ⁷) / r，
/// x′ = c_x + m f Δx。r = 0 时取极限 f = k_r0。
pub(super) fn warp_fisheye(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "WarpFisheye");
    let n = read_set_count(&mut reader, image)?;
    let mut sets = Vec::with_capacity(n);
    for _ in 0..n {
        let mut k = [0.0; 4];
        for value in &mut k {
            *value = reader.finite()?;
        }
        sets.push(k);
    }
    let center = read_center(&mut reader)?;
    reader.finish()?;
    let frame = Frame::new(image, center);
    warp(image, stage, n == 1, |plane, x, y| {
        let k = &sets[plane.min(n - 1)];
        let dx = (x - frame.cx) / frame.m;
        let dy = (y - frame.cy) / frame.m;
        let r = (dx * dx + dy * dy).sqrt();
        let f = if r < 1e-12 {
            k[0]
        } else {
            let theta = r.atan();
            let t2 = theta * theta;
            theta * (k[0] + t2 * (k[1] + t2 * (k[2] + t2 * k[3]))) / r
        };
        (frame.cx + frame.m * f * dx, frame.cy + frame.m * f * dy)
    });
    Ok(true)
}

// ---------------------------------------------------------------------------
// FixVignetteRadial（ID 3）
// ---------------------------------------------------------------------------

/// FixVignetteRadial（第 110–111 页）：每个平面乘 g = 1 + k₀r² + k₁r⁴ + k₂r⁶ + k₃r⁸ + k₄r¹⁰。
pub(super) fn fix_vignette_radial(
    image: &mut Planes,
    params: &[u8],
    stage: Stage,
) -> Result<bool, RawError> {
    let vignette = Vignette::read(params)?;
    let (width, height) = (image.width, image.height);
    vignette.apply_rows(image, 0, width, height, stage);
    Ok(true)
}

/// 解析好的 FixVignetteRadial。增益只看像素在整图里的位置，所以可以按行带各做各的（D-42 补充三第 4 条修订）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Vignette {
    k: [f64; 5],
    center: [f64; 2],
}

impl Vignette {
    pub(crate) fn read(params: &[u8]) -> Result<Self, RawError> {
        let mut reader = Reader::new(params, "FixVignetteRadial");
        let mut k = [0.0; 5];
        for value in &mut k {
            *value = reader.finite()?;
        }
        let center = read_center(&mut reader)?;
        reader.finish()?;
        Ok(Self { k, center })
    }

    /// `image` 是整图（宽 `width`、高 `height`）从第 `top` 行起的若干行，宽必须和整图相同。
    pub(crate) fn apply_rows(
        &self,
        image: &mut Planes,
        top: usize,
        width: usize,
        height: usize,
        stage: Stage,
    ) {
        assert_eq!(image.width, width, "分带的宽要和整图相同");
        assert!(top + image.height <= height, "行带超出整图");
        let frame = Frame::of_size(width, height, self.center);
        let k = self.k;
        let planes = image.planes;
        image
            .data
            .par_chunks_mut(width * planes)
            .enumerate()
            .for_each(|(j, row)| {
                let dy = ((top + j) as f64 - frame.cy) / frame.m;
                for x in 0..width {
                    let dx = (x as f64 - frame.cx) / frame.m;
                    let r2 = dx * dx + dy * dy;
                    let g = 1.0 + r2 * (k[0] + r2 * (k[1] + r2 * (k[2] + r2 * (k[3] + r2 * k[4]))));
                    for value in &mut row[x * planes..(x + 1) * planes] {
                        *value = stage.store((f64::from(*value) * g) as f32);
                    }
                }
            });
    }

    /// 写进分带输入（[`crate::develop`] 的 `BandHeader`）：7 个 f64 的位。
    pub(crate) fn to_bits(self) -> [u64; 7] {
        let [k0, k1, k2, k3, k4] = self.k;
        [k0, k1, k2, k3, k4, self.center[0], self.center[1]].map(f64::to_bits)
    }

    pub(crate) fn from_bits(bits: [u64; 7]) -> Result<Self, RawError> {
        let v = bits.map(f64::from_bits);
        let vignette = Self {
            k: [v[0], v[1], v[2], v[3], v[4]],
            center: [v[5], v[6]],
        };
        let finite = v.iter().all(|x| x.is_finite());
        let centered = vignette.center.iter().all(|c| (0.0..=1.0).contains(c));
        if finite && centered {
            Ok(vignette)
        } else {
            Err(RawError::Malformed("分带输入不对：暗角校正参数".into()))
        }
    }
}
