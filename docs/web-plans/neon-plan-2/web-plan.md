# Spektrum Web 端技术架构与开发计划（方案二）

> 状态：**草案（2026-11-28）**。尚未修改任何引擎或业务代码；待项目所有者拍板定稿后，再同步落盘决定记录（`D-42`）、产品需求（`WEB-*`）、[技术架构](../../architecture.md) 与 [开发路线图](../../roadmap.md)。
>
> 代码基线：当前 `main` 分支（已完成 M5、D-39 胶片库扩容阶段 0–3、D-41 成片质量升级 Phase 1–3 与 Phase 4A 瓦片颗粒、D-40 补充一 100% 视口交互优化；引擎 `EditState format = 8`、`FilmStock format = 4`、`data/films/` 共 34 款胶片/相纸包 + 2 档内置底片直扫）。

---

## 1. 产品定位与已拍板前提

Web 端定位于 **零门槛、零安装、100% 本地计算的完整在线光谱暗房**，既是摄影师体验 Spektrum 光谱胶片模拟的第一入口，也是面向开源桌面端与闭源移动端的强自然流量转化引擎：

- **Web 端（开源，本仓库）**：打开网址即享完整光谱暗房体验——内置高宽容度样张 0 秒开拧、支持拖入自己的 DNG / RAW / TIFF / JPEG / PNG、全量 34 款胶片与相纸、无限制导出、URL 配方一键分享、34 个胶片品牌专属 SEO 落地页。
- **桌面端（开源，本仓库）**：承接重度修图与多图生产力——原生多核极速 RAW 解码（45 MP < 0.6 s）、自动写入照片旁 `.spektrum` 附属文件、完整离线本地目录工作流、Windows/Linux 显示器 ICC 校色支持。
- **移动端（闭源商业，私有仓库 `spektrum-mobile`）**：承接随身拍摄与移动暗房——实时光谱胶片取景器拍摄、Apple ProRAW 与随身修图。

### 项目所有者已拍板的 5 项核心前提

| # | 决策项 | 已拍板结论 | 对架构的直接影响 |
|---|---|---|---|
| 1 | 开源与仓库归属 | **Web 端全部按 GPL-3.0-or-later 开源，并入本仓库** | 与 `spektrum-core`、`spektrum-raw`、`spektrum-desktop` 同仓原子演进；合法复用 `spektrum-raw`（`rawler` LGPL-2.1），且不影响闭源移动端（`deny-core.toml` 边界不变） |
| 2 | 功能与导出策略 | **全量 34 款胶片/相纸 + 无限制导出**（JPEG 8-bit 质量 95 & TIFF 16-bit 无损） | 复用引擎 `ExportEncoder` + `Scheduler::render_tiled`（`1024×1024` 分块）+ 自生成 ICC.1:2022 + 原图 EXIF 透传 |
| 3 | RAW 支持策略 | **完整支持 DNG 与 6 品牌主流拜耳 RAW**（完整产品体验优先） | 采用**独立按需懒加载 + 用完可销毁的 RAW Worker**，兼顾首屏轻快与 1.2 GB 峰值内存的彻底回收 |
| 4 | 前端技术栈 | **React + TypeScript + Tailwind CSS** | 轻量化 DOM + 原生 CSS `backdrop-filter` 复刻桌面悬浮磨砂暗房美学，不走实验性 `gpui-pre-web` |
| 5 | 胶片命名与 SEO | **强 SEO，直接使用原厂商品名**（同桌面端 D-11 / SIM-06） | 构建期由 `data/films/*.toml` 自动静态预渲染 34 个胶片/相纸专属双语 SEO 页，附原厂手册出处与商标免责声明 |

---

## 2. Spike 0 实测审计：最新引擎与 `rawler` 的 `wasm32` / WebGPU 现状

在起草本方案前，已使用仓库锁定工具链 **Rust `1.100.0`** 对当前 `main`（含最新 Phase 4A 瓦片颗粒）与 `rawler 0.8.0` 做了真实 `wasm32-unknown-unknown` 编译链接与 WGSL 规范核查，**无任何未探明底层黑盒**。

### 2.1 `spektrum-core` 编译与运行期核查

1. **编译阻断点仅 1 处**：
   - 执行 `cargo check -p spektrum-core --lib --target wasm32-unknown-unknown` 时，`wgpu 30.0.2` 自动启用 WebGPU 后端；全部 6 个 `E0277` 错误均来自同一行——[`crates/spektrum-core/src/pipeline/mod.rs:159`](../../../crates/spektrum-core/src/pipeline/mod.rs#L159) 的 `pub trait Stage: Send`（WebGPU 后端 `wgpu::Buffer`/`wgpu::Texture` 内部含 `Rc<RefCell<...>>`，在 `wasm32` 下不实现 `Send`）。
   - 除此之外，全 crate（含 Phase 1–4A 全部新模块）**0 错误、0 警告**。
   - **推荐解法**：将 `pub trait Stage: Send` 改为 **`pub trait Stage: wgpu::WasmNotSend`**（`wgpu` 官方标准 trait：在非 WASM 平台等价于 `Send`，桌面/iOS/Android/鸿蒙 API 与线程安全约束零变化；在 `wasm32` 上自动放宽，无需开启 `wgpu` 的 `fragile-send-sync-non-atomic-wasm` 绕过开关，即使未来独立扩展 WASM Threads 也零 UB 隐患）。
2. **单线程 WASM 运行期 `std::thread::scope` 退路（精确共 4 处）**：
   - `std::thread::scope` 在非原子单线程 `wasm32-unknown-unknown` 上会触发 runtime panic，即便 `available_parallelism()` 返回 `1` 也会进入 `scope.spawn`。需在以下 4 处增加 `if threads <= 1`（或 `#[cfg(target_family = "wasm")]`）顺序执行分支，对原生多核性能零影响：
     1. [`crates/spektrum-core/src/film/model.rs:1128-1148`](../../../crates/spektrum-core/src/film/model.rs#L1128-L1148)（3D 印放/扫描表建表）；
     2. [`crates/spektrum-core/src/film/direct_scan.rs:181-197`](../../../crates/spektrum-core/src/film/direct_scan.rs#L181-L197)（Phase 1 底片直扫 33³ 建表）；
     3. [`crates/spektrum-core/src/input_transform/highlights.rs:146-158`](../../../crates/spektrum-core/src/input_transform/highlights.rs#L146-L158)（RAW 高光恢复分行统计）；
     4. [`crates/spektrum-core/src/input_transform/highlights.rs:425-437`](../../../crates/spektrum-core/src/input_transform/highlights.rs#L425-L437)（RAW 高光恢复分带写回）。
3. **无同步阻塞假设**：`spektrum-core` 非测试代码中无任何 `device.poll` 或 `map_async` 调用，天然适配浏览器全异步 WebGPU 回调模型。

### 2.2 全链路 WGSL（含 Phase 4A 瓦片颗粒）与 WebGPU 1.0 Core 兼容性核查

| 核查维度 | 引擎实际使用情况 | WebGPU 1.0 Core 默认标准 | 结论 |
|---|---|---|---|
| 可选 Feature 需求 | `wgpu::Features::empty()` | 零可选扩展 | **100% 兼容** |
| WriteOnly Storage Texture 格式 | `rgba32float`、`rgba16float`（Phase 4A 颗粒烘焙）、`rgba8unorm`、`rgba16uint` | 全部为核心内置支持格式 | **100% 兼容** |
| 单着色器 Storage Buffer 上限 | 最多 5 个（`grain_tile.wgsl`） | 默认上限 `8` | **安全** |
| 单着色器 Storage Texture 上限 | 最多 2 个（`negative.wgsl`） | 默认上限 `4` | **安全** |
| 2D 数组纹理层数 | 最多 18 层（`grain_bake.wgsl` 3 通道 × 6 组） | 默认上限 `256` | **安全** |
| Workgroup 线程数 | 最大 `@workgroup_size(256)` 与 `(16, 16)` = `256` | 默认上限 `256` | **恰好满足** |
| Workgroup 共享内存 | `grain_tile.wgsl` 单入口最大 `wg_crystals` = `300 × 32 B = 9,600 B`（模块全部 4 组变量合计 `15,744 B`） | 默认上限 `16,384 B` | **完全在默认下限内** |
| 半精度舍入跨后端一致性 | `grain_bake.wgsl` 内置纯位运算 `round_to_f16`，无硬件过滤依赖 | 标准 WGSL `f32`/`u32` | **与桌面金样图对齐** |
| 最大 2D 纹理边长 | 45 MP 8192 px；61 MP 9504 px；1 亿像素 11648 px | 默认 `8192`，主流硬件 `16384` | **初始化 `request_device` 时需按 `adapter.limits()` 抬高 `max_texture_dimension_2d`** |

> **关键结论**：连最复杂的 Phase 4A 物理毫米坐标颗粒 + Q14 `i32` SAT + `Rgba16Float` 2D 数组纹理，也 100% 落在 WebGPU 1.0 Core 规范默认能力之内；**坚持 D-04（每个环节只有一份 WGSL 实现），绝不另写 WebGL2/GLSL 副本**。

### 2.3 `rawler 0.8.0`（`spektrum-raw`）的 `wasm32` Release 实测数据

使用隔离探针真实调用 `RawSource::new_from_slice`、`GenericTiffReader`、`get_decoder`、`raw_metadata`、`raw_image`，执行 `cargo +1.100.0 build --release --target wasm32-unknown-unknown`（`opt-level = "s"` + `lto = true` + `strip = true`）：

| 实测指标 | 结果 | 说明 |
|---|---|---|
| 编译与链接状态 | **0 错误直接通过** | 无需改 `rawler` 一行源码（严守 D-20）、**零 `RUSTFLAGS`** |
| 唯一必需配置 | Web 入口激活 `uuid = { features = ["js"] }` | `uuid 1.29.3` 已在工作区 `Cargo.lock`（MIT OR Apache-2.0） |
| 敏感传递依赖实测 | `memmap2 0.9.12`、`rayon 1.12.0`、`jxl-oxide 0.12.6`、`jxl-threadpool`、`chrono 0.4.45`、`backtrace` 全部通过 | `rayon` 在非原子单线程 `wasm32` 下自动安全退化为顺序执行 |
| `.wasm` 原始体积 | **`3.4 MiB`**（`3,574,499` B） | 含全部 535 机型配置与解压器 |
| **Gzip -9 传输体积** | **`980 KiB`**（`1,003,269` B） | 不到 1 MB |
| **Brotli -9 传输体积** | **`811 KiB`**（`830,743` B） | 按需懒加载几乎秒下 |
| WASM Import 表 | 仅 7 个标准 `wasm-bindgen` 符号 | **0 个 `env` / `wasi` / `libc` / `mmap` 外部导入** |

---

## 3. 总体技术架构

### 3.1 系统分层与数据流

```mermaid
flowchart TB
  subgraph Main["主线程：React + TypeScript + Tailwind + 静态预渲染 SSG"]
    UI["悬浮磨砂暗房工作台（复刻 desktop-ui.md）<br/>左胶片栏 · 中暗房舞台 · 右参数工坊 · 底照片条 · 导出对话框"]
    SEO["34 个胶片/相纸双语静态 SEO 页（/films/<id>）+ /download 导流页<br/>构建期由 data/films/*.toml 自动生成"]
    Canvas["HTMLCanvasElement（display-p3 / srgb）"]
  end

  subgraph WRender["Worker 1：Render Worker（常驻 · spektrum-web-render.wasm）"]
    Core["spektrum-core（全链路 WGSL Compute · Scheduler · ModelCache · GpuHistogram）"]
    Photo["spektrum-photo（JPEG/PNG/TIFF 解码 · EXIF · 内嵌预览秒提 · 导出打包）"]
    Blit["全屏 Blit Render Pass（Rgba8Unorm 零拷贝贴到 Surface · 硬件缩放平移）"]
  end

  subgraph WRaw["Worker 2：RAW Worker（按需懒加载 · 用完可 terminate · spektrum-web-raw.wasm）"]
    Raw["spektrum-raw（rawler 535 机型 + LJPEG + OpcodeList + LMMSE 去马赛克）"]
    HL["spektrum_core::input_transform::recover_highlights"]
  end

  subgraph CDN["纯静态托管 CDN（Cloudflare Pages / Vercel / GitHub Pages）"]
    Static["静态 HTML/JS/CSS · 双 WASM · 按需胶片包（Brotli）· 精选内置样张"]
  end

  UI -- "postMessage（EditState / 常规图片 / 导出请求）" --> WRender
  UI -- "打开 DNG/RAW（Photo 先 <50ms 抽内嵌 JPEG 秒显）" --> WRaw
  WRaw -- "RGBA16 Transferable ArrayBuffer（零拷贝移交）+ CameraColor + RawExif" --> WRender
  WRender -- "直方图 1040 B / 缩略图 / 导出流与进度" --> UI
  WRaw -. "空闲后 terminate()，1.2 GB 峰值线性内存 100% 还给 OS" .- WRaw
  Canvas -. "transferControlToOffscreen()" .-> Blit
  Core --> Blit
  Blit -- "WebGPU Surface 零拷贝上屏" --> Canvas
  CDN -. "懒加载 / 按需预取" .-> UI
  CDN -. "按需拉取第 4 版胶片包" .-> WRender
```

### 3.2 核心设计：为什么采用「双独立 WASM + 双 Worker 生命周期隔离」

尽管现代桌面 PC 物理内存充裕（16–32 GB），但 WebAssembly 32 位架构有两条硬约束：**单个 `WebAssembly.Memory` 理论上限 4 GB（部分浏览器实际更低），且线性内存只能 `grow` 不能 `shrink` 归还操作系统**。若将渲染引擎、45–61 MP RAW 解码（峰值 ~1.2 GB）与 16-bit TIFF 导出塞入同一个 WASM 实例，连续切换多张高像素 RAW 后堆碎片极易触顶崩溃。

拆分为两个独立 WASM 模块与两个独立 Worker 后，四个工程难题迎刃而解：

1. **首屏零 RAW 体积负担**：主工作台只加载常驻的 `spektrum-web-render.wasm`（不含 `rawler` 与 535 机型数据，Brotli 预计 `~1.0–1.5 MiB`），用户秒进暗房体验内置样张；首次打开 DNG/RAW 时才按需拉取 `811 KiB` 的 `spektrum-web-raw.wasm`。
2. **1.2 GB 解码峰值内存 100% 彻底回收**：`RAW Worker` 完成去马赛克、OpcodeList 与 `recover_highlights` 后，将 `RGBA16` 像素以 `Transferable ArrayBuffer` **零拷贝转移**给 `Render Worker`；`Render Worker` 沿用桌面端 `32 MiB` 分块策略流式 `queue.write_texture` 推入 GPU 显存后立即丢弃该 `ArrayBuffer`（WASM 堆常驻低水位），`RAW Worker` 在空闲超时（如 15 秒无新 RAW）或下一张超大图前直接 `worker.terminate()`，操作系统立即收回全部 1.2 GB 线性内存。
3. **异常 RAW 故障隔离（兜底 `panic = "abort"`）**：`wasm32-unknown-unknown` 默认 `panic = "abort"`，桌面端 `spektrum-raw` 里的 `catch_unwind` 无法拦截 `rawler` 对畸形文件可能触发的内部 panic。放到独立 `RAW Worker` 后，即使触发崩溃也只终止该 Worker，主线程捕获 `worker.onerror` 给出明确中文/英文错误提示并重建新 Worker，**主渲染器 WebGPU 上下文、已建 3D LUT 缓存与用户当前照片编辑状态毫发无伤**。
4. **内嵌预览先行 + 秒速取消**：拖入 RAW 时先由常驻 `Render Worker` 调 `spektrum-photo::embedded` 在 **< 50 ms** 内抽出文件头内嵌 JPEG 预览图先行呈现（附克制毛玻璃胶囊「正在解码 16-bit RAW…」），消除单线程 WASM 解码 45 MP（预计 ~4–8 秒，24 MP ~2–4 秒）的空白等待；若解码途中用户切另一张图，直接 `terminate()` 立刻中止旧任务。

### 3.3 GPU 上屏、色彩管理、直方图与性能策略

- **零拷贝上屏（无整帧 CPU 读回）**：WebGPU Canvas `Surface` 格式随系统为 `bgra8unorm` 或 `rgba8unorm`（不保证支持 `STORAGE_BINDING`）。`DisplayEncoder` 固定输出 `Rgba8Unorm`（`ChannelOrder::Rgba`），Web 侧用 ~15 行 WGSL 的全屏三角形 Blit Render Pass 直接绘制到 `Surface`；同时通过 `RenderGeometry::source_rect` 承接 100% 放大与平移，**直接继承 `D-40 补充一` 的 100% 视口拖动降分辨率 + 停手满分辨率补全**，连桌面端 GPUI 通道每帧 ~3 ms 的读回/上传开销也一并省去。
- **Display P3 广色域显示（对齐 COL-01）**：用 `window.matchMedia('(color-gamut: p3)').matches` 探测广色域屏幕，并在浏览器支持时将 WebGPU Canvas 配置为 `colorSpace: 'display-p3'`，同步将引擎 `DisplayEncoder` 设为 `DisplaySpace::DisplayP3`；非 P3 屏退回 `srgb` + `DisplaySpace::Srgb`。
- **实时直方图（对齐 UX-05 / D-38）**：直接复用 `spektrum_core::histogram::GpuHistogram`，每帧仅异步 `map_async` 回读 `1,040` 字节，绝不整帧读回。
- **动态预算与显存回收**：
  - 桌面浏览器默认沿用 `INTERACTIVE_PIXEL_BUDGET`（`2560×1600`）与 `NEGATIVE_INTERACTIVE_PIXEL_BUDGET`（`1536×960`）；移动端/低功耗浏览器经 `Scheduler::set_budget` 下调交互预算（如 `1024×640`）；
  - 监听页面 `visibilitychange`（切后台标签页）与 WebGPU `device.lost`，主动调用 `Scheduler::release_caches()`（含 Phase 4A 颗粒 SAT / 预烘焙纹理数组）与 `FilmLibrary::trim_caches()`，并在 `device.lost` 后自动重建设备并恢复当前编辑状态。
- **两级兼容性兜底**：
  1. **支持 WebGPU 但不支持 Worker 内 `OffscreenCanvas` 的边缘环境**：主线程与 Worker 共用同一套 `EngineTransport` 抽象接口，自动无缝回退至主线程运行同一份 `spektrum-web-render.wasm`；
  2. **完全不支持 WebGPU 的浏览器**（约 10–15% 长尾，如老版 Safari / Linux Firefox / 部分内嵌 WebView）：不展示白屏报错，平滑呈现**精选胶片高清原图/成片交互拉杆对比画廊 + 支持 WebGPU 的浏览器说明 + 桌面端/移动端下载引导**。
- **单线程先行的工具链纪律**：W0–W4 全程使用标准单线程 WASM，**不需要 `COOP/COEP` 响应头，不需要 nightly `build-std`**，严格守住 `rust-toolchain.toml`（1.100.0 stable）的稳定性；待 W5 真机实测 45 MP RAW 解码耗时后，若项目所有者希望进一步压进 1–2 秒，再评估作为独立可选增强给 `RAW Worker` 启用 `wasm-bindgen-rayon`（探测 `self.crossOriginIsolated` 动态走多核/单核）。

---

## 4. 仓库布局、三层 Rust 共享与合规边界

### 4.1 Cargo 工作区与前端目录划分

```text
spektrum/
├── crates/
│   ├── spektrum-core/        # 【既有·不动边界】三端共享引擎（纯宽松许可，deny-core.toml 增 wasm32 检查）
│   ├── spektrum-raw/         # 【既有·微扩】开源桌面 + 开源 Web 共用 RAW 解码（新增 decode_bytes 内存入口）
│   ├── spektrum-photo/       # 【新增·抽出】开源桌面 + 开源 Web 共用：JPEG/PNG/TIFF 解码、EXIF、内嵌预览、导出打包
│   ├── spektrum-desktop/     # 【既有】改为调用 spektrum-photo，消除桌面与 Web 的编解码/导出副本
│   ├── spektrum-web-render/  # 【新增】Web 常驻渲染 WASM（spektrum-core + spektrum-photo + WebGPU Blit）
│   ├── spektrum-web-raw/     # 【新增】Web 按需懒加载 RAW WASM（spektrum-raw + recover_highlights + uuid/js）
│   └── spektrum-digitize/    # 【既有】开发期数字化与校验工具（不进发行版）
├── data/films/               # 【既有】34 款第 4 版胶片包（构建期复制到 web 静态目录并生成 manifest.json）
└── web/                      # 【新增】React + TypeScript + Tailwind + Vite + SSG（pnpm 管理，产物 web/dist/）
```

> **为何抽出 `crates/spektrum-photo`**：目前 [`crates/spektrum-desktop/src/photo/`](../../../crates/spektrum-desktop/src/photo/)（JPEG/PNG/TIFF 解码、ICC 提取、EXIF 解析与合并、RAW 内嵌缩略图秒提）和 [`crates/spektrum-desktop/src/export.rs`](../../../crates/spektrum-desktop/src/export.rs)（JPEG 95 / 16-bit 无损 TIFF 打包 + 嵌入 ICC.1:2022 + EXIF 写入）全部是纯 Rust、零 GPUI 依赖，且解码核心本就基于 `Read + Seek`。将其抽为无文件/无 UI 依赖的共享 crate（桌面保留薄文件封装与 `rust_i18n` 错误翻译），让**引擎、RAW 解码、常规编解码与导出打包三层全部保持单一实现**。

### 4.2 许可证、底线与隐私守卫

- **`spektrum-core` 零污染（守住闭源移动端底线 3）**：`spektrum-core` 依赖表保持 `wgpu`、`serde`、`toml` 不变，绝不依赖 `spektrum-photo`、`spektrum-raw` 或 `wasm-bindgen`。[`deny-core.toml`](../../../deny-core.toml) 补充 `"wasm32-unknown-unknown"` 目标检查；CI 增跑 `cargo clippy -p spektrum-core --lib --target wasm32-unknown-unknown -- -D warnings`。
- **`spektrum-raw` 许可范围修订（D-20 / `deny.toml`）**：在 `AGENTS.md` 底线 3、`deny.toml` 与 D-20 中将 `rawler`（LGPL-2.1）的允许范围修订为「仅开源桌面端与开源 Web 端（GPL-3.0-or-later），严禁进入 `spektrum-core` 与闭源移动端」；[`deny.toml`](../../../deny.toml) 补充 `"wasm32-unknown-unknown"` 目标，新增的 `wasm-bindgen` / `js-sys` / `web-sys` / `wasm-bindgen-futures` 均为 `MIT OR Apache-2.0` 宽松许可。
- **胶片数据分发（D-27 / D-38 补充）**：`data/films/` 本身将随本仓库公开，Web 端直接以明文第 4 版 TOML + Brotli 静态资源按需下发（首屏仅拉取默认一对 `kodak-portra-400` + `kodak-supra-endura` 约 `10 KiB`，其余按用户点击或空闲时后台预取，全部 34 款 Brotli 合计仅 `~150–180 KiB`），不引入徒劳的客户端加密，并在「关于」页与每个胶片页明确标注 D-27「保留所有权利」与 SIM-06 商标声明。
- **严格隐私与零后端（PRV-01）**：照片像素、RAW 字节、参数预设（存浏览器 `IndexedDB`）100% 留在本地，永不上传任何服务器；无账号、无广告、无第三方追踪 Cookie；纯静态构建输出至 `web/dist/`，可零运维托管于 Cloudflare Pages / Vercel / GitHub Pages。

---

## 5. 前端暗房 UI、完整功能矩阵与强 SEO 设计

### 5.1 悬浮磨砂暗房工作台（React + Tailwind）

1. **视觉令牌 1:1 映射**：
   - 将 [`crates/spektrum-desktop/src/theme.rs`](../../../crates/spektrum-desktop/src/theme.rs) 与 [`docs/design/desktop-ui.md`](../../design/desktop-ui.md) 中的 `Spektrum Studio Dark`（默认）/ `Light` 双套零饱和度中性灰阶、8 级毛玻璃光学层次（`Shell / Pane / Header / Section / Card / PillTrack / PillActive / Badge`，使用原生 CSS `backdrop-filter: blur()` + 1 px 顶部 `inset` 镜面高光 + 0.5 px 深色亮边）、同心圆角（`16 / 9 / 7 / 5 px`）、等宽数字排版（`tabular-nums`）收口到 `web/src/styles/tokens.css` 与 Tailwind 主题配置；视图组件严禁散落硬编码色值。
   - **照片色彩隔离铁律**：舞台照片正后方衬底严格保持 100% 不透明中性灰（默认 18% 暗房中灰，可循环切换暗房深炭 / 纯黑 / 跟随主题），适应窗口保留 `18 px` 装裱呼吸边距。
2. **完整功能对齐当前桌面端（`EditState format = 8`）**：
   - **顶栏（40 px）**：左区面板折叠按钮 + Spektrum 光谱徽标 + 简洁导航（「胶片库」「下载原生版」）；右区「打开文件…」、撤销/重做、语言/主题设置、「导出…」描边主按钮与「关于」。
   - **左卡：胶片工坊（280 px，`⌘B` / `Ctrl+B`）**：
     - 实时 GPU 缩略图网格（遵循 Phase 4A 规则：缩略图模式自动关闭颗粒以保瞬时出图，展开时懒渲染），分组展示全部 **16 款彩负 + 7 款彩色正片（反转片）+ 3 款黑白负片**；
     - 下方 **相纸区**（文案对齐最新提交 `dc4409f` 统一称「相纸」）：彩负时展示彩色相纸 + 电影正片（`VISION 2383`）+ 内置「底片直扫」（标准/柔顺），支持按胶片品类智能匹配默认相纸；黑白负片时切换为 2 款 Ilford 黑白可变反差相纸；选中反转片时按 D-39 方案 A 灰显标注「正片直扫」并保留底层 `EditState.print` 原值。
   - **中卡：暗房舞台**：
     - 36 px 玻璃页头：文件名、像素尺寸、EXIF 摘要、8 位/假定 sRGB 提示、当前配方（如 `Kodak Portra 400 → Kodak Supra Endura`）、衬底明暗快切、`适应 XX% | 100%` 胶囊切换、**按住「原图」或 `\` 键查看匹配负片曝光原图**；
     - 舞台交互：拖入单图/多图/文件夹、100% 缩放平移（双指/滚轮缩放、拖拽平移）、RAW 解码中先显内嵌预览并叠轻量化进度胶囊。
   - **右卡：参数工坊（296 px，`⌥⌘B` / `Ctrl+Alt+B`）**：
     - 顶部 `64 px` 极简实时 RGB/亮度直方图（`GpuHistogram` 1,040 B 驱动，含溢出微指示点）；
     - 预设区（持久化在浏览器 `IndexedDB`，支持导入/导出 `.spektrum`、剪贴板拷贝/粘贴、持久化「包含负片曝光」勾选开关）；
     - 胶片节：画幅 6 档（`S16 | 半格 | 135 | 645/66 | 67 | 69`）、场景光源 5 档（`匹配 | D55 | D65 | 钨丝 | A`）、黑白镜头滤镜 5 档（`无 | 黄 #8 | 橙 #21 | 红 #25 | 绿 #58`，仅黑白时显示）、负片/正片曝光（入片自动测光设为基准点 + 手动「自动测光」按钮）、光晕 / 边缘与色彩 (DIR) / 颗粒；
     - 相纸/印放节：相纸表面质感 4 档（`无质感 | 光面 | 绒面 | 哑面`，仅实体反射相纸显示）、印放曝光（暗房「亮—暗」渐变）、彩负 CMY 滤色双向渐变滑块或黑白反差号数（`00`–`5` 半号步进）；
     - 全部滑块遵循：拖动发 `Phase::Interactive`、松手发 `Phase::Settled` 并记一步 `History::commit`、双击标签复位至基准点、偏离基准点显示 `4 px` 微圆点。
   - **底卡：照片条（100 px，`⌘⇧B`）**：
     - 内置 4–5 张精选样张 + 用户导入的多张照片或本地目录（支持 `<input webkitdirectory>` / `showDirectoryPicker()`），RAW 优先秒抽内嵌缩略图，支持 `← / →` 切图；按 `Tab` 一键收起左栏与底栏沉浸看图。
   - **窄屏 / 手机浏览器自适应**：视口 `< 960 px` 时自动收起左右浮卡，切换为「沉浸舞台 + 底部可抽拉毛玻璃工具栏（胶片 / 参数）」，既能流畅试用也自然引导下载原生移动端。
3. **无限制导出与 URL 配方分享**：
   - 导出弹窗（`⌘E` / `Ctrl+E`）：对齐桌面端 OUT-01——JPEG 8 位固定质量 95（sRGB / Display P3）、TIFF 16 位无损 Deflate + 水平预测（sRGB / Display P3 / Adobe RGB）；后台分块渲染（`1024×1024`）时舞台页头下方内嵌非阻塞进度条与取消按钮；
   - 落盘优化：Chrome / Edge 优先调用 `showSaveFilePicker()` 经 `FileSystemWritableFileStream` 流式落盘，避免 45 MP 16-bit TIFF（200 MB+）在 JS 侧二次膨胀；Safari / Firefox 自动降级为 `Blob` + `<a download>` 并立即 `revokeObjectURL`；
   - **纯客户端 URL 配方分享**：提供「复制配方链接」，将当前 `EditState`（仅非默认字段紧凑编码）写入 URL Hash（`/#r=...`），零服务端依赖；他人打开链接即可直接套用同款配方查看效果。

### 5.2 强 SEO 静态预渲染（SSG）架构与双语同步

不使用空白客户端 SPA，而是在 Vite 构建后执行轻量 React 静态预渲染脚本（`vite` + `react-dom/server` `renderToStaticMarkup`），产出完整语义化静态 HTML、`<link rel="canonical">`、中英双向 `hreflang`、OpenGraph 卡片、JSON-LD 与 `sitemap.xml`：

| 路由（英文主路径 / `/zh/` 中文路径） | 页面定位 | 核心 SEO 与转化设计 |
|---|---|---|
| `/` 与 `/zh/` | **在线光谱暗房工作台** | 0 秒进入即加载精选样张与默认配方（`Kodak Portra 400 → Kodak Supra Endura`）；`<head>` 与语义化首屏直出品牌标题、支持格式与 34 款胶片摘要；顶栏常驻克制「下载原生版」入口 |
| `/films` 与 `/zh/films` | **光谱胶片与相纸总览目录** | 按彩色负片、彩色正片、黑白负片、相纸/电影正片分组索引全部 34 款，每款直连详情页与暗房试用 |
| `/films/<stock-id>` 与 `/zh/films/<stock-id>`（**共 34×2 = 68 个静态页**） | **单款胶片/相纸专属落地页**（如 `/films/kodak-portra-400`、`/films/fujichrome-velvia-50`、`/films/kodak-tri-x-400`） | 构建期直接读取 `data/films/*.toml` 生成：原厂商品全名、胶片类型与感光度、官方技术手册编号/标题/发布日期、推荐搭配相纸、核心光学/物理特性摘要、SIM-06 商标声明，主按钮「在在线暗房中试用 `<商品名>`」直达工作台锁定该卷 |
| `/download` 与 `/zh/download` | **多端下载与对比页** | 自动识别访客 OS（macOS Apple Silicon / Windows / Linux / iOS / Android / 鸿蒙）高亮对应入口，清晰呈现 Web / 开源桌面端 / 闭源移动端各自优势 |

- **双语词条统一（UX-08）**：编写轻量构建期脚本读取 [`crates/spektrum-desktop/locales/app.yml`](../../../crates/spektrum-desktop/locales/app.yml) 的共享界面词条并合并 `web/locales/web.yml`（Web 专属词条如 SEO 文案、下载引导、浏览器提示），打包期自动校验中英键完整、占位符一致、无英文夹汉字，确保 Web 与桌面术语 100% 统一。

---

## 6. 分阶段开发计划（W0 – W5）

每阶段均要求**独立可构建、不破坏桌面端与移动端既有测试**；每次涉及 Rust 代码的提交均完整执行 `cargo fmt --all`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo test --workspace --all-features`、`aarch64-apple-ios` 与 `wasm32-unknown-unknown` 检查以及双 `cargo deny`。

### W0：方案定稿落盘与引擎 `wasm32` 基础兼容
- **目标**：正式确立架构决定，让 `spektrum-core` 零警告通过 `wasm32-unknown-unknown` 编译并消除全部单线程 WASM panic 点。
- **任务**：
  1. 将定稿写入 [`docs/decisions.md`](../../decisions.md)（`D-42`）、[`docs/architecture.md`](../../architecture.md)、[`docs/roadmap.md`](../../roadmap.md) 与 `AGENTS.md`（底线 3 补充开源 Web 端使用 `spektrum-raw` 的口径）。
  2. 修改 [`crates/spektrum-core/src/pipeline/mod.rs:159`](../../../crates/spektrum-core/src/pipeline/mod.rs#L159) 为 `pub trait Stage: wgpu::WasmNotSend`。
  3. 为 4 处 `std::thread::scope`（`film/model.rs`、`film/direct_scan.rs`、`input_transform/highlights.rs` ×2）补 `threads <= 1` 串行退路。
  4. 在 [`deny-core.toml`](../../../deny-core.toml) 与 [`deny.toml`](../../../deny.toml) 中加入 `wasm32-unknown-unknown` 目标。
- **验收**：
  - `cargo clippy -p spektrum-core --lib --target wasm32-unknown-unknown -- -D warnings` 通过；
  - `cargo test --workspace --all-features` 全绿、既有金样图逐字节零变化、`aarch64-apple-ios` 与双 `cargo deny` 全绿。

### W1：共享编解码抽出与双 WASM 垂直闭环（浏览器真出图原型）
- **目标**：建立 `spektrum-photo`、`spektrum-web-render`、`spektrum-web-raw`，在真实浏览器里打通「打开真 DNG / 6 品牌 RAW / 16-bit TIFF / JPEG → WebGPU 零拷贝出图 → 导出读回」最小垂直链路。
- **任务**：
  1. 抽出 `crates/spektrum-photo`（基于字节流/Reader 的 JPEG/PNG/TIFF 解码、ICC 提取、EXIF、内嵌预览提取、JPEG 95 / TIFF 16-bit 打包与 EXIF/ICC 写入），`spektrum-desktop` 改用该 crate 并保证桌面测试与行为逐位不变。
  2. `crates/spektrum-raw` 新增 `decode_bytes(bytes: &[u8], file_name: &str, max_dimension: u32)` 内存入口（不破坏既有 `decode_file`）。
  3. 新建 `crates/spektrum-web-render`（`spektrum-core` + `spektrum-photo` + `wgpu/webgpu` + 15 行 WGSL 全屏 Blit Render Pass + `GpuHistogram` 异步回读 + Display P3 Surface 配置 + 32 MB 分块上传）。
  4. 新建 `crates/spektrum-web-raw`（`spektrum-raw` + `recover_highlights` + `uuid/js`）。
  5. 搭建 `web/` 骨架（Vite + React + TS + Tailwind）与双 Worker 通信层（`RenderWorker` + 按需懒加载/可 `terminate()` 的 `RawWorker` + 主线程回退 `EngineTransport`），用极简调试壳在真浏览器验证：
     - 真实 DNG（含普通拜耳、手机线性 DNG 与 **JXL 压缩 DNG**）及 Canon/Sony/Nikon RAW 内存解码；
     - 像素输出与桌面金样图比对（满足 QA-02）；
     - 连续打开多张高像素 RAW 验证 `RAW Worker` 销毁后浏览器内存回落。
- **验收**：
  - 浏览器中成功加载真实 DNG/ARW/CR3/16-bit TIFF，WebGPU 零拷贝上屏画面与桌面端一致，无控制台错误；
  - `spektrum-web-raw.wasm` Brotli 体积保持 `~1 MiB` 级，且在仅打开 JPEG 时不触发下载。

### W2：React + Tailwind 悬浮磨砂暗房工作台（完整调色交互）
- **目标**：1:1 复刻桌面端 [desktop-ui.md](../../design/desktop-ui.md) 的精致度与完整 `EditState format = 8` 参数交互。
- **任务**：
  1. 搭建 `tokens.css` 与浅/深双套毛玻璃组件原语（`GlassSurface`、`PaneHeader`、`PillSwitch`、`StudioSlider`、`HistogramCanvas`），配置 `app.yml` + `web.yml` 双语同步构建脚本。
  2. 实现三浮卡 + 底照片条 + 一体顶栏完整桌面浏览器布局，以及 `< 960 px` 窄屏响应式抽屉布局。
  3. 接入全部 34 款胶片/相纸 + 底片直扫：左侧实时 GPU 缩略图选区（关颗粒提速）、智能默认相纸、反转片方案 A 隐藏印放区、黑白滤镜与反差号数、反射相纸 4 档纸面质感、画幅 6 档、场景光源 5 档、入片/手动自动测光。
  4. 接入核心暗房操作：实时 `GpuHistogram` 直方图、按住「原图」或 `\` 键匹配曝光对比、100% 缩放平移（滚轮/触控板手势 + D-40 补充一降分辨率拖动/松手补全）、无限步撤销重做（复用引擎 `edit::History`）、全部快捷键。
- **验收**：
  - 拖动印放与负片参数稳定达到 60 Hz 硬底线（D-40），切换反转片/黑白/彩负状态保留完全与桌面一致；
  - 浅色与深色模式、中英文双语视觉与对比度均通过目检。

### W3：无限制导出、本地工作流与异常处理闭环
- **目标**：交付生产级成品导出、多图/文件夹浏览、跨端配方互通与全链路异常兜底。
- **任务**：
  1. 实现导出对话框（`⌘E`）与分块异步导出管线（JPEG 8-bit 质量 95 sRGB/P3；TIFF 16-bit 无损 sRGB/P3/Adobe RGB），支持页头进度条、块间取消、`showSaveFilePicker()` 流式落盘与 `Blob` 降级。
  2. 实现底照片条多图与本地文件夹导入（拖放 / `webkitdirectory` / `showDirectoryPicker`）、RAW 内嵌缩略图秒提与 `← / →` 切图。
  3. 实现 `IndexedDB` 本地预设管理、`.spektrum` 文件导入导出、系统剪贴板复制/粘贴参数（默认仅套风格、可选含负片曝光）、纯前端 URL Hash 配方分享（`/#r=...`）。
  4. 补全健壮性兜底：`RAW Worker` 崩溃自动捕获恢复、`device.lost` 自动重建、标签页切后台释放缓存、无 WebGPU 浏览器精致对比画廊与下载引导。
- **验收**：
  - Web 导出的 JPEG 95 与 16-bit TIFF 在 macOS 预览 / Photoshop 中正确识别嵌入的 ICC.1:2022 配置与完整 EXIF/GPS，色彩与桌面导出逐项核对一致；
  - Web 导出的 `.spektrum` 文件在桌面端直接无损读取还原同一画面，反之亦然。

### W4：强 SEO 静态预渲染站点、精选样张与原生端导流
- **目标**：让 Web 端成为具备极强自然搜索获客能力与高转化率的官方入口。
- **任务**：
  1. 编写构建期静态预渲染（SSG）脚本，自动读取 `data/films/*.toml` 生成 `/films` 总览页与 34 款胶片/相纸的双语静态页（共 68 页），输出 `sitemap.xml`、`robots.txt`、`hreflang`、OpenGraph 与 JSON-LD。
  2. 集成 4–5 张版权清晰（CC0 / 自拍授权）的精选高宽容度内置样张（人像、街拍、风光、高光/夜景），支持首屏秒开即用。
  3. 完成 `/download` 页面（按 OS 智能高亮桌面端与移动端入口）与「关于」页（GPL-3.0、`rawler` LGPL-2.1、SIM-06 商标声明、D-27 胶片数据声明与 34 款手册出处）。
  4. 补充轻量 PWA Service Worker（仅缓存静态外壳、WASM 与已拉取胶片包，实现二次打开离线秒进）。
- **验收**：
  - 静态产物可直接部署任意静态托管服务（无 Node 运行时依赖）；
  - 禁用 JS 查看 `/films/kodak-portra-400` 等页面源码，标题、描述、手册出处、结构化数据完整可读；Lighthouse SEO 与 Best Practices ≥ 95。

### W5：跨浏览器真机验收、性能实测与 CI 集成
- **目标**：守住 Spektrum 一贯的实测纪律，验证全链路画质、帧率与内存稳定性。
- **任务**：
  1. 在主力桌面浏览器矩阵实测并记录至 `docs/measurements/`：
     - macOS Apple Silicon：Chrome、Safari 26、Firefox；
     - Windows（x64）：Chrome / Edge、Firefox；
     - 移动端浏览器抽检：iOS 26 Safari、Android Chrome。
  2. 关键压力测试：
     - 拖动印放/负片/100% 平移交互帧率（验收 D-40 60 Hz 硬底线）；
     - 连续切换 20 张 24–45 MP 真实 RAW（验证 `RAW Worker` `terminate()` 内存稳定不累积 OOM）；
     - 45 MP 16-bit 无损 TIFF 完整导出耗时与内存峰值；
     - Display P3 广色域实拍对照（对比 macOS 桌面端同图同配方）。
  3. 完善 CI（`.github/workflows/ci.yml` 在 M6 开启远端后生效）：新增 `wasm32-unknown-unknown` 编译检查、双 WASM 构建校验、`web/` TypeScript 类型检查 + `pnpm build` + Playwright 基础冒烟测试。

---

## 7. 关键技术风险与应对预案

| 风险项 | 严重度 | 具体表现 | 应对预案 |
|---|---|---|---|
| **JXL 压缩 DNG 的 `jxl-threadpool` 运行期行为** | 中 | `jxl-oxide` 编译已通过，但仅用于少数 JXL 压缩 DNG（如新款 iPhone ProRAW JXL）；若运行期默认 spawn 线程会触发单线程 WASM panic | W1 实测真实 JXL DNG；若运行期触发线程 panic，由于 `RAW Worker` 隔离不会影响主应用，并视情况配置 `jxl-oxide` 单线程解码或提示用户转普通/线性 DNG |
| **单线程 WASM 下 45–61 MP RAW 去马赛克耗时** | 中 | LMMSE 去马赛克在桌面多核下约 0.6 s，单线程 WASM 预计约 4–8 s（24 MP 约 2–4 s） | W1 起先由 `embedded.rs` `< 50 ms` 秒出内嵌预览消除空白感；W5 实测后如确实需要 1–2 s 极速，再独立评估给 `RAW Worker` 加 `COOP/COEP` + `wasm-bindgen-rayon` 多核渐进增强 |
| **极端高像素 RAW（61–100 MP）在 Safari / 低内存设备 OOM** | 中 | Safari 对单页内存上限较 Chrome 更严，100 MP RAW 解码峰值可能超过 2 GB | 解码前由文件头先读出分辨率，超设备 `max_texture_dimension_2d` 或估算内存过高时提前温和提示，并引导使用桌面端完整处理 |
| **45 MP 16-bit TIFF 导出在非 File System Access 浏览器的内存峰值** | 低-中 | Safari/Firefox 需在内存暂存约 150–250 MB 压缩后 TIFF 再触发 `Blob` 下载 | 采用 `1024×1024` 分块流式编码压低未压缩像素占用，下载触发后立即释放 `ArrayBuffer` 与 `ObjectURL` |
| **WebGPU `device.lost` 或驱动黑名单** | 低 | 浏览器后台回收 GPU 上下文或老旧驱动拒绝创建 Adapter | 监听 `device.lost` 自动重建设备并重传当前图；无 Adapter 时优雅切入无 WebGPU 对比画廊与下载引导 |

---

## 8. 后续按需拍板的轻量待定项（不阻塞 W0–W2 开工）

以下 4 项可在进入 W3–W4 前再由项目所有者定夺：

1. **内置精选样张**：首版放 4–5 张哪些题材的样张、采用 CC0（如 `raw.pixls.us`）还是项目所有者自拍样张（是否直接内置 1 张精选轻量 DNG 供用户零门槛体验真 RAW 宽容度）？
2. **正式部署域名与托管平台**：静态站点计划部署在哪个域名与 CDN（如 Cloudflare Pages / Vercel / GitHub Pages），以便 W4 写入 `canonical` 与 `sitemap.xml`？
3. **流量转化观测（PRV-01 边界）**：是否严格维持完全零访问统计，或允许 CDN 侧纯边缘无 Cookie 的聚合访问量统计（如 Cloudflare Web Analytics，不碰任何照片/交互事件）来评估 SEO 与下载转化？
4. **RAW 解码多核加速**：W1/W5 实测单线程 45 MP RAW 解码耗时后，再决定是否值得为 `RAW Worker` 引入 `COOP/COEP` 与 WASM Threads。
