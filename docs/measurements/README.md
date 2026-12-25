# Komo 性能基线与测量记录索引

> 性能门禁口径（D-40，2026-11-26 定）：
> - **PERF-01 / UX-01（预览跟手硬底线）**：400 万像素（`2560×1600`）视口下，预览链路每帧合计 **p95 ≤ 16 ms（60 Hz）**，引擎硬预算 **≤ 14 ms**；高端高刷机型的 **120 Hz（链路 ≤ 8 ms / 引擎 ≤ 7 ms）** 为加分项与观测目标。
> - **PERF-02（内存稳定）**：连续拖动 10 分钟，进程内存无持续上涨。
> - **PERF-03（全分辨率出图）**：4500 万像素（`8192×5464`）全链路分块渲染到读回内存 **≤ 2.0 s**（不含 RAW 解码与文件写盘）。
>
> 基准机：Apple M1 Pro（10 核 CPU / 16 核 GPU，32 GB，macOS）；Windows 与 Linux 真机基准机将在 M6 确立并补充实测记录。

---

## 1. 当前最新性能基线总表（截至 2026-12-01）

### 1.1 桌面端与引擎（Apple M1 Pro，Metal，来源：[2026-12-01-basic-adjustments-macos.md](2026-12-01-basic-adjustments-macos.md)）

> 注：12-01 实测在电池供电 + 较高系统负载下与改动前同条件交替 A/B 完成（绝对值比 11-27 接电源空闲约高 1–2 ms），全部硬底线通过。
>
> 2026-12-05 颗粒撤回 Phase 4A、回到 Phase 3 像素相关核（D-35 补充十三）后，经过颗粒的各项（拖负片、拖色温、拖光晕、100% 视口平移）同条件下 p50 约快 2 ms，本表这几项偏保守；同条件对照见 [2026-12-05-grain-phase3-revert-macos.md](2026-12-05-grain-phase3-revert-macos.md)。
>
> 2026-12-23 颗粒改成按每卷底片算（D-56），拖印放和影调每帧多 0.15–0.4 ms，其余各项不变，见 [2026-12-23-grain-per-stock-macos.md](2026-12-23-grain-per-stock-macos.md)。 2026-12-25 三档上移一级（D-57），默认档拖动不变，45 MP 出图慢约四分之一，见 [2026-12-25-grain-steps-macos.md](2026-12-25-grain-steps-macos.md)。同日改成所有胶片同一套颗粒（D-58），不再建影调表，帧时不变，见 [2026-12-25-grain-uniform-macos.md](2026-12-25-grain-uniform-macos.md)。

| 测量项 | 口径 / 分辨率 | Portra 400 → Supra Endura | Tri-X 400 → MG V RC | 门禁 / 目标 |
|---|---|---:|---:|---|
| 拖印放曝光（引擎，负片缓存命中） | `2560×1600`（p50 / p95） | `2.26 / 4.89 ms` | `1.84 / 4.53 ms` | ≤ 14 ms（120 Hz 加分 ≤ 7 ms 达标） |
| 拖影调/高光（引擎，负片缓存命中） | `2560×1600`（p50 / p95） | `2.18 / 4.74 ms` | `1.81 / 4.46 ms` | ≤ 14 ms（120 Hz 加分 ≤ 7 ms 达标） |
| 拖负片曝光（引擎，交互预算） | `1536×960`（p50 / p95） | `8.90 / 10.13 ms` | `5.83 / 7.30 ms` | ≤ 14 ms |
| 拖色温（引擎，含光晕图重算） | `1536×960`（p50 / p95） | `9.12 / 10.51 ms` | `5.05 / 7.27 ms` | ≤ 14 ms |
| 拖光晕（引擎，光晕低频图命中） | `1536×960`（p50 / p95） | `8.39 / 9.05 ms` | `5.05 / 6.71 ms` | ≤ 14 ms |
| 100% 视口拖动平移（引擎） | D-40 补充一降采样（p50 / p95） | `6.81 / 9.18 ms` | `4.12 / 6.86 ms` | ≤ 14 ms |
| 桌面完整预览链路（`--bench`） | `2560×1600`（p95 最大） | `≤ 9.9 ms` | — | **PERF-01 ≤ 16 ms** |
| 打开照片新增光晕源统计 | 24 MP / 45 MP 原图（中位） | `9–12 ms` / `11–13 ms` | — | 打开时一次 |
| 打开 RAW 时的降噪（D-55，[实测](2026-12-22-raw-denoise-macos.md)） | 24 MP / 47 MP，上传到做完，比不降噪多 | `约 175 ms` / `约 311 ms` | — | 打开时一次 |
| 45 MP 全分辨率分块出图 | `8192×5464`，`tile=1024`（导出默认） | **`350.0 ms`** | **`260.6 ms`** | **PERF-03 ≤ 2000 ms** |

### 1.2 Web 端（Apple M1 Pro，WebGPU + 双 WASM + 多 Worker，来源：[W0](2026-11-28-web-w0-macos.md) / [W1](2026-11-28-web-w1-macos.md) / [RAW 分带](2026-11-29-web-raw-bands-macos.md) / [打开 RAW 体验](2026-12-02-web-raw-open-macos.md) / [OpcodeList3 分带](2026-12-04-web-raw-stage3-bands-macos.md) / [查找表冷建](2026-12-05-web-lut-cold-build-macos.md)）

| 测量项 | 浏览器与环境 | 实测值 | 门禁 / 目标 |
|---|---|---:|---|
| 拖印放曝光（纯 GPU 均摊，含 Blit） | Chrome / Safari / Firefox（`2560×1600`） | `2.70 / 2.57 / 3.50 ms` | ≤ 14 ms |
| 拖负片曝光（纯 GPU 均摊，含 Blit） | Chrome / Safari / Firefox（`1536×960`） | `8.60 / 8.02 / 8.63 ms` | ≤ 14 ms |
| 真实 `rAF` 连续拖动（60 Hz 屏） | Chrome / Safari / Firefox（120 帧） | `60.0–60.5 fps`（0 积压） | 60 Hz 硬底线 |
| 45 MP 分块出图（`tile=1024` 含读回） | Chrome / Firefox / Safari | `323–376 / 335–447 / 582–617 ms` | **≤ 2000 ms** |
| 6 MP RAW 分带解码到纹理就绪（2026-12-02 门槛下调后） | Chrome（5 带 Worker，Nikon D70s NEF） | `325–364 ms`（原单 Worker `658 ms`） | 不出解码提示（< 800 ms） |
| 61 MP RAW 多 Worker 分带解码到纹理就绪 | Chrome（6 带 Worker，Sony A7CR ARW） | 同页再次打开 **`2.21–2.47 s`**，刷新后第一次 **`2.83–3.01 s`**（[含降噪](2026-12-22-raw-denoise-macos.md)；加降噪之前 `2.06–2.43 s`，原单 Worker ~6.0 s） | 同页再次打开 **≤ 2.8 s**，刷新后第一次 **≤ 3.1 s**，都算到降噪做完（D-55，2026-12-22 由 2.5 s 放宽）。Safari/Firefox 待 W5 |
| 12 MP 手机 DNG 分带解码（空 OpcodeList3 / 暗角校正，2026-12-04） | Chrome（6 带 Worker） | `354–808 ms`（原单 Worker `985–2202 ms`） | 多数不出解码提示 |
| 切卷冷建查找表（单线程 WASM，最慢一项：冷负片直选底片直扫） | node（V8）/ Chrome Render Worker | `183 ms` / `191 ms`（含出帧）；进程里第一次建表另加约 `18 ms`（D-54，[实测](2026-12-22-color-chain-macos.md)） | ≤ 250 ms（D-40 切卷预算） |
| 胶片工坊 36 张缩略图冷建出齐（无持久化缓存） | Chrome Render Worker | `1.29 s`（逐张让路主图） | 后台，不占交互预算 |
| 连续切 11 张 45–61 MP RAW（含 5 次中途取消） | Chrome（用完 `terminate()`） | 0 OOM / 0 崩溃，耗时不涨 | 内存稳定 |

---

## 2. 全部历史测量记录按时间索引（共 30 份）

| 日期 | 文件 | 对应阶段 | 核心结论摘要 |
|---|---|---|---|
| 2026-11-21 | [2026-11-21-m1-preview-macos.md](2026-11-21-m1-preview-macos.md)（含 2 张 SVG 图） | M1 预览原型 | GPUI `RenderImage` 通道达标（`2560×1600` 合计 p95 `4.18 ms`，10 分钟内存不涨），不换 Slint |
| 2026-11-23 | [2026-11-23-m3-checkpoint1-macos.md](2026-11-23-m3-checkpoint1-macos.md) | M3 UX-01 检查点一 | 首个完整胶片链路：引擎 p95 `5.42 ms`、合计 p95 `6.08 ms`，119.7 fps，10 分钟内存不涨 |
| 2026-11-24 | [2026-11-24-m4-fullres-macos.md](2026-11-24-m4-fullres-macos.md) | M4 PERF-03 | 45 MP 分块出图（`1536²` 24 块含读回拼接）`461.4 ms`，远优于 2 s |
| 2026-11-24 | [2026-11-24-m4-checkpoint2-macos.md](2026-11-24-m4-checkpoint2-macos.md) | M4 UX-01 检查点二 | 拖印放全 4.1 MP p95 `2.93 ms`；拖负片启用 `1536×960` p95 `5.42 ms` |
| 2026-11-25 | [2026-11-25-batch1-engine-macos.md](2026-11-25-batch1-engine-macos.md) | 审计第 1 批 | 圆形光晕 + 散射核 + 颗粒口径：拖负片 p50 `4.5–5.8 ms`，在预算内 |
| 2026-11-25 | [2026-11-25-batch2-engine-macos.md](2026-11-25-batch2-engine-macos.md) | 审计第 2 批 | 颗粒相关核 + DIR 低分辨率格子 + 120 画幅：Pro 400H 45 MP 出图 `0.59 → 0.32 s` |
| 2026-11-26 | [2026-11-26-batch3-engine-macos.md](2026-11-26-batch3-engine-macos.md) | 审计第 3 批 | 半格/Super 16 + 场景光源 + 去马赛克 + 高光恢复：135 p95 `4.5–5.3 ms`，Super 16 45 MP `0.50–0.80 s` |
| 2026-11-26 | [2026-11-26-stage2-reversal-macos.md](2026-11-26-stage2-reversal-macos.md) | 扩容阶段 2（反转片） | Velvia 50 引擎 p95 `6.20 ms`、预览 p95 `7.15 ms`、45 MP `284.6 ms` |
| 2026-11-26 | [2026-11-26-stage3-bw-macos.md](2026-11-26-stage3-bw-macos.md) | 扩容阶段 3（黑白暗房） | Tri-X 400 引擎拖负片 p95 `7.83 ms`、预览 p95 `5.49 ms`、45 MP `298.8 ms` |
| 2026-11-26 | [2026-11-26-phase1-macos.md](2026-11-26-phase1-macos.md) | 画质升级 Phase 1 | 底片直扫拖印放 p95 `6.63 ms`、45 MP `362.4 ms`；默认光学 45 MP `384.4 ms` |
| 2026-11-26 | [2026-11-26-phase2-macos.md](2026-11-26-phase2-macos.md) | 画质升级 Phase 2 | C-41 色罩 + 非线性 DIR + 富士第 4 层（`.w` 打包仅 `+0.11 ms`），45 MP `326.8–399.0 ms` |
| 2026-11-27 | [2026-11-27-phase3-macos.md](2026-11-27-phase3-macos.md) | 画质升级 Phase 3 | 2383 LAD + 纸面质感：拖 2383 印放 p95 `6.74 ms`，45 MP `314.0–413.3 ms`，内存趋势 `+0.000 MiB/min` |
| 2026-11-27 | [2026-11-27-phase4a-macos.md](2026-11-27-phase4a-macos.md) | 画质升级 Phase 4A | 物理毫米坐标瓦片颗粒（2026-12-05 撤回）：换卷建表 `11.8–33.6 ms`，45 MP `329.2–437.5 ms`（审计后同条件 A/B 记录在 D-35 补充八） |
| 2026-11-27 | [2026-11-27-perf-opt-macos.md](2026-11-27-perf-opt-macos.md) | 100% 视口与颗粒优化 | 3 项优化：读取窗口不随贴边裁切变、100% 拖动降采样（p50 `17.8 → 6.7 ms`）、颗粒半精度预烘焙（45 MP `415 → 304 ms`） |
| 2026-11-28 | [2026-11-28-web-w0-macos.md](2026-11-28-web-w0-macos.md) | Web W0 闸门 | Chrome/Safari/Firefox 三端 `OffscreenCanvas` WebGPU 全绿，60 Hz 零积压，45 MP `323–617 ms` |
| 2026-11-28 | [2026-11-28-web-w1-macos.md](2026-11-28-web-w1-macos.md) | Web W1 双 Worker | 真机跑通 CR2/CR3/NEF（含 45 MP Z9），双 WASM 与共享层抽离后桌面 `--bench` 零退化 |
| 2026-11-29 | [2026-11-29-web-raw-bands-macos.md](2026-11-29-web-raw-bands-macos.md) | Web RAW 多 Worker 分带 | 61 MP ARW 解码到纹理就绪 `6.0 s → 2.06–2.43 s`，全量样张逐位相同 |
| 2026-12-01 | [2026-12-01-basic-adjustments-macos.md](2026-12-01-basic-adjustments-macos.md) | 基础调参阶段 4 | 新增 7 项参数 + 新光晕：全部拖动帧引擎 p95 ≤ `10.5 ms`，预览链路 p95 ≤ `9.9 ms`，45 MP `350 ms`（`tile=1024`），双后端 506/507 测试全绿 |
| 2026-12-04 | [2026-12-04-web-raw-stage3-bands-macos.md](2026-12-04-web-raw-stage3-bands-macos.md) | Web RAW 分带覆盖空 OpcodeList3 与暗角校正 | 手机 / iPhone / 大疆 10 张 DNG 由单 Worker 改分带，解码快 2.3–3.5 倍（iPhone 8 `1551 → 445 ms`）；53 张整图输出逐位不变 |
| 2026-12-02 | [2026-12-02-web-raw-open-macos.md](2026-12-02-web-raw-open-macos.md) | Web 打开 RAW 体验 | 分带门槛 8 MP → 2 MP（6 MP NEF `658 → 325–364 ms`）；内嵌预览 → 真 RAW `180 ms` 淡入；解码提示延迟 `800 ms` |
| 2026-12-05 | [2026-12-05-grain-phase3-revert-macos.md](2026-12-05-grain-phase3-revert-macos.md) | 颗粒撤回 Phase 4A、回到 Phase 3 | 同条件交替对照：Portra 400 拖负片 p50 `6.50 → 4.49 ms`、松手补全 `23.1 → 16.0 ms`、100% 平移 `6.73 → 4.76 ms`，45 MP 在噪声内；工作组共享内存清零的代价测不出（9 轮交替） |
| 2026-12-05 | [2026-12-05-web-lut-cold-build-macos.md](2026-12-05-web-lut-cold-build-macos.md) | Web 查找表冷建重测、删持久化缓存 | 单线程 WASM 冷建底片直扫 `4.1–4.5 s → 179 ms`，最慢一项冷负片直选直扫 `183 ms`，全在 ≤ 250 ms 切卷预算内；删 OPFS 缓存后 Chrome 冷切直扫 `191 ms` 出帧，36 张缩略图 `1.29 s` 出齐（D-42 补充五） |
| 2026-12-13 | [2026-12-13-edit01-composition-macos.md](2026-12-13-edit01-composition-macos.md) | `EDIT-01` 无损裁剪与单张构图 | 默认构图零回归（桌面 `--bench` 合计 p95 `5.99–7.89 ms`，纯引擎 `3.13 ms`）；裁剪模式连拖水平校正 `-45°..+45°` 交互预算优化后 p50/p95 `6.06 / 7.90 ms`；45/48 MP 带裁剪+水平校正+边框分块导出 `179–203 ms`；常驻渲染 WASM Brotli `959.3 KiB` |
| 2026-12-20 | [2026-12-20-grain-refactor-v2-macos.md](2026-12-20-grain-refactor-v2-macos.md) | 成片域双尺度结构颗粒重构（v2 / D-50） | `16×16` 工作组 + 按入口隔离 `var<workgroup>`（零平台分叉、默认清零）令单 pass 颗粒快 24%–49%；Portra 400 / Tri-X 400 全部交互拖动 p50 `4.09–5.41 ms`、p95 `5.58–7.92 ms`；45 MP `tile=1024` `339.0 / 289.8 ms`（`tile=2048` `295.6 / 257.4 ms`） |
| 2026-12-21 | [2026-12-21-grain-n-macos.md](2026-12-21-grain-n-macos.md) | D-50 补充，N 标定 | 中＋中连续交互 p95 ≤ 10.90 ms，45 MP 图块 1024 出图 395.3 ms，默认桌面显示链 p95 5.13 ms |
| 2026-12-22 | [2026-12-22-color-chain-macos.md](2026-12-22-color-chain-macos.md) | 颜色组（D-54） | 每帧、45 MP 出图和内存与 `cad50d9` 同条件对照无差别；第一次建曝光表多约 10 ms（桌面）、18 ms（WASM），每个进程一次 |
| 2026-12-22 | [2026-12-22-raw-denoise-macos.md](2026-12-22-raw-denoise-macos.md) | RAW 降噪（D-55） | 打开 RAW 多约 `175 ms`（24 MP）/ `311 ms`（47 MP），网页 24 MP 多约 `0.12 s`，峰值内存多约 100 MB；拖动、平移、出图不变；网页 61 MP 同页再次打开 `2.21–2.47 s`（闸门 2.8 s），刷新后第一次 `2.83–3.01 s`（闸门 3.1 s） |
| 2026-12-23 | [2026-12-23-grain-per-stock-macos.md](2026-12-23-grain-per-stock-macos.md) | 颗粒按每卷底片算（D-56） | 影调表单线程 `0.06–0.39 ms`；引擎拖印放、高光 p50 多 `0.15–0.4 ms`，桌面完整链路测不出差别（合计 p95 ≤ `6.3 ms`）；Chrome 拖反差 CPU 每帧多 `1–2 ms`，到 GPU 完成 p95 ≤ `12.2 ms`；全部 0 掉帧，平移和 45 MP 出图不变 |
| 2026-12-25 | [2026-12-25-grain-steps-macos.md](2026-12-25-grain-steps-macos.md) | 颗粒三档上移一级（D-57） | 引擎拖印放、高光 p95：弱 `8.0 ms`、强 `11.4 ms`；45 MP 出图（`tile=1024`）弱 `418 ms`、强 `573 ms`；Tri-X 天空 100% 强档 σL\* `4.70` |
| 2026-12-25 | [2026-12-25-grain-uniform-macos.md](2026-12-25-grain-uniform-macos.md) | 所有胶片同一套颗粒（D-58） | 和改动前交替对照没有变慢；机器安静时引擎强档拖印放、高光 p95 约 `11 ms`；桌面完整链路 p95 `5.7–6.2 ms`，0 掉帧 |

---

## 3. 复现基准测试的常用命令

```sh
# 桌面预览链路基准（默认 2560×1600，--target 可选 negative|print|pan|temperature|halation|tone）
cargo run --release -p komo-desktop --features bench -- --bench --target negative --duration 60

# 引擎核心与 45 MP 分块出图基准
KOMO_REQUIRE_GPU=1 cargo test --release -p komo-core --lib chain::tests::perf03_and_checkpoint2_engine_bench -- --ignored --nocapture
```
