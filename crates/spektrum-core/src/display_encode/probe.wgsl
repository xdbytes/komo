// 逐级对比测试专用的入口，只在测试里接在 display_encode.wgsl 后面编译，不进发行版。
// 每个入口把一级的中间结果按行优先写进 probe，每像素一个 vec4（第 4 个分量不用）。

@group(0) @binding(4) var<storage, read_write> probe: array<vec4<f32>>;

fn probe_index(gid: vec3<u32>) -> i32 {
    let dims = textureDimensions(input_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return -1;
    }
    return i32(gid.y * dims.x + gid.x);
}

// 规格 3.0 + 3.0.1 + 3.1 + 3.2 的输出 V。
@compute @workgroup_size(8, 8)
fn probe_encoded(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if (index < 0) {
        return;
    }
    let rgb = to_display_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    probe[index] = vec4<f32>(encode_transfer(clip(gamut_compress(rgb))), 0.0);
}

// 规格 3.3 的输出 n。
@compute @workgroup_size(8, 8)
fn probe_noise(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if (index < 0) {
        return;
    }
    probe[index] = vec4<f32>(dither_noise(gid.x, gid.y), 0.0);
}
