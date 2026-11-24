// 显示编码：工作空间的线性 RGB → 转到显示原色（sRGB 或 Display P3）→ sRGB 编码 → TPDF 抖动 → 8 位码值。
// 两种显示色彩空间只差 3.0 的矩阵，由 CPU 按创建时选的色彩空间算好放进 params，着色器是同一份。
//
// 规格：docs/specs/display-encode.md；f64 参考实现：reference.rs。
// 每个函数对应规格里的一节，名字和参考实现一样。改这里要同步改规格和参考实现，
// 逐级对比测试会抓出不一致；有意改变输出时要重新生成金样图（cargo update-golden）。
//
// 输出纹理声明为 rgba8unorm（所有后端都能当存储纹理写）。BGRA 为真时按 (b, g, r, a) 写，
// 内存里的字节顺序就是 GPUI 的 RenderImage 要的 BGRA，读回后不用再换通道。

override BGRA: bool = false;

struct Params {
    // 规格 3.0 的矩阵 M_d，按行存，每行第 4 个分量不用。由参考实现的 f64 值四舍五入成 f32。
    rows: array<vec4<f32>, 3>,
    // 图块全局坐标偏移（xy），整幅渲染时为 (0, 0)，保证分块抖动噪声与整幅逐位一致。
    tile_origin: vec4<u32>,
}

@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: Params;

// 规格 3.2 的常数。
const SRGB_THRESHOLD: f32 = 0.0031308;
const SRGB_LINEAR_SLOPE: f32 = 12.92;
const SRGB_GAMMA: f32 = 2.4;
const SRGB_SCALE: f32 = 1.055;
const SRGB_OFFSET: f32 = 0.055;

// 规格 3.3 的常数。
const SEED_ROW_SALT: u32 = 0x632be5abu;
const SEED_CHANNEL_SALT_G: u32 = 0x1b873593u;
const SEED_CHANNEL_SALT_B: u32 = 0x2c1b3c6du;
const SEED_PAIR_XOR: u32 = 0x9e3779b9u;

// 规格 3.4。
const CODE_MAX: f32 = 255.0;

// 规格 3.0：工作空间（线性 Rec.2020）→ 显示原色下的线性值。
fn to_display_primaries(x: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rows[0].xyz, x),
        dot(params.rows[1].xyz, x),
        dot(params.rows[2].xyz, x),
    );
}

// 规格 3.1：裁剪到 [0, 1]。
fn clip(x: vec3<f32>) -> vec3<f32> {
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 规格 3.2：sRGB 编码。c ∈ [0, 1]；pow 只在 c > 阈值时取用，底数一定为正。
fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let linear_part = SRGB_LINEAR_SLOPE * c;
    let power_part = SRGB_SCALE * pow(max(c, vec3<f32>(SRGB_THRESHOLD)), vec3<f32>(1.0 / SRGB_GAMMA)) - SRGB_OFFSET;
    return select(power_part, linear_part, c <= vec3<f32>(SRGB_THRESHOLD));
}

// 规格 3.3：lowbias32 整数哈希（Chris Wellons，公有领域）。u32 运算本身就按 2³² 取模。
fn lowbias32(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

// 规格 3.3：哈希的高 24 位 × 2⁻²⁴。24 位整数转 f32 和乘 2 的幂都是精确的。
fn uniform01(seed: u32) -> f32 {
    return f32(lowbias32(seed) >> 8u) * (1.0 / 16777216.0);
}

fn tpdf(seed: u32) -> f32 {
    // 两个 [0, 1) 里 2⁻²⁴ 整数倍的差，f32 能精确表示，结果和 f64 参考逐位一致。
    return uniform01(seed) - uniform01(seed ^ SEED_PAIR_XOR);
}

// 规格 3.3：像素 (x, y) 三个通道的 TPDF 抖动噪声。
fn dither_noise(x: u32, y: u32) -> vec3<f32> {
    let seed = lowbias32(x ^ lowbias32(y + SEED_ROW_SALT));
    return vec3<f32>(
        tpdf(seed),
        tpdf(seed + SEED_CHANNEL_SALT_G),
        tpdf(seed + SEED_CHANNEL_SALT_B),
    );
}

// 规格 3.4：t = 255·V + 0.5 + n。
fn pre_quantize(encoded: vec3<f32>, noise: vec3<f32>) -> vec3<f32> {
    return CODE_MAX * encoded + 0.5 + noise;
}

// 规格 3.4：q = clamp(⌊t⌋, 0, 255)。
fn quantize(t: vec3<f32>) -> vec3<f32> {
    return clamp(floor(t), vec3<f32>(0.0), vec3<f32>(CODE_MAX));
}

@compute @workgroup_size(8, 8)
fn encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(output_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let rgb = to_display_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    let encoded = srgb_encode(clip(rgb));
    let gxy = gid.xy + params.tile_origin.xy;
    let code = quantize(pre_quantize(encoded, dither_noise(gxy.x, gxy.y)));
    // q / 255 写进 unorm8 时换算回整数 q（round(q / 255 · 255) = q）。
    let normalized = code / CODE_MAX;
    var out = vec4<f32>(normalized, 1.0);
    if (BGRA) {
        out = vec4<f32>(normalized.b, normalized.g, normalized.r, 1.0);
    }
    textureStore(output_image, gid.xy, out);
}
