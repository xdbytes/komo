// 负片环节（M4 + Phase 2）：
//   N1 (l1_linear)        : 工作空间线性 RGB → 入片前白平衡 → L1 线性有效曝光 E（rgba32float，.w 含第 4 青感层）
//   N_hal (halation_source): 光晕网格上的面积平均线性 RGB → 单次 L1 → 高光软阈值 ψ → 光晕源 S（随后径向扩散成 H）
//   N2-V (scatter_blend_c0): 乳剂散射垂直卷积 + 大半径光晕只加溢出 + lg H + 非线性竞争释放 r_local
//   N3 (dir_and_grain、dir_up_and_grain) : DIR 化学扩散的最后一步 + 解耦前向中性补偿 +
//                             像素相关核颗粒（整数哈希 + 可分离相关核，工作组共享内存）
//
// 规格：docs/specs/film-model.md 第 4、11、19、24、27 节；f64 参考实现：reference.rs、spatial.rs。

struct NegativeParams {
    // x：2^ev；y：lgH_ref − lg 0.18（第 4 青感层用；三层用 log_h_offset）；z：DIR 强度倍率 s_dir；
    // w：颗粒强度倍率 s_grain。
    l1: vec4<f32>,
    // 中灰染料量曲线 C_gray：x = x0，y = (4095) / (x1 - x0)，z = is_reversal（反转片 1，负片 0），w = dir_gamma。
    curve: vec4<f32>,
    // xyz = 1 / c_max[j]；w = has_donor（启用第 4 青感层为 1，否则 0）。
    inv_cmax: vec4<f32>,
    // xyz = dir_kappa[j]；w = donor_kappa。
    dir_kappa: vec4<f32>,
    // 光晕叠加增益 g(u) · c_ref,k（xyz，第 19.2 节）；w > 0.5 表示启用光晕。
    hal_weight: vec4<f32>,
    // 3×3 DIR 抑制矩阵 A（.xyz）与第 4 捐助层权重 B_j（.w），按行存。
    dir_rows: array<vec4<f32>, 3>,
    // 颗粒度查找表各层比例 (255) / max_density[k]（xyz）。
    gran_scale: vec4<f32>,
    // xy = 当前纹理左上角在整幅渲染图中的全局偏移 tile_origin，zw = 整幅渲染尺寸 full_size。
    tile_info: vec4<u32>,
    // 黑白负片（第 22.2、22.6 节）：x = 这种镜头滤镜的曝光表从第几个分表起，y = 1 时单色颗粒。
    // 彩色胶片都是 0。
    bw: vec4<u32>,
    // 第 27.1 节：入片前白平衡 M_WB 逐行（.xyz）；wb_rows[0].w > 0.5 时才做，否则原样（逐位恒等）。
    wb_rows: array<vec4<f32>, 3>,
    // 第 21.1 节：三层各自的 lg H 偏移 lgH_ref + δ_k − lg 0.18（.xyz，反转片三层锚点；负片、黑白三层都等于
    // l1.y）；w 不用。第 4 青感层用 l1.y。
    log_h_offset: vec4<f32>,
}

struct ConvolveParams {
    radii: vec4<u32>,
    weights: array<vec4<f32>, 65>,
}

// DIR 低分辨率格子（第 19.3 节，和 spatial.wgsl 的一样）。
struct DirParams {
    shape: vec4<u32>,
    grid: vec4<i32>,
    origin: vec4<i32>,
    decimation: array<vec4<f32>, 32>,
    interpolation: array<vec4<f32>, 8>,
}

// 颗粒的相关核（第 19.4 节）。
struct GrainParams {
    // 一维核，weights[|i|].x；二维核是 k_i k_j。
    weights: array<vec4<f32>, 9>,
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
@group(0) @binding(11) var<uniform> grain: GrainParams;
@group(0) @binding(12) var<uniform> dir: DirParams;

const ALPHA0: f32 = 0.1;
const EXPOSURE_SIZE: u32 = 65u;
const MIN_EXPOSURE: f32 = 1e-10;
const CURVE_POINTS: u32 = 4096u;
const GRANULARITY_POINTS: u32 = 256u;
const MAX_KERNEL_RADIUS: u32 = 64u;
const LOG10_2: f32 = 0.30102999566398120;

const GRAIN_ROW_SALT: u32 = 0x632be5abu;
const GRAIN_CHANNEL_MUL: u32 = 0x9e3779b9u;
// 4 个字节之和的均值，和 1 / √(4 · (256² − 1) / 12) = 1 / √21845。
const GRAIN_SUM_MEAN: f32 = 510.0;
const GRAIN_SUM_SCALE: f32 = 0.006765875086793228;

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

fn exposure_lookup(table: u32, u: f32, v: f32) -> vec4<f32> {
    let last = f32(EXPOSURE_SIZE - 1u);
    let ga = clamp(u * last, 0.0, last);
    let gb = clamp(v * last, 0.0, last);
    let a = min(u32(floor(ga)), EXPOSURE_SIZE - 2u);
    let b = min(u32(floor(gb)), EXPOSURE_SIZE - 2u);
    let fa = ga - f32(a);
    let fb = gb - f32(b);
    let row = ((params.bw.x + table) * EXPOSURE_SIZE + b) * EXPOSURE_SIZE + a;
    let n00 = table_a[row];
    let n10 = table_a[row + 1u];
    let n01 = table_a[row + EXPOSURE_SIZE];
    let n11 = table_a[row + EXPOSURE_SIZE + 1u];
    return (n00 * (1.0 - fa) + n10 * fa) * (1.0 - fb) + (n01 * (1.0 - fa) + n11 * fa) * fb;
}

// 规格 27.1：x ← M_WB x（黑白负片、色温色调都是 0 时不做）。
fn apply_wb(x: vec3<f32>) -> vec3<f32> {
    if params.wb_rows[0].w < 0.5 {
        return x;
    }
    return vec3<f32>(
        dot(params.wb_rows[0].xyz, x),
        dot(params.wb_rows[1].xyz, x),
        dot(params.wb_rows[2].xyz, x),
    );
}

fn linear_exposure(x: vec3<f32>) -> vec4<f32> {
    var e = vec4<f32>(0.0);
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
    let x = apply_wb(textureLoad(tex_a, id.xy, 0).rgb);
    textureStore(out_a, id.xy, linear_exposure(x));
}

// ---------------------------------------------------------------------------
// 第 19.2 节：光晕源。tex_a 是输入转换面积平均到光晕网格（≤ 512 px）的线性 Rec.2020 RGB；
// 写 out_a.x = S（另两个分量 0），随后 spatial.wgsl 的三级高斯把它扩散成 H。
// ---------------------------------------------------------------------------

// 高光软阈值 ψ 的两个常数（spatial.rs 的 HALATION_THRESHOLD、HALATION_SCALE，测试逐位核对）。
const HALATION_THRESHOLD: f32 = 0.48;
const HALATION_SCALE: f32 = 0.38;

// 规格 19.2：单段光滑 ψ(v) = ln(1 + t³ / (t² + 1))，t = max(v − E_thr, 0) / w。
fn halation_psi(v: f32) -> f32 {
    if v <= HALATION_THRESHOLD {
        return 0.0;
    }
    let t = (v - HALATION_THRESHOLD) / HALATION_SCALE;
    let t2 = t * t;
    return log(1.0 + t * (t2 / (t2 + 1.0)));
}

@compute @workgroup_size(8, 8)
fn halation_source(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let rgb = textureLoad(tex_a, id.xy, 0).rgb;
    let e_r = linear_exposure(apply_wb(rgb)).x;
    textureStore(out_a, id.xy, vec4<f32>(halation_psi(e_r), 0.0, 0.0, 1.0));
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

fn lookup_table_a_offset(t: CurveTaps, base: u32) -> vec3<f32> {
    let ix = base + t.index.x;
    let iy = base + t.index.y;
    let iz = base + t.index.z;
    return vec3<f32>(
        table_a[ix].x * (1.0 - t.fraction.x) + table_a[ix + 1u].x * t.fraction.x,
        table_a[iy].y * (1.0 - t.fraction.y) + table_a[iy + 1u].y * t.fraction.y,
        table_a[iz].z * (1.0 - t.fraction.z) + table_a[iz + 1u].z * t.fraction.z,
    );
}

fn lookup_table_a(t: CurveTaps) -> vec3<f32> {
    return lookup_table_a_offset(t, 0u);
}

fn lookup_table_a_green(x: f32) -> f32 {
    let last = f32(CURVE_POINTS - 1u);
    let g = clamp((x - params.curve.x) * params.curve.y, 0.0, last);
    let i = min(u32(floor(g)), CURVE_POINTS - 2u);
    let f = g - f32(i);
    return table_a[i].y * (1.0 - f) + table_a[i + 1u].y * f;
}

fn hill_release_1(a_in: f32, kappa: f32, gamma_r: f32) -> f32 {
    let a = clamp(a_in, 0.0, 1.0);
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    if abs(gamma_r - 1.0) <= 1e-6 {
        return a / (a + kappa * (1.0 - a));
    }
    let ag = pow(a, gamma_r);
    let bg = pow(1.0 - a, gamma_r);
    return ag / (ag + kappa * bg);
}

fn lookup_table_b(t: CurveTaps) -> vec3<f32> {
    return vec3<f32>(
        table_b[t.index.x].x * (1.0 - t.fraction.x) + table_b[t.index.x + 1u].x * t.fraction.x,
        table_b[t.index.y].y * (1.0 - t.fraction.y) + table_b[t.index.y + 1u].y * t.fraction.y,
        table_b[t.index.z].z * (1.0 - t.fraction.z) + table_b[t.index.z + 1u].z * t.fraction.z,
    );
}

fn convolve_v_tex_a(xy: vec2<u32>, height: u32) -> vec4<f32> {
    let max_y = i32(height) - 1;
    let x = i32(xy.x);
    let y = i32(xy.y);
    let max_r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    var acc = conv.weights[0] * textureLoad(tex_a, vec2<i32>(x, y), 0);
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(tex_a, vec2<i32>(x, clamp(y - d, 0, max_y)), 0);
        let b = textureLoad(tex_a, vec2<i32>(x, clamp(y + d, 0, max_y)), 0);
        acc = acc + conv.weights[d] * (a + b);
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

// 规格 19.2：中心对齐双线性采样光晕低频图（clamp-to-edge；H 在 .x）。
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
    let e4 = convolve_v_tex_a(id.xy, size.y);
    var e = e4.xyz;
    if params.hal_weight.w > 0.5 {
        // 规格 19.2：只加溢出 E′_k = E_scat,k + g c_ref,k max(H − ψ(E_scat,R), 0)。
        let hal = sample_halation(id.xy + params.tile_info.xy).x;
        e = e + params.hal_weight.xyz * max(hal - halation_psi(e.x), 0.0);
    }
    let log_h = lg(max(e, vec3<f32>(MIN_EXPOSURE))) + params.log_h_offset.xyz;
    let has_donor = params.inv_cmax.w > 0.5;
    let log_h_cl = select(0.0, log2(max(e4.w, MIN_EXPOSURE)) * LOG10_2 + params.l1.y, has_donor);
    let t = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    let c0 = lookup_table_a(t);
    let frac = clamp(c0 * params.inv_cmax.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
    let a = select(frac, vec3<f32>(1.0) - frac, params.curve.z > 0.5);
    let gamma_r = params.curve.w;
    let r_local = vec3<f32>(
        hill_release_1(a.x, params.dir_kappa.x, gamma_r),
        hill_release_1(a.y, params.dir_kappa.y, gamma_r),
        hill_release_1(a.z, params.dir_kappa.z, gamma_r),
    );
    var r_cl = 0.0;
    if has_donor {
        let cg = lookup_table_a_green(log_h_cl);
        let a_cl = clamp(cg * params.inv_cmax.y, 0.0, 1.0);
        r_cl = hill_release_1(a_cl, params.dir_kappa.w, gamma_r);
    }
    textureStore(out_a, id.xy, vec4<f32>(log_h, log_h_cl));
    textureStore(out_b, id.xy, vec4<f32>(r_local, r_cl));
}

// ---------------------------------------------------------------------------
// 第 19.4 节：物理颗粒的噪声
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

fn byte_sum(word: u32) -> u32 {
    let pairs = (word & 0x00ff00ffu) + ((word >> 8u) & 0x00ff00ffu);
    return (pairs & 0xffffu) + (pairs >> 16u);
}

// 一个像素三个通道的 4 字节之和（纯整数）。
fn grain_sums(g: vec2<u32>) -> vec3<u32> {
    let base = lowbias32(g.x ^ lowbias32(g.y + GRAIN_ROW_SALT));
    return vec3<u32>(
        byte_sum(lowbias32(base)),
        byte_sum(lowbias32(base + GRAIN_CHANNEL_MUL)),
        byte_sum(lowbias32(base + 2u * GRAIN_CHANNEL_MUL)),
    );
}

// 核半宽 R 和一个工作组要的样数 (8 + 2 R)²，建管线时给定：工作组共享内存只占用得着的那么多
// （占多了，同时能跑的工作组就少）。
override GRAIN_RADIUS: u32 = 1u;
override GRAIN_SAMPLES: u32 = 100u;

// 一个 8 × 8 工作组自己和周围 R 圈的 4 字节之和，三个通道各 10 位（不超过 1020）。
var<workgroup> grain_noise: array<u32, GRAIN_SAMPLES>;

// `group` 是工作组左上角在纹理里的坐标；每个调用算下标同余的那几个。整图坐标按 u32 回绕。
fn fill_grain_noise(group: vec2<u32>, index: u32) {
    let side = 8u + 2u * GRAIN_RADIUS;
    let start = group + params.tile_info.xy - vec2<u32>(GRAIN_RADIUS);
    for (var i = index; i < side * side; i = i + 64u) {
        let s = grain_sums(start + vec2<u32>(i % side, i / side));
        grain_noise[i] = s.x | (s.y << 10u) | (s.z << 20u);
    }
}

// 下标 i 的 S − 510。
fn grain_sample(i: u32) -> vec3<f32> {
    let v = grain_noise[i];
    return vec3<f32>(vec3<u32>(v & 1023u, (v >> 10u) & 1023u, v >> 20u)) - GRAIN_SUM_MEAN;
}

fn grain_field(local: vec2<u32>) -> vec3<f32> {
    let side = 8u + 2u * GRAIN_RADIUS;
    var acc = vec3<f32>(0.0);
    for (var j = 0u; j <= 2u * GRAIN_RADIUS; j = j + 1u) {
        let center = (local.y + j) * side + local.x + GRAIN_RADIUS;
        var row = grain.weights[0].x * grain_sample(center);
        for (var i = 1u; i <= GRAIN_RADIUS; i = i + 1u) {
            row = row + grain.weights[i].x * (grain_sample(center - i) + grain_sample(center + i));
        }
        let d = select(GRAIN_RADIUS - j, j - GRAIN_RADIUS, j > GRAIN_RADIUS);
        acc = acc + grain.weights[d].x * row;
    }
    return GRAIN_SUM_SCALE * acc;
}

// ---------------------------------------------------------------------------
// 第 19.3–19.4 节：统一 DIR 耦合剂效应 + 物理颗粒
// ---------------------------------------------------------------------------

// DIR 的非线性解耦抑制与前向中性补偿（规格第 24.2、24.3 节）：对角项用化学扩散后的 r̄_j，
// 非对角层间项与第 4 捐助层用局域 r_local / r_CL；table_a[0..4096] = C_gray，[4096..8192] = N_j。
fn develop(xy: vec2<u32>, r_all: vec4<f32>, r_bar: vec3<f32>) -> vec3<f32> {
    let log_h = textureLoad(tex_a, xy, 0).rgb;
    let t_in = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    let n_comp = lookup_table_a_offset(t_in, CURVE_POINTS);
    let inhib = vec3<f32>(
        dot(params.dir_rows[0], vec4<f32>(r_bar.x, r_all.y, r_all.z, r_all.w)),
        dot(params.dir_rows[1], vec4<f32>(r_all.x, r_bar.y, r_all.z, r_all.w)),
        dot(params.dir_rows[2], vec4<f32>(r_all.x, r_all.y, r_bar.z, r_all.w)),
    );
    let log_h_eff = log_h - params.l1.z * (inhib - n_comp);
    let t_eff = curve_taps(log_h_eff, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    return lookup_table_a(t_eff);
}

fn add_grain(c: vec3<f32>, local: vec2<u32>) -> vec3<f32> {
    let tg = curve_taps(c, vec3<f32>(0.0), params.gran_scale.xyz, GRANULARITY_POINTS);
    var z = grain_field(local);
    // 第 22.6 节：黑白负片三个通道都用第 0 个通道的噪声（单色颗粒，零彩噪）。
    if params.bw.y != 0u {
        z = vec3<f32>(z.x);
    }
    // 第 19.4 节（P0-5）：低密度 C¹ 防截断偏置包络，grain.weights[0].y 存放 GrainKernel::gain()。
    let sigma = params.l1.w * lookup_table_b(tg);
    let sigma_px = sigma * grain.weights[0].y;
    let u = clamp(c / max(3.0 * sigma_px, vec3<f32>(1e-12)), vec3<f32>(0.0), vec3<f32>(1.0));
    let env = u * u * (vec3<f32>(3.0) - 2.0 * u);
    return max(c + (env * sigma) * z, vec3<f32>(0.0));
}

// DIR 直接卷积：tex_c 是横向的一遍。
@compute @workgroup_size(8, 8)
fn dir_and_grain(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if params.l1.w > 0.0 {
        fill_grain_noise(id.xy - local.xy, index);
    }
    workgroupBarrier();
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    var c: vec3<f32>;
    if params.l1.z > 0.0 {
        let r_all = textureLoad(tex_b, id.xy, 0);
        c = develop(id.xy, r_all, convolve_v_tex_c(id.xy, size.y));
    } else {
        let log_h = textureLoad(tex_a, id.xy, 0).rgb;
        let t = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
        c = lookup_table_a(t);
    }
    if params.l1.w > 0.0 {
        c = add_grain(c, local.xy);
    }
    textureStore(out_a, id.xy, vec4<f32>(c, 1.0));
}

// 第 19.3 节：低分辨率格子的横向插值，tex_c 是竖向插值好的。
fn interpolate_h_tex_c(xy: vec2<u32>) -> vec3<f32> {
    let m = i32(dir.shape.x);
    let g = i32(xy.x) + dir.origin.x;
    let cell = g / m;
    let phase = g - cell * m;
    let i = cell + select(-1, -2, 2 * phase < m - 1) - dir.grid.x;
    let w = dir.interpolation[phase];
    let y = i32(xy.y);
    return w.x * textureLoad(tex_c, vec2<i32>(i, y), 0).rgb
        + w.y * textureLoad(tex_c, vec2<i32>(i + 1, y), 0).rgb
        + w.z * textureLoad(tex_c, vec2<i32>(i + 2, y), 0).rgb
        + w.w * textureLoad(tex_c, vec2<i32>(i + 3, y), 0).rgb;
}

// DIR 走低分辨率格子：tex_c 是竖向插值好的格子。
@compute @workgroup_size(8, 8)
fn dir_up_and_grain(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if params.l1.w > 0.0 {
        fill_grain_noise(id.xy - local.xy, index);
    }
    workgroupBarrier();
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let r_all = textureLoad(tex_b, id.xy, 0);
    var c = develop(id.xy, r_all, interpolate_h_tex_c(id.xy));
    if params.l1.w > 0.0 {
        c = add_grain(c, local.xy);
    }
    textureStore(out_a, id.xy, vec4<f32>(c, 1.0));
}
