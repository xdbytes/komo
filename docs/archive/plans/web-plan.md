> **【历史归档】** 本文是 2026-11-28 定稿的 Web 端开发计划，其中 W0–W4、RAW 多 Worker 分带、D-43 基础调参同步与工业机械仪器风 UI 均已落地，剩余 W5 待办已收口至 [路线图](../../roadmap.md)；现行架构与决定请以 [技术架构](../../architecture.md)、[决定记录 D-42/D-44](../../decisions.md) 为准（正文内历史相对链接对应原 `docs/` 目录）。

# Spektrum Web 端技术架构与开发计划（定稿）

> 状态：**已拍板定稿（2026-11-28，决定记录 D-42）**。由 [docs/web-plans/opus-plan-1](web-plans/opus-plan-1/web-plan.md) 与 [docs/web-plans/neon-plan-2](web-plans/neon-plan-2/web-plan.md) 并排对照评审并融合两者长处，经项目所有者逐项拍板（1A / 2A / 3A / 4A / 5A / 6A）定稿。
>
> 对应需求：`WEB-01`–`WEB-06`、`PRV-01`、`UX-01`–`UX-08`、`IN-01`–`IN-03`、`SIM-01`–`SIM-06`、`COL-01`、`OUT-01`、`PERF-01`–`PERF-03`、`QA-01`–`QA-04`；相关决定：D-04、D-09、D-11、D-20、D-27、D-36、D-37、D-38、D-40、D-41、**D-42**。
>
> 代码基线：2026-11-28 `main`（已完成 M5、D-39 胶片库扩容阶段 0–3、D-41 Phase 1–3 与 Phase 4A 瓦片颗粒、D-40 补充一 100% 视口拖动降分辨率优化；引擎 `EditState format = 8`（2026-11-30 起按 D-43 定为第 9 版，见第 5.1 节与第 6 节末“基础调参同步”）、`FilmStock format = 4`、`data/films/` 共 34 款胶片/相纸包 + 2 档内置底片直扫；界面文案已统一「相纸」）。
>
> **致后续执行会话的工作 Agent**：开工前先读完 [AGENTS.md](../AGENTS.md)、[decisions.md](decisions.md)（特别是 D-42）与本文件。每个阶段（W0–W5）独立闭环，检查全过后按 `AGENTS.md` 自动提交到本地 `main`；未经项目所有者同意不推送、不开分支。

---

## 1. 产品定位、已拍板决策与红线

### 1.1 多端定位与引流梯度

Web 端定位于 **零门槛、零安装、100% 端侧本地计算的完整开源在线光谱暗房**，既是用户零成本体验 Spektrum 光谱引擎的第一入口，也是面向开源桌面端与闭源移动端的强自然流量转化引擎：

- **Web 端（开源 GPL-3.0，本仓库）**：桌面浏览器打开即享完整暗房（支持 DNG / 6 品牌 RAW / 16-bit TIFF / JPEG / PNG、全量 34 款胶片/相纸 + 底片直扫、无限制导出、纯本地 URL 配方分享）；68 个原厂品牌名双语胶片静态 SEO 页与 `/download` 完整自适应桌面与手机浏览器阅读，将移动搜索流量直接导向闭源 App。
- **桌面端（开源 GPL-3.0，本仓库）**：原生多核极速 RAW 解码（45 MP < 0.6 s）、跨浏览器无限制的离线文件夹工作流与自动旁写 `.spektrum`、Windows/Linux 自定义显示器 Matrix-TRC ICC 校色。
- **移动端（闭源商业，独立私有仓库 `spektrum-mobile`）**：随身实时光谱胶片取景器拍摄、Apple ProRAW 与随时随地暗房精修。

### 1.2 项目所有者已拍板结论（2026-11-28，D-42）

| 序号 | 决策项 | 定稿结论 |
|---|---|---|
| 1 | 开源与仓库 | **GPL-3.0-or-later 全部开源，并入本仓库**；合法复用 `spektrum-raw`（含 `rawler` LGPL-2.1，不改其源码）；`spektrum-core` 零新增界面或 Web 绑定依赖，不牵连闭源移动端 |
| 2 | 功能与收费 | **免费完整版**：全量 34 款胶片/相纸 + 底片直扫 + 完整 DNG/6 品牌 RAW + 无限制导出（JPEG 8-bit 质量 95 & TIFF 16-bit 无损）；无账号、无服务端、纯静态托管 |
| 3 | 设备范围（1A） | **暗房工作台只做桌面浏览器**（Win/Mac/Linux 的 Chrome、Edge、Safari 26+、Firefox）；手机和平板访问暗房页时展示精致下载引导页；**68 个胶片 SEO 落地页与 `/download` 完整自适应手机阅读**，承接移动搜索流量导流下载 App |
| 4 | 前端技术栈（2A） | **React + TypeScript + Tailwind CSS**（Vite 构建 + `pnpm` 锁文件提交进仓；WASM 构建锁死 `wasm-bindgen-cli` + `wasm-opt`，不依赖维护状态不明的 `wasm-pack`） |
| 5 | 界面视觉路线（3A） | **沿用桌面端「工业机械仪器风（银白浅色 / 暗钛深色双主题）」设计系统**（[docs/design/desktop-ui.md](design/desktop-ui.md) + `theme.rs` 零饱和哑光金属双主题、CNC 刻槽与浅凹槽、深炭光学观片舱、精密机械推子滑块与小圆角实体卡片） |
| 6 | WASM 与 Worker 架构（4A） | **双独立 WASM + 双 Worker 生命周期隔离**：常驻 `Render Worker`（`spektrum-web-render.wasm`）+ 按需懒加载、用完可 `terminate()` 回收 1.2 GB 内存且崩溃隔离的 `RAW Worker`（`spektrum-web-raw.wasm`）+ `< 50 ms` 内嵌预览先显；RAW Worker 多核渐进增强走“多 Worker 分带”（D-42 补充三，设计稿 [`docs/web-plans/raw-band-parallel.md`](web-plans/raw-band-parallel.md)） |
| 7 | SEO 与分享（5A；2026-11-28 补充取消内置样张） | **强 SEO 原厂商品名**（同 D-11 / SIM-06，附商标免责声明与手册出处）：Vite 构建期 SSG 静态预渲染 34×2 = 68 个胶片/相纸双语落地页 + 纯本地 URL Hash 配方分享；不内置示例样张，工作台以空状态欢迎卡直接承接用户本地照片 |
| 8 | 胶片数据与排期（6A） | 明文按需下发第 4 版胶片包（D-27 保留所有权利、同 D-38 补充不做客户端加密）；**文档落盘后立即启动 W0 真实浏览器验证闸门** |

### 1.3 工程红线

- **单一真相源（D-04 / AGENTS.md）**：Web 外壳绝不重写任何图像处理或色彩算法，也不写 WebGL2/GLSL 副本；参数元规格（`ParamSpec`）、胶片缩略图状态派生（`StockGallery::build_states`）、校验、`.spektrum` 读写与撤销历史全部由 Rust 侧提供。
- **许可底线（底线 3）**：Rust 依赖由 `deny.toml` / `deny-core.toml`（增 `wasm32-unknown-unknown` 目标）守卫；**前端 `npm` 依赖同样只用宽松许可**（MIT、Apache-2.0、BSD、ISC、Zlib 等），新增前核查并纳入 CI 自动检查。
- **隐私铁律（PRV-01）**：照片、RAW 与参数永不离开用户浏览器；**严禁从任何第三方 CDN 加载字体、图标、脚本或 WASM**（防止用户 IP 泄露给第三方），全部静态资源自托管并配置严格 CSP；用户设置与预设仅存于浏览器本地 OPFS / IndexedDB（底线 4 的 Web 版）。
- **性能底线（D-40 / PERF-03）**：桌面浏览器 400 万像素视口拖动参数守住 **60 Hz 硬底线（预览链路 p95 ≤ 16 ms）**，45 MP 全分辨率分块出图目标 **≤ 2 s**（不含 RAW 解码与文件写盘）。

---

## 2. Spike 0 实测与源码核查基线（2026-11-28）

以下事实均已使用锁定工具链 **Rust `1.100.0`** 在最新 `main` 实测并核对源码，W0 开工可直接依此执行：

1. **`spektrum-core` 编译阻断点（仅 1 处）**：
   - `cargo check -p spektrum-core --lib --target wasm32-unknown-unknown` 仅在 [`crates/spektrum-core/src/pipeline/mod.rs:159`](../crates/spektrum-core/src/pipeline/mod.rs#L159) 的 `pub trait Stage: Send` 报错（`wgpu 30.0.2` WebGPU 后端句柄含 `Rc<RefCell<...>>`）。
   - **定稿改法**：改为 **`pub trait Stage: wgpu::WasmNotSend`**（在桌面/iOS/Android/鸿蒙上严格等价 `Send`，无需启用 `fragile-send-sync-non-atomic-wasm` 绕过开关，对未来扩展多线程也零 UB 风险）。
2. **单线程 WASM 运行期 `std::thread::scope` 串行退路（精确共 4 处）**：
   - [`crates/spektrum-core/src/film/model.rs:1128-1148`](../crates/spektrum-core/src/film/model.rs#L1128-L1148)（3D LUT 建表）；
   - [`crates/spektrum-core/src/film/direct_scan.rs:181-197`](../crates/spektrum-core/src/film/direct_scan.rs#L181-L197)（底片直扫 33³ 建表）；
   - [`crates/spektrum-core/src/input_transform/highlights.rs:146-158`](../crates/spektrum-core/src/input_transform/highlights.rs#L146-L158) 与 [`425-437`](../crates/spektrum-core/src/input_transform/highlights.rs#L425-L437)（RAW 高光恢复；已核查 `histogram` 与 `second_moments` 全部使用精确 `u64` 累加，天然满足交换律，串行与并行逐位相同，W0 仍须补单元测试回归守护）。
3. **全链路 WGSL（含 Phase 4A 瓦片颗粒）100% 满足 WebGPU 1.0 Core 默认标准**：
   - `wgpu::Features::empty()` 零可选扩展；全部 WriteOnly Storage Texture（`rgba32float`、`rgba16float`、`rgba8unorm`、`rgba16uint`）均原生支持；
   - `grain_tile.wgsl` 单入口最大共享内存 `wg_crystals = 300 × 32 B = 9,600 B`（模块全部 4 组变量合计 `15,744 B < 16,384 B` 默认上限），最大 `@workgroup_size(256)` 与 `(16, 16)` 均 `≤ 256`，最大 Storage Buffer 绑定 `5 ≤ 8`，`grain_bake.wgsl` 2D 数组纹理最多 `18 ≤ 256` 层；
   - 初始化 `request_device` 时需按 `adapter.limits()` 抬高 `max_texture_dimension_2d`（突破 WebGPU 默认 `8192` 至硬件上限通常 `16384`）。
4. **`wgpu 30.0.2` 原生支持 WebGPU `Display P3`**：
   - 已核查本地 `wgpu-30.0.2/src/backend/webgpu.rs:4244-4277` 与 `wgpu-types-30.0.2/src/surface.rs:914`：`SurfaceConfiguration::color_space = wgpu::SurfaceColorSpace::DisplayP3` 已原生写入 Canvas `colorSpace: "display-p3"`，无需绕过 `wgpu` 手动配画布。
5. **`rawler 0.8.0`（`spektrum-raw`）`wasm32` `--release` LTO 实测**：
   - 仅需在 `spektrum-web-raw` 中激活 `uuid = { features = ["js"] }`（零 `RUSTFLAGS`，零改动 `rawler` 源码）；
   - `memmap2`、`rayon 1.12.0`（非原子 WASM 自动顺序执行）、`jxl-oxide`、`chrono`、`backtrace` 全数编过；
   - `RawSource::new_from_slice` 实测产物：**`3.4 MiB` 原始 / `980 KiB` Gzip -9 / `811 KiB` Brotli -9**；Import 表仅 7 个标准 `wasm-bindgen` 符号，**0 个 `env`/`wasi`/`libc`/`mmap` 外部导入**。

---

## 3. 总体技术架构

### 3.1 系统分层与数据流

```mermaid
flowchart TB
  subgraph Main["主线程（桌面暗房：React + TypeScript + Tailwind · SEO 页：构建期 SSG 双端自适应）"]
    UI["工业机械仪器暗房工作台（复刻 desktop-ui.md）<br/>左胶片/相纸栏 · 中深炭观片舱 · 右参数工坊 · 底照片条 · 导出弹窗"]
    SEO["68 个原厂品牌名双语静态 SEO 页（/films/<id>）+ /download 导流页"]
    Canvas["HTMLCanvasElement（SurfaceColorSpace::DisplayP3 / Srgb）"]
  end

  subgraph WRender["Worker 1：Render Worker（常驻 · spektrum-web-render.wasm）"]
    Core["spektrum-core（全链路 WGSL Compute · Scheduler · ModelCache · GpuHistogram）"]
    Photo["spektrum-photo（JPEG/PNG/TIFF 解码 · EXIF · 内嵌预览秒提 · JPEG/TIFF 导出打包）"]
    Blit["全屏 Blit Render Pass（Rgba8Unorm 零拷贝上屏 · 支持 source_rect 硬件缩放平移）"]
  end

  subgraph WRaw["Worker 2：RAW Worker（按需懒加载 · 用完 terminate 回收 · spektrum-web-raw.wasm）"]
    Raw["spektrum-raw（rawler 535 机型 + LJPEG + OpcodeList + LMMSE 去马赛克）"]
    HL["spektrum_core 高光恢复（在 spektrum-raw 流水线里；多 Worker 分带时两道汇合）"]
  end

  subgraph Static["全自托管纯静态站点（零第三方 CDN · 严格 CSP）"]
    Assets["静态 HTML/JS/CSS · 自托管字体与图标 · 双 WASM · 34 款第 4 版胶片包（Brotli）"]
  end

  UI -- "postMessage（EditState / 常规图 / 导出 / 缩略图）" --> WRender
  UI -- "打开 DNG/RAW（先由 Photo <50ms 秒抽内嵌 JPEG 预览）" --> WRaw
  WRaw -- "RGBA16 Transferable ArrayBuffer（零拷贝移交）+ CameraColor + RawExif" --> WRender
  WRender -- "直方图 1040 B / 缩略图 / 导出流与进度" --> UI
  WRaw -. "空闲超时或切图立即 terminate()，1.2 GB 线性内存 100% 归还 OS" .- WRaw
  Canvas -. "transferControlToOffscreen()" .-> Blit
  Core --> Blit
  Blit -- "WebGPU Surface 零拷贝呈现" --> Canvas
  Static -. "按需加载 / Service Worker 离线缓存" .-> UI
  Static -. "按需拉取第 4 版胶片包" .-> WRender
```

### 3.2 双独立 WASM + 双 Worker 隔离的关键价值

针对 `wasm32` 单实例 4 GB 线性内存上限、内存只增不减（无 `memory.shrink`）及默认 `panic = "abort"` 的浏览器现实：

1. **首屏零 RAW 负担**：常驻 `spektrum-web-render.wasm` 不含 `rawler` 与 535 机型配置，秒开工作台；首次打开 DNG/RAW 才按需拉取 `811 KiB`（Brotli）的 `spektrum-web-raw.wasm`。
2. **1.2 GB 峰值内存 100% 归还系统**：`RAW Worker` 解码并完成高光恢复后，通过 `Transferable ArrayBuffer` 零拷贝移交 `RGBA16` 像素给 `Render Worker`；`Render Worker` 按 `32 MiB` 分块 `queue.write_texture` 写入 GPU 纹理后立刻丢弃该缓冲（自身 WASM 堆常驻低水位），`RAW Worker` 空闲超时或切新大图前直接 `terminate()`，彻底根治连续切 RAW 的堆顶累积 OOM。
3. **异常 RAW 故障隔离**：畸形 RAW 若触发 `rawler` 内部 panic，仅终止独立的 `RAW Worker`，主线程捕获 `worker.onerror` 给出明确提示并按需重建，**主渲染器 WebGPU 上下文、已建 3D LUT 与用户当前编辑进度毫发无伤**。
4. **内嵌预览 `< 50 ms` 先行 + 瞬时取消**：打开 RAW 时先由常驻 `Render Worker` 调 `spektrum-photo::embedded` 毫秒级抽出文件头内嵌 JPEG 预览上屏并叠克制毛玻璃进度胶囊，消除单线程解码等待空白感；解码途中切图直接 `terminate()` 秒杀旧任务。

### 3.3 呈现、色彩管理、性能与降级机制

- **零拷贝上屏**：`DisplayEncoder` 输出 `Rgba8Unorm`（`ChannelOrder::Rgba`），经 ~15 行 WGSL 全屏三角形 Blit Render Pass 直接画到 WebGPU `OffscreenCanvas` 的 `Surface`（并依据 `RenderGeometry::source_rect` 承接 100% 视口缩放平移，**直接继承 D-40 补充一的 100% 拖动降分辨率与停手补全**），零整帧 CPU 读回。
- **Display P3 广色域**：`window.matchMedia('(color-gamut: p3)').matches` 探测广色域屏；支持时 `SurfaceConfiguration::color_space = SurfaceColorSpace::DisplayP3` 且 `DisplayEncoder` 用 `DisplaySpace::DisplayP3`，否则用 `Srgb`。
- **实时直方图**：直接调用 `spektrum_core::histogram::GpuHistogram`，每帧仅异步 `map_async` 回读 `1,040` 字节。
- **显存保护与 `device.lost` 恢复**：监听 `visibilitychange` 释放缓存（调用 `Scheduler::release_caches()`（含 Phase 4A 颗粒 SAT / 预烘焙纹理数组）与 `FilmLibrary::trim_caches()`）；监听 `device.lost` 自动重建设备并恢复当前照片与编辑状态。
- **单线程先行与建表预案**：先跑标准单线程 WASM（零 COOP/COEP、零 nightly `build-std`）；W0 实测若单线程建表偏慢，优先评估在浏览器 OPFS 缓存已建 f32 表（按 `stock_id + data_version + engine_version` 键控，不破坏引擎本身约定），其次再按需评估多线程 WASM。
- **三类环境降级**：
  1. 桌面浏览器不支持 Worker 内 `OffscreenCanvas` WebGPU：经 `EngineTransport` 统一接口无缝回退主线程运行同一份 `spektrum-web-render.wasm`；
  2. 桌面浏览器完全不支持 WebGPU：平滑呈现精选胶片原图/成片交互拉杆对比画廊 + 支持浏览器说明（含双显卡笔记本手动选独显指引）+ 原生桌面端下载引导；
  3. 手机/平板访问暗房路径：直接呈现精致下载引导页（引导前往 App Store / 移动商店），但 `/films/*` 与 `/download` 正常自适应手机阅读。

---

## 4. 仓库布局与三层共享设计

```text
spektrum/
├── crates/
│   ├── spektrum-core/        # 【既有】三端共享引擎（纯宽松许可；新增 WasmNotSend、4 处串行退路、edit::ParamSpec、film::StockGallery）
│   ├── spektrum-raw/         # 【既有】开源桌面 + 开源 Web 共用 RAW 解码（新增 decode_bytes 内存入口）
│   ├── spektrum-photo/       # 【新增·抽出】开源桌面 + 开源 Web 共用：JPEG/PNG/TIFF 解码、ICC/EXIF、内嵌预览、JPEG 95 / TIFF 16-bit 导出打包
│   ├── spektrum-desktop/     # 【既有】改为调用 spektrum-photo、ParamSpec 与 StockGallery，零行为变更
│   ├── spektrum-web-render/  # 【新增】Web 常驻渲染 WASM（spektrum-core + spektrum-photo + WebGPU Blit）
│   ├── spektrum-web-raw/     # 【新增】Web 懒加载 RAW WASM（spektrum-raw（含高光恢复）+ uuid/js；单 Worker / 协调 / 带三种用法）
│   └── spektrum-digitize/    # 【既有】开发工具
├── data/films/               # 【既有】34 款第 4 版胶片包（构建期仅打包 34 款胶片包 + 生成 manifest.json，不打包 stocks.toml）
└── web/                      # 【新增】React + TypeScript + Tailwind + Vite + SSG（pnpm 管理，全部字体/图标自托管，输出 web/dist/）
```

> **共享层下沉清单（W1，同步惠及桌面、Web 与移动端）**：
> 1. `spektrum-desktop/src/photo/` + `src/export.rs` 的纯 Rust 字节流解码、EXIF、内嵌预览与导出打包逻辑 → `crates/spektrum-photo`；
> 2. `spektrum-desktop/src/editor/param.rs` 中的 `ParamSpec`（参数范围、默认、步进、反差号数规则）→ `crates/spektrum-core::edit`；
> 3. `spektrum-desktop/src/editor/stock.rs` 中的 `StockGallery` 与 `build_states`（厂商分组自然排序、简称、智能默认相纸与缩略图关颗粒规则，`SharedString` 换 `String`）→ 共享层（`spektrum-core::film` 或 `spektrum-photo`）。

---

## 5. 前端暗房、本地工作流与强 SEO 静态站点

### 5.1 工业机械仪器暗房工作台（React + TypeScript + Tailwind）
- **视觉令牌**：将 [`crates/spektrum-desktop/src/theme.rs`](../crates/spektrum-desktop/src/theme.rs) 与 [`docs/design/desktop-ui.md`](design/desktop-ui.md) 映射为 `web/src/styles/tokens.css`（银白 Silver / 暗钛 Titanium 零饱和哑光金属双套灰阶、CNC 刻槽分隔线、浅/深凹槽与实体按键微影、精密小圆角 `6/5/4/3.5 px`、机械推子滑块、`tabular-nums` 等宽数字、深炭阳极氧化观片框包裹 100% 不透明中性画布衬底与 `18 px` 装裱呼吸边距、唯一正红信号色 `#C83322` / `#D83A28`）。
- **功能完整对齐当前桌面端（`EditState format = 9`；2026-11-28 按第 8 版做完，2026-11-30 起按 D-43 和桌面同步升第 9 版，D-42 补充四）**：
  - 上三浮卡（左胶片/相纸栏 `280 px` + 中暗房舞台 + 右参数工坊 `296 px`）+ 底照片条 `100 px` + 一体顶栏 `40 px`；
  - 全部 34 款胶片/相纸（16 彩负 + 7 反转片 + 3 黑白负片 + 6 彩色相纸/电影正片 + 2 黑白可变反差相纸）+ 2 档内置底片直扫，文案统一「相纸」；
  - 全量暗房参数（按「预设 → 负片 → 影调与色彩 → 印放」排布，和桌面 100% 对齐）：画幅 6 档、黑白镜头滤镜 5 档与反差号数 `00–5`、反射相纸表面质感 4 档（`Clean / Glossy / Lustre / Matte`）、入片/手动自动测光、色温 / 色调（`±100`，冷—暖、偏绿—偏品微渐变轨道，黑白隐藏）、光晕（`0–100`，默认 `25`）/ 颗粒、影调与色彩（反差、高光、阴影、色彩 `±100`，色彩深度 `0–100`；黑白只有高光、阴影）、印放曝光与 CMY 双向渐变滤色；2026-11-30 起没有场景光源和 DIR 控件（D-43）；
  - 实时左栏 GPU 缩略图选区（关颗粒提速）、实时 `GpuHistogram` 直方图、按住「原图」或 `\` 键匹配曝光原图对比、100% 缩放平移、无限步撤销重做、快捷键；
  - 导出弹窗（`⌘E` / `Ctrl+E`）：JPEG 8-bit 质量 95（sRGB/P3）与 TIFF 16-bit 无损（sRGB/P3/Adobe RGB），分块进度条与块间取消，Chrome/Edge 优先 `showSaveFilePicker()` 流式落盘，Safari/Firefox 降级 `Blob` 下载。
- **本地工作流与跨端互通**：
  - 本地目录照片条：支持拖入多图、`<input webkitdirectory>` 或 `showDirectoryPicker()`；**Chrome/Edge 经目录授权时支持像桌面一样将 `.spektrum` 参数附属文件直接写回照片旁边**，其余情况存本地 OPFS / IndexedDB 并支持 `.spektrum` 导入导出与剪贴板复制粘贴（默认仅套风格、可选包含负片曝光）；
  - **纯本地 URL Hash 配方分享**（`/#r=...`）：紧凑编码非默认 `EditState` 字段，零服务端依赖；配方按 `v` 区分版本（2026-11-30，D-42 补充四）：新链接写 `v: 2`，`v: 1` 的旧链接按旧规则换算后照样能打开（见第 6 节末“基础调参同步”）；
  - **双语词条单一来源（UX-08）**：构建期转换 [`crates/spektrum-desktop/locales/app.yml`](../crates/spektrum-desktop/locales/app.yml) 并合并 `web/locales/web.yml`，自动校验中英键完整、占位符一致、无英文夹汉字；
  - **Web 性能基准页（`/bench`）**：对齐桌面 `--bench` 口径（固定视口连续模拟拖动参数与 100% 平移、统计 p50/p95 与帧率），用于真机验收与后续版本回归对比。

### 5.2 强 SEO 静态预渲染（SSG）与合规声明
- Vite 构建期执行 React `renderToStaticMarkup` 静态预渲染，自动生成 `sitemap.xml`、`robots.txt`、`canonical`、中英双向 `hreflang`、OpenGraph 与 JSON-LD：
  - `/` 与 `/zh/`：桌面浏览器直达在线暗房（美术馆级空状态欢迎卡直接拖入/打开本地照片，不内置示例样张），手机/平板直出精致下载引导；
  - `/films` 与 `/zh/films`：全量 34 款胶片与相纸双语总览；
  - `/films/<stock-id>` 与 `/zh/films/<stock-id>`（**34 × 2 = 68 个静态落地页**）：直接从 `data/films/*.toml` 自动生成，含原厂商品全名、品类、官方数据手册编号/标题/发布日期、推荐相纸、物理特性简介与 SIM-06 商标免责声明，主按钮直达暗房锁定该卷（手机访问则引导下载 App）；
  - `/download` 与 `/zh/download`：按访问者 OS 智能高亮桌面端与移动端入口；
  - 「关于」页/弹窗：完整列出 GPL-3.0、`rawler` LGPL-2.1、SIM-06 商标声明、D-27 胶片数据「保留所有权利」声明与全部 34 款厂商手册出处。

---

## 6. 分阶段开发计划（W0 – W5）

每阶段均要求独立闭环，改 Rust 代码时同步验证 `cargo fmt --all`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo test --workspace --all-features`、`aarch64-apple-ios`、`wasm32-unknown-unknown` 与双 `cargo deny`。

### W0：引擎 `wasm32` 兼容与真实浏览器 Go/No-Go 验证闸门（立即启动）
- **目标**：先用最小代价在真实浏览器中验证性能与画质底线，过门禁再展开全面工程建设。
- **任务**：
  1. 修改 [`crates/spektrum-core/src/pipeline/mod.rs:159`](../crates/spektrum-core/src/pipeline/mod.rs#L159) 为 `pub trait Stage: wgpu::WasmNotSend`。
  2. 为 `spektrum-core` 全部 4 处 `std::thread::scope`（`film/model.rs`、`film/direct_scan.rs`、`input_transform/highlights.rs` ×2）补 `threads <= 1` 串行退路，并新增单元测试证明串行与并行逐位相同。
  3. 在 [`deny-core.toml`](../deny-core.toml) 与 [`deny.toml`](../deny.toml) 补充 `"wasm32-unknown-unknown"` 目标。
  4. 搭建极简 `crates/spektrum-web-render` 探针与最小单页 HTML/Worker（锁死 `wasm-bindgen-cli` + `wasm-opt`）：打开一张测试图（JPEG/PNG）→ `kodak-portra-400` → `kodak-supra-endura` → `DisplayEncoder` + 15 行 WGSL 全屏 Blit 上屏至 `OffscreenCanvas`（支持 `SurfaceColorSpace::DisplayP3`），支持连续拖动曝光滑块与读回像素。
  5. 在 M1 Pro 上分别用 **Chrome、Safari 26、Firefox** 实测并记录至 `docs/measurements/2026-11-28-web-w0-macos.md`：
     - `2560×1600` 视口拖动负片曝光与印放曝光的帧耗时 p50 / p95；
     - 45 MP 分块全分辨率出图耗时；
     - 单线程 WASM 首次切胶片/相纸的建表耗时；
     - 浏览器 WebGPU 输出与桌面金样图逐像素比对（验收 QA-02）。
- **Go / No-Go 通过标准**：Chrome 与 Safari 守住 **60 Hz 硬底线（p95 ≤ 16 ms）**，且出图结果落在既有金样图误差阈值内；不通过则立刻停下，带着实测数据找项目所有者重新评估。

### W1：三层 Rust 共享层抽离与双 Worker RAW 闭环
- **目标**：消灭桌面与 Web 重复代码，在浏览器跑通真 DNG / 6 品牌 RAW 完整链路与内存彻底回收。
- **任务**：
  1. 下沉 `ParamSpec` 至 `spektrum-core::edit`，下沉 `StockGallery` / `build_states` 至共享层，抽出 `crates/spektrum-photo`（含 `photo/` 与 `export.rs` 字节流编解码/EXIF/内嵌预览/导出打包），桌面端改调共享层并验证金样图不变、`--bench` 无退化。
  2. `crates/spektrum-raw` 新增 `decode_bytes(bytes: &[u8], file_name: &str, max_dimension: u32)`。
  3. 新建 `crates/spektrum-web-raw`（`spektrum-raw` + `recover_highlights` + `uuid/js`），补齐 `spektrum-web-render` 完整对外 WASM 接口（32 MiB 分块上传、`GpuHistogram` 异步 1,040 B 回读、缩略图批量渲染、分块导出流）。
  4. 搭建 `web/` 正式工程骨架（Vite + React + TypeScript + Tailwind + `pnpm`，全自托管资源）与双 Worker 通信层（常驻 `RenderWorker` + 按需懒加载/可 `terminate()` 的 `RawWorker` + 主线程回退 `EngineTransport` + `< 50 ms` 内嵌预览先显）。
- **验收**：在真浏览器打开真实 DNG（含拜耳、手机线性 DNG 与 JXL 压缩 DNG）及 Canon/Sony/Nikon RAW，画质与桌面一致；连续切多张 45 MP RAW 验证 `RAW Worker` `terminate()` 后内存稳定回落；仅打开 JPEG 时确认浏览器不拉取 `spektrum-web-raw.wasm`。

### W2：React + Tailwind 悬浮磨砂暗房工作台
- **目标**：1:1 复刻桌面端 [desktop-ui.md](design/desktop-ui.md) 的视觉精致度与完整 `EditState format = 8` 调色交互（当时的版本；第 9 版的同步见第 6 节末“基础调参同步”）。
- **任务**：
  1. 落盘 `tokens.css`、浅/深双套毛玻璃原语、双语 `app.yml + web.yml` 构建转换与完整性校验脚本。
  2. 实现一体顶栏 + 上三浮卡（左胶片/相纸缩略图选区 + 中暗房舞台 + 右参数工坊）+ 底照片条，完整支持 34 款胶片/相纸、底片直扫、反转片方案 A、黑白滤镜与反差号数、相纸 4 档纸面质感、画幅 6 档、场景光源 5 档（2026-11-30 由色温、色调取代并删除，D-43）、入片/手动自动测光。
  3. 接入实时 `GpuHistogram` 直方图、按住「原图」或 `\` 匹配曝光原图对比、100% 缩放平移（继承 D-40 补充一）、无限步撤销重做与全部快捷键。
- **验收**：浅/深色模式、中英文双语视觉精致且无色偏；拖动参数稳守 60 Hz 硬底线。

### W3：无限制导出、本地工作流、离线可用与异常兜底
- **目标**：补齐完整暗房外围闭环与生产级健壮性。
- **任务**：
  1. 实现导出弹窗与分块异步导出（JPEG 95 / 16-bit 无损 TIFF，嵌入自生成 ICC.1:2022 + 原图 EXIF/GPS，支持进度/取消、`showSaveFilePicker()` 流式落盘与 `Blob` 降级）。
  2. 实现底照片条多图/本地目录打开（Chrome/Edge 授权目录支持像桌面一样旁写 `.spektrum`）、OPFS / IndexedDB 预设与参数持久化、`.spektrum` 导入导出、剪贴板拷贝/粘贴参数、纯本地 URL Hash 配方分享（`/#r=...`）。
  3. 实现 Service Worker 离线缓存（静态外壳、WASM 与已拉取胶片包）、`RAW Worker` 异常崩溃自动恢复、`device.lost` 自动重建、桌面无 WebGPU 对比画廊与手机/平板下载引导页。
- **验收**：Web 导出的 JPEG/TIFF 在系统预览/Photoshop 中正确识别 ICC 与 EXIF，与桌面导出一致；`.spektrum` 与桌面端双向无损互通；断网后已缓存页面可离线处理本地照片。

### W4：强 SEO 静态预渲染（68 双语页）、按 OS 导流与合规「关于」页
- **目标**：打造高转化官方自然搜索入口与完整合规展示（2026-11-28 项目所有者定：取消内置示例样张；正式域名通过构建期环境变量 `VITE_SITE_URL` 注入，输出通用 Cloudflare Pages / Vercel 的 `_headers` 与 CSP 模板）。
- **任务**：
  1. 编写 Vite 构建期静态预渲染（SSG）脚本，由 `data/films/*.toml` 自动生成 `/films` 总览与 34×2 = 68 个胶片/相纸双语静态页，基于 `VITE_SITE_URL`（默认占位域名，上线前一键切换）产出 `sitemap.xml`、`robots.txt`、`canonical`、`hreflang`、OpenGraph 与 JSON-LD（手机/桌面均完整自适应阅读）。
  2. 实现 `/download`（含 `/zh/download`）按访客 OS 智能高亮桌面端与移动端入口；实现完整「关于」页/弹窗（GPL-3.0、`rawler` LGPL-2.1 文本与补丁说明、SIM-06 商标声明、D-27 胶片数据声明与全部 34 款厂商手册出处）。
  3. 配置构建期零第三方外链校验脚本与通用静态托管 CSP / `_headers`（Cloudflare Pages）与 `vercel.json` 模板。
- **验收**：禁用 JS 查看 `/films/kodak-portra-400` 源码，SEO 元信息、手册出处与结构化数据完整；Lighthouse SEO 与 Best Practices ≥ 95；浏览器 Network 面板确认 0 第三方域名请求。

### W5：跨浏览器兼容矩阵验收、Web 基准页与 CI 集成
- **目标**：完成多平台真机实测验收并建立自动化回归防线。
- **任务**：
  1. 上线 `/bench` 基准页（对齐桌面 `--bench` 口径），在 macOS（Chrome / Safari 26 / Firefox）、Windows（Chrome / Edge / Firefox）、双显卡笔记本与 Linux 上完成实测并写入 `docs/measurements/`，含连续切 20 张 45 MP RAW 内存回归与 45 MP 16-bit TIFF 导出稳定性测试。
  2. 完善 CI（随 M6 开启远端运行）：`wasm32-unknown-unknown` 编译与 clippy、双 WASM 构建校验、`web/` TypeScript 类型检查 + `pnpm build` + **npm 依赖宽松许可自动检查** + Playwright 基础冒烟测试。
  3. 确定正式静态托管平台、域名与上线 CSP 头。

### 基础调参同步（2026-11-30 定，D-43 / D-42 补充四；在基础调参专项方案阶段 3 和桌面一起做）
- **依据**：[`docs/basic-adjustments-plan.md`](basic-adjustments-plan.md) 第 5.1、5.3 节；编辑状态第 9 版见 [`docs/specs/film-data.md`](specs/film-data.md) 第 5.7 节。
- **任务**：
  1. `crates/spektrum-web-render/src/protocol.rs`、`web.rs`、`golden.rs`：导出完整 `ParamSpecs`（`negativeExposure`、`wb`、`halation`、`grain`、`tone`、`colorDepth`、`printExposure`、`filter`、`grade`；原 `effect` 去掉），适配 `EditState format = 9` 与新版光晕金样图校验。
  2. `web/src/engine/types.ts` 与 `web/src/App.tsx`：同步 `EditState`、`ParamSpecs` 与参数派发路径（移除 `film.light`、`film.dir`，新增 7 项，默认 `halation = 25`）。
  3. `web/src/components/inspector/InspectorPane.tsx`、`ParamControl.tsx`、`web/src/utils/format.ts`：与桌面端 100% 对齐——删除场景光源（含 `format.ts` 的选项文字）与 DIR 控件，光晕切为 `0–100`，按「预设 → 负片 → 影调与色彩 → 印放」排布，支持色温 / 色调微渐变轨道。
  4. `web/src/utils/recipeHash.ts`（URL 配方按版本区分；现有链接都带 `v: 1`，解码时不是 1 就丢弃）：
     - 新链接写 `v: 2`，新增 `tp`（temperature）、`tt`（tint）、`ct`（contrast）、`hl`（highlights）、`sh`（shadows）、`sa`（saturation）、`cd`（color_depth）短键；
     - **`v === 1` 的旧链接**：丢弃 `l`（light）与 `d`（dir），`h`（倍率制）按 `(h * 25).clamp(0, 100)` 换算，没有 `h` 时取 `25`；`v === 2` 走新规则；其余版本仍返回 `null`；
     - 链接只存非默认值，TS 里那份 `DEFAULT_EDIT_STATE` 按版本各留一份（第 1 版：`halation = 1`、带 `light` / `dir`；第 2 版：`halation = 25`、新增 7 项为 0）。
  5. `web/locales/web.yml`、`web/src/pages/StockDetailPage.tsx` 与 68 个胶片 SEO 静态页脚本（`web/scripts/`）：`StockDetailPage.tsx` 不再推 `stock_feature_scene_light`，词条删除，改为新版基础调参与高光物理光晕说明；重新生成 `web/src/i18n/generated.ts`，确保桌面与 Web 语义一致。
- **验收**：`v: 1` 旧链接（含 `l`、`d`、`h`）按旧规则解出且通过引擎 `validateState`，`v: 2` 往返一致；`web/` 类型检查、单测与静态预渲染构建通过；拖动参数守住 60 Hz 硬底线（D-40）。

---

## 7. 风险与待定事项

| 风险 / 待定事项 | 影响与时机 | 应对策略 |
|---|---|---|
| **单线程建表耗时偏长** | W0 实测见分晓 | W0 在 M1 Pro 三浏览器实测；若首次切卷偏慢，优先在浏览器 OPFS 缓存序列化的 f32 表（按 `stock_id + data_version + engine_version` 失效），仍不够再评估 WASM 多线程 |
| **JXL 压缩 DNG 的 `jxl-threadpool` 运行期行为** | W1 真机测 JXL DNG | 独立 `RAW Worker` 天然隔离崩溃；若触发线程 panic，配置单线程解码或提示转线性/普通 DNG |
| **单线程 45 MP RAW 去马赛克耗时（约 4–8 s）** | 已解决（2026-11-29，D-42 补充三） | W1 起 `< 50 ms` 内嵌预览先显；2026-11-29 落地多 Worker 分带（不走 COOP/COEP + `wasm-bindgen-rayon`）：M1 Pro Chrome 61 MP 解码到纹理就绪约 6 s → 2.1–2.4 s，结果与单 Worker 逐位相同，见 `docs/measurements/2026-11-29-web-raw-bands-macos.md` |
| **双显卡笔记本浏览器落到集显** | W5 真机复核 | `requestAdapter({ powerPreference: 'high-performance' })` + 帮助页指引用户在系统显卡设置中为浏览器指定高性能 GPU |
| **正式上线域名与托管平台** | 上线前（W4 先以 `VITE_SITE_URL` 注入） | W4 使用环境变量 `VITE_SITE_URL`（配占位域名）并同步产出 Cloudflare Pages / Vercel 通用 CSP 模板，正式上线前填入真实域名即可；内置示例样张已于 2026-11-28 拍板取消 |
