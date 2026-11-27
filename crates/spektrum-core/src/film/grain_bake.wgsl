// Phase 4A 两级颗粒加速：从精确 Q14 i32 SAT 按当前帧物理像素边长 pt 与自适应步长 baked_step
// 预烘焙步长为 3 的 Rgba16Float 2D 数组纹理（规格第 26.3–26.4 节）。
//
// 每通道 17 档密度打成 6 个重叠 4 元组：
//   group 0: (B[0],  B[1],  B[2],  B[3])   覆盖 l0 = 0, 1, 2
//   group 1: (B[3],  B[4],  B[5],  B[6])   覆盖 l0 = 3, 4, 5
//   group 2: (B[6],  B[7],  B[8],  B[9])   覆盖 l0 = 6, 7, 8
//   group 3: (B[9],  B[10], B[11], B[12])  覆盖 l0 = 9, 10, 11
//   group 4: (B[12], B[13], B[14], B[15])  覆盖 l0 = 12, 13, 14
//   group 5: (B[15], B[16], B[16], B[16])  覆盖 l0 = 15
// 烘焙值先按 IEEE 754 binary16 就近取偶舍入（`round_to_f16`）再写：各后端写半浮点时自己的舍入方式不同
// （Metal 截断），舍入好的值正好能表示，写进去不再变，CPU 参考（`grain::round_to_f16`）同样舍入。

struct GrainBakeParams {
    // x = pt (pixel_um / texel_um)，yzw = 保留。
    info: vec4<f32>,
    // x = baked_step (1 / 2 / 4)，y = baked_size (256 / 128 / 64)，zw = 保留。
    grid: vec4<u32>,
}

@group(0) @binding(0) var<uniform> bake: GrainBakeParams;
@group(0) @binding(1) var<storage, read> grain_sat: array<i32>;
@group(0) @binding(2) var<storage, read> grain_meta: array<vec4<f32>>;
@group(0) @binding(3) var out_baked: texture_storage_2d_array<rgba16float, write>;

const GRAIN_TILE_PIXELS: u32 = 65536u;
const GRAIN_LEVELS: u32 = 17u;
const GRAIN_BAKED_GROUPS: u32 = 6u;

fn sat_ext(plane_base: u32, i: i32, j: i32) -> i32 {
    let kx = i >> 8u;
    let rx = u32(i & 255);
    let ky = j >> 8u;
    let ry = u32(j & 255);
    var s_xy = 0;
    if rx != 0u && ry != 0u {
        s_xy = grain_sat[plane_base + ((ry - 1u) << 8u) + (rx - 1u)];
    }
    var s_row = 0;
    if kx != 0 && ry != 0u {
        s_row = grain_sat[plane_base + ((ry - 1u) << 8u) + 255u];
    }
    var s_col = 0;
    if ky != 0 && rx != 0u {
        s_col = grain_sat[plane_base + (255u << 8u) + (rx - 1u)];
    }
    return s_xy + kx * s_row + ky * s_col;
}

// 规格第 26.4 节：按 IEEE 754 binary16 就近取偶舍入，结果仍是 f32，但能被半浮点精确表示。
// |x| ≥ 2⁻¹⁴（半浮点的最小正规数）时保留 10 位尾数：f32 尾数低 13 位就近取偶进位；
// 更小的是半浮点的非正规数，间距固定 2⁻²⁴，乘 2²⁴ 取整（`round` 恰在中点时取偶）再除回去，都是精确运算。
// 烘焙值是归一到单位 RMS 的残差，远小于半浮点的上限 65504，不处理溢出。
fn round_to_f16(x: f32) -> f32 {
    if abs(x) < 6.103515625e-5 {
        return round(x * 16777216.0) / 16777216.0;
    }
    let b = bitcast<u32>(x);
    return bitcast<f32>((b + 0x0FFFu + ((b >> 13u) & 1u)) & 0xFFFFE000u);
}

// 整数起点 (i0, j0) ∈ [0, 255]² 上边长 pt 的精确无大数相减 i32 SAT 面积均值，并乘以 48 μm 标定 scale。
fn bake_level(
    ch: u32,
    l: u32,
    i0: i32,
    j0: i32,
    i1: i32,
    j1: i32,
    fp: f32,
    inv_area: f32,
) -> f32 {
    let plane_base = (ch * GRAIN_LEVELS + l) * GRAIN_TILE_PIXELS;
    // i0, j0 ∈ [0, 255] 恒满足 kx == 0 且 ky == 0。
    var a00 = 0;
    if i0 != 0 && j0 != 0 {
        a00 = grain_sat[plane_base + (u32(j0 - 1) << 8u) + u32(i0 - 1)];
    }
    let b00 = sat_ext(plane_base, i1, j0);
    let b10 = sat_ext(plane_base, i1 + 1, j0);
    let c00 = sat_ext(plane_base, i0, j1);
    let c01 = sat_ext(plane_base, i0, j1 + 1);
    let d00 = sat_ext(plane_base, i1, j1);
    let d10 = sat_ext(plane_base, i1 + 1, j1);
    let d01 = sat_ext(plane_base, i1, j1 + 1);
    let d11 = sat_ext(plane_base, i1 + 1, j1 + 1);

    let int_box = d00 - c00 - b00 + a00;
    let col_r = (d10 - d00) - (b10 - b00);
    let row_b = (d01 - d00) - (c01 - c00);
    let q11 = d11 - d10 - d01 + d00;

    let sum = f32(int_box) + fp * f32(col_r) + fp * f32(row_b) + (fp * fp) * f32(q11);
    let scale = grain_meta[ch * GRAIN_LEVELS + l].x;
    return scale * (sum * inv_area);
}

@compute @workgroup_size(8, 8)
fn grain_bake_footprint(@builtin(global_invocation_id) id: vec3<u32>) {
    let baked_size = bake.grid.y;
    if id.x >= baked_size || id.y >= baked_size {
        return;
    }
    let step = bake.grid.x;
    let ch = id.z / GRAIN_BAKED_GROUPS;
    let group = id.z - ch * GRAIN_BAKED_GROUPS;
    let l0 = group * 3u;
    let l1 = min(l0 + 1u, GRAIN_LEVELS - 1u);
    let l2 = min(l0 + 2u, GRAIN_LEVELS - 1u);
    let l3 = min(l0 + 3u, GRAIN_LEVELS - 1u);

    let pt = bake.info.x;
    let k = i32(floor(pt));
    let fp = pt - f32(k);
    let i0 = i32(id.x * step);
    let j0 = i32(id.y * step);
    let i1 = i0 + k;
    let j1 = j0 + k;
    let inv_area = 1.0 / (pt * pt);

    let v0 = bake_level(ch, l0, i0, j0, i1, j1, fp, inv_area);
    let v1 = bake_level(ch, l1, i0, j0, i1, j1, fp, inv_area);
    let v2 = select(bake_level(ch, l2, i0, j0, i1, j1, fp, inv_area), v1, l2 == l1);
    let v3 = select(bake_level(ch, l3, i0, j0, i1, j1, fp, inv_area), v2, l3 == l2);
    let packed = vec4<f32>(round_to_f16(v0), round_to_f16(v1), round_to_f16(v2), round_to_f16(v3));
    textureStore(out_baked, vec2<i32>(i32(id.x), i32(id.y)), i32(id.z), packed);
}
