// RAW 降噪的 GPU 版本。规格：docs/specs/raw-denoise.md（小节号写在各段前面），f64 参考：reference.rs。
//
// 两个入口：downsample 出下一层，shrink 收缩一层。最细层直接读原图码值、写回码值，其余层在 rgba16float 里
// 存 (Y, Co, Cg)：shrink 写的是改动 D = o − g。
//
// shrink 每个工作组出 8×8 个像素，和它们重叠的是 3×3 个 DCT 块（步长 4），窗口 16×16。行、列变换都拆成
// 单独一步，全组分着算，块之间不重复。

struct Params {
    // 本层尺寸（3.2）
    size: vec2<u32>,
    // 分条处理最细层时，这一条的第一行工作组，和 codes 的第 0 行对应的图像行
    first_group_row: u32,
    codes_top: u32,
    // 3.4：a / w，第 4 个分量是 1 / κ（3.5）
    slope: vec4<f32>,
    // 3.4：b / w²，第 4 个分量是 s_Y（3.3）
    floor: vec4<f32>,
    // 3.1：相机白 w，第 4 个分量是 1 表示最细层
    camera_white: vec4<f32>,
    // 3.3：Y、Co、Cg 阈值的平方
    threshold_squared: vec4<f32>,
    // 3.4：采样率的倒数 (r_RB, r_G)
    inverse_rates: vec4<f32>,
    // 3.4：本层的噪声表 R²，按 v · 8 + u，分量是 Y、Co、Cg
    noise_power: array<vec4<f32>, 64>,
    // 3.3：DCT 的基。偶（奇）频率在镜像位置上相等（相反），所以正变换只要前 4 个位置：[频率]
    forward: array<vec4<f32>, 8>,
    // 逆变换：[位置 · 2 + 频率的高位]
    inverse: array<vec4<f32>, 16>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var codes: texture_2d<u32>;
@group(0) @binding(2) var level: texture_2d<f32>;
@group(0) @binding(3) var coarser_change: texture_2d<f32>;
@group(0) @binding(4) var bilinear: sampler;
@group(0) @binding(5) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var output_codes: texture_storage_2d<rgba16uint, write>;

const SQRT_OFFSET = 1.0 / 256.0;
const CODE_MAX = 65535.0;

fn is_finest() -> bool {
    return params.camera_white.w > 0.5;
}

// 3.1
fn to_opponent(p: vec3<f32>) -> vec3<f32> {
    return vec3(0.25 * (p.r + p.b) + 0.5 * p.g, p.r - p.b, p.g - 0.5 * (p.r + p.b));
}

fn from_opponent(q: vec3<f32>) -> vec3<f32> {
    return vec3(q.x - 0.5 * q.z + 0.5 * q.y, q.x + 0.5 * q.z, q.x - 0.5 * q.z - 0.5 * q.y);
}

fn load_code(p: vec2<i32>) -> vec4<u32> {
    return textureLoad(codes, p - vec2(0, i32(params.codes_top)), 0);
}

// 本层的 g_l
fn load_level(p: vec2<i32>) -> vec3<f32> {
    if (is_finest()) {
        let code = load_code(p);
        let x = vec3<f32>(code.rgb) / (f32(max(code.a, 1u)) * params.camera_white.rgb);
        return to_opponent(sqrt(x + SQRT_OFFSET));
    }
    return textureLoad(level, p, 0).rgb;
}

// 3.2：边界镜像
fn mirror(p: vec2<i32>, size: vec2<i32>) -> vec2<i32> {
    let q = abs(p);
    return clamp(select(q, 2 * (size - 1) - q, q >= size), vec2(0), size - 1);
}

// 3.2：↑(D_{l+1})。p / 2 是粗层坐标，采样器双线性、边缘夹住
fn upsampled_change(p: vec2<i32>) -> vec3<f32> {
    let uv = (vec2<f32>(p) * 0.5 + 0.5) / vec2<f32>(textureDimensions(coarser_change));
    return textureSampleLevel(coarser_change, bilinear, uv, 0.0).rgb;
}

// 3.4：开方域 (R, G, B) 上的噪声方差 v
fn sqrt_variance(mu: vec3<f32>) -> vec3<f32> {
    let square = mu * mu;
    let numerator = params.slope.rgb * max(square - SQRT_OFFSET, vec3(0.0)) + params.floor.rgb;
    return numerator / (4.0 * max(square, vec3(SQRT_OFFSET)));
}

// 3.4：v → Y、Co、Cg 的低频噪声功率 N
fn noise_density(v: vec3<f32>) -> vec3<f32> {
    let red_blue = params.inverse_rates.x * (v.r + v.b);
    let green = params.inverse_rates.y * v.g;
    return vec3(red_blue / 16.0 + green / 4.0, red_blue, green + red_blue / 4.0);
}

// ---- 3.2 下采样 ----

@compute @workgroup_size(8, 8)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.size);
    let q = vec2<i32>(id.xy);
    if (any(q >= (size + 1) / 2)) {
        return;
    }
    let kernel = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);
    var sum = vec3(0.0);
    for (var y = 0; y < 5; y++) {
        for (var x = 0; x < 5; x++) {
            sum += kernel[x] * kernel[y] * load_level(mirror(2 * q + vec2(x - 2, y - 2), size));
        }
    }
    textureStore(output, q, vec4(sum, 0.0));
}

// ---- 3.3–3.5 收缩 ----

// 16×16 窗口：本组的 8×8 像素向外扩 4
var<workgroup> window: array<vec3<f32>, 256>;
// 一列 3 个块的行变换：[窗口行 · 8 + u]
var<workgroup> rows: array<vec3<f32>, 128>;
// 收缩后的系数：[块 · 64 + v · 8 + u]，第 4 个分量是去掉的亮度能量
var<workgroup> shrunk: array<vec4<f32>, 192>;
// 逆列变换、上下两块相加之后：[像素行 · 8 + u]
var<workgroup> columns: array<vec4<f32>, 64>;

@compute @workgroup_size(8, 8)
fn shrink(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let size = vec2<i32>(params.size);
    let pixel_origin = vec2<i32>(vec2(group.x, group.y + params.first_group_row) * 8u);
    let window_origin = pixel_origin - 4;
    for (var quarter = 0u; quarter < 4u; quarter++) {
        let q = local.xy + 8u * vec2(quarter & 1u, quarter >> 1u);
        let p = mirror(window_origin + vec2<i32>(q), size);
        window[q.y * 16u + q.x] = load_level(p) + upsampled_change(p);
    }
    workgroupBarrier();

    // 正变换里本线程算的频率 (u, v)，和镜像位置的符号
    let basis_u = params.forward[local.x];
    let sign_u = 1.0 - 2.0 * f32(local.x & 1u);
    let basis_v = params.forward[local.y];
    let sign_v = 1.0 - 2.0 * f32(local.y & 1u);
    // 本线程的像素行落在上下相邻的两块里：upper 块的第 upper_row 行，和下一块的第 upper_row − 4 行
    let upper = local.y >> 2u;
    let upper_row = local.y + 4u - 4u * upper;
    let lower_row = upper_row - 4u;
    let upper_a = params.inverse[2u * upper_row];
    let upper_b = params.inverse[2u * upper_row + 1u];
    let lower_a = params.inverse[2u * lower_row];
    let lower_b = params.inverse[2u * lower_row + 1u];

    var sum = vec4(0.0);
    for (var block_x = 0u; block_x < 3u; block_x++) {
        // 行变换
        for (var half = 0u; half < 16u; half += 8u) {
            let i = (local.y + half) * 16u + block_x * 4u;
            rows[(local.y + half) * 8u + local.x] = mat4x3(
                window[i] + sign_u * window[i + 7u],
                window[i + 1u] + sign_u * window[i + 6u],
                window[i + 2u] + sign_u * window[i + 5u],
                window[i + 3u] + sign_u * window[i + 4u],
            ) * basis_u;
        }
        workgroupBarrier();

        // 列变换，收缩
        for (var block_y = 0u; block_y < 3u; block_y++) {
            let first = block_y * 32u;
            let i = first + local.x;
            let c = mat4x3(
                rows[i] + sign_v * rows[i + 56u],
                rows[i + 8u] + sign_v * rows[i + 48u],
                rows[i + 16u] + sign_v * rows[i + 40u],
                rows[i + 24u] + sign_v * rows[i + 32u],
            ) * basis_v;
            // 块均值 = 直流 / 8；u = 0 那一列行变换的和再乘 √(1/8) / 8
            let column = rows[first] + rows[first + 8u] + rows[first + 16u] + rows[first + 24u]
                + rows[first + 32u] + rows[first + 40u] + rows[first + 48u] + rows[first + 56u];
            let mean = from_opponent(column * 0.04419417382);
            let density = noise_density(sqrt_variance(max(mean, vec3(0.0))));
            let limit = params.threshold_squared.xyz * density * params.noise_power[index].xyz;
            // 阈值以下：彩色归零，亮度留 1 − s_Y
            let removed = vec3(params.floor.w, 1.0, 1.0);
            var kept = select(1.0 - removed, vec3(1.0), c * c > limit);
            if (index == 0u) {
                kept = vec3(1.0);
            }
            let energy = (1.0 - kept.x * kept.x) * c.x * c.x / 64.0;
            shrunk[block_y * 64u + index] = vec4(kept * c, energy);
        }
        workgroupBarrier();

        // 逆列变换，上下两块在这里相加；能量按块求和，和像素位置无关
        let a = upper * 64u + local.x;
        let b = a + 64u;
        columns[index] = vec4(
            mat4x3(shrunk[a].xyz, shrunk[a + 8u].xyz, shrunk[a + 16u].xyz, shrunk[a + 24u].xyz)
                * upper_a
                + mat4x3(
                    shrunk[a + 32u].xyz,
                    shrunk[a + 40u].xyz,
                    shrunk[a + 48u].xyz,
                    shrunk[a + 56u].xyz,
                ) * upper_b
                + mat4x3(shrunk[b].xyz, shrunk[b + 8u].xyz, shrunk[b + 16u].xyz, shrunk[b + 24u].xyz)
                    * lower_a
                + mat4x3(
                    shrunk[b + 32u].xyz,
                    shrunk[b + 40u].xyz,
                    shrunk[b + 48u].xyz,
                    shrunk[b + 56u].xyz,
                ) * lower_b,
            shrunk[a].w + shrunk[a + 8u].w + shrunk[a + 16u].w + shrunk[a + 24u].w
                + shrunk[a + 32u].w + shrunk[a + 40u].w + shrunk[a + 48u].w + shrunk[a + 56u].w
                + shrunk[b].w + shrunk[b + 8u].w + shrunk[b + 16u].w + shrunk[b + 24u].w
                + shrunk[b + 32u].w + shrunk[b + 40u].w + shrunk[b + 48u].w + shrunk[b + 56u].w,
        );
        workgroupBarrier();

        // 逆行变换：本线程的像素列在这一列块里的位置
        let column_in_block = local.x + 4u - 4u * block_x;
        if (column_in_block < 8u) {
            let i = local.y * 8u;
            let basis_a = params.inverse[2u * column_in_block];
            let basis_b = params.inverse[2u * column_in_block + 1u];
            sum += vec4(
                mat4x3(columns[i].xyz, columns[i + 1u].xyz, columns[i + 2u].xyz, columns[i + 3u].xyz)
                    * basis_a
                    + mat4x3(
                        columns[i + 4u].xyz,
                        columns[i + 5u].xyz,
                        columns[i + 6u].xyz,
                        columns[i + 7u].xyz,
                    ) * basis_b,
                columns[i].w + columns[i + 1u].w + columns[i + 2u].w + columns[i + 3u].w
                    + columns[i + 4u].w + columns[i + 5u].w + columns[i + 6u].w + columns[i + 7u].w,
            );
        }
        workgroupBarrier();
    }

    let p = pixel_origin + vec2<i32>(local.xy);
    if (any(p >= size)) {
        return;
    }
    // 每个像素 4 块等权平均
    sum *= 0.25;
    if (is_finest()) {
        // 3.5：还原，补回光量，写回码值
        let root = max(from_opponent(sum.xyz), vec3(0.0));
        let variance = sqrt_variance(root);
        let gain = sum.w * params.slope.w / noise_density(variance).x;
        let x = (root * root - SQRT_OFFSET + gain * variance) * params.camera_white.rgb;
        let alpha = load_code(p).a;
        let code = clamp(round(x * f32(max(alpha, 1u))), vec3(0.0), vec3(CODE_MAX));
        textureStore(output_codes, p, vec4(vec3<u32>(code), alpha));
    } else {
        textureStore(output, p, vec4(sum.xyz - load_level(p), 0.0));
    }
}
