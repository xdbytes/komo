// 通用空间算子：1D 可分离对称卷积（clamp-to-edge；逐像素卷积的垂直一遍在
// negative.wgsl 里和别的步骤合在一起，这里的垂直一遍只给 DIR 的低分辨率格子用）+ 光晕的三级高斯 +
// DIR 化学扩散的降采样和插值（第 19.3 节）+ DIR 直接卷积的工作组共享内存版（文件末尾，原生端半径 ≥ 5 时用）。
//
// 规格：docs/specs/film-model.md 第 19 节；f64 参考实现：spatial.rs。

const MAX_KERNEL_RADIUS: u32 = 64u;

struct ConvolveParams {
    // xyz 为红/绿/蓝三层各自的半宽，w 为三层半宽的最大值（用于向量化统一循环，超出半宽的权重补 0）。
    radii: vec4<u32>,
    // 对称半核权重：weights[d].xyz 对应距离 d ∈ [0, 64] 的三通道权重，满足 w[0] + 2 Σ w[d] = 1。
    weights: array<vec4<f32>, 65>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> conv: ConvolveParams;

// 1D 水平对称卷积（四通道向量化，clamp-to-edge；.w 供第 4 青感层复用绿层乳剂散射核）。
@compute @workgroup_size(8, 8)
fn convolve_h(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let max_x = i32(size.x) - 1;
    let x = i32(id.x);
    let y = i32(id.y);
    let max_r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    var acc = conv.weights[0] * textureLoad(src_tex, vec2<i32>(x, y), 0);
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(src_tex, vec2<i32>(clamp(x - d, 0, max_x), y), 0);
        let b = textureLoad(src_tex, vec2<i32>(clamp(x + d, 0, max_x), y), 0);
        acc = acc + conv.weights[d] * (a + b);
    }
    textureStore(dst_tex, id.xy, acc);
}

// 1D 垂直对称卷积（三通道向量化，clamp-to-edge）：DIR 的低分辨率格子。
@compute @workgroup_size(8, 8)
fn convolve_v(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let max_y = i32(size.y) - 1;
    let x = i32(id.x);
    let y = i32(id.y);
    let max_r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    var acc = conv.weights[0].xyz * textureLoad(src_tex, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(src_tex, vec2<i32>(x, clamp(y - d, 0, max_y)), 0).rgb;
        let b = textureLoad(src_tex, vec2<i32>(x, clamp(y + d, 0, max_y)), 0).rgb;
        acc = acc + conv.weights[d].xyz * (a + b);
    }
    textureStore(dst_tex, id.xy, vec4<f32>(acc, 1.0));
}

// ---------------------------------------------------------------------------
// DIR 化学扩散的降采样和竖向插值（第 19.3 节）：横向插值在 negative.wgsl 里
// ---------------------------------------------------------------------------

struct DirParams {
    // x：降采样倍数 m；y：降采样的抽头数。
    shape: vec4<u32>,
    // xy：格子第一格的整图编号；z：降采样的第一个抽头相对 `编号 · m` 的偏移。
    grid: vec4<i32>,
    // xy：当前纹理左上角的整图坐标。
    origin: vec4<i32>,
    // 降采样的权重，decimation[n].x。
    decimation: array<vec4<f32>, 32>,
    // 插值的四个权重，下标是整图坐标除以 m 的余数。
    interpolation: array<vec4<f32>, 8>,
}

@group(0) @binding(6) var<uniform> dir: DirParams;

@compute @workgroup_size(8, 8)
fn dir_down_h(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let max_x = i32(textureDimensions(src_tex).x) - 1;
    let x0 = (dir.grid.x + i32(id.x)) * i32(dir.shape.x) + dir.grid.z - dir.origin.x;
    var acc = vec3<f32>(0.0);
    for (var n = 0; n < i32(dir.shape.y); n = n + 1) {
        let value = textureLoad(src_tex, vec2<i32>(clamp(x0 + n, 0, max_x), i32(id.y)), 0).rgb;
        acc = acc + dir.decimation[n].x * value;
    }
    textureStore(dst_tex, id.xy, vec4<f32>(acc, 1.0));
}

@compute @workgroup_size(8, 8)
fn dir_down_v(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let max_y = i32(textureDimensions(src_tex).y) - 1;
    let y0 = (dir.grid.y + i32(id.y)) * i32(dir.shape.x) + dir.grid.z - dir.origin.y;
    var acc = vec3<f32>(0.0);
    for (var n = 0; n < i32(dir.shape.y); n = n + 1) {
        let value = textureLoad(src_tex, vec2<i32>(i32(id.x), clamp(y0 + n, 0, max_y)), 0).rgb;
        acc = acc + dir.decimation[n].x * value;
    }
    textureStore(dst_tex, id.xy, vec4<f32>(acc, 1.0));
}

@compute @workgroup_size(8, 8)
fn dir_up_v(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let m = i32(dir.shape.x);
    let g = i32(id.y) + dir.origin.y;
    let cell = g / m;
    let phase = g - cell * m;
    // 相位在格子中心之前的像素用前一格起的四格。
    let j = cell + select(-1, -2, 2 * phase < m - 1) - dir.grid.y;
    let w = dir.interpolation[phase];
    let x = i32(id.x);
    let acc = w.x * textureLoad(src_tex, vec2<i32>(x, j), 0).rgb
        + w.y * textureLoad(src_tex, vec2<i32>(x, j + 1), 0).rgb
        + w.z * textureLoad(src_tex, vec2<i32>(x, j + 2), 0).rgb
        + w.w * textureLoad(src_tex, vec2<i32>(x, j + 3), 0).rgb;
    textureStore(dst_tex, id.xy, vec4<f32>(acc, 1.0));
}

// ---------------------------------------------------------------------------
// 光晕（第 19.2 节）：三级高斯，各横、竖一遍，逐级在前一级的结果上再模糊；最后一遍把三级按权重加起来
// ---------------------------------------------------------------------------

struct HalationParams {
    // x：核半宽（样数）；y：取样间隔（像素）。
    shape: vec4<u32>,
    // 三级的权重（xyz）。
    mix: vec4<f32>,
    // 对称半核权重，weights[d].x 对应第 d 个样。
    weights: array<vec4<f32>, 65>,
}

@group(0) @binding(3) var<uniform> halation: HalationParams;
@group(0) @binding(4) var level_1: texture_2d<f32>;
@group(0) @binding(5) var level_2: texture_2d<f32>;

fn halation_sum_v(xy: vec2<u32>, height: u32) -> vec3<f32> {
    let max_y = i32(height) - 1;
    let x = i32(xy.x);
    let y = i32(xy.y);
    let step = i32(halation.shape.y);
    var acc = halation.weights[0].x * textureLoad(src_tex, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= i32(halation.shape.x); d = d + 1) {
        let o = d * step;
        let a = textureLoad(src_tex, vec2<i32>(x, clamp(y - o, 0, max_y)), 0).rgb;
        let b = textureLoad(src_tex, vec2<i32>(x, clamp(y + o, 0, max_y)), 0).rgb;
        acc = acc + halation.weights[d].x * (a + b);
    }
    return acc;
}

@compute @workgroup_size(8, 8)
fn halation_h(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let max_x = i32(size.x) - 1;
    let x = i32(id.x);
    let y = i32(id.y);
    let step = i32(halation.shape.y);
    var acc = halation.weights[0].x * textureLoad(src_tex, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= i32(halation.shape.x); d = d + 1) {
        let o = d * step;
        let a = textureLoad(src_tex, vec2<i32>(clamp(x - o, 0, max_x), y), 0).rgb;
        let b = textureLoad(src_tex, vec2<i32>(clamp(x + o, 0, max_x), y), 0).rgb;
        acc = acc + halation.weights[d].x * (a + b);
    }
    textureStore(dst_tex, id.xy, vec4<f32>(acc, 1.0));
}

// 前两级的竖向。
@compute @workgroup_size(8, 8)
fn halation_v(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    textureStore(dst_tex, id.xy, vec4<f32>(halation_sum_v(id.xy, size.y), 1.0));
}

// 第三级的竖向，连同前两级按权重加起来，得光晕低频图。
@compute @workgroup_size(8, 8)
fn halation_v_mix(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let sum = halation.mix.x * textureLoad(level_1, id.xy, 0).rgb
        + halation.mix.y * textureLoad(level_2, id.xy, 0).rgb
        + halation.mix.z * halation_sum_v(id.xy, size.y);
    textureStore(dst_tex, id.xy, vec4<f32>(sum, 1.0));
}

// ---------------------------------------------------------------------------
// DIR 直接卷积的工作组共享内存版（第 19.3 节，2026-12-03 引擎性能审计第 2 条）
// ---------------------------------------------------------------------------
//
// 和 convolve_h / convolve_v（以及 negative.wgsl 的 convolve_v_tex_c）是同一个卷积、同一个求和顺序：
// `w0·c + Σ_{d=1..r} w_d·(a + b)`，越界同样夹到边上，输出逐位相同（film/tests/gpu.rs 的专项测试守着）。
// 区别只在取数：一个工作组先把一段 64 + 2r 个纹素读进共享内存，抽头再从共享内存读，不再每个抽头读
// 一次 16 字节的显存纹素。只有原生端、DIR 三层最大半径 ≥ 5 时用（film/gpu.rs `DIR_SMEM_MIN_RADIUS`）；
// wasm32 上一律走 convolve_h + 末遍竖向的老路径（浏览器强制清零工作组内存，要等三家实测）。
//
// 共享内存不变量（原生端据此关掉 naga 的工作组清零，film/gpu.rs `make_compute_no_workgroup_zero`）：
// 每行（列）只读自己那一段的第 [0, 64 + 2r) 项，这一段在屏障前由本行（列）的 64 个线程按步长 64
// 全部写过；屏障前没有提前 return（越界的线程把坐标夹到边上照样读写）。不关清零的话，naga 让 0 号
// 线程单独清这 12 KiB，在 Metal、DX12 和不支持 Vulkan 1.3 的驱动上慢约 100 倍。

// 每个工作组沿卷积方向覆盖的像素数。
const SMEM_RUN: i32 = 64;
// 每行（列）在共享内存里的跨度：SMEM_RUN + 2 * MAX_KERNEL_RADIUS。
const SMEM_STRIDE: i32 = 192;
// 4 行（列）× SMEM_STRIDE 个 vec4<f32>，共 12 KiB（WebGPU 默认上限 16 KiB）。
var<workgroup> smem: array<vec4<f32>, 768>;

// 1D 水平对称卷积（四通道，同 convolve_h）：工作组 64×4，每行 64 个输出像素。
@compute @workgroup_size(64, 4)
fn convolve_h_smem(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let size = textureDimensions(dst_tex);
    let max_x = i32(size.x) - 1;
    let max_y = i32(size.y) - 1;
    let r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    let x0 = i32(wg.x) * SMEM_RUN;
    let y = i32(wg.y * 4u + lid.y);
    let yc = min(y, max_y);
    let span = SMEM_RUN + 2 * r;
    let row = i32(lid.y) * SMEM_STRIDE;
    for (var i = i32(lid.x); i < span; i = i + SMEM_RUN) {
        smem[row + i] = textureLoad(src_tex, vec2<i32>(clamp(x0 - r + i, 0, max_x), yc), 0);
    }
    workgroupBarrier();
    let x = x0 + i32(lid.x);
    if x > max_x || y > max_y {
        return;
    }
    let c = row + i32(lid.x) + r;
    var acc = conv.weights[0] * smem[c];
    for (var d = 1; d <= r; d = d + 1) {
        acc = acc + conv.weights[d] * (smem[c - d] + smem[c + d]);
    }
    textureStore(dst_tex, vec2<i32>(x, y), acc);
}

// 1D 垂直对称卷积（三通道，同 convolve_v / convolve_v_tex_c）：工作组 4×64，每列 64 个输出像素。
@compute @workgroup_size(4, 64)
fn convolve_v_smem(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let size = textureDimensions(dst_tex);
    let max_x = i32(size.x) - 1;
    let max_y = i32(size.y) - 1;
    let r = i32(min(conv.radii.w, MAX_KERNEL_RADIUS));
    let y0 = i32(wg.y) * SMEM_RUN;
    let x = i32(wg.x * 4u + lid.x);
    let xc = min(x, max_x);
    let span = SMEM_RUN + 2 * r;
    let col = i32(lid.x) * SMEM_STRIDE;
    for (var i = i32(lid.y); i < span; i = i + SMEM_RUN) {
        smem[col + i] = textureLoad(src_tex, vec2<i32>(xc, clamp(y0 - r + i, 0, max_y)), 0);
    }
    workgroupBarrier();
    let y = y0 + i32(lid.y);
    if x > max_x || y > max_y {
        return;
    }
    let c = col + i32(lid.y) + r;
    var acc = conv.weights[0].xyz * smem[c].rgb;
    for (var d = 1; d <= r; d = d + 1) {
        acc = acc + conv.weights[d].xyz * (smem[c - d].rgb + smem[c + d].rgb);
    }
    textureStore(dst_tex, vec2<i32>(x, y), vec4<f32>(acc, 1.0));
}
