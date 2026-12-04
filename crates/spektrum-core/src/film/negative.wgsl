// 负片环节（M4 + Phase 2 + Phase 4A）：
//   N1 (l1_linear)        : 工作空间线性 RGB → 入片前白平衡 → L1 线性有效曝光 E（rgba32float，.w 含第 4 青感层）
//   N_hal (halation_source): 光晕网格上的两组统计 → 两组各走一次 L1 → 高光软阈值 ψ → 光晕源 S（随后径向扩散成 H）
//   N2-V (scatter_blend_c0): 乳剂散射垂直卷积 + 大半径光晕只加溢出 + lg H + 非线性竞争释放 r_local
//   N3 (dir_and_grain、dir_up_and_grain) : DIR 化学扩散的最后一步 + 解耦前向中性补偿 +
//                             物理毫米坐标晶体 / 染料云 Q14 i32 SAT 颗粒（3 层 D4 单纯形无缝拼接）
//
// 规格：docs/specs/film-model.md 第 4、11、19、24、26、27 节；f64 参考实现：reference.rs、spatial.rs、grain.rs。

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

// Phase 4A 物理瓦片 SAT 颗粒参数（规格第 26.4 节）。
struct GrainTileParams {
    // x = pt (pixel_um / texel_um)，y = pixel_gain（供低密度 P0-5 包络定宽），z = 1 / baked_step，w = 保留。
    scale: vec4<f32>,
    // x = tile_channels（1 或 3），y = baked_mask (baked_size - 1)，zw = 保留。
    flags: vec4<u32>,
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
@group(0) @binding(11) var<uniform> grain: GrainTileParams;
@group(0) @binding(12) var<uniform> dir: DirParams;
// 预烘焙颗粒（规格第 26.4 节）：R32Uint，第 tile_ch * 16 + l 层每个纹元存 pack2x16float(B[l], B[l+1])。
@group(0) @binding(13) var grain_baked: texture_2d_array<u32>;
@group(0) @binding(14) var<storage, read> grain_meta: array<vec4<f32>>;

const ALPHA0: f32 = 0.1;
const EXPOSURE_SIZE: u32 = 65u;
const MIN_EXPOSURE: f32 = 1e-10;
const CURVE_POINTS: u32 = 4096u;
const GRANULARITY_POINTS: u32 = 256u;
const MAX_KERNEL_RADIUS: u32 = 64u;
const LOG10_2: f32 = 0.30102999566398120;
const LN_10: f32 = 2.302585092994046;

const GRAIN_TILE_SIZE: u32 = 256u;
const GRAIN_LEVELS: u32 = 17u;
// 预烘焙纹理每通道层数（grain.rs `GRAIN_BAKED_LAYERS`）。
const GRAIN_BAKED_LAYERS: u32 = 16u;
const GRAIN_SIMPLEX_SCALE: f32 = 156.7673435381234;
const GRAIN_SIMPLEX_K1: f32 = 0.36602540378443865;
const GRAIN_MIN_TRANSMITTANCE: f32 = 0.05;
const GRAIN_CRYSTAL_SALT: u32 = 0x632be5abu;
const GRAIN_CHANNEL_MUL: u32 = 0x9e3779b9u;
const GRAIN_VERTEX_SALT: u32 = 0x517cc1b7u;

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

// 曝光表上双线性插值的左下节点 row 和两个权重（第 4.1 节；table 是 3 × 65² 里的第几张分表）。
struct ExposureTap {
    row: u32,
    fa: f32,
    fb: f32,
}

fn exposure_tap(table: u32, u: f32, v: f32) -> ExposureTap {
    let last = f32(EXPOSURE_SIZE - 1u);
    let ga = clamp(u * last, 0.0, last);
    let gb = clamp(v * last, 0.0, last);
    let a = min(u32(floor(ga)), EXPOSURE_SIZE - 2u);
    let b = min(u32(floor(gb)), EXPOSURE_SIZE - 2u);
    return ExposureTap((table * EXPOSURE_SIZE + b) * EXPOSURE_SIZE + a, ga - f32(a), gb - f32(b));
}

// 校正后的曝光表 table_a（第 4.6 节；黑白负片按滤镜从 params.bw.x 起取一张）。
fn exposure_lookup(table: u32, u: f32, v: f32) -> vec4<f32> {
    let t = exposure_tap(params.bw.x + table, u, v);
    let n00 = table_a[t.row];
    let n10 = table_a[t.row + 1u];
    let n01 = table_a[t.row + EXPOSURE_SIZE];
    let n11 = table_a[t.row + EXPOSURE_SIZE + 1u];
    return (n00 * (1.0 - t.fa) + n10 * t.fa) * (1.0 - t.fb) + (n01 * (1.0 - t.fa) + n11 * t.fa) * t.fb;
}

// 未校正的曝光表 table_b（只有彩色胶片调过色温、色调时读，第 4.6 节“和白平衡”）。
fn exposure_lookup_raw(table: u32, u: f32, v: f32) -> vec4<f32> {
    let t = exposure_tap(table, u, v);
    let n00 = table_b[t.row];
    let n10 = table_b[t.row + 1u];
    let n01 = table_b[t.row + EXPOSURE_SIZE];
    let n11 = table_b[t.row + EXPOSURE_SIZE + 1u];
    return (n00 * (1.0 - t.fa) + n10 * t.fa) * (1.0 - t.fb) + (n01 * (1.0 - t.fa) + n11 * t.fa) * t.fb;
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

// 规格 4.1：色域映射、归一以后在曝光表上的位置：分表 table、(u, v)，m 是最大分量（= s · α₀，全黑时 0）。
struct ExposureNode {
    table: u32,
    u: f32,
    v: f32,
    m: f32,
}

fn exposure_node(x: vec3<f32>) -> ExposureNode {
    var node = ExposureNode(0u, 0.0, 0.0, 0.0);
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
            node = ExposureNode(table, mapped[(table + 1u) % 3u] / m, mapped[(table + 2u) % 3u] / m, m);
        }
    }
    return node;
}

fn linear_exposure(x: vec3<f32>) -> vec4<f32> {
    let n = exposure_node(x);
    if n.m > 0.0 {
        return (params.l1.x * (n.m / ALPHA0)) * exposure_lookup(n.table, n.u, n.v);
    }
    return vec4<f32>(0.0);
}

// 规格 4.6、27.1：入片前调过色温、色调时，光的变化按 M_WB x 查未校正的表，材料的校正按调色温前的 x 在两张表上
// 的逐层比值取（两张表相同、或未校正的是 0 时比值取 1：中灰的比值正好是 1）。没调时（黑白负片总是没调）同
// linear_exposure。
fn linear_exposure_wb(x: vec3<f32>) -> vec4<f32> {
    if params.wb_rows[0].w < 0.5 {
        return linear_exposure(x);
    }
    let lit = exposure_node(apply_wb(x));
    if lit.m <= 0.0 {
        return vec4<f32>(0.0);
    }
    let e = (params.l1.x * (lit.m / ALPHA0)) * exposure_lookup_raw(lit.table, lit.u, lit.v);
    let n = exposure_node(x);
    if n.m <= 0.0 {
        return e;
    }
    let t = exposure_lookup(n.table, n.u, n.v);
    let r = exposure_lookup_raw(n.table, n.u, n.v);
    return e * select(t / r, vec4<f32>(1.0), (t == r) | (r <= vec4<f32>(0.0)));
}

@compute @workgroup_size(8, 8)
fn l1_linear(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    textureStore(out_a, id.xy, linear_exposure_wb(textureLoad(tex_a, id.xy, 0).rgb));
}

// ---------------------------------------------------------------------------
// 第 19.2 节：光晕源。tex_a、tex_b 是输入转换给的两组统计 (x̄_hi, f_hi)、(x̄_lo, 0)，光晕网格那么大；
// 写 out_a.x = S（另两个分量 0），随后 spatial.wgsl 的三级高斯把它扩散成 H。
// ---------------------------------------------------------------------------

// 高光软阈值 ψ 的五个常数（spatial.rs 的 HALATION_THRESHOLD、HALATION_KNEE、HALATION_COMPENSATION、
// HALATION_LOG_START、HALATION_LOG_SCALE，测试逐位核对）。
const HALATION_THRESHOLD: f32 = 0.48;
const HALATION_KNEE: f32 = 0.35;
const HALATION_COMPENSATION: f32 = 1.5;
const HALATION_LOG_START: f32 = 1.0;
const HALATION_LOG_SCALE: f32 = 0.5;

// 规格 19.2：拐点式 ψ_knee 和它的导数：0（v ≤ E_thr），否则 q³ / (q² + w²) · (1 + β q / (q + 0.5))，
// q = v − E_thr。
fn halation_psi_knee(v: f32) -> vec2<f32> {
    let q = v - HALATION_THRESHOLD;
    if q <= 0.0 {
        return vec2<f32>(0.0);
    }
    let w2 = HALATION_KNEE * HALATION_KNEE;
    let f = q * q * q / (q * q + w2);
    let df = q * q * (q * q + 3.0 * w2) / ((q * q + w2) * (q * q + w2));
    let g = 1.0 + HALATION_COMPENSATION * q / (q + 0.5);
    let dg = HALATION_COMPENSATION * 0.5 / ((q + 0.5) * (q + 0.5));
    return vec2<f32>(f * g, df * g + f * dg);
}

// 规格 19.2：ψ(v)：v ≤ v₁ 时是 ψ_knee，以上按对数延续 ψ(v₁) + ψ′(v₁) · k · ln(1 + (v − v₁) / k)。
fn halation_psi(v: f32) -> f32 {
    if v > HALATION_LOG_START {
        let k = halation_psi_knee(HALATION_LOG_START);
        return k.x + k.y * HALATION_LOG_SCALE * log(1.0 + (v - HALATION_LOG_START) / HALATION_LOG_SCALE);
    }
    return halation_psi_knee(v).x;
}

@compute @workgroup_size(8, 8)
fn halation_source(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let hi = textureLoad(tex_a, id.xy, 0);
    let lo = textureLoad(tex_b, id.xy, 0).rgb;
    let e_hi = linear_exposure_wb(hi.rgb).x;
    let e_lo = linear_exposure_wb(lo).x;
    let s = hi.w * halation_psi(e_hi) + (1.0 - hi.w) * halation_psi(e_lo);
    textureStore(out_a, id.xy, vec4<f32>(s, 0.0, 0.0, 1.0));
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
// 第 26 节（Phase 4A）：Q14 i32 SAT 物理瓦片采样与 3 层 D4 单纯形无缝拼接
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

struct SimplexTri {
    v0: vec2<i32>,
    v1: vec2<i32>,
    v2: vec2<i32>,
    w: vec3<f32>,
}

fn simplex_vertices(xc: f32, yc: f32) -> SimplexTri {
    let sx = xc / GRAIN_SIMPLEX_SCALE;
    let sy = yc / GRAIN_SIMPLEX_SCALE;
    let skew = (sx + sy) * GRAIN_SIMPLEX_K1;
    let u = sx + skew;
    let v = sy + skew;
    let i = i32(floor(u));
    let j = i32(floor(v));
    let fx = u - f32(i);
    let fy = v - f32(j);

    var v1: vec2<i32>;
    var b: vec3<f32>;
    if fx >= fy {
        v1 = vec2<i32>(i + 1, j);
        b = vec3<f32>(1.0 - fx, fx - fy, fy);
    } else {
        v1 = vec2<i32>(i, j + 1);
        b = vec3<f32>(1.0 - fy, fy - fx, fx);
    }
    let inv_norm = 1.0 / sqrt(dot(b, b));
    return SimplexTri(vec2<i32>(i, j), v1, vec2<i32>(i + 1, j + 1), b * inv_norm);
}

fn simplex_vertex_rect(v: vec2<i32>, ch_hash: u32, rx: f32, ry: f32, pt_mod: f32) -> vec2<f32> {
    let m = f32(GRAIN_TILE_SIZE);
    let h0 = lowbias32(
        bitcast<u32>(v.x)
            ^ lowbias32(bitcast<u32>(v.y) + GRAIN_VERTEX_SALT)
            ^ (ch_hash * GRAIN_CHANNEL_MUL),
    );
    let h1 = lowbias32(h0 + GRAIN_CRYSTAL_SALT);
    let c_raw = (v.x + v.y) % 3;
    let color = u32(select(c_raw, c_raw + 3, c_raw < 0));
    var rot: u32;
    if color == 0u {
        rot = select(0u, 3u, (h0 & 1u) != 0u);
    } else if color == 1u {
        rot = select(5u, 6u, (h0 & 1u) != 0u);
    } else {
        let m_idx = h0 & 3u;
        rot = select(select(select(7u, 4u, m_idx == 2u), 2u, m_idx == 1u), 1u, m_idx == 0u);
    }
    let ox = f32(h1 & 0xffu);
    let oy = f32((h1 >> 8u) & 0xffu);

    let ax = select(rx, m - rx - pt_mod, (rot & 1u) != 0u);
    let ay = select(ry, m - ry - pt_mod, (rot & 2u) != 0u);
    let tx = select(ax, ay, (rot & 4u) != 0u);
    let ty = select(ay, ax, (rot & 4u) != 0u);
    return vec2<f32>(tx + ox, ty + oy);
}

fn sample_baked_vertex(
    v: vec2<i32>,
    tile_ch: u32,
    rx: f32,
    ry: f32,
    pt_mod: f32,
    layer: i32,
    coef: vec2<f32>,
) -> f32 {
    let uv = simplex_vertex_rect(v, tile_ch, rx, ry, pt_mod) * grain.scale.z;
    let fl = floor(uv);
    let mask = i32(grain.flags.y);
    let ix0 = i32(fl.x) & mask;
    let iy0 = i32(fl.y) & mask;
    let ix1 = (ix0 + 1) & mask;
    let iy1 = (iy0 + 1) & mask;
    let f = uv - fl;

    // 一次读 4 字节，正好是用到的相邻两档 (B[l0], B[l0+1])；unpack2x16float 是精确的。
    let v00 = dot(unpack2x16float(textureLoad(grain_baked, vec2<i32>(ix0, iy0), layer, 0).x), coef);
    let v10 = dot(unpack2x16float(textureLoad(grain_baked, vec2<i32>(ix1, iy0), layer, 0).x), coef);
    let v01 = dot(unpack2x16float(textureLoad(grain_baked, vec2<i32>(ix0, iy1), layer, 0).x), coef);
    let v11 = dot(unpack2x16float(textureLoad(grain_baked, vec2<i32>(ix1, iy1), layer, 0).x), coef);
    return mix(mix(v00, v10, f.x), mix(v01, v11, f.x), f.y);
}

fn sample_channel_unit(
    ch: u32,
    c: f32,
    inv_cmax: f32,
    tri: SimplexTri,
    rx: f32,
    ry: f32,
    pt_mod: f32,
) -> f32 {
    let tile_ch = select(ch, 0u, grain.flags.x == 1u);
    let last = f32(GRAIN_LEVELS - 1u);
    let u = clamp(c * inv_cmax, 0.0, 1.0) * last;
    let l0 = min(u32(floor(u)), GRAIN_LEVELS - 2u);
    let t = u - f32(l0);

    let rho = grain_meta[tile_ch * GRAIN_LEVELS + l0].y;
    let omt = 1.0 - t;
    let inv_norm = 1.0 / sqrt(max(omt * omt + t * t + 2.0 * t * omt * rho, 1e-12));
    let a0 = omt * inv_norm;
    let a1 = t * inv_norm;

    let layer = i32(tile_ch * GRAIN_BAKED_LAYERS + l0);
    let coef = vec2<f32>(a0, a1);

    var acc = 0.0;
    if tri.w.x > 1e-6 {
        acc = acc + tri.w.x * sample_baked_vertex(tri.v0, tile_ch, rx, ry, pt_mod, layer, coef);
    }
    if tri.w.y > 1e-6 {
        acc = acc + tri.w.y * sample_baked_vertex(tri.v1, tile_ch, rx, ry, pt_mod, layer, coef);
    }
    if tri.w.z > 1e-6 {
        acc = acc + tri.w.z * sample_baked_vertex(tri.v2, tile_ch, rx, ry, pt_mod, layer, coef);
    }
    return acc;
}

// ---------------------------------------------------------------------------
// 第 19.3、24.2–24.3、26.4 节：统一 DIR 耦合剂效应 + 物理瓦片 SAT 颗粒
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

fn add_grain(c: vec3<f32>, gxy: vec2<u32>) -> vec3<f32> {
    let tg = curve_taps(c, vec3<f32>(0.0), params.gran_scale.xyz, GRANULARITY_POINTS);
    let sigma = params.l1.w * lookup_table_b(tg);
    let pt = grain.scale.x;
    let m = f32(GRAIN_TILE_SIZE);
    let pt_mod = pt - m * floor(pt / m);
    let x0 = f32(gxy.x) * pt;
    let y0 = f32(gxy.y) * pt;
    let rx = x0 - m * floor(x0 / m);
    let ry = y0 - m * floor(y0 / m);
    let tri = simplex_vertices(x0 + 0.5 * pt, y0 + 0.5 * pt);

    // 第 19.4 / 26.4 节（P0-5）：低密度 C¹ 防偏置包络，grain.scale.y 存放解析单像素增益。
    let sigma_px = sigma * grain.scale.y;
    let u_env = clamp(c / max(3.0 * sigma_px, vec3<f32>(1e-12)), vec3<f32>(0.0), vec3<f32>(1.0));
    let env = u_env * u_env * (vec3<f32>(3.0) - 2.0 * u_env);

    // 第 22.6 / 26.4 节：黑白负片仅采样通道 0 并复制到三通道（单色银盐，严格 R = G = B 零彩噪）。
    if params.bw.y != 0u {
        let unit = sample_channel_unit(0u, c.x, params.inv_cmax.x, tri, rx, ry, pt_mod);
        let delta_tau = LN_10 * env.x * sigma.x * unit;
        let t_val = max(1.0 + delta_tau, GRAIN_MIN_TRANSMITTANCE);
        let v = max(c.x - log2(t_val) * LOG10_2, 0.0);
        return vec3<f32>(v);
    }

    let u0 = sample_channel_unit(0u, c.x, params.inv_cmax.x, tri, rx, ry, pt_mod);
    let u1 = sample_channel_unit(1u, c.y, params.inv_cmax.y, tri, rx, ry, pt_mod);
    let u2 = sample_channel_unit(2u, c.z, params.inv_cmax.z, tri, rx, ry, pt_mod);
    let delta_tau = LN_10 * env * sigma * vec3<f32>(u0, u1, u2);
    let t_val = max(vec3<f32>(1.0) + delta_tau, vec3<f32>(GRAIN_MIN_TRANSMITTANCE));
    return max(c - lg(t_val), vec3<f32>(0.0));
}

// DIR 直接卷积：tex_c 是横向的一遍。
@compute @workgroup_size(8, 8)
fn dir_and_grain(@builtin(global_invocation_id) id: vec3<u32>) {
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
        c = add_grain(c, id.xy + params.tile_info.xy);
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
fn dir_up_and_grain(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let r_all = textureLoad(tex_b, id.xy, 0);
    var c = develop(id.xy, r_all, interpolate_h_tex_c(id.xy));
    if params.l1.w > 0.0 {
        c = add_grain(c, id.xy + params.tile_info.xy);
    }
    textureStore(out_a, id.xy, vec4<f32>(c, 1.0));
}
