# 阶段 3（黑白负片与可变反差黑白相纸）双后端验证与性能实测（2026-11-26）

## 结论

**黑白负片（`StockKind::BwNegative`，Tri-X 400、T-Max 100、T-Max 400）与黑白相纸（`StockKind::BwPaper`，Multigrade V RC Deluxe、Multigrade FB Warmtone）的引擎、工具、数据与桌面界面通过双后端验证与性能验收：**

- **双后端测试**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 **`243 + 74 + 44 + 37 = 398 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿（本阶段没有加依赖）。
- **黑白精度**：逐级对比、离散误差、分块零接缝与新增 3 张黑白金样图在双后端全部远低于阈值；既有 8 张彩色金样图（5 张负片、3 张正片）逐字节不变；既有 29 款胶片包只改了 `format = 2` → `3` 一行，数据和 `data_version` 不变。
- **性能（D-40：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms）**：
  - **引擎级**：Tri-X 400 → MG V RC（红镜）拖负片曝光 **`p50 4.05 / p95 7.83 ms`**、拖印放曝光 **`p50 1.70 / p95 5.33 ms`**、45 MP 出图 **`298.8 ms`**；同一次测量里 Portra 400 负片基线是 `4.27 / 8.20`、`2.32 / 5.90`、`326.9 ms`，黑白在每一项上都不慢于彩色负片。拖负片曝光的 p95 两者都略高于 7 ms 的加分线（今天机器整体比阶段 2 那次慢约 2 ms，同一款 Portra 阶段 2 记的是 p95 6.17），守住 14 ms 硬底线。
  - **桌面预览全链路（`--bench`，2560×1600 视口）**：Tri-X 400 拖负片曝光 60 秒（3,588 帧新图）合计 **`p50 4.89 / p95 5.49 / max 9.18 ms`**；拖印放曝光 30 秒（1,801 帧）合计 **`p50 6.26 / p95 7.64 / max 11.63 ms`**；两者都 `0` 帧超过 16 ms，同时达到 60 Hz 硬底线和 120 Hz 加分线。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | 接电源，电量 85%，不在充电；桌面 `--bench` 时显示刷新间隔 16.67 ms（60 Hz，缩放 2.0，窗口活跃） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

注：这次 `--bench` 读到的刷新间隔是 60 Hz（阶段 2 那次是 120 Hz），所以新图帧率封顶约 60 帧/秒；预览链路合计耗时（读回 + 上传 + 释放 + 显示）不受刷新率影响，可以和以前的记录直接比。

## 引擎性能实测（M1 Pro Metal，release）

`perf03_and_checkpoint2_engine_bench` 加了黑白负片：`SPEKTRUM_BENCH_STOCK` 是黑白负片时，库里补上默认彩色负片和 `print.bw_paper`（默认 MG V RC），并挂红镜（滤镜只换曝光表的起点，耗时和无滤镜一样）。

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=kodak-tri-x-400 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=kodak-t-max-100 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 同步完成），三列是同一次连着跑的：

| 场景 | Portra 400（彩色负片基线） | Tri-X 400 → MG V RC（红镜） | T-Max 100 → MG V RC（红镜） | D-40 标准 |
|---|---|---|---|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 4.27 / p95 8.20 | p50 **4.05** / p95 **7.83** | p50 **3.99** / p95 **7.83** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 2.32 / p95 5.90 | p50 **1.70** / p95 **5.33** | p50 **1.69** / p95 **4.26** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 15.32 / p95 15.86 | p50 **12.79** / p95 **13.34** | p50 **12.85** / p95 **13.22** | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 16.58 | p50 **14.08** | p50 **13.88** | — |
| 45 MP 全分辨率出图（`tile=1536`，24 块含读回拼接） | 326.9 | **298.8** | **303.1** | PERF-03 ≤ 2000 ms |

黑白的负片环节和彩色负片同样的遍数和抽头；印放环节 `bw_print_stage` 只查一张一维号数表，比彩色的 33³ 印放 + 65³ 扫描两次四面体插值省，所以拖印放、松手补全和出图都更快。

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 60 --stock kodak-tri-x-400 --out bench-out/stage3-trix400-60s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --stock kodak-tri-x-400 --out bench-out/stage3-trix400-print-30s
```

| 指标 | Tri-X 400（负片曝光，60 s） | Tri-X 400（印放曝光，30 s） | 阶段 2 Velvia 50（负片曝光，60 s） | D-40 标准 |
|---|---:|---:|---:|---|
| 有效新图帧数 | 3,588（59.8 fps，60 Hz 屏） | 1,801（60.0 fps，60 Hz 屏） | 3,445（57.4 fps，120 Hz 屏） | — |
| 读回 p50 / p95（ms） | 0.45 / 0.65 | 0.99 / 2.42 | 0.89 / 3.79 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.31 / 1.46 | 2.56 / 2.83 | 1.13 / 1.38 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.03 / 0.04 | 0.03 / 0.05 | 0.01 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 3.06 / 3.52 | 2.56 / 2.82 | 2.12 / 2.37 | — |
| **预览链路合计 p50 / p95（ms）** | **4.89 / 5.49** | **6.26 / 7.64** | 4.13 / 7.15 | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | **0.00%**（0 / 3,588） | **0.00%**（0 / 1,801） | 0.00% | — |
| 引擎渲染 p50 / p95（ms） | 8.78 / 12.89 | 2.42 / 4.80 | — | — |
| 内存（拖动中） | 691–696 MiB 持平 | 866 MiB 持平 | 752–764 MiB 持平 | < 1 MiB/min |

- 拖负片曝光时桌面里的“引擎渲染”（最后一步提交到 GPU 完成）比引擎单测高，是因为桌面版在 60 Hz 下每帧都换参数、渲染线程和界面线程同时用 GPU；它不在预览链路合计里，端到端延迟 p50 21.1 ms（滑块变化到这一帧 present）。
- 两次都是在结束前一刻的松手补全时内存跳到约 1 GB（全视口的整幅结果），和阶段 2 的记录一样，不是泄漏。

## 双后端精度验证（Metal vs Linux lavapipe）

| 检查项 | 阈值 | Apple M1 Pro（Metal） | Linux Docker（lavapipe） |
|---|---|---|---|
| 黑白 L1 `lg H`（夹到范围，5 组胶片 × 滤镜 × 号数 × 相纸） | `≤ 5.0e-4` | `≤ 1.165e-5` | `≤ 1.174e-5` |
| 黑白 L2 净银密度 `d` | `≤ 5.0e-5` | `≤ 2.587e-6` | `≤ 2.691e-6` |
| 黑白相纸密度 `D_g` | `≤ 1.0e-4` | `≤ 2.377e-6` | `≤ 1.763e-6` |
| 黑白完整输出（工作空间，码值） | `≤ 0.1` | `≤ 0.0018` | `≤ 0.0014` |
| 黑白空间 + 邻接 + 单色颗粒 `d′`（1× / 12×） | `≤ 2.0e-4` | `4.938e-7` / `4.109e-7` | `4.633e-7` / `3.981e-7` |
| 负片输出三通道、印放输出 R = G = B | 逐位相同 | 通过 | 通过 |
| QA-02 黑白（随机码值：无镜 2 号 / 红镜 4 号） | `≤ 0.11` | `0.0008` / `0.0011` | `0.0008` / `0.0011` |
| QA-02 黑白真相机 DNG（`canon-5d3`，T-Max 100 黄镜，MG FB Warmtone 2 号） | `≤ 0.11` | `0.0006` | `0.0006` |
| 中灰锁定（号数 −1…5 每 0.05，两对，f64） | `< 1e-12` | `9.16e-16` | `9.16e-16` |
| 离散误差（净银密度 4096 点 / 号数表 32768 点） | `≤ 0.05` 码值 | `0.0029` / `0.0219` | 同左（f64 确定性） |
| 黑白分块拼接 vs 整幅（`647×431`，`tile=200`，1× / 13×） | `≤ 1`、`≤ 0.1000%` | `0.0151%` / `0.0158%` | `0.0157%` / `0.0153%` |
| 黑白 100% 视口 `render_region` vs 分块拼接 | 逐位相同 | **`0 / 117,600`** | **`0 / 117,600`** |
| 新增 3 张黑白金样图（CPU 参考 / GPU） | `≤ 1`、`≤ 0.1000%` | CPU 0；GPU 最大 `0.0043%` | CPU 0；GPU 最大 `0.0029%` |
| 既有 8 张彩色金样图 | 逐字节不变 | 零改动，全部通过 | 零改动，全部通过 |
| 数字化第二层 `check` / 第三层 `chain-check` | 0 失败 | 38 册 141 项 / 31 组 247 项全过 | 同左 |

8 位显示编码的 TPDF 抖动每个通道各取一个噪声，所以 8 位黑白图三个通道最多差 2 个码值（引擎交出的工作空间 RGB 是逐位相同的）；金样图的 GPU 比对按这一条放宽，真 DNG 出图实测也是 2。

## 真 DNG 目检图

`bench-out/2026-11-26-stage3-bw-compare/index.html`（本地，不进仓库；样张是 Nexus 6P 前摄的人像 DNG，只在本地对照）：5 种滤镜、5 档号数、3 款胶片、2 款相纸，原尺寸颗粒截块放大 4 倍，以及天空、脸颊、背光橙色上衣、亮面岩石 4 块区域的相对亮度。Tri-X 2 号相对无滤镜：天空 黄 −0.45 / 橙 −0.70 / 红 −0.92 / 绿 −0.26 档，亮侧脸颊 +0.30 / +0.45 / +0.56 / −0.07 档。
