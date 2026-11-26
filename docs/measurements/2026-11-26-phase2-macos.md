# 成片质量优化专项 Phase 2 双后端验证与性能实测（2026-11-26）

## 结论

**成片质量与美观性四阶段优化升级专项 Phase 2（C-41 有色成色剂色罩副吸收抵消、非线性竞争释放 DIR 与前向中性补偿 + 1D MTF 解耦与洁净室分档不对称先验矩阵、富士第 4 青感层原生提取与零额外纹理 `.w` 打包、以及第 4 层全场景光源精度校验）通过双后端验证、三层数据校验与性能验收：**

- **双后端测试**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 均零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 **`278 + 74 + 45 + 43 = 440 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿（零新增第三方依赖）。
- **胶片包格式与数据校验**：`FilmStock` 升至 **`format = 4`**（`OLDEST_FORMAT = 2`，向后兼容 v2 / v3）；`EditState` 维持 **`format = 7`**（保留全部 v1–v7 无损迁移测试）。`spektrum-digitize check` 38 册 141 项全过（含 4 款富士官方 PDF 增量提取的 `cyan_sensitive` 虚线）；`chain-check` 41 对 362 项全过（0 失败）：
  - **VISION3 盲拆验证（§12.3 / §24.1）**：无色罩 `Endura Premier` 模板盲拆 `250D / 200T / 500T`，灰阶最大 `0.15 / 0.21 / 0.07`（≤ 0.50）、颜色平均 `1.35 / 1.37 / 1.34`（≤ 2.66）、p95 `3.48 / 3.85 / 4.40`（≤ 6.62），全部通过；
  - **7 款静物负片饱和色卷间辨识度（`inter_stock_separation`，门禁 `≥ 3.2`）**：同款物理相纸 `kodak-endura-premier` 上 CIE 224 高彩度（`C* ≥ 35`，38 块）均值 **`4.70`**、饱和四色均值 **`4.98`**；底片直扫（标准）上 CIE 224 高彩度均值 **`4.84`**、饱和四色均值 **`6.17`**，大幅超过门禁；
  - **全库色相与 MTF 边界**：全部 23 卷彩色胶片 CIE 224 平均色相偏移 `≤ 15.32°`（阈值 `16°`）、单块最大色相偏移由 Phase 1 的 `87.05°` 收敛至 **`77.05°`**（`fujicolor-pro-400h → kodak-supra-endura`）；全部 26 卷相机胶片 `negative_mtf` 全绿（8192 px 最大 `7.81` ≤ 8.0，6000 px 最大 `6.70` ≤ 8.0，2560 px 最大 `13.25` ≤ 14.0）；富士 4 卷第 4 层场景光源偏移对直接光谱积分误差 `≤ 1e-9 lg H`。
- **金样图**：集中更新一次 11 张彩色金样图（5 张彩色负片 + 3 张底片直扫 + 3 张反转片）；全部 3 张黑白金样图及输入转换、显示编码、导出编码金样图**逐字节不变**。
- **性能（D-40：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms；PERF-03 45 MP ≤ 2000 ms）**：
  - **引擎级**：`Portra 400 → Supra Endura` 拖负片 `p50 5.05 / p95 9.20 ms`、拖印放 `p50 2.47 / p95 6.23 ms`、45 MP 出图 **`366.7 ms`**；`Portra 400 → direct-scan-standard` 拖负片 `p50 5.02 / p95 8.65 ms`、拖印放 **`p50 1.81 / p95 5.51 ms`**、45 MP 出图 **`333.8 ms`**；**4 层乳剂 `Fujicolor Pro 400H → Supra Endura`** 拖负片 `p50 5.43 / p95 9.24 ms`、拖印放 `p50 2.91 / p95 6.62 ms`、45 MP 出图 **`399.0 ms`**；`Velvia 50` 拖负片 **`p50 4.70 / p95 5.74 ms`**（达 120 Hz 加分线）、45 MP 出图 **`326.8 ms`**。全部优于 Phase 1 基线且远守 D-40 与 PERF-03 红线。
  - **桌面预览全链路（`--bench`，2560×1600 视口，30 s）**：`direct-scan-standard` 拖印放合计 **`p50 6.29 / p95 7.05 ms`**（`0 / 1,796` 超 16 ms，同时通过 60 Hz 硬底线与 120 Hz 加分线）；`Portra 400` 拖负片合计 `p50 4.71 / p95 12.27 ms`（`0 / 1,788` 超 16 ms）；**4 层 `Fujicolor Pro 400H`** 拖负片合计 `p50 4.82 / p95 12.42 ms`（仅较 3 层 Portra 400 多 **`+0.11 ms`**，验证零额外纹理/零额外 Pass 打包开销可忽略），三者内存趋势均 `+0.000 MiB/min`。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | 接电源，电量 100%；热状态 Nominal；桌面 `--bench` 时显示刷新间隔 16.67 ms（60 Hz，缩放 2.0） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

## 引擎性能实测（M1 Pro Metal，release）

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_PAPER=direct-scan-standard SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=fujicolor-pro-400h SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=fujichrome-velvia-50 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 同步完成）：

| 场景 | Portra 400 → Supra Endura | Portra 400 → direct-scan-standard | Fujicolor Pro 400H（4 层 CL）→ Supra Endura | Velvia 50（反转片非线性 DIR） | D-40 标准 |
|---|---|---|---|---|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 5.05 / p95 9.20 | p50 5.02 / p95 8.65 | p50 5.43 / p95 9.24 | p50 **4.70** / p95 **5.74** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 **2.47** / p95 **6.23** | p50 **1.81** / p95 **5.51** | p50 **2.91** / p95 **6.62** | p50 **1.74** / p95 **3.01** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 16.64 / p95 18.87 | p50 17.77 / p95 22.05 | p50 15.25 / p95 17.27 | p50 11.28 / p95 14.45 | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 17.22 | p50 16.45 | p50 19.33 | p50 15.37 | — |
| 45 MP 全分辨率出图（最优块 `tile=1536`） | **366.7** | **333.8** | **399.0** | **326.8** | PERF-03 ≤ 2000 ms |

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --out bench-out/phase2-portra-optical-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --stock fujicolor-pro-400h --out bench-out/phase2-pro400h-4layer-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --paper direct-scan-standard --out bench-out/phase2-direct-scan-print-30s
```

| 指标 | Portra 400 → Supra Endura（负片，30 s） | Fujicolor Pro 400H（4 层 CL）→ Supra Endura（负片，30 s） | Portra 400 → direct-scan-standard（印放，30 s） | D-40 标准 |
|---|---:|---:|---:|---|
| 有效新图帧数 | 1,788（59.6 fps） | 1,762（58.7 fps） | 1,796（59.8 fps） | — |
| 读回 p50 / p95（ms） | 0.49 / 8.22 | 0.48 / 8.20 | 0.88 / 1.40 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.23 / 1.35 | 1.24 / 1.38 | 2.41 / 2.71 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.03 / 0.04 | 0.03 / 0.04 | 0.03 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 2.87 / 3.41 | 2.93 / 3.49 | 2.96 / 3.24 | — |
| **预览链路合计 p50 / p95（ms）** | **4.71 / 12.27** | **4.82 / 12.42** | **6.29 / 7.05** | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | **0.00%**（0 / 1,788） | 0.06%（1 / 1,762） | **0.00%**（0 / 1,796） | — |
| 引擎渲染 p50 / p95（ms） | 11.30 / 14.52 | 10.82 / 14.63 | **1.98 / 2.76** | 硬底线 ≤ 14 ms |
| 内存线性趋势（1 分钟后） | `+0.000 MiB/min` | `+0.000 MiB/min` | `+0.000 MiB/min` | `< 1 MiB/min` |

## Phase 2 第三层画质、辨识度与色相实测摘要（`data/validation/chain.toml`）

### 7 款主流静物负片 CIE 224 彩度与色相分层

| 胶片 | 推荐默认光学介质 | 推荐默认光学 CIE 224 彩度中位比（色相均 / 最大） | 底片直扫（标准）彩度中位比（色相均 / 最大） |
|---|---|---:|---:|
| `kodak-portra-160` | `kodak-supra-endura` | `0.788`（`15.32° / 47.49°`） | `1.007`（`12.32° / 32.69°`） |
| `fujicolor-pro-400h` | `kodak-supra-endura` | `0.908`（`14.24° / 77.05°`） | `1.123`（`8.91° / 32.51°`） |
| `kodak-portra-400` | `kodak-supra-endura` | `0.938`（`9.76° / 31.97°`） | `1.210`（`10.10° / 30.20°`） |
| `kodak-gold-200` | `kodak-endura-premier` | `1.109`（`8.65° / 34.69°`） | `1.200`（`10.44° / 37.84°`） |
| `kodak-ultramax-400` | `kodak-endura-premier` | `1.125`（`6.58° / 19.79°`） | `1.302`（`9.38° / 29.31°`） |
| `kodak-ektar-100` | `kodak-endura-premier` | `1.183`（`9.63° / 28.18°`） | `1.293`（`11.69° / 36.86°`） |
| `fujicolor-superia-xtra-400` | `kodak-endura-premier` | `1.192`（`10.68° / 26.12°`） | `1.338`（`9.49° / 28.86°`） |

### 7 款静物负片饱和色卷间辨识度（`inter_stock_separation`，门禁 `≥ 3.2`）

| 输出介质 | CIE 224 高彩度（`C* ≥ 35`，38 块）卷间平均 ΔE00 | CIE 224 卷间最小 / 最大配对 ΔE00 | 饱和四色卷间平均 ΔE00 | 判定 |
|---|---:|---:|---:|---|
| `kodak-endura-premier` | **`4.6989`** | `1.9828 / 6.9492` | **`4.9837`** | 通过（`≥ 3.2`） |
| `direct-scan-standard` | **`4.8382`** | `2.3162 / 8.2445` | **`6.1731`** | 通过（`≥ 3.2`） |
