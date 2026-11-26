// 印放环节：印放（L3）→ 相纸冲洗（L4）→ 扫描（L5），输入负片染料量 c（rgba32float），
// 输出工作空间线性 RGB（rgba32float，D-21；保 QA-02 与金样图精度）。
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
    // XYZ → 工作空间的矩阵逐行，已经除以片基白的 RGB（规格 15）。
    rgb_rows: array<vec4<f32>, 3>,
}

@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: PrintParams;
@group(0) @binding(3) var<storage, read> print_table: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> paper_curve: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> scan_table: array<vec4<f32>>;

const CURVE_POINTS: u32 = 4096u;
const PRINT_SIZE: u32 = 33u;
const SCAN_SIZE: u32 = 65u;
const LOG2_10: f32 = 3.3219280948873622;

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
    var order = vec3<u32>(0u, 1u, 2u);
    if f[order.y] > f[order.x] {
        order = order.yxz;
    }
    if f[order.z] > f[order.y] {
        order = order.xzy;
    }
    if f[order.y] > f[order.x] {
        order = order.yxz;
    }
    let fa = f[order.x];
    let fb = f[order.y];
    let fc = f[order.z];
    var step_a = vec3<u32>(0u);
    step_a[order.x] = 1u;
    var step_b = step_a;
    step_b[order.y] = 1u;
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

// 规格 15：XYZ → 工作空间，逐通道除以片基白（已经并进矩阵）。
fn scan_rgb(xyz: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rgb_rows[0].xyz, xyz),
        dot(params.rgb_rows[1].xyz, xyz),
        dot(params.rgb_rows[2].xyz, xyz),
    );
}

@compute @workgroup_size(8, 8)
fn print_stage(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    let p = develop_paper(print_exposure(c));
    textureStore(output_image, id.xy, vec4<f32>(scan_rgb(scan_xyz(p)), 1.0));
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

// 规格 22.7、25.2：黑白负片 → 黑白可变反差相纸（含可选反射纸面质感）。
// 输入的第 0 个通道是净银密度 d；
// print_offsets：x = b + lg 2 · E_p，y = 号数所在的第 k 条，z = 权重 t；
// scan_lo：x = (1 − r_flare) · ρ_base，y = r_flare（Clean 时为 1.0, 0.0，逐位恒等）。
@compute @workgroup_size(8, 8)
fn bw_print_stage(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let d = textureLoad(input_image, id.xy, 0).x;
    let u = params.print_offsets.x - d;
    let k = u32(params.print_offsets.y);
    let t = params.print_offsets.z;
    let density = (1.0 - t) * grade_lookup(k, u) + t * grade_lookup(k + 1u, u);
    let rho = exp2(-density * LOG2_10) * params.scan_lo.x + params.scan_lo.y;
    textureStore(output_image, id.xy, vec4<f32>(vec3<f32>(rho), 1.0));
}

// 规格 21.6：反转片温和 SDR 高光肩部滚降（拐点 0.82 以下逐位不变，C² 连续，仅用 sqrt）。
const REVERSAL_SHOULDER_KNEE: f32 = 0.82;
const REVERSAL_SHOULDER_HEADROOM: f32 = 0.18;

fn reversal_shoulder(rgb: vec3<f32>) -> vec3<f32> {
    let excess = max(rgb - vec3<f32>(REVERSAL_SHOULDER_KNEE), vec3<f32>(0.0));
    let t = excess / REVERSAL_SHOULDER_HEADROOM;
    let rolled = vec3<f32>(REVERSAL_SHOULDER_KNEE)
        + REVERSAL_SHOULDER_HEADROOM * t / sqrt(vec3<f32>(1.0) + t * t);
    return select(rgb, rolled, rgb > vec3<f32>(REVERSAL_SHOULDER_KNEE));
}

// 规格 21.5、21.6（D-39）：彩色正片（反转片）直接透射扫描，跳过 L3/L4，输入即正片染料量 c。
@compute @workgroup_size(8, 8)
fn reversal_scan(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    textureStore(output_image, id.xy, vec4<f32>(reversal_shoulder(scan_rgb(scan_xyz(c))), 1.0));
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
// - scan_lo.xyz = y_base，scan_scale.xyz = 1 / (1 − y_base)
// - rgb_rows = M_sRGB→2020
const DIRECT_SCAN_EXP_LIMIT: f32 = 80.0;

@compute @workgroup_size(8, 8)
fn direct_neg_scan(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(input_image, id.xy, 0).rgb;
    let u = direct_neg_unmix(c);
    let d = u + params.print_offsets.xyz;
    let exponent = clamp(
        -params.paper_curve.x * d,
        vec3<f32>(-DIRECT_SCAN_EXP_LIMIT),
        vec3<f32>(DIRECT_SCAN_EXP_LIMIT),
    );
    let inv = vec3<f32>(1.0) / (vec3<f32>(1.0) + params.paper_curve.y * exp2(exponent));
    let s = inv * inv;
    let y = max((s - params.scan_lo.xyz) * params.scan_scale.xyz, vec3<f32>(0.0));
    textureStore(output_image, id.xy, vec4<f32>(scan_rgb(y), 1.0));
}
