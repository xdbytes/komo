// 胶片日期印记单遍计算着色器（规格 docs/specs/date-stamp.md v1，CAM-04 / D-48）。
// 工作在线性 Rec.2020 域（rgba32float），与 reference.rs 逐项对应。
// 整图坐标不变：整幅预览、100% 局部视口与 1024×1024 分块导出零接缝。

struct StampGlyphGpu {
    // (x_norm, width_norm, kind_f, pad)
    data: vec4<f32>,
}

struct DateStampUniforms {
    // 构图后有效宽高、四角最大衰减 EV、强档对数暗部过渡
    finish: vec4<f32>,
    // dst_origin.xy, dst_size.xy（目标纹理在全局有效照片坐标系中的位置与尺寸）
    dst_rect: vec4<u32>,
    // src_origin.xy, glyph_count, pad（源纹理在全局有效照片坐标系中的左上角偏移）
    src_info: vec4<u32>,
    // bbox_x, bbox_y, bbox_w, bbox_h（整幅有效照片坐标系中的印记光晕包围盒）
    bbox: vec4<u32>,
    // text_origin.xy, digit_height, inv_digit_height
    metrics: vec4<f32>,
    // 线性 Rec.2020 光学三层配色
    core_color: vec4<f32>,
    inner_color: vec4<f32>,
    outer_color: vec4<f32>,
    // 最多 16 个非空字形
    glyphs: array<StampGlyphGpu, 16>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> u: DateStampUniforms;

const SHEAR_X: f32 = 0.085;
const SEG_HALF_WIDTH: f32 = 0.041;
const HALO_CUTOFF: f32 = 0.56;
const HALO_CUTOFF_INNER: f32 = 0.30;
const INNER_SIGMA: f32 = 0.088;
const OUTER_SIGMA: f32 = 0.225;

fn lowbias32(x_in: u32) -> u32 {
    var x = x_in;
    x = (x ^ (x >> 16u)) * 0x7feb352du;
    x = (x ^ (x >> 15u)) * 0x846ca68bu;
    return x ^ (x >> 16u);
}

fn hash2d01(x: u32, y: u32) -> f32 {
    let h = lowbias32(
        (x * 374761393u) ^ (y * 668265263u) ^ (0x5a3c9e17u * 2246822519u)
    );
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

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = dot(ba, ba);
    var h = 0.0;
    if (denom > 1e-12) {
        h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    }
    return length(pa - ba * h) - r;
}

fn sd_circle(p: vec2<f32>, c: vec2<f32>, r: f32) -> f32 {
    return length(p - c) - r;
}

fn seven_seg_mask(digit: u32) -> u32 {
    switch digit {
        case 0u: { return 0x3fu; }
        case 1u: { return 0x06u; }
        case 2u: { return 0x5bu; }
        case 3u: { return 0x4fu; }
        case 4u: { return 0x66u; }
        case 5u: { return 0x6du; }
        case 6u: { return 0x7du; }
        case 7u: { return 0x07u; }
        case 8u: { return 0x7fu; }
        case 9u: { return 0x6fu; }
        default: { return 0u; }
    }
}

fn glyph_sdf(kind: u32, lx: f32, ly: f32) -> f32 {
    let p = vec2<f32>(lx + (ly - 0.5) * SHEAR_X, ly);
    if (kind == 10u) {
        // 撇号 '
        return sd_segment(p, vec2<f32>(0.145, 0.080), vec2<f32>(0.115, 0.255), 0.038);
    }
    if (kind == 11u) {
        // 冒号 :
        let d1 = sd_circle(p, vec2<f32>(0.130, 0.325), 0.045);
        let d2 = sd_circle(p, vec2<f32>(0.130, 0.675), 0.045);
        return min(d1, d2);
    }

    let mask = seven_seg_mask(kind);
    let xl = 0.085;
    let xr = 0.455;
    let yt = 0.085;
    let ym = 0.500;
    let yb = 0.915;
    let gx = 0.062;
    let gy = 0.060;
    let r = SEG_HALF_WIDTH;

    var d = 1e6;
    if ((mask & 1u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xl + gx, yt), vec2<f32>(xr - gx, yt), r));
    }
    if ((mask & 2u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xr, yt + gy), vec2<f32>(xr, ym - gy), r));
    }
    if ((mask & 4u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xr, ym + gy), vec2<f32>(xr, yb - gy), r));
    }
    if ((mask & 8u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xl + gx, yb), vec2<f32>(xr - gx, yb), r));
    }
    if ((mask & 16u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xl, ym + gy), vec2<f32>(xl, yb - gy), r));
    }
    if ((mask & 32u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xl, yt + gy), vec2<f32>(xl, ym - gy), r));
    }
    if ((mask & 64u) != 0u) {
        d = min(d, sd_segment(p, vec2<f32>(xl + gx, ym), vec2<f32>(xr - gx, ym), r));
    }
    return d;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lx = gid.x;
    let ly = gid.y;
    if (lx >= u.dst_rect.z || ly >= u.dst_rect.w) {
        return;
    }

    let gx = u.dst_rect.x + lx;
    let gy = u.dst_rect.y + ly;
    let sx = gx - u.src_info.x;
    let sy = gy - u.src_info.y;
    var px_in = textureLoad(src_tex, vec2<u32>(sx, sy), 0);
    if (u.finish.z > 0.0) {
        let wh = u.finish.xy;
        let d = 2.0 * vec2<f32>(f32(gx), f32(gy)) + vec2<f32>(1.0) - wh;
        let r2 = dot(d, d) / dot(wh, wh);
        let y = dot(px_in.rgb, vec3<f32>(0.2627, 0.6780, 0.0593));
        let hi_protect = 1.0 - 0.85 * smoothstep(0.23, 0.85, y);
        var lo_protect = smoothstep(0.002, 0.045, y);
        if (u.finish.w > 0.0) {
            lo_protect = smoothstep(log2(0.002), log2(0.045), log2(max(y, 0.002)));
        }
        let gain = exp2(-u.finish.z * r2 * hi_protect * lo_protect);
        px_in = vec4<f32>(px_in.rgb * gain, px_in.a);
    }

    // 包围盒快速直通：全图 98%+ 像素一步透传，零 SDF 开销
    if (gx < u.bbox.x || gy < u.bbox.y || gx >= u.bbox.x + u.bbox.z || gy >= u.bbox.y + u.bbox.w) {
        textureStore(dst_tex, vec2<u32>(lx, ly), px_in);
        return;
    }

    let inv_h = u.metrics.w;
    let px = (f32(gx) + 0.5 - u.metrics.x) * inv_h;
    let py = (f32(gy) + 0.5 - u.metrics.y) * inv_h;

    if (py < -HALO_CUTOFF || py > 1.0 + HALO_CUTOFF) {
        textureStore(dst_tex, vec2<u32>(lx, ly), px_in);
        return;
    }

    let count = u.src_info.z;
    var min_d = HALO_CUTOFF + 0.1;
    for (var i = 0u; i < count; i = i + 1u) {
        let g = u.glyphs[i].data;
        let glx = px - g.x;
        if (glx < -HALO_CUTOFF - 0.1 || glx > g.y + HALO_CUTOFF + 0.1) {
            continue;
        }
        let kind = u32(g.z + 0.5);
        let d = glyph_sdf(kind, glx, py);
        if (d < min_d) {
            min_d = d;
        }
    }

    if (min_d >= HALO_CUTOFF) {
        textureStore(dst_tex, vec2<u32>(lx, ly), px_in);
        return;
    }

    let small_fade = smoothstep_safe(2.5, 6.0, u.metrics.z);
    if (small_fade <= 0.0) {
        textureStore(dst_tex, vec2<u32>(lx, ly), px_in);
        return;
    }

    let w_cut = smoothstep_safe(HALO_CUTOFF, HALO_CUTOFF_INNER, min_d);
    let aa = max(0.72 * inv_h, 0.036);
    let core = smoothstep_safe(aa, -aa * 0.85, min_d) * small_fade;
    let dp = max(min_d, 0.0);
    let inner = exp(-(dp * dp) / (2.0 * INNER_SIGMA * INNER_SIGMA)) * w_cut * small_fade;
    let outer = exp(-(dp * dp) / (2.0 * OUTER_SIGMA * OUTER_SIGMA)) * w_cut * small_fade;

    let grain_mod = 1.0 + 0.05 * (hash2d01(gx, gy) - 0.5);

    let b = max(px_in.rgb, vec3<f32>(0.0));
    let luma = 0.2627 * b.r + 0.6780 * b.g + 0.0593 * b.b;
    let smooth_bright = luma / (luma + 0.18);

    let absorb = vec3<f32>(0.20, 0.80, 0.96);
    let mask_abs = (0.82 * core + 0.22 * inner) * smooth_bright;
    let atten = clamp(vec3<f32>(1.0) - mask_abs * absorb, vec3<f32>(0.0), vec3<f32>(1.0));

    let base = b * atten;
    let emit = grain_mod * (
        1.02 * core * u.core_color.rgb
        + 0.38 * inner * u.inner_color.rgb
        + 0.12 * outer * u.outer_color.rgb
    );
    let rgb = base + emit / (vec3<f32>(1.0) + 0.60 * base);

    textureStore(dst_tex, vec2<u32>(lx, ly), vec4<f32>(rgb, px_in.a));
}
