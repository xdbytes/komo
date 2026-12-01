# 实时直方图（规格 v1）

统计显示编码输出纹理（8 位 sRGB / Display P3）的 64 档 RGB 与亮度直方图及暗部/高光溢出标记。

- 用途：供零拷贝上屏的 Web 端（`spektrum-web-render`）与移动端外壳（iOS / 鸿蒙 / 安卓）在 GPU 端直接完成统计，仅回读 1,040 字节缓冲即可绘制实时直方图，避免为了直方图将整张预览帧读回 CPU；2026-12-01 起桌面端（`crates/spektrum-desktop/src/preview/renderer.rs`）也改用本模块的 `GpuHistogram`，在读回预览帧的同一次提交里统计，三端同一份实现（D-37；AGENTS.md 双端平行同步）。
- 代码：`crates/spektrum-core/src/histogram/`。参考实现 `reference.rs`，GPU 版本 `histogram.wgsl` + `gpu.rs`，测试 `tests.rs`。
- 版本：v1（2026-11-25，iOS-M0）。

## 1. 输入与输出

- **输入**：`W × H`（`W ≥ 1, H ≥ 1`）的 `rgba8unorm` 纹理及通道顺序 `ChannelOrder`（`Rgba` 或 `Bgra`，与 `DisplayEncoder` 一致）。
- **原始计数输出 `HistogramRaw`**（GPU 端 260 个 `u32`，共 1,040 字节）：
  - `[0..64]`：R 通道 64 档计数；
  - `[64..128]`：G 通道 64 档计数；
  - `[128..192]`：B 通道 64 档计数；
  - `[192..256]`：亮度 64 档计数；
  - `[256]`：`shadow_hits`（任意通道等于 0 的采样数）；
  - `[257]`：`highlight_hits`（任意通道等于 255 的采样数）；
  - `[258]`：`samples`（总采样数 `grid_w × grid_h`）；
  - `[259]`：保留对齐填充（恒为 0）。
- **归一化输出 `HistogramData`**：四组 64 档 `[f32; 64]`（范围 `[0.0, 1.0]`）及 `shadow_clip`、`highlight_clip` 两个溢出标志。

## 2. 计算

### 2.1 均匀网格采样 `sample_coord`

令采样网格宽 `grid_w = min(W, 128)`、高 `grid_h = min(H, 128)`（总采样数最多 `128 × 128 = 16,384`，小图 `≤ 128` 时逐像素 1:1 采样）。对每个网格点 `(gx, gy)`（`0 ≤ gx < grid_w`，`0 ≤ gy < grid_h`），采样原图像素坐标：

```
px = ⌊(gx · W + ⌊W / 2⌋) / grid_w⌋
py = ⌊(gy · H + ⌊H / 2⌋) / grid_h⌋
```

该公式对任意 `W ≥ 1` 满足 `0 ≤ px < W`，且当 `W ≤ 128`（`grid_w = W`）时恒有 `px = gx`；对 `W ≤ 16384`，中间乘积不超过 `127 × 16384 + 8192 = 2,088,960`，32 位无符号整数不溢出。

### 2.2 码值提取、亮度与分箱 `compute_raw` / `compute`

从 `rgba8unorm` 纹理读取像素并还原精确 8 位整数码值 `0..=255`（按 `ChannelOrder` 对应 `r, g, b`）：

```
luma = (54 · r + 183 · g + 19 · b) >> 8
```

（Rec.709 整数亮度近似，`54 + 183 + 19 = 256`）。四个量各右移 2 位（`code >> 2`）落入 `0..64` 档计数加一。若 `r == 0 || g == 0 || b == 0`，`shadow_hits += 1`；若 `r == 255 || g == 255 || b == 255`，`highlight_hits += 1`；`samples += 1`。

### 2.3 归一化与溢出判定 `HistogramRaw::normalize`

- 取中间箱 `1..63` 在 R、G、B、Luma 四组中的最大计数 `inner_max`；若 `inner_max > 0` 则 `peak = inner_max`，否则退回全部 64 档的最大值（至少为 1），避免纯黑/纯白溢出尖峰压扁主体影调。
- 每档归一化值为 `clamp(count / peak, 0.0, 1.0)`。
- 溢出判定门槛为 `0.1%`（`CLIP_RATIO_THRESHOLD = 0.001`）：`shadow_hits / samples ≥ 0.001` 为暗部溢出，`highlight_hits / samples ≥ 0.001` 为高光溢出。

## 3. 误差要求

- **原始计数 `HistogramRaw`**：全部 259 个计数在 GPU 与 CPU 参考之间**逐位相同**（纯整数运算与 8 位码值精确往返）。
- **归一化 `HistogramData`**：在 CPU 侧由同一份 `HistogramRaw::normalize` 计算，跨平台一致。

## 4. 实测（2026-11-25，Apple M1 Pro Metal）

- 全部 256 码值精确往返（16 × 16，RGBA 与 BGRA）、小图（73 × 59）及非 16 倍数大图（1027 × 731，16,384 网格采样，RGBA 与 BGRA）五组测试，GPU 与 CPU 参考全部 259 项计数逐位相同。

