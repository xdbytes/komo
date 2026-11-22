//! 曝光的 f64 CPU 参考实现。
//!
//! 这是规格（`docs/specs/exposure.md`）的可执行版本，GPU 版本的对错以它为准。
//! 每个函数对应规格里的一节，名字也一样。

/// 规格第 2 节：ev 的有效范围是 [−EV_LIMIT, EV_LIMIT]，单位是档。
pub const EV_LIMIT: f64 = 20.0;

/// 规格 3.1：增益 g = 2^ev。
pub fn gain(ev: f64) -> f64 {
    ev.exp2()
}

/// 规格 3.2：一个像素的 R、G、B 乘增益。不裁剪。（A 恒为 1，不在这里。）
pub fn apply(gain: f64, x: [f64; 3]) -> [f64; 3] {
    x.map(|value| gain * value)
}

/// 整幅图按 `ev` 乘增益。
pub fn apply_image(ev: f64, pixels: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let g = gain(ev);
    pixels.iter().map(|&x| apply(g, x)).collect()
}
