// 输入转换：16 位或 8 位码值 → 查表线性化 → 面积平均 → 乘矩阵转到工作空间（线性 Rec.2020，D65）。
//
// 规格：docs/specs/input-transform.md（v8）；f64 参考实现：reference.rs。
// 每个函数对应规格里的一节，名字和参考实现一样。改这里要同步改规格和参考实现，
// 逐级对比测试会抓出不一致；有意改变输出时要重新生成金样图（cargo update-golden）。

override IS_8BIT: bool = false;

struct Params {
    // 规格 3.3 的矩阵 M，按行存；第一行的第 4 个分量是“A 通道是分母”（规格 3.1），另两行的不用。
    rows: array<vec4<f32>, 3>,
    // 图块区域：xy = 在整幅目标中的左上角偏移，zw = 整幅目标尺寸（0 表示按 output_image 尺寸整幅渲染）。
    region: vec4<u32>,
}

@group(0) @binding(0) var source_image: texture_2d<u32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
// 规格 3.1 的表：前 3 × 65536 项为 16 位输入表，后 3 × 256 项为 8 位输入表（v4）。
// 均由参考实现的 f64 值四舍五入成 f32。
@group(0) @binding(2) var<storage, read> linear_table: array<f32>;
@group(0) @binding(3) var<uniform> params: Params;

const TABLE_SIZE_16: u32 = 65536u;
const TABLE_SIZE_8: u32 = 256u;
const TABLE_OFFSET_8: u32 = 3u * TABLE_SIZE_16;

// 规格 3.1：查表线性化（16 位走前段，8 位走后段 256 项表）。
fn linearize(code: vec3<u32>) -> vec3<f32> {
    if (IS_8BIT) {
        return vec3<f32>(
            linear_table[TABLE_OFFSET_8 + code.r],
            linear_table[TABLE_OFFSET_8 + TABLE_SIZE_8 + code.g],
            linear_table[TABLE_OFFSET_8 + 2u * TABLE_SIZE_8 + code.b],
        );
    }
    return vec3<f32>(
        linear_table[code.r],
        linear_table[TABLE_SIZE_16 + code.g],
        linear_table[2u * TABLE_SIZE_16 + code.b],
    );
}

// 规格 3.1（v6）：相机说明的 A 通道是分母，A = 65535 的像素照旧查表（逐位相同）。
fn load_linear(p: vec2<u32>) -> vec3<f32> {
    let code = textureLoad(source_image, p, 0);
    if (params.rows[0].w != 0.0 && code.a != 65535u) {
        return vec3<f32>(code.rgb) / f32(max(code.a, 1u));
    }
    return linearize(code.rgb);
}

// 规格 3.2：o(i) = max(0, min((i+1)·size, (x+1)·source) − max(i·size, x·source))。
// 所有乘积都不超过 source·size ≤ 2²⁸，u32 不会溢出。
fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let lo = max(i * size, x * source);
    let hi = min((i + 1u) * size, (x + 1u) * source);
    return select(0u, hi - lo, hi > lo);
}

// 规格 3.2：权重 o / source。o = source 只在 size = source 时出现，这时直接取 1、不做除法：
// 有的后端把除法换成乘倒数，source · (1/source) 不一定正好是 1。
fn area_weight(o: u32, source: u32) -> f32 {
    return select(f32(o) / f32(source), 1.0, o == source);
}

// 规格 3.2：面积平均。先对每一行求和，再把各行加起来。
fn area_average(xy: vec2<u32>, source: vec2<u32>, size: vec2<u32>) -> vec3<f32> {
    let i0 = (xy.x * source.x) / size.x;
    let i1 = ((xy.x + 1u) * source.x - 1u) / size.x;
    let j0 = (xy.y * source.y) / size.y;
    let j1 = ((xy.y + 1u) * source.y - 1u) / size.y;
    var sum = vec3<f32>(0.0);
    for (var j = j0; j <= j1; j = j + 1u) {
        var row = vec3<f32>(0.0);
        for (var i = i0; i <= i1; i = i + 1u) {
            let wx = area_weight(area_overlap(i, xy.x, source.x, size.x), source.x);
            row = row + wx * load_linear(vec2<u32>(i, j));
        }
        let wy = area_weight(area_overlap(j, xy.y, source.y, size.y), source.y);
        sum = sum + wy * row;
    }
    return sum;
}

// 规格 3.3：out = M · A。
fn to_working_space(a: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rows[0].xyz, a),
        dot(params.rows[1].xyz, a),
        dot(params.rows[2].xyz, a),
    );
}

@compute @workgroup_size(8, 8)
fn transform(@builtin(global_invocation_id) gid: vec3<u32>) {
    let tex_size = textureDimensions(output_image);
    if (gid.x >= tex_size.x || gid.y >= tex_size.y) {
        return;
    }
    let full_size = select(
        params.region.zw,
        tex_size,
        params.region.z == 0u || params.region.w == 0u,
    );
    let average = area_average(gid.xy + params.region.xy, textureDimensions(source_image), full_size);
    textureStore(output_image, gid.xy, vec4<f32>(to_working_space(average), 1.0));
}
