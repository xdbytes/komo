// 通用空间算子：精确面积平均降采样 + 1D 可分离对称卷积的水平一遍（clamp-to-edge，
// 垂直一遍在 negative.wgsl 里和别的步骤合在一起）+ 光晕的三级高斯。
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

fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let lo = max(i * size, x * source);
    let hi = min((i + 1u) * size, (x + 1u) * source);
    return select(0u, hi - lo, hi > lo);
}

fn area_weight(o: u32, source: u32) -> f32 {
    return select(f32(o) / f32(source), 1.0, o == source);
}

// 精确面积平均降采样（用于片基反射光晕的 ≤ 512 px 网格）。
@compute @workgroup_size(8, 8)
fn downsample_area(@builtin(global_invocation_id) id: vec3<u32>) {
    let dst_size = textureDimensions(dst_tex);
    if id.x >= dst_size.x || id.y >= dst_size.y {
        return;
    }
    let src_size = textureDimensions(src_tex);
    let i0 = (id.x * src_size.x) / dst_size.x;
    let i1 = ((id.x + 1u) * src_size.x - 1u) / dst_size.x;
    let j0 = (id.y * src_size.y) / dst_size.y;
    let j1 = ((id.y + 1u) * src_size.y - 1u) / dst_size.y;
    var sum = vec3<f32>(0.0);
    for (var j = j0; j <= j1; j = j + 1u) {
        var row = vec3<f32>(0.0);
        for (var i = i0; i <= i1; i = i + 1u) {
            let wx = area_weight(area_overlap(i, id.x, src_size.x, dst_size.x), src_size.x);
            row = row + wx * textureLoad(src_tex, vec2<u32>(i, j), 0).rgb;
        }
        let wy = area_weight(area_overlap(j, id.y, src_size.y, dst_size.y), src_size.y);
        sum = sum + wy * row;
    }
    textureStore(dst_tex, id.xy, vec4<f32>(sum, 1.0));
}

// 1D 水平对称卷积（三通道向量化，clamp-to-edge）。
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
    var acc = conv.weights[0].xyz * textureLoad(src_tex, vec2<i32>(x, y), 0).rgb;
    for (var d = 1; d <= max_r; d = d + 1) {
        let a = textureLoad(src_tex, vec2<i32>(clamp(x - d, 0, max_x), y), 0).rgb;
        let b = textureLoad(src_tex, vec2<i32>(clamp(x + d, 0, max_x), y), 0).rgb;
        acc = acc + conv.weights[d].xyz * (a + b);
    }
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
