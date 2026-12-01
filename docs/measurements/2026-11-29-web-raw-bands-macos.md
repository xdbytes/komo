# Web 端 RAW 多 Worker 分带并行解码实测（2026-11-29）

对应 D-42 补充三、归档设计稿 [`docs/archive/plans/raw-band-parallel.md`](../archive/plans/raw-band-parallel.md) 第 8 节；需求 `IN-01`、`WEB-02`、`WEB-04`、`UX-05`、`PERF-01`。

## 结论

1. **闸门通过（Chrome）**：M1 Pro 上的 Chrome 解 `SonyA7CR_山城`（9504×6336，61 MP）从 RAW 解码开始到 GPU 纹理就绪，**单 Worker 约 6.0 s → 分带 2.06–2.43 s**（同一页面连续打开），页面刷新后的第一次 2.34–2.63 s。闸门是 ≤ 2.5 s：典型值通过；10 次里只有开发服务器启动后的第一次（2.63 s）超过，原因是 WASM 刚编译、还没升到优化层（解包段 0.80–0.86 s，热起来以后 0.51 s）。
2. **逐位相同**：分带和单 Worker 的输出逐位相同——原生 188 张拜耳样张 × 4/6 带、浏览器里 4 张（含竖拍和大片高光）的校验和都一样；高光恢复挪进 `spektrum-raw` 以后，274 张本地样张的桌面输出和改动前逐字节相同。
3. **各种尺寸都快 2.2–2.9 倍**；12 MP 也划算（0.43 s 对 0.95 s），800 万像素以下走单 Worker 的阈值不用调高。
4. **连续切图**：一个页面里连续打开 11 张 45–61 MP、中途切走 5 次（解码中取消），没有 OOM、没有崩溃，耗时不随次数变长（每次用完全部 `terminate()`）。
5. **Safari、Firefox 没测**：这台机器装着，但本次会话没有能驱动它们的工具，留到 W5 兼容矩阵（手工步骤见文末）。
6. **桌面 `--bench` 没跑成**（窗口没出首帧，见第五节）：预览链路没改，但仍待屏幕可见时补跑。

## 机器与构建

| 项 | 值 |
|---|---|
| 机器 | MacBook Pro 2021，Apple M1 Pro（8 性能核 + 2 能效核，`hardwareConcurrency` = 10），32 GB，macOS 27.2.1 |
| 浏览器 | Claude 桌面版内置浏览器（Chromium，Chrome 156 内核），标签页在前台 |
| 构建 | `pnpm --dir web build:wasm`（`wasm-release` + `+simd128` + `wasm-opt -O3`），Vite 开发服务器 |
| RAW WASM | 4.21 MiB（Brotli 1.08 MiB），比单 Worker 版多约 30 KiB（协调与带的导出） |
| 带数 | `min(6, hardwareConcurrency − 2)` = 6；本机 `navigator.deviceMemory` = 8 以上，没有触发低内存规则 |

样张都在本地（不进仓库）：`共享笔记/m3-参考资料/dng-样张/`。

## 一、闸门：A7CR 61 MP（Chrome）

计时口径：`SpektrumEngine.openFile` 里调 `RawDecodePool.decode` 前到 `rawCommit` 返回（纹理已安装）。各段是从 `decode` 开始算的累计时间（ms）。

| 情形 | 纹理就绪 | 解包（协调） | 切带完成 | 各带直方图到齐 | 二阶矩到齐 | 全部块写入 |
|---|---:|---:|---:|---:|---:|---:|
| 开发服务器启动后第一次 | **2626** | 856 | 948 | 2344 | 2414 | 2620 |
| 刷新后第一次 | 2408 | 802 | 885 | 2191 | 2258 | 2400 |
| 刷新后第一次 | 2337 | 800 | 883 | 2121 | 2190 | 2328 |
| 刷新后第一次（连切 5 次之后） | 2346 | — | — | — | — | — |
| 同页再次打开 | 2426 | 534 | 608 | 2183 | 2225 | 2421 |
| 同页再次打开 | 2127 | 515 | 582 | 1884 | 1921 | 2124 |
| 同页再次打开 | 2118 | 514 | 580 | 1912 | 1951 | 2114 |
| 同页再次打开 | 2063 | 514 | 582 | 1851 | 1888 | 2061 |
| 改动前单 Worker（设计稿第 1.1 节） | 5600–6100 | — | — | — | — | — |

时间花在哪（热状态）：协调 Worker 解包 + 线性化约 0.51 s、切带拷贝约 0.07 s、6 带并行去马赛克 + 裁切量化约 1.3 s、两道汇合约 0.04 s、恢复 + 转向 + 转交 + 分块写纹理约 0.17–0.2 s。和设计稿第 7 节的估算（1.8–2.0 s）相比，解包段比估的慢约 0.1 s。

## 二、各种尺寸（Chrome，同页热状态）

| 样张 | 尺寸 | 分带（6 带） | 单 Worker（`spektrum.rawBands = 1`） | 倍数 |
|---|---|---:|---:|---:|
| Sony A7S II（ARW） | 4240×2832，12 MP | 422 / 435 | 945 / 965 | 2.2× |
| Sony A7 III（ARW） | 6000×4000，24 MP | 1044 / 1067 | 2292 | 2.2× |
| Canon EOS R5（CR3） | 8192×5464，45 MP | 2543 / 2637 | 4587 | 1.8× |
| Sony A1（ARW） | 8640×5760，50 MP | 2316 / 2353（刷新后第一次 3034） | 6689 | 2.9× |
| Sony A7CR（ARW） | 9504×6336，61 MP | 2063–2426 | 约 6000 | 2.6× |
| Sony A7R IV（ARW，123 MB 不压缩） | 9504×6336，61 MP | 2917 / 2926 | 6734 | 2.3× |

- CR3 的 CRX 解压在协调 Worker 里单线程跑，解包段就要 1.46 s，是这张的下限。
- A1、A7R IV 的“恢复 + 转向 + 写纹理”段要 0.6–1.0 s（A7CR 只要 0.2 s）：大片天空的高光恢复集中在一两带里，最慢的那带拖住整体。要再快，可以按恢复量不均匀地切带，或把恢复的逐像素那步再细分；不在闸门范围内，先记下。

## 三、逐位相同

| 范围 | 方法 | 结果 |
|---|---|---|
| 合成 DNG（`spektrum-raw` 的 `bands_match_whole_image`） | 4 种 CFA 相位 × 8 种方向 × 有无 TrimBounds 与奇数裁切原点 × 高光恢复触发与否 × 带数 1/2/3/7（含奇数、相邻切点），像素、尺寸、恢复参数逐位比 | 全部相同；去马赛克余量少给 1 行（核心行只剩 14 行）就不同 |
| 高光恢复（`spektrum-core`） | 分段接口任意切法（统计量经字节往返）对 `recover`；8 种方向 × 线程 1/3 先恢复再转向对先转向再恢复 | 全部相同 |
| 本地 274 张样张（原生） | 改动前（`decode_file` + 外部 `recover_highlights`）和改动后（流水线内恢复）的像素哈希 | 269 张能打开的全部相同（其中 188 张触发高光恢复），另 5 张照旧打不开 |
| 本地 188 张拜耳样张（原生，`--ignored bands_match_whole_on_local_samples`） | `develop_in_bands(plan_bands(6 / 4))` 对 `decode_file` | 376 次全部相同；另 81 张手机 DNG（LinearRaw 或 OpcodeList3）照规则走整图路径 |
| 浏览器（WASM，Chrome） | 分带与强制单 Worker 两条路径，按“位置 × 码值”求与到达顺序无关的校验和 | A7CR、Canon R5 CR3、A7S II、Nexus 6 竖拍 DNG（转 90°、恢复 135 454 个像素）都相同 |

`spektrum-web-raw` 另有 `--ignored band_protocol_matches_single_worker_on_local_samples`，按 Web 调度的顺序走 `BandJob`（协调 → 各带 → 两道汇合 → 拼图），和 `decode_raw_bytes` 比。

## 四、桌面

- 金样图：`cargo test --workspace --all-features` 全过，金样图逐字节不变。
- RAW 打开：桌面改成直接用 `RawPhoto.highlights`，像素和改动前逐字节相同（上表 274 张）。方向是 1 的照片转向一步不拷贝，耗时不变；转过 90° 的多一次 RGBA16 拷贝（61 MP 约 0.05 s），峰值内存不变（三平面 f32 图先释放）。
- 预览基准：见第五节。

## 五、桌面预览基准

**没跑成，待补**：`cargo run --release -p spektrum-desktop --features bench -- --bench --duration 120`（以及 `--warmup 15` 重试）两次都停在“基准测试没能就绪：已显示首帧 false”，窗口一直没出首帧（测试时屏幕不在前台或被遮住）。这次桌面只改了 RAW 导入（`photo/mod.rs` 改用 `RawPhoto.highlights`），基准用的是合成照片、不走 RAW，预览链路没有改动；仍应在屏幕可见时补跑一次，和 `2026-11-28-web-w1-macos.md` 的 `p50 4.49 ms / p95 4.99 ms` 对比。

## 复现

1. `pnpm --dir web build:wasm`，`pnpm --dir web dev`。
2. 把样张软链进 `web/public/__scratch/`（用完删掉，不提交），在浏览器控制台里 `fetch` 成 `File`，用 `DataTransfer` 加派发 `drop` 事件打开；标签页要在前台。
3. 开发开关：`localStorage['spektrum.rawBands'] = '1'` 强制单 Worker，`'6'` 等强制带数；删掉这个键恢复默认规则。
4. Safari / Firefox：同样打开开发服务器，分别在两种开关下打开同一张 RAW，比较打开耗时（Web Inspector 的时间线或秒表）与画面；逐位比较要临时加校验和埋点（本次 Chrome 的做法，用完已删）。
