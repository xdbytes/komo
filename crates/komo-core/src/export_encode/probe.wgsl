// 逐级对比测试专用的入口，只在测试里接在 export_encode.wgsl 后面编译，不进发行版。

@group(0) @binding(3) var<storage, read_write> probe: array<vec4<f32>>;

// 规格 3.0 + 3.0.1 + 3.1 + 3.2 的输出 V。
@compute @workgroup_size(8, 8)
fn probe_encoded(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(input_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let rgb = to_export_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    let encoded = transfer_encode(clip(gamut_compress(rgb)));
    probe[gid.y * dims.x + gid.x] = vec4<f32>(encoded, 0.0);
}
