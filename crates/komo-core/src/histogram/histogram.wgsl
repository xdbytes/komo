// 实时直方图计算着色器（规格 docs/specs/histogram.md v1）。
// 在固定 ≤ 128×128 均匀网格上采样显示编码输出的 rgba8unorm 纹理，经工作组共享内存归约后
// 写出 260 个 u32（1,040 字节）原始计数缓冲，与 CPU 参考实现逐位相同。

struct Params {
    grid_w: u32,
    grid_h: u32,
    // 0 = RGBA，1 = BGRA（交换 R/B）。
    swap_rb: u32,
    _pad: u32,
    // 可选统计子区域 [x, y, w, h]；w == 0 或 h == 0 时统计整张纹理（兼容旧调用）。
    rect_x: u32,
    rect_y: u32,
    rect_w: u32,
    rect_h: u32,
    // 可选排除子区域 [x, y, w, h]（如日期印记包围盒）；w == 0 或 h == 0 时不排除。
    excl_x: u32,
    excl_y: u32,
    excl_w: u32,
    excl_h: u32,
}

@group(0) @binding(0) var source_image: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> output_bins: array<atomic<u32>, 260>;
@group(0) @binding(2) var<uniform> params: Params;

// 0..64: R, 64..128: G, 128..192: B, 192..256: Luma, 256: shadow, 257: highlight, 258: samples。
var<workgroup> local_bins: array<atomic<u32>, 259>;

@compute @workgroup_size(16, 16)
fn compute_histogram(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) local_idx: u32,
) {
    atomicStore(&local_bins[local_idx], 0u);
    if (local_idx < 3u) {
        atomicStore(&local_bins[256u + local_idx], 0u);
    }
    workgroupBarrier();

    if (gid.x < params.grid_w && gid.y < params.grid_h) {
        let dims = textureDimensions(source_image);
        let use_rect = params.rect_w > 0u && params.rect_h > 0u;
        let rx = select(0u, min(params.rect_x, dims.x - 1u), use_rect);
        let ry = select(0u, min(params.rect_y, dims.y - 1u), use_rect);
        let rw = select(dims.x, min(params.rect_w, dims.x - rx), use_rect);
        let rh = select(dims.y, min(params.rect_h, dims.y - ry), use_rect);
        let px = rx + (gid.x * rw + (rw >> 1u)) / params.grid_w;
        let py = ry + (gid.y * rh + (rh >> 1u)) / params.grid_h;
        let excluded = params.excl_w > 0u
            && params.excl_h > 0u
            && px >= params.excl_x
            && px < params.excl_x + params.excl_w
            && py >= params.excl_y
            && py < params.excl_y + params.excl_h;
        if (!excluded) {
            let rgba = textureLoad(source_image, vec2<u32>(px, py), 0);

            let c0 = u32(clamp(rgba.r, 0.0, 1.0) * 255.0 + 0.5);
            let c1 = u32(clamp(rgba.g, 0.0, 1.0) * 255.0 + 0.5);
            let c2 = u32(clamp(rgba.b, 0.0, 1.0) * 255.0 + 0.5);

            let r = select(c0, c2, params.swap_rb != 0u);
            let g = c1;
            let b = select(c2, c0, params.swap_rb != 0u);
            let luma = (54u * r + 183u * g + 19u * b) >> 8u;

            atomicAdd(&local_bins[r >> 2u], 1u);
            atomicAdd(&local_bins[64u + (g >> 2u)], 1u);
            atomicAdd(&local_bins[128u + (b >> 2u)], 1u);
            atomicAdd(&local_bins[192u + (luma >> 2u)], 1u);

            if (r == 0u || g == 0u || b == 0u) {
                atomicAdd(&local_bins[256u], 1u);
            }
            if (r == 255u || g == 255u || b == 255u) {
                atomicAdd(&local_bins[257u], 1u);
            }
            atomicAdd(&local_bins[258u], 1u);
        }
    }

    workgroupBarrier();

    let count = atomicLoad(&local_bins[local_idx]);
    if (count != 0u) {
        atomicAdd(&output_bins[local_idx], count);
    }
    if (local_idx < 3u) {
        let extra = 256u + local_idx;
        let extra_count = atomicLoad(&local_bins[extra]);
        if (extra_count != 0u) {
            atomicAdd(&output_bins[extra], extra_count);
        }
    }
}
