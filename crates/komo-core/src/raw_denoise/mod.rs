//! RAW 降噪：把 RAW 里的传感器噪声从原图上去掉，再交给流水线。彩噪全去，亮度噪声去一半。
//!
//! 规格见仓库里的 `docs/specs/raw-denoise.md`。打开 RAW 时对整幅原图（高光恢复之后的 `rgba16uint`）
//! 做一次，原地写回；预览、测光、缩略图和导出都用这张图。只处理拜耳和 X-Trans 的 RAW：噪声参数
//! [`RawNoise`] 由 RAW 解码从这张照片自己的 CFA 上量出来，没有它就不处理。
//!
//! - [`reference`](mod@reference)：f64 CPU 参考实现，规格的可执行版本，GPU 的对错以它为准。
//! - [`RawDenoiser`]：GPU 版本（WGSL），用调用方的 `wgpu::Device`。它不是流水线的环节，每张照片只跑一次。
//! - `noise_table`：去马赛克把白噪声变成了什么频谱，由 `komo-raw` 的测试标定、生成。
//! - 逐级对比测试和金样图测试在 `tests.rs`，阈值和规格第 5 节一致。

mod gpu;
mod noise_table;
pub mod reference;

pub use gpu::{IMAGE_FORMAT, IMAGE_USAGES, RawDenoiser};

use serde::{Deserialize, Serialize};

/// 滤色片阵列的种类，决定噪声的频谱（规格 3.4）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CfaKind {
    Bayer,
    XTrans,
}

/// 一张 RAW 的噪声参数（规格 3.4、第 4 节）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawNoise {
    /// 传感器噪声 σ² = a · c + b，c 是归一化的线性值（白平衡之前，0 是黑、1 是白电平）。b 必须大于 0。
    pub a: f64,
    pub b: f64,
    /// 相机白 w：中性灰在相机 RGB 里的比例。
    pub camera_white: [f64; 3],
    pub cfa: CfaKind,
}

#[cfg(test)]
mod tests;
