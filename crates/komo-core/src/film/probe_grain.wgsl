// 测试专用的成片域颗粒探针入口：拼在 grain.wgsl 后面，验证纯整数哈希逐位一致与噪声场对齐。

@group(0) @binding(3) var<storage, read_write> probe_u32: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> probe_f32: array<vec4<f32>>;

// 细尺度 4 通道纯整数 4 字节之和探针（要求与 Rust 参考逐位相同）。
@compute @workgroup_size(8, 8)
fn probe_grain_sums4(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(src_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let g = id.xy + params.info.xy;
    probe_u32[id.y * size.x + id.x] = hash_sums4(g.x, g.y, 0u, params.info.z);
}

// 粗尺度单通道纯整数 4 字节之和探针（要求与 Rust 参考逐位相同）。
@compute @workgroup_size(8, 8)
fn probe_grain_sum1(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(src_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let g = id.xy + params.info.xy;
    probe_u32[id.y * size.x + id.x] = vec4<u32>(hash_sum1(g.x, g.y, 1u, params.info.z), 0u, 0u, 0u);
}

// 粗尺度 B 样条插值场探针（对比 f64 参考）。
@compute @workgroup_size(16, 16)
fn probe_grain_bspline_field(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let group = id.xy - local.xy;
    let base_i = fill_coarse_bspline_tile(group, index);
    workgroupBarrier();
    let size = textureDimensions(src_tex);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let zc = eval_coarse_bspline(id.xy + params.info.xy, base_i);
    probe_f32[id.y * size.x + id.x] = vec4<f32>(zc, 0.0, 0.0, 0.0);
}
