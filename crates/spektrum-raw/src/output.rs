//! 量化成交给引擎的 16 位码值（胶片模型规格第 3.1 节）。裁切、高光恢复、方向见 `develop`。

/// 线性参考值 → 16 位码值：round(65535 · v)，v 先裁到 [0, 1]（黑电平以下的裁成 0）。
pub(crate) fn quantize(value: f32) -> u16 {
    (f64::from(value).clamp(0.0, 1.0) * 65_535.0).round() as u16
}
