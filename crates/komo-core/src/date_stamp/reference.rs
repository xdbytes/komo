//! 胶片日期印记的 CPU `f64` 参考实现（`docs/specs/date-stamp.md` v1，D-05）。
//!
//! 数学公式、段几何、颜色常量与合成方程与 `date_stamp.wgsl` 逐项对应。

use crate::display_encode::reference::lowbias32;

use super::{DateStampPlan, SEVEN_SEG_MASKS, StampGlyphKind};

/// 复古石英斜切系数（约 4.9° 向右倾）。
pub const SHEAR_X: f64 = 0.085;
/// 七段笔画归一化半宽。
pub const SEG_HALF_WIDTH: f64 = 0.041;
/// 光晕外边界 $C^1$ 截断距离（相对字高）。
pub const HALO_CUTOFF: f64 = 0.56;
pub const HALO_CUTOFF_INNER: f64 = 0.30;
/// 内晕 / 外晕高斯标准差（相对字高）。
pub const INNER_SIGMA: f64 = 0.088;
pub const OUTER_SIGMA: f64 = 0.225;

/// 经典胶片石英日期三层线性 Rec.2020 光学色值（由 sRGB 精确 EOTF + sRGB→Rec.2020 矩阵换算）。
pub fn core_color_rec2020() -> [f64; 3] {
    srgb_to_rec2020_linear([255.0, 163.0, 61.0].map(|v| v / 255.0))
}

pub fn inner_color_rec2020() -> [f64; 3] {
    srgb_to_rec2020_linear([255.0, 104.0, 21.0].map(|v| v / 255.0))
}

pub fn outer_color_rec2020() -> [f64; 3] {
    srgb_to_rec2020_linear([235.0, 53.0, 8.0].map(|v| v / 255.0))
}

fn srgb_ch_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn srgb_to_rec2020_linear(c: [f64; 3]) -> [f64; 3] {
    let r = srgb_ch_to_linear(c[0]);
    let g = srgb_ch_to_linear(c[1]);
    let b = srgb_ch_to_linear(c[2]);
    [
        0.6274039 * r + 0.3292830 * g + 0.0433131 * b,
        0.0690973 * r + 0.9195404 * g + 0.0113623 * b,
        0.0163914 * r + 0.0880133 * g + 0.8955953 * b,
    ]
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-12 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sd_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64, r: f64) -> f64 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 1e-12 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

fn sd_circle(px: f64, py: f64, cx: f64, cy: f64, r: f64) -> f64 {
    let dx = px - cx;
    let dy = py - cy;
    (dx * dx + dy * dy).sqrt() - r
}

/// 单个字符在局部归一化坐标 `(lx, ly)`（`ly ∈ [0, 1]`）下的有向距离 `d`（相对字高）。
pub fn glyph_sdf(kind: StampGlyphKind, lx: f64, ly: f64) -> f64 {
    // 施加向右复古石英斜切
    let sx = lx + (ly - 0.5) * SHEAR_X;
    let sy = ly;

    match kind {
        StampGlyphKind::Apostrophe => sd_segment(sx, sy, 0.145, 0.080, 0.115, 0.255, 0.038),
        StampGlyphKind::Colon => {
            let d1 = sd_circle(sx, sy, 0.130, 0.325, 0.045);
            let d2 = sd_circle(sx, sy, 0.130, 0.675, 0.045);
            d1.min(d2)
        }
        _ => {
            let mask = SEVEN_SEG_MASKS[kind as usize];
            let xl = 0.085;
            let xr = 0.455;
            let yt = 0.085;
            let ym = 0.500;
            let yb = 0.915;
            let gx = 0.062;
            let gy = 0.060;
            let r = SEG_HALF_WIDTH;

            let mut d = 1e6f64;
            // a: 顶横
            if (mask & (1 << 0)) != 0 {
                d = d.min(sd_segment(sx, sy, xl + gx, yt, xr - gx, yt, r));
            }
            // b: 右上竖
            if (mask & (1 << 1)) != 0 {
                d = d.min(sd_segment(sx, sy, xr, yt + gy, xr, ym - gy, r));
            }
            // c: 右下竖
            if (mask & (1 << 2)) != 0 {
                d = d.min(sd_segment(sx, sy, xr, ym + gy, xr, yb - gy, r));
            }
            // d: 底横
            if (mask & (1 << 3)) != 0 {
                d = d.min(sd_segment(sx, sy, xl + gx, yb, xr - gx, yb, r));
            }
            // e: 左下竖
            if (mask & (1 << 4)) != 0 {
                d = d.min(sd_segment(sx, sy, xl, ym + gy, xl, yb - gy, r));
            }
            // f: 左上竖
            if (mask & (1 << 5)) != 0 {
                d = d.min(sd_segment(sx, sy, xl, yt + gy, xl, ym - gy, r));
            }
            // g: 中横
            if (mask & (1 << 6)) != 0 {
                d = d.min(sd_segment(sx, sy, xl + gx, ym, xr - gx, ym, r));
            }
            d
        }
    }
}

/// 确定性整图坐标微细乳剂有机起伏哈希（与 WGSL `hash2d01` 逐位一致）。
pub fn hash2d01(x: u32, y: u32) -> f64 {
    let h = lowbias32(
        x.wrapping_mul(374_761_393)
            ^ y.wrapping_mul(668_265_263)
            ^ 0x5A3C_9E17u32.wrapping_mul(2_246_822_519),
    );
    f64::from(h & 0x00ff_ffff) / 16_777_216.0
}

/// 评估单个全局有效照片像素 `(gx, gy)` 处的日期印记合成结果（输入与输出均为线性 Rec.2020 RGB）。
pub fn eval_pixel(plan: &DateStampPlan, gx: u32, gy: u32, bg: [f64; 3]) -> [f64; 3] {
    let [bx, by, bw, bh] = plan.bbox;
    if gx < bx || gy < by || gx >= bx + bw || gy >= by + bh {
        return bg;
    }

    let inv_h = 1.0 / plan.digit_height.max(1.0);
    let px = (f64::from(gx) + 0.5 - plan.text_origin[0]) * inv_h;
    let py = (f64::from(gy) + 0.5 - plan.text_origin[1]) * inv_h;

    if py < -HALO_CUTOFF || py > 1.0 + HALO_CUTOFF {
        return bg;
    }

    let mut min_d = HALO_CUTOFF + 0.1;
    for g in &plan.glyphs {
        let lx = px - g.x_norm;
        if lx < -HALO_CUTOFF - 0.1 || lx > g.width_norm + HALO_CUTOFF + 0.1 {
            continue;
        }
        let d = glyph_sdf(g.kind, lx, py);
        if d < min_d {
            min_d = d;
        }
    }

    if min_d >= HALO_CUTOFF {
        return bg;
    }

    // 极小图平滑淡出（保护极微小尺寸避免噪点）
    let small_fade = smoothstep(2.5, 6.0, plan.digit_height);
    if small_fade <= 0.0 {
        return bg;
    }

    let w_cut = smoothstep(HALO_CUTOFF, HALO_CUTOFF_INNER, min_d);
    let aa = (0.72 * inv_h).max(0.036);
    let core = smoothstep(aa, -aa * 0.85, min_d) * small_fade;
    let dp = min_d.max(0.0);
    let inner = (-(dp * dp) / (2.0 * INNER_SIGMA * INNER_SIGMA)).exp() * w_cut * small_fade;
    let outer = (-(dp * dp) / (2.0 * OUTER_SIGMA * OUTER_SIGMA)).exp() * w_cut * small_fade;

    let grain_mod = 1.0 + 0.05 * (hash2d01(gx, gy) - 0.5);

    let c_core = core_color_rec2020();
    let c_inner = inner_color_rec2020();
    let c_outer = outer_color_rec2020();

    let b = [bg[0].max(0.0), bg[1].max(0.0), bg[2].max(0.0)];
    let luma = 0.2627 * b[0] + 0.6780 * b[1] + 0.0593 * b[2];
    let smooth_bright = luma / (luma + 0.18);

    let absorb = [0.20, 0.80, 0.96];
    let mask_abs = (0.82 * core + 0.22 * inner) * smooth_bright;

    let mut out = [0.0; 3];
    for ch in 0..3 {
        let atten = (1.0 - mask_abs * absorb[ch]).clamp(0.0, 1.0);
        let base = b[ch] * atten;
        let emit = grain_mod
            * (1.02 * core * c_core[ch] + 0.38 * inner * c_inner[ch] + 0.12 * outer * c_outer[ch]);
        out[ch] = base + emit / (1.0 + 0.60 * base);
    }
    out
}

/// 对整张有效照片线性 Rec.2020 RGBA 缓冲原地/拷贝合成日期印记（CPU 参考）。
pub fn composite_image(
    plan: &DateStampPlan,
    src_rgba: &[[f64; 4]],
    dst_origin: [u32; 2],
    dst_size: [u32; 2],
    src_origin: [u32; 2],
    src_width: u32,
) -> Vec<[f64; 4]> {
    let w = dst_size[0] as usize;
    let h = dst_size[1] as usize;
    let mut out = vec![[0.0; 4]; w * h];
    for ly in 0..dst_size[1] {
        let gy = dst_origin[1] + ly;
        let sy = (gy - src_origin[1]) as usize;
        for lx in 0..dst_size[0] {
            let gx = dst_origin[0] + lx;
            let sx = (gx - src_origin[0]) as usize;
            let px = src_rgba[sy * src_width as usize + sx];
            let rgb = eval_pixel(plan, gx, gy, [px[0], px[1], px[2]]);
            out[ly as usize * w + lx as usize] = [rgb[0], rgb[1], rgb[2], px[3]];
        }
    }
    out
}

/// 印放暗角，像素坐标以构图后整幅有效照片为准（docs/specs/vignette.md）。
pub fn vignette_pixel(
    level: crate::edit::Vignette,
    size: crate::pipeline::Size,
    x: u32,
    y: u32,
    rgb: [f64; 3],
) -> [f64; 3] {
    if level == crate::edit::Vignette::Off {
        return rgb;
    }
    let (w, h) = (f64::from(size.width), f64::from(size.height));
    let dx = 2.0 * f64::from(x) + 1.0 - w;
    let dy = 2.0 * f64::from(y) + 1.0 - h;
    let r2 = (dx * dx + dy * dy) / (w * w + h * h);
    let luma = 0.2627 * rgb[0] + 0.6780 * rgb[1] + 0.0593 * rgb[2];
    let hi_protect = 1.0 - 0.85 * smoothstep(0.23, 0.85, luma);
    // 强档按曝光档数过渡，避免角点处衰减增长快于输入亮度。
    let lo_protect = if level == crate::edit::Vignette::Strong {
        smoothstep(0.002_f64.log2(), 0.045_f64.log2(), luma.max(0.002).log2())
    } else {
        smoothstep(0.002, 0.045, luma)
    };
    let gain = (-level.corner_ev() * r2 * hi_protect * lo_protect).exp2();
    rgb.map(|channel| channel * gain)
}
