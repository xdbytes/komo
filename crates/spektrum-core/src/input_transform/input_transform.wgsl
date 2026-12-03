// 输入转换：16 位或 8 位码值 → 查表线性化 → 面积平均 → 乘矩阵转到工作空间（线性 Rec.2020，D65）。
//
// 规格：docs/specs/input-transform.md（v7）；f64 参考实现：reference.rs。
// 另一个入口 halation_stats（v7，规格 3.4）：光晕网格每格的两组统计，给胶片环节的光晕用。
// 每个函数对应规格里的一节，名字和参考实现一样。改这里要同步改规格和参考实现，
// 逐级对比测试会抓出不一致；有意改变输出时要重新生成金样图（cargo update-golden）。

override IS_8BIT: bool = false;

struct Params {
    // 规格 3.3 的矩阵 M，按行存；第一行的第 4 个分量是“A 通道是分母”（规格 3.1），另两行的不用。
    rows: array<vec4<f32>, 3>,
    // 图块区域：xy = 在整幅目标中的左上角偏移，zw = 整幅目标尺寸（0 表示按 output_image 尺寸整幅渲染）。
    region: vec4<u32>,
}

@group(0) @binding(0) var source_image: texture_2d<u32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
// 规格 3.1 的表：前 3 × 65536 项为 16 位输入表，后 3 × 256 项为 8 位输入表（v4）。
// 均由参考实现的 f64 值四舍五入成 f32。
@group(0) @binding(2) var<storage, read> linear_table: array<f32>;
@group(0) @binding(3) var<uniform> params: Params;

const TABLE_SIZE_16: u32 = 65536u;
const TABLE_SIZE_8: u32 = 256u;
const TABLE_OFFSET_8: u32 = 3u * TABLE_SIZE_16;

// 规格 3.1：查表线性化（16 位走前段，8 位走后段 256 项表）。
fn linearize(code: vec3<u32>) -> vec3<f32> {
    if (IS_8BIT) {
        return vec3<f32>(
            linear_table[TABLE_OFFSET_8 + code.r],
            linear_table[TABLE_OFFSET_8 + TABLE_SIZE_8 + code.g],
            linear_table[TABLE_OFFSET_8 + 2u * TABLE_SIZE_8 + code.b],
        );
    }
    return vec3<f32>(
        linear_table[code.r],
        linear_table[TABLE_SIZE_16 + code.g],
        linear_table[2u * TABLE_SIZE_16 + code.b],
    );
}

// 规格 3.1（v6）：相机说明的 A 通道是分母，A = 65535 的像素照旧查表（逐位相同）。
fn load_linear(p: vec2<u32>) -> vec3<f32> {
    let code = textureLoad(source_image, p, 0);
    if (params.rows[0].w != 0.0 && code.a != 65535u) {
        return vec3<f32>(code.rgb) / f32(max(code.a, 1u));
    }
    return linearize(code.rgb);
}

// 规格 3.2：o(i) = max(0, min((i+1)·size, (x+1)·source) − max(i·size, x·source))。
// 所有乘积都不超过 source·size ≤ 2²⁸，u32 不会溢出。
fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let lo = max(i * size, x * source);
    let hi = min((i + 1u) * size, (x + 1u) * source);
    return select(0u, hi - lo, hi > lo);
}

// 规格 3.2：权重 o / source。o = source 只在 size = source 时出现，这时直接取 1、不做除法：
// 有的后端把除法换成乘倒数，source · (1/source) 不一定正好是 1。
fn area_weight(o: u32, source: u32) -> f32 {
    return select(f32(o) / f32(source), 1.0, o == source);
}

// 规格 3.2：面积平均。先对每一行求和，再把各行加起来。
fn area_average(xy: vec2<u32>, source: vec2<u32>, size: vec2<u32>) -> vec3<f32> {
    let i0 = (xy.x * source.x) / size.x;
    let i1 = ((xy.x + 1u) * source.x - 1u) / size.x;
    let j0 = (xy.y * source.y) / size.y;
    let j1 = ((xy.y + 1u) * source.y - 1u) / size.y;
    var sum = vec3<f32>(0.0);
    for (var j = j0; j <= j1; j = j + 1u) {
        var row = vec3<f32>(0.0);
        for (var i = i0; i <= i1; i = i + 1u) {
            let wx = area_weight(area_overlap(i, xy.x, source.x, size.x), source.x);
            row = row + wx * load_linear(vec2<u32>(i, j));
        }
        let wy = area_weight(area_overlap(j, xy.y, source.y, size.y), source.y);
        sum = sum + wy * row;
    }
    return sum;
}

// 规格 3.3：out = M · A。
fn to_working_space(a: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rows[0].xyz, a),
        dot(params.rows[1].xyz, a),
        dot(params.rows[2].xyz, a),
    );
}

@compute @workgroup_size(8, 8)
fn transform(@builtin(global_invocation_id) gid: vec3<u32>) {
    let tex_size = textureDimensions(output_image);
    if (gid.x >= tex_size.x || gid.y >= tex_size.y) {
        return;
    }
    let full_size = select(
        params.region.zw,
        tex_size,
        params.region.z == 0u || params.region.w == 0u,
    );
    let average = area_average(gid.xy + params.region.xy, textureDimensions(source_image), full_size);
    textureStore(output_image, gid.xy, vec4<f32>(to_working_space(average), 1.0));
}

// ---------------------------------------------------------------------------
// 规格 3.4（v7）：光晕源统计。每格一个工作组：先归约这一块的最暗、最亮，再按阈值累加两组（同一块读两遍）。
// output_image 写 (x̄_hi, f_hi)，lo_image 写 (x̄_lo, 0)，都是光晕网格那么大。逐像素的线性化和矩阵用上面的
// load_linear、to_working_space（每个环节一份实现）。
// ---------------------------------------------------------------------------

@group(0) @binding(4) var lo_image: texture_storage_2d<rgba32float, write>;

const STATS_THREADS: u32 = 64u;
// 规格 3.4：一格里最暗、最亮的差不超过它时全格一组。
const HALATION_SPLIT_EPSILON: f32 = 1e-12;

// 共享内存不变量：halation_stats 的 64 个线程（含像素数不足 64 的格里闲着的线程，它们写初值）
// 在每次规约前都先写满整个数组的第 lane 项、过屏障再读，屏障前没有提前 return。原生端据此关掉
// naga 的工作组清零（input_transform/gpu.rs 的光晕源统计管线）；改动这里必须保持这条不变量。
var<workgroup> stats_min: array<f32, 64>;
var<workgroup> stats_max: array<f32, 64>;
var<workgroup> stats_hi: array<vec4<f32>, 64>;
var<workgroup> stats_lo: array<vec4<f32>, 64>;

// 规格 3.4 / 4.1：工作空间的亮度。
fn working_luminance(x: vec3<f32>) -> f32 {
    return 0.2627 * x.x + 0.6780 * x.y + 0.0593 * x.z;
}

@compute @workgroup_size(64)
fn halation_stats(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let grid = textureDimensions(output_image);
    let source = textureDimensions(source_image);
    let cell = group.xy;
    let i0 = (cell.x * source.x) / grid.x;
    let i1 = ((cell.x + 1u) * source.x - 1u) / grid.x;
    let j0 = (cell.y * source.y) / grid.y;
    let j1 = ((cell.y + 1u) * source.y - 1u) / grid.y;
    let nx = i1 - i0 + 1u;
    let count = nx * (j1 - j0 + 1u);

    // 第一遍：最暗、最亮。
    var y_min = 3.0e38;
    var y_max = -3.0e38;
    for (var p = lane; p < count; p = p + STATS_THREADS) {
        let xy = vec2<u32>(i0 + p % nx, j0 + p / nx);
        let y = working_luminance(to_working_space(load_linear(xy)));
        y_min = min(y_min, y);
        y_max = max(y_max, y);
    }
    stats_min[lane] = y_min;
    stats_max[lane] = y_max;
    workgroupBarrier();
    for (var stride = STATS_THREADS / 2u; stride > 0u; stride = stride / 2u) {
        if lane < stride {
            stats_min[lane] = min(stats_min[lane], stats_min[lane + stride]);
            stats_max[lane] = max(stats_max[lane], stats_max[lane + stride]);
        }
        workgroupBarrier();
    }
    let lo_y = stats_min[0];
    let hi_y = stats_max[0];
    let split = hi_y - lo_y > HALATION_SPLIT_EPSILON;
    let threshold = 0.5 * (lo_y + hi_y);

    // 第二遍：两组的加权和（.w 是权重的和）。
    var acc_hi = vec4<f32>(0.0);
    var acc_lo = vec4<f32>(0.0);
    for (var p = lane; p < count; p = p + STATS_THREADS) {
        let i = i0 + p % nx;
        let j = j0 + p / nx;
        let x = to_working_space(load_linear(vec2<u32>(i, j)));
        let w = area_weight(area_overlap(i, cell.x, source.x, grid.x), source.x)
            * area_weight(area_overlap(j, cell.y, source.y, grid.y), source.y);
        let v = vec4<f32>(w * x, w);
        if !split || working_luminance(x) >= threshold {
            acc_hi = acc_hi + v;
        } else {
            acc_lo = acc_lo + v;
        }
    }
    stats_hi[lane] = acc_hi;
    stats_lo[lane] = acc_lo;
    workgroupBarrier();
    for (var stride = STATS_THREADS / 2u; stride > 0u; stride = stride / 2u) {
        if lane < stride {
            stats_hi[lane] = stats_hi[lane] + stats_hi[lane + stride];
            stats_lo[lane] = stats_lo[lane] + stats_lo[lane + stride];
        }
        workgroupBarrier();
    }
    if lane == 0u {
        let h = stats_hi[0];
        let l = stats_lo[0];
        let mean_hi = select(vec3<f32>(0.0), h.xyz / h.w, h.w > 0.0);
        let mean_lo = select(vec3<f32>(0.0), l.xyz / l.w, l.w > 0.0);
        let f_hi = select(1.0, h.w, split);
        textureStore(output_image, cell, vec4<f32>(mean_hi, f_hi));
        textureStore(lo_image, cell, vec4<f32>(mean_lo, 0.0));
    }
}
