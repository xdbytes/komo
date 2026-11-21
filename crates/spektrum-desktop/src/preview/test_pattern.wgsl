// 合成测试图：引擎的替身。按视口分辨率逐像素计算，参数 t 变化时每个像素都会变，
// 这样每一帧都是一张全新的图，读回和上传无法靠缓存省事。
// 输出是显示用的非线性值（已按 sRGB 曲线编码），范围 [0, 1]，存成 rgba16float。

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

    textureStore(out_image, vec2<i32>(gid.xy), vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
}
