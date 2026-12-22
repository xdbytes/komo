//! 噪声估计（`docs/specs/raw-denoise.md` 第 4 节）：从线性 CFA 上量出这张照片的传感器噪声 σ² = a · c + b。
//!
//! 在去马赛克之前做：这时每个采样的噪声互相独立。结果随照片交给引擎（`komo_core::raw_denoise`）。

use komo_core::raw_denoise::{CfaKind, RawNoise};
use rayon::prelude::*;

use crate::demosaic::CfaPattern;
use crate::planes::Planes;
use crate::tags::Layout;

/// 一块是 8×8 个同一颜色位置的样点。
const BLOCK: usize = 8;
/// 块里有样点到了这么亮就不要：接近饱和的地方噪声被削掉。
const MAX_SAMPLE: f32 = 0.9;
/// 按 √亮度 分的档数，和每档至少要有的块数（不够就并到下一档）。
const BINS: usize = 24;
const MIN_BLOCKS: usize = 200;
/// 每档取方差的 10% 分位（避开纹理），再除以 16 自由度 χ² / 16 的同一分位，换成平均值。
const QUANTILE: usize = 10;
const QUANTILE_RATIO: f64 = 0.582;
/// 直线要压在所有点下方，容许的舍入误差。
const FIT_TOLERANCE: f64 = 1.0001;

/// 照片的噪声参数。相机白算不出来、或者整幅都不能用来估计时是 `None`，不降噪。
pub(crate) fn measure(
    cfa: &Planes,
    pattern: CfaPattern,
    layout: &Layout,
    camera_white: Option<[f64; 3]>,
) -> Option<RawNoise> {
    let camera_white = camera_white?;
    let (kind, period) = match pattern {
        CfaPattern::Bayer(_) => (CfaKind::Bayer, 2),
        CfaPattern::XTrans(_) => (CfaKind::XTrans, 6),
    };
    let [a, b] = fit_line(&bin_variances(block_statistics(cfa, period)))?;
    // 量化噪声是 b 的下限：低感照片会估出 0，而规格 3.5 要除以它。
    let black = layout.black.iter().copied().fold(0.0, f64::max);
    let step = 1.0 / (layout.white[0] - black).max(1.0);
    Some(RawNoise {
        a,
        b: b.max(step * step / 12.0),
        camera_white,
        cfa: kind,
    })
}

/// 每块的 [均值, 方差]。方差由块内每 2×2 个样点的对角差得来：均匀和线性渐变都抵消。
fn block_statistics(cfa: &Planes, period: usize) -> Vec<[f32; 2]> {
    debug_assert_eq!(cfa.planes, 1);
    let span = BLOCK * period;
    (0..cfa.height / span)
        .into_par_iter()
        .flat_map_iter(|block_y| {
            (0..cfa.width / span).flat_map(move |block_x| {
                (0..period * period).filter_map(move |phase| {
                    let left = block_x * span + phase % period;
                    let top = block_y * span + phase / period;
                    block(cfa, left, top, period)
                })
            })
        })
        .collect()
}

/// 一行里的 4 对样点一起算，编译器才能用上 SIMD：浏览器里快一倍多。
fn block(cfa: &Planes, left: usize, top: usize, period: usize) -> Option<[f32; 2]> {
    let mut sum = [0.0f32; BLOCK / 2];
    let mut squares = [0.0f32; BLOCK / 2];
    let mut bright = false;
    for j in (0..BLOCK).step_by(2) {
        let samples = |row: usize, first: usize| -> [f32; BLOCK / 2] {
            let row = &cfa.row(top + row * period)[left + first * period..];
            std::array::from_fn(|i| row[2 * i * period])
        };
        let [p, q, r, s] = [
            samples(j, 0),
            samples(j, 1),
            samples(j + 1, 0),
            samples(j + 1, 1),
        ];
        for i in 0..BLOCK / 2 {
            sum[i] += p[i] + q[i] + r[i] + s[i];
            let difference = (p[i] - q[i] - r[i] + s[i]) * 0.5;
            squares[i] += difference * difference;
            bright |= p[i] >= MAX_SAMPLE;
            bright |= q[i] >= MAX_SAMPLE;
            bright |= r[i] >= MAX_SAMPLE;
            bright |= s[i] >= MAX_SAMPLE;
        }
    }
    let mean = sum.iter().sum::<f32>() / (BLOCK * BLOCK) as f32;
    let variance = squares.iter().sum::<f32>() / (BLOCK * BLOCK / 4) as f32;
    (!bright && mean > 0.0).then_some([mean, variance])
}

/// 按亮度分档，每档一个 [平均亮度, 平坦处的方差]。
fn bin_variances(blocks: Vec<[f32; 2]>) -> Vec<[f64; 2]> {
    let brightest = blocks.iter().map(|b| b[0]).fold(0.0, f32::max);
    let edges: [f64; BINS] =
        std::array::from_fn(|j| f64::from(brightest) * ((j + 1) as f64 / BINS as f64).powi(2));
    let mut bins: [Vec<[f32; 2]>; BINS] = std::array::from_fn(|_| Vec::new());
    for block in blocks {
        let bin = edges.partition_point(|&edge| edge < f64::from(block[0]));
        bins[bin.min(BINS - 1)].push(block);
    }
    let mut points = Vec::new();
    let mut pending: Vec<[f32; 2]> = Vec::new();
    for bin in &mut bins {
        pending.append(bin);
        if pending.len() < MIN_BLOCKS {
            continue;
        }
        let mean = pending.iter().map(|b| f64::from(b[0])).sum::<f64>() / pending.len() as f64;
        let rank = pending.len() / QUANTILE;
        let (_, block, _) = pending.select_nth_unstable_by(rank, |x, y| x[1].total_cmp(&y[1]));
        let variance = f64::from(block[1]) / QUANTILE_RATIO;
        // 裁成 0 的黑、裁平的亮处没有噪声可量
        if variance > 0.0 {
            points.push([mean, variance]);
        }
        pending.clear();
    }
    points
}

/// 压在所有点下方、a 和 b 都不小于 0、总高度最大的直线 [a, b]：纹理只会让方差变大。
fn fit_line(points: &[[f64; 2]]) -> Option<[f64; 2]> {
    let through_one = points.iter().flat_map(|&[x, v]| [[v / x, 0.0], [0.0, v]]);
    let through_two = points.iter().enumerate().flat_map(|(i, &[x0, v0])| {
        points[i + 1..].iter().map(move |&[x1, v1]| {
            let a = (v1 - v0) / (x1 - x0);
            [a, v0 - a * x0]
        })
    });
    let height = |&[a, b]: &[f64; 2]| -> f64 { points.iter().map(|&[x, v]| (a * x + b) / v).sum() };
    through_one
        .chain(through_two)
        .filter(|&[a, b]| {
            a >= 0.0 && b >= 0.0 && points.iter().all(|&[x, v]| a * x + b <= v * FIT_TOLERANCE)
        })
        .max_by(|p, q| height(p).total_cmp(&height(q)))
}

#[cfg(test)]
mod tests;
