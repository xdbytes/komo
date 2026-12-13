// 无损构图线性 Rec.2020 像素重采样（规格 docs/specs/composition.md v1，D-46）。
//
// 模式：
// - mode == 0u：归一化可分离 Lanczos-3（6×6，clamp-to-edge），用于水平校正与亚像素缩放对齐；
// - mode == 1u：精确整数直通（单次 textureLoad，零插值），用于 1:1 纯裁剪、直角旋转与镜像；
// - mode == 2u：裁剪舞台旋转全图预览（有效原片内 Lanczos-3，原片边界做 1 px 平滑抗锯齿并填充观片衬底）。

struct Params {
    // xy = 局部图块 (0, 0) 像素中心在源纹理中的坐标；zw = X 方向步进向量。
    origin_dx: vec4<f32>,
    // xy = Y 方向步进向量；zw = 源纹理有效尺寸（仅 mode == 2u 用于外缘抗锯齿）。
    dy_bounds: vec4<f32>,
    // rgb = 裁剪舞台外部衬底线性 Rec.2020 色；w 保留。
    backdrop: vec4<f32>,
    // xy = 精确整数直通模式起点；z = mode (0/1/2)；w 保留。
    exact_origin_mode: vec4<i32>,
    // xy = 精确整数直通模式 X 步进 (dx.x, dx.y)；zw = Y 步进 (dy.x, dy.y)。
    exact_step: vec4<i32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: Params;

const PI: f32 = 3.14159265358979323846;

fn lanczos3_weight(t: f32) -> f32 {
    let a = abs(t);
    if (a < 1e-6) {
        return 1.0;
    }
    if (a >= 3.0) {
        return 0.0;
    }
    let px = PI * a;
    let px3 = px / 3.0;
    return (sin(px) / px) * (sin(px3) / px3);
}

fn sample_lanczos3(pos: vec2<f32>, src_dims: vec2<i32>) -> vec3<f32> {
    let max_x = src_dims.x - 1;
    let max_y = src_dims.y - 1;
    let u = pos.x - 0.5;
    let v = pos.y - 0.5;
    let i0 = i32(floor(u));
    let j0 = i32(floor(v));

    var wx: array<f32, 6>;
    var wy: array<f32, 6>;
    var sum_x = 0.0;
    var sum_y = 0.0;
    for (var k = 0; k < 6; k = k + 1) {
        let off = f32(k - 2);
        let vx = lanczos3_weight(u - (f32(i0) + off));
        let vy = lanczos3_weight(v - (f32(j0) + off));
        wx[k] = vx;
        wy[k] = vy;
        sum_x = sum_x + vx;
        sum_y = sum_y + vy;
    }
    let inv_x = 1.0 / sum_x;
    let inv_y = 1.0 / sum_y;
    for (var k = 0; k < 6; k = k + 1) {
        wx[k] = wx[k] * inv_x;
        wy[k] = wy[k] * inv_y;
    }

    var acc = vec3<f32>(0.0);
    for (var ky = 0; ky < 6; ky = ky + 1) {
        let sy = clamp(j0 + ky - 2, 0, max_y);
        var row_acc = vec3<f32>(0.0);
        for (var kx = 0; kx < 6; kx = kx + 1) {
            let sx = clamp(i0 + kx - 2, 0, max_x);
            let px = textureLoad(src_tex, vec2<i32>(sx, sy), 0).rgb;
            row_acc = row_acc + wx[kx] * px;
        }
        acc = acc + wy[ky] * row_acc;
    }
    return acc;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let out_dims = textureDimensions(dst_tex);
    if (gid.x >= out_dims.x || gid.y >= out_dims.y) {
        return;
    }
    let src_dims = vec2<i32>(textureDimensions(src_tex));
    let mode = params.exact_origin_mode.z;

    if (mode == 1) {
        let gx = i32(gid.x);
        let gy = i32(gid.y);
        let sx = clamp(
            params.exact_origin_mode.x + gx * params.exact_step.x + gy * params.exact_step.z,
            0,
            src_dims.x - 1,
        );
        let sy = clamp(
            params.exact_origin_mode.y + gx * params.exact_step.y + gy * params.exact_step.w,
            0,
            src_dims.y - 1,
        );
        let c = textureLoad(src_tex, vec2<i32>(sx, sy), 0).rgb;
        textureStore(dst_tex, gid.xy, vec4<f32>(c, 1.0));
        return;
    }

    let pos = params.origin_dx.xy
        + f32(gid.x) * params.origin_dx.zw
        + f32(gid.y) * params.dy_bounds.xy;

    if (mode == 2) {
        let w = params.dy_bounds.z;
        let h = params.dy_bounds.w;
        let dist = min(min(pos.x, w - pos.x), min(pos.y, h - pos.y));
        let alpha = clamp(dist + 0.5, 0.0, 1.0);
        if (alpha <= 0.0) {
            textureStore(dst_tex, gid.xy, vec4<f32>(params.backdrop.rgb, 1.0));
            return;
        }
        let sample = sample_lanczos3(pos, src_dims);
        let mixed = mix(params.backdrop.rgb, sample, alpha);
        textureStore(dst_tex, gid.xy, vec4<f32>(mixed, 1.0));
        return;
    }

    let sample = sample_lanczos3(pos, src_dims);
    textureStore(dst_tex, gid.xy, vec4<f32>(sample, 1.0));
}
