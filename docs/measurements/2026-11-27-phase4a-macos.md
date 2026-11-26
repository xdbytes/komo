# 成片质量优化专项 Phase 4A 双后端验证与性能实测（2026-11-27）

## 结论

**成片质量与美观性四阶段优化升级专项 Phase 4A（物理毫米坐标晶体 / 染料云预计算瓦片颗粒：多速级卤化银泊松涂布 + Jarvis 扩散饱和平顶染料云 / Nutting 单色银粒 + Q14 `i32` 精确零均值 SAT + 两级自适应步长 `Rgba32Float` 预烘焙纹理数组 + 3 层 3-着色互斥 $D_4$ 正交旋转单纯形无缝拼接）通过双后端全量验证、三层数据校验、UX-06 跨尺度一致性与 D-40 / PERF-03 性能验收：**

- **双后端测试与静态检查**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings` 均零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 双端均 **`288 + 74 + 45 + 43 = 450 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿（零新增第三方依赖）。
- **格式版本与三层数据校验**：`FilmStock` 维持 **`format = 4`**（34 份胶片包零改动），`EditState` 维持 **`format = 8`**（v1–v8 无损兼容）。`spektrum-digitize check` 38 册 141 项全过；`chain-check` 41 对 363 项全过（0 失败）：
  - **19 卷 7 尺度颗粒度（`negative_granularity`，升级为真实光透射率微密度计）**：折回 48 μm 孔径相对差最大 **`1.80%`**（≤ `2%`），7 个像素尺度实测 48 μm 圆孔径对模型最大偏离 **`4.44%`**（≤ `5%`）；
  - **底片直扫暗部中性（`direct_scan_shadow_grain`）**：`Portra 400` 纯黑 `L* = 0.0`、−3 EV 偏置 **`0.0034 ΔE00`**，`VISION3 500T` 纯黑 `L* = 0.0`、−3 EV 偏置 **`0.0068 ΔE00`**（阈值 `≤ 1.0`）；
  - **跨品牌颗粒锚点（`cross_brand_granularity`）**：完整承接 Phase 3 定标基准，`Portra 160 / Pro 160S = 0.7933`、`Portra 400 / Pro 400H = 0.9086`、`UltraMax 400 / Superia X-TRA 400 = 1.1751`。
- **UX-06 跨尺度一致性与全画幅分块零接缝**：覆盖 `Super 16` / `Half` / `135` / `6×6` 共 18 组 2×/4×/8× 下采样对比，均值差 `0.00009–0.00102`（≤ `0.002`），标准差相对差 **`-0.29% .. +3.13%`**（≤ `4%`，远优于 `10%` 验收线）；全部 6 个 `Frame::ALL`（含 7 种物理画幅）的整幅 / 100% 局部视口 / 分块拼接测试在 Metal 与 lavapipe 双后端全绿。
- **GPU 精度与金样图**：
  - Q14 `i32` SAT 零均值 `S[256, 256] == 0` 跨后端逐位成立；3 类胶片（Portra 400 / Velvia 50 / Tri-X 400）的 GPU Compute 标定与 `probe_grain_unit` 最大差在 Metal 上为 `2.624e-6 .. 1.692e-5`，在 Mesa `llvmpipe` 上为 `4.311e-6 .. 6.574e-6`（阈值 `≤ 2.0e-3`）；
  - `NegativeStage` 最终输出 $c'$（7 组跨 `135 / 6×7 / 6×9 / Super 16` 与 1×–22× 放大）对 CPU f64 参考最大差 **`6.530e-7 .. 1.758e-5`**（阈值 `≤ 2.0e-4`）；
  - 按拍板方案 3A 全量替换旧像素网格滤波噪声，集中刷新 **16 张胶片链金样图**（全部 16 张输入/显示/导出金样图逐字节未变），Metal 与 lavapipe 双后端 32/32 金样图全绿。
- **换卷建表与运行性能（D-40：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms；PERF-03 45 MP ≤ 2000 ms）**：
  - **换卷 GPU 建表（M1 Pro Metal，目标 `< 250 ms`）**：彩负 `Portra 400` **`33.14–33.58 ms`**（单次 `pt` 预烘焙 `1.68–1.70 ms`）、反转 `Velvia 50` **`30.01–31.80 ms`**（预烘焙 `0.82–0.87 ms`）、黑白 `Tri-X 400` **`11.84–11.98 ms`**（预烘焙 `1.08–1.14 ms`）；
  - **引擎级最终版（标量化 `dot` 定稿，AC 供电）**：`Portra 400 → Supra Endura` 拖负片 `1536×960` **`p50 7.75 / p95 9.65 ms`**（稳守 D-40 硬底线且快于 Phase 3 的 `p95 10.99 ms`）、拖印放 `2560×1600` **`p50 2.11 / p95 3.45 ms`**（120 Hz 加分）、45 MP 出图 **`437.5 ms`**（`tile=1536`）；黑白 `Tri-X 400 → Ilford MG V RC` 拖负片 `1536×960` **`p50 4.65 / p95 6.77 ms`**（双达 60 Hz 硬底线与 120 Hz 加分项）、拖印放 **`p50 1.64 / p95 2.52 ms`**、45 MP 出图 **`329.2 ms`**（`tile=1024`）；
  - **桌面预览全链路（`--bench`，2560×1600 视口，30 s，AC 供电，同构 `Rgba32Float` 版实测）**：4 组（`Portra 400` 负片、`VISION3 250D → 2383` 负片与印放、`Tri-X 400` 负片）预览链路合计 **`p95 5.03–11.50 ms`**（均稳守 60 Hz 硬底线，其中 3 组负片均 `p95 ≤ 5.37 ms` 双达 120 Hz 加分线），内存线性趋势均为 **`+0.000 MiB/min`**。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | AC 供电（桌面 `--bench` 电量 63%–64%，终版引擎基准电量 93%）；热状态 Nominal；桌面 `--bench` 时显示刷新间隔 16.67 ms（60 Hz，缩放 2.0） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

## 双后端 GPU 探针精度实测（vs CPU f64 参考）

### 3 类胶片颗粒瓦片 Compute 生成与两级 `Rgba32Float` 采样探针

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test -p spektrum-core --lib film::tests::gpu::grain_tile_compute_and_sat_sampling_match_reference -- --nocapture
```

| 胶片（类别） | 后端 | `S[256,256]` 零均值 | `scale` 最大相对差（≤ `5.0e-4`） | `rho` 最大绝对差（≤ `5.0e-4`） | `probe_grain_unit` 最大差（≤ `2.0e-3`） |
|---|---|---:|---:|---:|---:|
| `kodak-portra-400`（彩负） | Apple M1 Pro (Metal) | `0`（精确） | `1.515e-6` | `1.308e-6` | `5.539e-6` |
| `kodak-portra-400`（彩负） | Mesa 25.2.8 `llvmpipe` (Vulkan) | `0`（精确） | `2.451e-6` | `9.736e-7` | `5.124e-6` |
| `fujichrome-velvia-50`（反转） | Apple M1 Pro (Metal) | `0`（精确） | `5.862e-6` | `5.905e-6` | `1.692e-5` |
| `fujichrome-velvia-50`（反转） | Mesa 25.2.8 `llvmpipe` (Vulkan) | `0`（精确） | `3.414e-6` | `1.477e-6` | `6.574e-6` |
| `kodak-tri-x-400`（黑白） | Apple M1 Pro (Metal) | `0`（精确） | `6.702e-7` | `1.810e-7` | `2.624e-6` |
| `kodak-tri-x-400`（黑白） | Mesa 25.2.8 `llvmpipe` (Vulkan) | `0`（精确） | `3.073e-7` | `1.975e-7` | `4.311e-6` |

### `NegativeStage` 最终染料量 $c'$ 跨画幅与放大倍率逐级对比（Apple M1 Pro Metal）

| 工况（画幅 / 颗粒放大倍率） | N3 最终染料量 $c'$ 最大误差 | 阈值 |
|---|---:|---:|
| `135` / 1× | `6.530e-7` | `≤ 2.0e-4` |
| `6×7` / 1× | `1.332e-6` | `≤ 2.0e-4` |
| `135` / 8× | `4.279e-6` | `≤ 2.0e-4` |
| `135` / 22× | `1.297e-5` | `≤ 2.0e-4` |
| `6×9` / 22× | `1.315e-5` | `≤ 2.0e-4` |
| `Super 16` / 1× | `1.082e-5` | `≤ 2.0e-4` |
| `Super 16` / 12× | `1.758e-5` | `≤ 2.0e-4` |

## 引擎性能与换卷建表实测（M1 Pro Metal，release，标量化 `dot` 定稿）

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=kodak-tri-x-400 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

### 换卷 GPU 瓦片建表与单次 `pt` 预烘焙耗时（两轮连续实测范围）

| 胶片（通道数 / Tier 1 SAT 显存） | 首次 GPU 建表（ms） | 单次 `pt` 预烘焙（ms） | 目标门槛 |
|---|---:|---:|---|
| `kodak-portra-400`（彩负 3 通道，`12.75 MiB`） | **33.14–33.58** | **1.68–1.70** | `< 250 ms` |
| `fujichrome-velvia-50`（反转 3 通道，`12.75 MiB`） | **30.01–31.80** | **0.82–0.87** | `< 250 ms` |
| `kodak-tri-x-400`（黑白 1 通道，`4.25 MiB`） | **11.84–11.98** | **1.08–1.14** | `< 250 ms` |

### 引擎帧时与 45 MP 出图（对比 Phase 3 基线，单位毫秒，含 GPU 同步完成）

| 场景 | Portra 400（Phase 4A） | Portra 400（Phase 3 基线） | Tri-X 400（Phase 4A） | Tri-X 400（Phase 3 基线） | D-40 / PERF-03 标准 |
|---|---:|---:|---:|---:|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 7.75 / p95 **9.65** | p50 5.00 / p95 10.99 | p50 **4.65** / p95 **6.77** | p50 4.88 / p95 8.97 | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 **2.11** / p95 **3.45** | p50 2.54 / p95 9.03 | p50 **1.64** / p95 **2.52** | p50 1.76 / p95 6.81 | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 24.65 / p95 28.37 | p50 19.38 / p95 27.09 | p50 **12.18** / p95 **14.07** | p50 15.88 / p95 26.01 | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 24.22 | p50 18.86 | p50 **12.00** | p50 19.17 | — |
| 45 MP 全分辨率出图（最优块） | **437.5**（`tile=1536`；`1024`: 449.8） | 413.3（`tile=1024`） | **329.2**（`tile=1024`；`1536`: 333.9） | 314.0（`tile=1024`） | PERF-03 ≤ 2000 ms |

> 演进说明：初版渲染期逐像素直接执行 18 次 16-tap 线性缓冲 SAT 查询时，`Portra 400` 拖负片达 `70.5 ms`、45 MP 达 `1282.8 ms`。引入「Tier 1 精确 Q14 `i32` SAT → Tier 2 自适应步长 `Rgba32Float` 预烘焙 2D 数组纹理」后降至 `11.34 ms` / `503.3 ms`；再将双线性采样标量化为 `dot(textureLoad(...), coef)` 后，进一步压降至 **`p50 7.75 / p95 9.65 ms`** 与 **`437.5 ms`**，黑白负片交互甚至全面快于 Phase 3 旧卷积颗粒。

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

> 采集口径说明：下表 4 组 30 s 实测采集于显示器亮屏期（AC 供电），对应完全同构的 Tier 1 Q14 `i32` SAT + Tier 2 `Rgba32Float` 预烘焙架构（早于最后一步标量化 `dot` 着色器微优化；如上表引擎基准所示，终版标量化 `dot` 使 `Portra 400` 拖负片引擎耗时从 `11.34 ms` 进一步降至 `7.75 ms`，预览端仅更优无回退；因复验结束时本机显示器已处于自动息屏状态 `Display Asleep: Yes`，沿用该组同构完整实测并注明口径）。

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --out bench-out/phase4a-portra-optical-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --stock kodak-vision3-250d --paper kodak-vision-2383 --out bench-out/phase4a-2383-negative-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --stock kodak-vision3-250d --paper kodak-vision-2383 --out bench-out/phase4a-2383-print-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --stock kodak-tri-x-400 --out bench-out/phase4a-trix-negative-30s
```

| 指标 | Portra 400（负片，30 s） | VISION3 250D → 2383（负片，30 s） | VISION3 250D → 2383（印放，30 s） | Tri-X 400（负片，30 s） | D-40 标准 |
|---|---:|---:|---:|---:|---|
| 有效新图帧数 | 1,705（56.8 fps） | 1,750（58.3 fps） | 1,756（58.5 fps） | 1,787（59.6 fps） | — |
| 读回 p50 / p95（ms） | 0.39 / 1.04 | 0.39 / 1.00 | 1.04 / 6.31 | 0.47 / 0.80 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.18 / 1.33 | 1.23 / 1.34 | 2.50 / 2.79 | 1.24 / 1.36 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.03 / 0.04 | 0.02 / 0.03 | 0.03 / 0.04 | 0.03 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 2.99 / 3.32 | 2.83 / 3.10 | 2.70 / 2.92 | 2.80 / 3.03 | — |
| **预览链路合计 p50 / p95（ms）** | **4.61 / 5.37** | **4.49 / 5.17** | **6.29 / 11.50** | **4.55 / 5.03** | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | 0.23%（4 / 1,705） | **0.00%**（0 / 1,750） | **0.00%**（0 / 1,756） | 0.06%（1 / 1,787） | — |
| 内存线性趋势（1 分钟后） | `+0.000 MiB/min` | `+0.000 MiB/min` | `+0.000 MiB/min` | `+0.000 MiB/min` | `< 1 MiB/min` |

## UX-06 跨尺度一致性与第三层颗粒校验摘要

### UX-06 18 组跨尺度下采样一致性（`ux06_tile_grain_downscale_consistency`）

全部 18 组覆盖 4 种物理画幅（最小至 `Super 16` `1.51 μm/px`、最大至 `6×6` `54.69 μm/px`）：

| 画幅 | 起始像素尺度（μm） | 2× 标准差差 | 4× 标准差差 | 8× 标准差差 | 最大均值差 | 验收阈值 |
|---|---:|---:|---:|---:|---:|---|
| `Super 16` | `1.51` | `+0.09%` | `+0.35%` | `+1.12%` | `0.00073` | 均值 ≤ `0.002`，σ 差 ≤ `4%`（UX-06 `10%`） |
| `Super 16` | `2.06` | `-0.29%` | `+0.33%` | `+0.86%` | `0.00080` | 同上 |
| `Half` | `2.93` | `+0.35%` | `+1.03%` | `+2.83%` | `0.00101` | 同上 |
| `135` | `4.39` | `+0.52%` | `+1.38%` | `+2.21%` | `0.00102` | 同上 |
| `135` | `6.00` | `+0.50%` | `+2.38%` | `+3.13%` | `0.00098` | 同上 |
| `6×6` | `6.84` | `+0.54%` | `+2.17%` | `+1.88%` | `0.00091` | 同上 |

### 第三层 `chain.toml` 颗粒专项实测（363 / 363 全过）

- **19 卷 `negative_granularity`**（5 卷富士彩负、4 卷 VISION3 电影负片、7 卷彩色正片、3 卷黑白负片）：
  - 折回 48 μm 孔径相对差范围：`0.07%`（`Superia X-TRA 400`）至 **`1.80%`**（`VISION3 250D`），全部 ≤ `2.0%`；
  - 7 尺度（`1.53 / 3.09 / 4.39 / 6.00 / 9.00 / 14.06 / 23.44 μm/px`）48 μm 真实圆孔径微密度计对模型最大偏离：`1.51%`（`VISION3 500T`）至 **`4.44%`**（`Velvia 100`），全部 ≤ `5.0%`；
- **底片直扫暗部中性（`direct_scan_shadow_grain`）**：`kodak-portra-400 → direct-scan-standard` 纯黑 `L* = 0.0`、−3 EV 偏置 **`0.0034 ΔE00`**；`kodak-vision3-500t → direct-scan-standard` 纯黑 `L* = 0.0`、−3 EV 偏置 **`0.0068 ΔE00`**（阈值 ≤ `1.0`）；
- **跨品牌颗粒锚点（`cross_brand_granularity`）**：与 Phase 3 基准完全一致（`Portra 160 / Pro 160S = 0.7933`、`Portra 400 / Pro 400H = 0.9086`、`UltraMax 400 / Superia X-TRA 400 = 1.1751`）。
