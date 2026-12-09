// 输入转换（线性浮点分支，v5）：直接读取线性浮点纹理（Rgba16Float / Rgba32Float）→ 面积平均 →
// 乘矩阵转到工作空间（线性 Rec.2020，D65）。
//
// 规格：docs/specs/input-transform.md（v8）；f64 参考实现：reference.rs。
// 与 input_transform.wgsl 共享相同的面积平均与工作空间矩阵算法；不经过 1D 查表，保留 < 0 或 > 1.0
// 的扩展线性场景值（供 iOS Core Image 等线性浮点解码器使用，D-24）。

struct Params {
    // 规格 3.3 的矩阵 M，按行存，每行第 4 个分量不用。
    rows: array<vec4<f32>, 3>,
    // 图块区域：xy = 在整幅目标中的左上角偏移，zw = 整幅目标尺寸（0 表示按 output_image 尺寸整幅渲染）。
    region: vec4<u32>,
}

@group(0) @binding(0) var source_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: Params;

fn load_linear(p: vec2<u32>) -> vec3<f32> {
    return textureLoad(source_image, p, 0).rgb;
}

// 规格 3.2：o(i) = max(0, min((i+1)·size, (x+1)·source) − max(i·size, x·source))。
fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let lo = max(i * size, x * source);
    let hi = min((i + 1u) * size, (x + 1u) * source);
    return select(0u, hi - lo, hi > lo);
}

// 规格 3.2：权重 o / source；o = source（1:1）时直接取 1、不做除法。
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
