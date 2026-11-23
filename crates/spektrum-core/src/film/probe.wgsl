// 逐级对比测试专用的入口，只在测试里接在 film.wgsl 后面编译，不进发行版。
// 每个入口从输入走到某一级，把这一级的结果按行优先写进 probe，每像素一个 vec4（第 4 个分量不用）。

@group(0) @binding(8) var<storage, read_write> probe: array<vec4<f32>>;

fn probe_index(gid: vec3<u32>) -> i32 {
    let dims = textureDimensions(input_image);
    if gid.x >= dims.x || gid.y >= dims.y {
        return -1;
    }
    return i32(gid.y * dims.x + gid.x);
}

fn probe_input(gid: vec3<u32>) -> vec3<f32> {
    return textureLoad(input_image, gid.xy, 0).rgb;
}

// L1：负片三层 lg H。
@compute @workgroup_size(8, 8)
fn probe_log_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(negative_exposure(probe_input(gid)), 0.0);
}

// L2：负片染料量 c。
@compute @workgroup_size(8, 8)
fn probe_c(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(develop_negative(negative_exposure(probe_input(gid))), 0.0);
}

// L3：相纸三层 lg H′。
@compute @workgroup_size(8, 8)
fn probe_log_h_print(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    let c = develop_negative(negative_exposure(probe_input(gid)));
    probe[index] = vec4<f32>(print_exposure(c), 0.0);
}

// L4：相纸染料量 p。
@compute @workgroup_size(8, 8)
fn probe_p(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    let c = develop_negative(negative_exposure(probe_input(gid)));
    probe[index] = vec4<f32>(develop_paper(print_exposure(c)), 0.0);
}

// L5：XYZ。
@compute @workgroup_size(8, 8)
fn probe_xyz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    let c = develop_negative(negative_exposure(probe_input(gid)));
    probe[index] = vec4<f32>(scan_xyz(develop_paper(print_exposure(c))), 0.0);
}
