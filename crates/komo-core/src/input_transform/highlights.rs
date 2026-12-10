//! RAW 的高光恢复（规格第 4.6 节，D-24 补充二）：没有通道饱和的数据原样保留，部分通道饱和的由没饱和的
//! 通道估计（Zhang & Brainard 2004 的条件期望），三个通道都饱和的是中性的白。
//!
//! RAW 解码流水线（`komo-raw`）在裁切量化之后、转向之前调用一次，逐像素，在面积平均之前，结果写回同一份
//! 16 位像素：比 1 大的值用 A 通道当分母（规格 4.6.5）。全部 f64、只有这一份实现（和 `camera.rs` 一样），GPU
//! 没有它的副本。函数名和规格 4.6 的小节对应。
//!
//! 整图入口是 [`recover_highlights`]；分段入口（规格 4.6.7，D-42 补充三）把同一份实现拆成可以分给多个 Worker
//! 的几步：[`HighlightHistogram`] → [`highlight_prelude`] → [`HighlightMoments`] → [`highlight_plan`] →
//! [`apply_highlight_rows`]。统计量是精确的整数和，按任意分段算完再合并，结果和整图一次算完逐位相同；
//! [`recover`] 本身就由这几步组成。

use std::ops::Range;

use super::camera::{CameraColor, CameraColorError, solve};
use super::reference::CODE_MAX;

/// 4.6.1：直方图的格数（x = 1 另算一格），从 [`SPIKE_FROM`] 往上找堆积。
const BINS: usize = 512;
const SPIKE_FROM: f64 = 0.9;
/// 4.6.2：饱和程度的斜坡宽度（相对饱和电平）。
const RAMP: f64 = 0.06;
/// 4.6.2：5 × 5 的外圈只算一半。
const OUTER_WEIGHT: f64 = 0.5;
/// 4.6.3：参加统计的像素，最亮的 x′ 至少是这么多。
const PRIOR_MIN_BRIGHTNESS: f64 = 0.3;
/// 4.6.3：中性先验的权重和非对角元素。
const PRIOR_WEIGHT: f64 = 0.3;
const PRIOR_CORRELATION: f64 = 0.995;
/// 4.6.4：没有余量的判断，和滚降到中性的白从多满开始。
const MIN_HEADROOM: f64 = 1.02;
const ROLLOFF_FROM: f64 = 0.7;

/// 每像素的字节数：R、G、B、A 各 16 位，本机字节序。
const PIXEL_BYTES: usize = 8;
/// 膨胀的半宽（行）。
const REACH: usize = 2;
/// 分段恢复时，一段上下各要多少行改动前的邻行（规格 4.6.7）。
pub const HIGHLIGHT_REACH: usize = REACH;

/// 恢复用的参数和结果，日志和测试用。
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightRecovery {
    /// 4.6.1：三个通道的饱和电平 s。
    pub saturation: [f64; 3],
    /// 4.6.3：估计第 k 个通道时第 j 个通道的系数 c[k][j]（j = k 的是 0）。
    pub coefficients: [[f64; 3]; 3],
    /// 4.6.4：L_c，三个通道都饱和时中性灰的亮度（相机白是 1）。
    pub white: f64,
    /// 改动的像素数。
    pub pixels: u64,
}

/// 规格 4.6：恢复 `pixels`（RGBA 16 位，行优先，没有行间填充，每行 `width` 个像素）里的高光，就地写回。
/// 没有通道到饱和电平附近、或者没有余量时什么也不做，返回 `None`。
pub fn recover_highlights(
    pixels: &mut [u8],
    width: usize,
    camera: &CameraColor,
) -> Result<Option<HighlightRecovery>, CameraColorError> {
    let camera_white = solve(camera)?.camera_white;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    Ok(recover(pixels, width, camera_white, threads))
}

/// [`recover_highlights`]，相机白由调用方给（已经求过相机白的调用方用它，免得再解一次第 6 章）。
pub fn recover_highlights_with_white(
    pixels: &mut [u8],
    width: usize,
    camera_white: [f64; 3],
) -> Option<HighlightRecovery> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    recover(pixels, width, camera_white, threads)
}

/// [`recover_highlights`]，相机白和线程数由调用方给。结果和线程数无关。由分段入口组成（规格 4.6.7）。
fn recover(
    pixels: &mut [u8],
    width: usize,
    camera_white: [f64; 3],
    threads: usize,
) -> Option<HighlightRecovery> {
    assert!(width > 0 && pixels.len().is_multiple_of(width * PIXEL_BYTES));
    let height = pixels.len() / (width * PIXEL_BYTES);
    if height == 0 {
        return None;
    }
    let histogram = fold_rows(
        pixels,
        width,
        threads,
        HighlightHistogram::of_rows,
        |mut a, b| {
            a.merge(&b);
            a
        },
    );
    let prelude = highlight_prelude(&histogram, camera_white)?;
    let moments = fold_rows(
        pixels,
        width,
        threads,
        |part| HighlightMoments::of_rows(part, &prelude),
        |mut a, b| {
            a.merge(&b);
            a
        },
    );
    let plan = highlight_plan(&prelude, &moments)?;
    let changed = apply(pixels, width, height, &plan.0, threads);
    Some(plan.recovery(changed))
}

// ---------------------------------------------------------------------------
// 4.6.7 分段入口
// ---------------------------------------------------------------------------

/// 规格 4.6.1 的直方图（每格三个通道的像素数）。按任意分段算完再 [`merge`](Self::merge)，和整图一次算完相同。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightHistogram(Histogram);

impl HighlightHistogram {
    /// 序列化后的字节数：(512 + 1) 格 × 3 个通道 × 8 字节。
    pub const BYTES: usize = (BINS + 1) * 3 * 8;

    /// 一段像素（RGBA 16 位，整行）的直方图。
    pub fn of_rows(rows: &[u8]) -> Self {
        let mut h = vec![[0u64; 3]; BINS + 1];
        for bytes in rows.as_chunks::<PIXEL_BYTES>().0 {
            for (k, code) in pixel(bytes, 0).into_iter().enumerate() {
                h[bin(code)][k] += 1;
            }
        }
        Self(h)
    }

    /// 加上另一段的计数。
    pub fn merge(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            for k in 0..3 {
                a[k] += b[k];
            }
        }
    }

    /// 固定的小端布局，给跨 Worker 转发用（前端只当不透明字节）。
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// [`to_bytes`](Self::to_bytes) 的逆；长度不对时返回 `None`。
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        let values: Vec<u64> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();
        Some(Self(
            values
                .as_chunks::<3>()
                .0
                .iter()
                .map(|v| [v[0], v[1], v[2]])
                .collect(),
        ))
    }
}

/// 由全图直方图得到的饱和电平和余量（规格 4.6.1、4.6.4），算二阶矩要用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightPrelude {
    saturation: [f64; 3],
    camera_white: [f64; 3],
    white: f64,
}

/// 规格 4.6.1、4.6.4：全图直方图 → 饱和电平和余量。没有余量时返回 `None`（什么也不用做）。
pub fn highlight_prelude(
    histogram: &HighlightHistogram,
    camera_white: [f64; 3],
) -> Option<HighlightPrelude> {
    let saturation = saturation_levels(&histogram.0);
    let white = headroom(saturation, camera_white);
    (white > MIN_HEADROOM).then_some(HighlightPrelude {
        saturation,
        camera_white,
        white,
    })
}

/// 规格 4.6.3 的二阶矩（码值乘积的整数和）和到斜坡上的像素数。按任意分段算完再合并，和整图相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HighlightMoments {
    sums: [u64; 6],
    near: u64,
}

impl HighlightMoments {
    /// 序列化后的字节数：7 个 `u64`。
    pub const BYTES: usize = 7 * 8;

    /// 一段像素（RGBA 16 位，整行）的二阶矩。
    pub fn of_rows(rows: &[u8], prelude: &HighlightPrelude) -> Self {
        let mut sums = [0u64; 6];
        let mut near = 0u64;
        for bytes in rows.as_chunks::<PIXEL_BYTES>().0 {
            let codes = pixel(bytes, 0);
            let x = codes.map(to_x);
            if (0..3).any(|k| x[k] >= (1.0 - RAMP) * prelude.saturation[k]) {
                near += 1;
                continue;
            }
            if (0..3).all(|k| x[k] < PRIOR_MIN_BRIGHTNESS * prelude.camera_white[k]) {
                continue;
            }
            let [r, g, b] = codes.map(u64::from);
            for (sum, product) in sums
                .iter_mut()
                .zip([r * r, g * g, b * b, r * g, r * b, g * b])
            {
                *sum += product;
            }
        }
        Self { sums, near }
    }

    /// 加上另一段的和。
    pub fn merge(&mut self, other: &Self) {
        for (a, b) in self.sums.iter_mut().zip(other.sums) {
            *a += b;
        }
        self.near += other.near;
    }

    /// 固定的小端布局，给跨 Worker 转发用。
    pub fn to_bytes(&self) -> Vec<u8> {
        self.sums
            .iter()
            .chain([&self.near])
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// [`to_bytes`](Self::to_bytes) 的逆；长度不对时返回 `None`。
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        let v: Vec<u64> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();
        Some(Self {
            sums: [v[0], v[1], v[2], v[3], v[4], v[5]],
            near: v[6],
        })
    }
}

/// 一张图的恢复参数（规格 4.6.3、4.6.4），交给 [`apply_highlight_rows`]。
#[derive(Clone, Copy, Debug)]
pub struct HighlightPlan(Plan);

impl HighlightPlan {
    /// 恢复结果（日志用），`pixels` 是改动的像素数。
    pub fn recovery(&self, pixels: u64) -> HighlightRecovery {
        HighlightRecovery {
            saturation: self.0.saturation,
            coefficients: self.0.coefficients,
            white: self.0.white,
            pixels,
        }
    }
}

/// 规格 4.6.3：全图的二阶矩 → 回归系数。没有一个像素到斜坡上时返回 `None`（没有要改的）。
pub fn highlight_plan(
    prelude: &HighlightPrelude,
    moments: &HighlightMoments,
) -> Option<HighlightPlan> {
    if moments.near == 0 {
        return None;
    }
    let HighlightPrelude {
        saturation,
        camera_white,
        white,
    } = *prelude;
    Some(HighlightPlan(Plan {
        saturation,
        camera_white,
        coefficients: coefficients(moment_matrix(moments.sums, camera_white)),
        order: order(saturation, camera_white),
        white,
    }))
}

/// 规格 4.6.5：逐像素恢复一段行 `band`，就地写回，返回改动的像素数。`above`、`below` 是这一段上、下紧挨着的
/// 至多 [`HIGHLIGHT_REACH`] 行**改动前**的像素（图边上没有就给空的）。
pub fn apply_highlight_rows(
    band: &mut [u8],
    above: &[u8],
    below: &[u8],
    width: usize,
    plan: &HighlightPlan,
) -> u64 {
    apply_band(band, above, below, width, &plan.0)
}

/// 一张图的恢复参数。
#[derive(Clone, Copy, Debug)]
struct Plan {
    saturation: [f64; 3],
    camera_white: [f64; 3],
    coefficients: [[f64; 3]; 3],
    /// 估计的先后（4.6.4）。
    order: [usize; 3],
    white: f64,
}

fn pixel(row: &[u8], x: usize) -> [u16; 3] {
    let at = |k: usize| {
        let o = x * PIXEL_BYTES + 2 * k;
        u16::from_ne_bytes([row[o], row[o + 1]])
    };
    [at(0), at(1), at(2)]
}

fn to_x(code: u16) -> f64 {
    f64::from(code) / CODE_MAX
}

/// 平滑的斜坡 S(u) = u²(3 − 2u)，u 夹在 [0, 1]。
fn smooth(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// 把 `len` 个东西分给 `threads` 个线程的各段。
fn split(len: usize, threads: usize) -> Vec<Range<usize>> {
    let step = len.div_ceil(threads.max(1)).max(1);
    (0..len)
        .step_by(step)
        .map(|start| start..(start + step).min(len))
        .collect()
}

/// 分行并行地归并一个值；`threads <= 1` 走纯串行退路（兼容单线程 `wasm32`，D-42）。
fn fold_rows<T: Send>(
    pixels: &[u8],
    width: usize,
    threads: usize,
    map: impl Fn(&[u8]) -> T + Sync,
    merge: impl Fn(T, T) -> T,
) -> T {
    if threads <= 1 {
        return map(pixels);
    }
    let stride = width * PIXEL_BYTES;
    let map = &map;
    let qos = crate::worker::CallerQos::current();
    let parts: Vec<T> = std::thread::scope(|scope| {
        let handles: Vec<_> = split(pixels.len() / stride, threads)
            .into_iter()
            .map(|rows| {
                let part = &pixels[rows.start * stride..rows.end * stride];
                scope.spawn(move || {
                    qos.apply();
                    map(part)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("统计线程没有 panic"))
            .collect()
    });
    parts.into_iter().reduce(merge).expect("至少一行")
}

// ---------------------------------------------------------------------------
// 4.6.1 饱和电平
// ---------------------------------------------------------------------------

type Histogram = Vec<[u64; 3]>;

/// 码值落在第几格：⌊x · 512⌋，x = 1 是最后一格。
fn bin(code: u16) -> usize {
    (usize::from(code) * BINS) / 65_535
}

/// 规格 4.6.1：三个通道的饱和电平。
fn saturation_levels(histogram: &Histogram) -> [f64; 3] {
    let total: u64 = histogram.iter().map(|h| h[0]).sum();
    let lowest = (SPIKE_FROM * BINS as f64) as usize;
    std::array::from_fn(|k| {
        let count = |b: usize| histogram[b][k];
        let spike = (lowest..=BINS).rev().find(|&b| {
            let around = || (b - 10..=(b + 10).min(BINS)).filter(|j| j.abs_diff(b) >= 4);
            let sum: u64 = around().map(count).sum();
            let cells = around().count() as u64;
            cells * count(b) > 5 * sum.max(cells) && 10_000 * count(b) > total
        });
        let Some(spike) = spike else {
            return 1.0;
        };
        let mut lower = spike;
        while spike - lower < 6 && count(lower - 1) > 3 * count(lower - 10).max(1) {
            lower -= 1;
        }
        lower as f64 / BINS as f64
    })
}

// ---------------------------------------------------------------------------
// 4.6.2 饱和的程度
// ---------------------------------------------------------------------------

/// 规格 4.6.2：一个像素自己的 r。
fn ramp(x: [f64; 3], saturation: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| {
        let s = saturation[k];
        smooth((x[k] - (1.0 - RAMP) * s) / (RAMP * s))
    })
}

/// 一行的 r 在横向 3 个、5 个像素里的最大值，有没有不是 0 的。
#[derive(Clone)]
struct RampRow {
    inner: Vec<[f64; 3]>,
    outer: Vec<[f64; 3]>,
    any: bool,
}

impl RampRow {
    fn new(row: &[u8], width: usize, saturation: [f64; 3]) -> Self {
        // 多数行一个到斜坡上的像素也没有：先按码值查，不算 r。
        let limit = saturation.map(|s| (1.0 - RAMP) * s * CODE_MAX);
        let any = row.as_chunks::<PIXEL_BYTES>().0.iter().any(|bytes| {
            let codes = pixel(bytes, 0);
            (0..3).any(|k| f64::from(codes[k]) > limit[k])
        });
        if !any {
            return Self {
                inner: Vec::new(),
                outer: Vec::new(),
                any,
            };
        }
        let r: Vec<[f64; 3]> = (0..width)
            .map(|x| ramp(pixel(row, x).map(to_x), saturation))
            .collect();
        let spread = |reach: usize| -> Vec<[f64; 3]> {
            (0..width)
                .map(|x| {
                    r[x.saturating_sub(reach)..=(x + reach).min(width - 1)]
                        .iter()
                        .fold([0.0; 3], |m: [f64; 3], v| {
                            std::array::from_fn(|k| m[k].max(v[k]))
                        })
                })
                .collect()
        };
        Self {
            inner: spread(1),
            outer: spread(2),
            any,
        }
    }
}

// ---------------------------------------------------------------------------
// 4.6.3 先验
// ---------------------------------------------------------------------------

/// 规格 4.6.3：码值乘积的整数和 → 二阶矩 M（白平衡后的单位）。码值的乘积用整数加：一亿像素的 65535² 也不到
/// 2⁶⁰，和怎么分段无关。
fn moment_matrix(sums: [u64; 6], w: [f64; 3]) -> [[f64; 3]; 3] {
    let value = |index: usize, a: usize, b: usize| {
        sums[index] as f64 / (CODE_MAX * CODE_MAX) / (w[a] * w[b])
    };
    let (rg, rb, gb) = (value(3, 0, 1), value(4, 0, 2), value(5, 1, 2));
    [
        [value(0, 0, 0), rg, rb],
        [rg, value(1, 1, 1), gb],
        [rb, gb, value(2, 2, 2)],
    ]
}

/// 规格 4.6.3：归一、加中性先验，再求过原点的回归系数。
fn coefficients(moments: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let trace = (moments[0][0] + moments[1][1] + moments[2][2]) / 3.0;
    let scale = if trace > 0.0 { 1.0 / trace } else { 0.0 };
    let m: [[f64; 3]; 3] = std::array::from_fn(|a| {
        std::array::from_fn(|b| {
            let neutral = if a == b { 1.0 } else { PRIOR_CORRELATION };
            moments[a][b] * scale + PRIOR_WEIGHT * neutral
        })
    });
    std::array::from_fn(|k| {
        let (a, b) = ((k + 1) % 3, (k + 2) % 3);
        let det = m[a][a] * m[b][b] - m[a][b] * m[a][b];
        let mut c = [0.0; 3];
        c[a] = (m[k][a] * m[b][b] - m[k][b] * m[a][b]) / det;
        c[b] = (m[k][b] * m[a][a] - m[k][a] * m[a][b]) / det;
        c
    })
}

// ---------------------------------------------------------------------------
// 4.6.4 估计
// ---------------------------------------------------------------------------

/// 规格 4.6.4：L_c = max_k (s_k / w_k)。
fn headroom(saturation: [f64; 3], camera_white: [f64; 3]) -> f64 {
    (0..3)
        .map(|k| saturation[k] / camera_white[k])
        .fold(0.0, f64::max)
}

/// 规格 4.6.4：先饱和的通道在前。
fn order(saturation: [f64; 3], camera_white: [f64; 3]) -> [usize; 3] {
    let mut order = [0, 1, 2];
    order.sort_by(|&a, &b| {
        (saturation[a] / camera_white[a]).total_cmp(&(saturation[b] / camera_white[b]))
    });
    order
}

/// 规格 4.6.4：一个像素恢复后的 o（白平衡后的单位）。`x` 是相机值，`t` 是饱和的程度。
fn estimate(plan: &Plan, x: [f64; 3], t: [f64; 3]) -> [f64; 3] {
    let p: [f64; 3] = std::array::from_fn(|k| x[k] / plan.camera_white[k]);
    let mut o = p;
    for k in plan.order {
        if t[k] > 0.0 {
            let c = plan.coefficients[k];
            let e = (c[0] * o[0] + c[1] * o[1] + c[2] * o[2]).min(plan.white);
            o[k] = p[k] + t[k] * (e - p[k]).max(0.0);
        }
    }
    let fill = (0..3)
        .map(|k| x[k] / plan.saturation[k])
        .fold(f64::INFINITY, f64::min);
    let mut sorted = t;
    sorted.sort_by(|a, b| b.total_cmp(a));
    let roll = smooth((fill - ROLLOFF_FROM) / (1.0 - ROLLOFF_FROM)) * sorted[1];
    o.map(|v| v + roll * (plan.white - v).max(0.0))
}

// ---------------------------------------------------------------------------
// 4.6.5 写回
// ---------------------------------------------------------------------------

/// 规格 4.6.5：相机值（可以大于 1）→ 码值和分母。
fn encode(value: [f64; 3]) -> [u16; 4] {
    let max = value.into_iter().fold(1.0, f64::max);
    let denominator = (CODE_MAX / max).floor();
    let [r, g, b] = value.map(|v| (v * denominator).round().clamp(0.0, CODE_MAX) as u16);
    [r, g, b, denominator as u16]
}

/// 逐像素恢复，就地写回，返回改动的像素数。每个线程管一段行；段边上要看的邻行先拷出来（邻段会被改）。
/// `threads <= 1` 走纯串行退路（兼容单线程 `wasm32`，D-42）。
fn apply(pixels: &mut [u8], width: usize, height: usize, plan: &Plan, threads: usize) -> u64 {
    if threads <= 1 {
        return apply_band(pixels, &[], &[], width, plan);
    }
    let stride = width * PIXEL_BYTES;
    let bands = split(height, threads);
    let rows = |pixels: &[u8], range: Range<usize>| -> Vec<u8> {
        pixels[range.start * stride..range.end * stride].to_vec()
    };
    let borders: Vec<(Vec<u8>, Vec<u8>)> = bands
        .iter()
        .map(|band| {
            (
                rows(pixels, band.start.saturating_sub(REACH)..band.start),
                rows(pixels, band.end..(band.end + REACH).min(height)),
            )
        })
        .collect();
    let qos = crate::worker::CallerQos::current();
    std::thread::scope(|scope| {
        let mut rest = pixels;
        let mut handles = Vec::new();
        for (band, (above, below)) in bands.iter().zip(&borders) {
            let (part, tail) = rest.split_at_mut(band.len() * stride);
            rest = tail;
            handles.push(scope.spawn(move || {
                qos.apply();
                apply_band(part, above, below, width, plan)
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().expect("恢复线程没有 panic"))
            .sum()
    })
}

fn apply_band(band: &mut [u8], above: &[u8], below: &[u8], width: usize, plan: &Plan) -> u64 {
    let stride = width * PIXEL_BYTES;
    let (before, count, after) = (
        above.len() / stride,
        band.len() / stride,
        below.len() / stride,
    );
    // 第 j 行（相对段的第一行）的 r；处理到第 y 行时只要 y + 2 行及以前的，后面的还没改。
    let ramp_row = |band: &[u8], j: isize| -> Option<RampRow> {
        let row = if j < 0 {
            let index = before as isize + j;
            (index >= 0).then(|| &above[index as usize * stride..][..stride])
        } else if (j as usize) < count {
            Some(&band[j as usize * stride..][..stride])
        } else {
            let index = j as usize - count;
            (index < after).then(|| &below[index * stride..][..stride])
        };
        row.map(|row| RampRow::new(row, width, plan.saturation))
            .filter(|row| row.any)
    };
    let reach = REACH as isize;
    let mut window: Vec<Option<RampRow>> = (-reach..reach).map(|j| ramp_row(band, j)).collect();
    let mut changed = 0;
    for y in 0..count {
        window.push(ramp_row(band, y as isize + reach));
        if window.iter().any(Option::is_some) {
            let row = &mut band[y * stride..(y + 1) * stride];
            changed += apply_row(row, &window, width, plan);
        }
        window.remove(0);
    }
    changed
}

/// 一行：`window` 是上下各两行的 r。
fn apply_row(row: &mut [u8], window: &[Option<RampRow>], width: usize, plan: &Plan) -> u64 {
    let mut changed = 0;
    for x in 0..width {
        let mut t = [0.0f64; 3];
        for (j, neighbor) in window.iter().enumerate() {
            let Some(neighbor) = neighbor else { continue };
            let near = j.abs_diff(REACH) <= 1;
            for k in 0..3 {
                t[k] = t[k].max(OUTER_WEIGHT * neighbor.outer[x][k]);
                if near {
                    t[k] = t[k].max(neighbor.inner[x][k]);
                }
            }
        }
        if t == [0.0; 3] {
            continue;
        }
        let camera = pixel(row, x).map(to_x);
        let o = estimate(plan, camera, t);
        if (0..3).all(|k| o[k] == camera[k] / plan.camera_white[k]) {
            continue;
        }
        let codes = encode(std::array::from_fn(|k| o[k] * plan.camera_white[k]));
        for (bytes, code) in row[x * PIXEL_BYTES..][..PIXEL_BYTES]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(codes)
        {
            *bytes = code.to_ne_bytes();
        }
        changed += 1;
    }
    changed
}

#[cfg(test)]
mod tests;
