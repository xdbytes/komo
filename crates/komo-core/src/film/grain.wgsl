// 成片域双尺度结构颗粒（D-50，规格 docs/specs/film-model.md 第 19.4 节，v2 定稿）。
// 四条印放路径（彩负光学 / 电影正片 / 底片直扫 / 反转片直扫 / 黑白相纸）统一复用本着色器。
// 两条固定管线（16×16 工作组，按入口隔离 var<workgroup> 数组以大幅降低 zero-init 与提升占用率）：
//   - grain_direct ：q_c <= 6.5，细核半宽 <= 4（24×24 = 4.6 KB），粗核半宽 <= 5（26×26 = 2.7 KB）
//   - grain_bspline：q_c > 6.5，细核半宽 <= 8（32×32 = 8.2 KB），粗核走预平滑三次 B 样条（17×17 = 1.2 KB）

struct GrainParams {
    // xy = 当前纹理左上角整图偏移 tile_origin，z = frame_seed，w = mono（0/1）
    info: vec4<u32>,
    // x = r_fine，y = r_coarse，z = coarse_is_bspline（0/1），w = 保留
    radii: vec4<u32>,
    // x = base_sigma（s_rough * ref_sigma_48），y = 1 / raw_envelope(luma_to_t(0.18))，
    // z = coarse_point_balance，w = s_rough
    amp: vec4<f32>,
    // x = pitch（B 样条粗格距 px），y = coarse_gain（target_pixel_gain / COARSE_BSPLINE_2D_RMS）
    coarse_grid: vec4<f32>,
    // 细核权重 weights[|i|].x（0..=8），粗直接核权重 weights[|i|].y（0..=5）
    weights: array<vec4<f32>, 9>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: GrainParams;

const GRAIN_ROW_SALT: u32 = 0x632be5abu;
const GRAIN_CH_MUL: u32 = 0x9e3779b9u;
const GRAIN_LAYER_MUL: u32 = 0x85ebca6bu;
const GRAIN_FRAME_MUL: u32 = 0xc2b2ae35u;
const GRAIN_FRAME_SALT: u32 = 0x27d4eb2du;

const GRAIN_SUM_MEAN: f32 = 510.0;
const GRAIN_SUM_SCALE: f32 = 0.006765875086793228; // 1 / sqrt(21845)

const CIE_EPSILON: f32 = 0.008856451679035631; // 216 / 24389
const CIE_KAPPA: f32 = 9.032962962962963;      // 24389 / 2700

const BLACK_GUARD_T: f32 = 0.07;
const HI_POWER_P: f32 = 3.8;
const HI_POWER_Q: f32 = 2.0;
const SHADOW_BOOST: f32 = 0.32;
const SHADOW_CENTER: f32 = 0.20;
const SHADOW_WIDTH: f32 = 0.14;
const COARSE_MAX_WEIGHT: f32 = 0.56;
const COARSE_FADE_LO: f32 = 0.14;
const COARSE_FADE_HI: f32 = 0.78;
const CHROMA_SHADOW: f32 = 0.09;
const CHROMA_MID: f32 = 0.20;
const CHROMA_ROUGH_DAMP: f32 = 0.28;
const SAT_GUARD_SCALE: f32 = 0.035;

// 按入口隔离工作组内存（各入口仅引用自己的一对数组，避免 grain_direct 承担 grain_bspline 的 32×32 数组）：
//   - direct : 24×24 vec2<u32> (4.6 KB) + 26×26 f32 (2.7 KB) = 7.3 KB / 256 px
//   - bspline: 32×32 vec2<u32> (8.2 KB) + 17×17 f32 (1.2 KB) = 9.4 KB / 256 px（远低于 WebGPU 16 KB 下限）
var<workgroup> fine_tile_d: array<vec2<u32>, 576>;
var<workgroup> coarse_tile_d: array<f32, 676>;
var<workgroup> fine_tile_b: array<vec2<u32>, 1024>;
var<workgroup> coarse_tile_b: array<f32, 289>;

fn lowbias32(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

fn byte_sum(word: u32) -> u32 {
    let pairs = (word & 0x00ff00ffu) + ((word >> 8u) & 0x00ff00ffu);
    return (pairs & 0xffffu) + (pairs >> 16u);
}

fn hash_base(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> u32 {
    var h = gx ^ lowbias32(gy + GRAIN_ROW_SALT) ^ lowbias32(layer_salt * GRAIN_LAYER_MUL);
    if frame_seed != 0u {
        h = h ^ lowbias32(frame_seed * GRAIN_FRAME_MUL + GRAIN_FRAME_SALT);
    }
    return lowbias32(h);
}

fn hash_sums4(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> vec4<u32> {
    let base = hash_base(gx, gy, layer_salt, frame_seed);
    return vec4<u32>(
        byte_sum(lowbias32(base)),
        byte_sum(lowbias32(base + GRAIN_CH_MUL)),
        byte_sum(lowbias32(base + 2u * GRAIN_CH_MUL)),
        byte_sum(lowbias32(base + 3u * GRAIN_CH_MUL)),
    );
}

fn hash_sum1(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> u32 {
    return byte_sum(lowbias32(hash_base(gx, gy, layer_salt, frame_seed)));
}

fn hash_z1(gx: u32, gy: u32, layer_salt: u32, frame_seed: u32) -> f32 {
    return (f32(hash_sum1(gx, gy, layer_salt, frame_seed)) - GRAIN_SUM_MEAN) * GRAIN_SUM_SCALE;
}

fn pack_sums4(s: vec4<u32>) -> vec2<u32> {
    return vec2<u32>(s.x | (s.y << 10u) | (s.z << 20u), s.w);
}

fn unpack_fine_z_d(i: u32) -> vec4<f32> {
    let v = fine_tile_d[i];
    let s = vec4<u32>(v.x & 1023u, (v.x >> 10u) & 1023u, v.x >> 20u, v.y);
    return vec4<f32>(s) - GRAIN_SUM_MEAN;
}

fn unpack_fine_z_b(i: u32) -> vec4<f32> {
    let v = fine_tile_b[i];
    let s = vec4<u32>(v.x & 1023u, (v.x >> 10u) & 1023u, v.x >> 20u, v.y);
    return vec4<f32>(s) - GRAIN_SUM_MEAN;
}

fn fill_fine_tile_d(group: vec2<u32>, index: u32, r_f: u32) {
    let side = 16u + 2u * r_f;
    let start = group + params.info.xy - vec2<u32>(r_f);
    let total = side * side;
    for (var i = index; i < total; i = i + 256u) {
        let s = hash_sums4(start.x + (i % side), start.y + (i / side), 0u, params.info.z);
        fine_tile_d[i] = pack_sums4(s);
    }
}

fn fill_fine_tile_b(group: vec2<u32>, index: u32, r_f: u32) {
    let side = 16u + 2u * r_f;
    let start = group + params.info.xy - vec2<u32>(r_f);
    let total = side * side;
    for (var i = index; i < total; i = i + 256u) {
        let s = hash_sums4(start.x + (i % side), start.y + (i / side), 0u, params.info.z);
        fine_tile_b[i] = pack_sums4(s);
    }
}

fn eval_fine_kernel_d(local: vec2<u32>, r_f: u32) -> vec4<f32> {
    let side = 16u + 2u * r_f;
    var acc = vec4<f32>(0.0);
    for (var j = 0u; j <= 2u * r_f; j = j + 1u) {
        let center = (local.y + j) * side + local.x + r_f;
        var row = params.weights[0].x * unpack_fine_z_d(center);
        for (var i = 1u; i <= r_f; i = i + 1u) {
            row = row + params.weights[i].x * (unpack_fine_z_d(center - i) + unpack_fine_z_d(center + i));
        }
        let d = select(r_f - j, j - r_f, j > r_f);
        acc = acc + params.weights[d].x * row;
    }
    return GRAIN_SUM_SCALE * acc;
}

fn eval_fine_kernel_b(local: vec2<u32>, r_f: u32) -> vec4<f32> {
    let side = 16u + 2u * r_f;
    var acc = vec4<f32>(0.0);
    for (var j = 0u; j <= 2u * r_f; j = j + 1u) {
        let center = (local.y + j) * side + local.x + r_f;
        var row = params.weights[0].x * unpack_fine_z_b(center);
        for (var i = 1u; i <= r_f; i = i + 1u) {
            row = row + params.weights[i].x * (unpack_fine_z_b(center - i) + unpack_fine_z_b(center + i));
        }
        let d = select(r_f - j, j - r_f, j > r_f);
        acc = acc + params.weights[d].x * row;
    }
    return GRAIN_SUM_SCALE * acc;
}

fn fill_coarse_direct_tile(group: vec2<u32>, index: u32, r_c: u32) {
    let side = 16u + 2u * r_c;
    let start = group + params.info.xy - vec2<u32>(r_c);
    let total = side * side;
    for (var i = index; i < total; i = i + 256u) {
        coarse_tile_d[i] = hash_z1(start.x + (i % side), start.y + (i / side), 1u, params.info.z);
    }
}

fn eval_coarse_direct(local: vec2<u32>, r_c: u32) -> f32 {
    let side = 16u + 2u * r_c;
    var acc = 0.0;
    for (var j = 0u; j <= 2u * r_c; j = j + 1u) {
        let center = (local.y + j) * side + local.x + r_c;
        var row = params.weights[0].y * coarse_tile_d[center];
        for (var i = 1u; i <= r_c; i = i + 1u) {
            row = row + params.weights[i].y * (coarse_tile_d[center - i] + coarse_tile_d[center + i]);
        }
        let d = select(r_c - j, j - r_c, j > r_c);
        acc = acc + params.weights[d].y * row;
    }
    return acc;
}

fn bspline3(u: f32) -> f32 {
    let a = abs(u);
    if a < 1.0 {
        return (2.0 / 3.0) - a * a + 0.5 * a * a * a;
    }
    if a < 2.0 {
        let t = 2.0 - a;
        return t * t * t / 6.0;
    }
    return 0.0;
}

fn smoothed_bspline3(u: f32) -> f32 {
    return 0.25 * bspline3(u + 1.0) + 0.5 * bspline3(u) + 0.25 * bspline3(u - 1.0);
}

// pitch > 1.808 时，16 像素跨度的粗格索引宽度最多 15，取 17 留 2 格安全余量。
const COARSE_BSPLINE_SIDE: u32 = 17u;

fn fill_coarse_bspline_tile(group: vec2<u32>, index: u32) -> vec2<i32> {
    let g0 = group + params.info.xy;
    let pitch = params.coarse_grid.x;
    let base_ix = i32(floor((f32(g0.x) + 0.5) / pitch)) - 2;
    let base_iy = i32(floor((f32(g0.y) + 0.5) / pitch)) - 2;
    let total = COARSE_BSPLINE_SIDE * COARSE_BSPLINE_SIDE;
    for (var i = index; i < total; i = i + 256u) {
        let dx = i32(i % COARSE_BSPLINE_SIDE);
        let dy = i32(i / COARSE_BSPLINE_SIDE);
        coarse_tile_b[i] = hash_z1(
            bitcast<u32>(base_ix + dx),
            bitcast<u32>(base_iy + dy),
            1u,
            params.info.z,
        );
    }
    return vec2<i32>(base_ix, base_iy);
}

fn eval_coarse_bspline(gxy: vec2<u32>, base_i: vec2<i32>) -> f32 {
    let pitch = params.coarse_grid.x;
    let ux = (f32(gxy.x) + 0.5) / pitch;
    let uy = (f32(gxy.y) + 0.5) / pitch;
    let ix = i32(floor(ux));
    let iy = i32(floor(uy));
    let fx = ux - f32(ix);
    let fy = uy - f32(iy);
    let ox = clamp(ix - 2 - base_i.x, 0, i32(COARSE_BSPLINE_SIDE) - 6);
    let oy = clamp(iy - 2 - base_i.y, 0, i32(COARSE_BSPLINE_SIDE) - 6);

    var wx: array<f32, 6>;
    var wy: array<f32, 6>;
    for (var k = 0u; k < 6u; k = k + 1u) {
        let off = f32(k) - 2.0;
        wx[k] = smoothed_bspline3(fx - off);
        wy[k] = smoothed_bspline3(fy - off);
    }
    var acc = 0.0;
    for (var j = 0u; j < 6u; j = j + 1u) {
        let row_base = u32(oy + i32(j)) * COARSE_BSPLINE_SIDE + u32(ox);
        var row_acc = 0.0;
        for (var i = 0u; i < 6u; i = i + 1u) {
            row_acc = row_acc + wx[i] * coarse_tile_b[row_base + i];
        }
        acc = acc + wy[j] * row_acc;
    }
    return params.coarse_grid.y * acc;
}

fn rec2020_luma(rgb: vec3<f32>) -> f32 {
    return 0.2627 * rgb.x + 0.6780 * rgb.y + 0.0593 * rgb.z;
}

fn luma_to_t(y: f32) -> f32 {
    let yc = clamp(y, 0.0, 1.0);
    if yc <= CIE_EPSILON {
        return CIE_KAPPA * yc;
    }
    return 1.16 * pow(yc, 1.0 / 3.0) - 0.16;
}

fn t_to_luma(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t <= 0.08 {
        return t / CIE_KAPPA;
    }
    let f = (t + 0.16) / 1.16;
    return f * f * f;
}

fn dluma_dt(t: f32) -> f32 {
    if t <= 0.08 {
        return 1.0 / CIE_KAPPA;
    }
    let f = (t + 0.16) / 1.16;
    return (3.0 / 1.16) * f * f;
}

fn tonal_envelope(t_in: f32) -> f32 {
    if t_in <= 0.0 || t_in >= 1.0 {
        return 0.0;
    }
    let w_blk = smoothstep(0.0, BLACK_GUARD_T, t_in);
    let hi_base = max(1.0 - pow(t_in, HI_POWER_P), 0.0);
    let w_hi = hi_base * hi_base;
    let ds = (t_in - SHADOW_CENTER) / SHADOW_WIDTH;
    let w_sh = 1.0 + SHADOW_BOOST * exp(-ds * ds);
    return w_blk * w_hi * w_sh * params.amp.y;
}

fn apply_grain_pixel(rgb: vec3<f32>, zf: vec4<f32>, zc: f32) -> vec3<f32> {
    let y = rec2020_luma(rgb);
    if !(y > 0.0) {
        return rgb;
    }
    let yc = clamp(y, 0.0, 1.0);
    let t = luma_to_t(yc);
    let env = tonal_envelope(t);
    if env <= 0.0 {
        return rgb;
    }
    let sigma = params.amp.x * env;

    // 1. 亮度骨架：双尺度单点对比度均衡混合
    let alpha_l = COARSE_MAX_WEIGHT * (1.0 - smoothstep(COARSE_FADE_LO, COARSE_FADE_HI, t));
    let wl_f = sqrt(1.0 - alpha_l);
    let wl_c = sqrt(alpha_l) * params.amp.z;
    let g_l = wl_f * zf.x + wl_c * zc;

    let t_new = clamp(t + sigma * g_l, 0.0, 1.5);
    let y_new = t_to_luma(t_new);
    let scale_l = select(1.0, y_new / yc, yc > 1e-7);
    let x1 = rgb * scale_l;

    if params.info.w != 0u {
        return x1;
    }

    // 2. 彩色有机色度：严格仅取细尺度染料云，高粗糙度温和收敛 + 高饱和单通道保护
    let u_c = smoothstep(0.14, 0.48, t);
    let rho_base = CHROMA_SHADOW + (CHROMA_MID - CHROMA_SHADOW) * u_c;
    let rho_c = rho_base / (1.0 + CHROMA_ROUGH_DAMP * max(params.amp.w - 1.0, 0.0));
    let raw_c = zf.yzw;
    let dc = raw_c - vec3<f32>(rec2020_luma(raw_c));
    let min_ch = min(x1.x, min(x1.y, x1.z));
    let sat_guard = smoothstep(0.0, SAT_GUARD_SCALE * max(y_new, 1e-5), min_ch);
    let chroma_scale = sigma * rho_c * sat_guard * dluma_dt(min(t_new, 1.0));
    return max(x1 + chroma_scale * dc, vec3<f32>(0.0));
}

@compute @workgroup_size(16, 16)
fn grain_direct(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let group = id.xy - local.xy;
    fill_fine_tile_d(group, index, params.radii.x);
    fill_coarse_direct_tile(group, index, params.radii.y);
    workgroupBarrier();

    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let src = textureLoad(src_tex, id.xy, 0);
    let zf = eval_fine_kernel_d(local.xy, params.radii.x);
    let zc = eval_coarse_direct(local.xy, params.radii.y);
    textureStore(dst_tex, id.xy, vec4<f32>(apply_grain_pixel(src.rgb, zf, zc), src.a));
}

@compute @workgroup_size(16, 16)
fn grain_bspline(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let group = id.xy - local.xy;
    fill_fine_tile_b(group, index, params.radii.x);
    let base_i = fill_coarse_bspline_tile(group, index);
    workgroupBarrier();

    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let src = textureLoad(src_tex, id.xy, 0);
    let zf = eval_fine_kernel_b(local.xy, params.radii.x);
    let zc = eval_coarse_bspline(id.xy + params.info.xy, base_i);
    textureStore(dst_tex, id.xy, vec4<f32>(apply_grain_pixel(src.rgb, zf, zc), src.a));
}
