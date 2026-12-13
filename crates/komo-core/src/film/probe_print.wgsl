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

// L3：相纸三层 lg H′（含第 27.2 节的影调）。
fn probe_toned_log_h(c: vec3<f32>) -> vec3<f32> {
    let log_h = print_exposure(c);
    if tone_active() {
        return optical_tone(log_h);
    }
    return log_h;
}

@compute @workgroup_size(8, 8)
fn probe_log_h_print(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(probe_toned_log_h(probe_c_input(gid)), 0.0);
}

// L4：相纸染料量 p。
@compute @workgroup_size(8, 8)
fn probe_p(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(develop_paper(probe_toned_log_h(probe_c_input(gid))), 0.0);
}

// L5：XYZ（第 27.3 节的色彩之前）。
@compute @workgroup_size(8, 8)
fn probe_xyz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(scan_xyz(develop_paper(probe_toned_log_h(probe_c_input(gid)))), 0.0);
}

// 第 27.3 节：输入当成工作空间线性 RGB，只做 Oklab 的色彩、色彩深度（不管 tone_flags.z，单独隔离这一级）。
@compute @workgroup_size(8, 8)
fn probe_oklab_color(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(apply_oklab_color(probe_c_input(gid)), 0.0);
}

// 第 27.4 节：输入当成工作空间线性 RGB，只做四通道色调曲线查表（不管 curve_flags.x，单独隔离这一级）。
@compute @workgroup_size(8, 8)
fn probe_tone_curve(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(apply_tone_curve(probe_c_input(gid)), 0.0);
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

// 黑白（第 22.7 节）：号数插值后的相纸密度 D_g（输入的第 0 个通道是净银密度 d）。
@compute @workgroup_size(8, 8)
fn probe_bw_density(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    var u = params.print_offsets.x - probe_c_input(gid).x;
    if tone_active() {
        u = -tone_shape_1(-u);
    }
    let k = u32(params.print_offsets.y);
    let t = params.print_offsets.z;
    let density = (1.0 - t) * grade_lookup(k, u) + t * grade_lookup(k + 1u, u);
    probe[index] = vec4<f32>(u, density, 0.0, 0.0);
}

// 彩色负片底片直扫（第 23.2 节）：33³ 四面体去串色净密度 u(c)。
@compute @workgroup_size(8, 8)
fn probe_direct_neg_unmix(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = probe_index(gid);
    if index < 0 {
        return;
    }
    probe[index] = vec4<f32>(direct_neg_unmix(probe_c_input(gid)), 0.0);
}
