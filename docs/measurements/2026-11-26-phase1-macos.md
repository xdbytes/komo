# 成片质量优化专项 Phase 1 双后端验证与性能实测（2026-11-26）

## 结论

**成片质量与美观性四阶段优化升级专项 Phase 1（按胶片品类智能匹配默认印放介质、`PrintOutput::DirectNegScan` 底片直扫模式 + P0-5 低密度暗部颗粒防偏置、反转片 DIR 解耦修复与温和 SDR 高光肩部）通过双后端验证、三层数据校验与性能验收：**

- **双后端测试**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 均零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 **`275 + 74 + 44 + 43 = 436 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿（零新增第三方依赖）。
- **数据校验与色度跃升**：`spektrum-digitize check` 38 册 141 项全过、`chain-check` 扩至 41 对 360 项全过（0 失败）。7 款主流静物负片开箱默认光学印放 CIE 224 中位彩度比均值提升至 **`0.945`**（`0.750–1.091`，Phase 1 门禁 `≥ 0.85`）；底片直扫标准模式达到 `0.938–1.235` 且暗部 $L^*(-3\text{ EV}) = 1.79–2.45 \le 2.5$；P0-5 暗部颗粒截断偏置 `ΔE00 = 0.0020`（Portra 400）/ `0.0136`（VISION3 500T）（限值 `≤ 1.0`）；`Astia 100F` / `Ektachrome E100` / `E100VS` / `Velvia 100` 层间 DIR 全部恢复非零。
- **金样图**：集中更新一次 5 张彩色负片金样图（新默认 `Supra Endura` + 解耦 DIR + P0-5 包络）与 3 张反转片金样图（解耦 DIR + $k = 0.82$ 高光肩部），新增 3 张底片直扫金样图；3 张黑白金样图及全部输入/显示/导出金样图逐字节不变。
- **性能（D-40：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms）**：
  - **引擎级**：`Portra 400 → Supra Endura` 拖负片 `p50 5.13 / p95 10.24 ms`、拖印放 `p50 2.57 / p95 7.38 ms`、45 MP 出图 `384.4 ms`；`Portra 400 → direct-scan-standard` 拖负片 `p50 5.38 / p95 11.40 ms`、拖印放 **`p50 1.79 / p95 6.63 ms`**（快于光学印放，兼达 120 Hz 加分线）、45 MP 出图 **`362.4 ms`**；`Velvia 50` 拖负片 `p50 5.77 / p95 11.85 ms`、45 MP 出图 `402.3 ms`。三者全部守住 14 ms 硬底线与 PERF-03 `≤ 2000 ms`。
  - **桌面预览全链路（`--bench`，2560×1600 视口）**：`direct-scan-standard` 拖印放（窗口活跃，30 s / 1,796 帧）合计 **`p50 6.34 / p95 7.06 ms`**、`0` 帧超 16 ms、引擎 `p95 2.90 ms`，同时通过 60 Hz 硬底线与 120 Hz 加分线；`Supra Endura` 拖负片（60 s / 3,573 帧，后台窗口）合计 `p50 4.85 / p95 10.70 ms`、`direct-scan-standard` 拖负片（30 s / 1,797 帧，后台窗口）合计 `p50 4.88 / p95 11.45 ms`（`0` 帧超 16 ms），三者均稳定 60 Hz 且内存趋势 `+0.000 MiB/min`。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | 接电源，电量 90%，不在充电；热状态 Nominal；桌面 `--bench` 时显示刷新间隔 16.67 ms（60 Hz，缩放 2.0） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

## 引擎性能实测（M1 Pro Metal，release）

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_PAPER=direct-scan-standard SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=fujichrome-velvia-50 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 同步完成）：

| 场景 | Portra 400 → Supra Endura（新默认光学） | Portra 400 → direct-scan-standard（底片直扫） | Velvia 50（反转片 + 肩部 + 解耦 DIR） | D-40 标准 |
|---|---|---|---|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 5.13 / p95 10.24 | p50 5.38 / p95 11.40 | p50 5.77 / p95 11.85 | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 2.57 / p95 7.38 | p50 **1.79** / p95 **6.63** | p50 1.88 / p95 7.21 | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 17.44 / p95 23.09 | p50 17.64 / p95 24.30 | p50 15.20 / p95 23.32 | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 18.52 | p50 17.79 | p50 16.05 | — |
| 45 MP 全分辨率出图（最优块 `tile=1536`，反转片 `1024`） | **384.4** | **362.4** | **402.3** | PERF-03 ≤ 2000 ms |

底片直扫的 `PrintStage` 仅执行一次 `33³` 四面体去串色查表 + 解析 S 曲线，比光学印放的 `33³` 印放 + `65³` 扫描两次四面体查表更省，因此拖印放曝光、100% 平移与 45 MP 出图均快于光学印放。

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 60 --out bench-out/phase1-optical-60s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --paper direct-scan-standard --out bench-out/phase1-direct-scan-print-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --paper direct-scan-standard --out bench-out/phase1-direct-scan-neg-30s
```

| 指标 | Portra 400 → Supra Endura（负片曝光，60 s） | Portra 400 → direct-scan-standard（印放曝光，30 s） | Portra 400 → direct-scan-standard（负片曝光，30 s） | D-40 标准 |
|---|---:|---:|---:|---|
| 窗口活跃状态 | 否（后台） | **是（前台）** | 否（后台） | — |
| 有效新图帧数 | 3,573（59.5 fps，60 Hz 屏） | 1,796（59.8 fps，60 Hz 屏） | 1,797（59.9 fps，60 Hz 屏） | — |
| 读回 p50 / p95（ms） | 0.63 / 6.50 | 0.90 / 1.34 | 0.51 / 7.23 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.24 / 1.36 | 2.37 / 2.73 | 1.23 / 1.36 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.03 / 0.04 | 0.03 / 0.04 | 0.03 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 2.84 / 3.16 | 3.00 / 3.29 | 2.87 / 3.27 | — |
| **预览链路合计 p50 / p95（ms）** | **4.85 / 10.70** | **6.34 / 7.06** | **4.88 / 11.45** | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | 0.03%（1 / 3,573） | **0.00%**（0 / 1,796） | **0.00%**（0 / 1,797） | — |
| 引擎渲染 p50 / p95（ms） | 11.48 / 13.93 | **1.86 / 2.90** | 4.39 / 11.94 | 硬底线 ≤ 14 ms |
| 内存线性趋势（1 分钟后） | `+0.000 MiB/min` | `+0.000 MiB/min` | `+0.000 MiB/min` | `< 1 MiB/min` |

注：两次负片拖动时终端保留前台焦点，窗口处于非活跃态，macOS Metal 对后台窗口的 `map_async` 读回有调度延迟（读回 GPU 映射 p95 约 6–7 ms；前台活跃态仅 0.39 ms），即便如此仍全部守住 16 ms 硬底线。

## 双后端精度验证（Metal vs Linux lavapipe）

| 检查项 | 阈值 | Apple M1 Pro（Metal） | Linux Docker（lavapipe） |
|---|---|---|---|
| 底片直扫 `u(c)` 逐级探针（Standard / Soft） | `≤ 1.0e-4` | `5.434e-7` / `5.130e-7` | `4.852e-7` / `4.748e-7` |
| 底片直扫完整输出（Standard / Soft，10 位码值） | `≤ 0.1` | `0.0002` / `0.0003` | `0.0003` / `0.0004` |
| 底片直扫完整空间 + 解耦 DIR + P0-5 颗粒输出 | `≤ 0.1` | `0.0003` | `0.0003` |
| 底片直扫 `33³` 去串色表离散误差 | `≤ 0.05` 码值 | `0.0072` | 同左（f64 确定性） |
| QA-02 底片直扫（合成 Std / Soft；真 DNG `canon-5d3`） | `≤ 0.11` | `0.0004` / `0.0005` / `0.0004` | `0.0005` / `0.0005` / `0.0006` |
| 底片直扫分块拼接 vs 整幅 GPU（`647×431`，`tile=200`，1× / 13×） | `≤ 1`、`≤ 0.1000%` | `0.0813%` / `0.0612%` | `0.0814%` / `0.0613%` |
| 底片直扫 100% 视口 `render_region` vs 分块拼接（1× / 13×） | 逐位相同 | **`0 / 117,600`** | **`0 / 117,600`** |
| 反转片 L1 / L2 / L5 逐级误差（含解耦 DIR + 肩部） | `5e-4 / 5e-5 / 2e-4` | `4.464e-5 / 6.095e-6 / 1.463e-6` | `3.319e-5 / 9.195e-6 / 1.711e-6` |
| 反转片空间 + 解耦 DIR + 颗粒 `c′`（1× / 14×） | `≤ 2.0e-4` | `1.027e-6` / `1.141e-6` | `1.135e-6` / `1.162e-6` |
| 反转片完整输出（1× / 14×，含 $k = 0.82$ 肩部） | `≤ 0.1` | `0.0004` / `0.0004` | `0.0004` / `0.0005` |
| QA-02 反转片（Velvia 50 合成 / DNG `canon-5d3` Provia 100F） | `≤ 0.11` | `0.0004` / `0.0004` | `0.0003` / `0.0004` |
| 反转片分块拼接 vs 整幅 GPU（1× / 13×）与 `render_region` | `≤ 0.1000%` / 逐位相同 | `0.0273%` / `0.0226%`；`0 / 117,600` | `0.0273%` / `0.0228%`；`0 / 117,600` |
| 负片 N3 `c′`（含解耦 DIR + P0-5 包络，135/6×7/6×9/Super 16） | `≤ 2.0e-4` | `6.697e-7–1.390e-6` | `6.513e-7–8.483e-7` |
| 新增 3 张底片直扫金样图（CPU 参考 / GPU） | `≤ 1`、`≤ 0.1000%` | CPU 0；GPU 最大 `0.0041%` | CPU 0；GPU 最大 `0.0043%` |
| 更新 5 张彩色负片 + 3 张反转片金样图（CPU 参考 / GPU） | `≤ 1`、`≤ 0.1000%` | CPU 0；GPU 最大 `0.0067%` | CPU 0；GPU 最大 `0.0049%` |
| 既有 3 张黑白金样图与全部输入/显示/导出金样图 | 逐字节不变 | 零改动，全部通过 | 零改动，全部通过 |
| 数字化第二层 `check` / 第三层 `chain-check` | 0 失败 | 38 册 141 项 / 41 组 360 项全过 | 同左 |

## Phase 1 第三层画质与色度实测摘要（`data/validation/chain.toml`）

### 7 款主流静物负片 CIE 224 中位彩度比与暗部对比

| 胶片 | Phase 1 默认光学介质 | 默认光学 CIE 224 彩度中位比 | 底片直扫（标准）彩度中位比 | 底片直扫灰阶 ΔE00（中调 / 暗部） |
|---|---|---:|---:|---:|
| `kodak-portra-400` | `kodak-supra-endura` | `0.893`（柔顺直扫 `0.969`） | `1.113` | `3.56 / 3.97` |
| `kodak-portra-160` | `kodak-supra-endura` | `0.750` | `0.938` | `2.70 / 1.02` |
| `kodak-ektar-100` | `kodak-endura-premier` | `1.091` | `1.184` | `4.25 / 5.54` |
| `kodak-gold-200` | `kodak-endura-premier` | `0.995` | `1.100` | `4.47 / 5.84` |
| `kodak-ultramax-400` | `kodak-endura-premier` | `1.016` | `1.218` | `2.60 / 2.96` |
| `fujicolor-pro-400h` | `kodak-supra-endura` | `0.790` | `1.002` | `3.14 / 4.71` |
| `fujicolor-superia-xtra-400` | `kodak-endura-premier` | `1.082` | `1.235` | `2.68 / 4.23` |
| **7 款均值** | 智能品类匹配 | **`0.945`**（原锁死 Portra Endura 约 `0.695`） | **`1.113`** | 全项 `≤ 6.0` |

### P0-5 底片直扫低密度暗部颗粒防偏置（`direct_scan_shadow_grain`）

| 组合 | 纯黑 $L^*$ | −3 EV 参考 $L^*$ | −3 EV 含颗粒均值 $L^*$ | −3 EV 含颗粒偏置 ΔE00（限值 `≤ 1.0`） |
|---|---:|---:|---:|---:|
| `kodak-portra-400 → direct-scan-standard` | `0.0000` | `1.7936` | `1.7954` | **`0.0020`** |
| `kodak-vision3-500t → direct-scan-standard` | `0.0000` | `2.4496` | `2.4524` | **`0.0136`** |

### 恢复非对角层间 DIR 的代表胶片包（`data/films/*.toml`）

- `fujichrome-astia-100f`：`[[0, 0.025, 0.005], [0.025, 0, 0.025], [0.005, 0.025, 0]]`（修复前全零）
- `kodak-ektachrome-e100`：`[[0, 0.028, 0.006], [0.028, 0, 0.028], [0.006, 0.028, 0]]`（修复前全零）
- `kodak-ektachrome-e100vs`：`[[0.0064, 0.045, 0.009], [0.045, 0.0559, 0.045], [0.009, 0.045, 0.0251]]`（修复前红行归零）
- `fujichrome-velvia-100`、`fujicolor-pro-400h`、`fujicolor-superia-xtra-400`：非对角层间项完整保留 `stocks.toml` 原值，全部 23 款彩色胶片 `negative_mtf` 第三层校验全过。
