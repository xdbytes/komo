// 测试专用的负片探针入口：拼在 negative.wgsl 后面，用于逐级比对 L1、L2 以及
// Phase 4A 物理瓦片 SAT 颗粒单像素无量纲采样值（3 层 D4 单纯形 + Q14 i32 SAT 面积积分）。

@group(0) @binding(9) var<storage, read_write> probe_out: array<vec4<f32>>;
// probe_l2 的染料量曲线（0..4096 为 C_gray）：table_a、table_b 是校正后和未校正的曝光表，L1 要用。
@group(0) @binding(10) var<storage, read> probe_curve: array<vec4<f32>>;

fn lookup_probe_curve(t: CurveTaps) -> vec3<f32> {
    return vec3<f32>(
        probe_curve[t.index.x].x * (1.0 - t.fraction.x) + probe_curve[t.index.x + 1u].x * t.fraction.x,
        probe_curve[t.index.y].y * (1.0 - t.fraction.y) + probe_curve[t.index.y + 1u].y * t.fraction.y,
        probe_curve[t.index.z].z * (1.0 - t.fraction.z) + probe_curve[t.index.z + 1u].z * t.fraction.z,
    );
}

// 逐像素 L1 lg H（含入片前白平衡与第 4 青感层 .w，不经过散射/光晕，验证基本 L1 公式与第 4.6、24.3、27.1 节）。
@compute @workgroup_size(8, 8)
fn probe_l1(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let e = linear_exposure_wb(textureLoad(tex_a, id.xy, 0).rgb);
    let log_h = lg(max(e.xyz, vec3<f32>(MIN_EXPOSURE))) + params.log_h_offset.xyz;
    let log_h_cl = select(0.0, log2(max(e.w, MIN_EXPOSURE)) * LOG10_2 + params.l1.y, params.inv_cmax.w > 0.5);
    probe_out[id.y * size.x + id.x] = vec4<f32>(log_h, log_h_cl);
}

// 逐像素 L2 c0（不经过散射/光晕/DIR/颗粒，验证基本 L2 查表）。
@compute @workgroup_size(8, 8)
fn probe_l2(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let e = linear_exposure_wb(textureLoad(tex_a, id.xy, 0).rgb);
    let log_h = lg(max(e.xyz, vec3<f32>(MIN_EXPOSURE))) + params.log_h_offset.xyz;
    let t = curve_taps(log_h, vec3<f32>(params.curve.x), vec3<f32>(params.curve.y), CURVE_POINTS);
    let c0 = lookup_probe_curve(t);
    probe_out[id.y * size.x + id.x] = vec4<f32>(c0, 0.0);
}

// Phase 4A 颗粒瓦片 SAT 采样探针：对 tex_a 里的染料量 c 仅计算 3 层 D4 单纯形无量纲残差，
// 用于逐级隔离比对 GPU 与 f64 参考的 SAT 采样精度（规格第 26.5 节）。
@compute @workgroup_size(8, 8)
fn probe_grain_unit(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex_a);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(tex_a, id.xy, 0).rgb;
    let gxy = id.xy + params.tile_info.xy;
    let pt = grain.scale.x;
    let m = f32(GRAIN_TILE_SIZE);
    let pt_mod = pt - m * floor(pt / m);
    let x0 = f32(gxy.x) * pt;
    let y0 = f32(gxy.y) * pt;
    let rx = x0 - m * floor(x0 / m);
    let ry = y0 - m * floor(y0 / m);
    let tri = simplex_vertices(x0 + 0.5 * pt, y0 + 0.5 * pt);
    let u0 = sample_channel_unit(0u, c.x, params.inv_cmax.x, tri, rx, ry, pt_mod);
    let u1 = select(sample_channel_unit(1u, c.y, params.inv_cmax.y, tri, rx, ry, pt_mod), u0, params.bw.y != 0u);
    let u2 = select(sample_channel_unit(2u, c.z, params.inv_cmax.z, tri, rx, ry, pt_mod), u0, params.bw.y != 0u);
    probe_out[id.y * size.x + id.x] = vec4<f32>(u0, u1, u2, 0.0);
}
