# 阶段 2（彩色正片 / 反转片）双后端验证与性能实测（2026-11-26）

## 结论

**彩色正片（`StockKind::Reversal`，7 款经典型号）引擎、工具、数据与桌面方案 A UI 全部通过双后端验证与性能验收：**

- **双后端测试**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 **`224 + 73 + 43 + 37 = 377 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿。
- **反转片精度**：逐级对比、离散误差、分块零接缝与新增 3 张反转片金样图在双后端全部远优于阈值；既有 5 张负片金样图与既有 22 款胶片包**逐字节零改动**。
- **性能（按 D-40 验收：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms）**：
  - **引擎级**：`Fujichrome Velvia 50` 交互拖动 **`p50 5.66 ms / p95 6.20 ms`**、45 MP 出图 **`284.6 ms`**；`Fujichrome Provia 100F`（234 μm 大 DIR）交互拖动 **`p50 5.38 ms / p95 5.73 ms`**、45 MP 出图 **`401.4 ms`**；`Kodak Portra 400` 负片基线 **`p50 5.80 ms / p95 6.17 ms`**、45 MP 出图 **`320.3 ms`**（无退化）。三者均同时满足 60 Hz 硬底线与 120 Hz 加分项。
  - **桌面预览全链路（`--bench`，2560×1600 视口）**：`Fujichrome Velvia 50` 连续拖动 60 秒（3,445 帧新图），读回 + 上传 + 释放 + 显示合计 **`p50 4.13 ms / p95 7.15 ms / max 15.71 ms`**（`0 / 3,445` 帧超过 16 ms，双达 60 Hz 硬底线与 120 Hz 加分项）；`Kodak Portra 400` 印放拖动 30 秒（2,160 帧全 2560×1600 新图）合计 **`p50 6.44 ms / p95 11.81 ms`**（满足 60 Hz 硬底线）。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | 接电源（桌面 `--bench` 时电池 8% 充电中，120 Hz 缩放 2.0，窗口活跃且开启毛玻璃背景合成） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

## 引擎性能实测（M1 Pro Metal，release）

复现命令：

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=fujichrome-velvia-50 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=fujichrome-provia-100f SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 同步完成）：

| 场景 | Portra 400（负片基线） | Velvia 50（正片直扫） | Provia 100F（正片，234 μm DIR） | D-40 标准 |
|---|---|---|---|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 **5.80** / p95 **6.17** | p50 **5.66** / p95 **6.20** | p50 **5.38** / p95 **5.73** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 **2.69** / p95 **4.43** | p50 **1.84** / p95 **3.28** | p50 **1.80** / p95 **3.10** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 15.18 / p95 18.61 | p50 **11.67** / p95 **14.04** | p50 **10.45** / p95 **12.17** | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 16.07 | p50 **13.89** | p50 17.65 | — |
| 45 MP 全分辨率出图（`tile=1536`，24 块含读回拼接） | **320.3** | **284.6** | **401.4** | PERF-03 ≤ 2000 ms |

正片跳过 L3（33³ 印放）与 L4（相纸 4096 点曲线），直接由 `PrintStage::reversal_scan` 查 65³ 透射扫描表，全视口松手补全与 45 MP 出图均快于负片路径。

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

注：本轮同步修复了 `crates/spektrum-desktop/src/bench/report.rs` 中一处 M4 遗留的过滤条件（此前按 `(width, height) == viewport` 过滤，导致 M4 引入 `1536×960` 交互预算后拖胶片曝光的交互帧被排除在统计之外），现统计拖动开始后全部新显示帧；并在 `--bench` 中新增 `--stock <id>` 支持直接测量反转片。

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 60 --stock fujichrome-velvia-50 --out bench-out/stage2-velvia50-60s-v2
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --out bench-out/stage2-portra400-print-30s
```

| 指标 | Velvia 50（正片曝光，60 s） | Portra 400（印放曝光，30 s） | D-40 标准 |
|---|---:|---:|---|
| 有效新图帧数 | 3,445（57.4 fps） | 2,160（72.0 fps） | — |
| 读回 p50 / p95（ms） | 0.89 / 3.79 | 1.25 / 6.53 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.13 / 1.38 | 2.59 / 2.93 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.01 / 0.04 | 0.01 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 2.12 / 2.37 | 2.53 / 2.77 | — |
| **预览链路合计 p50 / p95（ms）** | **4.13 / 7.15** | **6.44 / 11.81** | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | **0.00%**（0 / 3,445） | 0.60%（13 / 2,160） | — |
| 内存 1 分钟后趋势 | +0.000 MiB/min | +0.000 MiB/min | < 1 MiB/min |

> 环境备注：桌面端 `--bench` 运行时机身电量仅 8%（充电中）且叠加窗口硬件毛玻璃背景合成与开发会话前台并发，因此完整端到端新图帧率略低于空载满电单测（57.4 / 72.0 fps），但预览链路合计耗时仍远低于 D-40 60 Hz 硬底线（Velvia 50 同时达 120 Hz 加分线）。

## 双后端精度验证（Metal vs Linux lavapipe）

| 检查项 | 阈值 | Apple M1 Pro（Metal） | Linux Docker（lavapipe） |
|---|---|---|---|
| 反转片 L1 `lg H`（夹到范围） | `≤ 5.0e-4` | `4.464e-5` | `3.319e-5` |
| 反转片 L2 染料量 `c` | `≤ 5.0e-5` | `6.095e-6` | `9.195e-6` |
| 反转片 L5 直扫 `XYZ`（相对） | `≤ 2.0e-4` | `1.463e-6` | `1.711e-6` |
| 反转片空间 + DIR + 颗粒 `c'`（1× / 14×） | `≤ 2.0e-4` | `1.032e-6` / `1.124e-6` | `1.072e-6` / `9.691e-7` |
| 反转片完整输出 QA-02（随机码值，Velvia 50） | `≤ 0.11`（QA-02 `1.0`） | `0.0004` 码值 | `0.0004` 码值 |
| 反转片真相机 DNG QA-02（`canon-5d3`，Provia 100F） | `≤ 0.11`（QA-02 `1.0`） | `0.0005` 码值 | `0.0004` 码值 |
| 反转片离散误差（曲线 / 65³ 扫描表 / 合计） | `≤ 0.05 / 0.25 / 1.0` | `0.023 / 0.151 / 0.151` | 同左（f64 确定性） |
| 反转片分块拼接 vs 整幅（`647×431`，`tile=200`，1× / 13×） | `≤ 1`、`≤ 0.1000%` | `0.0274%` / `0.0227%` | `0.0273%` / `0.0222%` |
| 反转片 100% 视口 `render_region` vs 分块拼接 | 逐位相同（`0`） | **`0 / 117,600`** | **`0 / 117,600`** |
| 新增 3 张反转片金样图（Velvia 50 / Provia 100F / DNG） | `≤ 1`、`≤ 0.1000%` | 最大 `0.0029%` | 最大 `0.0010%` |
| 既有 5 张负片金样图 | 逐字节不变 | 零改动，全部通过 | 零改动，全部通过 |
| 23 款相机胶片（16 负片 + 7 正片）DIR 化学扩散 MTF 误差 | `≤ 0.2` 百分点 | 全部通过 | 全部通过 |
| 数字化第二层 `check` / 第三层 `chain-check` | 0 失败 | 29 册 119 项 / 27 组 221 项全过 | 同左 |
