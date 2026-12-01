> **【历史归档】** 本文是 2026-11-29 实施完成的 Web 端 RAW 多 Worker 分带并行解码设计稿（D-42 补充三），实测见 [2026-11-29-web-raw-bands-macos.md](../../measurements/2026-11-29-web-raw-bands-macos.md)；现行架构请以 [技术架构](../../architecture.md) 与 `crates/spektrum-raw/src/develop.rs` 为准（正文内历史相对链接对应原 `docs/web-plans/` 目录）。

# Web 端 RAW 多 Worker 分带并行解码（设计稿）

> 状态：**已拍板**（2026-11-29，项目所有者按第 10 节默认拍板全部 5 项，记为 D-42 补充三）。按第 9 节 R0–R4 分期实施。
>
> 对应需求：`IN-01`、`WEB-02`、`WEB-04`、`UX-05`、`PERF-01`；相关决定：D-20（补充二）、D-24（补充二）、D-40、**D-42**（“W1/W5 实测 45 MP 单线程去马赛克耗时影响口碑时，可为 `RAW Worker` 单独评估多核渐进增强”）。
>
> 一句话：把同一份去马赛克、裁切量化、高光恢复和转向，按行带分给多个普通 Web Worker 各算一段，结果与现在的单 Worker 逐位相同。不用 WASM 多线程，不需要 COOP/COEP 响应头和 nightly 工具链，任何静态托管都能用。

---

## 1. 背景与目标

### 1.1 实测基线（2026-11-29，Chrome 156 / M1 Pro，4b72d87 之后）

样张 `SonyA7CR_山城`（9504×6336，约 6100 万像素，68 MiB ARW）：

| 环节 | 耗时 | 说明 |
|---|---:|---|
| 内嵌预览上屏 | 0.1–0.3 s | 不变 |
| **RAW Worker 解码 + 高光恢复** | **5.6–6.1 s** | 单线程 WASM（`+simd128`），主图慢的主因 |
| 交给 Render Worker 上传 GPU | 0.06–0.11 s | |
| 自动测光 | 0.18–0.32 s | 在关键路径上，本方案不动 |
| 从打开到最终画面 | 约 6.0 s | 桌面原生 10 线程解码只要 1.0 s |

原生单线程拆开计时（同一张，`RAYON_NUM_THREADS=1`）：

| 段 | 耗时 | 占比 |
|---|---:|---:|
| rawler 解包 | 0.17 s | 4% |
| 线性化 | 0.13–0.17 s | 3% |
| **去马赛克（LMMSE）** | **3.9–4.2 s** | **约 87%** |
| 默认裁切、转向、量化（`output::finish`） | 0.30–0.35 s | 7% |
| 高光恢复 | 0.05 s | 1% |

### 1.2 浏览器里多 Worker 的并行效率（实测）

同一张 1200 万像素 ARW，开 n 个 RAW Worker、每个各解一份（单线程 WASM），看总吞吐相对单个 Worker 的倍数（M1 Pro，8 个性能核 + 2 个能效核）：

| Worker 数 | 每个 Worker 解码 | 墙钟 | 吞吐倍数 |
|---:|---:|---:|---:|
| 1 | 1.19–1.20 s | 1.21 s | 1.0× |
| 2 | 1.22–1.24 s | 1.26 s | 1.9× |
| 4 | 1.36–1.39 s | 1.42 s | 3.4× |
| **6** | 1.44–1.53 s | 1.57 s | **4.6×** |
| 8 | 1.64–1.84 s | 1.89 s | 5.1× |
| 10 | 1.96–2.04 s | 2.19 s | 5.5× |

6 个以上收益递减，主要受内存带宽限制。

### 1.3 目标

- M1 Pro 上的 Chrome 解 61 MP RAW：从 RAW 解码开始到 GPU 纹理就绪，**5.6–6.1 s → ≤ 2.5 s**（估算约 1.8–2.0 s，见第 7 节）。
- 输出与现在的单 Worker 路径**逐位相同**（同一份实现，只是换了调度方式）。
- 不引入 COOP/COEP、SharedArrayBuffer、nightly `build-std`，不改 `rust-toolchain.toml`。
- 桌面端行为和输出逐位不变。

### 1.4 不做

- WASM 多线程（理由见 D-42 与本次评估：build-std 截至 2026 年中仍未稳定）。
- GPU 去马赛克（只缩短打开 RAW 的那一次等待，需求里没有对应预算，另行立项）。
- 第一版不覆盖带 OpcodeList3 的 DNG 和 LinearRaw DNG，这两类照旧走单 Worker（第 6 节）。

---

## 2. 为什么能逐位相同（已验证）

### 2.1 去马赛克：子图 + 16 行余量 + 相位平移

[`demosaic.rs`](../../crates/spektrum-raw/src/demosaic.rs) 里每个输出像素最远看 15 行（绿 2 + 4 + 4，红、蓝再加 2 + 2 + 1），代码已按 `MARGIN = 16` 分带并行，规格第 5 节写明“结果和怎么分带无关”。图外的行按真实图边镜像（`mirror`），CFA 相位由行号和 `trim` 决定。

所以对核心行 `[c0, c1)`：

1. 取输入行 `[c0 − 16, c1 + 16) ∩ [0, H)` 作为子图；
2. 把子图起始行 `top` 加到 `trim[1]` 上，让 CFA 相位和整图一致；
3. 对子图调用**原样的** `demosaic(sub, pattern, [trim[0], trim[1] + top], white)`；
4. 取子图里对应 `[c0, c1)` 的行。

子图内部边界的镜像是错的，但只影响离边界 15 行以内的行，都落在余量里，最后会丢掉。子图碰到真实图边时，镜像和整图完全一样。

**临时测试已验证**（2026-11-29，没有提交）：4 种 CFA 相位 × 4 种 `trim` × 4 种切法（含奇数行切点、相邻切点）共 64 组，余量 16 行全部逐位相同。余量 15 行也相同，14 行就不同，说明依赖范围正好 15 行，和代码注释一致。`demosaic.rs` 一行都不用改。

### 2.2 高光恢复：统计量可合并，且与转向可交换

[`highlights.rs`](../../crates/spektrum-core/src/input_transform/highlights.rs) 分四步：

1. 直方图 → 饱和电平（`u64` 计数）；
2. 二阶矩 + 靠近饱和的像素数（码值乘积用 `u64` 精确累加）；
3. 由统计量得到回归系数（`Plan`）；
4. 逐像素写回，只看上下左右各 2 个像素的 5×5 邻域，邻行用改动前的值。

前两步的统计量是精确整数求和，按任意分段算完再加起来，结果和整图一次算完逐位相同（现有测试 `result_does_not_depend_on_threads` 已覆盖）。第 4 步本来就支持“一段行 + 上下各 2 行原始邻行”（`apply_band`）。

还有一个关键性质：**高光恢复与图像方向（TIFF 1–8 共 8 种）可交换**。邻域是对称的 3×3、5×5 取最大值，统计量是全图求和。**临时测试已验证**：8 种方向 × 线程 1/3，“先恢复再转向”与“先转向再恢复”逐位相同，恢复参数也相同。

可交换的意义：每个 Worker 可以在**传感器方向**的行带上做高光恢复，再各自转向。竖拍图（方向 5–8）的行带转向后变成列带，但不需要跨 Worker 交换数据。

### 2.3 裁切量化与转向

`output::finish` 对每个像素做“默认裁切 → 按方向取源像素 → `round(65535·v)` 量化”，像素之间互不依赖。拆成“裁切量化（传感器方向）”和“转向”两步，数值逐位不变。

### 2.4 WASM 的确定性

所有 Worker 加载同一个 `spektrum-web-raw.wasm`，WASM 的 f32/f64 运算按 IEEE 规定、结果确定（只用 `simd128`，**不能开 relaxed-simd**）。不同 Worker 实例算同一段输入，结果逐位相同。

---

## 3. 方案总览

```mermaid
flowchart LR
  M["主线程 RawDecodePool<br/>（只转发不透明字节）"]
  C["协调 Worker<br/>rawler 解包 + 线性化<br/>切带、发数据"]
  B1["带 Worker 1<br/>去马赛克→裁切量化→统计"]
  B2["带 Worker 2"]
  Bk["带 Worker k"]
  R["Render Worker<br/>按矩形写入 GPU 纹理"]
  M -- "文件字节" --> C
  C -- "每带输入 f32 行（Transfer）" --> M
  M --> B1 & B2 & Bk
  B1 & B2 & Bk -- "统计量（几 KB）" --> M
  M -- "合并 → 恢复参数" --> B1 & B2 & Bk
  B1 & B2 & Bk -- "转向后的 RGBA16 矩形（Transfer）" --> M
  M -- "rawBand × k，最后 rawCommit" --> R
```

### 3.1 单张 RAW 的时序

1. **预热（与读文件、内嵌预览并行）**：`isRawFile` 判定为 RAW 后，主线程立即按第 5.2 节起 K 个带 Worker，并把**编译好的 `WebAssembly.Module`** 发给它们，只做实例化。
2. **准备（协调 Worker）**：rawler 解包 → 线性化（DNG 还有 OpcodeList1/2）→ 得到线性 CFA（f32）和元数据。判断能否走分带（第 6 节），不能就在本 Worker 里照旧整图解码返回。
3. **切带**：按裁切后的行数均分成 K 段核心行 `[k0, k1)`（裁切坐标）。每段需要的输入行是 `[top + k0 − 18, top + k1 + 18) ∩ [0, H)`（16 行去马赛克余量 + 2 行高光邻行）。把这些行拷进独立的 `ArrayBuffer`，经主线程转交给各带 Worker。全部发完后，协调 Worker 立即 `terminate()`，归还它的约 670 MB 线性内存。
4. **带 Worker 第一段**：子图去马赛克（第 2.1 节），取核心行加上下各 2 行，裁切量化成 RGBA16（传感器方向）。只对核心行算直方图，发回主线程。
5. **第一道汇合**：主线程把 K 份直方图交给带 Worker 1（任一实例都行），算出饱和电平与余量。没有余量就通知全体跳过恢复，直接到第 7 步。
6. **第二道汇合**：各带只对核心行算二阶矩 → 合并 → 得到恢复参数 → 广播。各带用自己的上下 2 行原始邻行执行 `apply_band`。
7. **转向与上传**：各带把核心行转向成输出空间里的矩形（不转 90° 时是行带，转 90° 时是列带），连同 `(x, y, w, h)` 发给 Render Worker。Render Worker 用 `write_texture` 按矩形写入预先建好的整张纹理。
8. **提交**：K 块都到齐后发 `rawCommit`，Render Worker 安装照片（`set_photo`），后面接现有的自动测光和 `resetHistory`。带 Worker 全部 `terminate()`。

两道汇合各只传几 KB 到十几 KB，等待时间取决于最慢的一带，分段按行数均分即可。

---

## 4. Rust 接口设计

原则：只拆分、不复制。现有的整图入口 `decode_file` / `decode_bytes` 改为由同一组函数组成，桌面行为和输出逐位不变。

### 4.1 `spektrum-raw`

```rust
/// 去马赛克之前的全部步骤做完的结果（rawler 解包或 DNG 解压、OpcodeList1/2、线性化）。
pub enum Prepared {
    /// 拜耳阵列、没有去马赛克之后的 OpcodeList：可以分带。
    Bayer(PreparedBayer),
    /// LinearRaw、带 OpcodeList3 等：已在本函数内按现有整图路径解完。
    Finished(RawPhoto),
}

pub fn prepare_bytes(bytes: &[u8], file_name: &str, max_dimension: u32) -> Result<Prepared, RawError>;
pub fn prepare_file(path: &Path, max_dimension: u32) -> Result<Prepared, RawError>;

impl PreparedBayer {
    /// 裁切后的输出尺寸、方向、相机色彩、EXIF 等元数据。
    pub fn meta(&self) -> &PreparedMeta;
    /// 把裁切后的行均分成 `bands` 段，返回每段的核心行与输入行。
    pub fn plan_bands(&self, bands: usize) -> Vec<BandSpec>;
    /// 拷出一段的输入（f32 行 + 去马赛克参数），可序列化、可跨 Worker。
    pub fn band_input(&self, spec: &BandSpec) -> BandInput;
    /// 整图路径：等价于只有一带（含高光恢复）。`decode_bytes` / `decode_file` 由它实现。
    pub fn develop_all(self) -> Result<RawPhoto, RawError>;
}

/// 一段：去马赛克 → 裁切量化（传感器方向，核心行加上下各 2 行），保留到恢复和转向。
pub fn develop_band(input: BandInput) -> Result<DevelopedBand, RawError>;

impl DevelopedBand {
    pub fn core_rows(&self) -> &[u8];          // 用于统计
    pub fn apply_highlights(&mut self, plan: &HighlightPlan) -> u64;
    /// 转向成输出空间的矩形：(x, y, w, h, RGBA16 字节)。
    pub fn into_oriented(self) -> OrientedBlock;
}
```

- `BandSpec` 的切点取偶数行、并对齐 64 行（结果本来就与切点无关，对齐只是让内部分块与整图一致，方便排查）。
- 余量常量从 `demosaic.rs` 的 `MARGIN` 导出为 `pub const DEMOSAIC_HALO`，规划器只用这一个常量。
- `output::finish` 拆成 `crop_quantize`（传感器方向）和 `orient`（转向）。整图路径照样组合两者，数值逐位不变。

### 4.2 高光恢复挪进 `spektrum-raw` 的流水线（需要拍板）

现在桌面（[`photo/mod.rs:97`](../../crates/spektrum-desktop/src/photo/mod.rs#L97)）和 Web 的 RAW Worker 都在 `decode_*` 返回**转向后**的像素之后再调 `recover_highlights`。分带路径是在**转向前**做恢复。

两种顺序已证明逐位相同（第 2.2 节），但为了只留一条组合方式，建议：

- `spektrum-raw` 的整图路径与分带路径都改成“裁切量化 → 高光恢复 → 转向”，`RawPhoto` 带上恢复结果（`HighlightRecovery`，日志用）；
- 桌面和 `spektrum-web-raw` 删掉外面那次 `recover_highlights` 调用。

这样两条路径是同一串函数，只是一个整图跑、一个分带跑。桌面输出逐位不变，由第 8 节的测试守住。

### 4.3 `spektrum-core` 高光恢复：公开分阶段接口

把 `recover` 拆成可分段调用的公开接口，`recover` 本身改由这些接口组成（只有一份实现）：

```rust
pub struct HighlightHistogram;          // [u64; 3] × 513，可 merge，可 to_bytes/from_bytes
pub fn highlight_histogram(rows: &[u8], width: usize) -> HighlightHistogram;
pub struct HighlightPrelude;            // 饱和电平、余量 L_c、估计顺序
pub fn highlight_prelude(h: &HighlightHistogram, camera_white: [f64; 3]) -> Option<HighlightPrelude>;
pub struct HighlightMoments;            // [u64; 6] + near，可 merge / 序列化
pub fn highlight_moments(rows: &[u8], width: usize, p: &HighlightPrelude) -> HighlightMoments;
pub fn highlight_plan(p: HighlightPrelude, m: &HighlightMoments) -> Option<HighlightPlan>;
pub fn apply_highlight_rows(core: &mut [u8], above: &[u8], below: &[u8], width: usize, plan: &HighlightPlan) -> u64;
```

- 纯加法式重构，不新增依赖。`spektrum-core` 照例要过 `aarch64-apple-ios` 编译检查与双 `cargo deny`。
- 序列化用固定小端布局，由 Rust 读写，TS 只当不透明字节转发，不在前端写任何统计逻辑。

### 4.4 `spektrum-web-raw`（WASM 导出）

| 导出 | 角色 | 说明 |
|---|---|---|
| `prepare_raw(bytes, name, max_dim) -> PreparedHandle` | 协调 | 返回能否分带、元数据 JSON；不能分带时内部直接整图解完 |
| `PreparedHandle.plan_bands(k) -> JSON`、`band_input(i) -> Uint8Array` | 协调 | 每带输入打包成一块字节（头部参数 + f32 行） |
| `BandWorker::new(input) -> BandWorker`、`.histogram() -> Uint8Array` | 带 | 去马赛克 + 裁切量化 + 核心行直方图 |
| `merge_prelude(parts[], camera_json) -> Uint8Array \| null` | 任一实例 | 第一道汇合 |
| `.moments(prelude) -> Uint8Array` | 带 | |
| `merge_plan(prelude, parts[]) -> Uint8Array \| null` | 任一实例 | 第二道汇合 |
| `.finish(plan \| null) -> { rect, recovered, pixels }` | 带 | 恢复 + 转向，`pixels` 用独立 `ArrayBuffer` 以便 Transfer |

现有 `decode_raw` 保留，作为单 Worker 路径与回退。

### 4.5 `spektrum-web-render`（分块上传）

在 [`web.rs`](../../crates/spektrum-web-render/src/web.rs) 现有 `open_raw_decoded` 旁边加三个接口：

- `begin_raw_photo(meta_json)`：按完整尺寸建 `Rgba16Uint` 纹理，暂不安装；
- `upload_raw_block(x, y, w, h, pixels: &Uint8Array)`：沿用 `upload_js_rgba16_in_chunks` 的 32 MiB 复用缓冲，加上 `origin` 和矩形宽高；
- `commit_raw_photo() -> meta_json`：检查 K 块覆盖完整画面后 `install_photo`。

`open_raw_decoded` 改为 `begin` + 一块 `upload` + `commit` 的组合，单 Worker 路径也走同一套上传代码。

---

## 5. Web 调度、内存与生命周期

### 5.1 主线程 `RawDecodePool`（替换现在的 `RawWorkerManager`）

- 只做三件事：管理 Worker 生命周期、转发不透明字节（全部用 Transfer、零拷贝）、按序号把 K 块交给 Render Worker。
- **模块只编译一次**：首次需要时 `WebAssembly.compileStreaming(fetch(raw.wasm))`，把 `Module` 用 `postMessage` 发给各 Worker 实例化（wasm-bindgen 的 `init` 接受 `Module`）。浏览器不支持在 Worker 间传 `Module` 时，退回各自按 URL 加载（依赖 HTTP 缓存和代码缓存）。
- 切图、取消、出错的语义不变：`terminateNow()` 一次终止协调 Worker 和全部带 Worker，正在等的 Promise 以 `RawCancelledError` 结束。

### 5.2 带数 K

```
K = clamp(hardwareConcurrency − 2, 2, 6)        // 留给主线程和 Render Worker
K = min(K, floor(裁切后行数 / 384))              // 每带至少 384 行，余量开销 ≤ 9%
总像素 < 800 万 → 单 Worker（并行开销不划算，第 0 期实测再定阈值）
```

上限先定 6：实测 6→8 只多 11% 吞吐，内存却多三分之一。Chrome 能读到 `navigator.deviceMemory` 时，≤ 8 GB 的机器 40 MP 以上把 K 压到 4。

### 5.3 内存（61 MP、K = 6 的估算）

| 位置 | 峰值 | 何时归还 |
|---|---:|---|
| 协调 Worker | 约 670 MB（文件 68 + rawler u16 120 + f32 241 + 线性化 241） | 发完各带输入后立即 terminate |
| 每个带 Worker | 约 250–280 MB（输入 f32 约 43 + 去马赛克输出 f32 约 120 + RGBA16 约 80 + 去马赛克工作区约 37） | 交出矩形后 terminate |
| 带 Worker 合计 | 约 1.5–1.7 GB | 同上 |
| 现在的单 Worker | 约 1.2 GB | 解完后 terminate |

总峰值比现在高（分摊在多个 Worker 里，用完全部 terminate 回收），但每个实例都远离 4 GB 上限。如果第 0 期实测内存吃紧，带 Worker 内部再按 256 行一小段跑“子图去马赛克 → 裁切量化”，去马赛克输出只保留一小段，代价是多算约 12% 的余量行。

### 5.4 Render Worker 侧

- 每块经 32 MiB 复用缓冲写纹理，Render Worker 的 WASM 堆不涨（沿用 4b72d87 的做法）。
- 各块按到达顺序写入，`commit` 之前不改当前显示，内嵌预览照常显示到最后。
- 切图时丢掉未提交的纹理。

---

## 6. 回退规则（走现有单 Worker 路径）

| 条件 | 原因 |
|---|---|
| LinearRaw DNG（已去马赛克） | 没有去马赛克，单 Worker 本来就快 |
| DNG 带 OpcodeList3（去马赛克之后的操作，如 WarpRectilinear） | 可能是非局部操作，第一版不分带；多为手机 DNG，像素数较低 |
| 裁切后像素数 < 800 万，或 K < 2 | 并行开销不划算 |
| 任一带 Worker 出错、崩溃或 OOM | 终止全部，自动用单 Worker 重解一次，并记日志 |
| 浏览器不支持 Worker 间传 `WebAssembly.Module` | 照样分带，只是每个 Worker 各自按 URL 加载 |

OpcodeList3 的 DNG 以后要提速，可以让带 Worker 只交回去马赛克结果，由协调 Worker 拼整图后再执行 OpcodeList3。等有实测需求再做。

---

## 7. 预期收益（估算，第 0 期实测确认）

61 MP（A7CR），M1 Pro Chrome：

| 段 | 现在 | 分带（K = 6） |
|---|---:|---:|
| 协调：解包 + 线性化 + 切带拷贝 | 包含在 5.6–6.1 s 内 | 约 0.5–0.6 s |
| 去马赛克 + 裁切量化 + 恢复 + 转向 | 约 5.3 s | 约 5.3 s × 1.034（余量）÷ 4.6 ≈ 1.2 s |
| 两道汇合 + 转交 + 分块上传 | 0.06–0.11 s | 约 0.15–0.2 s |
| **RAW 解码到纹理就绪** | **5.6–6.1 s** | **约 1.8–2.0 s** |
| 打开到最终画面（含自动测光） | 约 6.0 s | 约 2.1–2.4 s |

24 MP 预计从约 2.3 s 降到约 0.8 s，12 MP 及以下维持单 Worker。

后续还能再省约 0.3 s 的可选优化（不在第一版）：协调 Worker 只发 rawler 的 u16 原始数据（数据量减半），线性化挪到各带里做；协调 Worker 边线性化边发带，让带 Worker 提前开工。

---

## 8. 验收与测试

### 8.1 正确性（必须逐位相同）

- `spektrum-raw`：分带路径拼出来的结果与整图路径逐位相同。覆盖：
  - 4 种 CFA 相位、8 种方向；
  - 带 `trim` 的 DNG（TrimBounds）和默认裁切；
  - 带数 1、2、3、7，切点含奇数行；
  - 高光恢复触发与不触发两种情况。
- 用 `fixtures.rs` 的合成 DNG 做常规测试；本地样张（A7CR、竖拍图、有大片高光的图）做 `#[ignore]` 测试。
- `spektrum-core`：高光恢复分阶段接口组合的结果与 `recover` 逐位相同；8 种方向可交换的测试转正（第 2.2 节的临时测试）。
- 桌面：现有全部金样图逐字节不变，桌面 `--bench` 不退化。
- Web：同一张 RAW 分带和单 Worker 两条路径，读回纹理后校验和相同（开发用开关强制走单 Worker 对比）。

### 8.2 性能闸门（第 0 期）

- M1 Pro Chrome，A7CR：RAW 解码到纹理就绪 **≤ 2.5 s**，否则停下带数据回来重新评估。
- Safari 26+、Firefox：不慢于单 Worker，且逐位相同。
- 50 MP 和 24 MP 各测一张；连续切 10 张高像素 RAW 不 OOM，内存能回落。
- 结果记入 `docs/measurements/`。

---

## 9. 分阶段计划

每期独立闭环，检查全过后按 `AGENTS.md` 提交到本地 `main`。

| 期 | 内容 | 产出 |
|---|---|---|
| **R0 闸门** | 最小原型：协调 + K 个带 Worker + 分块上传，跑通 A7CR，量耗时、内存、逐位校验 | 实测记录；达不到 ≤ 2.5 s 就停 |
| **R1 引擎拆分** | `spektrum-raw` 的 `prepare` / `develop_band` / `crop_quantize` / `orient`；高光恢复挪进流水线；`spektrum-core` 分阶段接口；桌面改调用 | 第 8.1 节全部测试；桌面金样图与 bench 不变 |
| **R2 WASM 接口** | `spektrum-web-raw` 各导出；`spektrum-web-render` 分块上传 | wasm32 编译、clippy、双 `cargo deny` |
| **R3 前端调度** | `RawDecodePool`：预热、模块共享、两道汇合、取消、回退、K 规则 | 切图取消、出错回退、内存回落的手工验证 |
| **R4 实测与文档** | 三浏览器实测；D-42 补充、规格、架构、web-plan 更新 | 第 8.2 节闸门全过 |

R0 和 R1 可以同时开工：R1 是纯 Rust 重构，有逐位测试兜底，不依赖 R0 的结论。

---

## 10. 需要项目所有者拍板的事项

1. **是否采用本方案**，作为 D-42 的补充（RAW Worker 多核渐进增强走“多 Worker 分带”，不走 WASM 多线程）。
2. **高光恢复挪进 `spektrum-raw` 的解码流水线**，顺序改为“裁切量化 → 高光恢复 → 转向”，桌面同步改调用（第 4.2 节；已证明输出逐位不变）。
3. **带数上限与内存策略**：默认最多 6 个带 Worker，总峰值比现在高（约 2 GB 对约 1.2 GB，都可回收）；≤ 8 GB 内存的机器 40 MP 以上压到 4 个。
4. **第一版不覆盖** LinearRaw 与带 OpcodeList3 的 DNG（照旧走单 Worker）。
5. **闸门**：M1 Pro Chrome 上 A7CR 从解码开始到纹理就绪 ≤ 2.5 s。

拍板后要同步更新的文档：`docs/decisions.md`（D-42 补充）、`docs/specs/demosaic.md` 第 5 节（分带约定：余量 16 行、相位靠 `trim` 平移）、`docs/specs/input-transform.md` 第 4.6 节（分阶段接口、与方向可交换）以及第 51 行“外壳解码以后先调用 `recover_highlights`”的说法、`docs/architecture.md` 与 `docs/web-plan.md` 的 RAW Worker 部分。

---

## 附：本稿依据的实测与验证（2026-11-29）

- 浏览器实测：内置浏览器 Chrome 156，M1 Pro（10 核），开发服务器；新旧两版对比、多 Worker 并行效率见第 1 节。
- 原生拆分计时：临时计时程序与临时插桩，用完已删除。
- 两项逐位验证：`spektrum-raw` 分带去马赛克 64 组、`spektrum-core` 高光恢复 × 8 种方向，均为临时测试，没有提交。R1 会把它们改写成正式测试。

---

## 11. 实施结果（2026-11-29）

R0–R4 已落地，闸门在 Chrome 上通过，实测见 [`docs/measurements/2026-11-29-web-raw-bands-macos.md`](../measurements/2026-11-29-web-raw-bands-macos.md)：A7CR 61 MP 解码到纹理就绪约 6 s → 2.06–2.43 s（刷新后第一次 2.34–2.63 s），分带与单 Worker 逐位相同。Safari、Firefox 留到 W5。

和上面设计的出入：

- **两道汇合不指定“带 Worker 1”**：主线程把全部 K 份直方图（二阶矩同理）原样广播给每个带 Worker，各带自己合并、自己算恢复前奏和参数（同一份输入、同一份代码，结果一样），省掉一次往返。接口相应是 `DevelopedBand::prelude(&[bytes])` / `plan(&prelude, &[bytes])`，WASM 侧 `RawBand.moments(histograms)` / `RawBand.finish(moments | undefined)`；`merge_prelude` / `merge_plan` 两个导出不再需要。
- **`spektrum-core` 的分段接口**比第 4.3 节少两个序列化：恢复前奏和参数在各带本地算，不跨 Worker，只有 `HighlightHistogram`、`HighlightMoments` 有 `to_bytes` / `from_bytes`。另加 `recover_highlights_with_white`（已经求过相机白的调用方用）。规格见输入转换规格 4.6.7。
- **`PreparedBayer::band_input(core)` 直接返回字节**（19 个小端 `u64` 的头 + f32 行，带版本标记），`develop_band(&[u8])` 读它并检查范围；`plan_bands` 返回核心行范围。`develop_in_bands(&cores)` 是分带协议在一个进程里的组合，测试拿它和 `develop_all` 比。
- **单 Worker 路径就是协调 Worker 本身**：像素少（< 800 万）或不能分带时，协调 Worker 直接 `develop` 整图解完，不另起 Worker；带 Worker 出错时才另起单 Worker，用 `File` 重新读的字节重解。
- **Render Worker**：`commit_raw_photo(recovered_pixels)` 只收各带改动像素数之和（界面提示用）；`open_raw_decoded` 改由 `begin` + 一整块 `upload` + `commit` 组成。
- **预热**：认出 RAW 时编译模块并起 K 个带 Worker；`decode` 开始时若还没起够，会和协调 Worker 的解包并行补齐。解完全部 `terminate()`，下一张重新预热（模块已编译，实例化几毫秒）。
- **800 万像素阈值**：R0 实测 12 MP 分带 0.43 s 对单 Worker 0.95 s，仍然划算，阈值不调。
- **已知余量**：大片高光集中在少数几带时，最慢那带的恢复会拖长最后一段（A1、A7R IV 约 0.6–1.0 s，A7CR 0.2 s）；CR3 的 CRX 解压在协调 Worker 里单线程跑（R5 约 1.46 s）。都不在闸门范围内，需要时再按恢复量切带或把解压挪进各带。
