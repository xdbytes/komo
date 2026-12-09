// 逐级对比测试专用的入口，只在测试里接在 input_transform.wgsl 后面编译，不进发行版。
// 每个入口把一级的中间结果按行优先写进 probe，每像素一个 vec4（第 4 个分量不用）。

@group(0) @binding(4) var<storage, read_write> probe: array<vec4<f32>>;

// 规格 3.1 的输出 L，原图尺寸。
@compute @workgroup_size(8, 8)
fn probe_linear(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(source_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    probe[gid.y * dims.x + gid.x] = vec4<f32>(load_linear(gid.xy), 0.0);
}

// 规格 3.2 的输出 A，渲染尺寸（取输出纹理的尺寸）。
@compute @workgroup_size(8, 8)
fn probe_average(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = textureDimensions(output_image);
    if (gid.x >= size.x || gid.y >= size.y) {
        return;
    }
    let average = area_average(gid.xy, textureDimensions(source_image), size);
    probe[gid.y * size.x + gid.x] = vec4<f32>(average, 0.0);
}
