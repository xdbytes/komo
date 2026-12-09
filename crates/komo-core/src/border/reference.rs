//! 胶片边框的 f64 CPU 参考实现（`docs/specs/border.md`，规格的可执行版本）。
//!
//! 全部运算在工作空间线性 Rec.2020 域进行；公式、哈希常量、SDF 图集采样与 `border.wgsl`
//! 逐项对应，用于 QA-01 / QA-02 GPU 逐像素对比与金样图生成。

use crate::display_encode::reference::lowbias32;
use crate::edit::PaperBorderTone;
use crate::pipeline::Size;

use super::glyphs::{
    ATLAS_PAD, ATLAS_SPAN_X, ATLAS_SPAN_Y, GLYPH_SPACE, SDF_SPREAD, atlas_bytes, sample_glyph_sdf,
};
use super::markings::{BorderRenderPlan, BorderVariant, srgb_to_rec2020_linear};

/// 工具：`smoothstep(edge0, edge1, x)`（支持 `edge0 > edge1`）。
#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-12 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn hash01(i: u32, seed: u32) -> f64 {
    let h = lowbias32(i.wrapping_mul(374_761_393) ^ seed.wrapping_mul(668_265_263));
    f64::from(h & 0x00ff_ffff) / 16_777_216.0
}

#[inline]
fn hash2d01(x: u32, y: u32, seed: u32) -> f64 {
    let h = lowbias32(
        x.wrapping_mul(374_761_393)
            ^ y.wrapping_mul(668_265_263)
            ^ seed.wrapping_mul(2_246_822_519),
    );
    f64::from(h & 0x00ff_ffff) / 16_777_216.0
}

fn noise1d(t: f64, seed: u32) -> f64 {
    let f = t.floor();
    let i0 = (f as i64) as u32;
    let frac = t - f;
    let u = frac * frac * (3.0 - 2.0 * frac);
    let a = hash01(i0, seed);
    let b = hash01(i0.wrapping_add(1), seed);
    a + (b - a) * u
}

/// 三频确定性手锉毛边扰动，返回值大约在 `[-0.5, 0.5]`。
fn fbm1d(t: f64, seed: u32) -> f64 {
    (noise1d(t, seed) - 0.5) * 0.58
        + (noise1d(t * 2.7, seed.wrapping_add(17)) - 0.5) * 0.28
        + (noise1d(t * 7.3, seed.wrapping_add(53)) - 0.5) * 0.14
}

/// 2D 圆角矩形有符号距离（中心在原点，半宽 `bx`，半高 `by`，圆角 `r`）。
fn sd_round_box(px: f64, py: f64, bx: f64, by: f64, r: f64) -> f64 {
    let r = r.min(bx).min(by).max(0.0);
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    let out = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

/// 计算带三频手锉毛边与可选 120 双 V 缺口的片门 SDF（`< 0` 在画幅内，`> 0` 在画幅外）。
#[allow(clippy::too_many_arguments)]
fn filed_gate_sdf(
    gx: f64,
    gy: f64,
    rx: f64,
    ry: f64,
    rw: f64,
    rh: f64,
    corner_r: f64,
    amp: f64,
    seed: u32,
    notches: bool,
    portrait: bool,
) -> f64 {
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let lx = gx - cx;
    let ly = gy - cy;
    let mut d = sd_round_box(lx, ly, rw * 0.5, rh * 0.5, corner_r);

    if amp > 0.0 || notches {
        // 判断离哪一条边最近（保持四边独立种子与四角自然收拢）
        let dx_edge = (rw * 0.5 - lx.abs()).abs();
        let dy_edge = (rh * 0.5 - ly.abs()).abs();
        let (t, edge_id) = if dy_edge < dx_edge {
            let t = ((gx - rx) / rw.max(1.0)).clamp(0.0, 1.0);
            let id = if ly < 0.0 { 1u32 } else { 3u32 };
            (t, id)
        } else {
            let t = ((gy - ry) / rh.max(1.0)).clamp(0.0, 1.0);
            let id = if lx < 0.0 { 4u32 } else { 2u32 };
            (t, id)
        };
        let corner_mask = (std::f64::consts::PI * t).sin().max(0.0).powf(0.35);
        let rough =
            fbm1d(t * 14.0, seed.wrapping_add(edge_id.wrapping_mul(97))) * amp * corner_mask;
        d += rough;

        // 120 中画幅经典双 V 缺口：横图在左边（edge 4），竖图在顶边（edge 1）
        if notches {
            let on_notch_edge = (!portrait && edge_id == 4) || (portrait && edge_id == 1);
            if on_notch_edge {
                let d1 = (t - 0.145).abs();
                let d2 = (t - 0.172).abs();
                let nw = 0.0085;
                let notch_depth = amp * 2.1;
                if d1 < nw {
                    d -= (1.0 - d1 / nw) * notch_depth;
                }
                if d2 < nw {
                    d -= (1.0 - d2 / nw) * notch_depth;
                }
            }
        }
    }
    d
}

/// 评估一个圆角矩形齿孔的颜色混合（返回 `(hit_alpha, hole_rgb)`）。
fn eval_sprocket(px: f64, py: f64, hx: f64, hy: f64, hw: f64, hh: f64, hr: f64) -> (f64, [f64; 3]) {
    let lx = px - (hx + hw * 0.5);
    let ly = py - (hy + hh * 0.5);
    let d = sd_round_box(lx, ly, hw * 0.5, hh * 0.5, hr);
    let aa = 1.0;
    if d > aa * 2.0 {
        return (0.0, [0.0; 3]);
    }
    let alpha = smoothstep(aa, -aa, d);
    // 灯箱暖白底光微梯度
    let ty = ((py - hy) / hh.max(1.0)).clamp(0.0, 1.0);
    let top_c = srgb_to_rec2020_linear([0.855, 0.847, 0.820]);
    let mid_c = srgb_to_rec2020_linear([0.928, 0.924, 0.900]);
    let bot_c = srgb_to_rec2020_linear([0.812, 0.804, 0.776]);
    let mut rgb = if ty < 0.5 {
        mix3(top_c, mid_c, ty * 2.0)
    } else {
        mix3(mid_c, bot_c, (ty - 0.5) * 2.0)
    };
    // 0.13mm 片基厚度内壁柔影（顶部略暗、孔边缘微压影）
    let wall = smoothstep(-hh * 0.08, 0.0, d);
    let top_shadow = smoothstep(hh * 0.14, 0.0, py - hy);
    let shade = 1.0 - 0.32 * wall - 0.14 * top_shadow;
    rgb = [rgb[0] * shade, rgb[1] * shade, rgb[2] * shade];
    (alpha, rgb)
}

/// 叠加全部光学边码文字、DX 条形码与 120 定位圆点。
fn apply_markings(
    plan: &BorderRenderPlan,
    atlas: &[u8],
    gx: f64,
    gy: f64,
    mut rgb: [f64; 3],
) -> [f64; 3] {
    // 1. 文本段
    for run in &plan.text_runs[..plan.text_run_count] {
        let total_w = (run.len.saturating_sub(1) as f64) * run.step + run.char_w;
        let char_h = run.char_w * 1.5;
        let dx = gx - run.center_x;
        let dy = gy - run.center_y;
        // 旋转到文本局部坐标系（沿 dir 为 u 轴，顺时针 90° 为 v 轴）
        let lx = dx * run.dir_x + dy * run.dir_y;
        let ly = -dx * run.dir_y + dy * run.dir_x;
        let margin = run.char_w * 0.90;
        if lx.abs() > total_w * 0.5 + margin || ly.abs() > char_h * 0.5 + margin {
            continue;
        }
        let x_from_start = lx + total_w * 0.5;
        let idx_f = (x_from_start / run.step).floor();
        let idx_i = idx_f as i32;
        // 检查当前与相邻 1 个含出血的字符盒（整词连续欧氏距离场，无字框截断）
        let mut best_d = SDF_SPREAD;
        for cand in (idx_i - 1)..=(idx_i + 1) {
            if cand < 0 || cand >= run.len as i32 {
                continue;
            }
            let glyph = plan.glyph_chars[run.start as usize + cand as usize];
            if glyph == GLYPH_SPACE {
                continue;
            }
            let cell_origin = f64::from(cand) * run.step;
            let lx_norm = (x_from_start - cell_origin) / run.char_w;
            let ly_norm = (ly + char_h * 0.5) / run.char_w;
            let u = (lx_norm + ATLAS_PAD) / ATLAS_SPAN_X;
            let v = (ly_norm + ATLAS_PAD) / ATLAS_SPAN_Y;
            if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                best_d = best_d.min(sample_glyph_sdf(atlas, glyph, u, v));
            }
        }
        if best_d < SDF_SPREAD {
            // 像素相关柔化宽度：既抗锯齿又带真实银盐曝光的轻微光学柔边
            let px_soft = (1.45 / run.char_w.max(1.0)).max(0.036);
            if run.halo_alpha > 0.0 {
                let d_pos = best_d.max(0.0);
                // 在 d = 0.52 处平滑归零（早于 SDF_SPREAD = 0.55），杜绝任何矩形外框
                let window = smoothstep(0.52, 0.28, d_pos);
                let g_near = (-(d_pos * d_pos) / (0.09 * 0.09)).exp();
                let g_far = (-(d_pos * d_pos) / (0.23 * 0.23)).exp();
                let halo = (g_near * 0.14 + g_far * 0.022) * window * run.halo_alpha;
                rgb = [
                    rgb[0] + run.halo_rgb[0] * halo,
                    rgb[1] + run.halo_rgb[1] * halo,
                    rgb[2] + run.halo_rgb[2] * halo,
                ];
            }
            let core = smoothstep(px_soft, -px_soft, best_d) * run.core_alpha;
            if core > 0.0 {
                rgb = mix3(rgb, run.core_rgb, core);
            }
        }
    }

    // 2. 135 DX 二进制条形码
    for bar in &plan.dx_bars[..plan.dx_bar_count] {
        let dx = gx - bar.center_x;
        let dy = gy - bar.center_y;
        let lx = dx * bar.dir_x + dy * bar.dir_y;
        let ly = -dx * bar.dir_y + dy * bar.dir_x;
        let margin = bar.thickness * 0.85;
        if lx.abs() > bar.length * 0.5 + margin || ly.abs() > bar.thickness * 0.5 + margin {
            continue;
        }
        let col_w = bar.length / f64::from(bar.cols.max(1));
        let x_from_start = lx + bar.length * 0.5;
        let col_i = (x_from_start / col_w).floor() as i32;
        let mut best_d = 1e6_f64;
        for c in (col_i - 1)..=(col_i + 1) {
            if c < 0 || c >= bar.cols as i32 {
                continue;
            }
            if ((bar.bits >> (c as u32)) & 1) == 0 {
                continue;
            }
            let cx = (f64::from(c) + 0.5) * col_w;
            let d = sd_round_box(
                x_from_start - cx,
                ly,
                col_w * 0.37,
                bar.thickness * 0.44,
                0.5,
            );
            best_d = best_d.min(d);
        }
        if best_d < bar.thickness * 0.85 {
            if plan.mark_halo_alpha > 0.0 {
                let d_norm = best_d.max(0.0) / bar.thickness.max(1.0);
                let window = smoothstep(0.65, 0.30, d_norm);
                let g_near = (-(d_norm * d_norm) / (0.11 * 0.11)).exp();
                let g_far = (-(d_norm * d_norm) / (0.28 * 0.28)).exp();
                let halo = (g_near * 0.12 + g_far * 0.018) * window * plan.mark_halo_alpha;
                rgb = [
                    rgb[0] + plan.mark_halo_rgb[0] * halo,
                    rgb[1] + plan.mark_halo_rgb[1] * halo,
                    rgb[2] + plan.mark_halo_rgb[2] * halo,
                ];
            }
            let core = smoothstep(1.1, -1.1, best_d) * plan.mark_core_alpha * 0.90;
            if core > 0.0 {
                rgb = mix3(rgb, plan.mark_core_rgb, core);
            }
        }
    }

    // 3. 120 定位圆点列（5 个圆点）
    if plan.dots_enabled {
        let dx = gx - plan.dots_center_x;
        let dy = gy - plan.dots_center_y;
        let lx = dx * plan.dots_dir_x + dy * plan.dots_dir_y;
        let ly = -dx * plan.dots_dir_y + dy * plan.dots_dir_x;
        let half_span = 2.0 * plan.dots_spacing + plan.dots_radius * 5.0;
        if lx.abs() <= half_span && ly.abs() <= plan.dots_radius * 5.0 {
            let mut best_d = 1e6_f64;
            for i in -2..=2 {
                let cx = f64::from(i) * plan.dots_spacing;
                let d = (lx - cx).hypot(ly) - plan.dots_radius;
                best_d = best_d.min(d);
            }
            if plan.mark_halo_alpha > 0.0 {
                let d_norm = best_d.max(0.0) / plan.dots_radius.max(1.0);
                let window = smoothstep(3.8, 1.8, d_norm);
                let g_near = (-(d_norm * d_norm) / (0.65 * 0.65)).exp();
                let g_far = (-(d_norm * d_norm) / (1.65 * 1.65)).exp();
                let halo = (g_near * 0.12 + g_far * 0.020) * window * plan.mark_halo_alpha;
                rgb = [
                    rgb[0] + plan.mark_halo_rgb[0] * halo,
                    rgb[1] + plan.mark_halo_rgb[1] * halo,
                    rgb[2] + plan.mark_halo_rgb[2] * halo,
                ];
            }
            let core = smoothstep(1.0, -1.0, best_d) * plan.mark_core_alpha;
            if core > 0.0 {
                rgb = mix3(rgb, plan.mark_core_rgb, core);
            }
        }
    }

    rgb
}

/// 评估整幅画布上坐标 `(gx, gy)` 的边框输出像素（线性 Rec.2020）。
/// `photo_sample` 仅在像素落在照片有效区或片门过渡带内时提供照片像素。
pub fn render_pixel(
    plan: &BorderRenderPlan,
    atlas: &[u8],
    gx: u32,
    gy: u32,
    photo_rgb: [f64; 3],
) -> [f64; 3] {
    if plan.variant == BorderVariant::None {
        return photo_rgb;
    }

    let fx = f64::from(gx) + 0.5;
    let fy = f64::from(gy) + 0.5;
    let ix = f64::from(plan.layout.image_offset[0]);
    let iy = f64::from(plan.layout.image_offset[1]);
    let iw = f64::from(plan.layout.image_size.width);
    let ih = f64::from(plan.layout.image_size.height);
    let cw = f64::from(plan.layout.canvas_size.width);
    let ch = f64::from(plan.layout.canvas_size.height);
    let short_edge = iw.min(ih).max(1.0);

    // 确定性纸纹 / 银盐微粒（使用整图坐标，分块零接缝）
    let n_fine = hash2d01(gx, gy, plan.seed ^ 0x9E37_79B9) - 0.5;
    let n_fiber = hash2d01(gx >> 1, gy, plan.seed ^ 0x7F4A_7C15) - 0.5;
    let grain_val = n_fine * 0.72 + n_fiber * 0.28;

    match plan.variant {
        BorderVariant::None => photo_rgb,

        BorderVariant::Strip135 => {
            let corner_r = (short_edge * 0.005).max(1.0);
            let amp = (short_edge * 0.0018).max(0.4);
            let d_gate = filed_gate_sdf(
                fx,
                fy,
                ix,
                iy,
                iw,
                ih,
                corner_r,
                amp,
                plan.seed,
                false,
                plan.portrait,
            );
            let feather = (short_edge * 0.0012).max(0.8);

            // 彩负暖炭黑 vs 黑白/反转中性黑片基
            let base_srgb = if plan.warm_base {
                [15.0 / 255.0, 13.0 / 255.0, 12.0 / 255.0]
            } else {
                [14.0 / 255.0, 14.0 / 255.0, 15.0 / 255.0]
            };
            let mut bg = srgb_to_rec2020_linear(base_srgb);
            let g_delta = grain_val * 0.0012;
            bg = [
                (bg[0] + g_delta).max(0.0),
                (bg[1] + g_delta).max(0.0),
                (bg[2] + g_delta).max(0.0),
            ];

            // 左右（竖图上下）极微弱相邻帧边缘暗示
            let side_hint = if !plan.portrait {
                (fx < ix * 0.24 || fx > cw - ix * 0.24) && fy > iy + 2.0 && fy < iy + ih - 2.0
            } else {
                (fy < iy * 0.24 || fy > ch - iy * 0.24) && fx > ix + 2.0 && fx < ix + iw - 2.0
            };
            if side_hint {
                bg = [bg[0] + 0.0005, bg[1] + 0.00045, bg[2] + 0.0004];
            }

            // 8 孔 ISO 1007 双排对称齿孔
            if d_gate > 0.0 {
                let hole_count = 8u32;
                if !plan.portrait {
                    let band = iy;
                    let pitch = iw / 7.58;
                    let hw = pitch * 0.418;
                    let hh = band * 0.508;
                    let hr = hw * 0.25;
                    let total_span = f64::from(hole_count - 1) * pitch + hw;
                    let start_x = (cw - total_span) * 0.5;
                    let top_y = band * 0.145;
                    let bot_y = ch - band * 0.145 - hh;
                    let in_top = fy < band;
                    let in_bot = fy > ch - band;
                    if in_top || in_bot {
                        let hy = if in_top { top_y } else { bot_y };
                        let idx = ((fx - start_x) / pitch).floor() as i32;
                        for cand in (idx - 1)..=(idx + 1) {
                            if cand >= 0 && cand < hole_count as i32 {
                                let hx = start_x + f64::from(cand) * pitch;
                                let (a, hrgb) = eval_sprocket(fx, fy, hx, hy, hw, hh, hr);
                                if a > 0.0 {
                                    bg = mix3(bg, hrgb, a);
                                }
                            }
                        }
                    }
                } else {
                    let band = ix;
                    let pitch = ih / 7.58;
                    let hh = pitch * 0.418;
                    let hw = band * 0.508;
                    let hr = hh * 0.25;
                    let total_span = f64::from(hole_count - 1) * pitch + hh;
                    let start_y = (ch - total_span) * 0.5;
                    let left_x = band * 0.145;
                    let right_x = cw - band * 0.145 - hw;
                    let in_left = fx < band;
                    let in_right = fx > cw - band;
                    if in_left || in_right {
                        let hx = if in_left { left_x } else { right_x };
                        let idx = ((fy - start_y) / pitch).floor() as i32;
                        for cand in (idx - 1)..=(idx + 1) {
                            if cand >= 0 && cand < hole_count as i32 {
                                let hy = start_y + f64::from(cand) * pitch;
                                let (a, hrgb) = eval_sprocket(fx, fy, hx, hy, hw, hh, hr);
                                if a > 0.0 {
                                    bg = mix3(bg, hrgb, a);
                                }
                            }
                        }
                    }
                }
                bg = apply_markings(plan, atlas, fx, fy, bg);
            }

            let photo_alpha = smoothstep(feather, -feather, d_gate);
            mix3(bg, photo_rgb, photo_alpha)
        }

        BorderVariant::Strip120 => {
            let corner_r = (short_edge * 0.005).max(1.0);
            let amp = (short_edge * 0.0024).max(0.5);
            let d_gate = filed_gate_sdf(
                fx,
                fy,
                ix,
                iy,
                iw,
                ih,
                corner_r,
                amp,
                plan.seed,
                true,
                plan.portrait,
            );
            let feather = (short_edge * 0.0014).max(0.8);

            let base_srgb = if plan.warm_base {
                [16.0 / 255.0, 14.0 / 255.0, 13.0 / 255.0]
            } else {
                [14.0 / 255.0, 14.0 / 255.0, 15.0 / 255.0]
            };
            let mut bg = srgb_to_rec2020_linear(base_srgb);
            let g_delta = grain_val * 0.0012;
            bg = [
                (bg[0] + g_delta).max(0.0),
                (bg[1] + g_delta).max(0.0),
                (bg[2] + g_delta).max(0.0),
            ];
            if d_gate > -feather {
                bg = apply_markings(plan, atlas, fx, fy, bg);
            }
            let photo_alpha = smoothstep(feather, -feather, d_gate);
            mix3(bg, photo_rgb, photo_alpha)
        }

        BorderVariant::StripSuper16 => {
            let corner_r = (short_edge * 0.017).max(2.0);
            let amp = (short_edge * 0.0020).max(0.4);
            let d_gate = filed_gate_sdf(
                fx,
                fy,
                ix,
                iy,
                iw,
                ih,
                corner_r,
                amp,
                plan.seed,
                false,
                plan.portrait,
            );
            let feather = (short_edge * 0.0014).max(0.8);

            let mut bg = srgb_to_rec2020_linear([12.0 / 255.0, 12.0 / 255.0, 13.0 / 255.0]);
            let g_delta = grain_val * 0.0011;
            bg = [
                (bg[0] + g_delta).max(0.0),
                (bg[1] + g_delta).max(0.0),
                (bg[2] + g_delta).max(0.0),
            ];

            if d_gate > 0.0 {
                if !plan.portrait {
                    // 左侧单排 2 孔电影齿孔
                    let band = ix;
                    if fx < band {
                        let hw = band * 0.45;
                        let hh = hw * 0.72;
                        let hr = hh * 0.28;
                        let hx = band * 0.16;
                        for k in 0..2 {
                            let hy = ch * (0.25 + 0.50 * f64::from(k)) - hh * 0.5;
                            let (a, hrgb) = eval_sprocket(fx, fy, hx, hy, hw, hh, hr);
                            if a > 0.0 {
                                bg = mix3(bg, hrgb, a);
                            }
                        }
                    }
                } else {
                    // 竖图：顶部单排 2 孔电影齿孔
                    let band = iy;
                    if fy < band {
                        let hh = band * 0.45;
                        let hw = hh * 0.72;
                        let hr = hw * 0.28;
                        let hy = band * 0.16;
                        for k in 0..2 {
                            let hx = cw * (0.25 + 0.50 * f64::from(k)) - hw * 0.5;
                            let (a, hrgb) = eval_sprocket(fx, fy, hx, hy, hw, hh, hr);
                            if a > 0.0 {
                                bg = mix3(bg, hrgb, a);
                            }
                        }
                    }
                }
                bg = apply_markings(plan, atlas, fx, fy, bg);
            }

            let photo_alpha = smoothstep(feather, -feather, d_gate);
            mix3(bg, photo_rgb, photo_alpha)
        }

        BorderVariant::Carrier => {
            let corner_r = (short_edge * 0.004).max(1.0);
            let amp = (short_edge * 0.0055).max(0.8);
            let inset = (short_edge * 0.002).max(0.5);
            let d_gate = filed_gate_sdf(
                fx,
                fy,
                ix + inset,
                iy + inset,
                (iw - inset * 2.0).max(1.0),
                (ih - inset * 2.0).max(1.0),
                corner_r,
                amp,
                plan.seed,
                false,
                plan.portrait,
            );
            let feather = (short_edge * 0.0024).max(1.2);
            let mut bg = srgb_to_rec2020_linear([13.0 / 255.0, 13.0 / 255.0, 13.0 / 255.0]);
            let g_delta = grain_val * 0.0012;
            bg = [
                (bg[0] + g_delta).max(0.0),
                (bg[1] + g_delta).max(0.0),
                (bg[2] + g_delta).max(0.0),
            ];
            let photo_alpha = smoothstep(feather, -feather, d_gate);
            mix3(bg, photo_rgb, photo_alpha)
        }

        BorderVariant::Paper => {
            // Baryta / RC 相纸纸基微梯度 + 细纤维质感
            let diag = ((fx / cw.max(1.0)) * 0.5 + (fy / ch.max(1.0)) * 0.5).clamp(0.0, 1.0);
            let (c0, c1, grain_amp) = match plan.paper_tone {
                PaperBorderTone::WarmWhite => (
                    srgb_to_rec2020_linear([0.957, 0.949, 0.925]),
                    srgb_to_rec2020_linear([0.922, 0.910, 0.878]),
                    0.012,
                ),
                PaperBorderTone::White => (
                    srgb_to_rec2020_linear([0.968, 0.968, 0.965]),
                    srgb_to_rec2020_linear([0.942, 0.942, 0.938]),
                    0.010,
                ),
                PaperBorderTone::Black => (
                    srgb_to_rec2020_linear([0.068, 0.068, 0.070]),
                    srgb_to_rec2020_linear([0.052, 0.052, 0.055]),
                    0.0014,
                ),
            };
            let mut paper_rgb = mix3(c0, c1, diag);
            let g_delta = grain_val * grain_amp;
            paper_rgb = [
                (paper_rgb[0] + g_delta).max(0.0),
                (paper_rgb[1] + g_delta).max(0.0),
                (paper_rgb[2] + g_delta).max(0.0),
            ];

            if plan.inner_black && plan.inner_black_px > 0.0 {
                let ib = plan.inner_black_px;
                let outer_d = filed_gate_sdf(
                    fx,
                    fy,
                    ix - ib,
                    iy - ib,
                    iw + ib * 2.0,
                    ih + ib * 2.0,
                    (short_edge * 0.0025).max(0.8),
                    (short_edge * 0.0024).max(0.5),
                    plan.seed.wrapping_add(19),
                    false,
                    plan.portrait,
                );
                let inner_d = filed_gate_sdf(
                    fx,
                    fy,
                    ix,
                    iy,
                    iw,
                    ih,
                    (short_edge * 0.0018).max(0.6),
                    (short_edge * 0.0015).max(0.3),
                    plan.seed.wrapping_add(73),
                    false,
                    plan.portrait,
                );
                let black_rgb = srgb_to_rec2020_linear([17.0 / 255.0, 17.0 / 255.0, 16.0 / 255.0]);
                let aa_out = (short_edge * 0.0012).max(0.8);
                let aa_in = (short_edge * 0.0012).max(0.8);
                let black_mask = smoothstep(aa_out, -aa_out, outer_d);
                let bg = mix3(paper_rgb, black_rgb, black_mask);
                let photo_alpha = smoothstep(aa_in, -aa_in, inner_d);
                mix3(bg, photo_rgb, photo_alpha)
            } else {
                let d = sd_round_box(
                    fx - (ix + iw * 0.5),
                    fy - (iy + ih * 0.5),
                    iw * 0.5,
                    ih * 0.5,
                    0.0,
                );
                // 极细 1px 压边暗线，让浅色照片边缘不会融进白纸
                let edge_line = smoothstep(1.4, 0.0, d.abs()) * 0.08;
                let mut bg = paper_rgb;
                bg = [
                    bg[0] * (1.0 - edge_line),
                    bg[1] * (1.0 - edge_line),
                    bg[2] * (1.0 - edge_line),
                ];
                let photo_alpha = smoothstep(0.6, -0.6, d);
                mix3(bg, photo_rgb, photo_alpha)
            }
        }

        BorderVariant::Slide => {
            let win_r = (short_edge * 0.015).max(2.0);
            let bev = (short_edge * 0.011).max(2.0);
            let cx = ix + iw * 0.5;
            let cy = iy + ih * 0.5;
            let lx = fx - cx;
            let ly = fy - cy;
            let d_win = sd_round_box(lx, ly, iw * 0.5, ih * 0.5, win_r);
            let d_bev = sd_round_box(lx, ly, iw * 0.5 + bev, ih * 0.5 + bev, win_r + bev * 0.45);

            // 硬卡纸暖米灰基色 + 微妙顶底光照梯度 + 纸纤维
            let grad = ((fx / cw.max(1.0)) * 0.25 + (fy / ch.max(1.0)) * 0.75).clamp(0.0, 1.0);
            let c0 = srgb_to_rec2020_linear([0.922, 0.910, 0.875]);
            let c1 = srgb_to_rec2020_linear([0.847, 0.827, 0.780]);
            let mut card = mix3(c0, c1, grad);
            let g_delta = grain_val * 0.014;
            card = [
                (card[0] + g_delta).max(0.0),
                (card[1] + g_delta).max(0.0),
                (card[2] + g_delta).max(0.0),
            ];

            // 四周热封压痕凹槽线
            let groove_inset = (short_edge * 0.032).max(4.0);
            let d_groove = sd_round_box(
                fx - cw * 0.5,
                fy - ch * 0.5,
                (cw * 0.5 - groove_inset).max(1.0),
                (ch * 0.5 - groove_inset).max(1.0),
                (short_edge * 0.012).max(2.0),
            );
            let groove_dark = smoothstep(1.8, 0.0, d_groove.abs()) * 0.09;
            let groove_hi = smoothstep(1.6, 0.0, (d_groove - 2.0).abs()) * 0.05;
            card = [
                card[0] * (1.0 - groove_dark) + groove_hi,
                card[1] * (1.0 - groove_dark) + groove_hi,
                card[2] * (1.0 - groove_dark) + groove_hi,
            ];

            // 压印文字（只在卡纸表面，不进斜面）
            if d_bev > 0.0 {
                card = apply_markings(plan, atlas, fx, fy, card);
            }

            // 45° 四边独立卡纸斜切斜面（按四条边对角分区，零折线接缝）
            let mut bg = card;
            if d_bev < 1.2 && d_win > -1.2 {
                // 按归一化相对片窗边界的距离确定哪一条斜面
                let dx_from_win = (lx.abs() - iw * 0.5).max(-bev);
                let dy_from_win = (ly.abs() - ih * 0.5).max(-bev);
                let bevel_srgb = if dy_from_win >= dx_from_win {
                    if ly < 0.0 {
                        [0.670, 0.651, 0.608] // 顶斜面背光
                    } else {
                        [0.961, 0.953, 0.925] // 底斜面迎光
                    }
                } else if lx < 0.0 {
                    [0.741, 0.722, 0.678] // 左斜面侧暗
                } else {
                    [0.918, 0.902, 0.863] // 右斜面侧亮
                };
                let bevel_rgb = srgb_to_rec2020_linear(bevel_srgb);
                let bev_mask = smoothstep(1.0, -1.0, d_bev);
                bg = mix3(bg, bevel_rgb, bev_mask);
            }

            // 片窗内投影（顶部与左侧由 1.5mm 卡纸投下的柔和内阴影）
            let mut photo_shaded = photo_rgb;
            if d_win < 1.0 {
                let sh_depth = (short_edge * 0.022).max(2.0);
                let top_sh = smoothstep(sh_depth, 0.0, fy - iy) * 0.42;
                let left_sh = smoothstep(sh_depth * 0.85, 0.0, fx - ix) * 0.34;
                let rim_sh = smoothstep(-2.0, 0.0, d_win) * 0.25;
                let mult = (1.0 - top_sh.max(left_sh) - rim_sh).clamp(0.35, 1.0);
                photo_shaded = [
                    photo_rgb[0] * mult,
                    photo_rgb[1] * mult,
                    photo_rgb[2] * mult,
                ];
            }

            let photo_alpha = smoothstep(0.9, -0.9, d_win);
            mix3(bg, photo_shaded, photo_alpha)
        }
    }
}

/// 整幅或子块 CPU `f64` 参考渲染（`photo` 为整幅照片有效区线性 Rec.2020 像素）。
pub fn apply_image(
    plan: &BorderRenderPlan,
    photo: &[[f64; 3]],
    tile_origin: [u32; 2],
    tile_size: Size,
) -> Vec<[f64; 3]> {
    let atlas = atlas_bytes();
    let iw = plan.layout.image_size.width;
    let ih = plan.layout.image_size.height;
    let ox = plan.layout.image_offset[0] as i64;
    let oy = plan.layout.image_offset[1] as i64;
    let mut out = vec![[0.0; 3]; (tile_size.width * tile_size.height) as usize];

    for ly in 0..tile_size.height {
        let gy = tile_origin[1] + ly;
        let py = (i64::from(gy) - oy).clamp(0, i64::from(ih) - 1) as u32;
        for lx in 0..tile_size.width {
            let gx = tile_origin[0] + lx;
            let px = (i64::from(gx) - ox).clamp(0, i64::from(iw) - 1) as u32;
            let photo_rgb = photo[(py * iw + px) as usize];
            out[(ly * tile_size.width + lx) as usize] =
                render_pixel(plan, atlas, gx, gy, photo_rgb);
        }
    }
    out
}
