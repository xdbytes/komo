// 印放环节逐级对比探针，只在测试里接在 print.wgsl 后面编译，不进发行版。

@group(0) @binding(6) var<storage, read_write> probe: array<vec4<f32>>;

fn probe_index(gid: vec3<u32>) -> i32 {
    let dims = textureDimensions(input_image);
    if gid.x >= dims.x || gid.y >= dims.y {
        return -1;
    }
    return i32(gid.y * dims.x + gid.x);
}

fn probe_c_input(gid: vec3<u32>) -> vec3<f32> {
    return textureLoad(input_image, gid.xy, 0).rgb;
}

// L3：相纸三层 lg H′。
@compute @workgroup_size(8, 8)
fn probe_log_h_print(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(print_exposure(probe_c_input(gid)), 0.0);
}

// L4：相纸染料量 p。
@compute @workgroup_size(8, 8)
fn probe_p(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(develop_paper(print_exposure(probe_c_input(gid))), 0.0);
}

// L5：XYZ。
@compute @workgroup_size(8, 8)
fn probe_xyz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(scan_xyz(develop_paper(print_exposure(probe_c_input(gid)))), 0.0);
}

// 反转片直扫 L5：XYZ（输入即正片染料量 c，跳过 L3/L4）。
@compute @workgroup_size(8, 8)
fn probe_reversal_xyz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(scan_xyz(probe_c_input(gid)), 0.0);
}
