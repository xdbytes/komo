// 曝光：工作空间的线性 RGB 乘增益 g = 2^ev。
//
// 规格：docs/specs/exposure.md；f64 参考实现：reference.rs。
// 每个函数对应规格里的一节，名字和参考实现一样。改这里要同步改规格和参考实现，
// 逐级对比测试会抓出不一致；有意改变输出时要重新生成金样图（cargo update-golden）。

struct Params {
    // 规格 3.1 的增益 g，由参考实现的 f64 值四舍五入成 f32。后三个分量不用。
    gain: vec4<f32>,
}

@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: Params;

// 规格 3.2：R、G、B 乘增益，不裁剪。
fn apply(x: vec3<f32>) -> vec3<f32> {
    return params.gain.x * x;
}

@compute @workgroup_size(8, 8)
fn exposure(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output_image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let x = textureLoad(input_image, id.xy, 0).rgb;
    // A 恒为 1（规格第 2 节）。
    textureStore(output_image, id.xy, vec4<f32>(apply(x), 1.0));
}
