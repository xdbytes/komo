// 负片环节（M4）：
//   N1 (l1_linear)        : 工作空间线性 RGB → L1 线性有效曝光 E（rgba32float）
//   N2-V (scatter_blend_c0): 乳剂散射垂直卷积 + 大半径光晕能量守恒叠加 + lg H + 初始染料量 c0
//   N3-V (dir_and_grain)   : DIR 化学扩散垂直卷积 + 统一层间抑制 C_raw^(1) + 3×3 染料云物理颗粒
//
// 规格：docs/specs/film-model.md 第 4、11、19 节；f64 参考实现：reference.rs、spatial.rs。

struct NegativeParams {
    // x：2^ev；y：lgH_ref − lg 0.18；z：DIR 强度倍率 s_dir；w：Selwyn 颗粒总缩放系数 grain_scale。
    l1: vec4<f32>,
    // 中灰负片染料量曲线 C_gray：x = x0，y = (4095) / (x1 - x0)。
    curve: vec4<f32>,
    // 无 DIR 原曲线 C_raw^(1) 各层下限 x0（xyz）。
    raw_x0: vec4<f32>,
    // 无 DIR 原曲线 C_raw^(1) 各层比例 (4095) / (x1 - x0)（xyz）。
    raw_scale: vec4<f32>,
    // 光晕有效权重 w_k = min(s_hal * h_k, 0.95)（xyz）；w > 0.5 表示启用光晕叠加。
    hal_weight: vec4<f32>,
    // 3×3 DIR 抑制矩阵 A，按行存（.xyz）。
    dir_rows: array<vec4<f32>, 3>,
    // 颗粒度查找表各层比例 (255) / max_density[k]（xyz）。
    gran_scale: vec4<f32>,
    // 3×3 染料云空间相关核权重：x = w_center，y = w_edge，z = w_corner。
    grain_weights: vec4<f32>,
    // xy = 当前纹理左上角在整幅渲染图中的全局偏移 tile_origin，zw = 整幅渲染尺寸 full_size。
    tile_info: vec4<u32>,
}

struct ConvolveParams {
    radii: vec4<u32>,
    weights: array<vec4<f32>, 65>,
}

@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var tex_c: texture_2d<f32>;
@group(0) @binding(3) var out_a: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var out_b: texture_storage_2d<rgba32float, write>;
@group(0) @binding(5) var<uniform> params: NegativeParams;
@group(0) @binding(6) var<uniform> conv: ConvolveParams;
@group(0) @binding(7) var<storage, read> table_a: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read> table_b: array<vec4<f32>>;

const ALPHA0: f32 = 0.1;
const EXPOSURE_SIZE: u32 = 65u;
const MIN_EXPOSURE: f32 = 1e-10;
const CURVE_POINTS: u32 = 4096u;
const GRANULARITY_POINTS: u32 = 256u;
const MAX_KERNEL_RADIUS: u32 = 64u;
const LOG10_2: f32 = 0.30102999566398120;
const SQRT_3: f32 = 1.7320508075688772;

const GRAIN_ROW_SALT: u32 = 0x632be5abu;
const GRAIN_CHANNEL_MUL: u32 = 0x9e3779b9u;
const GRAIN_SAMPLE_MUL: u32 = 0x85ebca6bu;

fn lg(x: vec3<f32>) -> vec3<f32> {
    return log2(x) * LOG10_2;
}

// ---------------------------------------------------------------------------
// 第 4 节 L1 负片线性曝光
// ---------------------------------------------------------------------------

fn luminance(x: vec3<f32>) -> f32 {
    return 0.2627 * x.x + 0.6780 * x.y + 0.0593 * x.z;
}

fn gamut_map(x: vec3<f32>, y: f32) -> vec3<f32> {
    var t = 1.0;
    for (var k = 0u; k < 3u; k++) {
        if x[k] < 0.0 {
            t = min(t, y / (y - x[k]));
        }
    }
    return max(vec3<f32>(y) + t * (x - vec3<f32>(y)), vec3<f32>(0.0));
}

fn exposure_lookup(table: u32, u: f32, v: f32) -> vec3<f32> {
    let last = f32(EXPOSURE_SIZE - 1u);
    let ga = clamp(u * last, 0.0, last);
    let gb = clamp(v * last, 0.0, last);
    let a = min(u32(floor(ga)), EXPOSURE_SIZE - 2u);
    let b = min(u32(floor(gb)), EXPOSURE_SIZE - 2u);
    let fa = ga - f32(a);
    let fb = gb - f32(b);
    let row = (table * EXPOSURE_SIZE + b) * EXPOSURE_SIZE + a;
    let n00 = table_a[row].xyz;
    let n10 = table_a[row + 1u].xyz;
    let n01 = table_a[row + EXPOSURE_SIZE].xyz;
    let n11 = table_a[row + EXPOSURE_SIZE + 1u].xyz;
    return (n00 * (1.0 - fa) + n10 * fa) * (1.0 - fb) + (n01 * (1.0 - fa) + n11 * fa) * fb;
}

fn linear_exposure(x: vec3<f32>) -> vec3<f32> {
    var e = vec3<f32>(0.0);
    let y = luminance(x);
    if y > 0.0 {
        let mapped = gamut_map(x, y);
        var table = 0u;
        if mapped.y > mapped[table] {
            table = 1u;
        }
        if mapped.z > mapped[table] {
            table = 2u;
        }
        let m = mapped[table];
        if m > 0.0 {
            let u = mapped[(table + 1u) % 3u] / m;
            let v = mapped[(table + 2u) % 3u] / m;
            e = (params.l1.x * (m / ALPHA0)) * exposure_lookup(table, u, v);
        }
    }
    return e;
}

@compute @workgroup_size(8, 8)
fn l1_linear(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let x = textureLoad(tex_a, id.xy, 0).rgb;
    textureStore(out_a, id.xy, vec4<f32>(linear_exposure(x), 1.0));
}

// ---------------------------------------------------------------------------
// 第 11、19.2 节：乳剂散射垂直卷积 + 光晕叠加 + lg H + 初始染料量 c0
// ---------------------------------------------------------------------------

struct CurveTaps {
    index: vec3<u32>,
    fraction: vec3<f32>,
}

fn curve_taps(x: vec3<f32>, x0: vec3<f32>, scale: vec3<f32>, points: u32) -> CurveTaps {
    let last = f32(points - 1u);
    let g = clamp((x - x0) * scale, vec3<f32>(0.0), vec3<f32>(last));
    let index = min(vec3<u32>(floor(g)), vec3<u32>(points - 2u));
    return CurveTaps(index, g - vec3<f32>(index));
}

fn lookup_table_a(t: CurveTaps) -> vec3<f32> {
    return vec3<f32>(
        table_a[t.index.x].x * (1.0 - t.fraction.x) + table_a[t.index.x + 1u].x * t.fraction.x,
        table_a[t.index.y].y * (1.0 - t.fraction.y) + table_a[t.index.y + 1u].y * t.fraction.y,
        table_a[t.index.z].z * (1.0 - t.fraction.z) + table_a[t.index.z + 1u].z * t.fraction.z,
    );
}

fn lookup_table_b(t: CurveTaps) -> vec3<f32> {
    return vec3<f32>(
        table_b[t.index.x].x * (1.0 - t.fraction.x) + table_b[t.index.x + 1u].x * t.fraction.x,
        table_b[t.index.y].y * (1.0 - t.fraction.y) + table_b[t.index.y + 1u].y * t.fraction.y,
        table_b[t.index.z].z * (1.0 - t.fraction.z) + table_b[t.index.z + 1u].z * t.fraction.z,
    );
}

fn convolve_v_tex_a(xy: vec2<u32>, height: u32) -> vec3<f32> {
    let max_y = i32(height) - 1;
    let x = i32(xy.x);
    let y = i32(xy.y);
    let max_r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    var acc = conv.weights[0].xyz * textureLoad(tex_a, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(tex_a, vec2<i32>(x, clamp(y - d, 0, max_y)), 0).rgb;
        let b = textureLoad(tex_a, vec2<i32>(x, clamp(y + d, 0, max_y)), 0).rgb;
        acc = acc + conv.weights[d].xyz * (a + b);
    }
    return acc;
}

fn convolve_v_tex_c(xy: vec2<u32>, height: u32) -> vec3<f32> {
    let max_y = i32(height) - 1;
    let x = i32(xy.x);
    let y = i32(xy.y);
    let max_r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    var acc = conv.weights[0].xyz * textureLoad(tex_c, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(tex_c, vec2<i32>(x, clamp(y - d, 0, max_y)), 0).rgb;
        let b = textureLoad(tex_c, vec2<i32>(x, clamp(y + d, 0, max_y)), 0).rgb;
        acc = acc + conv.weights[d].xyz * (a + b);
    }
    return acc;
}

// 规格 19.2：中心对齐双线性采样光晕低频图（clamp-to-edge）。
fn sample_halation(gxy: vec2<u32>) -> vec3<f32> {
    let hal_size = textureDimensions(tex_b);
    let full = vec2<f32>(params.tile_info.zw);
    let u = (f32(gxy.x) + 0.5) * f32(hal_size.x) / full.x - 0.5;
    let v = (f32(gxy.y) + 0.5) * f32(hal_size.y) / full.y - 0.5;
    let x0 = i32(floor(u));
    let y0 = i32(floor(v));
    let fx = u - f32(x0);
    let fy = v - f32(y0);
    let max_x = i32(hal_size.x) - 1;
    let max_y = i32(hal_size.y) - 1;
    let cx0 = clamp(x0, 0, max_x);
    let cx1 = clamp(x0 + 1, 0, max_x);
    let cy0 = clamp(y0, 0, max_y);
    let cy1 = clamp(y0 + 1, 0, max_y);
    let p00 = textureLoad(tex_b, vec2<i32>(cx0, cy0), 0).rgb;
    let p10 = textureLoad(tex_b, vec2<i32>(cx1, cy0), 0).rgb;
    let p01 = textureLoad(tex_b, vec2<i32>(cx0, cy1), 0).rgb;
    let p11 = textureLoad(tex_b, vec2<i32>(cx1, cy1), 0).rgb;
    return (p00 * (1.0 - fx) + p10 * fx) * (1.0 - fy) + (p01 * (1.0 - fx) + p11 * fx) * fy;
}

@compute @workgroup_size(8, 8)
fn scatter_blend_c0(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    var e = convolve_v_tex_a(id.xy, size.y);
    if params.hal_weight.w > 0.5 {
        let hal = sample_halation(id.xy + params.tile_info.xy);
        let w = params.hal_weight.xyz;
        e = (vec3<f32>(1.0) - w) * e + w * hal;
    }
    let log_h = lg(max(e, vec3<f32>(MIN_EXPOSURE))) + params.l1.y;
    let t = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    let c0 = lookup_table_a(t);
    textureStore(out_a, id.xy, vec4<f32>(log_h, 1.0));
    textureStore(out_b, id.xy, vec4<f32>(c0, 1.0));
}

// ---------------------------------------------------------------------------
// 第 19.3–19.4 节：统一 DIR 耦合剂效应 + 3×3 染料云物理颗粒
// ---------------------------------------------------------------------------

fn lowbias32(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

fn grain_u32(gx: u32, gy: u32, channel: u32, sample: u32) -> u32 {
    let base = lowbias32(gx ^ lowbias32(gy + GRAIN_ROW_SALT) ^ (channel * GRAIN_CHANNEL_MUL));
    return lowbias32(base + sample * GRAIN_SAMPLE_MUL) >> 8u;
}

fn grain_z(gx: u32, gy: u32, channel: u32) -> f32 {
    let s = f32(grain_u32(gx, gy, channel, 0u))
        + f32(grain_u32(gx, gy, channel, 1u))
        + f32(grain_u32(gx, gy, channel, 2u))
        + f32(grain_u32(gx, gy, channel, 3u));
    return SQRT_3 * (s * (1.0 / 16777216.0) - 2.0);
}

fn grain_correlated(gxy: vec2<u32>, channel: u32) -> f32 {
    let w = params.grain_weights;
    var acc = w.x * grain_z(gxy.x, gxy.y, channel);
    if w.y != 0.0 {
        let xm = gxy.x - 1u;
        let xp = gxy.x + 1u;
        let ym = gxy.y - 1u;
        let yp = gxy.y + 1u;
        acc = acc + w.y * (
            grain_z(xm, gxy.y, channel)
            + grain_z(xp, gxy.y, channel)
            + grain_z(gxy.x, ym, channel)
            + grain_z(gxy.x, yp, channel)
        );
        acc = acc + w.z * (
            grain_z(xm, ym, channel)
            + grain_z(xp, ym, channel)
            + grain_z(xm, yp, channel)
            + grain_z(xp, yp, channel)
        );
    }
    return acc;
}

@compute @workgroup_size(8, 8)
fn dir_and_grain(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c0 = textureLoad(tex_b, id.xy, 0).rgb;
    var c = c0;
    let s_dir = params.l1.z;
    if s_dir > 0.0 {
        let log_h = textureLoad(tex_a, id.xy, 0).rgb;
        let c_bar = convolve_v_tex_c(id.xy, size.y);
        let inhib = vec3<f32>(
            dot(params.dir_rows[0].xyz, c_bar),
            dot(params.dir_rows[1].xyz, c_bar),
            dot(params.dir_rows[2].xyz, c_bar),
        );
        let log_h_eff = log_h - inhib;
        let t = curve_taps(log_h_eff, params.raw_x0.xyz, params.raw_scale.xyz, CURVE_POINTS);
        let c_full = lookup_table_a(t);
        c = max(c0 + s_dir * (c_full - c0), vec3<f32>(0.0));
    }
    let grain_scale = params.l1.w;
    if grain_scale > 0.0 {
        let gxy = id.xy + params.tile_info.xy;
        let tg = curve_taps(c, vec3<f32>(0.0), params.gran_scale.xyz, GRANULARITY_POINTS);
        let sig = lookup_table_b(tg);
        let z = vec3<f32>(
            grain_correlated(gxy, 0u),
            grain_correlated(gxy, 1u),
            grain_correlated(gxy, 2u),
        );
        c = max(c + (grain_scale * sig) * z, vec3<f32>(0.0));
    }
    textureStore(out_a, id.xy, vec4<f32>(c, 1.0));
}
