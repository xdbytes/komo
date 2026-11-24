// 测试专用的负片探针入口：拼在 negative.wgsl 后面，用于逐级比对 L1、DIR 化学扩散 c_bar、
// 以及纯整数颗粒 PRNG（要求逐位一致）。

@group(0) @binding(9) var<storage, read_write> probe_out: array<vec4<f32>>;
@group(0) @binding(10) var<storage, read_write> probe_u32: array<vec4<u32>>;

// 逐像素 L1 lg H（不经过散射/光晕，验证基本 L1 公式与 M3 阈值）。
@compute @workgroup_size(8, 8)
fn probe_l1(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let x = textureLoad(tex_a, id.xy, 0).rgb;
    let e = linear_exposure(x);
    let log_h = lg(max(e, vec3<f32>(MIN_EXPOSURE))) + params.l1.y;
    probe_out[id.y * size.x + id.x] = vec4<f32>(log_h, 0.0);
}

// 逐像素 L2 c0（不经过散射/光晕/DIR/颗粒，验证基本 L2 查表）。
@compute @workgroup_size(8, 8)
fn probe_l2(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let x = textureLoad(tex_a, id.xy, 0).rgb;
    let e = linear_exposure(x);
    let log_h = lg(max(e, vec3<f32>(MIN_EXPOSURE))) + params.l1.y;
    // 注意：probe_l2 需要在 table_b 绑定 negative_curve（table_a 是 exposure_table）。
    let t = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    let c0 = lookup_table_b(t);
    probe_out[id.y * size.x + id.x] = vec4<f32>(c0, 0.0);
}

// 颗粒纯整数 PRNG 探针：输出每个像素通道 0 的 4 个 24 位整数采样，验证与 Rust 参考逐位相同。
@compute @workgroup_size(8, 8)
fn probe_grain_u32(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = params.tile_info.zw;
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let gxy = id.xy + params.tile_info.xy;
    probe_u32[id.y * full.x + id.x] = vec4<u32>(
        grain_u32(gxy.x, gxy.y, 0u, 0u),
        grain_u32(gxy.x, gxy.y, 1u, 1u),
        grain_u32(gxy.x, gxy.y, 2u, 2u),
        grain_u32(gxy.x, gxy.y, 0u, 3u),
    );
}
