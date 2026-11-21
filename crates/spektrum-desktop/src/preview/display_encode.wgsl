// 桌面侧的显示编码：把引擎交出的浮点显示值抖动后量化成 8 位，按 BGRA 字节序写出。
//
// 输出纹理声明为 rgba8unorm（所有后端都支持把它当存储纹理写），但存进去的是 (b, g, r, a)，
// 所以内存里的字节顺序就是 GPUI 的 RenderImage 要的 BGRA，读回后不用再换通道。
//
// 抖动用三角分布噪声（两个均匀随机数之差，幅度 ±1 LSB），各通道独立；
// 噪声只由像素坐标决定，画面不动时噪声也不动，不会闪。

@group(0) @binding(0) var src_image: texture_2d<f32>;
@group(0) @binding(1) var dst_bgra: texture_storage_2d<rgba8unorm, write>;

// Chris Wellons 的 lowbias32 整数哈希。
fn hash(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

fn uniform01(seed: u32) -> f32 {
    return f32(hash(seed) >> 8u) * (1.0 / 16777216.0);
}

fn quantize(value: f32, seed: u32) -> f32 {
    let noise = uniform01(seed) - uniform01(seed ^ 0x9e3779b9u);
    return clamp(floor(value * 255.0 + 0.5 + noise), 0.0, 255.0) / 255.0;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(src_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let c = textureLoad(src_image, vec2<i32>(gid.xy), 0);
    let seed = hash(gid.x ^ hash(gid.y + 0x632be5abu));
    let r = quantize(c.r, seed);
    let g = quantize(c.g, seed + 0x1b873593u);
    let b = quantize(c.b, seed + 0x2c1b3c6du);
    textureStore(dst_bgra, vec2<i32>(gid.xy), vec4<f32>(b, g, r, 1.0));
}
