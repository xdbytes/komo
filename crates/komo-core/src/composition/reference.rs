//! 无损构图像素重采样的 f64 参考实现（规格 `docs/specs/composition.md` 第 3 节，D-05）。
//!
//! 与 `composition.wgsl` 逐级对应：
//! - [`lanczos3_weight`]：半径 3 的 Lanczos 核；
//! - [`sample_lanczos3`]：线性 Rec.2020 归一化可分离 6×6 重采样（clamp-to-edge）；
//! - [`compose_image`]：支持精确整数直通、Lanczos-3 与裁剪预览外扩填充三种模式。

use std::f64::consts::PI;

use crate::pipeline::Size;

use super::CompositionLayout;

/// 规格第 3 节：半径 3 的 Lanczos 核 `L_3(t)`。
#[inline]
pub fn lanczos3_weight(t: f64) -> f64 {
    let a = t.abs();
    if a < 1e-6 {
        return 1.0;
    }
    if a >= 3.0 {
        return 0.0;
    }
    let px = PI * a;
    let px3 = px / 3.0;
    (px.sin() / px) * (px3.sin() / px3)
}

/// 在尺寸为 `src_size` 的线性 Rec.2020 图像 `src` 上，于连续像素坐标 `pos = [vx, vy]`
/// （像素 `(i, j)` 中心为 `(i + 0.5, j + 0.5)`）执行归一化可分离 6×6 Lanczos-3 采样。
pub fn sample_lanczos3(src: &[[f64; 3]], src_size: Size, pos: [f64; 2]) -> [f64; 3] {
    let sw = src_size.width as i64;
    let sh = src_size.height as i64;
    let u = pos[0] - 0.5;
    let v = pos[1] - 0.5;
    let i0 = u.floor() as i64;
    let j0 = v.floor() as i64;

    let mut wx = [0.0; 6];
    let mut wy = [0.0; 6];
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    for k in 0..6 {
        let offset = (k as i64 - 2) as f64;
        let vx = lanczos3_weight(u - (i0 as f64 + offset));
        let vy = lanczos3_weight(v - (j0 as f64 + offset));
        wx[k] = vx;
        wy[k] = vy;
        sum_x += vx;
        sum_y += vy;
    }
    for k in 0..6 {
        wx[k] /= sum_x;
        wy[k] /= sum_y;
    }

    let stride = src_size.width as usize;
    let mut acc = [0.0; 3];
    for (ky, &w_y) in wy.iter().enumerate() {
        let sy = (j0 + ky as i64 - 2).clamp(0, sh - 1) as usize;
        let row = sy * stride;
        let mut row_acc = [0.0; 3];
        for (kx, &w_x) in wx.iter().enumerate() {
            let sx = (i0 + kx as i64 - 2).clamp(0, sw - 1) as usize;
            let px = src[row + sx];
            for ch in 0..3 {
                row_acc[ch] += w_x * px[ch];
            }
        }
        for ch in 0..3 {
            acc[ch] += w_y * row_acc[ch];
        }
    }
    acc
}

/// 裁剪预览模式外缘 1 px 抗锯齿覆盖度（`pos` 在 `[0, src_w] × [0, src_h]` 内为 1，外部平滑归 0）。
#[inline]
pub fn stage_edge_alpha(pos: [f64; 2], src_size: Size) -> f64 {
    let w = f64::from(src_size.width);
    let h = f64::from(src_size.height);
    let dist = pos[0].min(w - pos[0]).min(pos[1]).min(h - pos[1]);
    (dist + 0.5).clamp(0.0, 1.0)
}

/// 整幅构图参考实现（f64）：把线性 Rec.2020 原片 `src`（尺寸 `source`）按 `layout` 输出为 `out_size`。
pub fn compose_image(
    src: &[[f64; 3]],
    source: Size,
    layout: CompositionLayout,
    out_size: Size,
) -> Vec<[f64; 3]> {
    let plan = layout.sample_plan(source, source, out_size, [0, 0], out_size);
    let (ow, oh) = (out_size.width as usize, out_size.height as usize);
    let stride = source.width as usize;
    let mut out = Vec::with_capacity(ow * oh);

    if plan.exact_grid {
        let ox = (plan.v_origin_00[0] - 0.5).round() as i64;
        let oy = (plan.v_origin_00[1] - 0.5).round() as i64;
        let step_xx = plan.v_dx[0].round() as i64;
        let step_xy = plan.v_dx[1].round() as i64;
        let step_yx = plan.v_dy[0].round() as i64;
        let step_yy = plan.v_dy[1].round() as i64;
        let max_x = source.width as i64 - 1;
        let max_y = source.height as i64 - 1;
        for y in 0..oh as i64 {
            for x in 0..ow as i64 {
                let sx = (ox + x * step_xx + y * step_yx).clamp(0, max_x) as usize;
                let sy = (oy + x * step_xy + y * step_yy).clamp(0, max_y) as usize;
                out.push(src[sy * stride + sx]);
            }
        }
        return out;
    }

    for y in 0..oh {
        for x in 0..ow {
            let pos = [
                plan.v_origin_00[0] + plan.v_dx[0] * x as f64 + plan.v_dy[0] * y as f64,
                plan.v_origin_00[1] + plan.v_dx[1] * x as f64 + plan.v_dy[1] * y as f64,
            ];
            out.push(sample_lanczos3(src, source, pos));
        }
    }
    out
}

/// 裁剪舞台旋转全图预览参考实现（f64，用于校验 GPU `StagePreview` 路径）。
pub fn compose_stage_preview(
    src: &[[f64; 3]],
    src_size: Size,
    out_size: Size,
    origin_00: [f64; 2],
    dx: [f64; 2],
    dy: [f64; 2],
    backdrop: [f64; 3],
) -> Vec<[f64; 3]> {
    let (ow, oh) = (out_size.width as usize, out_size.height as usize);
    let mut out = Vec::with_capacity(ow * oh);
    for y in 0..oh {
        for x in 0..ow {
            let pos = [
                origin_00[0] + dx[0] * x as f64 + dy[0] * y as f64,
                origin_00[1] + dx[1] * x as f64 + dy[1] * y as f64,
            ];
            let alpha = stage_edge_alpha(pos, src_size);
            if alpha <= 0.0 {
                out.push(backdrop);
            } else {
                let sample = sample_lanczos3(src, src_size, pos);
                if alpha >= 1.0 {
                    out.push(sample);
                } else {
                    out.push(std::array::from_fn(|ch| {
                        backdrop[ch] + alpha * (sample[ch] - backdrop[ch])
                    }));
                }
            }
        }
    }
    out
}
