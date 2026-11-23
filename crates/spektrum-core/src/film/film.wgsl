// 胶片环节：负片曝光（L1）→ 负片冲洗（L2）→ 印放（L3）→ 相纸冲洗（L4）→ 扫描（L5），一个计算着色器（D-21）。
//
// 规格：docs/specs/film-model.md；f64 参考实现：reference.rs，查找表由 model.rs 按 f64 建好、存成 f32。
// 每个函数对应规格里的一节，名字和参考实现一样。改这里要同步改规格和参考实现，逐级对比测试会抓出不一致；
// 有意改变输出时要重新生成金样图（cargo update-golden）。
//
// 查找表放在只读存储缓冲里，每个节点一个 vec4（后面不用的分量是 0），着色器里手动插值（第 1.4 节）。

struct Params {
    // x：2^ev；y：lgH_ref − lg 0.18（规格 4.4）。
    l1: vec4<f32>,
    // 负片、相纸染料量曲线：x₀，(点数 − 1) / (x₁ − x₀)；z、w 是相纸的（规格 11.2、14）。
    curves: vec4<f32>,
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
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read> exposure_table: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> negative_curve: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> print_table: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read> paper_curve: array<vec4<f32>>;
@group(0) @binding(7) var<storage, read> scan_table: array<vec4<f32>>;

// 规格 4.1：固定的亮度切片 α₀，曝光表每边 65 个节点。
const ALPHA0: f32 = 0.1;
const EXPOSURE_SIZE: u32 = 65u;
// 规格 4.4：三层有效曝光的下限。
const MIN_EXPOSURE: f32 = 1e-10;
// 第 1.4 节：染料量曲线的点数，印放表、扫描表每边的节点数。
const CURVE_POINTS: u32 = 4096u;
const PRINT_SIZE: u32 = 33u;
const SCAN_SIZE: u32 = 65u;
// lg 2、log2 10。
const LOG10_2: f32 = 0.30102999566398120;
const LOG2_10: f32 = 3.3219280948873622;

fn lg(x: vec3<f32>) -> vec3<f32> {
    return log2(x) * LOG10_2;
}

// ---------------------------------------------------------------------------
// 第 4 节 L1 负片曝光
// ---------------------------------------------------------------------------

// 规格 4.1 第 2 条的亮度。
fn luminance(x: vec3<f32>) -> f32 {
    return 0.2627 * x.x + 0.6780 * x.y + 0.0593 * x.z;
}

// 规格 4.1 第 2 条：色域外的颜色沿着到同亮度中灰的直线往里收。调用方保证 Y > 0。
fn gamut_map(x: vec3<f32>, y: f32) -> vec3<f32> {
    var t = 1.0;
    for (var k = 0u; k < 3u; k++) {
        if x[k] < 0.0 {
            t = min(t, y / (y - x[k]));
        }
    }
    return max(vec3<f32>(y) + t * (x - vec3<f32>(y)), vec3<f32>(0.0));
}

// 规格 4.1：曝光表的双线性插值。
fn exposure_lookup(table: u32, u: f32, v: f32) -> vec3<f32> {
    let last = f32(EXPOSURE_SIZE - 1u);
    let ga = clamp(u * last, 0.0, last);
    let gb = clamp(v * last, 0.0, last);
    let a = min(u32(floor(ga)), EXPOSURE_SIZE - 2u);
    let b = min(u32(floor(gb)), EXPOSURE_SIZE - 2u);
    let fa = ga - f32(a);
    let fb = gb - f32(b);
    let row = (table * EXPOSURE_SIZE + b) * EXPOSURE_SIZE + a;
    let n00 = exposure_table[row].xyz;
    let n10 = exposure_table[row + 1u].xyz;
    let n01 = exposure_table[row + EXPOSURE_SIZE].xyz;
    let n11 = exposure_table[row + EXPOSURE_SIZE + 1u].xyz;
    return (n00 * (1.0 - fa) + n10 * fa) * (1.0 - fb) + (n01 * (1.0 - fa) + n11 * fa) * fb;
}

// 规格 4.1、4.4：负片三层的 lg H。
fn negative_exposure(x: vec3<f32>) -> vec3<f32> {
    var e = vec3<f32>(0.0);
    let y = luminance(x);
    if y > 0.0 {
        let mapped = gamut_map(x, y);
        // 论文算法 2：最大分量相等时取靠前的。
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
    return lg(max(e, vec3<f32>(MIN_EXPOSURE))) + params.l1.y;
}

// ---------------------------------------------------------------------------
// 第 11 节 L2、第 14 节 L4：查染料量曲线
// ---------------------------------------------------------------------------

struct CurveTaps {
    index: vec3<u32>,
    fraction: vec3<f32>,
}

// 规格 11.2：每层按自己的 lg H 在曲线上的位置，范围外取端点值。
fn curve_taps(x: vec3<f32>, x0: f32, scale: f32) -> CurveTaps {
    let last = f32(CURVE_POINTS - 1u);
    let g = clamp((x - vec3<f32>(x0)) * scale, vec3<f32>(0.0), vec3<f32>(last));
    let index = min(vec3<u32>(floor(g)), vec3<u32>(CURVE_POINTS - 2u));
    return CurveTaps(index, g - vec3<f32>(index));
}

// 规格 11.2：负片的染料量 c。
fn develop_negative(log_h: vec3<f32>) -> vec3<f32> {
    let t = curve_taps(log_h, params.curves.x, params.curves.y);
    return vec3<f32>(
        negative_curve[t.index.x].x * (1.0 - t.fraction.x) + negative_curve[t.index.x + 1u].x * t.fraction.x,
        negative_curve[t.index.y].y * (1.0 - t.fraction.y) + negative_curve[t.index.y + 1u].y * t.fraction.y,
        negative_curve[t.index.z].z * (1.0 - t.fraction.z) + negative_curve[t.index.z + 1u].z * t.fraction.z,
    );
}

// 规格 14：相纸的染料量 p。
fn develop_paper(log_h: vec3<f32>) -> vec3<f32> {
    let t = curve_taps(log_h, params.curves.z, params.curves.w);
    return vec3<f32>(
        paper_curve[t.index.x].x * (1.0 - t.fraction.x) + paper_curve[t.index.x + 1u].x * t.fraction.x,
        paper_curve[t.index.y].y * (1.0 - t.fraction.y) + paper_curve[t.index.y + 1u].y * t.fraction.y,
        paper_curve[t.index.z].z * (1.0 - t.fraction.z) + paper_curve[t.index.z + 1u].z * t.fraction.z,
    );
}

// ---------------------------------------------------------------------------
// 第 1.4 节 四面体插值
// ---------------------------------------------------------------------------

// 四面体的四个顶点（节点下标）和权重。
struct Tetra {
    corners: vec4<u32>,
    weights: vec4<f32>,
}

fn node_index(n: vec3<u32>, size: u32) -> u32 {
    return (n.z * size + n.y) * size + n.x;
}

// 第 1.4 节：坐标换成节点单位并夹在表的范围里；按小数部分从大到小（相等时按轴号）走格子的对角线。
fn tetrahedron(x: vec3<f32>, lo: vec3<f32>, scale: vec3<f32>, size: u32) -> Tetra {
    let last = f32(size - 1u);
    let g = clamp((x - lo) * scale, vec3<f32>(0.0), vec3<f32>(last));
    let base = min(vec3<u32>(floor(g)), vec3<u32>(size - 2u));
    let f = g - vec3<f32>(base);
    // 稳定的三元排序（只在严格大于时交换），和参考实现的稳定排序一致。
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

// ---------------------------------------------------------------------------
// 第 13 节 L3 印放
// ---------------------------------------------------------------------------

// 规格 13.1、13.2：lgH′ = lgH′⁰(c) + 偏移。
fn print_exposure(c: vec3<f32>) -> vec3<f32> {
    let t = tetrahedron(c, params.print_lo.xyz, params.print_scale.xyz, PRINT_SIZE);
    let printed = t.weights.x * print_table[t.corners.x].xyz
        + t.weights.y * print_table[t.corners.y].xyz
        + t.weights.z * print_table[t.corners.z].xyz
        + t.weights.w * print_table[t.corners.w].xyz;
    return printed + params.print_offsets.xyz;
}

// ---------------------------------------------------------------------------
// 第 15 节 L5 扫描
// ---------------------------------------------------------------------------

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
fn film(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let x = textureLoad(input_image, id.xy, 0).rgb;
    let p = develop_paper(print_exposure(develop_negative(negative_exposure(x))));
    textureStore(output_image, id.xy, vec4<f32>(scan_rgb(scan_xyz(p)), 1.0));
}
