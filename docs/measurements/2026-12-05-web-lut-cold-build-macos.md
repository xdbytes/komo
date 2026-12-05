# Web 端查找表冷建重测与删除持久化缓存（2026-12-05）

D-42 补充五：W0 实测单线程 WASM 冷建底片直扫去串色表要 4.13–4.52 s，这是 `4b72d87` 加 SPKLUT01 二进制缓存（引擎 `film/cache_io.rs`）和 Web 端 OPFS / IndexedDB 持久化（`web/src/engine/lutCache.ts`）的理由。同一次提交里的建表加速已经把冷建降了下来，此后没有重测。本记录重测冷建耗时，并在删掉缓存之后用 Chrome 实际走一遍。

**结论：各项切卷冷建都在切卷预算 ≤ 250 ms 内（D-40），最慢的冷负片直接选底片直扫 183 ms，余量 27%。** 缓存只剩回访时胶片工坊 36 张缩略图后台补全省约 1.2 s，项目所有者定删。删后 Chrome 实测：冷负片切到底片直扫约 191 ms 出帧，36 张缩略图从开始到出齐 1.29 s，查找表都在内存时 36 张 174–191 ms；33³ 去串色表保留（3×3 矩阵最大误差 3.4 个 10 位码值，见测量报告第一节）。

完整测量报告（含线性去串色的误差分析、复现脚本与原始数据）在 `bench-out/2026-12-05-直扫去串色表测量/README.md`（不进仓库）。

## 机器和测法

| 项 | 值 |
|---|---|
| 机器 | MacBook Pro 16 英寸 2021（Apple M1 Pro，10 核 CPU，32 GB），与 W0 同一台；macOS 27.2.1（`26B131`），接电源 |
| 工具链 | Rust 1.100.0，`wasm-bindgen 0.2.130`，`wasm-opt 133` |
| WASM 构建 | 与 `web/scripts/build-wasm.mjs` 相同：`--profile wasm-release`（LTO、单 codegen unit），`+simd128`，`wasm-opt -O3` |
| 冷建计时 | **node v26.14.0（V8）单线程 WASM**，`wasm-bindgen --target nodejs`，`performance.now()`；照 W0 的 `run_lut_build_benchmark`：新建空 `FilmLibrary`（装全部 34 个胶片包，W0 是 7 个），按同样顺序逐项调 `library.model()`。每轮新起进程，5 轮取中位数（最小–最大） |
| 原生参照 | `cargo build --release`，单线程把建表线程数固定为 1，多线程用默认的 `available_parallelism` = 10 |
| 浏览器实测 | 删缓存之后的工作区，`pnpm dev`，Chrome 156（应用内置浏览器），Render Worker + `OffscreenCanvas` WebGPU；照片是仓库里的 `testdata/dng/canon-5d3.png`（1.2 MP）。在页面里截取 Worker 收发的消息，从提交编辑状态到收到下一帧 `frame` 计时（含一次 rAF 等待和渲染） |

node 和 Chrome 用同一个 V8 WASM 编译器，W0 里 Safari 约为 Chrome 的 0.9 倍、Firefox 约 1.05 倍，所以 node 的数可当 Chrome 的近似，Safari / Firefox 按 ±10% 估。

## 1. 冷建耗时（ms，单线程 WASM 为 node 实测）

| 操作 | W0（Chrome / Safari / Firefox） | **现在 WASM 单线程** | 原生单线程 | 原生多线程 |
|---|---|---:|---:|---:|
| 解析胶片包 | 4.1–6（7 份） | 24.0（23.3–38.3）（34 份） | 10.3 | 10.4 |
| 首对冷建 `portra-400` → `supra-endura` | 703–820 | **131.9**（131.8–134.4） | 38.2 | 16.9 |
| 换负片 `vision3-250d`（复用相纸） | 369–430 | **18.6**（18.6–18.8） | 9.2 | 6.9 |
| 换相纸 `endura-premier`（复用负片） | 336–379 | **50.9**（50.5–51.5） | 31.8 | 10.3 |
| 换底片直扫 `direct-scan-standard`（负片表已建，只建 33³ 去串色表） | **4,130–4,518** | **179.2**（177.7–186.1） | 76.0 | 12.8 |
| 再换 `direct-scan-soft`（共用去串色表） | — | 0.02 | 0.01 | 0.01 |
| 换反转片 `velvia-50` | 374–450 | **48.0**（47.8–49.3） | 29.7 | 10.4 |
| 换黑白 `tri-x-400` → `multigrade-v-rc` | 3–5 | 7.6（7.2–7.7） | 2.7 | 2.7 |
| 冷负片直接选底片直扫（`gold-200`，负片表和去串色表都要建） | — | **183.4**（182.9–184.6） | 82.2 | 17.8 |
| 换负片 `ektar-100` | — | 18.6 | 9.3 | 7.1 |

- 同进程第 2–4 轮（V8 已分层编译、一次性初始化已做）：首对冷建降到 64 ms，其余基本不变，底片直扫 171–172 ms。首对冷建的 132 ms 里约 68 ms 是一次性初始化。
- **胶片工坊 36 张缩略图全部冷建**（默认编辑状态，`StockGallery::build_states`）：WASM 单线程 1,188–1,219 ms（其中底片直扫 2 张共用一张去串色表，177–183 ms），原生单线程 627–674 ms，原生多线程 269–298 ms。单张最慢的是第一张 154 ms（含一次性初始化），其余 18–68 ms。
- 原先的缓存命中路径：58 条 SPKLUT01 导入新库 28–34 ms（不含读盘），缓存体积合计 **53.8 MB**（其中去串色表 0.43 MB）。OPFS 读盘时间没测。

## 2. 删缓存之后 Chrome 实测（Render Worker）

| 场景 | 实测 | 说明 |
|---|---:|---|
| 打开照片到第一帧（含首对冷建 Portra 400 → Supra Endura 与自动测光） | 229 ms | 从文件交给 Worker 起算 |
| 胶片工坊 36 张缩略图冷建出齐 | **1.29 s**（第一张 19 ms 后） | 36 张全部出齐，逐张出图、每张之后给主图让路 |
| 查找表都在内存时 36 张缩略图出齐 | 174 / 180 / 191 ms（3 轮） | 原先按 8 张合批；改为逐张提交后约 5 ms 一张 |
| 切到底片直扫（Portra 400，去串色表已由缩略图建好） | 22 ms | 提交到出帧 |
| 切到底片直扫后 16 张负片缩略图补全 | 约 2.7 s 后台 | 每款负片各建一张去串色表，约 175 ms 一张，与 node 的 179 ms 一致 |
| `trim_caches` 后冷负片直接选底片直扫（Gold 200） | **191 ms** | 含 rAF 等待与渲染；对应上表 183 ms 一项 |
| `trim_caches` 后冷切反转片（Velvia 50） | 56 ms | 对应上表 48 ms 一项 |

- 控制台无报错（只有 wasm-bindgen 初始化参数写法的弃用提示，改动前就有）。
- 渲染 WASM（`spektrum-web-render`）Brotli `919,143 B`（897.6 KiB），比架构文档记的约 916 KiB 小约 18 KiB。

## 3. 代码变化

删去引擎 `film/cache_io.rs`（SPKLUT01 编解码、缓存键、`cache_keys_for_state` / `missing_cache_keys` / `export_cache_entry` / `import_cache_entry` / `is_state_cached`、`MODEL_CACHE_FORMAT_VERSION`）、`ModelCache` 只给它用的 `has_*` / `get_cached_*` / `insert_*`、模型的 `from_cached*` 组装入口、`spektrum-web-render` 的缓存桥接与缩略图计划里的 `cached` / `missingKeys` 字段、`web/src/engine/lutCache.ts`，以及 Render Worker 与主线程回退里的主图预热、缩略图 OPFS 分支和落盘。`ModelCache::trim_caches` 与 33³ 去串色表不变，金样图不变。

## 4. 风险

183 ms 是 M1 Pro 上的数，余量 27%。单线程比 M1 Pro 慢 1.4 倍以上的桌面 CPU，冷负片直接选底片直扫会超过 250 ms。到时先评估把去串色表从 33³ 缩到 17³（离散误差 0.038 码值，仍在规格第 23.4 节 0.05 以内，原生单线程建表 73 → 20 ms，要重刷金样图），不恢复持久化缓存（D-42 补充五）。
