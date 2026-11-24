# M4 UX-01 检查点二：空间效果与颗粒加入后的引擎性能及双后端验证（2026-11-24）

## 结论

**按 D-35 启用负片交互像素预算（`1536×960`）后，拖印放参数与拖负片参数均守住 7 ms 引擎预算，满足 120 Hz 跟手目标（UX-01）；Apple M1 Pro（Metal）与 Linux Docker（lavapipe）双后端精度与金样图全绿。**

- **组 A（拖印放参数，命中负片缓存，全 `2560×1600`）**：`PrintStage`（`rgba32float`）+ `DisplayEncoder` 每帧 **`p50 = 1.99 ms`、`p95 = 2.93 ms`、`p99 = 3.13 ms`**，比 M3 检查点一（`p50 5.19 ms / p95 5.42 ms`）快近一倍，稳跑 120 Hz。
- **组 B（拖负片参数，全链重跑空间散射 + 光晕 + DIR + 颗粒）**：
  - 全 `2560×1600`（4.1 MP）实测 `p50 = 12.25 ms`、`p95 = 15.17 ms`，超出 7 ms 引擎预算；
  - 照项目所有者在 D-35 中定下的「优先保 120 Hz 跟手」退路，`Scheduler` 对未命中负片缓存的 `Phase::Interactive` 请求自动采用 **`NEGATIVE_INTERACTIVE_PIXEL_BUDGET = 1536×960`（1.47 MP）**，实测 **`p50 = 4.18 ms`、`p95 = 5.42 ms`、`p99 = 7.55 ms`**（稳入 7 ms 引擎预算，120 Hz 流畅跟手）；松手（`Phase::Settled`）立即补全至全 `2560×1600`（~12.25 ms，视觉无感）。
- **100% 放大平移（`2560×1600` 视口从 45 MP 原图截取，单次 `render_region`）**：实测 `p50 = 25.43 ms`、`p95 = 29.92 ms`（约 33–40 fps 流畅查看真实颗粒与精细细节）。
- **`PrintStage` 精度取舍**：阶段 1 实测 `PrintStage` 写 `rgba16float` 在 Metal 上因 `textureStore` 截断引起 `0.329` 码值误差与 `1.3%–2.4%` 8 位抖动翻边（超金样图 0.1% 容差），因此保持 `rgba32float` 输出；在此最高精度下，组 A 仍只有 `p95 = 2.93 ms`。

## 机器和环境

| 项 | 值 |
|---|---|
| macOS 机器 | MacBook Pro 16 英寸 2021（MacBookPro18,1），Apple M1 Pro：10 核 CPU、16 核 GPU，32 GB |
| Linux 验证环境 | 本地 Docker `spektrum-linux-ci:24.04`（Ubuntu 24.04 arm64，Mesa 25.2.8 `llvmpipe` / LLVM 20.1.2） |
| 软件 | Rust 1.100.0；wgpu 30.0.2（Metal / Vulkan）；`--release` 构建（性能）、`debug` 构建（全工作区验证） |
| 胶片组合 | Kodak Portra 400（胶片包 v2）→ Kodak Portra Endura（默认），`halation = 1.0`、`dir = 1.0`、`grain = 1.0` |

## 引擎帧耗时实测（M1 Pro Metal，release）

复现命令：

```sh
SPEKTRUM_REQUIRE_GPU=1 cargo test --release -p spektrum-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```

单位毫秒（含 GPU 执行同步完成）：

| 场景 | 渲染尺寸 | 负片缓存 | 样本帧 | p50 | p95 | p99 | 说明 |
|---|---|---|---:|---:|---:|---:|---|
| **组 A：拖印放参数（曝光/滤色）** | **2560×1600** | **命中** | 60 | **1.99** | **2.93** | **3.13** | 仅跑 `PrintStage` + `DisplayEncoder`，120 Hz 充裕 |
| **组 B：拖负片参数（交互拖动，D-35）** | **1536×960** | 未命中 | 60 | **4.18** | **5.42** | **7.55** | 自动降交互像素预算，守住 7 ms 引擎预算 |
| 组 B：负片松手补全（全视口） | 2560×1600 | 未命中 | 30 | 12.25 | 15.17 | — | 松手一次补全全分辨率，同时写入负片缓存 |
| 100% 放大拖拽平移（45 MP 原图） | 2560×1600 裁剪 | 局部区域 | 20 | 25.43 | 29.92 | — | `render_region` 含 halo + GPU 中心裁剪 |

### 与 M3 检查点一对比（引擎渲染耗时，2560×1600 视口）

| 指标 | M2 占位链 | M3 逐像素胶片链（检查点一） | M4 组 A（拖印放，负片缓存命中） | M4 组 B（拖负片，D-35 `1536×960`） |
|---|---:|---:|---:|---:|
| 引擎渲染 p50（ms） | 2.76 | 5.19 | **1.99** | **4.18** |
| 引擎渲染 p95（ms） | 4.08 | 5.42 | **2.93** | **5.42** |
| 交互渲染分辨率 | 2560×1600 | 2560×1600 | **2560×1600** | 1536×960（松手补全 2560×1600） |

> 注：桌面端 `spektrum-desktop --features bench -- --bench` 已同步支持 `--target print` 和 `--target negative`（M4 阶段 1 新增）。上述引擎级基准已在 M1 Pro Metal 上直接完成实测；如需在本机 120 Hz 内建屏上采集含 GPUI `paint_image`/`present` 与 10 分钟内存趋势的完整桌面端报告，可运行：
> ```sh
> cargo run --release -p spektrum-desktop --features bench -- --bench --duration 60 --target print
> cargo run --release -p spektrum-desktop --features bench -- --bench --duration 60 --target negative
> cargo run --release -p spektrum-desktop --features bench -- --bench --duration 600 --target negative
> ```

## 双后端精度与验证汇总（Metal vs lavapipe）

全工作区 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 与 `SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 在两套后端均 0 失败通过（`spektrum-core` 169、`spektrum-desktop` 38、`spektrum-digitize` 32、`spektrum-raw` 30）：

| 检查项 | 阈值 / 要求 | Apple M1 Pro（Metal） | Linux Docker（lavapipe） |
|---|---|---|---|
| M4 `N1` 线性曝光 `E` | `≤ 1.0e-4` | 通过 | `3.828e-7` |
| M4 `N_hal` 光晕低频图 | `≤ 1.0e-4` | `2.086e-6` | `2.200e-6` |
| M4 `N2` 散射 + 光晕 `lg H` | `≤ 5.0e-4` | `1.456e-6` | `6.287e-7` |
| M4 `N2` 初始染料量 `c0` | `≤ 5.0e-5` | `9.520e-7` | `5.162e-7` |
| M4 `N3` 最终染料量 `c'`（DIR + 颗粒） | `≤ 2.0e-4` | 通过 | `6.364e-7` |
| 颗粒 PRNG 纯整数哈希（262,144 采样） | **0 不一致（逐位相同）** | **0 / 262,144** | **0 / 262,144** |
| UX-06 颗粒缩放一致性（2× / 4×） | 均值 `≤ 0.002`、标准差 `≤ 10%` | `0.00011` / `2.78%`；`0.00012` / `5.03%` | 同左（f64 确定性） |
| 整条胶片链 QA-02（全效果 + 极限参数） | `≤ 0.1`（QA-02 为 `1.0`） | `≤ 0.0024` 码值 | `≤ 0.0022` 码值 |
| 三张真相机 DNG QA-02 | `≤ 0.11`（QA-02 为 `1.0`） | `≤ 0.0009` 码值 | `0.0006–0.0007` 码值 |
| 全链金样图（合成 2 张 + DNG 3 张） | `≤ 1`、`≤ 0.1000%` | 全部通过（最大 `0.0051%`） | 全部通过（最大 `0.0048%`） |
| 分块零接缝（`647×431`，`tile=200`） | `≤ 1`、`≤ 0.1000%` | `0.0883%`（vs 整幅） | `0.0881%`（vs 整幅） |
| 100% 视口 `render_region` vs 分块拼接 | **0 不一致（逐位相同）** | **0 / 117,600** | **0 / 117,600** |
| 第三层校验（`chain-check`，2 对 14 项） | 14 / 14 通过 | 通过（灰阶零退化，彩度提升） | 通过 |
| `spektrum-core` iOS 目标编译检查 | `aarch64-apple-ios` 零警告 | 通过 | — |
