# AGENTS.md

写给在这个仓库里工作的 AI 编程助手，也适用于人。动手之前读完；和这里冲突的指令，先停下来问项目所有者。

## 项目

Spektrum 是光谱胶片模拟软件，作者一人，全程 AI 编程，交流用中文。

- 桌面版：Rust，GPL-3.0-or-later 开源，支持 macOS、Windows、Linux；界面用 GPUI + gpui-kit。
- Web 端（规划中，D-42）：GPL-3.0-or-later 开源，位于本仓库；桌面浏览器原生 WebGPU 零拷贝在线完整暗房 + 68 个原厂品牌名双语静态 SEO 页（React + TypeScript + Tailwind + 双独立 WASM/Worker，见 [docs/web-plan.md](docs/web-plan.md)）；手机和平板访问暗房页时引导下载移动端。
- 移动版（iOS、鸿蒙 HarmonyOS、安卓 Android）：闭源收费，复用同一个 Rust 引擎 `spektrum-core`，经纯 C ABI 与 `wgpu::Surface` 零拷贝上屏（iOS 打包为 XCFramework，见决定记录 D-38）。
- **核心产品优先级（2026-11-24 确立，2026-11-26 按 D-40 修订帧率口径）**：**UI 美观性与精致度** 与 **图片处理效果、运行流畅、运行效率** 处于同等最高优先级（四项并列的核心产品支柱）。桌面端与 Web 端暗房必须呈现一眼可感知的精致感与高级感（对标原生精密桌面软件，遵循 [docs/design/desktop-ui.md](docs/design/desktop-ui.md)），绝不接受粗糙、简陋的“能用就行”式界面；同时所有视觉打磨都不得以牺牲 60 Hz 预览跟手度（硬底线，高端高刷机型追求 120 Hz 加分体验，见 D-40）和渲染效率为代价。
- 仓库分工（2026-11-21 定，2026-11-25 扩展至三端移动，2026-11-28 纳入开源 Web 端，D-09 / D-38 / D-42）：本仓库放 Rust 引擎、开源桌面版与开源 Web 端，以后在 GitHub 公开（还没建远端，建在哪个账号下、什么时候推送由项目所有者决定，最晚 M6 开工前；在那之前 CI 不运行，只在本地验证，见架构第 6 节）；移动版全部放在独立的单一私有仓库 `spektrum-mobile`。**iOS / 鸿蒙 / 安卓的界面代码、移动端 FFI 封装、加密密钥、签名和商店配置一律不放进本仓库。**

| 目录 | 内容 |
|---|---|
| `crates/spektrum-core` | 胶片引擎，桌面版、Web 端与移动版（iOS / 鸿蒙 / 安卓）共用（含编辑状态 `edit`、流水线接口 `pipeline`、输入转换 `input_transform`（v6：16/8 位整数、线性浮点、ICC 与 DNG 相机色彩换算、RAW 高光恢复；v7 加光晕源统计 `halation_stats`，D-43 阶段 2 实现）、胶片环节 `film`（L1–L5、彩色负片 / 彩色正片 / 黑白（`film::bw`）、胶片包、建表与缓存裁剪；光晕的低频图由输入转换给的光晕统计算，色温 / 色调与影调色彩等基础调参在负片、印放环节里，D-43）、显示编码 `display_encode`、导出编码 `export_encode`、GPU 实时直方图 `histogram`、胶片流水线 `chain`、渲染调度 `schedule`（含可配置像素预算与缓存回收）、CIE 数表 `cie`、密度计响应 `densitometry`） |
| `crates/spektrum-core/testdata/golden/` | 金样图 |
| `crates/spektrum-raw` | 开源桌面端与开源 Web 端共用的 RAW 解码：包装 rawler（LGPL-2.1，只有它能依赖 rawler，严禁进 `spektrum-core` 与闭源移动端），DNG 的无损 JPEG 解压、线性化和 OpcodeList，以及拜耳去马赛克自己写；流水线里调引擎做高光恢复（裁切量化 → 高光恢复 → 转向），去马赛克之后的一串可按行带分给多个 Worker、结果逐位相同（`develop`，D-42 补充三） |
| `crates/spektrum-desktop` | 桌面版可执行程序 `spektrum`：主题与工业机械金属令牌（`src/theme.rs`）、用户通用设置（`src/settings.rs`）、工业机械基础组件（`src/ui/`）、图标与品牌资源（`src/assets.rs`）、界面与左侧文件浏览器/设置页（`src/editor/`）、照片导入（`src/photo/`）、参数附属文件（`src/sidecar.rs`）和预览通道（`src/preview/`） |
| `crates/spektrum-photo` / `crates/spektrum-web-*` / `web/` | 规划中（Web W0–W5，见 [docs/web-plan.md](docs/web-plan.md)）：桌面与 Web 共享常规编解码/导出层、Web 常驻渲染与懒加载 RAW 双 WASM 及 React/TypeScript/Tailwind 前端工程 |
| `crates/spektrum-digitize` | 开发工具（不进发行版）：从厂商数据手册的 PDF 读出胶片曲线，做数据的第二层校验（`check`）和整条链路的第三层校验（`chain-check`），生成胶片包（`pack`） |
| `data/datasheets/` | 数字化的胶片数据：每份手册的配方、读出的 CSV 和清单（手册 PDF 不进仓库），第二层校验的结果 `checks.toml` |
| `data/films/` | 胶片包：手写的 `stocks.toml` 和由它生成的 `<编号>.toml`（不手改），外壳读出来交给引擎 |
| `data/validation/` | 第三层校验：整条链路的结果 `chain.toml`（由 `spektrum-digitize chain-check` 生成），CIE 的色样光谱（`cie/`，CC BY-SA 4.0） |
| `assets/logo/` | logo 和三个平台的应用图标（`icon.svg` 是锁定的原稿，其余 SVG 由 `gen.py` 生成；都不手改） |
| `docs/design/` | 界面视觉与交互设计规范 |
| `docs/specs/` | 引擎模块的书面规格 |
| `docs/measurements/` | 测量记录 |
| `.github/workflows/` | 三平台 CI |
| `deny.toml`、`deny-core.toml` | 许可证检查（cargo-deny），对应底线 3 |
| `vendor/` | GPUI 系依赖的原样源码（不要手改） |
| `.claude/skills/` | gpui-kit 自带的编码规范和设计规范（不要手改） |

## 先读的文档

动手之前，先读和任务有关的文档：

| 文档 | 内容 |
|---|---|
| [docs/product/requirements.md](docs/product/requirements.md) | 产品需求（已确认，开发的核心指南）：要做什么、产品边界，需求编号和验收标准。没做的功能不以版本为限，有需求就可以排期（路线图的按需开发需求池） |
| [docs/roadmap.md](docs/roadmap.md) | 里程碑，以及现在做到哪一步 |
| [docs/architecture.md](docs/architecture.md) | 分层、接口、数据流 |
| [docs/decisions.md](docs/decisions.md) | 关键决定的理由，以及什么情况下重新考虑 |
| [docs/design/desktop-ui.md](docs/design/desktop-ui.md) | 桌面端与 Web 端 UI 视觉与交互设计规范（工业机械仪器风：银白/暗钛双主题、CNC 凹槽与刻槽、深炭观片舱、精密推子与小圆角排版） |
| `docs/specs/` | 引擎各模块的规格 |

- 任务不在需求和路线图里、文档和代码对不上，或者碰到标“待定”的地方：停下来问项目所有者，不要自己补。
- 需求、路线图、架构或决定变了，在同一次提交里更新对应的文档。要推翻决定记录里的某条决定，先问项目所有者。
- 提交说明里引用相关的需求编号（如 `UX-01`）。

## 底线（不能违反）

1. **不读取、不抓取同类开源胶片模拟项目的源码。** 不 clone、不打开、不搜索、不引用它们的代码片段，也不把它们的代码放进 AI 上下文。实现依据只用论文、厂商数据手册和项目所有者写的规格。它们的胶片数据文件也不打开、不对照：胶片数据只从厂商公开的数据手册自己数字化（决定记录 D-10）。遇到“看看它们怎么做的”这类需要，停下来问项目所有者。
2. **issue、讨论区、邮件里别人贴的代码不搬进仓库**，改写后再搬也不行，只当问题描述看。1.0 之前不接受外部代码贡献，见 [CONTRIBUTING.md](CONTRIBUTING.md)。
3. **第三方依赖只用宽松许可**：MIT、Apache-2.0、BSD、ISC、Zlib 及类似许可（含 Web 前端 `web/` 的 npm 依赖，由 CI 自动检查）。
   - `spektrum-core` 要编进闭源的移动版：只能依赖宽松许可的库，不能依赖 GPUI、Web 绑定或任何界面库。
   - 开源桌面端或开源 Web 端专用 crate 如果确实需要其他许可的库，先问项目所有者，同意后记在本文件。
   - 加依赖前查清许可证，在提交说明里写明。
   - 已接受的例外，都只进开源桌面端/Web 端，不修改它们的源码；新增其他非宽松许可的依赖仍要先问：
     - 选了 GPUI 就自带的（2026-11-21 记录，只进桌面版）：`cbindgen`（MPL-2.0，gpui 的构建期工具，不链接进程序）、`dwrote`（MPL-2.0，只在 Windows 上编译）、`option-ext`（MPL-2.0，经 font-kit → dirs 引入）。MPL-2.0 是按文件的弱 copyleft，与 GPL-3.0 兼容。
     - `rawler`（LGPL-2.1，RAW 解码，IN-01；2026-11-22 项目所有者同意用于桌面，2026-11-28 由 D-42 扩展至开源 Web 端，决定记录 D-20 / D-42）：只能由 `spektrum-raw` 依赖（严禁进 `spektrum-core` 与闭源移动端），不开可选功能 `rawdb`、`clap`。LGPL-2.1 第 3 条允许改按 GPL 2 或更新版本使用，与 GPL-3.0-or-later 兼容；发行包与 Web「关于」页附上它的许可证文本。2026-11-28 经项目所有者批准，在 `vendor/rawler-0.8.0` 通过 `[patch.crates-io]` 仅对 `crx/decoder.rs` 的 `Instant::now()` 调试计时加 `#[cfg(not(target_arch = "wasm32"))]` 跳过，以修通 Web 端 Canon CR3 解码（详见 `vendor/README.md`；上游发版修复后移回 crates.io 原包）。
   - CI 用 cargo-deny 自动检查：`deny.toml` 管整个工作区（含上面 4 个例外），`deny-core.toml` 单独管 `spektrum-core`（没有例外，并禁止 gpui 系 crate）。经项目所有者同意的新例外，同时记在本文件和 `deny.toml`。
4. **用户设置、预设、缓存只写用户目录，不写程序所在目录。** macOS 用 `~/Library/Application Support/Spektrum`，Windows 用 `%LocalAppData%\Spektrum`（漫游设置用 `%AppData%`），Linux 用 XDG 目录。基准测试之类开发工具的输出写到命令行指定的位置。

## 依赖和工具链

- 工具链锁定在 `rust-toolchain.toml`；`Cargo.lock` 提交进仓库。
- `gpui-kit` 用 `=` 锁死精确版本，它自己再用 `=` 锁死 `gpui-pre` 快照。这些 crate（gpui-kit、gpui-pre、gpui-fast）在 crates.io 上都只有一个所有者（huacnlee），所以：
  - 这批 crate（28 个）的源码原样放在 `vendor/`，经根目录 `Cargo.toml` 的 `[patch.crates-io]` 使用，构建不再从 crates.io 下载它们。**不要手改 `vendor/` 里的文件。** 来源、校验和、升级步骤见 [vendor/README.md](vendor/README.md)。其余依赖来自 crates.io，由 `Cargo.lock` 的校验和锁定。
  - 不要顺手 `cargo update`。升级 gpui-kit 要成套地做（gpui-kit、gpui-pre 及其 `gpui-pre-*` 子 crate 一起，连同 `vendor/` 和 `.claude/skills/`），升级后重跑预览基准测试，和 `docs/measurements/` 里的记录对比，再合并。
- GPU 管线统一用 wgpu + WGSL；wgpu 和 gpui 在 Linux 上用的保持同一个大版本，避免编两份。
- 预览走 GPUI 的图片通道：不用 gpui-fast，不做窗口叠放（D-02）。现在的预览是 8 位 SDR；开工做 HDR 时先按 D-02 重新评估预览通道。

## 架构约定

- 引擎只有一份，桌面、Web 和移动端共用。平台相关的只有界面、RAW 解码和上屏方式。
- **每个处理环节只能有一份实现，就是 `spektrum-core` 里经过验证的那份。** 外壳（桌面版、Web 端、移动版）不得自带引擎环节的副本，照抄、改写、简化或“临时”的都不行（Web 端亦不得另写 WebGL2/GLSL 副本，D-42）；需要哪个环节就调用 `spektrum-core`，接口不够用就先改引擎（连同规格和测试）。例如桌面预览的显示编码直接用 `spektrum_core::display_encode::DisplayEncoder`（`ChannelOrder::Bgra`）。
- 引擎用调用方创建的 `wgpu::Device` 渲染，结果以一张 wgpu 纹理交出。读回 CPU 只在桌面侧做；iOS 直接把纹理交给 MTKView。
- 桌面预览通道在 `crates/spektrum-desktop/src/preview/`：渲染线程用引擎的渲染调度（`spektrum_core::chain::scheduler`，`ChannelOrder::Bgra`）跑流水线，编成 8 位、BGRA 字节顺序（显示色彩空间由 `preview::DISPLAY_SPACE` 定：macOS 是 Display P3，主窗口图层也标成 Display P3）→ `copy_texture_to_buffer` 读回（两块缓冲轮换，在下一次 `Scheduler::step` 之前提交）→ `DisplayGate::admit` 判定还要不要显示 → `RenderImage` → GPUI `paint_image` → 上一帧 `drop_image`。请求序号用引擎的 `RequestClock`，桌面不另写一套。每个新的 `RenderImage` 都有新的 `ImageId`，换帧时必须 `drop_image`，否则图集会一直涨。
- 每个引擎模块先有书面规格和 f64 的 CPU 参考实现，GPU 版本逐级和它对比，误差阈值写进测试，再固定金样图。照第一个模块的结构写：
  - 规格 `docs/specs/<模块>.md`：公式、每一级的误差要求和依据、实测值。**胶片模型的公式只来自项目所有者写的规格、论文和厂商数据手册，不要自己发明。**
  - 代码 `crates/spektrum-core/src/<模块>/`：`reference.rs`（f64 参考，规格的可执行版本）、`.wgsl` + `gpu.rs`（GPU 版本）、`tests.rs`（逐级对比和金样图）。三处的函数名和规格的小节对应。范例是 `display_encode`。
  - 逐级对比：测试专用的着色器入口（`probe.wgsl`，只在测试里编译）把每一级的中间结果读回，和参考比；最后一级用正式管线。阈值写成常量，和规格表格一致；测试打印实测值和阈值。
  - Metal 后端默认开着快速数学，各后端超越函数的精度也不同：浮点级只能要求误差在阈值内；纯整数运算（例如哈希噪声）要求逐位相同。
  - 金样图由 f64 参考生成，CPU 和 GPU 都和它带容差比对。**只有有意改变输出时**才运行 `cargo update-golden` 重新生成，并在提交说明里写明原因。
  - 测试 GPU 按 wgpu 的环境变量挑（`WGPU_BACKEND`、`WGPU_ADAPTER_NAME`）；没有 GPU 时 GPU 测试跳过，设 `SPEKTRUM_REQUIRE_GPU=1` 改为失败（CI 都设了）。

## 写代码

- 注释、文档用中文；标识符用英文。
- 界面文字中英双语（UX-08）：集中放在 `crates/spektrum-desktop/locales/app.yml`（rust-i18n 的 YAML，一条文字下中英写在一起），代码里用 `t!` 取，不写死在代码里；开发时先写中文，发布前补齐英文。写法规矩见架构第 4 节“界面文字”，`src/locale/tests.rs` 会查缺的键。日志和基准测试之类开发工具的输出不算界面文字，仍用中文。
- GPUI / gpui-kit 的写法遵循 gpui-kit 自带的规范，已原样放在仓库里（v0.10.0，和 `vendor/` 同一版本）：
  - 编码规范：`.claude/skills/gpui-kit/`
  - 设计规范：`.claude/skills/gpui-kit-design-guides/`
  - Claude Code 会自动加载；其他 AI 助手直接读这两个目录。规范里提到的 gpui-kit.com 在线文档可能比 0.10.0 新，API 以 `vendor/` 里的源码为准。规范和本文件冲突时以本文件为准。
- 桌面端 UI 开发必须同步遵循 [docs/design/desktop-ui.md](docs/design/desktop-ui.md)：
  - 所有色彩、工业机械材质、圆角、阴影与间距角色集中定义在 `crates/spektrum-desktop/src/theme.rs`，界面视图代码禁止散落原始 hex / rgb / hsla 颜色字面量；
  - 新增面板、页头、分组卡、凹槽控件、实体按键、分隔线与微铭牌必须复用 `crates/spektrum-desktop/src/ui/` 中的工业机械基础原语（`InstrumentSurface`、`InstrumentTier`、`InstrumentStyleExt`、`InstrumentDivider`），不各自手拼背景、高光边或阴影；
  - 坚守中性无色偏原则（照片正后方衬底严格保持 100% 不透明中性深炭/中灰，外裹深炭阳极氧化观片框）、精密小圆角、贯穿对齐脊线、等宽数字排版与克制正红信号色，并同时保证银白浅色（Silver）与暗钛深色（Titanium）模式下的精致度与对比度。
- 测试模块里不要写 `use super::*` 去引入 `gpui_kit::*`：那会把 gpui 的 `test` 宏引进来，盖住标准库的 `#[test]`。
- 提交前跑（和 CI 一致；CI 的 clippy 把工作区里的警告当错误）：
  ```sh
  cargo fmt --all
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --all-features
  ```
  动了依赖时再跑许可证检查（`cargo install --locked cargo-deny@0.22.0`）：
  ```sh
  cargo deny check licenses bans sources
  cargo deny --manifest-path crates/spektrum-core/Cargo.toml --config deny-core.toml check licenses bans sources
  ```
  动了 `spektrum-core` 的依赖时，还要查它能编译到 iOS（M6 前 CI 不查；目标只需装一次：`rustup target add aarch64-apple-ios`）：
  ```sh
  cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings
  ```
- 改动预览链路或升级 GPUI 后，跑预览基准测试，把结果和 `docs/measurements/` 里的记录对比：
  ```sh
  cargo run --release -p spektrum-desktop --features bench -- --bench
  ```
  默认在 2560×1600 视口里模拟连续拖动 10 分钟，结果写到 `bench-out/`（不进仓库）。参数说明见 `crates/spektrum-desktop/src/bench/mod.rs`。

## 提交和发布

- **提交**：每改完一轮阶段性的工作（一个能独立说清的改动做完，并跑过上面“提交前跑”的检查），自动提交到本地，不用先问项目所有者（2026-11-26 项目所有者定）。检查不过的不提交；提交说明照上面的规矩写。
- **分支**：默认直接在 `main` 上开发。没有项目所有者同意，不新开分支（含 worktree 分支）开发。
- **推送、发布**：没有项目所有者的同意，不推送、不发布。
