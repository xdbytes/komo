// 胶片边框单遍计算着色器（规格 docs/specs/border.md v1）。
// 工作在线性 Rec.2020 域（rgba32float），与 reference.rs 逐项对应。
// 整图坐标不变：整幅预览、100% 局部视口与 1024×1024 分块导出零接缝。

struct TextRunGpu {
    center_dir: vec4<f32>,    // (cx, cy, dir_x, dir_y)
    metrics: vec4<f32>,       // (char_w, step, start_f, len_f)
    core_rgba: vec4<f32>,     // (r, g, b, alpha)
    halo_rgba: vec4<f32>,     // (r, g, b, alpha)
}

struct DxBarGpu {
    center_dir: vec4<f32>,    // (cx, cy, dir_x, dir_y)
    dims_bits: vec4<f32>,     // (length, thickness, bits_lo_u32_as_f32_unused, cols)
    bits_u32: vec4<u32>,      // (bits, cols, 0, 0)
}

struct BorderUniforms {
    // tile_origin.xy, tile_size.xy
    tile_rect: vec4<u32>,
    // canvas_size.xy, image_offset.xy
    canvas_image_off: vec4<u32>,
    // image_size.xy, photo_tile_origin.xy（当前 photo_tex 左上角在照片坐标系里的偏移）
    image_photo_off: vec4<u32>,
    // photo_tile_size.xy, has_photo (0/1), variant (0..6)
    photo_flags: vec4<u32>,
    // seed, portrait (0/1), warm_base (0/1), paper_tone (0/1/2)
    style_flags: vec4<u32>,
    // inner_black (0/1), text_run_count, dx_bar_count, dots_enabled (0/1)
    counts: vec4<u32>,
    // inner_black_px, dots_center_x, dots_center_y, dots_dir_x
    dots_a: vec4<f32>,
    // dots_dir_y, dots_spacing, dots_radius, 0
    dots_b: vec4<f32>,
    // mark_core_rgba
    mark_core_rgba: vec4<f32>,
    // mark_halo_rgba
    mark_halo_rgba: vec4<f32>,
    text_runs: array<TextRunGpu, 8>,
    dx_bars: array<DxBarGpu, 2>,
    // 160 个字形索引，打包为 40 个 vec4<u32>（满足 WGSL uniform 16 字节数组步长要求）
    glyph_chars: array<vec4<u32>, 40>,
}

@group(0) @binding(0) var photo_tex: texture_2d<f32>;
@group(0) @binding(1) var glyph_atlas: texture_2d<f32>;
@group(0) @binding(2) var output_tex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(3) var<uniform> u: BorderUniforms;

const PI: f32 = 3.14159265359;
const GLYPH_W: u32 = 64u;
const GLYPH_H: u32 = 80u;
const GLYPH_COUNT: u32 = 40u;
const GLYPH_SPACE: u32 = 65535u;
const ATLAS_PAD: f32 = 0.50;
const ATLAS_SPAN_X: f32 = 2.00;
const ATLAS_SPAN_Y: f32 = 2.50;
const SDF_SPREAD: f32 = 0.55;

fn lowbias32(x_in: u32) -> u32 {
    var x = x_in;
    x = (x ^ (x >> 16u)) * 0x7feb352du;
    x = (x ^ (x >> 15u)) * 0x846ca68bu;
    return x ^ (x >> 16u);
}

fn hash01(i: u32, seed: u32) -> f32 {
    let h = lowbias32((i * 374761393u) ^ (seed * 668265263u));
    return f32(h & 0x00ffffffu) / 16777216.0;
}

fn hash2d01(x: u32, y: u32, seed: u32) -> f32 {
    let h = lowbias32((x * 374761393u) ^ (y * 668265263u) ^ (seed * 2246822519u));
    return f32(h & 0x00ffffffu) / 16777216.0;
}

fn smoothstep_safe(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if (abs(denom) < 1e-6) {
        return select(1.0, 0.0, x < edge0);
    }
    let t = clamp((x - edge0) / denom, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn srgb_ch_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_rec2020_linear(c: vec3<f32>) -> vec3<f32> {
    let r = srgb_ch_to_linear(c.r);
    let g = srgb_ch_to_linear(c.g);
    let b = srgb_ch_to_linear(c.b);
    return vec3<f32>(
        0.6274039 * r + 0.3292830 * g + 0.0433131 * b,
        0.0690973 * r + 0.9195404 * g + 0.0113623 * b,
        0.0163914 * r + 0.0880133 * g + 0.8955953 * b,
    );
}

fn noise1d(t: f32, seed: u32) -> f32 {
    let f = floor(t);
    let i0 = u32(i32(f));
    let frac = t - f;
    let sm = frac * frac * (3.0 - 2.0 * frac);
    return mix(hash01(i0, seed), hash01(i0 + 1u, seed), sm);
}

fn fbm1d(t: f32, seed: u32) -> f32 {
    return (noise1d(t, seed) - 0.5) * 0.58
         + (noise1d(t * 2.7, seed + 17u) - 0.5) * 0.28
         + (noise1d(t * 7.3, seed + 53u) - 0.5) * 0.14;
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r_in: f32) -> f32 {
    let r = max(min(r_in, min(b.x, b.y)), 0.0);
    let q = abs(p) - (b - vec2<f32>(r));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn filed_gate_sdf(
    p: vec2<f32>,
    r_origin: vec2<f32>,
    r_size: vec2<f32>,
    corner_r: f32,
    amp: f32,
    seed: u32,
    notches: bool,
    portrait: bool,
) -> f32 {
    let center = r_origin + r_size * 0.5;
    let l = p - center;
    var d = sd_round_box(l, r_size * 0.5, corner_r);

    if (amp > 0.0 || notches) {
        let dx_edge = abs(r_size.x * 0.5 - abs(l.x));
        let dy_edge = abs(r_size.y * 0.5 - abs(l.y));
        var t: f32;
        var edge_id: u32;
        if (dy_edge < dx_edge) {
            t = clamp((p.x - r_origin.x) / max(r_size.x, 1.0), 0.0, 1.0);
            edge_id = select(3u, 1u, l.y < 0.0);
        } else {
            t = clamp((p.y - r_origin.y) / max(r_size.y, 1.0), 0.0, 1.0);
            edge_id = select(2u, 4u, l.x < 0.0);
        }
        let corner_mask = pow(max(sin(PI * t), 0.0), 0.35);
        d += fbm1d(t * 14.0, seed + edge_id * 97u) * amp * corner_mask;

        if (notches) {
            let on_notch_edge = (!portrait && edge_id == 4u) || (portrait && edge_id == 1u);
            if (on_notch_edge) {
                let d1 = abs(t - 0.145);
                let d2 = abs(t - 0.172);
                let nw = 0.0085;
                let notch_depth = amp * 2.1;
                if (d1 < nw) {
                    d -= (1.0 - d1 / nw) * notch_depth;
                }
                if (d2 < nw) {
                    d -= (1.0 - d2 / nw) * notch_depth;
                }
            }
        }
    }
    return d;
}

fn eval_sprocket(p: vec2<f32>, origin: vec2<f32>, size: vec2<f32>, r: f32) -> vec4<f32> {
    let l = p - (origin + size * 0.5);
    let d = sd_round_box(l, size * 0.5, r);
    if (d > 2.0) {
        return vec4<f32>(0.0);
    }
    let alpha = smoothstep_safe(1.0, -1.0, d);
    let ty = clamp((p.y - origin.y) / max(size.y, 1.0), 0.0, 1.0);
    let top_c = srgb_to_rec2020_linear(vec3<f32>(0.855, 0.847, 0.820));
    let mid_c = srgb_to_rec2020_linear(vec3<f32>(0.928, 0.924, 0.900));
    let bot_c = srgb_to_rec2020_linear(vec3<f32>(0.812, 0.804, 0.776));
    var rgb = select(
        mix(mid_c, bot_c, (ty - 0.5) * 2.0),
        mix(top_c, mid_c, ty * 2.0),
        ty < 0.5,
    );
    let wall = smoothstep_safe(-size.y * 0.08, 0.0, d);
    let top_shadow = smoothstep_safe(size.y * 0.14, 0.0, p.y - origin.y);
    let shade = 1.0 - 0.32 * wall - 0.14 * top_shadow;
    return vec4<f32>(rgb * shade, alpha);
}

fn get_glyph_char(idx: u32) -> u32 {
    let v = u.glyph_chars[idx >> 2u];
    let lane = idx & 3u;
    if (lane == 0u) { return v.x; }
    if (lane == 1u) { return v.y; }
    if (lane == 2u) { return v.z; }
    return v.w;
}

fn sample_glyph_sdf(glyph: u32, uv: vec2<f32>) -> f32 {
    if (glyph >= GLYPH_COUNT || uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return SDF_SPREAD;
    }
    let gx = uv.x * f32(GLYPH_W - 1u);
    let gy = uv.y * f32(GLYPH_H - 1u);
    let x0 = min(u32(floor(gx)), GLYPH_W - 1u);
    let y0 = min(u32(floor(gy)), GLYPH_H - 1u);
    let x1 = min(x0 + 1u, GLYPH_W - 1u);
    let y1 = min(y0 + 1u, GLYPH_H - 1u);
    let fx = gx - f32(x0);
    let fy = gy - f32(y0);
    let bx = glyph * GLYPH_W;
    let s00 = textureLoad(glyph_atlas, vec2<u32>(bx + x0, y0), 0).r;
    let s10 = textureLoad(glyph_atlas, vec2<u32>(bx + x1, y0), 0).r;
    let s01 = textureLoad(glyph_atlas, vec2<u32>(bx + x0, y1), 0).r;
    let s11 = textureLoad(glyph_atlas, vec2<u32>(bx + x1, y1), 0).r;
    let enc = mix(mix(s00, s10, fx), mix(s01, s11, fx), fy);
    return (0.5 - enc) * (2.0 * SDF_SPREAD);
}

fn apply_markings(p: vec2<f32>, rgb_in: vec3<f32>) -> vec3<f32> {
    var rgb = rgb_in;
    let run_count = u.counts.y;
    for (var ri = 0u; ri < run_count; ri = ri + 1u) {
        let run = u.text_runs[ri];
        let char_w = run.metrics.x;
        let step_px = run.metrics.y;
        let start_idx = u32(run.metrics.z + 0.5);
        let len = u32(run.metrics.w + 0.5);
        let total_w = f32(max(len, 1u) - 1u) * step_px + char_w;
        let char_h = char_w * 1.5;
        let dxy = p - run.center_dir.xy;
        let dir = run.center_dir.zw;
        let lx = dxy.x * dir.x + dxy.y * dir.y;
        let ly = -dxy.x * dir.y + dxy.y * dir.x;
        let margin = char_w * 0.90;
        if (abs(lx) > total_w * 0.5 + margin || abs(ly) > char_h * 0.5 + margin) {
            continue;
        }
        let x_from_start = lx + total_w * 0.5;
        let idx_i = i32(floor(x_from_start / step_px));
        var best_d = SDF_SPREAD;
        for (var off = -1; off <= 1; off = off + 1) {
            let cand = idx_i + off;
            if (cand < 0 || cand >= i32(len)) {
                continue;
            }
            let glyph = get_glyph_char(start_idx + u32(cand));
            if (glyph == GLYPH_SPACE) {
                continue;
            }
            let cell_origin = f32(cand) * step_px;
            let lx_norm = (x_from_start - cell_origin) / char_w;
            let ly_norm = (ly + char_h * 0.5) / char_w;
            let uv = vec2<f32>(
                (lx_norm + ATLAS_PAD) / ATLAS_SPAN_X,
                (ly_norm + ATLAS_PAD) / ATLAS_SPAN_Y,
            );
            if (uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0) {
                best_d = min(best_d, sample_glyph_sdf(glyph, uv));
            }
        }
        if (best_d < SDF_SPREAD) {
            let px_soft = max(1.45 / max(char_w, 1.0), 0.036);
            if (run.halo_rgba.a > 0.0) {
                let d_pos = max(best_d, 0.0);
                let window = smoothstep_safe(0.52, 0.28, d_pos);
                let g_near = exp(-(d_pos * d_pos) / (0.09 * 0.09));
                let g_far = exp(-(d_pos * d_pos) / (0.23 * 0.23));
                let halo = (g_near * 0.14 + g_far * 0.022) * window * run.halo_rgba.a;
                rgb += run.halo_rgba.rgb * halo;
            }
            let core = smoothstep_safe(px_soft, -px_soft, best_d) * run.core_rgba.a;
            if (core > 0.0) {
                rgb = mix(rgb, run.core_rgba.rgb, core);
            }
        }
    }

    let dx_count = u.counts.z;
    for (var bi = 0u; bi < dx_count; bi = bi + 1u) {
        let bar = u.dx_bars[bi];
        let length = bar.dims_bits.x;
        let thickness = bar.dims_bits.y;
        let bits = bar.bits_u32.x;
        let cols = max(bar.bits_u32.y, 1u);
        let dxy = p - bar.center_dir.xy;
        let dir = bar.center_dir.zw;
        let lx = dxy.x * dir.x + dxy.y * dir.y;
        let ly = -dxy.x * dir.y + dxy.y * dir.x;
        let margin = thickness * 0.85;
        if (abs(lx) > length * 0.5 + margin || abs(ly) > thickness * 0.5 + margin) {
            continue;
        }
        let col_w = length / f32(cols);
        let x_from_start = lx + length * 0.5;
        let col_i = i32(floor(x_from_start / col_w));
        var best_d = 1e6;
        for (var off = -1; off <= 1; off = off + 1) {
            let c = col_i + off;
            if (c < 0 || c >= i32(cols)) {
                continue;
            }
            if (((bits >> u32(c)) & 1u) == 0u) {
                continue;
            }
            let cx = (f32(c) + 0.5) * col_w;
            let d = sd_round_box(
                vec2<f32>(x_from_start - cx, ly),
                vec2<f32>(col_w * 0.37, thickness * 0.44),
                0.5,
            );
            best_d = min(best_d, d);
        }
        if (best_d < thickness * 0.85) {
            if (u.mark_halo_rgba.a > 0.0) {
                let d_norm = max(best_d, 0.0) / max(thickness, 1.0);
                let window = smoothstep_safe(0.65, 0.30, d_norm);
                let g_near = exp(-(d_norm * d_norm) / (0.11 * 0.11));
                let g_far = exp(-(d_norm * d_norm) / (0.28 * 0.28));
                let halo = (g_near * 0.12 + g_far * 0.018) * window * u.mark_halo_rgba.a;
                rgb += u.mark_halo_rgba.rgb * halo;
            }
            let core = smoothstep_safe(1.1, -1.1, best_d) * u.mark_core_rgba.a * 0.90;
            if (core > 0.0) {
                rgb = mix(rgb, u.mark_core_rgba.rgb, core);
            }
        }
    }

    if (u.counts.w != 0u) {
        let center = u.dots_a.yz;
        let dir = vec2<f32>(u.dots_a.w, u.dots_b.x);
        let spacing = u.dots_b.y;
        let radius = u.dots_b.z;
        let dxy = p - center;
        let lx = dxy.x * dir.x + dxy.y * dir.y;
        let ly = -dxy.x * dir.y + dxy.y * dir.x;
        let half_span = 2.0 * spacing + radius * 5.0;
        if (abs(lx) <= half_span && abs(ly) <= radius * 5.0) {
            var best_d = 1e6;
            for (var i = -2; i <= 2; i = i + 1) {
                let cx = f32(i) * spacing;
                best_d = min(best_d, length(vec2<f32>(lx - cx, ly)) - radius);
            }
            if (u.mark_halo_rgba.a > 0.0) {
                let d_norm = max(best_d, 0.0) / max(radius, 1.0);
                let window = smoothstep_safe(3.8, 1.8, d_norm);
                let g_near = exp(-(d_norm * d_norm) / (0.65 * 0.65));
                let g_far = exp(-(d_norm * d_norm) / (1.65 * 1.65));
                let halo = (g_near * 0.12 + g_far * 0.020) * window * u.mark_halo_rgba.a;
                rgb += u.mark_halo_rgba.rgb * halo;
            }
            let core = smoothstep_safe(1.0, -1.0, best_d) * u.mark_core_rgba.a;
            if (core > 0.0) {
                rgb = mix(rgb, u.mark_core_rgba.rgb, core);
            }
        }
    }

    return rgb;
}

fn load_photo_pixel(gx: u32, gy: u32) -> vec3<f32> {
    if (u.photo_flags.z == 0u) {
        return vec3<f32>(0.0);
    }
    let ox = i32(u.canvas_image_off.z);
    let oy = i32(u.canvas_image_off.w);
    let p_off_x = i32(u.image_photo_off.z);
    let p_off_y = i32(u.image_photo_off.w);
    let pw = i32(u.photo_flags.x);
    let ph = i32(u.photo_flags.y);
    let lx = clamp(i32(gx) - ox - p_off_x, 0, max(pw - 1, 0));
    let ly = clamp(i32(gy) - oy - p_off_y, 0, max(ph - 1, 0));
    return textureLoad(photo_tex, vec2<u32>(u32(lx), u32(ly)), 0).rgb;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= u.tile_rect.z || gid.y >= u.tile_rect.w) {
        return;
    }
    let gx = u.tile_rect.x + gid.x;
    let gy = u.tile_rect.y + gid.y;
    let photo_rgb = load_photo_pixel(gx, gy);
    let variant = u.photo_flags.w;
    if (variant == 0u) {
        textureStore(output_tex, vec2<u32>(gid.x, gid.y), vec4<f32>(photo_rgb, 1.0));
        return;
    }

    let p = vec2<f32>(f32(gx) + 0.5, f32(gy) + 0.5);
    let img_off = vec2<f32>(f32(u.canvas_image_off.z), f32(u.canvas_image_off.w));
    let img_sz = vec2<f32>(f32(u.image_photo_off.x), f32(u.image_photo_off.y));
    let canvas_sz = vec2<f32>(f32(u.canvas_image_off.x), f32(u.canvas_image_off.y));
    let short_edge = max(min(img_sz.x, img_sz.y), 1.0);
    let seed = u.style_flags.x;
    let portrait = u.style_flags.y != 0u;
    let warm_base = u.style_flags.z != 0u;
    let paper_tone = u.style_flags.w;

    let n_fine = hash2d01(gx, gy, seed ^ 0x9e3779b9u) - 0.5;
    let n_fiber = hash2d01(gx >> 1u, gy, seed ^ 0x7f4a7c15u) - 0.5;
    let grain_val = n_fine * 0.72 + n_fiber * 0.28;

    var out_rgb = photo_rgb;

    if (variant == 1u) {
        // Strip135
        let corner_r = max(short_edge * 0.005, 1.0);
        let amp = max(short_edge * 0.0018, 0.4);
        let d_gate = filed_gate_sdf(p, img_off, img_sz, corner_r, amp, seed, false, portrait);
        let feather = max(short_edge * 0.0012, 0.8);
        let base_srgb = select(
            vec3<f32>(14.0 / 255.0, 14.0 / 255.0, 15.0 / 255.0),
            vec3<f32>(15.0 / 255.0, 13.0 / 255.0, 12.0 / 255.0),
            warm_base,
        );
        var bg = max(srgb_to_rec2020_linear(base_srgb) + vec3<f32>(grain_val * 0.0012), vec3<f32>(0.0));
        let side_hint = select(
            (p.y < img_off.y * 0.24 || p.y > canvas_sz.y - img_off.y * 0.24) && p.x > img_off.x + 2.0 && p.x < img_off.x + img_sz.x - 2.0,
            (p.x < img_off.x * 0.24 || p.x > canvas_sz.x - img_off.x * 0.24) && p.y > img_off.y + 2.0 && p.y < img_off.y + img_sz.y - 2.0,
            !portrait,
        );
        if (side_hint) {
            bg += vec3<f32>(0.0005, 0.00045, 0.0004);
        }
        if (d_gate > 0.0) {
            if (!portrait) {
                let band = img_off.y;
                let pitch = img_sz.x / 7.58;
                let hw = pitch * 0.418;
                let hh = band * 0.508;
                let hr = hw * 0.25;
                let total_span = 7.0 * pitch + hw;
                let start_x = (canvas_sz.x - total_span) * 0.5;
                let in_top = p.y < band;
                let in_bot = p.y > canvas_sz.y - band;
                if (in_top || in_bot) {
                    let hy = select(canvas_sz.y - band * 0.145 - hh, band * 0.145, in_top);
                    let idx = i32(floor((p.x - start_x) / pitch));
                    for (var off = -1; off <= 1; off = off + 1) {
                        let cand = idx + off;
                        if (cand >= 0 && cand < 8) {
                            let hx = start_x + f32(cand) * pitch;
                            let sp = eval_sprocket(p, vec2<f32>(hx, hy), vec2<f32>(hw, hh), hr);
                            if (sp.a > 0.0) { bg = mix(bg, sp.rgb, sp.a); }
                        }
                    }
                }
            } else {
                let band = img_off.x;
                let pitch = img_sz.y / 7.58;
                let hh = pitch * 0.418;
                let hw = band * 0.508;
                let hr = hh * 0.25;
                let total_span = 7.0 * pitch + hh;
                let start_y = (canvas_sz.y - total_span) * 0.5;
                let in_left = p.x < band;
                let in_right = p.x > canvas_sz.x - band;
                if (in_left || in_right) {
                    let hx = select(canvas_sz.x - band * 0.145 - hw, band * 0.145, in_left);
                    let idx = i32(floor((p.y - start_y) / pitch));
                    for (var off = -1; off <= 1; off = off + 1) {
                        let cand = idx + off;
                        if (cand >= 0 && cand < 8) {
                            let hy = start_y + f32(cand) * pitch;
                            let sp = eval_sprocket(p, vec2<f32>(hx, hy), vec2<f32>(hw, hh), hr);
                            if (sp.a > 0.0) { bg = mix(bg, sp.rgb, sp.a); }
                        }
                    }
                }
            }
            bg = apply_markings(p, bg);
        }
        out_rgb = mix(bg, photo_rgb, smoothstep_safe(feather, -feather, d_gate));
    } else if (variant == 2u) {
        // Strip120
        let corner_r = max(short_edge * 0.005, 1.0);
        let amp = max(short_edge * 0.0024, 0.5);
        let d_gate = filed_gate_sdf(p, img_off, img_sz, corner_r, amp, seed, true, portrait);
        let feather = max(short_edge * 0.0014, 0.8);
        let base_srgb = select(
            vec3<f32>(14.0 / 255.0, 14.0 / 255.0, 15.0 / 255.0),
            vec3<f32>(16.0 / 255.0, 14.0 / 255.0, 13.0 / 255.0),
            warm_base,
        );
        var bg = max(srgb_to_rec2020_linear(base_srgb) + vec3<f32>(grain_val * 0.0012), vec3<f32>(0.0));
        if (d_gate > -feather) {
            bg = apply_markings(p, bg);
        }
        out_rgb = mix(bg, photo_rgb, smoothstep_safe(feather, -feather, d_gate));
    } else if (variant == 3u) {
        // StripSuper16
        let corner_r = max(short_edge * 0.017, 2.0);
        let amp = max(short_edge * 0.0020, 0.4);
        let d_gate = filed_gate_sdf(p, img_off, img_sz, corner_r, amp, seed, false, portrait);
        let feather = max(short_edge * 0.0014, 0.8);
        var bg = max(
            srgb_to_rec2020_linear(vec3<f32>(12.0 / 255.0, 12.0 / 255.0, 13.0 / 255.0)) + vec3<f32>(grain_val * 0.0011),
            vec3<f32>(0.0),
        );
        if (d_gate > 0.0) {
            if (!portrait) {
                let band = img_off.x;
                if (p.x < band) {
                    let hw = band * 0.45;
                    let hh = hw * 0.72;
                    let hr = hh * 0.28;
                    let hx = band * 0.16;
                    for (var k = 0u; k < 2u; k = k + 1u) {
                        let hy = canvas_sz.y * (0.25 + 0.50 * f32(k)) - hh * 0.5;
                        let sp = eval_sprocket(p, vec2<f32>(hx, hy), vec2<f32>(hw, hh), hr);
                        if (sp.a > 0.0) { bg = mix(bg, sp.rgb, sp.a); }
                    }
                }
            } else {
                let band = img_off.y;
                if (p.y < band) {
                    let hh = band * 0.45;
                    let hw = hh * 0.72;
                    let hr = hw * 0.28;
                    let hy = band * 0.16;
                    for (var k = 0u; k < 2u; k = k + 1u) {
                        let hx = canvas_sz.x * (0.25 + 0.50 * f32(k)) - hw * 0.5;
                        let sp = eval_sprocket(p, vec2<f32>(hx, hy), vec2<f32>(hw, hh), hr);
                        if (sp.a > 0.0) { bg = mix(bg, sp.rgb, sp.a); }
                    }
                }
            }
            bg = apply_markings(p, bg);
        }
        out_rgb = mix(bg, photo_rgb, smoothstep_safe(feather, -feather, d_gate));
    } else if (variant == 4u) {
        // Carrier
        let corner_r = max(short_edge * 0.004, 1.0);
        let amp = max(short_edge * 0.0055, 0.8);
        let inset = max(short_edge * 0.002, 0.5);
        let d_gate = filed_gate_sdf(
            p,
            img_off + vec2<f32>(inset),
            max(img_sz - vec2<f32>(inset * 2.0), vec2<f32>(1.0)),
            corner_r,
            amp,
            seed,
            false,
            portrait,
        );
        let feather = max(short_edge * 0.0024, 1.2);
        let bg = max(
            srgb_to_rec2020_linear(vec3<f32>(13.0 / 255.0, 13.0 / 255.0, 13.0 / 255.0)) + vec3<f32>(grain_val * 0.0012),
            vec3<f32>(0.0),
        );
        out_rgb = mix(bg, photo_rgb, smoothstep_safe(feather, -feather, d_gate));
    } else if (variant == 5u) {
        // Paper
        let diag = clamp((p.x / max(canvas_sz.x, 1.0)) * 0.5 + (p.y / max(canvas_sz.y, 1.0)) * 0.5, 0.0, 1.0);
        var c0: vec3<f32>;
        var c1: vec3<f32>;
        var g_amp: f32;
        if (paper_tone == 0u) {
            c0 = srgb_to_rec2020_linear(vec3<f32>(0.957, 0.949, 0.925));
            c1 = srgb_to_rec2020_linear(vec3<f32>(0.922, 0.910, 0.878));
            g_amp = 0.012;
        } else if (paper_tone == 1u) {
            c0 = srgb_to_rec2020_linear(vec3<f32>(0.968, 0.968, 0.965));
            c1 = srgb_to_rec2020_linear(vec3<f32>(0.942, 0.942, 0.938));
            g_amp = 0.010;
        } else {
            c0 = srgb_to_rec2020_linear(vec3<f32>(0.068, 0.068, 0.070));
            c1 = srgb_to_rec2020_linear(vec3<f32>(0.052, 0.052, 0.055));
            g_amp = 0.0014;
        }
        let paper_rgb = max(mix(c0, c1, diag) + vec3<f32>(grain_val * g_amp), vec3<f32>(0.0));
        let ib = u.dots_a.x;
        if (u.counts.x != 0u && ib > 0.0) {
            let outer_d = filed_gate_sdf(
                p,
                img_off - vec2<f32>(ib),
                img_sz + vec2<f32>(ib * 2.0),
                max(short_edge * 0.0025, 0.8),
                max(short_edge * 0.0024, 0.5),
                seed + 19u,
                false,
                portrait,
            );
            let inner_d = filed_gate_sdf(
                p,
                img_off,
                img_sz,
                max(short_edge * 0.0018, 0.6),
                max(short_edge * 0.0015, 0.3),
                seed + 73u,
                false,
                portrait,
            );
            let black_rgb = srgb_to_rec2020_linear(vec3<f32>(17.0 / 255.0, 17.0 / 255.0, 16.0 / 255.0));
            let aa = max(short_edge * 0.0012, 0.8);
            let bg = mix(paper_rgb, black_rgb, smoothstep_safe(aa, -aa, outer_d));
            out_rgb = mix(bg, photo_rgb, smoothstep_safe(aa, -aa, inner_d));
        } else {
            let d = sd_round_box(p - (img_off + img_sz * 0.5), img_sz * 0.5, 0.0);
            let edge_line = smoothstep_safe(1.4, 0.0, abs(d)) * 0.08;
            let bg = paper_rgb * (1.0 - edge_line);
            out_rgb = mix(bg, photo_rgb, smoothstep_safe(0.6, -0.6, d));
        }
    } else if (variant == 6u) {
        // Slide
        let win_r = max(short_edge * 0.015, 2.0);
        let bev = max(short_edge * 0.011, 2.0);
        let l = p - (img_off + img_sz * 0.5);
        let d_win = sd_round_box(l, img_sz * 0.5, win_r);
        let d_bev = sd_round_box(l, img_sz * 0.5 + vec2<f32>(bev), win_r + bev * 0.45);

        let grad = clamp((p.x / max(canvas_sz.x, 1.0)) * 0.25 + (p.y / max(canvas_sz.y, 1.0)) * 0.75, 0.0, 1.0);
        let c0 = srgb_to_rec2020_linear(vec3<f32>(0.922, 0.910, 0.875));
        let c1 = srgb_to_rec2020_linear(vec3<f32>(0.847, 0.827, 0.780));
        var card = max(mix(c0, c1, grad) + vec3<f32>(grain_val * 0.014), vec3<f32>(0.0));

        let groove_inset = max(short_edge * 0.032, 4.0);
        let d_groove = sd_round_box(
            p - canvas_sz * 0.5,
            max(canvas_sz * 0.5 - vec2<f32>(groove_inset), vec2<f32>(1.0)),
            max(short_edge * 0.012, 2.0),
        );
        let groove_dark = smoothstep_safe(1.8, 0.0, abs(d_groove)) * 0.09;
        let groove_hi = smoothstep_safe(1.6, 0.0, abs(d_groove - 2.0)) * 0.05;
        card = card * (1.0 - groove_dark) + vec3<f32>(groove_hi);

        if (d_bev > 0.0) {
            card = apply_markings(p, card);
        }

        var bg = card;
        if (d_bev < 1.2 && d_win > -1.2) {
            let dx_from_win = max(abs(l.x) - img_sz.x * 0.5, -bev);
            let dy_from_win = max(abs(l.y) - img_sz.y * 0.5, -bev);
            var bev_srgb: vec3<f32>;
            if (dy_from_win >= dx_from_win) {
                bev_srgb = select(
                    vec3<f32>(0.961, 0.953, 0.925),
                    vec3<f32>(0.670, 0.651, 0.608),
                    l.y < 0.0,
                );
            } else {
                bev_srgb = select(
                    vec3<f32>(0.918, 0.902, 0.863),
                    vec3<f32>(0.741, 0.722, 0.678),
                    l.x < 0.0,
                );
            }
            bg = mix(bg, srgb_to_rec2020_linear(bev_srgb), smoothstep_safe(1.0, -1.0, d_bev));
        }

        var photo_shaded = photo_rgb;
        if (d_win < 1.0) {
            let sh_depth = max(short_edge * 0.022, 2.0);
            let top_sh = smoothstep_safe(sh_depth, 0.0, p.y - img_off.y) * 0.42;
            let left_sh = smoothstep_safe(sh_depth * 0.85, 0.0, p.x - img_off.x) * 0.34;
            let rim_sh = smoothstep_safe(-2.0, 0.0, d_win) * 0.25;
            let mult = clamp(1.0 - max(top_sh, left_sh) - rim_sh, 0.35, 1.0);
            photo_shaded = photo_rgb * mult;
        }
        out_rgb = mix(bg, photo_shaded, smoothstep_safe(0.9, -0.9, d_win));
    }

    textureStore(output_tex, vec2<u32>(gid.x, gid.y), vec4<f32>(out_rgb, 1.0));
}
