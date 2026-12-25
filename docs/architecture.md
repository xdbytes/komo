# Komo 技术架构

> 状态：**随 `main` 同步更新，最近一次核对 2026-12-23**。
>
> - 本文件讲“模块怎么分、数据怎么走、各端怎么对接”。开发规则见 [AGENTS.md](../AGENTS.md)，决定的理由见 [decisions.md](decisions.md)，产品需求与路线图见 [requirements.md](product/requirements.md) 与 [roadmap.md](roadmap.md)，开发演进脉络见 [development-history.md](development-history.md)。
> - 架构变了，在同一次提交里同步更新本文件；凡标“已定”的做法照着实现，要推翻先问项目所有者。

## 1. 总览

一个 Rust 引擎，开源桌面端、开源 Web 端与闭源移动端（iOS、鸿蒙 HarmonyOS、安卓 Android）多端共用。引擎只写一份，GPU 部分统一用 wgpu + WGSL；各端只在界面、照片解码和上屏方式上不同（D-03、D-38、D-42）。所有引擎模块均遵循验证闭环（书面规格 → f64 参考实现 → GPU 逐级对比 → 金样图 → 跨后端验收，D-05）。

```mermaid
flowchart TB
  desktop["桌面版 komo-desktop（bin: Komo · 本开源仓库）<br/>GPUI + gpui-kit · 工业机械仪器风 · RenderImage 读回上屏"] -->|Rust 直接调用| core
  web["Web 端（本开源仓库 · W0–W4 已完成 · D-42 / D-44）<br/>React 19 + TS + Tailwind · 双 WASM · 多 Worker RAW 分带 · OffscreenCanvas 零拷贝"] -->|wasm32 WebGPU| core
  mobile["移动共享 FFI 层（独立私有仓库 komo-mobile · D-38）<br/>纯 C ABI · wgpu::Surface 零拷贝"] -->|Rust 依赖引用| core
  ios["iOS 壳（SwiftUI · CAMetalLayer · XCFramework）"] --> mobile
  android["Android 壳（规划中 · Compose · ANativeWindow）"] --> mobile
  harmony["鸿蒙壳（规划中 · ArkUI · OHNativeWindow）"] --> mobile
  core["引擎 komo-core<br/>EditState v19 · Scheduler · input_transform v8 · 胶片四路径 + 曲线 + 物理颗粒 · composition v1 · date_stamp v1 · border v1 · display_encode v5 · export_encode v1 · GpuHistogram v1"] --> wgpu["wgpu 30 + WGSL"]
  wgpu --> metal["Metal：macOS、iOS"]
  wgpu --> dx["DX12 或 Vulkan：Windows"]
  wgpu --> vk["Vulkan：Linux、Android、HarmonyOS"]
  wgpu --> webgpu["WebGPU：桌面浏览器（Chrome / Edge / Safari 26+ / Firefox）"]
```

## 2. 仓库和 crate

| crate / 目录 | 状态 | 内容 | 依赖限制 |
|---|---|---|---|
| `crates/komo-core` | 已有 | 三端共用引擎：编辑状态（`edit` v19 + `ParamSpec`）、流水线接口（`pipeline`）、输入转换（`input_transform` v8：16/8 位整数、线性浮点、ICC/DNG 第 6 章相机色彩、RAW 高光恢复）、胶片环节（`film`：29 款第 4 版胶片包解析与建表、彩负/反转/黑白/电影正片/底片直扫、纸面质感、散射/新光晕/分卷 DIR/富士第 4 层/物理颗粒、色温色调/影调色彩/四通道色调曲线、`StockGallery`、自动测光、灰阶响应查询与 `ModelCache::trim_caches`）、无损构图（`composition` v1：裁剪、比例、旋转、镜像、±45° 水平校正、整数直通与归一化 Lanczos-3 重采样及裁剪模式舞台几何）、胶片日期印记（`date_stamp` v1：真实拍摄时间解析校验、程序化七段电子字形 SDF、自适应右下角布局与线性 Rec.2020 光学曝光合成）、胶片边框（`border` v1：外扩画布 6 组物理样式、40 字形原创解析 SDF 图集与照片确定性指纹）、显示编码（`display_encode` v5）、导出编码（`export_encode` v1 + 自生成 ICC.1:2022）、GPU 实时直方图（`histogram` v1，支持 `image_rect` 裁剪与日期印记排除统计）、胶片流水线（`chain`）、渲染调度（`schedule`）、CIE 数表（`cie`）与密度计响应（`densitometry`） | 仅限宽松许可；严禁依赖界面库、Web 绑定或 `rawler`（`deny-core.toml` 守卫桌面 + iOS + Android + HarmonyOS + `wasm32`） |
| `crates/komo-photo` | 已有（Web W1 抽离） | 开源桌面端与开源 Web 端共用的纯 Rust 字节流常规编解码与元数据层：JPEG/PNG/8 & 16 位 TIFF 解码、ICC 提取、EXIF/GPS 解析与回写、RAW 内嵌 JPEG 预览秒提（`embedded`）、JPEG 95 与 16 位无损 TIFF 导出打包 | 仅限宽松许可，严禁依赖 GPUI 或 `rawler` |
| `crates/komo-raw` | 已有（M3 DNG；M5 6 品牌；W1 `open_bytes`；11-29 分带并行；12-13 富士与 X-Trans） | 开源桌面端与开源 Web 端共用的 RAW 解码层：封装 `rawler 0.8.0`（含 `vendor/rawler-0.8.0` 的 wasm32 CR3 补丁和索尼 ARW 6.0 移植），解码 DNG 与 7 个主流品牌的 RAW（含富士 X-Trans）；自研 ITU-T T.81 无损 JPEG（支持重启标记）、DNG 第 5 章线性化与第 7 章全部 14 种 OpcodeList、自研拜耳与 X-Trans 去马赛克（`demosaic`）、流水线内高光恢复（调引擎 `highlights`）、无状态行带并行接口（`develop`）及无内嵌预览 RAW 的照片条小图（`thumbnail`，按块合并不去马赛克） | 只供开源桌面端与开源 Web 端使用（严禁进 `komo-core` 与闭源移动端）；`rawler`（LGPL-2.1）例外记在 `AGENTS.md` 与 `deny.toml` |
| `crates/komo-desktop` | 已有 | 桌面可执行程序 `Komo`：工业机械仪器风主题与原语（`theme.rs`、`ui/`）、用户设置（`settings.rs`）、品牌与图标资源（`assets.rs`）、暗房编辑器（`editor/`：左胶片工坊、中观片舱、右参数工坊、底照片条、设置弹窗、导出对话框、关于页）、附属文件（`sidecar.rs`）、照片导入封装（`photo/`）、成品分块导出（`export.rs`）、预览与缩略图通道（`preview/`）、7 语本地化（`locales/app.yml`、`locale.rs`）与性能基准（`bench/`） | 工作区许可规则（`deny.toml`，含 3 个 MPL-2.0 与 `rawler` LGPL-2.1 例外） |
| `crates/komo-web-render` | 已有（Web W0–W4） | Web 常驻渲染 WASM（`komo-core` + `komo-photo` + 全屏三角形 WebGPU Blit 上屏 + `GpuHistogram` + 金样图/协议导出），严格零 `rawler` | 工作区许可规则（不含 `rawler`） |
| `crates/komo-web-raw` | 已有（Web W1 + 分带并行） | Web 按需懒加载、用完可 `terminate()` 销毁的 RAW WASM（`komo-raw` + `komo-photo` 的内嵌预览 + `uuid/js`），支持单 Worker、协调 Worker、带 Worker 与照片条缩略图四种用法 | 工作区许可规则（含 `rawler`） |
| `web/` | 已有（Web W1–W4 + D-43 + D-44） | React 19 + TypeScript + Tailwind 3 + Vite 6 前端工程：工业机械仪器风在线暗房、本地目录工作流、Service Worker 离线缓存、构建期 SSG 预渲染 231 个 7 语路由（33 × 7，含 203 个胶片/相纸 SEO 页）与零第三方 CDN 审计脚本 | 前端 npm 依赖仅限宽松许可（`scripts/check-licenses.mjs` 校验） |
| `crates/komo-digitize` | 已有（M3 起） | 开发工具（不进发行版）：读取厂商手册 PDF（含空密码 RC4/AES 解密与 LZW）、自动定标抽线、二层手册自洽校验（`check`）、打包生成第 4 版胶片包（`pack`）与三层整链校验（`chain-check`） | 工作区许可规则 |
| `data/datasheets/` | 已有（41 目录） | 数字化原始数据：37 份胶片/相纸手册 + 4 片 Kodak WRATTEN 2 滤镜的 `recipe.toml`、`digitized.toml`、CSV 与二层校验 `checks.toml`（手册 PDF 不进仓库） | 数据保留所有权利，不随代码 GPL 授权（D-27） |
| `data/films/` | 已有（29 款胶片包） | 手写清单 `stocks.toml` + 工具生成的 29 份第 4 版 `<编号>.toml`（不手改），外壳读出文本交给引擎 | 同上（D-27） |
| `data/validation/` | 已有 | 第三层整链校验结果 `chain.toml`（305 项全过）与 CIE 13.3/224 色样光谱（`cie/`，CC BY-SA 4.0，仅校验不编入产品） | 色样照 D-25 署名 |
| 移动端外壳（iOS / 鸿蒙 / 安卓） | 进行中（独立私有仓） | 独立私有仓库 `komo-mobile`，不进本仓库（D-09、D-38） | — |

### 胶片数据的数字化工具（`crates/komo-digitize`，数据在 `data/datasheets/`）

- 开发工具，不进发行版。自研轻量 PDF 读取器（对象流、FlateDecode/LZWDecode、用户密码为空的 RC4 40/128 位与 AES-128 解密、页面树、路径与文字、简单/Type0 字体、表单 XObject，仅用工作区已有的 `flate2`/`weezl`/`md-5`/`aes`）；位图手册通过 `dump --images` 导出后按网格定标半手工描线。
- 每份手册目录含手写 `recipe.toml`（出处、SHA-256、页号区域、轴定义、`misprints`/`exclude` 纠错与 `[check]` 手册事实）及工具生成的 `digitized.toml` 与 CSV。
- **三层自动化校验（D-10，均纳入 `cargo test`）**：
  1. **叠图比对**：`extract --check` 将读出曲线画回原图生成核对 SVG（不进仓库）；支持 `[[compare]]` 将矢量版数据叠到新版位图逐点比对。
  2. **手册自洽与同系核对（`check` → `data/datasheets/checks.toml`，现 41 份资料 151/151 全过）**：检查单值/单调、中灰 = 三染料 + 最小密度、光谱感光度与特性曲线一致性、同系标称感光度对齐、分层 MTF 40 c/mm 层序、黑白滤镜因数与相纸 ISO R 范围等。
  3. **整链校验（`chain-check` → `data/validation/chain.toml`，现 305/305 全过）**：用引擎 f64 参考实现验证全部正式组合的灰阶中性与暗房调回能力、CIE 13.3/224 色样色相与彩度、天光重建、卷间饱和色区分度、负片 3 尺度 MTF 一致性、每卷成片颗粒（48 μm 圆孔径的强弱与影调、三档倍率、缩小一致性，D-56）、跨品牌颗粒锚点、2383 影院 LAD 与底片直扫暗部防偏置。

---

## 3. 引擎 `komo-core`

### 对外接口

- 外壳创建 `wgpu::Device` 与 `wgpu::Queue` 交给引擎；引擎与外壳的读回或零拷贝上屏在同一设备上完成。
- **输入（`komo_core::input_transform`，规格 v8）**：外壳只负责解码，交出像素纹理（16 位整数 `rgba16uint`、8 位整数 `rgba8uint` 或线性浮点 `rgba16float`/`rgba32float`）与色彩空间说明 `SourceColorSpace`（嵌入 ICC 原样交 `SourceColorSpace::from_icc`，RAW 交未白平衡线性像素 + `CameraColor` 经 `SourceColorSpace::from_camera` 按 DNG 第 6 章换算；RAW 高光恢复由 `komo-raw` 流水线调用引擎 `highlights` 完成，比相机白亮的值用 A 通道存分母）。输入转换完成查表线性化、面积平均缩小（支持图块 `transform_region`）与矩阵转工作空间（原 v7 `halation_stats` 双遍统计已于 2026-12-05 删除，光晕直接复用 `transform` 缩到 ≤ 512 px）。
- **RAW 降噪（`komo_core::raw_denoise::RawDenoiser`，规格 v1，D-55）**：外壳上传完 RAW 的 `rgba16uint` 原图、交给渲染调度之前调用一次 `denoise`，原地写回；噪声参数 `RawNoise` 由 `komo-raw` 从照片量出，没有参数（JPEG、TIFF、LinearRaw 等）就不调用。它不是流水线里的环节，拖动参数时不重跑。原图纹理要有 `raw_denoise::IMAGE_USAGES` 的用途。管线第一次创建要编译着色器，外壳在 RAW 解码的同时就建好。
- **工作空间（D-13）**：线性 Rec.2020 原色、D65 白点，1.0 对应原图白；环节间以 `rgba32float` 传递，保留负数与 > 1.0 高光不裁剪。
- **显示编码（`komo_core::display_encode::DisplayEncoder`，规格 v5）**：将工作空间线性 RGB 转为目标显示原色（`DisplayTarget::Preset(DisplaySpace::Srgb | DisplayP3)` 或 `DisplayTarget::Icc(Box<DisplayProfile>)`，支持 `set_target` 动态切换），执行方案 A 负分量保亮度无抵消收域、裁剪、解析 sRGB 或 4096 项 `u = √c` 反 TRC 查表编码、带 `tile_origin` 的 TPDF 抖动并量化为 8 位（`ChannelOrder::Rgba` 或 `Bgra`）。
- **导出编码（`komo_core::export_encode::ExportEncoder`，规格 v1）**：支持 sRGB、Display P3、Adobe RGB (1998) 与 8 位（`rgba8unorm` + TPDF 抖动）/ 16 位（`rgba16uint` 无抖动就近取整），同样采用方案 A 收域与 `tile_origin`，内置符合 ICC.1:2022 v4.4 的 Matrix-TRC 配置字节生成器 `export_encode::icc_profile`。
- **胶片边框（`komo_core::border::BorderComposer`，规格 v1）**：位于 `PrintStage` 与显示/导出编码之间的线性 Rec.2020 外扩合成环节，独立提供全部 6 款边框（135 双排 8 齿孔片边、120 双 V 缺口与定位圆点片边、Super 16 单排电影齿孔片边、手锉暗房片夹、暗房相纸留白〔3 色纸基 + 可选内黑边〕与 35mm 纸板幻灯片框，可自由组合）；内置 60 KiB 原创 40 字形单通道 SDF 图集（零第三方字体），所有帧号、DX 码与手锉毛边由跨平台确定性照片指纹（`photo_fingerprint_u8`）自动生成。`BorderStyle::None` 时完全绕过零开销；调边框参数时命中线性成片缓存 `FilmedFrameCache` 跳过胶片流水线；分块渲染与 100% 视口落在纯边框区时直接跳过胶片链路；`Scheduler::render_original` 原位切回匹配曝光原图而保持边框与构图静止不动。
- **实时直方图（`komo_core::histogram::GpuHistogram`，规格 v1）**：对显示编码输出的 `rgba8unorm` 纹理执行 GPU 统计，输出 260 个 `u32`（1,040 字节：R/G/B/亮度各 64 档 + 暗部/高光溢出计数），支持 `record_in_rect` 按 `Rendered::image_rect` 只统计照片有效区（过滤纯白/纯黑边框干扰），供全端统一使用。
- **胶片数据与共享元规格**：外壳读出 `data/films/<编号>.toml` 交 `FilmStock::from_toml`（引擎仅读 `format = 4`，D-41 补充六）装入 `FilmLibrary`；查找表只在进程内建、留在 `ModelCache`，不落盘（2026-12-05 删去 Web 端二进制持久化缓存，见 D-42 补充五）；共享 `edit::ParamSpec` 与 `film::StockGallery` 统一三端参数刻度、排序与缩略图派生规则。

### 流水线接口与四条胶片路径（`komo_core::pipeline`、`film`、`chain`）

- **环节与组合**：每个环节实现 `Stage: wgpu::WasmNotSend`（非 WASM 平台严格等价 `Send`，D-42），声明输入/输出纹理格式、`halo` 空间边距、`cache_key` 前缀缓存键、`prepare_global` / `clear_global`（全局低频光晕上下文）与 `release_caches`（显存回收，D-38 补充二）。`Pipeline` 串联环节并按尺寸保留最多两套复用输出纹理（拖动中 / 松手补全，D-40 补充一）。
- **`NegativeStage`（L1–L2 + 光学空间效果，统一固定 135 36.0 mm 物理尺度，D-50）**：
  - 入口先按 `[film] temperature / tint` 做入片前相对 Bradford 色适应（黑白跳过）；
  - L1 查二维 3×65²（富士 4 卷另含第 4 青感层 `.w` 通道，黑白为 5 滤镜拼接一维/二维曝光表）光谱曝光表，节点光谱是对数域张力样条（ℓ = 80 nm，`film::reconstruct`），色域外的颜色负分量逐个截零（D-54）；
  - 光学空间效应：Frieser 像素区间积分指数乳剂散射 + ≤ 512 px 网格圆对称三高斯片基反射光晕（复用输入转换面积平均单张纹理经单段光滑软阈值 `ψ(v)` 与增益 `g(u)` 算出全图低频光晕图，各模式共用，叠回只加溢出，D-43）；
  - L2 冲洗：负片递增 Status M / 反转片递减 Status A 反向反解 + DIR（释放量 = 归一化显影度，层间分卷先验矩阵）与 4096 点前向中性补偿（恒按标称 1.0 后台运行，大面积灰阶严格不变，富士第 4 层耦合红层）。
- **`PrintStage`（四条输出分支 + `[tone]`/`[curve]` + 末尾双尺度结构颗粒）**：
  1. **彩色负片 → 光学相纸 / 电影正片**：L3 33³ 四面体印放表（反射相纸 3200 K 黑体；VISION 2383 采用 UV 截止 3 通道窄带加法印片灯 + LAD 定时）→ `[tone]` 反差/高光/阴影 → L4 冲洗 → L5 65³ 四面体扫描表（2383 含 5400 K 放映 LAD Bradford 白适应）→ 反射相纸的纸面（`Clean/Glossy/Lustre/Matte`，一次乘加，四档共用扫描表）→ `[tone]` Oklab 色彩与色彩深度 → `[curve]` 四通道曲线；
  2. **彩色负片 → 底片直扫（`DirectNegScan`）**：`direct-scan-standard`（$\Gamma = 2.20$）/ `direct-scan-soft`（$\Gamma = 1.75$）窄带透射 + 33³ 参考染料基去串色 + 统一标量缩放与确定性黑点补偿 S 曲线，复用印放曝光/CMY、`[tone]` 与 `[curve]`；
  3. **彩色正片（反转片 `DirectScan`）**：跳过 L3/L4，直查 65³ 透射扫描表（透光片基白 = 1）→ 对数域反差/高光/阴影 → Oklab 色彩与色彩深度 → `[curve]` 四通道曲线（原有的温和 SDR 高光肩部 2026-12-05 撤回，D-39 补充）；
  4. **黑白负片 → 可变反差黑白相纸（`Bw`）**：一维印放曝光 → 阴影/高光 → 32768 点号数表相邻号数插值（Grade 00–5，中灰锁 0.18）→ 纸面（和彩色相纸同一次乘加）→ `RGB` 主曲线，严格逐位 `R = G = B`；
  5. **成片域双尺度结构颗粒（`film/grain.rs` + `film/grain.wgsl`，D-50、D-56、D-57，规格第 19.4 节）**：位于 `PrintStage` 末尾、`CompositionStage` 之前的线性 Rec.2020 域；一个参数 `Off / Weak / Medium / Strong`（底片多放大 √2、2、2√2 倍，默认 `Weak`；1 倍是这款胶卷的现实颗粒）；强弱按 CIE L* 查一张 128 格的影调表 `GrainTone`，它在 CPU 上用 f64 由这一卷的颗粒度和到成片的斜率算出，参考实现和 GPU 用同一张；`PrintStage` 按 `FilmParams` 缓存这张表，拖印放、影调、曲线时重建（单线程中位 0.21 ms），拖负片曝光、平移、分块不重建；`lowbias32` 纯整数哈希驱动细微晶粒 + 阴影粗团簇双尺度（小尺度直接相关核 `grain_direct` / 大尺度连续粗网格预平滑三次 B-样条 `grain_bspline`，`16×16` 隔离工作组共享内存），粗团簇只在阴影占比高，纯黑/纯白归零，黑白严格 `R = G = B`，彩色仅在细尺度叠加受控有机色度；`Off` 档零开销旁路，切颗粒 100% 命中负片缓存，分块与 100% 视口逐像素零接缝。

### 渲染调度与按图块渲染（`komo_core::schedule`，D-15、D-16、D-40）

- **请求控制**：`RequestClock` 为预览、缩略图、导出各路独立发号；`Phase::Interactive`（拖动中）与 `Phase::Settled`（松手补全）配合 `DisplayGate::admit` 保证松手后永不闪出过时帧。
- **渲染尺寸与预算（`render_size` + `RenderBudget`）**：可通过 `Scheduler::set_budget` 按端配置。默认整幅拖动常规预算 `INTERACTIVE_PIXEL_BUDGET = 2560×1600`（命中负片缓存，如拖印放、`[tone]` 5 项、曲线或切颗粒，全分辨率可达 120 Hz）；拖动未命中负片缓存（负片曝光/色温/色调/光晕）时采用 `NEGATIVE_INTERACTIVE_PIXEL_BUDGET = 1536×960`，松手补全全分辨率。
- **按图块渲染与 100% 视口（`render_region` / `render_tiled`）**：
  - 整条流水线按图块走，每块带 `Stage::halo` 边距，读取窗口固定长度不随贴边裁切变（D-15 补充一），复用全部中间纹理；
  - 100% 视口拖动中超预算时按 `25/36` 负片预算（默认 `1280×800`）等比降分辨率、停手补全满分辨率，外壳按 `RenderGeometry::source_rect` 精确落位无抖动（D-40 补充一）；
  - 全分辨率导出默认 `EXPORT_TILE_SIZE = 1024`，块间查 `RequestClock` 支持即时取消。
- **光晕输入统一数据流（D-43，2026-12-05 简化）**：打开照片时复用 `InputTransform::transform` 将原图按面积平均缩至单张 ≤ 512 px `rgba32float` 纹理并由 `Scheduler` 缓存，整幅、100% 视口、拖动降采样与分块导出全模式经 `prepare_global` 共享同一张低频光晕图（缓存键含输入代号、网格尺寸、胶片、负片曝光、色温、色调、黑白滤镜，不含光晕强度，拖光晕直接命中缓存）。
- **显存治理（D-38）**：`Scheduler::release_caches()` 调用 `Pipeline::release_resources()` 与各环节 `Stage::release_caches()` 一键清掉输入缓存、光晕统计、前缀缓存、负片环节的中间纹理与光晕低频图和已上传模型表，下次渲染按需重建且输出逐位不变。

### 无损构图与单张裁剪（`komo_core::composition`，EDIT-01、D-46）

共享层提供[无损构图规格](specs/composition.md) v1 的完整几何、f64 参考与 GPU 重采样实现（`CompositionComposer`）：
- **位置与物理不变性**：置于 `PrintStage` 与 `BorderComposer` / 编码器之间的线性 Rec.2020 工作空间。整条胶片流水线始终在完整未裁原片坐标系及其虚拟缩放网格上按所需区域加 `resample_pad + film_halo` 执行，保证固定 135 物理尺度下的颗粒尺寸与随机位置、全图光晕低频图、边缘邻域及原片指纹 `photo_seed` 严格不受裁剪影响；
- **零开销旁路与双模式采样**：默认完整构图完全绕过零开销；1:1 纯裁剪、90° 旋转与水平镜像走精确整数像素直通（零插值）；±45° 水平校正与缩放亚像素对齐采用归一化可分离 Lanczos-3（6×6）线性重采样；
- **全模式统一契约**：`Scheduler::canvas_layout` 先算构图有效尺寸再套外扩边框；`render` / `render_region` / `render_tiled` / `render_original` 共用同一全局 `CompositionLayout`；`render_crop_preview` 复用未裁线性成片缓存，支持拖动水平校正 60–120 Hz 实时旋转预览；
- **移动端交接**：公开 Rust 接口、坐标换算、分块导出与确定性测试样例集中记录于 [docs/specs/composition-integration.md](specs/composition-integration.md)。

### 印放暗角（VIG-01、D-49）

[四档暗角](specs/vignette.md)以构图后有效图为坐标系，位于已缓存的胶片与构图结果之后。调度器将暗角与日期印记合成一次 GPU 调度，先暗角再印记，不依赖拍摄时间。仅印记开启时仍跳过不相交图块，两项均未生效时不调用合成器。100% 视口和分块导出使用全局像素中心。

### 胶片日期印记（`komo_core::date_stamp`，CAM-04、D-48）

共享层提供[胶片日期印记规格](specs/date-stamp.md) v1 的完整时间解析校验、程序化七段电子字形 SDF、自适应布局与线性 Rec.2020 光学曝光合成实现（`DateStampComposer`）：
- **位置与构图/边框解耦**：位于 `CompositionComposer` 之后、`BorderComposer` 与显示/导出编码之前的线性 Rec.2020 工作空间，锚定最终有效画面（`BorderLayout::image_rect()`）右下方；裁剪、90° 旋转、水平镜像与水平校正后始终正向水平，绝不溢出到边框区；
- **真实拍摄时间输入**：由外壳在 `Scheduler::set_photo` 后经 `Scheduler::set_capture_time(Option<CaptureDateTime>)` 注入照片自身当地墙钟时间（桌面/Web 来自 EXIF `DateTimeOriginal`，移动端来自快门触发瞬间）；引擎绝不读系统时钟，缺失或非法时间时不生成印记；
- **零开销旁路与全链路无缝**：未启用暗角且印记关闭或缺少时间时旁路合成；切换模式命中 `FilmedFrameCache` 跳过胶片流水线；100% 视口与 48 MP 分块导出按整图坐标计算且仅相交图块计算印记；原图对比与裁剪底图隐藏；`GpuHistogram` 自动排除印记包围盒避免污染曝光统计；
- **移动端交接**：公开 Rust 接口、拍摄时间规则、测试向量与 C ABI 建议集中记录于 [docs/specs/date-stamp-integration.md](specs/date-stamp-integration.md)。

### 编辑状态（`komo_core::edit`，现行格式 `format = 19`）

- `EditState` 为纯值结构，分 `[film]`（7 字段：`stock`、`base_exposure`、`exposure`、`temperature`、`tint`、`halation`、`bw_filter`）、`[grain]`（1 字段：`roughness`，默认 `weak`）、`[print]`（8 字段：`paper`、`bw_paper`、`bw_grade`、`surface`、`exposure`、`cyan`、`magenta`、`yellow`）、`[tone]`（5 字段：`contrast`、`highlights`、`shadows`、`saturation`、`color_depth`）、`[curve]`（4 通道控制点：`rgb`、`r`、`g`、`b`）、`[border]`（4 字段：`style`、`width`、`paper_tone`、`inner_black`）、`[composition]`（5 字段：`crop`、`mirror_x`、`quarter_turns`、`straighten_degrees`、`aspect`）与 `[date_stamp]`（1 字段：`mode`）八节，另有顶层 `vignette`（缺省 `off`）；`validate()` 严检有限性与范围，非法报稳定错误码 `edit.invalid_param`。
- `History` 提供无限步撤销/重做（UX-03），仅在松手或离散动作（含构图确认、颗粒与日期印记切换）时 `commit`。
- TOML 读写（`to_toml` / `from_toml`）带 `format = 19` 与 `app = "<版本>"`，支持 v1–v18 自动迁移（v1–v8 经 `migrate_8_to_9` 静默删除旧 `light`/`dir`、旧 `halation × 25`；v1–v9 缺省 `[border]`；v1–v10 缺省 `base_exposure`；v1–v11 缺省 `[curve]`；v1–v12 缺省 `[composition]` 自动取完整原图；v1–v13 缺省 `[date_stamp]` 自动取 `mode = "off"`；v1–v14 缺省 `vignette` 自动取 `off`；v1–v15 经 `migrate_15_to_16` 静默移除旧 `film.frame` 与 `film.grain`，新 `[grain]` 取默认值 `weak`；v1–v16 经 `migrate_16_to_17` 把正好等于旧推荐的相纸换成新推荐，D-54；v1–v17 经 `migrate_17_to_18` 去掉 `[grain] size`、保留档位，D-56；v16–v18 经 `migrate_18_to_19` 把颗粒 `medium`、`strong` 改名为 `weak`、`medium`，放大倍数不变，D-57），遇更高版本号返回 `FileError::NewerFormat` 严禁覆盖；照片级状态（`base_exposure` 与 `composition`）在复制/粘贴风格时自动剥离与保留（`EditState::stripped_for_style_copy` / `apply_style`），而日期印记具体拍摄时间独立于 `EditState` 由照片元数据提供，确保跨照片复制仅传模式不串日期。

### 核心环节与能力总览

| 部件 | 现行实现 | 对应需求 |
|---|---|---|
| 输入转换（`input_transform` v8） | 16/8 位整数 + 线性浮点、ICC/DNG 第 6 章色彩、高光恢复、`transform_region` | IN-01、IN-02、IN-03、SIM-04 |
| 渲染调度（`schedule`） | `RequestClock`、`DisplayGate`、可配置 `RenderBudget`、输入/光晕统计/负片前缀缓存、`render_region`、`render_tiled`、`release_caches` | UX-01、UX-02、UX-05、UX-06、PERF-03 |
| 胶片流水线（`film` + `chain`） | `NegativeStage` + `PrintStage` 四路径（光学印放/底片直扫/反转直扫/黑白暗房）、自动测光（对数梯度加权）、灰阶响应查询（规格第 20.1 节）、`StockGallery` | SIM-01、SIM-02、SIM-03、SIM-04 |
| 胶片数据（`film::stock` v4） | 21 款拍摄胶片与 8 款印放介质 + 2 档内置直扫，历史编号按 D-53 迁移，全量三层校验，保留所有权利 | SIM-05、SIM-06 |
| 胶片边框（`border` v1） | 6 组物理边框外扩合成、原创 40 字形 SDF 图集、确定性照片指纹、原位对比与纯边框块跳过 | SIM-03、UX-01、OUT-01 |
| 显示与导出编码（`display_encode` v5 / `export_encode` v1） | 方案 A 负分量收域、sRGB/Display P3/Adobe RGB/自定义 Matrix-TRC 显示器 ICC、8 位 TPDF 抖动与 16 位无抖动、自生成 ICC.1:2022 | COL-01、OUT-01 |
| GPU 直方图（`histogram` v1） | 8 位纹理 64 档 RGB/亮度统计与暗部/高光溢出（1,040 B 回读，支持 `image_rect` 裁剪统计） | UX-05、WEB-04、D-38 |

### 数值与性能设计约束

- 光谱网格固定 `380–780 nm` 每 `5 nm` 共 `81` 点，CIE 1931 2° 标准观察者（D-25），Status A/M 取 ANSI IT2.18-1996（D-26）。
- 环节间统一 `rgba32float`（避免 f16 量化超金样容差），查找表属模型定义一部分（曝光 3×65²、印放 33³、扫描 65³、黑白号数 32768 点，着色器手动插值不用硬件过滤，D-22）；不用 double-float 技巧（兼容 Metal 快速数学，D-04）。
- CPU 按 f64 建表后转 f32 上传并驻留 `ModelCache`（桌面预览/缩略图/导出共享 `FilmLibrary`；Web 端同样只留在内存，单线程 WASM 冷建最慢一项约 183 ms，在切卷预算 ≤ 250 ms 内，不再持久化到浏览器，D-42 补充五）。
- 颗粒没有常驻纹理显存：噪声由 `lowbias32` 整数哈希当场算，仅需 704 字节 `GrainParams` uniform（其中影调表 512 字节）；`Grain::off()` 走零开销旁路（不分配 `grain_scratch`），左侧胶片缩略图批次置 `Grain::off()`（约 180 px 的小图上颗粒不到 1 个码值）。
- 性能硬底线（D-40）：**60 Hz**（整帧 16.67 ms，引擎 ≤ 14 ms，预览链路 PERF-01 p95 ≤ 16 ms）；**120 Hz**（引擎 ≤ 7 ms，链路 ≤ 8 ms）为高端高刷机型加分项。

---

## 4. 桌面外壳 `komo-desktop`（bin：`Komo`）

### 线程与预览通道（`src/preview/`）

- **界面线程（GPUI）**：负责布局、交互事件、快捷键与 `paint_image` 显示；用 `RequestClock` 发号，未取走请求仅留最新一条。
- **主渲染线程（`preview/renderer.rs`）**：持有 `wgpu::Device`/`Queue`，跑 `chain::scheduler`（`ChannelOrder::Bgra`），经双缓冲轮换 `copy_texture_to_buffer` 读回内存 → 同一次提交里由引擎 `komo_core::histogram::GpuHistogram` 统计整幅帧并读回 1,040 字节更新直方图（和 Web 端同一份实现；整张照片都看得见时，不论倍率都渲染整幅并统计；放大到只看得见一部分时渲染局部、不统计，两端都保留上一次整张照片的直方图） → `DisplayGate::admit` 过滤过时帧 → 包成 `RenderImage` 交界面线程画入画布并 `drop_image` 释放上一帧。
- **缩略图线程（`preview/thumbnails.rs`）**：独立 `Scheduler` 与 `RequestClock`，复用主预览已上传的原图 GPU 纹理（零原图显存拷贝），将颗粒置 0 批量渲染左侧 31 槽胶片/相纸缩略图。
- **导出线程（`src/export.rs`）**：独立 `"komo-export"` 线程复用 `wgpu::Device` 与原图纹理，按 `1024×1024` 分块渲染并原子写出，导出途中不阻塞预览且支持即时取消。

### 编辑器与工业机械仪器风界面（`theme.rs`、`settings.rs`、`ui/`、`editor/`、`presets.rs`、`assets.rs`）

详细视觉规范见 [docs/design/desktop-ui.md](design/desktop-ui.md)（D-44）。以下为现行结构。

> **已落地实施（UX-09 / D-47，2026-12-13）**　[暗房工作台重构](archive/plans/darkroom-workspace.md)由桌面（`Editor` 状态字段）与 Web（`App` 顶层状态）各自在界面层持久管理工具页、折叠态与四页独立滚动位置。切页不提交渲染请求、不写入 `EditState` 或撤销历史；裁剪沿用 EDIT-01 临时模式，确认或取消退出后均完整恢复原面板显隐、工具页、质感展开态、滚动位置与键盘焦点。两端继续复用现有直方图数据（Web 传输层回放最新直方图防切页白屏）、渲染与导出路径。

- **双主题与不透明机身**：内置零饱和哑光金属双主题 **`Komo Instrument Titanium`（默认暗钛深色 `#1A1A1A`）** 与 **`Komo Instrument Silver`（银白浅色 `#E6E5E0`）**，支持跟随系统及顶栏一键快切；窗口使用 `WindowBackgroundAppearance::Opaque` 彻底消除壁纸透色与模糊合成开销；所有面板、凹槽、按键、分隔线复用 `ui/instrument.rs`（`InstrumentSurface`、`InstrumentTier`、`InstrumentStyleExt`、`InstrumentDivider`）；设置持久化至 `<用户目录>/settings.toml`（解析旧版时静默忽略已废弃的 `glass_transparency`）。
- **一体式顶栏（`40 px`）+ 上三面板 + 底照片条（`6 px` 间距，`36 px` 页头）**：
  - **顶栏**：左侧最前为品牌微标（`assets/logo/` 中性暗钛镜腔红晕方案）与字标，其后为三面板折叠按钮（`⌘B` 胶片栏、`⌘⇧B` 照片条、`⌥⌘B` 参数栏）；右侧为打开文件、撤销/重做、**银白/暗钛一键主题快切**、设置弹窗（`⌘,`）与每屏唯一的实心高对比「导出…」主按钮。
  - **左面板：胶片工坊（`280 px`，`editor/stock.rs`）**：顶部 `负片 / 正片 / 黑白` 三个分类标签，相纸跟在负片（`SCAN` / `RA-4`）与黑白（`B&W`）标签下、正片标签无相纸，以 31 槽实时 GPU 缩略图实体卡片展示全部 29 款胶片/相纸 + 2 档底片直扫；彩负切换按 `recommended_paper` 智能跟随（手动点选介质后锁定直至全部复位，D-34 修订）；选中反转片时印放介质区灰显标注「正片直扫」并保留 `EditState.print` 原值（D-39 方案 A）。
  - **中面板：深炭光学观片舱（`preview/pane.rs`）**：阳极氧化深炭外框包裹 100% 不透明中性画布衬底（默认 18% 中灰，可切暗房深炭 / 纯黑，适应模式留 `18 px` 装裱边距，`--bench` 下归 0）；支持 `适应` / `100%` 及**最高 800% 连续自由缩放与任意拖拽平移**；页头左区精简为文件名、按需照片信息 / EXIF 浮层开关与必要提醒，右区聚焦衬底快切、缩放选择、裁剪入口与按住对比「原图」按键（或按住 `\` / `Y` 键锁定对比）；下沿独立 `26 px` 低对比度状态栏展示当前胶片与相纸配方（含手动锁定标识）、EXIF 摘要与有效像素尺寸（`--bench` 下隐藏）；空状态居中欢迎卡含最近打开列表（`recent.txt` 最多 8 条）。独立试条与胶片对比页面已正式移除（D-37）。
  - **右面板：参数工坊（`296 px`，`editor/param.rs`、`ui/slider.rs`、`ui/histogram.rs`、`ui/curve.rs`、`ui/border_preview.rs`）**：页头含拷贝/粘贴参数（保留各自负片曝光与构图）与全部复位；下方为固定四工作页标尺栏（**调整 / 曲线 / 印放 / 边框**，非当前页存在生效修改时亮正红微点；反转片置灰「印放」并自动回落「调整」）；调整与印放页顶部固定 **66 px 深凹槽直方图示波窗**；调整页含曝光与白平衡（曝光全宽、其余横向三列对齐）、影调与色彩、常驻展开的胶片质感（`1366 × 768` 首屏八项基础调整免滚可见）；曲线页提供 `252 px` 近方形四通道示波窗与 0–255 凹槽读数条；印放页含当前相纸工艺铭牌与按工艺动态展示的纸面/曝光/滤色或黑白号数；边框页提供 2 列 7 款矢量缩略图机械卡片及按需子参数。所有滑块统一为纯中性 CNC 深凹槽 + 精密立式推子帽（无渐变滑轨，仅 CMY 与黑白滤镜保留 5.5 px 光学滤片圆点）。
  - **底面板：照片条（`100 px`，`editor/browser.rs`、`editor/filmstrip.rs`）**：左侧 `164 px` 目录控制区 + 右侧横向异步缩略图卡片条（RAW 优先经 `komo-photo::embedded` 秒提内嵌预览，带 `.komo` 参数红点，支持文件/目录拖入与 `←/→` 切图）。
  - **弹窗**：设置弹窗（`editor/settings_page.rs`，`⌘,`）、导出对话框（`editor/export_dialog.rs`，`⌘E`）、「关于」页（`editor/about.rs`，展示版本、GPL-3.0、SIM-06 商标声明、引擎所用公开数据与标准的出处（CIE、ANSI IT2.18），并按 6 组动态列出全部 29 款手册出处）。
- **快捷键**：`⌘O` 打开、`⌘E` 导出、`⌘Z` / `⇧⌘Z`（`Ctrl+Y`）撤销/重做、`⌘⇧C` / `⌘⇧V` 拷贝/粘贴 TOML 参数、`⌘⇧R` 全部复位、`⌘,` 设置、`⌘B` 胶片栏、`⌘⇧B` 照片条、`⌥⌘B` 参数栏、`⌘0` 适应、`⌘1` 切换 100%、`⌘Q` 退出；单键 `\` 按住看原图、`Tab` 沉浸收起左栏+底栏、`←`/`→` 上/下一张。

### 照片导入与成品导出（`src/photo/`、`src/export.rs`，底层复用 `komo-photo` 与 `komo-raw`）

- **常规格式（`komo-photo::decode`，IN-02、IN-03）**：支持 8/16 位无符号整数 RGB（含 Alpha）TIFF、JPEG（`zune-jpeg`）与 8/16 位 PNG；16 位上传 `rgba16uint`、8 位直传 `rgba8uint`（每次 `write_texture` 最多 32 MiB），无嵌入 ICC 按 sRGB 并提示，8 位图提示宽容度有限，嵌入无法解析的 ICC 或超设备 `max_texture_dimension_2d` 时明确报错拒绝。
- **macOS 原生 `.heic`/`.heif`（`src/photo/macos_heic.rs`，仅 `#[cfg(target_os = "macos")]`）**：直接调用系统原生 `ImageIO` / `CoreGraphics` / `CoreFoundation` C 框架（零新增第三方依赖、零 `CoreImage`/Objective-C 桥接），解码 `.heic`/`.heif` 的 SDR 基图（不展开 HDR Gain Map，避免 SDR 暗房高光漂白；HDR 增益图留待 D-02 真 HDR 显示与导出阶段统一接入），单遍应用全部 8 种 EXIF 方向（1–8）；8 位 sRGB 输出 `Rgba8`（sRGB）、8 位广色域输出 `Rgba8`（Display P3）、10 位及以上 HEIC 输出 `Rgba16`（Display P3），目标色彩空间 ICC 交引擎 `SourceColorSpace::from_icc` 解析（D-14），同步提取完整 EXIF/GPS；JPEG / PNG / TIFF / RAW 原封不动走既有路径保证逐位零回归。Windows / Linux / 开源 Web 端不做 HEIC，属系统框架能力差异。
- **DNG 与 7 品牌 RAW（`komo-raw`，IN-01）**：覆盖拜耳 / X-Trans / 线性 DNG 与 Canon（CR2/CR3）、Nikon（NEF/NRW）、Sony（ARW）、Panasonic（RW2）、Olympus/OM（ORF/ORI）、Pentax（PEF）、Fujifilm（RAF）；自研 ITU-T T.81 无损 JPEG（支持重启标记）、DNG 第 5 章线性化、第 7 章全部 14 种 OpcodeList 与拜耳、X-Trans 去马赛克（`docs/specs/demosaic.md`）；流水线顺序为 `解包 → OpcodeList1 → 线性化 → OpcodeList2 → 量噪声参数 → 去马赛克 → OpcodeList3 → 裁切量化 → 引擎高光恢复 → 方向`（D-42 补充三），交出已高光恢复的 RGBA16（A 通道为分母）、`CameraColor`、噪声参数与统一 EXIF；渲染线程上传之后先降噪（`preview/renderer.rs` 的 `set_photo`），再给预览、测光、缩略图和导出用（D-55）；拒收富士老款 SuperCCD、机内缩小非拜耳 RAW、非方形像素与不支持的子格式并提示转线性 DNG。
- **照片条缩略图（`komo-photo::embedded` → `komo_raw::thumbnail_file`）**：先按 TIFF 结构（找不到时扫文件开头）取内嵌 JPEG 或未压缩预览并按文件方向转正；macOS 下 `.heic`/`.heif` 经原生 `CGImageSourceCreateThumbnailAtIndex` 秒提并直接输出 BGRA8；没有内嵌预览的 RAW（安卓手机 Camera2、电影机的 DNG）从原始数据出小图：解包、线性化后按偶数边长的块分颜色求平均（不去马赛克、跳过 OpcodeList3），再走引擎的输入转换、确定性自动测光与 sRGB 显示编码（f64 参考实现），桌面约 80–150 ms 一张，从不触发全图去马赛克；无内嵌预览的 TIFF 不整张解码，优雅退回格式图标。Web 端调同一份 Rust（见第 8 节）。
- **成品导出（`src/export.rs` + `komo-photo::export`，OUT-01）**：调用 `chain::export_scheduler` + `Scheduler::render_tiled`（`1024×1024`），原子写临时文件并改名输出 JPEG 8 位（质量 95，sRGB/Display P3）或 TIFF 16 位（无损 Deflate Fast 档 + 水平预测，sRGB/Display P3/Adobe RGB；档位与体积取舍见 D-36 补充二），嵌入引擎自生成 ICC.1:2022 配置与合并原图 EXIF/GPS（固定 `Orientation = 1`，写入 `Software` 与完整配方 `ImageDescription`）。

### 显示色彩管理（COL-01）

- **macOS**：主窗口开启 `use_display_p3` 将 `CAMetalLayer` 标为 Display P3，引擎显示编码输出 Display P3，两处由 `preview::DISPLAY_SPACE` 统一决定。
- **Windows / Linux（`src/preview/display_icc.rs`）**：Windows 调 `GetDC` + `GetICMProfileW` 读主屏默认 ICC；Linux 优先读 `KOMO_DISPLAY_ICC` 否则运行时 `dlopen("libX11.so.6")` 读根窗口 `_ICC_PROFILE` 原子；交 `DisplayProfile::from_icc`（支持 Matrix-TRC）构建 `DisplayTarget::Icc`。缺失或遇到纯 LUT 配置时退回 sRGB 并记录日志（`log::warn!`，界面提示见路线图 A5）。

### 界面文字与参数附属文件（`src/locale.rs`、`src/sidecar.rs`）

- **多语本地化（UX-08）**：`locales/app.yml`（`rust-i18n` `_version: 2`）集中维护 7 语词条（中、英、韩、俄、德、西、日），界面语言可在设置里手动切换（记在 `settings.toml` 的 `language`），没选过时启动时由 `sys-locale` 匹配系统语言（不匹配时回落简体中文），切换后重建菜单并刷新缓存在控件里的文字；`src/locale/tests.rs` 强检无缺键、无闲置键、占位符一致、省略号规范；同时作为 Web 端多语构建的单一来源之一。
- **用户目录与附属文件（UX-07、D-18、底线 4）**：统一存 `<照片完整名>.komo`，不可写时退回用户目录 `Sidecars/<照片名>.<FNV-1a 64 位路径哈希>.komo`；读时比较修改时间，遇 `NewerFormat` 或损坏文件严禁覆盖并标「参数不会保存」。用户目录统一由 `sidecar::user_dir()` 给出：macOS `~/Library/Application Support/Komo`、Windows `%LocalAppData%\Komo`、Linux `$XDG_DATA_HOME/komo`（默认 `~/.local/share/komo`）。
- **联网与基准**：桌面端唯一联网为 Velopack 自动更新（主源 `https://updates.komocam.com` Cloudflare R2 零追踪静态源，不可达时自动回退 GitHub Releases；设置可关，关闭后零联网，PRV-01、D-08）；性能基准见 `crates/komo-desktop/src/bench/`。

---

## 5. 移动端外壳（独立私有仓库 `komo-mobile`，D-38）

- 位于独立私有仓库 `komo-mobile`，严禁进入本开源仓库（D-09）；内部含跨三端共享 `crates/komo-mobile-ffi`（纯 C ABI）与 `apple/`（iOS SwiftUI 先行）、`android/`、`harmony/`。现在按本地路径引用 `komo-core`，计划改为锁定 commit SHA 的 Git Submodule。
- **跨三端零拷贝上屏**：由原生窗口层句柄（`CAMetalLayer` / `ANativeWindow` / `OHNativeWindow`）直接建 `wgpu::Surface`（Display P3）呈现，零整帧 CPU 读回；直方图调用引擎 `GpuHistogram`（1,040 B 回读）。
- **解码输入**：iOS 经 `CIRAWFilter` 输出扩展线性浮点 `Rgba16Float` 走 `input_transform` v5；HEIC/TIFF/JPEG/PNG 走 `ImageIO` + 原样 ICC；FFI 同时保留 16 位 + `CameraColor` 入口供未来安卓/鸿蒙纯宽松许可解码器接入（上传前调 `recover_highlights`）。
- **显存治理与胶片包**：按机型 GPU 档位调用 `Scheduler::set_budget(RenderBudget)`，收到内存告警或退后台时调用 `Scheduler::release_caches()` 与 `FilmLibrary::trim_caches()`。**公开仓库已有的胶片包移动端不再加密**（可压缩，原样文本交 `FilmStock::from_toml`，D-38 补充）；内部编号跨端一致（`.komo` 互通），App 界面直接用品牌型号，商店元数据不含第三方商标（D-11、D-38 补充三）。

---

## 6. 验证和 CI

- **验证闭环**：每个引擎模块严格走 `规格 → f64 参考 → GPU 逐级对比 → 金样图（33 个文件）`；金样图仅在有意改变输出时用 `cargo update-golden` 重生。
- **当前 `.github/workflows/ci.yml`（推送到 `main` 时自动运行）**：
  - `fmt`：`cargo fmt --all --check`；
  - `licenses`：`cargo-deny@0.22.0` 分别校验工作区 `deny.toml`（含 3 个 MPL-2.0 与 `rawler` LGPL-2.1 例外）与 `deny-core.toml`（零例外、禁界面库、覆盖三端移动与 `wasm32`）；
  - `check`：三平台矩阵（Linux lavapipe / Windows WARP / macOS Metal）跑 `KOMO_REQUIRE_GPU=1` 的 `clippy -D warnings`、全量 `cargo test --workspace --all-features` 与 `komo-desktop` 构建。
- **还没进 CI 的（路线图 A1）**：`aarch64-apple-ios` 引擎 clippy、`wasm32-unknown-unknown` 双 WASM 构建、`web/` 类型检查 / SSG 构建 / npm 宽松许可检查 / 零外链审计与冒烟测试。
- **性能验收**：CI 软件渲染仅验正确性；性能靠真机基准测试，记录归档于 [docs/measurements/README.md](measurements/README.md)。

---

## 7. 依赖与工具链

- Rust `1.100.0`（`rust-toolchain.toml`），Edition 2024，`Cargo.lock` 入仓；开发配置对第三方依赖与 `komo-core`/`raw`/`photo`/`digitize`/`web-raw` 开启 `opt-level = 2` 兼顾编译与运行速度；Web 另有 `[profile.wasm-release]`（LTO + 剥离调试信息）。
- **`vendor/`（29 个本地包，经根 `Cargo.toml` `[patch.crates-io]` 使用，详见 [vendor/README.md](../vendor/README.md)）**：
  - GPUI 系 28 个原样锁定包（`gpui-kit =0.10.0`、`gpui-pre 0.3.12` 及子 crate），防单维护者供应链风险，严禁手改；
  - `vendor/rawler-0.8.0`（LGPL-2.1，仅限开源 `komo-raw`）：对 `crx/decoder.rs` 的 `Instant::now()` 调试计时加 2 行 `#[cfg(not(target_arch = "wasm32"))]` 修通 Web 端 Canon CR3 解码（D-42 补充），并从上游 PR #825 移植索尼 ARW 6.0 解码；上游发版包含两者后切回 crates.io 原包。
- **核心宽松依赖**：`wgpu 30.0.2`、`serde 1.0.229`、`serde_json 1.0.154`、`toml 1.2.2`、`image 0.25.10`（仅 `jpeg`/`png`）、`png 0.18.1`、`tiff 0.11.3`（`deflate`/`lzw`）、`rust-i18n 4.2.4`、`sys-locale 0.3.2`、`rayon 1.12.0`、`flate2`/`weezl`/`sha2`/`base64`/`md-5`/`aes`（`komo-digitize`）。CIE 1931 2°、D55、D65 数表统一位于 `crates/komo-core/src/cie/`（照 D-25 署名）。
- **Web 前端依赖（`web/package.json`，`pnpm` 锁文件入仓）**：React 19、TypeScript 5.8、Tailwind CSS 3.4、Vite 6.3、`lucide-react`（ISC），85/85 npm 传递依赖经 `check:licenses` 验证 100% 宽松许可；WASM 工具链锁定 `wasm-bindgen-cli` 与 `wasm-opt`。

---

## 8. Web 端外壳（已有：W0–W4 + RAW 分带 + D-43 + D-44；待办 W5）

- **双独立 WASM + 多 Worker 架构**：
  - **常驻 `Render Worker`（`komo-web-render.wasm`，Brotli 实测 `~898 KiB`（2026-12-05），零 `rawler`）**：封装 `komo-core`、`komo-photo` 与全屏三角形 WebGPU Blit Render Pass，通过 `OffscreenCanvas` 建 `wgpu::Surface`（支持 `SurfaceColorSpace::DisplayP3` 与 `source_rect` 硬件落位）零拷贝上屏，每帧经 `GpuHistogram` 异步回读 1,040 B；画布始终铺满观片舱，`render_frame` 按 `适应` / `100%` / 自由倍率（最高 800%）与平移落位，规则与桌面预览一致（≥95% 走 `render_region` 1:1 局部渲染；更小时整幅渲染，拖动/捏合中照片与参数不变就复用上一帧整幅结果只做 Blit 变换，停手按实际显示尺寸补全），画面外衬底色由外壳按页面衬底设定（`set_stage_backdrop`）；不支持 Worker 内 `OffscreenCanvas` 时经 `EngineTransport` 无缝退回主线程同份 WASM；不支持 WebGPU 时展示本地 CC0 对比拉杆画廊与桌面下载引导（绝不写 WebGL2 副本，D-04）。监听 `device.lost` 自动重建恢复照片与历史栈，页面隐藏时释放显存缓存。
  - **按需懒加载 `RAW Worker` 与多 Worker 分带池（`komo-web-raw.wasm`，Brotli 实测 `~1.12 MiB`，D-42 补充三）**：打开常规图零下载（照片条里有 RAW / TIFF 时由缩略图 Worker 按需加载，见下条）；打开 DNG/RAW 先 `< 50 ms` 抽出内嵌 JPEG 预览上屏，再由 `RawDecodePool` 主线程一次编译 `WebAssembly.Module` 分发给 **1 个协调 Worker + 至多 6 个带 Worker**（≤8 GB 内存且 ≥40 MP 降为 4 带；<2 MP / LinearRaw / OpcodeList3 里有几何校正等非逐点操作的走单 Worker，空的或只有暗角校正的 OpcodeList3 也分带（2026-12-04），门槛 2026-12-02 按实测由 8 MP 下调；任一带异常自动终止并退回单 Worker 重解），各带并行跑去马赛克 → 裁切量化 → 两道统计汇合 → 高光恢复 → 转向，分块写入待提交纹理，到齐后由 Render Worker 降噪再装入（`commit_raw_photo`，噪声参数随元数据传来，D-55），用完即 `terminate()` 100% 归还峰值线性内存且不依赖 `SharedArrayBuffer` / COOP-COEP。M1 Pro Chrome 解 61 MP ARW 约 `2.06–2.43 s`、6 MP NEF 约 `0.33–0.36 s`，且与单 Worker 逐位相同。真 RAW 装入时由 Render Worker 把屏幕上的内嵌预览存成画布同尺寸快照，`180 ms` 淡入替换（淡入中无新渲染的帧只调 `present_fade` 重画 Blit，不跑流水线）；左下角打开 / 解码提示超过 `800 ms` 才出现。
  - **照片条缩略图（`RawThumbnailer`，2026-12-04）**：JPEG / PNG / WebP 由浏览器 `createImageBitmap` 解（自动按 EXIF 转正）；RAW、DNG、TIFF 交给一个独立的缩略图 RAW Worker（与解码池共用编译好的模块，切图不打断它，逐张排队，闲置 4 s 即 `terminate()`），调 `komo-web-raw` 的 `filmstrip_thumbnail`，与桌面同一条规则：先取内嵌预览（按文件结构找、按方向转正），没有的 RAW 从原始数据出小图（M1 Pro Chrome 约 0.3–0.4 s 一张，有内嵌预览的 13–56 ms），无内嵌预览的 TIFF 不整张解码、退回格式图标（避免 `komo-web-raw.wasm` 携带整套 TIFF 解码器与大内存解压）。原先主线程只扫文件前 4 MiB 找 JPEG 的 JS 实现已删：它不读方向（竖拍横置），也取不到文件后部的预览（理光 GR）。
- **本地持久化与工作流**：
  - 查找表不落盘：切卷时在 Render Worker 里单线程冷建（M1 Pro 最慢一项约 183 ms），胶片工坊缩略图逐张出图、每张之后给主图让路，拖动期间整批暂停；和桌面一样，每次提交参数（松手、撤销、重做）后取消旧批次、按撤销历史里记下的参数整批重渲，旧图留到新图到达（2026-12-05 删去 OPFS / IndexedDB 查找表缓存，D-42 补充五）；
  - 外观/暗房/导出设置存 `localStorage`，回退 sidecar 存 `IndexedDB`；Chrome/Edge 支持 `showDirectoryPicker({ mode: 'readwrite' })` 像桌面一样直接旁写 `<完整名>.komo`（遵守 D-18），导出优先 `showSaveFilePicker()` 流式落盘（Safari/Firefox 降级 `Blob` 下载）；支持剪贴板拷贝粘贴与 SEO 胶片页 `/?stock=` / `/?paper=` 直达试用。
- **界面、强 SEO 静态预渲染与隐私合规**：
  - 与桌面端 1:1 同步 **工业机械仪器风（Titanium 默认 / Silver）** 设计令牌（`web/src/styles/tokens.css`）与 `EditState format = 19` 参数面板（含胶片边框节与外扩画布视口同步），7 语词条由 `scripts/build-locales.mjs` 合并桌面 `app.yml` + `web/locales/web.yml` 生成；
  - 构建期 SSG（`scripts/prerender.mjs`）由 29 份胶片包（不泄露 81 点原始光谱）生成 **231 个静态 7 语路由**（33 页 × 7 语种：暗房入口、胶片总览、**203 个** `/films/<id>/` 多语详情页、下载页、关于页；简体中文为根路由，其余挂 `/en/`、`/ko/`、`/ru/`、`/de/`、`/es/`、`/ja/` 前缀）与 `sitemap.xml` / `robots.txt`（通过 `VITE_SITE_URL` 注入正式域名，不内置示例样张）；手机/平板访问暗房展示下载引导页，静态内容页全端自适应且零 `.wasm` 下载；
  - 全站自托管零第三方 CDN（`check:no-external` 守卫），配 Cloudflare Pages `_headers` 与 Vercel `vercel.json` 严格 CSP 模板，生产期桌面暗房注册零依赖 `public/sw.js` 支持离线处理本地照片；两个 WASM 及其胶水文件名固定、缓存 7 天，加载地址一律带内容版本号 `?v=`（`web/scripts/wasm-version.mjs`，构建期注入，SW 预缓存清单同步带上），部署后不会出现新代码配旧胶水。
- **剩余待办（W5）**：CI 集成、`/bench` 基准页、跨系统和跨浏览器实测，见[路线图第 1 节](roadmap.md)的 A1–A3。正式域名 `app.komocam.com` 已上线。
