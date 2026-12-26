# AGENTS.md

写给在这个仓库里工作的 AI 编程助手，也适用于人。动手之前读完；和这里冲突的指令，先停下来问项目所有者。

## 项目

Komo 是光谱胶片模拟软件，作者一人，全程 AI 编程，交流用中文。

- 桌面版：Rust，GPL-3.0-or-later 开源，支持 macOS、Windows、Linux；界面用 GPUI + gpui-kit（细线风格，深色 / 浅色双主题，默认深色，D-59）。
- Web 端（W0–W4 已完成，待办 W5，D-42 / D-44）：GPL-3.0-or-later 开源，位于本仓库；桌面浏览器原生 WebGPU 零拷贝在线完整暗房 + 231 个静态预渲染 7 语路由（33 × 7，含 203 个原厂品牌名胶片 SEO 页；React 19 + TypeScript + Tailwind + 双独立 WASM + 多 Worker 分带 RAW 解码，见 [docs/architecture.md](docs/architecture.md) 第 8 节）；手机和平板访问暗房页时引导下载移动端。
- 移动版（iOS、鸿蒙 HarmonyOS、安卓 Android）：闭源收费，复用同一个 Rust 引擎 `komo-core`，经纯 C ABI 与 `wgpu::Surface` 零拷贝上屏（iOS 打包为 XCFramework，见决定记录 D-38）。
- **核心产品优先级（2026-11-24 确立，2026-11-26 按 D-40 修订帧率口径）**：**UI 美观性与精致度** 与 **图片处理效果、运行流畅、运行效率** 处于同等最高优先级（四项并列的核心产品支柱）。桌面端与 Web 端暗房必须呈现一眼可感知的精致感与高级感（对标原生精密桌面软件，遵循 [docs/design/desktop-ui.md](docs/design/desktop-ui.md)），绝不接受粗糙、简陋的“能用就行”式界面；同时所有视觉打磨都不得以牺牲 60 Hz 预览跟手度（硬底线，高端高刷机型追求 120 Hz 加分体验，见 D-40）和渲染效率为代价。
- **桌面端与 Web 端平行同步开发（2026-12-01 项目所有者定）**：两端在产品功能层面必须保持一致，**功能、产品操作逻辑、UI 设计风格**三方面都要对齐。改动其中一端的功能、交互流程或界面时，在同一轮工作里把另一端同步做完（同一次提交，或紧接着的提交），不留“先做一端、另一端以后再补”的差异。
  - 允许不同的只有平台特有的部分，例如 Web 端的“下载客户端”入口、两端访问文件 / 文件夹的方式不同，以及类似的、由平台能力决定的差异；这类差异要在相关文档里写明。
  - 除此之外的任何不一致，都要项目所有者主动允许才行。拿不准某项差异算不算平台特有的，先停下来问。
- 仓库分工（2026-11-21 定，2026-11-25 扩展至三端移动，2026-11-28 纳入开源 Web 端，D-09 / D-38 / D-42）：本仓库放 Rust 引擎、开源桌面版与开源 Web 端，GitHub 远端为 `xdbytes/komo`（三平台 CI 已启动，是否推送与发版仍须项目所有者同意）；移动版全部放在独立的单一私有仓库 `komo-mobile`。**iOS / 鸿蒙 / 安卓的界面代码、移动端 FFI 封装、加密密钥、签名和商店配置一律不放进本仓库。**

| 目录 | 内容 |
|---|---|
| `crates/komo-core` | 胶片引擎，桌面版、Web 端与移动版（iOS / 鸿蒙 / 安卓）共用（含编辑状态 `edit` v19、流水线接口 `pipeline`、输入转换 `input_transform` v8（16/8 位整数、线性浮点、ICC 与 DNG 相机色彩换算、RAW 高光恢复）、胶片环节 `film`（L1–L5、光谱重建 `film::reconstruct`、彩负 / 反转 / 黑白 `film::bw` / 底片直扫 `direct_scan`、纸面质感、29 款第 4 版胶片包、建表与 `ModelCache::trim_caches`、物理颗粒（像素相关核，所有胶片同一套，强弱只看成片明度，D-57、D-58）、新光晕与 D-43 基础调参、`StockGallery`）、RAW 降噪 `raw_denoise` v1（打开时做一次，D-55）、显示编码 `display_encode` v5、导出编码 `export_encode` v1、GPU 实时直方图 `histogram` v1、胶片流水线 `chain`、渲染调度 `schedule`、CIE 数表 `cie`、密度计响应 `densitometry`） |
| `crates/komo-core/testdata/golden/` | 金样图（33 个文件） |
| `crates/komo-photo` | 开源桌面端与开源 Web 端共用的纯 Rust 常规编解码与元数据层（8/16 位 TIFF/JPEG/PNG、ICC/EXIF、RAW 内嵌预览秒提、JPEG 95 / 16 位无损 TIFF 导出打包，严禁含 `rawler`） |
| `crates/komo-raw` | 开源桌面端与开源 Web 端共用的 RAW 解码：包装 rawler（LGPL-2.1，只有它能依赖 rawler，严禁进 `komo-core` 与闭源移动端），DNG 的无损 JPEG 解压、线性化和 OpcodeList，以及拜耳去马赛克自己写；流水线里调引擎做高光恢复（裁切量化 → 高光恢复 → 转向），切带之前量出噪声参数，噪声表由它的测试标定（`noise`，D-55）；去马赛克之后的一串可按行带分给多个 Worker、结果逐位相同（`develop`，D-42 补充三）；没有内嵌预览的 RAW 按块合并出照片条小图（`thumbnail`） |
| `crates/komo-desktop` | 桌面版可执行程序 `Komo`：主题与公用组件（`src/theme.rs`、`src/ui/`）、用户通用设置（`src/settings.rs`）、图标与品牌资源（`src/assets.rs`）、暗房界面（左胶片栏、中照片区、右参数栏、底照片条/目录浏览、设置/导出/关于弹窗，`src/editor/`）、照片导入封装（`src/photo/`）、成品分块导出（`src/export.rs`）、参数附属文件（`src/sidecar.rs`）和预览通道（`src/preview/`） |
| `crates/komo-web-render` / `crates/komo-web-raw` / `web/` | 开源 Web 端（W0–W4 已完成，待办 W5）：常驻渲染 WASM（零 `rawler`）、按需懒加载/可销毁多 Worker 分带 RAW WASM 与 React 19 / TypeScript / Tailwind + SSG 静态站点前端工程 |
| `crates/komo-digitize` | 开发工具（不进发行版）：从厂商数据手册的 PDF 读出胶片曲线，做数据的第二层校验（`check`）和整条链路的第三层校验（`chain-check`），生成胶片包（`pack`） |
| `data/datasheets/` | 数字化的胶片数据（41 目录 = 37 手册 + 4 滤镜）：每份手册的配方、读出的 CSV 和清单（手册 PDF 不进仓库），第二层校验的结果 `checks.toml`（151 项） |
| `data/films/` | 胶片包：手写的 `stocks.toml` 和由它生成的 29 份第 4 版 `<编号>.toml`（不手改），外壳读出来交给引擎 |
| `data/validation/` | 第三层校验：整条链路的结果 `chain.toml`（284 项，由 `komo-digitize chain-check` 生成），CIE 的色样光谱（`cie/`，CC BY-SA 4.0） |
| `assets/logo/` | logo（圆头 KOMO 横排字标，末尾的 O 是光谱彩环；彩环不单独使用）和三平台应用图标（SVG 由 `gen.py`、光栅图由 `raster.py` 生成，都不手改；`variants/` 是历史归档） |
| `docs/` | 规范化项目文档（入口见 [docs/README.md](docs/README.md)，含开发历程、需求、路线图、架构、决定、设计规范、12 份引擎规格、测量基线与历史计划归档） |
| `audits/` | 历史独立审计报告（11 份） |
| `.github/workflows/` | 三平台 CI |
| `deny.toml`、`deny-core.toml` | 许可证检查（cargo-deny），对应底线 3 |
| `vendor/` | 28 个原样 GPUI 系依赖源码 + `rawler-0.8.0` 最小补丁（wasm32 CR3 补丁 + 上游 PR #825 Sony ARW6 移植；不要手改 GPUI 源码，见 [vendor/README.md](vendor/README.md)） |
| `.claude/skills/` | gpui-kit 自带的编码规范和设计规范（不要手改） |

## 先读的文档

动手之前，先读和任务有关的文档：

| 文档 | 内容 |
|---|---|
| [docs/README.md](docs/README.md) | 文档总索引、真相源分工与当前系统版本速查 |
| [docs/development-history.md](docs/development-history.md) | 完整开发历程（M1→M5→扩容→画质→Web→基础调参→UI 重构）与格式版本演进 |
| [docs/product/requirements.md](docs/product/requirements.md) | 产品需求（已确认，开发的核心指南）：要做什么、产品边界，需求编号和验收标准 |
| [docs/roadmap.md](docs/roadmap.md) | 1.0 发布前的主线待办、引擎重开条件和 1.0 之后的需求池 |
| [docs/architecture.md](docs/architecture.md) | 分层、接口、数据流（7 个 crate + `web/` + 移动私有仓边界） |
| [docs/decisions.md](docs/decisions.md) | 关键决定记录 `D-01`–`D-58`（文首附主题速查表）及重新考虑条件 |
| [docs/design/design-system.md](docs/design/design-system.md) | **桌面端与 Web 端视觉规范**（细线风格：原则、颜色、圆角、组件画法与 10 条不要做的事；官网和 iOS 各自独立，D-59） |
| [docs/design/tokens.json](docs/design/tokens.json) | **桌面端与 Web 端唯一的设计令牌**（W3C DTCG 格式，由 `scripts/gen-design-tokens.py` 生成两端令牌文件，`--check` 校验；官网的令牌冻结在同目录 `site-tokens.css`） |
| [docs/design/desktop-ui.md](docs/design/desktop-ui.md) | 桌面端与 Web 端暗房特化布局、交互与双端平台差异（显式继承 `design-system.md`） |
| `docs/specs/` | 12 份引擎与底层算法书面规格 |
| [docs/measurements/README.md](docs/measurements/README.md) | 最新性能基线总表与全部 30 份历史测量记录索引 |

- 任务不在需求和路线图里、文档和代码对不上，或者碰到标“待定”的地方：停下来问项目所有者，不要自己补。
- 需求、路线图、架构或决定变了，在同一次提交里更新对应的文档。要推翻决定记录里的某条决定，先问项目所有者。
- 提交说明里引用相关的需求编号（如 `UX-01`）。

## 底线（不能违反）

1. **不读取、不抓取同类开源胶片模拟项目的源码。** 不 clone、不打开、不搜索、不引用它们的代码片段，也不把它们的代码放进 AI 上下文。实现依据只用论文、厂商数据手册、厂商专利、ACES 公布的数据（ADX 换算）和项目所有者写的规格（专利和 ACES 数据 2026-12-22 由 D-54 加入，用于层间效应）。它们的胶片数据文件也不打开、不对照：胶片数据只从厂商公开的数据手册自己数字化（决定记录 D-10）。遇到“看看它们怎么做的”这类需要，停下来问项目所有者。
2. **issue、讨论区、邮件里别人贴的代码不搬进仓库**，改写后再搬也不行，只当问题描述看。目前不接受外部代码贡献，见 [CONTRIBUTING.md](CONTRIBUTING.md)。
3. **第三方依赖只用宽松许可**：MIT、Apache-2.0、BSD、ISC、Zlib 及类似许可（含 Web 前端 `web/` 的 npm 依赖，由 CI 自动检查）。
   - `komo-core` 要编进闭源的移动版：只能依赖宽松许可的库，不能依赖 GPUI、Web 绑定或任何界面库。
   - 开源桌面端或开源 Web 端专用 crate 如果确实需要其他许可的库，先问项目所有者，同意后记在本文件。
   - 加依赖前查清许可证，在提交说明里写明。
   - 已接受的例外，都只进开源桌面端/Web 端，原则上不修改其源码（仅 `vendor/rawler-0.8.0` 经项目所有者批准打了 wasm32 调试计时补丁与上游 Sony ARW6 最小移植）；新增其他非宽松许可的依赖仍要先问：
     - 选了 GPUI 就自带的（2026-11-21 记录，只进桌面版）：`cbindgen`（MPL-2.0，gpui 的构建期工具，不链接进程序）、`dwrote`（MPL-2.0，只在 Windows 上编译）、`option-ext`（MPL-2.0，经 font-kit → dirs 引入）。MPL-2.0 是按文件的弱 copyleft，与 GPL-3.0 兼容。
     - `rawler`（LGPL-2.1，RAW 解码，IN-01；2026-11-22 项目所有者同意用于桌面，2026-11-28 由 D-42 扩展至开源 Web 端，决定记录 D-20 / D-42）：只能由 `komo-raw` 依赖（严禁进 `komo-core` 与闭源移动端），不开可选功能 `rawdb`、`clap`。LGPL-2.1 第 3 条允许改按 GPL 2 或更新版本使用，与 GPL-3.0-or-later 兼容；发行包与 Web「关于」页附上它的许可证文本。2026-11-28 经项目所有者批准，在 `vendor/rawler-0.8.0` 通过 `[patch.crates-io]` 对 `crx/decoder.rs` 的 `Instant::now()` 调试计时加 `#[cfg(not(target_arch = "wasm32"))]` 跳过以修通 Web 端 Canon CR3 解码；2026-12-13 经项目所有者批准，从上游 `dnglab/dnglab` PR #825（提交 `41cc1e012222`）最小移植 Sony ARW 6.0 解码器以支持索尼 A7M5（`ILCE-7M5`）等新机型，零新增依赖（详见 `vendor/README.md`）。
   - CI 用 cargo-deny 自动检查：`deny.toml` 管整个工作区（含上面 4 个例外），`deny-core.toml` 单独管 `komo-core`（没有例外，并禁止 gpui 系 crate）。经项目所有者同意的新例外，同时记在本文件和 `deny.toml`。
4. **用户设置、预设、缓存只写用户目录，不写程序所在目录。** macOS 用 `~/Library/Application Support/Komo`，Windows 统一用 `%LocalAppData%\Komo`，Linux 用 XDG 目录（`$XDG_DATA_HOME/komo`，默认 `~/.local/share/komo`）。基准测试之类开发工具的输出写到命令行指定的位置。

## 工程与算法原则（2026-12-05 项目所有者定）

1. **遵循第一性原理，拒绝“补丁叠补丁”**：
   - 从物理本质、输入信息的真实边界与现有原语出发设计方案；能复用已有环节（如直接复用 `InputTransform::transform` 面积平均）解决的，绝不另起炉灶造新子系统、新管线入口或新数据格式。
   - **一旦发现模型或统计拟合超出适用前提、需要靠打补丁挽救（例如加颜色遮罩救特定色相、按单款胶片挖窗口做局部多项式修平、在分段函数上再接一段曲线），立即停下来审视前提并果断撤回或化简**，绝不叠遮罩、凑分段、开特例去“死磕公式”。
   - 数学映射优先采用参数最少、物理单调且全局光滑的单一闭式，不拼凑多常数、多拐点的分段函数。
2. **禁止过度开发，代码精简是一等公民**：
   - 每一行代码、每一个着色器入口、每一张中间纹理、每一个配置字段都是长期维护成本。不为低频边缘情况膨胀核心链路与包体积（例如不为无内嵌预览的大图硬解全图去凑缩略图；未决定落地的原型与探索报告放本地 `bench-out/`，不进仓库）。
   - **不惧删改既有代码与重刷金样图**：只要能用显著更少的代码达到同等或更干净的效果，就果断删掉旧包袱并按规矩更新规格与金样图，不要因为怕动旧代码而在外围绕弯叠加复杂度。
3. **禁止过度优化，优化必须“提升可观”且“干净高效”**：
   - 先量真实端到端瓶颈，对照预算（60 Hz 硬底线 p95 ≤ 16 ms / 引擎 ≤ 14 ms、切卷一次性预算 ≤ 250 ms，见 D-40）判断要不要动；预算内余量充足的路径不做投机性微优化。
   - **任何优化都必须有可观的实测收益，且实现代价低、结构干净**。凡是收益微弱（如每帧仅省零点几到一两毫秒，或只省非每帧的一次性冷路径耗时），却伴随以下任一代价的，**一律禁止**：
     - 破坏全端单一实现（如拆出原生端与 `wasm32` 两套着色器或双路径分叉）；
     - 关闭安全默认项、靠人工注释维持脆弱不变量（如关掉 `zero_initialize_workgroup_memory` 赌全体线程先写后读）；
     - 为次要效应引入成百上千行复杂管线、多遍归约或额外常驻显存。
   - 拿不准某项新增设计或优化的“收益 / 复杂度比”是否值得时，先列出量化收益与代码代价，停下来问项目所有者，不要擅自铺开写几百行代码。

## 依赖和工具链

- 工具链锁定在 `rust-toolchain.toml`；`Cargo.lock` 提交进仓库。
- `gpui-kit` 用 `=` 锁死精确版本，它自己再用 `=` 锁死 `gpui-pre` 快照。这些 crate（gpui-kit、gpui-pre、gpui-fast）在 crates.io 上都只有一个所有者（huacnlee），所以：
  - 这批 crate（28 个）的源码原样放在 `vendor/`，经根目录 `Cargo.toml` 的 `[patch.crates-io]` 使用，构建不再从 crates.io 下载它们。**不要手改 `vendor/` 里的文件。** 来源、校验和、升级步骤见 [vendor/README.md](vendor/README.md)。其余依赖来自 crates.io，由 `Cargo.lock` 的校验和锁定。
  - 不要顺手 `cargo update`。升级 gpui-kit 要成套地做（gpui-kit、gpui-pre 及其 `gpui-pre-*` 子 crate 一起，连同 `vendor/` 和 `.claude/skills/`），升级后重跑预览基准测试，和 `docs/measurements/` 里的记录对比，再合并。
- GPU 管线统一用 wgpu + WGSL；wgpu 和 gpui 在 Linux 上用的保持同一个大版本，避免编两份。
- 预览走 GPUI 的图片通道：不用 gpui-fast，不做窗口叠放（D-02）。现在的预览是 8 位 SDR；开工做 HDR 时先按 D-02 重新评估预览通道。

## 架构约定

- 引擎只有一份，桌面、Web 和移动端共用。平台相关的只有界面、RAW 解码和上屏方式。
- **每个处理环节只能有一份实现，就是 `komo-core` 里经过验证的那份。** 外壳（桌面版、Web 端、移动版）不得自带引擎环节的副本，照抄、改写、简化或“临时”的都不行（Web 端亦不得另写 WebGL2/GLSL 副本，D-42）；需要哪个环节就调用 `komo-core`，接口不够用就先改引擎（连同规格和测试）。例如桌面预览的显示编码直接用 `komo_core::display_encode::DisplayEncoder`（`ChannelOrder::Bgra`）。
- 引擎用调用方创建的 `wgpu::Device` 渲染，结果以一张 wgpu 纹理交出。读回 CPU 只在桌面侧做；iOS 直接把纹理交给 MTKView。
- 桌面预览通道在 `crates/komo-desktop/src/preview/`：渲染线程用引擎的渲染调度（`komo_core::chain::scheduler`，`ChannelOrder::Bgra`）跑流水线，编成 8 位、BGRA 字节顺序（显示色彩空间由 `preview::DISPLAY_SPACE` 定：macOS 是 Display P3，主窗口图层也标成 Display P3）→ `copy_texture_to_buffer` 读回（两块缓冲轮换，在下一次 `Scheduler::step` 之前提交）→ `DisplayGate::admit` 判定还要不要显示 → `RenderImage` → GPUI `paint_image` → 上一帧 `drop_image`。请求序号用引擎的 `RequestClock`，桌面不另写一套。每个新的 `RenderImage` 都有新的 `ImageId`，换帧时必须 `drop_image`，否则图集会一直涨。
- 每个引擎模块先有书面规格和 f64 的 CPU 参考实现，GPU 版本逐级和它对比，误差阈值写进测试，再固定金样图。照第一个模块的结构写：
  - 规格 `docs/specs/<模块>.md`：公式、每一级的误差要求和依据、实测值。**胶片模型的公式只来自项目所有者写的规格、论文、厂商数据手册、厂商专利和 ACES 公布的数据（D-54），不要自己发明。**
  - 代码 `crates/komo-core/src/<模块>/`：`reference.rs`（f64 参考，规格的可执行版本）、`.wgsl` + `gpu.rs`（GPU 版本）、`tests.rs`（逐级对比和金样图）。三处的函数名和规格的小节对应。范例是 `display_encode`。
  - 逐级对比：测试专用的着色器入口（`probe.wgsl`，只在测试里编译）把每一级的中间结果读回，和参考比；最后一级用正式管线。阈值写成常量，和规格表格一致；测试打印实测值和阈值。
  - Metal 后端默认开着快速数学，各后端超越函数的精度也不同：浮点级只能要求误差在阈值内；纯整数运算（例如哈希噪声）要求逐位相同。
  - 金样图由 f64 参考生成，CPU 和 GPU 都和它带容差比对。**只有有意改变输出时**才运行 `cargo update-golden` 重新生成，并在提交说明里写明原因。
  - 测试 GPU 按 wgpu 的环境变量挑（`WGPU_BACKEND`、`WGPU_ADAPTER_NAME`）；没有 GPU 时 GPU 测试跳过，设 `KOMO_REQUIRE_GPU=1` 改为失败（CI 都设了）。

## 写代码

- 注释、文档用中文；标识符用英文。
- 界面文字 7 语本地化（中、英、韩、俄、德、西、日，UX-08）：集中放在 `crates/komo-desktop/locales/app.yml`（rust-i18n 的 YAML，同一键下各语种写在一起；Web 端专有词条在 `web/locales/web.yml`），代码里用 `t!` 取，不写死在代码里。写法规矩见架构第 4 节“界面文字”，`src/locale/tests.rs` 与 `web/scripts/build-locales.mjs` 会查缺的键和占位符。日志和基准测试之类开发工具的输出不算界面文字，仍用中文。
- GPUI / gpui-kit 的写法遵循 gpui-kit 自带的规范，已原样放在仓库里（v0.10.0，和 `vendor/` 同一版本）：
  - 编码规范：`.claude/skills/gpui-kit/`
  - 设计规范：`.claude/skills/gpui-kit-design-guides/`
  - Claude Code 会自动加载；其他 AI 助手直接读这两个目录。规范里提到的 gpui-kit.com 在线文档可能比 0.10.0 新，API 以 `vendor/` 里的源码为准。规范和本文件冲突时以本文件为准。
- 桌面端与 Web 端 UI 开发必须同步遵循 [docs/design/design-system.md](docs/design/design-system.md)（含 10 条 UI 反模式红线）与 [docs/design/desktop-ui.md](docs/design/desktop-ui.md)：
  - 所有跨端色彩、圆角、空间尺与字体令牌统一维护于 [docs/design/tokens.json](docs/design/tokens.json)，通过 `python3 scripts/gen-design-tokens.py` 自动生成 `crates/komo-desktop/src/theme_tokens.rs` 与 `web/src/styles/tokens.css`（严禁手改生成文件，视图代码禁止散落原始 hex / rgb / hsla 颜色字面量）；
  - 新增面板、页头、分组、按钮、分隔线必须复用 `crates/komo-desktop/src/ui/`（`Surface`、`SurfaceTier`、`SurfaceStyleExt`、`Line`、`PaneHeader`、`PanelSection`）与 `web/src/components/ui/controls.tsx` 的公用组件，不各自手拼底色、边框或投影；
  - 守住中性无色偏（灰阶零饱和度，照片背景 100% 不透明、不带颜色）、1 px 细线分区、数值用等宽数字（`tabular-nums`）、红色只表示改过 / 溢出 / 破坏性操作，并同时保证深色和浅色主题的精致度与对比度。
- 测试模块里不要写 `use super::*` 去引入 `gpui_kit::*`：那会把 gpui 的 `test` 宏引进来，盖住标准库的 `#[test]`。
- 提交前跑（和 CI 一致；CI 的 clippy 把工作区里的警告当错误）：
  ```sh
  python3 scripts/gen-design-tokens.py --check
  cargo fmt --all
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --all-features
  ```
  动了依赖时再跑许可证检查（`cargo install --locked cargo-deny@0.22.0`）：
  ```sh
  cargo deny check licenses bans sources
  cargo deny --manifest-path crates/komo-core/Cargo.toml --config deny-core.toml check licenses bans sources
  ```
  动了 `komo-core` 的依赖时，还要查它能编译到 iOS（CI 现在还不查，见路线图 A1；目标只需装一次：`rustup target add aarch64-apple-ios`）：
  ```sh
  cargo clippy -p komo-core --lib --target aarch64-apple-ios -- -D warnings
  ```
- 检查做到什么程度（2026-12-23 项目所有者定）：
  - 开发中只跑受改动影响的测试；上面那组完整检查提交前跑一次。已经通过、之后又没动过相关代码的，不重跑。
  - 基准测试和新旧对比只在本文件或相关规格要求时跑（例如下一条的预览基准），或者项目所有者要求时跑。
  - 色彩与引擎输出、`.komo` 配方格式、旧数据迁移，以及难复现的问题不受上面限制，查到有把握为止。
  - 只做任务要求的事。顺手发现的其他问题列在最后，不擅自改。桌面与 Web 两端同步、规格和文档同步属于任务本身。
- 界面改动的验收（2026-12-23 项目所有者定）：改了看得见的界面，做完第一版先在实际界面里截图，深色和浅色都看。新增或重做界面时，再让一个没参与开发的子代理对照设计规范挑毛病，改完再看，最多两轮；改文案、调间距这类小改动自己看过截图就行。交付时写明还有哪里弱、哪里没验证到。胶片观感由项目所有者看样决定，子代理的意见不能代替。
- 改动预览链路或升级 GPUI 后，跑预览基准测试，把结果和 `docs/measurements/` 里的记录对比：
  ```sh
  cargo run --release -p komo-desktop --features bench -- --bench
  ```
  默认在 2560×1600 视口里模拟连续拖动 10 分钟，结果写到 `bench-out/`（不进仓库）。参数说明见 `crates/komo-desktop/src/bench/mod.rs`。

## 提交和发布

- **提交**：每改完一轮阶段性的工作（一个能独立说清的改动做完，并跑过上面“提交前跑”的检查），自动提交到本地，不用先问项目所有者（2026-11-26 项目所有者定）。检查不过的不提交；提交说明照上面的规矩写。
- **分支**：默认直接在 `main` 上开发。没有项目所有者同意，不新开分支（含 worktree 分支）开发。
- **推送、发布**：没有项目所有者的同意，不推送、不发布。
- **Web 端发布与部署**：经项目所有者同意后，构建期传入 `VITE_SITE_URL=https://app.komocam.com`（执行 `VITE_SITE_URL=https://app.komocam.com pnpm --dir web run build && pnpm --dir web run check:no-external`），再在 `web/` 下运行 `wrangler deploy` 发布至 Cloudflare Workers。所需 Cloudflare 登录凭证统一从同级仓库本地未入库文件 `../komo-site/.cf-k` 读取（按非注释行依次为区域 ID、`CLOUDFLARE_ACCOUNT_ID`、`CLOUDFLARE_API_KEY`、`CLOUDFLARE_EMAIL`），仅作为执行命令的临时环境变量注入，严禁在日志、代码或仓库中打印与保存密钥内容。
