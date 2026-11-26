# 成片质量优化专项 Phase 3 双后端验证与性能实测（2026-11-27）

## 结论

**成片质量与美观性四阶段优化升级专项 Phase 3（电影正片 `VISION 2383` 放映厅 LAD 白适应与 UV 截止 3 通道窄带加法印片灯、实体反射相纸可选表面质感 `PrintSurface` 覆盖彩色与黑白相纸、以及跨品牌颗粒锚点定标收口与 `cross_brand_granularity` 回归门禁）通过双后端验证、三层数据校验与性能验收：**

- **双后端测试**：Apple M1 Pro（Metal）与 Linux Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2）上 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 均零警告，`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 **`288 + 74 + 45 + 43 = 450 passed, 0 failed`**；`spektrum-core` 通过 `aarch64-apple-ios` 交叉 `clippy`；双 `cargo deny`（`deny.toml` / `deny-core.toml`）全绿（零新增第三方依赖）。
- **格式与三层数据校验**：`FilmStock` 维持 **`format = 4`**（`data/films/*.toml` 零改动）；`EditState` 升至 **`format = 8`**（新增 `[print] surface`，覆盖 v1–v7 全历史版本无损自动迁移单测）。`spektrum-digitize check` 38 册 141 项全过；`chain-check` 41 对 363 项全过（0 失败）：
  - **电影正片 `VISION 2383` LAD 专项（`print_film_lad`，4 卷 VISION3 全部通过）**：实测 gross Status A LAD 精确命中 **`(1.0900, 1.0600, 1.0300)`**（偏差 `0.0000 ≤ 0.005`），LAD 中灰输出 `[0.1099, 0.1099, 0.1098]`（`ΔE00 = 0.0112 ≤ 0.05`），清片基标量归一 `[1.0000, 0.9830, 0.8374]`（暖白高光 `R > B`），−2 EV 暗部 `B/R = 1.2028`（青冷暗部 `B > R`）；GPU 逐级误差：L3 加法印片表 `4.84e-7 lg H′`（≤ `5e-5`）、L5 5400 K 氙灯 XYZ 相对误差 `2.20e-5`（≤ `2e-4`）、全链路 QA-02 `0.0047` 个 10 位码值（≤ `0.11`）。
  - **实体相纸可选纸面质感（`PrintSurface`：`Clean` / `Glossy` / `Lustre` / `Matte`）**：同时覆盖彩色反射相纸（`StockKind::Paper`，吸收进 L5 `65³` 扫纸表）与黑白反射相纸（`StockKind::BwPaper`，通过 `PrintParams.scan_lo.xy` 线性映射），默认 `Clean` 逐位不变；彩色 `Matte` 输出 GPU 对 f64 参考 `0.0008` 码值、65³ 表离散误差 `0.0966` 码值（≤ `0.25`）、QA-02 `0.0010` 码值；黑白 `Matte` GPU 对参考 `0.0008` 码值；零运行期额外 GPU 开销。
  - **跨品牌颗粒锚点收口（`cross_brand_granularity`）**：维持 `template_pgi = 34.0` 不动（方案 3B，既有 7 款柯达静物负片金样图逐字节不变）；16 款彩色负片在 ISO 5-3 净视觉密度 1.0 处等效 48 μm 视觉 RMS 全部落在 `1.94–5.13`，同速跨品牌比值 `Portra 160 / Pro 160S = 0.7933`、`Portra 400 / Pro 400H = 0.9086`、`UltraMax 400 / Superia X-TRA 400 = 1.1751`，全部落入 `[0.65, 1.45]` 且各系列随 ISO 严格单调递增。
- **金样图**：既有 30 张金样图**全部逐字节不变**；新增 2 张 Phase 3 专项金样图（`film_2383_vision3_250d_256x128.png`、`film_surface_matte_256x128.png`），Metal 实测 GPU 差异 `0.0031%` / `0.0020%`（阈值 `≤ 0.1000%`），Metal 与 Linux lavapipe 双后端全绿。
- **性能（D-40：60 Hz 硬底线引擎 ≤ 14 ms / 预览链路 p95 ≤ 16 ms；120 Hz 加分项 ≤ 7 ms / ≤ 8 ms；PERF-03 45 MP ≤ 2000 ms）**：
  - **引擎级（电池供电 78%–79%）**：`Portra 400 → Supra Endura` 拖负片 `p50 5.00 / p95 10.99 ms`、拖印放 `p50 2.54 / p95 9.03 ms`、45 MP 出图 **`413.3 ms`**；黑白 `Tri-X 400 → Ilford MG V RC` 拖负片 `p50 4.88 / p95 8.97 ms`、拖印放 **`p50 1.76 / p95 6.81 ms`**（达 120 Hz 加分线）、45 MP 出图 **`314.0 ms`**。
  - **桌面预览全链路（`--bench`，2560×1600 视口，30 s，电池供电 78%–79%）**：
    - `VISION3 250D → VISION 2383` 拖印放合计 **`p50 6.12 / p95 6.74 ms`**（`0 / 1,794` 超 16 ms，同时通过 60 Hz 硬底线与 120 Hz 加分线，引擎渲染 `p50 2.91 / p95 4.70 ms`）；
    - `VISION3 250D → VISION 2383` 拖负片合计 **`p50 4.79 / p95 12.37 ms`**（`0 / 1,788` 超 16 ms，引擎渲染 `p50 11.15 / p95 12.95 ms`）；
    - `Portra 400 → Supra Endura` 拖负片合计 **`p50 4.81 / p95 12.06 ms`**（`0 / 1,785` 超 16 ms，引擎渲染 `p50 11.87 / p95 13.13 ms`）；
    - 三者内存线性趋势均 **`+0.000 MiB/min`**。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro（10 核 CPU / 16 核 GPU），32 GB，macOS 27.2.1 (26B131) |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 电源与显示 | 电池供电（电量 78%–79%）；热状态 Nominal；桌面 `--bench` 时显示刷新间隔 16.67 ms（60 Hz，缩放 2.0） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan） |

## 引擎性能实测（M1 Pro Metal，release）

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
SPEKTRUM_BENCH_STOCK=kodak-tri-x-400 SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 同步完成）：

| 场景 | Portra 400 → Supra Endura | Tri-X 400 → Ilford MG V RC（黑白） | D-40 / PERF-03 标准 |
|---|---|---|---|
| 拖胶片曝光（1536×960 交互预算，n=120） | p50 5.00 / p95 10.99 | p50 4.88 / p95 8.97 | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 拖印放 / 缓存命中（2560×1600，n=120） | p50 **2.54** / p95 9.03 | p50 **1.76** / p95 **6.81** | 硬底线 ≤ 14 ms / 加分 ≤ 7 ms |
| 松手补全（2560×1600 全视口，n=40） | p50 19.38 / p95 27.09 | p50 15.88 / p95 26.01 | — |
| 100% 视口平移（45 MP 原图，n=60） | p50 18.86 | p50 19.17 | — |
| 45 MP 全分辨率出图（最优块 `tile=1024`） | **413.3** | **314.0** | PERF-03 ≤ 2000 ms |

## 桌面端预览链路实测（M1 Pro Metal，release `--features bench`）

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --out bench-out/phase3-portra-optical-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --stock kodak-vision3-250d --paper kodak-vision-2383 --out bench-out/phase3-2383-negative-30s
cargo run --release -p spektrum-desktop --features bench -- --bench --duration 30 --target print --stock kodak-vision3-250d --paper kodak-vision-2383 --out bench-out/phase3-2383-print-30s
```

| 指标 | Portra 400 → Supra Endura（负片，30 s） | VISION3 250D → VISION 2383（负片，30 s） | VISION3 250D → VISION 2383（印放，30 s） | D-40 标准 |
|---|---:|---:|---:|---|
| 有效新图帧数 | 1,785（59.5 fps） | 1,788（59.6 fps） | 1,794（59.8 fps） | — |
| 读回 p50 / p95（ms） | 0.56 / 7.81 | 0.55 / 8.16 | 0.89 / 1.35 | — |
| 上传 `paint_image` p50 / p95（ms） | 1.19 / 1.30 | 1.26 / 1.37 | 2.48 / 2.71 | — |
| 释放 `drop_image` p50 / p95（ms） | 0.03 / 0.04 | 0.03 / 0.04 | 0.03 / 0.04 | — |
| 显示 `draw(其余) + present` p50 / p95（ms） | 2.97 / 3.24 | 2.89 / 3.10 | 2.70 / 2.97 | — |
| **预览链路合计 p50 / p95（ms）** | **4.81 / 12.06** | **4.79 / 12.37** | **6.12 / 6.74** | **硬底线 ≤ 16 ms** / 加分 ≤ 8 ms |
| 超过 16 ms 帧占比 | **0.00%**（0 / 1,785） | **0.00%**（0 / 1,788） | **0.00%**（0 / 1,794） | — |
| 引擎渲染 p50 / p95（ms） | 11.87 / 13.13 | 11.15 / 12.95 | **2.91 / 4.70** | 硬底线 ≤ 14 ms |
| 内存线性趋势（1 分钟后） | `+0.000 MiB/min` | `+0.000 MiB/min` | `+0.000 MiB/min` | `< 1 MiB/min` |

## Phase 3 第三层专项实测摘要（`data/validation/chain.toml`）

### `VISION 2383` LAD 定时与 5400 K 氙灯白适应（`print_film_lad`）

全部 4 款 VISION3 电影负片（`50D / 200T / 250D / 500T`）配 `kodak-vision-2383` 一致通过：

| 指标 | 实测值 | 阈值 / 规范要求 |
|---|---:|---|
| Gross Status A LAD（R / G / B） | `1.0900 / 1.0600 / 1.0300` | 与 H-1-2383 `(1.09, 1.06, 1.03)` 偏差 ≤ `0.005`（实测 `0.0000`） |
| LAD 中灰输出（线性 Rec.2020） | `[0.1099, 0.1099, 0.1098]` | 视觉中性 `ΔE00 ≤ 0.05`（实测 `0.0112`） |
| 清片基输出（线性 Rec.2020） | `[1.0000, 0.9830, 0.8374]` | 标量归一 `max = 1.0` 且暖白高光 `R > B` |
| −2 EV 暗部冷青比（`B / R`） | `1.2028` | 电影暗部青冷特性 `B > R` |

### 16 款彩色负片跨品牌颗粒定标实测（`cross_brand_granularity`，ISO 5-3 净视觉密度 1.0，48 μm 圆孔径，×1000）

| 系列 | 胶片 | 标定来源 | 48 μm 视觉 RMS（×1000） | 同速跨品牌比值 |
|---|---|---|---:|---|
| 柯达静物（高饱和） | `kodak-ektar-100` | PGI（`template_pgi = 34`） | `1.9448` | — |
| 柯达人像 | `kodak-portra-160` | PGI | `2.3787` | `Portra 160 / Pro 160S = 0.7933` |
| 柯达人像 | `kodak-portra-400` | PGI | `3.6345` | `Portra 400 / Pro 400H = 0.9086` |
| 柯达人像 | `kodak-portra-800` | PGI | `5.1302` | — |
| 柯达消费 | `kodak-pro-image-100` | PGI | `4.4831` | — |
| 柯达消费 | `kodak-gold-200` | PGI | `4.5836` | — |
| 柯达消费 | `kodak-ultramax-400` | PGI | `4.7009` | `UltraMax 400 / Superia 400 = 1.1751` |
| 柯达电影 | `kodak-vision3-50d` | 分层 RMS 曲线 | `2.8313` | — |
| 柯达电影 | `kodak-vision3-200t` | 分层 RMS 曲线 | `3.6572` | — |
| 柯达电影 | `kodak-vision3-250d` | 分层 RMS 曲线 | `3.8153` | — |
| 柯达电影 | `kodak-vision3-500t` | 分层 RMS 曲线 | `4.4705` | — |
| 富士专业 | `fujicolor-pro-160s` | 视觉 RMS 3 | `2.9986` | — |
| 富士专业 | `fujicolor-pro-160c` | 视觉 RMS 3 | `3.0000` | — |
| 富士专业 | `fujicolor-pro-400h` | 视觉 RMS 4 | `4.0002` | — |
| 富士消费 | `fujicolor-c200` | 视觉 RMS 4 | `4.0000` | — |
| 富士消费 | `fujicolor-superia-xtra-400` | 视觉 RMS 4 | `4.0003` | — |
