// 双平面 YUV 视频输入转换（规格 docs/specs/input-transform.md v9 第 8 节）：
// 10-bit（R16Uint / Rg16Uint，MSB 对齐）或 8-bit（R8Uint / Rg8Uint）双平面 YCbCr →
// 4:2:0 中心对齐色度双线性上采样 → Video/Full Range 反归一化 → NCL YCbCr→RGB →
// 解析逆传递函数（Apple Log / Apple Log 2 / HLG / sRGB，保留 >1.0 线性高光）→
// 规格 3.2 精确面积平均 → 3×3 矩阵转工作空间（线性 Rec.2020，D65，rgba32float）。

struct YuvParams {
    // 规格 8.4：源原色 → 工作空间线性 Rec.2020 矩阵（已合并 2^ev），按行存 (.xyz)。
    rows: array<vec4<f32>, 3>,
    // 规格 8.1：x = y_offset，y = 1/y_range，z = c_offset，w = 1/c_range。
    range: vec4<f32>,
    // 规格 8.2：NCL YCbCr→RGB 系数：x = r_cr，y = g_cb，z = g_cr，w = b_cb。
    yuv_coeff: vec4<f32>,
    // x = shift_bits（10-bit MSB 对齐为 6u，8-bit 为 0u）；
    // y = transfer_mode（0u = AppleLog，1u = Hlg，2u = Srgb）；z/w 保留为 0。
    flags: vec4<u32>,
    // 图块区域：xy = 在整幅目标中的左上角偏移，zw = 整幅目标尺寸（0 表示按 output_image 整幅渲染）。
    region: vec4<u32>,
}

@group(0) @binding(0) var y_plane: texture_2d<u32>;
@group(0) @binding(1) var uv_plane: texture_2d<u32>;
@group(0) @binding(2) var output_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(3) var<uniform> params: YuvParams;

// Apple Log / Apple Log 2 白皮书逆传递函数常数（规格 8.3.1）。
const ALOG_R0: f32 = -0.05641088;
const ALOG_C: f32 = 47.28711236;
const ALOG_BETA: f32 = 0.00964052;
const ALOG_GAMMA: f32 = 0.08550479;
const ALOG_DELTA: f32 = 0.69336945;
// Pt = c * (Rt - R0)^2，Rt = 0.01。
const ALOG_PT: f32 = 0.20855531595464202;

// ITU-R BT.2100-2 HLG 逆 OETF 常数与 BT.2408 75% 漫反射白缩放（规格 8.3.2）。
const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;
// 1 / hlg_oetf_inv(0.75) = 12 / (exp((0.75 - HLG_C) / HLG_A) + HLG_B)。
const HLG_WHITE_SCALE: f32 = 3.774118127505075;

// IEC 61966-2-1 sRGB 逆传递函数常数（规格 8.3.3）。
const SRGB_THRESHOLD: f32 = 0.04045;
const SRGB_INV_SLOPE: f32 = 1.0 / 12.92;
const SRGB_A: f32 = 1.0 / 1.055;
const SRGB_B: f32 = 0.055 / 1.055;
const SRGB_GAMMA: f32 = 2.4;

// 规格 8.1：读取亮度像素坐标 (i, j) 处的 (Y, Cb, Cr) 码值（4:2:0 中心对齐双线性色度上采样）。
fn sample_yuv_codes(p: vec2<u32>, y_dims: vec2<u32>, uv_dims: vec2<u32>) -> vec3<f32> {
    let shift = params.flags.x;
    let y_raw = textureLoad(y_plane, p, 0).x >> shift;

    let u = (f32(p.x) + 0.5) * f32(uv_dims.x) / f32(y_dims.x) - 0.5;
    let v = (f32(p.y) + 0.5) * f32(uv_dims.y) / f32(y_dims.y) - 0.5;
    let x0 = i32(floor(u));
    let y0 = i32(floor(v));
    let fx = u - f32(x0);
    let fy = v - f32(y0);
    let max_x = i32(uv_dims.x) - 1;
    let max_y = i32(uv_dims.y) - 1;
    let cx0 = clamp(x0, 0, max_x);
    let cx1 = clamp(x0 + 1, 0, max_x);
    let cy0 = clamp(y0, 0, max_y);
    let cy1 = clamp(y0 + 1, 0, max_y);

    let uv00 = vec2<f32>(textureLoad(uv_plane, vec2<i32>(cx0, cy0), 0).xy >> vec2<u32>(shift));
    let uv10 = vec2<f32>(textureLoad(uv_plane, vec2<i32>(cx1, cy0), 0).xy >> vec2<u32>(shift));
    let uv01 = vec2<f32>(textureLoad(uv_plane, vec2<i32>(cx0, cy1), 0).xy >> vec2<u32>(shift));
    let uv11 = vec2<f32>(textureLoad(uv_plane, vec2<i32>(cx1, cy1), 0).xy >> vec2<u32>(shift));
    let uv = (uv00 * (1.0 - fx) + uv10 * fx) * (1.0 - fy)
        + (uv01 * (1.0 - fx) + uv11 * fx) * fy;
    return vec3<f32>(f32(y_raw), uv.x, uv.y);
}

// 规格 8.2：码值反归一化并按 NCL 系数转为非线性 R'G'B'。
fn yuv_codes_to_rgb(codes: vec3<f32>) -> vec3<f32> {
    let y = (codes.x - params.range.x) * params.range.y;
    let cb = (codes.y - params.range.z) * params.range.w;
    let cr = (codes.z - params.range.z) * params.range.w;
    return vec3<f32>(
        y + params.yuv_coeff.x * cr,
        y + params.yuv_coeff.y * cb + params.yuv_coeff.z * cr,
        y + params.yuv_coeff.w * cb,
    );
}

// 规格 8.3.1：Apple Log / Apple Log 2 逆传递函数（保留 >1.0 高光与负趾部）。
fn apple_log_to_linear(p: f32) -> f32 {
    if (p >= ALOG_PT) {
        let clamped = min(p, 1.25);
        return exp2((clamped - ALOG_DELTA) / ALOG_GAMMA) - ALOG_BETA;
    }
    if (p >= 0.0) {
        return sqrt(p / ALOG_C) + ALOG_R0;
    }
    return ALOG_R0;
}

// 规格 8.3.2：ITU-R BT.2100 HLG 逆 OETF + 75% 漫反射白缩放至线性 1.0。
fn hlg_to_linear(p: f32) -> f32 {
    let e = clamp(p, 0.0, 1.0);
    if (e <= 0.5) {
        return (e * e / 3.0) * HLG_WHITE_SCALE;
    }
    return ((exp((e - HLG_C) / HLG_A) + HLG_B) / 12.0) * HLG_WHITE_SCALE;
}

// 规格 8.3.3：IEC 61966-2-1 sRGB 逆传递函数。
fn srgb_to_linear(p: f32) -> f32 {
    let c = max(p, 0.0);
    if (c <= SRGB_THRESHOLD) {
        return c * SRGB_INV_SLOPE;
    }
    return pow(SRGB_A * c + SRGB_B, SRGB_GAMMA);
}

fn linearize_channel(p: f32) -> f32 {
    let mode = params.flags.y;
    if (mode == 0u) {
        return apple_log_to_linear(p);
    }
    if (mode == 1u) {
        return hlg_to_linear(p);
    }
    return srgb_to_linear(p);
}

fn load_linear(p: vec2<u32>, y_dims: vec2<u32>, uv_dims: vec2<u32>) -> vec3<f32> {
    let rgb = yuv_codes_to_rgb(sample_yuv_codes(p, y_dims, uv_dims));
    return vec3<f32>(
        linearize_channel(rgb.x),
        linearize_channel(rgb.y),
        linearize_channel(rgb.z),
    );
}

// 规格 3.2：与 input_transform.wgsl 完全一致的线性光精确面积平均。
fn area_overlap(i: u32, x: u32, source: u32, size: u32) -> u32 {
    let lo = max(i * size, x * source);
    let hi = min((i + 1u) * size, (x + 1u) * source);
    return select(0u, hi - lo, hi > lo);
}

fn area_weight(o: u32, source: u32) -> f32 {
    return select(f32(o) / f32(source), 1.0, o == source);
}

fn area_average(xy: vec2<u32>, source: vec2<u32>, uv_dims: vec2<u32>, size: vec2<u32>) -> vec3<f32> {
    let i0 = (xy.x * source.x) / size.x;
    let i1 = ((xy.x + 1u) * source.x - 1u) / size.x;
    let j0 = (xy.y * source.y) / size.y;
    let j1 = ((xy.y + 1u) * source.y - 1u) / size.y;
    var sum = vec3<f32>(0.0);
    for (var j = j0; j <= j1; j = j + 1u) {
        var row = vec3<f32>(0.0);
        for (var i = i0; i <= i1; i = i + 1u) {
            let wx = area_weight(area_overlap(i, xy.x, source.x, size.x), source.x);
            row = row + wx * load_linear(vec2<u32>(i, j), source, uv_dims);
        }
        let wy = area_weight(area_overlap(j, xy.y, source.y, size.y), source.y);
        sum = sum + wy * row;
    }
    return sum;
}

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
    let y_dims = textureDimensions(y_plane);
    let uv_dims = textureDimensions(uv_plane);
    let average = area_average(gid.xy + params.region.xy, y_dims, uv_dims, full_size);
    textureStore(output_image, gid.xy, vec4<f32>(to_working_space(average), 1.0));
}
