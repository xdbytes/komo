// 导出编码（规格 docs/specs/export-encode.md，v1）：
// 工作空间线性 RGB → 导出原色（sRGB / Display P3 / Adobe RGB）→ 负分量保亮度收域（方案 A）→
// 裁剪 → 传递函数编码 → 8 位 TPDF 抖动量化或 16 位就近量化。

override MODE_ADOBE_RGB: bool = false;

struct Params {
    // 规格 3.0 的矩阵 M_e，按行存，每行第 4 个分量不用。
    rows: array<vec4<f32>, 3>,
    // 规格 3.0.1 目标空间归一化亮度权重（xyz），w 保留为 0。
    luma: vec4<f32>,
    // 图块全局坐标偏移（xy），z = 视频帧种子 frame_seed（静态照片为 0），w 保留为 0。
    tile_origin: vec4<u32>,
}

@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: Params;

// sRGB 传递函数常数（IEC 61966-2-1）。
const SRGB_THRESHOLD: f32 = 0.0031308;
const SRGB_LINEAR_SLOPE: f32 = 12.92;
const SRGB_GAMMA: f32 = 2.4;
const SRGB_SCALE: f32 = 1.055;
const SRGB_OFFSET: f32 = 0.055;

// Adobe RGB (1998) 编码指数 256 / 563 = 1 / 2.19921875。
const ADOBE_INV_GAMMA: f32 = 256.0 / 563.0;

// 8/10 位 TPDF 抖动常数（与 display_encode 一致）。
const SEED_ROW_SALT: u32 = 0x632be5abu;
const SEED_CHANNEL_SALT_G: u32 = 0x1b873593u;
const SEED_CHANNEL_SALT_B: u32 = 0x2c1b3c6du;
const SEED_PAIR_XOR: u32 = 0x9e3779b9u;
const SEED_FRAME_MUL: u32 = 0x9e3779b9u;
const SEED_FRAME_SALT: u32 = 0x85ebca6bu;

const CODE_MAX_8: f32 = 255.0;
const CODE_MAX_10: f32 = 1023.0;
const CODE_MAX_16: f32 = 65535.0;

// 规格 3.0：工作空间（线性 Rec.2020）→ 导出原色下的线性值。
fn to_export_primaries(x: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(params.rows[0].xyz, x),
        dot(params.rows[1].xyz, x),
        dot(params.rows[2].xyz, x),
    );
}

// 规格 3.0.1（D-36 第 9 条方案 A）：负分量保亮度域内无损收域。
fn gamut_compress(c: vec3<f32>) -> vec3<f32> {
    let c_min = min(min(c.r, c.g), c.b);
    if (c_min >= 0.0) {
        return c;
    }
    let y = dot(params.luma.xyz, c);
    if (y <= 0.0) {
        return vec3<f32>(0.0);
    }
    // 代数恒等：y + t * (c - y) = t * (c - c_min)，避免 c == c_min 处的大数相减抵消。
    let t = y / (y - c_min);
    return max(t * (c - vec3<f32>(c_min)), vec3<f32>(0.0));
}

// 规格 3.1：裁剪到 [0, 1]。
fn clip(x: vec3<f32>) -> vec3<f32> {
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 规格 3.2：sRGB 传递函数编码。
fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let linear_part = SRGB_LINEAR_SLOPE * c;
    let power_part = SRGB_SCALE * pow(max(c, vec3<f32>(SRGB_THRESHOLD)), vec3<f32>(1.0 / SRGB_GAMMA)) - SRGB_OFFSET;
    return select(power_part, linear_part, c <= vec3<f32>(SRGB_THRESHOLD));
}

// 规格 3.2：Adobe RGB (1998) 传递函数编码（避免 pow(0.0, y) 未定义）。
fn adobe_rgb_encode(c: vec3<f32>) -> vec3<f32> {
    let safe = max(c, vec3<f32>(1e-30));
    return select(pow(safe, vec3<f32>(ADOBE_INV_GAMMA)), vec3<f32>(0.0), c <= vec3<f32>(0.0));
}

fn transfer_encode(c: vec3<f32>) -> vec3<f32> {
    if (MODE_ADOBE_RGB) {
        return adobe_rgb_encode(c);
    }
    return srgb_encode(c);
}

// 规格 3.3：lowbias32 整数哈希与 TPDF 抖动噪声（仅 8 位导出使用）。
fn lowbias32(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

fn uniform01(seed: u32) -> f32 {
    return f32(lowbias32(seed) >> 8u) * (1.0 / 16777216.0);
}

fn tpdf(seed: u32) -> f32 {
    return uniform01(seed) - uniform01(seed ^ SEED_PAIR_XOR);
}

fn dither_noise(x: u32, y: u32) -> vec3<f32> {
    var h = x ^ lowbias32(y + SEED_ROW_SALT);
    let frame_seed = params.tile_origin.z;
    if (frame_seed != 0u) {
        h = h ^ lowbias32(frame_seed * SEED_FRAME_MUL + SEED_FRAME_SALT);
    }
    let seed = lowbias32(h);
    return vec3<f32>(
        tpdf(seed),
        tpdf(seed + SEED_CHANNEL_SALT_G),
        tpdf(seed + SEED_CHANNEL_SALT_B),
    );
}
