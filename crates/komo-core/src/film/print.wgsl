// 印放环节：印放（L3）→ 相纸冲洗（L4）→ 扫描（L5），输入负片染料量 c（rgba32float），
// 输出工作空间线性 RGB（rgba32float，D-21；保 QA-02 与金样图精度）。
//
// 第 27.2 节的影调（反差、高光、阴影）在四条路径里各自接入，第 27.3 节的色彩（Oklab）在 L5 之后；全 0 时旁路。
//
// 规格：docs/specs/film-model.md；f64 参考实现：reference.rs。

struct PrintParams {
    // 相纸染料量曲线：x₀，(点数 − 1) / (x₁ − x₀)（规格 14）。
    paper_curve: vec4<f32>,
    // 印放表外面加的数 b + lg 2 · E_p − F / 100（规格 13.2）。
    print_offsets: vec4<f32>,
    // 印放表各轴的下限和 (节点数 − 1) / (上限 − 下限)（规格 13.1）。
    print_lo: vec4<f32>,
    print_scale: vec4<f32>,
    // 扫描表各轴的下限和比例（规格 15）。
    scan_lo: vec4<f32>,
    scan_scale: vec4<f32>,
    // XYZ → 工作空间的矩阵逐行，已并入片基白归一及 Clean 反射相纸黑点补偿（.w 为仿射黑点偏移，规格 15、25.2）。
    rgb_rows: array<vec4<f32>, 3>,
    // 第 27.2 节：xyz = 支点（光学印放是 lgH′_mid，底片直扫是黑点补偿的 δ），w = 膝部尺度 s₀。
    tone_mid: vec4<f32>,
    // 第 27.2 节：x = γ_p，y = α_h，z = α_s，w > 0.5 时做影调。
    tone_hs: vec4<f32>,
    // 第 27.3 节：x = k_sat，y = 色彩深度 d_c，z > 0.5 时做色彩，w = C₀。
    tone_flags: vec4<f32>,
    // 第 27.4 节：x > 0.5 时在印放末尾施加四通道色调曲线。
    curve_flags: vec4<f32>,
}

@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: PrintParams;
@group(0) @binding(3) var<storage, read> print_table: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> paper_curve: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> scan_table: array<vec4<f32>>;
@group(0) @binding(7) var<storage, read> tone_curve: array<vec4<f32>>;

const CURVE_POINTS: u32 = 4096u;
const TONE_CURVE_POINTS: u32 = 1024u;
const PRINT_SIZE: u32 = 33u;
const SCAN_SIZE: u32 = 65u;
const LOG2_10: f32 = 3.3219280948873622;
const LOG10_2: f32 = 0.30102999566398120;

// ---------------------------------------------------------------------------
// 第 27.2 节：统一对数影调（反差、高光、阴影）
// ---------------------------------------------------------------------------

fn luminance(x: vec3<f32>) -> f32 {
    return 0.2627 * x.x + 0.6780 * x.y + 0.0593 * x.z;
}

fn tone_active() -> bool {
    return params.tone_hs.w > 0.5;
}

// φ_{s₀}(u) = u − s₀ arctan(u / s₀)，u ≥ 0。
fn tone_knee(u: f32, s0: f32) -> f32 {
    return u - s0 * atan(u / s0);
}

// δ(d) = +α_h φ(d)（d > 0）、−α_s φ(−d)（d < 0）、0（d = 0）。
fn tone_delta(d: f32) -> f32 {
    let s0 = params.tone_mid.w;
    if d > 0.0 {
        return params.tone_hs.y * tone_knee(d, s0);
    }
    if d < 0.0 {
        return -params.tone_hs.z * tone_knee(-d, s0);
    }
    return 0.0;
}

// 三通道：x⁽¹⁾ = γ_p x，三层加同一标量 δ(Y(x⁽¹⁾))。
fn tone_shape_3(x: vec3<f32>) -> vec3<f32> {
    let x1 = params.tone_hs.x * x;
    return x1 + vec3<f32>(tone_delta(luminance(x1)));
}

// 黑白：γ_p ≡ 1。
fn tone_shape_1(x: f32) -> f32 {
    return x + tone_delta(x);
}

// 路径 ①：x = lgH′_mid − lgH′，lgH′_eff = lgH′_mid − x_out。
fn optical_tone(log_h: vec3<f32>) -> vec3<f32> {
    let mid = params.tone_mid.xyz;
    return mid - tone_shape_3(mid - log_h);
}

const REVERSAL_TONE_PIVOT: f32 = 0.18;
const REVERSAL_TONE_FLOOR: f32 = 1e-6;

// 路径 ③：反转片在线性透射光上，d 统一取 lg(Y(0.18 · 10^{x⁽¹⁾}) / 0.18)。
fn reversal_tone(rgb: vec3<f32>) -> vec3<f32> {
    if luminance(rgb) <= 0.0 {
        return rgb;
    }
    let x = log2(max(rgb, vec3<f32>(REVERSAL_TONE_FLOOR)) / REVERSAL_TONE_PIVOT) * LOG10_2;
    let x1 = params.tone_hs.x * x;
    let lifted = REVERSAL_TONE_PIVOT * exp2(x1 * LOG2_10);
    let d = log2(luminance(lifted) / REVERSAL_TONE_PIVOT) * LOG10_2;
    let out = REVERSAL_TONE_PIVOT * exp2((x1 + vec3<f32>(tone_delta(d))) * LOG2_10);
    return select(vec3<f32>(0.0), out, rgb > vec3<f32>(0.0));
}

// ---------------------------------------------------------------------------
// 第 27.3 节：Oklab 里的色彩、色彩深度（Ottosson 2020；M₂ 的 a、b 两行调成行和为 0）。
// 常量是参考实现 `oklab_matrices()` 的 f64 值舍入成 f32（测试逐位核对）。WGSL 的 mat3x3 按列构造。
// ---------------------------------------------------------------------------

const OKLAB_RGB_TO_LMS: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.6167558, 0.26513305, 0.10010263),
    vec3<f32>(0.3601984, 0.63583934, 0.20390652),
    vec3<f32>(0.02304581, 0.09902757, 0.69599086),
);
const OKLAB_LMS_TO_RGB: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(2.1399066, -0.8847358, -0.048573755),
    vec3<f32>(-1.2463895, 2.163231, -0.45450315),
    vec3<f32>(0.106482774, -0.2784951, 1.5030769),
);
const OKLAB_M2: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.21045426, 1.9779985, 0.025904024),
    vec3<f32>(0.7936178, -2.4285922, 0.78277177),
    vec3<f32>(-0.004072047, 0.4505937, -0.80867577),
);
const OKLAB_M2_INV: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(0.3963378, -0.105561346, -0.089484185),
    vec3<f32>(0.21580376, -0.06385417, -1.2914855),
);
const COLOR_DEPTH_STOPS: f32 = 0.4;

fn color_active() -> bool {
    return params.tone_flags.z > 0.5;
}

// 带符号的立方根，v = 0 时直接返回 0（避免 pow(0, 1/3) 在部分后端给 NaN）。
fn signed_cbrt(v: vec3<f32>) -> vec3<f32> {
    let root = sign(v) * pow(abs(v), vec3<f32>(1.0 / 3.0));
    return select(root, vec3<f32>(0.0), v == vec3<f32>(0.0));
}

fn apply_oklab_color(rgb: vec3<f32>) -> vec3<f32> {
    let lab = OKLAB_M2 * signed_cbrt(OKLAB_RGB_TO_LMS * rgb);
    let ab = params.tone_flags.x * lab.yz;
    let chroma = length(ab);
    let c3 = chroma * chroma * chroma;
    let c0 = params.tone_flags.w;
    let weight = c3 / (c3 + c0 * c0 * c0);
    let scale = exp2(-COLOR_DEPTH_STOPS * params.tone_flags.y * weight);
    let lms = OKLAB_M2_INV * (scale * vec3<f32>(lab.x, ab));
    return OKLAB_LMS_TO_RGB * (lms * lms * lms);
}

fn finish_color(rgb: vec3<f32>) -> vec3<f32> {
    if color_active() {
        return apply_oklab_color(rgb);
    }
    return rgb;
}

// ---------------------------------------------------------------------------
// 第 27.4 节：四通道色调曲线（感知域 sRGB OETF/EOTF + 1024 点合并 LUT）
// ---------------------------------------------------------------------------

fn curve_active() -> bool {
    return params.curve_flags.x > 0.5;
}

fn linear_to_perceptual_1(v: f32) -> f32 {
    let c = clamp(v, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn perceptual_to_linear_1(t: f32) -> f32 {
    let c = clamp(t, 0.0, 1.0);
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn apply_tone_curve_channel(v: f32, ch: u32) -> f32 {
    let p = linear_to_perceptual_1(v);
    let g = p * f32(TONE_CURVE_POINTS - 1u);
    let i = min(u32(floor(g)), TONE_CURVE_POINTS - 2u);
    let f = g - f32(i);
    let mapped = tone_curve[i][ch] * (1.0 - f) + tone_curve[i + 1u][ch] * f;
    return perceptual_to_linear_1(mapped);
}

fn apply_tone_curve(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        apply_tone_curve_channel(rgb.x, 0u),
        apply_tone_curve_channel(rgb.y, 1u),
        apply_tone_curve_channel(rgb.z, 2u),
    );
}

fn finish_rgb(rgb: vec3<f32>) -> vec3<f32> {
    var out = finish_color(rgb);
    if curve_active() {
        out = apply_tone_curve(out);
    }
    return out;
}

struct CurveTaps {
    index: vec3<u32>,
    fraction: vec3<f32>,
}

fn curve_taps(x: vec3<f32>, x0: f32, scale: f32) -> CurveTaps {
    let last = f32(CURVE_POINTS - 1u);
    let g = clamp((x - vec3<f32>(x0)) * scale, vec3<f32>(0.0), vec3<f32>(last));
    let index = min(vec3<u32>(floor(g)), vec3<u32>(CURVE_POINTS - 2u));
    return CurveTaps(index, g - vec3<f32>(index));
}

// 规格 14：相纸的染料量 p。
fn develop_paper(log_h: vec3<f32>) -> vec3<f32> {
    let t = curve_taps(log_h, params.paper_curve.x, params.paper_curve.y);
    return vec3<f32>(
        paper_curve[t.index.x].x * (1.0 - t.fraction.x) + paper_curve[t.index.x + 1u].x * t.fraction.x,
        paper_curve[t.index.y].y * (1.0 - t.fraction.y) + paper_curve[t.index.y + 1u].y * t.fraction.y,
        paper_curve[t.index.z].z * (1.0 - t.fraction.z) + paper_curve[t.index.z + 1u].z * t.fraction.z,
    );
}

// 第 1.4 节 四面体插值
struct Tetra {
    corners: vec4<u32>,
    weights: vec4<f32>,
}

fn node_index(n: vec3<u32>, size: u32) -> u32 {
    return (n.z * size + n.y) * size + n.x;
}

fn tetrahedron(x: vec3<f32>, lo: vec3<f32>, scale: vec3<f32>, size: u32) -> Tetra {
    let last = f32(size - 1u);
    let g = clamp((x - lo) * scale, vec3<f32>(0.0), vec3<f32>(last));
    let base = min(vec3<u32>(floor(g)), vec3<u32>(size - 2u));
    let f = g - vec3<f32>(base);
    var fa = f.x;
    var fb = f.y;
    var fc = f.z;
    var ea = vec3<u32>(1u, 0u, 0u);
    var eb = vec3<u32>(0u, 1u, 0u);
    var ec = vec3<u32>(0u, 0u, 1u);
    if fb > fa {
        let tf = fa;
        fa = fb;
        fb = tf;
        let te = ea;
        ea = eb;
        eb = te;
    }
    if fc > fb {
        let tf = fb;
        fb = fc;
        fc = tf;
        let te = eb;
        eb = ec;
        ec = te;
    }
    if fb > fa {
        let tf = fa;
        fa = fb;
        fb = tf;
        let te = ea;
        ea = eb;
        eb = te;
    }
    let step_a = ea;
    let step_b = ea + eb;
    return Tetra(
        vec4<u32>(
            node_index(base, size),
            node_index(base + step_a, size),
            node_index(base + step_b, size),
            node_index(base + vec3<u32>(1u), size),
        ),
        vec4<f32>(1.0 - fa, fa - fb, fb - fc, fc),
    );
}

// 规格 13.1、13.2：lgH′ = lgH′⁰(c) + 偏移。
fn print_exposure(c: vec3<f32>) -> vec3<f32> {
    let t = tetrahedron(c, params.print_lo.xyz, params.print_scale.xyz, PRINT_SIZE);
    let printed = t.weights.x * print_table[t.corners.x].xyz
        + t.weights.y * print_table[t.corners.y].xyz
        + t.weights.z * print_table[t.corners.z].xyz
        + t.weights.w * print_table[t.corners.w].xyz;
    return printed + params.print_offsets.xyz;
}

// 规格 15：查扫描表得 lg XYZ，取 10 的幂。
fn scan_xyz(p: vec3<f32>) -> vec3<f32> {
    let t = tetrahedron(p, params.scan_lo.xyz, params.scan_scale.xyz, SCAN_SIZE);
    let log_xyz = t.weights.x * scan_table[t.corners.x].xyz
        + t.weights.y * scan_table[t.corners.y].xyz
        + t.weights.z * scan_table[t.corners.z].xyz
        + t.weights.w * scan_table[t.corners.w].xyz;
    return exp2(log_xyz * LOG2_10);
}

// 规格 15、25.2：XYZ → 工作空间，逐通道除以片基白并施以 Clean 反射相纸黑点补偿（均已并进矩阵与 .w 偏移）。
fn scan_rgb(xyz: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rgb_rows[0].xyz, xyz) + params.rgb_rows[0].w,
        dot(params.rgb_rows[1].xyz, xyz) + params.rgb_rows[1].w,
        dot(params.rgb_rows[2].xyz, xyz) + params.rgb_rows[2].w,
    );
}

@compute @workgroup_size(8, 8)
fn print_stage(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    var log_h = print_exposure(c);
    if tone_active() {
        log_h = optical_tone(log_h);
    }
    let p = develop_paper(log_h);
    textureStore(output_image, id.xy, vec4<f32>(finish_rgb(scan_rgb(scan_xyz(p))), 1.0));
}

// 规格 22.7：号数表第 k 条在 u 上的值（线性插值，范围外取端点值）。号数表借用 paper_curve 绑定，
// 每条 GRADE_POINTS 个相纸密度，每个 vec4 存 4 个。
const GRADE_POINTS: u32 = 32768u;

fn grade_node(k: u32, i: u32) -> f32 {
    let n = k * GRADE_POINTS + i;
    return paper_curve[n / 4u][n % 4u];
}

fn grade_lookup(k: u32, u: f32) -> f32 {
    let last = f32(GRADE_POINTS - 1u);
    let g = clamp((u - params.paper_curve.x) * params.paper_curve.y, 0.0, last);
    let i = min(u32(floor(g)), GRADE_POINTS - 2u);
    let f = g - f32(i);
    return grade_node(k, i) * (1.0 - f) + grade_node(k, i + 1u) * f;
}

// 规格 22.7、25.2：黑白负片 → 黑白可变反差相纸（含 Clean 黑点补偿或实体反射纸面质感）。
// 输入的第 0 个通道是净银密度 d；
// print_offsets：x = b + lg 2 · E_p，y = 号数所在的第 k 条，z = 权重 t；
// scan_lo：x = 反射率仿射系数 scale，y = 仿射偏移 offset（Clean 为黑点补偿，其余为实体纸面眩光与纸白）。
@compute @workgroup_size(8, 8)
fn bw_print_stage(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let d = textureLoad(input_image, id.xy, 0).x;
    var u = params.print_offsets.x - d;
    if tone_active() {
        u = -tone_shape_1(-u);
    }
    let k = u32(params.print_offsets.y);
    let t = params.print_offsets.z;
    let density = (1.0 - t) * grade_lookup(k, u) + t * grade_lookup(k + 1u, u);
    var rho = max(exp2(-density * LOG2_10) * params.scan_lo.x + params.scan_lo.y, 0.0);
    if curve_active() {
        rho = apply_tone_curve_channel(rho, 0u);
    }
    textureStore(output_image, id.xy, vec4<f32>(vec3<f32>(rho), 1.0));
}

// 规格 21.5（D-39）：彩色正片（反转片）直接透射扫描，跳过 L3/L4，输入即正片染料量 c。
@compute @workgroup_size(8, 8)
fn reversal_scan(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    var rgb = scan_rgb(scan_xyz(c));
    if tone_active() {
        rgb = reversal_tone(rgb);
    }
    textureStore(output_image, id.xy, vec4<f32>(finish_rgb(rgb), 1.0));
}

// 规格 23.2：彩色负片底片直扫 33³ 四面体去串色查表 c → u(c)（复用 print_table 绑定 3）。
fn direct_neg_unmix(c: vec3<f32>) -> vec3<f32> {
    let t = tetrahedron(c, params.print_lo.xyz, params.print_scale.xyz, PRINT_SIZE);
    return t.weights.x * print_table[t.corners.x].xyz
        + t.weights.y * print_table[t.corners.y].xyz
        + t.weights.z * print_table[t.corners.z].xyz
        + t.weights.w * print_table[t.corners.w].xyz;
}

// 规格 23.3：彩色负片底片直扫（Grade-2 S 曲线 + 精确黑点补偿 + sRGB→Rec.2020）。
// 参数复用 PrintParams：
// - paper_curve.xy = [Γ · log2(10), a0]
// - print_offsets.xyz = −u_mid − lg 2 · E_p + F / 100 + δ
// - print_lo / print_scale = 33³ 去串色表范围
// - scan_lo.xyz = y_base，scan_scale.xyz = 1 / (1 − y_base)（有影调时是影调后的黑点补偿，第 27.2 节）
// - rgb_rows = M_sRGB→2020
// - tone_mid.xyz = δ：影调作用在 d_rel = d − δ 上（中灰为 0）
const DIRECT_SCAN_EXP_LIMIT: f32 = 80.0;

@compute @workgroup_size(8, 8)
fn direct_neg_scan(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    let u = direct_neg_unmix(c);
    var d = u + params.print_offsets.xyz;
    if tone_active() {
        d = tone_shape_3(d - params.tone_mid.xyz) + params.tone_mid.xyz;
    }
    let exponent = clamp(
        -params.paper_curve.x * d,
        vec3<f32>(-DIRECT_SCAN_EXP_LIMIT),
        vec3<f32>(DIRECT_SCAN_EXP_LIMIT),
    );
    let inv = vec3<f32>(1.0) / (vec3<f32>(1.0) + params.paper_curve.y * exp2(exponent));
    let s = inv * inv;
    let y = max((s - params.scan_lo.xyz) * params.scan_scale.xyz, vec3<f32>(0.0));
    textureStore(output_image, id.xy, vec4<f32>(finish_rgb(scan_rgb(y)), 1.0));
}
