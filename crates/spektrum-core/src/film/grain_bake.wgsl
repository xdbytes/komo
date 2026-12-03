// Phase 4A 两级颗粒加速：从精确 Q14 i32 SAT 按当前帧物理像素边长 pt 与自适应步长 baked_step
// 预烘焙 R32Uint 2D 数组纹理（规格第 26.3–26.4 节）。
//
// 每通道 16 层，第 l 层（l = 0..15）每个纹元存 pack2x16float(B[l], B[l+1])，取样时一次读出相邻两档。
// 计算仍按步长 3 的 4 元组分组，每个线程算一组、拆成 3 层写出（调度的 z 仍是“通道数 × 6”）：
//   group 0: (B[0],  B[1],  B[2],  B[3])   → 第 0、1、2 层
//   group 1: (B[3],  B[4],  B[5],  B[6])   → 第 3、4、5 层
//   group 2: (B[6],  B[7],  B[8],  B[9])   → 第 6、7、8 层
//   group 3: (B[9],  B[10], B[11], B[12])  → 第 9、10、11 层
//   group 4: (B[12], B[13], B[14], B[15])  → 第 12、13、14 层
//   group 5: (B[15], B[16], B[16], B[16])  → 只写第 15 层 (B[15], B[16])
// 只改了写出方式，烘焙的计算（bake_level 的算式和调用结构）和改成 R32Uint 之前一字不差：着色器结构一变，
// Metal 快速数学对 `int_box + fp·col_r + fp·row_b + fp²·q11` 的结合方式可能跟着变，pt 不是二进制有限
// 小数时输出就不再逐字节相同（2026-12-03 引擎性能审计第 1 条）。不要“顺手”重写这里的算式。
//
// 烘焙值先按 IEEE 754 binary16 就近取偶舍入（`round_to_f16`）再打包：WGSL 允许 pack2x16float 对不能精确
// 表示的值自选舍入方向，舍入好的值正好能表示，打包时不再变，所以 round_to_f16 必须保留；
// unpack2x16float 是精确的，存进去的半精度值和原来的 Rgba16Float 逐位相同，CPU 参考（`grain::round_to_f16`）
// 同样舍入。

struct GrainBakeParams {
    // x = pt (pixel_um / texel_um)，yzw = 保留。
    info: vec4<f32>,
    // x = baked_step (1 / 2 / 4)，y = baked_size (256 / 128 / 64)，zw = 保留。
    grid: vec4<u32>,
}

@group(0) @binding(0) var<uniform> bake: GrainBakeParams;
@group(0) @binding(1) var<storage, read> grain_sat: array<i32>;
@group(0) @binding(2) var<storage, read> grain_meta: array<vec4<f32>>;
@group(0) @binding(3) var out_baked: texture_storage_2d_array<r32uint, write>;

const GRAIN_TILE_PIXELS: u32 = 65536u;
const GRAIN_LEVELS: u32 = 17u;
// 每通道的纹理层数（grain.rs `GRAIN_BAKED_LAYERS`）。
const GRAIN_BAKED_LAYERS: u32 = 16u;
// 每通道的烘焙组数（grain.rs `GRAIN_BAKE_GROUPS`）：每组一个步长 3 的 4 元组。
const GRAIN_BAKE_GROUPS: u32 = 6u;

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
    let ch = id.z / GRAIN_BAKE_GROUPS;
    let group = id.z - ch * GRAIN_BAKE_GROUPS;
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
    let rounded = vec4<f32>(round_to_f16(v0), round_to_f16(v1), round_to_f16(v2), round_to_f16(v3));

    // 写出：(B[3g], B[3g+1])、(B[3g+1], B[3g+2])、(B[3g+2], B[3g+3]) 三层；最后一组只写第 15 层。
    let xy = vec2<i32>(i32(id.x), i32(id.y));
    let layer = i32(ch * GRAIN_BAKED_LAYERS + l0);
    textureStore(out_baked, xy, layer, vec4<u32>(pack2x16float(rounded.xy), 0u, 0u, 0u));
    if group < GRAIN_BAKE_GROUPS - 1u {
        textureStore(out_baked, xy, layer + 1, vec4<u32>(pack2x16float(rounded.yz), 0u, 0u, 0u));
        textureStore(out_baked, xy, layer + 2, vec4<u32>(pack2x16float(rounded.zw), 0u, 0u, 0u));
    }
}
