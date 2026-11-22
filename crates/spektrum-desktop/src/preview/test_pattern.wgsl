// 合成测试图：引擎的替身。按视口分辨率逐像素计算，参数 t 变化时每个像素都会变，
// 这样每一帧都是一张全新的图，读回和上传无法靠缓存省事。
//
// 输出存成 rgba16float，显示编码按引擎的约定把它当成工作空间的线性 RGB（Rec.2020 原色、D65，
// 1.0 是显示白）。画面本身在显示值空间里设计（灰阶渐变按显示值等距，和 M1 原型的画面一致），
// 最后用 srgb_decode 换算成线性值。显示编码先把 Rec.2020 原色转成 sRGB 原色再编码，所以灰阶
// 不变，彩色比设计时更饱和。这只是性能测量用的替身，接上真正的输入转换后一起删掉。

struct Params {
    size: vec2<u32>,
    t: f32,
    _pad: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var out_image: texture_storage_2d<rgba16float, write>;

const TAU: f32 = 6.28318530718;

fn hue_to_rgb(h: f32) -> vec3<f32> {
    let k = vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0);
    return clamp(abs(fract(h + k) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
}

// sRGB 解码（IEC 61966-2-1:1999 编码函数的逆函数）：显示值 v ∈ [0, 1] → 线性光。
// 只用来生成测试输入，不是引擎环节；测试图整个是引擎的替身，接上真正的引擎后一起删掉。
fn srgb_decode(v: vec3<f32>) -> vec3<f32> {
    let linear_part = v / 12.92;
    let power_part = pow((max(v, vec3<f32>(0.04045)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(power_part, linear_part, v <= vec3<f32>(0.04045));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.size.x || gid.y >= params.size.y) {
        return;
    }
    let size = vec2<f32>(params.size);
    let uv = (vec2<f32>(gid.xy) + 0.5) / size;
    let aspect = size.x / size.y;
    let t = params.t;

    var color: vec3<f32>;
    if (uv.y > 0.88) {
        // 底部：一条随 t 平移的灰阶渐变，用来检查抖动后有没有色带。
        let g = fract(uv.x + t * 0.5);
        color = vec3<f32>(g);
    } else {
        // 主体：色相随 t 旋转的水平色带，叠加一组圆心随 t 移动的同心环。
        let hue = uv.x + t;
        let base = hue_to_rgb(hue);
        let shade = mix(1.0, 0.25, uv.y / 0.88);
        let center = vec2<f32>(0.5 + 0.3 * cos(TAU * t), 0.45 + 0.25 * sin(TAU * t));
        let d = distance(vec2<f32>(uv.x * aspect, uv.y), vec2<f32>(center.x * aspect, center.y));
        let rings = 0.5 + 0.5 * cos(d * 60.0 - t * TAU * 4.0);
        let vignette = smoothstep(1.2, 0.2, d);
        color = mix(base * shade, vec3<f32>(rings), 0.25) * mix(0.6, 1.0, vignette);
    }

    let display = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    textureStore(out_image, vec2<i32>(gid.xy), vec4<f32>(srgb_decode(display), 1.0));
}
