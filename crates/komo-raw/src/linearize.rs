//! DNG 规范 1.7.1 第 5 章：原始值 → 线性参考值（第 99 页）。
//!
//! 线性化（LinearizationTable）→ 减黑电平（BlackLevel + BlackLevelDeltaH + BlackLevelDeltaV）→
//! 除以（WhiteLevel − 这个采样平面算出的最大黑电平）→ 大于 1 的裁到 1。小于 0 的规范建议在
//! 前几级保留，这里照做（去马赛克在含负数的数据上做，平均起来不偏亮），最后交给引擎时才裁成 0
//! （胶片模型规格第 3.1 节）。只处理有效区（ActiveArea），输出就是有效区。

use rayon::prelude::*;

use crate::RawError;
use crate::planes::Planes;
use crate::tags::Layout;

/// 第 5 章。`raw` 是第 1 阶段的整幅原始图（OpcodeList1 已经做过），值是原始整数。
pub(crate) fn linearize(raw: &Planes, layout: &Layout) -> Result<Planes, RawError> {
    let [top, left, bottom, right] = layout.active;
    let (width, height) = (right - left, bottom - top);
    let samples = layout.samples;
    let [repeat_rows, repeat_cols] = layout.black_repeat;
    let zeros_h = vec![0.0; width];
    let zeros_v = vec![0.0; height];
    let delta_h = layout.black_delta_h.as_deref().unwrap_or(&zeros_h);
    let delta_v = layout.black_delta_v.as_deref().unwrap_or(&zeros_v);

    // 每个采样平面算出的最大黑电平（第 5 章“Rescaling”）：图案里每一格的黑电平，加上落在这一格
    // 的行、列里最大的 ΔV、ΔH。
    let max_over = |deltas: &[f64], repeat: usize, phase: usize| {
        deltas
            .iter()
            .skip(phase)
            .step_by(repeat)
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let mut max_black = vec![f64::NEG_INFINITY; samples];
    for pattern_row in 0..repeat_rows.min(height) {
        let row_delta = max_over(delta_v, repeat_rows, pattern_row);
        for pattern_col in 0..repeat_cols.min(width) {
            let col_delta = max_over(delta_h, repeat_cols, pattern_col);
            for (sample, max) in max_black.iter_mut().enumerate() {
                let level =
                    layout.black[(pattern_row * repeat_cols + pattern_col) * samples + sample];
                *max = max.max(level + row_delta + col_delta);
            }
        }
    }
    let mut scale = vec![0.0f64; samples];
    for sample in 0..samples {
        let range = layout.white[sample] - max_black[sample];
        if !(range.is_finite() && range > 0.0) {
            return Err(RawError::Malformed(format!(
                "白电平 {} 不高于黑电平 {}",
                layout.white[sample], max_black[sample]
            )));
        }
        scale[sample] = 1.0 / range;
    }

    let table = layout.linearization.as_deref();
    let linear = |value: f32| -> f64 {
        match table {
            // 原始值超出表的长度时取最后一项（第 5 章“Linearization”）。
            Some(table) => f64::from(table[(value as usize).min(table.len() - 1)]),
            None => f64::from(value),
        }
    };

    let mut output = Planes::new(width, height, samples);
    output
        .data
        .par_chunks_mut(width * samples)
        .enumerate()
        .for_each(|(y, row)| {
            let source = raw.row(top + y);
            let pattern_row = y % repeat_rows;
            for x in 0..width {
                let pattern_col = x % repeat_cols;
                for sample in 0..samples {
                    let black = layout.black
                        [(pattern_row * repeat_cols + pattern_col) * samples + sample]
                        + delta_h[x]
                        + delta_v[y];
                    let value = linear(source[(left + x) * samples + sample]);
                    row[x * samples + sample] = (((value - black) * scale[sample]).min(1.0)) as f32;
                }
            }
        });
    Ok(output)
}
