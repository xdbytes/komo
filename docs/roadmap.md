# Spektrum 开发路线图

> 状态：**已确认（2026-11-22；2026-11-25 更新排期原则）**。2026-11-21 由 AI 整理；2026-11-22 按确认后的需求补上各里程碑开工前要定的事，同日项目所有者定了里程碑的顺序和范围（理由见下面“这样排的理由”）；**2026-11-25 项目所有者调整排期原则：不再将任何已明确的需求设限为“1.0 之后”，只要有需要，需求池中的条目随时可以在任意阶段（包括 1.0 发布前）挑选开发**。
>
> - 和[产品需求](product/requirements.md)一起，是开发的核心指南。需求编号见产品需求。
> - 每完成一项就打勾，里程碑全部完成时在标题后写上日期。
> - 顺序或内容变了，在同一次提交里改本文件。
> - M6 仍是 1.0 公开发布的验收与发版清单；下方“按需开发需求池”中的条目可随时与 M6 穿插或前置排期。想开工具体条目前，仍按规矩先与项目所有者确认范围和涉及的决定记录。
> - 写着“开工前要定”的事，到时候先问项目所有者，定了再动手。

**现在：M5 已完成（阶段 0–3 全部完成，2026-11-24；下一步 M6 发布 1.0；2026-11-25 项目所有者定 M6 的前四项暂缓，先做按需需求池；第 1、2、3 批已完成；胶片扩容阶段 0–3 已完成；D-41 成片质量专项 Phase 1–3 与 Phase 4A 均已完成（2026-11-27）；2026-11-28 Web 端开源在线暗房专项已定稿（D-42，见 [`docs/web-plan.md`](web-plan.md)），**Web W0 实机闸门、W1 三层共享抽离 + 双 Worker RAW 闭环、W2 React + Tailwind 悬浮磨砂暗房工作台、W3 无限制导出/本地工作流/离线可用与 W4 强 SEO 静态预渲染 68 双语页 + 按 OS 导流 + 合规关于页均已完成（2026-11-28）**，下一步可启动 **Web W5 跨浏览器兼容矩阵、Web 基准页与 CI 集成**，其后按需推进 Phase 4B–4D / M6；2026-11-30 基础调参专项立项（D-43，见 [`docs/basic-adjustments-plan.md`](basic-adjustments-plan.md)），阶段 1 书面规格与决策落档、阶段 2 引擎、阶段 3 桌面与 Web 界面同步、阶段 4 性能基准与合规检查全部完成，专项完成（2026-12-01；新参数栏观感待项目所有者过目））**（M4 已于 2026-11-24 完成，见 D-34、D-35 与 `docs/measurements/2026-11-24-m4-*.md`；M5 拆解见 `docs/m5-plan.md` 与 D-36）。M1 原来剩下的三项 2026-11-22 挪到了 M6。

## 这样排的理由（2026-11-22 定）

- **DNG 导入和 macOS 预览的色彩管理放在 M3，不等 M5。** 目标用户主要拍 RAW。胶片模型要一开始就用真实的 RAW、在颜色正确的屏幕上验证，免得高光余量、白平衡、相机色彩这类问题到 M5 才暴露，那时胶片模型和金样图都已经定了。主流机型和 Windows、Linux 的色彩管理仍在 M5。
- **UX-01 设两个检查点。** 拖动时留给整条胶片引擎的时间每帧约 7 ms（[架构](architecture.md)第 3 节），还没有实测依据。M3 跑通第一条链路后、M4 加上空间效果后各测一次，达不到就尽早改。
- **GitHub 远端、三平台 CI、Windows 和 Linux 的真机测试都放到 M6**，M2 起不等它们。代价：在那之前只在本地验证（架构第 6 节），Windows、Linux 上的问题到 M6 才暴露；真机达不到 PERF-01 时要按 D-01 重新评估界面库，那时界面已经写完，换起来代价最大。项目所有者知道这个风险。

## M1 仓库骨架和验证闭环（2026-11-22 完成）

- [x] Cargo 工作区、锁定工具链和依赖、`AGENTS.md`、`CONTRIBUTING.md`
- [x] 桌面预览通道原型，macOS 达标：400 万像素视口每帧 p95 4.18 ms，连续拖动 10 分钟内存不涨（PERF-01、PERF-02）
- [x] 验证闭环用第一个模块“显示编码”走通：规格、f64 参考、WGSL 版本、逐级对比、金样图；macOS 和 Linux（本地 Docker 里的 lavapipe）通过
- [x] 桌面预览改用引擎的显示编码，每个环节只剩一份实现

原来还有三项，2026-11-22 挪到 M6：建 GitHub 远端并让三平台 CI 通过；CI 检查 `spektrum-core` 能编译到 iOS；Windows、Linux 真机跑预览基准测试。

## M2 引擎骨架和端到端链路（2026-11-22 完成）

目标：一张照片从导入到显示，全程走正式的接口；胶片环节先用占位。下面几个接口的做法 2026-11-22 已定，细节见[架构](architecture.md)第 3、4 节。

- [x] 引擎：流水线各环节的统一接口（`Stage`、`Pipeline`，显示编码已接进来；见[架构](architecture.md)第 3 节）
- [x] 引擎：输入转换。外壳只解码，交给引擎像素值和色彩空间说明；线性化、转到引擎的工作空间在这一环节做，照验证闭环写（规格、f64 参考、GPU、测试）。工作空间在这一环节的规格里定（IN-02）。2026-11-22 完成：工作空间定为线性 Rec.2020、D65（D-13），ICC 配置由引擎解析（D-14），缩小到渲染尺寸也在这一环节（面积平均）；显示编码随之升到 v2，加了工作空间到 sRGB 原色的转换。规格见 `docs/specs/input-transform.md`
- [x] 引擎：可保存的编辑状态，撤销和重做只是换值（UX-03）。存成 TOML 文本，写格式版本和写入它的程序版本，胶片、相纸用内部编号（SIM-06；胶片参数和编号的写法随 M3 加）
- [x] 引擎：渲染调度。每个请求带序号，过时的结果直接丢掉、不显示（UX-02）；视口超过 400 万像素时拖动先出低分辨率、松手补全（UX-01）；给 M4 的 100% 图块和 M5 的全分辨率出图留好“拆成小块、块间检查有没有新请求”的接口。2026-11-22 完成：代码在 `spektrum_core::schedule`；“过时”的判定和拖动门槛（2560×1600）见 D-16；输入转换的输出按渲染尺寸缓存，拖动参数时不重跑；一次请求拆成几步提交，步与步之间检查；拆块定为整条流水线按图块走（D-15），图块本身在 M4 做。桌面已在“打开照片、预览”那一步接入
- [x] 占位流水线：输入转换 → 曝光 → 显示编码。曝光环节也照验证闭环写。2026-11-22 完成：曝光乘 2^ev，输出 `rgba32float`，范围 ±20 档，规格见 `docs/specs/exposure.md`；整条链在 `spektrum_core::placeholder`，经渲染调度跑，和三个环节的 f64 参考接起来比，有两张金样图。桌面已在“打开照片、预览”那一步接入
- [x] 导入 16 位 TIFF，色彩空间从文件里的 ICC 配置读（IN-02）。2026-11-22 完成：代码在桌面的 `src/photo/`，只解码，像素上传成 `rgba16uint` 纹理，嵌入的 ICC 字节原样交给引擎；只收 16 位无符号整数的 RGB（带 Alpha 的也收，Alpha 不读），其余格式打不开并说明原因；没有 ICC 按 sRGB 处理、界面提示；引擎读不了的 ICC 配置打不开；宽或高超过 GPU 纹理上限打不开（D-17）
- [x] 桌面：打开照片、预览、一个参数面板、撤销和重做。2026-11-22 完成：代码在桌面的 `src/editor/`；预览改用引擎的渲染调度跑占位流水线，桌面自己的序号逻辑删掉了；照片适应视口，显示尺寸按照片占的物理像素算；拖滑块、拖窗口大小发“拖动中”，松手（窗口尺寸停下 150 ms）发“补全”；曝光滑块 ±5 档、步长 0.01；撤销历史用 `edit::History`，一次拖动算一步。预览基准测试改为打开一张合成照片拖曝光（见架构第 4 节）
- [x] 桌面：参数自动存进照片旁边的附属文件（UX-07）。2026-11-22 完成：代码在桌面的 `src/sidecar.rs`；`IMG_0001.tif.spektrum`，每记一步、每次撤销重做写一次；照片旁边写不进去时存用户目录 `Sidecars/<文件名>.<路径哈希>.spektrum`；读不了的文件（含格式更新的）不覆盖、这次的修改不保存（D-18，架构第 4 节）
- [x] 桌面：界面文字从这里起集中放进语言文件（rust-i18n 的 YAML，一条文字下中英写在一起），先写中文（UX-08）。2026-11-22 完成：`crates/spektrum-desktop/locales/app.yml`，跟随系统语言（中文系统用中文，其他用英文），M1 原型的菜单文字一起搬了进去；M2 的条目英文也已写上；测试查代码用到的键中英都有（架构第 4 节）
- [x] 本地检查 `spektrum-core` 能编译到 iOS（`aarch64-apple-ios`）：这一步要给引擎加 serde、toml 等依赖，CI 里的这项检查到 M6 才有。2026-11-22 加了 serde、toml 以后查过，通过；命令见 AGENTS.md

验收：打开一张 16 位 TIFF，拖动曝光时 400 万像素视口每次刷新都有新图；撤销、重做正常；关掉再打开，参数还在；本地 macOS 上格式、clippy、测试全过，Linux 的测试在本地 Docker（lavapipe）里过一遍。

验收结果（2026-11-22 通过）：项目所有者用一张 16 位 TIFF（Adobe RGB，LZW）亲手试过拖动曝光、撤销重做、关掉再打开参数还在；预览基准测试（M1 Pro 内建屏 120 Hz，2560×1600 视口拖曝光 60 秒）平均 118.4 帧/秒，合计 p95 5.14 ms，新图跳帧 78 / 7106（约 20 次在一次 0.5 秒的卡顿里），内存持平（架构第 4 节）；macOS 本地 fmt、clippy、`SPEKTRUM_REQUIRE_GPU=1` 的全部测试通过；Linux 在本地 Docker（Ubuntu 24.04，lavapipe）里 clippy 和全部测试通过。

## M3 胶片模型规格和第一条完整的胶片链路（2026-11-23 完成）

已定：胶片类型是彩色负片印到相纸、电影负片印到电影正片（SIM-02）；数据自己从厂商数据手册数字化（D-10）；DNG 导入和 macOS 预览的色彩管理在这一步做。

开工前定的（2026-11-22）：

- 第一对是 Kodak Portra 400 印到 Kodak Endura Premier 相纸（SIM-02，D-19）。VISION3 250D 的手册一起数字化，用来检验染料拆分。电影负片印到 2383 留到 M5：2383 手册的曲线是位图，数字化办法到时定。
- 同意加 rawler（LGPL-2.1），只进桌面专用的 crate `spektrum-raw`（IN-01，D-20）。
- 下面各项按列出的顺序做。胶片模型规格分两轮拍板：第一轮（总体结构和输入端）定了就做 DNG 导入；第二轮（胶片各级）定了才写胶片各级的代码。

- [x] macOS 预览的色彩管理（COL-01 的 macOS 部分），在用眼睛看胶片颜色之前做完：GPUI 窗口打开 `use_display_p3`，引擎的显示编码加 Display P3 输出（规格、参考、测试、金样图一起改），由系统转换到显示器。2026-11-22 完成：显示编码升 v3，加了 `DisplaySpace`（sRGB、Display P3），两者只差原色矩阵，sRGB 的输出和 v2 逐位相同；新金样图 `display_encode_p3.png`，其余金样图没变；不做色域映射，第一条胶片链路跑通后看裁剪多少再说（显示编码规格 3.0 节）。桌面主窗口打开 `use_display_p3`，预览编码到 Display P3，两处由 `preview::DISPLAY_SPACE` 一个常量决定。项目所有者用一张嵌 Display P3 配置的 16 位测试图和系统的“预览”对照过，颜色一致，界面颜色没有明显变化。macOS（Metal）和 Linux（本地 Docker 里的 lavapipe）上 clippy 和全部测试通过；预览基准测试（内建屏 120 Hz，电池，2560×1600 视口拖曝光 60 秒）平均 120.0 帧/秒，合计 p95 4.42 ms，新图跳帧 0，内存持平，没有比 M2 慢
- [x] 胶片模型规格第一轮（`docs/specs/film-model.md`，由项目所有者拍板）：流水线分几级、各级之间传什么数据、单位和色彩空间、光谱采样、精度预算的总账、依据的论文和厂商数据手册；输入端：RAW 的相机色彩怎么交给引擎、输入怎么转成光谱；复核工作空间（D-13）。2026-11-22 完成，项目所有者照推荐定了：五级（负片曝光 → 负片冲洗 → 印放 → 相纸冲洗 → 扫描），M3 合成一个胶片环节、级间存 `rgba32float`，M4 拆成负片、印放两个环节并缓存负片的结果，占位的曝光并进负片曝光（D-21）；查找表是模型的一部分，QA-02 按工作空间原色的 10 位编码值量（D-22）；输入转光谱用 Jakob & Hanika 2019 的模型、固定一个亮度切片、GPU 查二维曝光表（D-23）；RAW 由外壳交 DNG 的色彩标签、引擎按 DNG 第 6 章换算，白平衡用拍摄时的值，高光按相机白裁剪（D-24）；工作空间不改（D-13）；CIE 数表照常使用并署名（D-25）。合成数据的数值实验：GPU 对参考的实现误差约 0.001 个码值，表的离散误差约 0.13 个；每帧引擎估计 3–4 ms。查到 VISION3 250D 2022 年 3 月版手册的曲线是位图（D-10 的更正）；DNG 1.7.1 原文起初没取到，第 6 章先按 Adobe DNG SDK 1.4 的源码写，2026-11-23 项目所有者提供原文后对照过，无误
- [x] DNG 导入：拜耳阵列的和线性的 DNG，包括手机拍的（IN-01 的 DNG 部分），经桌面专用的 crate `spektrum-raw` 调用 rawler。rawler 不执行的 DNG OpcodeList（GainMap、WarpRectilinear 等）在 `spektrum-raw` 里按 DNG 规范 1.7 第 7 章自己写；相机色彩照胶片模型规格第 3 节交给引擎（D-24），引擎的输入转换规格升 v2（GPU 代码不变，加由相机色彩构造的色彩说明）。第 6 章已对照 DNG 1.7.1 原文（2026-11-23）：带第三组标定的只用前两组，AsShotNeutral、AsShotWhiteXY 都没有时按 D65 并提示（D-24 的补充）。先在占位流水线上看 DNG。主流机型留到 M5。2026-11-23 完成：rawler 只用来解析 TIFF、解压（不压缩、有损 JPEG、JPEG XL）和 PPG 去马赛克；第 5 章、OpcodeList 全部 14 种操作、无损 JPEG 自己写（rawler 0.8.0 不认重启标记，三星 Galaxy S23 的 DNG 被它解坏；自己的解码器在 4 张别的真 DNG 上和 rawler 逐位相同）。引擎的输入转换规格 v2 第 4.5 节（新曲线“按相机白裁剪”，CIE 1931 数表进引擎），加两张金样图，原有金样图逐位不变；Metal、lavapipe 都过。raw.pixls.us 上 6 张 CC0 样张（Ricoh GR III；Canon 5D Mark III 经 DNG Converter 的无损版和有损线性版；Pixel 7 Pro；Galaxy S23；iPhone 12 Pro ProRAW）都能打开，和 macOS 自带的解码对照，构图、方向、畸变校正、白平衡一致；占位链没有色调曲线，反差比系统的低；Ricoh 的 DNG 不带暗角校正，四角比系统的暗（系统用它自带的镜头配置）。样张没进仓库。打不开的写法：浮点、四色 CFA、单色、非方形像素、分块或交错存放、OpcodeList1 里的 TrimBounds，都提示原因
- [x] 数字化工具：从手册 PDF 的矢量图形里直接读出特性曲线、光谱感光度、染料光谱密度的坐标，按刻度文字自动定标，记录出处和许可（SIM-05、D-10）。数字化 Portra 400、Endura Premier、VISION3 250D 三份手册。VISION3 250D 2022 年 3 月版的曲线是位图（D-10 的更正），在这一项定办法：找带矢量图的旧版，或者半手工描线。2026-11-23 完成：项目所有者照推荐定了用 Rust 写，放在工作区的 `crates/spektrum-digitize`（开发工具，不进发行版，只用依赖树里已有的库，自己读 PDF）；VISION3 250D 用 2015 年 7 月版的矢量图（取自经销商网站上的副本），叠到 2022 年版的位图上逐点对照，16 条实线中位 0.4 像素、最大 0.78 像素，两版是同一批数据（D-10）。三份手册共 13 张图、25 根轴、40 条曲线（含 MTF、颗粒度），定标残差最大 0.054 点；数据、配方和清单在 `data/datasheets/`，每条记着出处，许可写“待定”（需求第 11 节）。叠图核对过每张图的曲线都认对了。手册自身的错（Portra 400 的图号印成 E4040）记在清单里，一致性检查归下一项
- [x] 校验流程（需求第 8 节的三层）：叠图比对；手册自身的一致性检查和同系列型号互相核对；整条链路的灰阶和色卡检查（第三层在第一对跑通时做）。不打开、不对照同类开源项目的数据。2026-11-23 第一、二层做完：项目所有者同意下载同系列的五份手册（Portra 160、800，Ektar 100，VISION3 500T、200T，矢量图，读了特性曲线、光谱感光度、染料光谱密度）、VISION3 50D（位图，只把 250D 的染料曲线叠上去对照）和 CIE D55 数表；数字化工具加了 `check` 命令（结果在 `data/datasheets/checks.toml`，`cargo test` 也跑），八份手册 34 项全过，做法和结果见架构第 2 节。定标对不上时工具会指出是哪个刻度数字，查到三处新的手册错误（Portra 800 刻度数字印反、Portra 160 框边画偏、VISION3 500T 的 lux·s 刻度不准），都在配方里更正并写明。第三层留到第一对跑通。2026-11-23 第三层做完：数字化工具加了 `chain-check` 命令（代码在 `crates/spektrum-digitize/src/chain/`，结果在 `data/validation/chain.toml`，`cargo test` 也跑），用胶片包建引擎的模型查第一对。灰阶：自动平衡准确；正常曝光点以下 0.5 档到以上 3 档偏离中性最多 1.74 ΔE00，暗部最多 4.64（以下 1.75 档，偏青绿）；负片欠曝 2 档到过曝 3 档都能用界面上的印放曝光（要 −1.2 到 +1.8 档）和滤色（最多 1.4 CC）调回中性。暗部的偏色查清来自 Endura 手册的三条特性曲线在高密度端不平行，不是实现、拆分、负片或 Status A 换视觉的问题；项目所有者看过真照片后定为已知的不足、模型不改（D-30）。颜色：项目所有者同意下载 CIE 的两组色样（CIE 13.3 的 14 块、CIE 224 的 99 块，CC BY-SA 4.0，`data/validation/cie/`）；按 RGB 重建光谱和用真光谱比，负片红层平均差 0.08–0.09 lg（D-23 接受的是 0.17），印片平均 3.4–4.8 ΔE00、饱和的蓝紫到十几，是“只有 RGB”的代价（规格第 4.3 节）；印出来的颜色色相平均偏 9–10°、最多 27°，彩度约为色样的 0.86–0.90。结果和分析见胶片模型规格第 18 节。拍真胶片对照还没做，按需排期
- [x] 胶片模型规格第二轮（由项目所有者拍板）：负片曝光、冲洗、印放、扫描各级；两种印放介质（反射的相纸、透射的电影正片）；手册只有中灰合成曲线时怎么拆成三种染料，并用 VISION3 这种三条都给的手册检验；可调参数清单（SIM-03）；性能预算：拖动时整条引擎每帧约 7 ms（UX-01），全分辨率出图按 PERF-03。要定的事列在胶片模型规格第 9 节。2026-11-23 先定了数据来源、光源、印放和参数的约定（规格第 0.1 节，D-26～D-29：密度计响应用 ANSI IT2.18-1996 的表，标定日光 D55，正常曝光点取手册的 Log H Ref，印放滤色是三层曝光的偏移，观看 D65，参数清单）。同日写完、项目所有者照推荐定了规格第 0.2 节的十项（D-30～D-32，D-22 的补充）：L2、L4 每层只看自己的曝光，按中灰特性曲线用 Status M、A 逐点反解成染料量；印放曝光（档）、滤色（CC）在印放表外加，0 是自动平衡（18% 灰印成 18% 灰、D65 下中性）；相纸片基当完美白；扫描表存 lg XYZ；只有中灰的手册用 VISION3 250D 的染料当模板平移、残差按比例分配，VISION3 三款“藏起来再拆回来”检验通过（用相纸染料当模板，误差在同一套染料两份手册读数差的 2 倍以内），第一对不改；外推一律取端点值（拆分出的染料长波侧用模板尾巴），敏感度：负片青染料 700 nm 以外几种合理形状之间 ≤ 0.2 ΔE00，400 nm 以下 ≤ 0.7；真数据上表的离散误差合计 0.11 个码值，5 nm 对 1 nm 0.64 个（ΔE00 0.07），光谱仍按 5 nm、阈值放宽；逐帧开销不变，换胶片约 0.1 s、换相纸约 0.2 s 建表。CIE D65 数表经同意下载（实现 L1 时进引擎）。实验程序不进仓库
- [x] 胶片数据格式：内部编号和显示名分开（SIM-06），每条数据带出处和许可（SIM-05）；数据由外壳交给引擎，不编进引擎，这样 iOS 版的胶片包才能加密（需求第 8 节）。和规格第二轮一起定。2026-11-23 定了许可：保留所有权利（D-27）；同日定了格式（`docs/specs/film-data.md`，D-32）：每款一个胶片包 `data/films/<编号>.toml`，由 `spektrum-digitize pack` 按手写的 `stocks.toml` 生成（补齐到 380–780 nm 每 5 nm、外推、拆分都在工具里），内部编号和显示名分开，带数据版本、出处和许可；外壳读出文本交给引擎 `FilmStock::from_toml`；编辑状态第 2 版的字段一并定了。工具和引擎的实现在下一项做
- [x] 按规格逐级实现：负片曝光（含光谱重建）→ 负片冲洗 → 印放 → 相纸冲洗 → 扫描，合成一个胶片环节（D-21），换掉占位流水线，编辑状态升格式第 2 版（`[exposure] ev` → `[film] exposure`）。每一级都有规格、f64 参考、GPU 版本和逐级对比。2026-11-23 完成：CIE D65、D55、Status A/M 进引擎；`spektrum-digitize pack` 生成 Portra 400、VISION3 250D、Endura Premier 三个胶片包（拆分和规格第 12.4 节一致），`cargo test` 核对是最新的；`spektrum_core::film`（建表、L1–L5、WGSL、逐级对比）和 `spektrum_core::chain` 换掉占位流水线；JH 系数表离线生成进仓库，用真的 CIE 数据，节点往返误差 ≤ 0.0095（Rec.2020 绿、蓝原色两个节点到不了）；GPU 对参考：胶片环节 0.0048、输入转换 → 胶片 0.0010 个码值（QA-02 是 1）；离散误差和第二轮的实测一致；编辑状态第 2 版，桌面读胶片包、编号找不到时提示。合成输入的两张金样图；同日项目所有者定了 DNG 测试照片（Canon 5D Mark III、Galaxy S23、iPhone 12 Pro，raw.pixls.us 的 CC0 样张，放缩小的解码结果和相机色彩标签，`crates/spektrum-core/testdata/dng/`），加了三张 DNG 金样图，按 QA-02 量 ≤ 0.0009 个码值。60 秒预览基准测试（这次显示器 60 Hz、接电源，和之前 120 Hz 的不直接可比）：引擎渲染 p50 4.2 ms、p95 7.2 ms，合计 p95 6.0 ms，内存不涨；正式的检查点一见下面。只在 Metal 上跑过，lavapipe、WARP 没跑
- [x] 第一对胶片和相纸跑通；README 加上商标声明（SIM-06）。2026-11-23 完成：桌面的参数面板按 SIM-03 补全，分“负片”（胶片下拉选择、负片曝光 ±5 档）和“印放”（相纸下拉选择、印放曝光 ±3 档、青品黄滤色各 ±50 CC）两节，换胶片、相纸记一步撤销，编号找不到时选择框写明缺哪款（架构第 4 节）。六张 CC0 DNG 和一张 16 位 TIFF（Display P3）用第一对、默认参数渲染，和 macOS 自带的 RAW 渲染并排给项目所有者看过，项目所有者定为通过：印片比 macOS 的暗、反差大，暗部偏青绿（第三层校验查清了原因，记为已知的不足），负片多曝 1 档时接近常见的 Portra 印片；“默认参数开箱就好看”留到 M4 加上空间效果后一起看。README 加了商标声明（照 SIM-06 的原文）和胶片数据的许可说明；“关于”页照原计划在 M5 做（项目所有者同日确认）。顺带：实现提交在 lavapipe 上有一项逐级对比没过（L1 lg H 1.6 × 10⁻³，阈值 5 × 10⁻⁴，出在亮度接近 0 的色域外颜色、远在特性曲线左端以外），改为夹到 L2 读的范围里比（胶片模型规格第 6.3 节），Metal、lavapipe 上 clippy 和全部测试通过
- [x] UX-01 检查点一：第一条链路跑通后，在 M1 Pro 上跑带引擎的预览基准测试（400 万像素视口），结果记进 `docs/measurements/`。超出预算先优化；还不够就找项目所有者，按需求变更的规矩改 UX-01（例如拖动时也先出低分辨率、松手补全）。2026-11-23 完成，在预算以内，没有改 UX-01：内建屏 120 Hz（项目所有者把内建屏设成主屏）、接电源，2560×1600 视口拖负片曝光 60 秒，引擎渲染 p50 5.19 ms、p95 5.42 ms（预算约 7 ms，占位链是 2.80 ms），合计 p95 6.08 ms，平均 119.7 帧/秒，少一帧 20 / 7199；连续 10 分钟 119.8 帧/秒、引擎 p95 6.00 ms、合计 p95 6.09 ms、少一帧 0.16%，内存不涨。M4 只剩约 1.6–1.8 ms，加空间效果之前先做负片结果的缓存（胶片模型规格第 1.3、7.1 节）。记录见 `docs/measurements/2026-11-23-m3-checkpoint1-macos.md`

验收：每一级都通过逐级对比；整条链路的最终输出和 f64 参考相差不超过 1 个 10 位码值（QA-02，量法见 D-22）；用一组 DNG 测试照片固定金样图；检查点一的结果已记录。测试照片放进仓库前去掉 GPS 等个人信息；用哪几张、按什么许可放，到时问项目所有者（2026-11-23 定了：raw.pixls.us 的三张 CC0 样张，放缩小的解码结果，见下面这一项）。

验收结果（2026-11-23 通过）：L1–L5 逐级对比在 Metal 和 lavapipe 上都通过（胶片模型规格第 6.3 节）；整条链按 QA-02 量，GPU 对 f64 参考 ≤ 0.001 个码值（合成输入、三张真相机 DNG，两个后端）；三张 DNG 的金样图已固定；检查点一的结果已记录，在预算以内。项目所有者看过第一对的真照片，定为通过。macOS（Metal）和本地 Docker 里的 Linux（lavapipe）上 fmt、clippy、全部测试通过。

## M4 空间效果和颗粒（2026-11-24 完成）

专项拆解方案（已完成，2026-11-24）：见 [`docs/m4-plan.md`](m4-plan.md)。

开工前已定（2026-11-24，D-34、D-35）：

- **开箱观感与裁剪测量（D-34）**：6 张 CC0 DNG 对比图实验与色度统计完成；默认相纸换为 **Kodak Portra Endura**（E-4021 正式数字化提前到 M4 阶段 1），Endura Premier 保留为可选；不纳入观看眩光与预闪（维持 D-28）；Display P3 真实照片裁剪为 `0.000%`，M4 不做色域映射。
- **空间效果与颗粒规格（SIM-04、D-35）**：固定 135 画幅（36.0 mm）；Frieser 指数乳剂散射（手册 MTF 拟合）+ ≤ 512 px 降采样大半径光晕；Nelson 1971 + Hunt §15.5 统一 DIR 模型（离线反推无 DIR 原曲线，大面积灰阶严格不变）；`lowbias32` 整数哈希 + 3×3 染料云相关 + Selwyn 缩放颗粒（Portra 400 用 VISION3 250D 曲线作模板按 E-58 PGI 标定）；胶片包升 v2、编辑状态升 v3（克制型 3 项总控：光晕、DIR、颗粒）。
- **性能预算与实测修订（D-35、D-16）**：阶段 1 实测 `PrintStage` 写 `rgba16float` 在 Metal 上因 `textureStore` 截断超金样图容差，保持 `rgba32float`；拖印放参数走负片缓存稳跑 120 Hz（`p50 1.99 ms / p95 2.93 ms`）；拖负片曝光启用 `NEGATIVE_INTERACTIVE_PIXEL_BUDGET = 1536×960`（`p50 4.18 ms / p95 5.42 ms`）保 120 Hz 跟手，松手立即补全至全分辨率。

- [x] 引擎：拆成“负片”（L1–L2）和“印放”（L3–L5）两个环节，按 `[film]` 缓存负片输出（D-21）；同步完成 E-4021（Portra Endura）正式数字化并设为默认相纸（D-34），`spektrum-digitize check` 9 份手册 36 项全过
- [x] 光晕、DIR 耦合剂效应等空间效果（SIM-04）：Frieser 指数乳剂散射 + ≤ 512 px 降采样大半径光晕（L1）、Nelson/Hunt 统一 DIR 模型（L2）；第三层校验 `chain-check` 2 对 14 项全过（大面积灰阶零退化，CIE224 彩度中位比由 0.721 提升至 0.841、平均 ΔE00 降至 7.76）
- [x] 颗粒：胶片包升 format = 2（含 MTF 拟合 `[spatial]` 与 `[granularity]`）、编辑状态升 format = 3（克制型 3 滑块进中英双语界面）；`lowbias32` 整数哈希跨 Metal/lavapipe 262,144 采样逐位相同；UX-06 缩放一致性实测 2× `2.78%` / 4× `5.03%`（阈值 ≤ 10%）
- [x] 引擎：按图块渲染（D-15）与桌面 100% 缩放平移预览（UX-06）。`RenderGeometry` 扩展 `tile_origin`/`tile_size`，`input_transform` 升 v3、`display_encode` 升 v4，`Stage` 新增 `halo`/`prepare_global`，`Scheduler` 新增 `render_region`/`render_tiled`；`647×431` 接缝测试（Metal 与 lavapipe）偏差 ≤ 0.088%，100% 视口与分块拼接逐位相同
- [x] 全分辨率出图达到 PERF-03：M1 Pro 上 4500 万像素（`8192×5464`）全链路含读回与拼接，最优默认块 `1536×1536` 实测 **0.46 秒**（461.4 ms，远优于 2 秒目标），记录见 `docs/measurements/2026-11-24-m4-fullres-macos.md`
- [x] UX-01 检查点二：M1 Pro Metal 引擎实测——拖印放参数（全 `2560×1600`，负片缓存命中）`p50 1.99 ms / p95 2.93 ms`；拖负片参数（启用 D-35 `1536×960` 交互预算）`p50 4.18 ms / p95 5.42 ms`，松手全分辨率补全 `12.25 ms`；桌面 `--bench` 已支持 `--target print|negative`。记录见 `docs/measurements/2026-11-24-m4-checkpoint2-macos.md`

验收结果（2026-11-24 通过）：Apple M1 Pro（Metal）和本地 Docker Ubuntu 24.04（lavapipe）上 `fmt`、`clippy`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features`（`spektrum-core` 169、`spektrum-desktop` 38、`spektrum-digitize` 32、`spektrum-raw` 30）全绿；`spektrum-core` 通过 `aarch64-apple-ios` clippy 检查且零新增第三方依赖；金样图（合成 2 张 + DNG 3 张）已按默认相纸 Portra Endura 与 M4 全效果更新并双后端通过。

## M5 完整的暗房体验（2026-11-24 完成）

专项拆解方案：见 [`docs/m5-plan.md`](m5-plan.md)（2026-11-24 按 M1–M4 现状拆分为阶段 0–3）。

开工前已定（2026-11-24，D-36）：

- **RAW 机型表（IN-01）**：DNG + 佳能（CR2/CR3）、尼康（NEF/NRW）、索尼（ARW）、松下（RW2）、奥林巴斯/OM System（ORF）、宾得（PEF），经 `spektrum-raw` 走引擎同一条 DNG 第 6 章色彩链路；富士 X-Trans/RAF 及不支持的子格式提示转线性 DNG。
- **胶片库方向与 2383 数字化（SIM-02）**：现有 6 款负片 + 补读 VISION3 500T + 电影正片 VISION 2383（优先找旧版矢量手册叠 2022 位图，否则半手工描点）+ 富士彩色相纸 + 其他有完整公开手册的负片型号；界面按介质分组、允许自由搭配；全部正式组合纳入 `chain-check`。
- **自动测光、导出与暗房交互边界（D-36 / D-37）**：首次打开新照片自动测光并设为负片曝光基准，保留手动「自动测光」按钮；移除独立试条与胶片对比页面，改为左侧实时胶片缩略图选区 + 匹配曝光原图对比 + 极简实时直方图 + 底部缩略图照片条；预设整份存 `<用户目录>/Presets/*.spektrum`，应用预设与剪贴板粘贴（`⌘⇧C`/`⌘⇧V`）默认仅套风格、可选包含负片曝光；导出 JPEG 固定质量 95、TIFF 16 位无损压缩、保留 EXIF（不设去除 GPS 项）、嵌入程序自生成的 Matrix-TRC ICC，导出用 `1024×1024` 分块；Windows/Linux 显示器 ICC 首版支持 Matrix-TRC。
- **0A 色域映射与 0B 隔热玻璃（D-36 第 9–10 条）**：显示与导出编码在原色转换后、裁剪前对负分量做域内无损保亮度收域（方案 A）；印放光源正式维持 D-28 纯 3200 K 黑体不动；已授权下载候选官方手册 PDF 用于阶段 1 核验与数字化。

阶段 0（开工前实测与盘点）：

- [x] M4（`m4-neon`）合并回 `main`；完成 0A 色域裁剪率复测、0B 隔热玻璃敏感度测算、0C 候选官方手册盘点与 0D `rawler 0.8.0` 6 品牌 535 机型盘点（`docs/m5-plan.md`）

阶段 1（透射正片、完整 1.0 胶片库与自动测光，2026-11-24 完成）：

- [x] 引擎与胶片数据格式：支持透射电影正片（VISION 2383，L5 透射分支，规格 + f64 参考 + GPU + 逐级对比）
- [x] 1.0 全部胶片和相纸数字化、打包与全量三层校验（`checks.toml`、`data/validation/chain.toml`）；补读 VISION3 500T、加入 2383、Gold 200、UltraMax 400、Fujicolor Pro 160S / 400H / Superia X-TRA 400 共 12 款负片 + 3 款印放介质（SIM-02、SIM-05）
- [x] 引擎：确定性自动测光算法（手动触发，D-36）

阶段 2（编解码扩展、全格式导入与成品导出，2026-11-24 完成）：

- [x] 引擎与桌面：输入转换升 v4 支持 8 位图片（`rgba8uint` + 256 项表；JPEG、PNG、8 位 TIFF），读取嵌入 ICC、缺失退回 sRGB，界面提示 8 位动态范围有限（IN-03）
- [x] RAW 导入：`spektrum-raw` 支持 6 个主流拜耳品牌格式（Canon CR2/CR3、Nikon NEF/NRW、Sony ARW、Panasonic RW2、Olympus/OM ORF/ORI、Pentax PEF；X-Trans/RAF 及不支持子格式提示转线性 DNG，IN-01 其余部分），全格式导入链路统一提取保留原图 EXIF（含 GPS）
- [x] Windows、Linux 显示色彩管理：引擎显示编码升 v5（方案 A 负分量保亮度无抵消收域 + 自定义 Matrix-TRC 目标 ICC 与 4096 项 `u = √c` 反 TRC 表）；桌面在 Windows（`GetICMProfileW`）与 Linux（`dlopen("libX11.so.6")` 读 `_ICC_PROFILE` / `SPEKTRUM_DISPLAY_ICC`）读取显示器 ICC，缺失或纯 LUT 配置退回 sRGB 并提示（COL-01 其余部分；真机验证在 M6）
- [x] 引擎与桌面：新增导出编码环节 `spektrum_core::export_encode`（`docs/specs/export-encode.md` v1：sRGB / Display P3 / Adobe RGB，8 位 TPDF 抖动与 16 位无抖动，自生成 ICC.1:2022 v4.4 Matrix-TRC 配置）与桌面 `1024×1024` 分块成品导出（JPEG 8 位固定质量 95、TIFF 16 位无损 Deflate + 水平预测，嵌入自生成 ICC，保留原图 EXIF/GPS 并固定 `Orientation = 1`、写入 `Software` 与胶片/相纸名，支持块间取消，OUT-01）；Metal 与 Linux lavapipe 双后端、iOS 编译检查、双 `cargo deny` 全部通过（`Cargo.lock` 零新增第三方 crate）

阶段 3（完整暗房交互与关于页，2026-11-24 完成）：

- [x] 面板接入入片自动测光基准与手动「自动测光」按钮（调用引擎 `film::auto_exposure_rgba32f`，SIM-03）及左侧实时胶片/印放介质按厂商分组自由搭配（SIM-02、D-36、D-37）
- [x] 预设管理（`src/presets.rs`，`<用户目录>/Presets/*.spektrum`）与系统剪贴板复制/粘贴参数（`⌘⇧C` / `⌘⇧V`，默认仅套风格、可选包含负片曝光，UX-04）
- [x] 专业暗房工作台定稿（D-37）：左胶片缩略图选区 + 中暗房舞台（默认暗房中灰、18 px 装裱留白、EXIF 摘要、衬底快切、常驻缩放胶囊、按住 `\` 匹配曝光原图对比、拖入打开）+ 右参数工坊（极简 RGB/亮度直方图、暗房双向滑块渐变与标注、全部复位）+ 底照片条（异步缩略图与键盘切图）；独立试条与胶片对比页正式移除不恢复（UX-05）
- [x] 导出对话框（`⌘E`，JPEG 8 位 sRGB/P3 与 TIFF 16 位 sRGB/P3/Adobe RGB）与独立后台线程进度/取消交互（不阻塞预览，OUT-01）；「关于」页展示商标声明与全部 15 款胶片/印放介质依据的手册出处（SIM-06）

## M6 发布 1.0

开工前要定：GitHub 远端建在哪个账号下（D-09）；Windows、Linux 的基准机（需求第 6 节）。

先做下面四项。前三项是 Windows、Linux 上的问题第一次暴露的地方，越早发现越有时间改；证书要等几周。

> **2026-11-25 项目所有者定：这四项暂缓**，先做下面的按需需求（第 1 批）。代价同“这样排的理由”第三条：Windows、Linux 上的问题继续晚暴露，恢复时再算。

- [ ] 建 GitHub 远端，三平台 CI 在 GitHub Actions 上全部通过。Windows（WARP）的测试是第一次跑，留出排查时间
- [ ] CI 加一项：`spektrum-core` 能编译到 iOS（`aarch64-apple-ios`）
- [ ] Windows、Linux 真机跑预览基准测试（PERF-01，按 D-40 60 Hz / 合计 p95 ≤ 16 ms 硬底线验收；120 Hz / ≤ 8 ms 为高端高刷机型加分项），跑测试的这两台就是基准机。达不到硬底线时按 D-01 重新评估界面库
- [ ] 申请 Windows 签名用的 Certum 开源证书：要实名核验、寄送实体卡（D-08）

然后：

- [ ] Windows、Linux 真机上的性能和画质验收（PLT-01、QA-03）
- [ ] 按实测填上内存和显存门槛（PLT-02）
- [ ] 补齐英文界面（UX-08）
- [ ] Velopack 打包，检查更新可以在设置里关（PRV-01）；构建时按 PLT-02 设最低系统版本；Windows 签名；macOS 签名和公证
- [ ] 做代码独立性扫描并存档（D-07）。复查依赖许可证
- [ ] 在 GitHub 公开发布

## 按需开发需求池（不设 1.0 后置限制，随时可开发）

> 2026-11-25 项目所有者定：原“1.0 之后”清单取消时间设限。下列需求均已明确存在，不再以 1.0 发布为前置门槛，有需要即可随时排期开发（涉及既有 `docs/decisions.md` 决定调整的，在具体条目开工时同步更新决定记录与规格）。

### 胶片模拟与画质进阶

2026-11-25 项目所有者采纳胶片审计 v2 的独立复核，排成下面的批次，每批单独开会话；各条仍是需求，没写批次的随时可做。

**第 1 批**（都改默认观感，金样图只更新一次）：

- [x] **圆形各向同性片基光晕与散射核精修**（2026-11-25 完成）：片基反射光晕改用三个圆对称高斯叠加（规格第 19.2 节），乳剂散射核改成像素区间积分，DIR 拟合公式补跨层项，第三层校验加尺度一致性（D-35 补充二）
- [x] **颗粒口径**（2026-11-25 完成）：手册的 Status M 颗粒度换成染料量的颗粒度，富士单个 RMS 按视觉密度换算，第三层校验加 `negative_granularity`（规格第 19.4 节，D-35 补充二）

**第 2 批**：

- [x] **颗粒真实度**（2026-11-25 完成）：空间相关核由“白噪声 ⊗ 染料云 ⊗ 像素面积”推出，幅度按手册 48 μm 孔径定，UX-06 的 2×/4×/8× 从 1.53 到 6.0 μm/px 都 ≤ 0.6%（规格第 19.4 节，D-35 补充三）。原来这一条里的“多尺度染料云团簇”有文献线索、没核对到原文，“印放微柔化”相纸没有 MTF 数据，都不做（D-35 补充三）
- [x] **DIR 大核**（2026-11-25 完成）：扩散大的在整图坐标对齐的低分辨率格子上算，64 px 截断没有了，Pro 400H 拖负片 p50 由 5.6 到 4.2 ms、4500 万像素出图由 0.59 到 0.32 s；p95 没有安静时的数，要重测（规格第 19.3 节）。富士三款低频平台的实拍 A/B 图项目所有者看过，维持现在的理解
- [x] **120 中画幅**（2026-11-25 完成）：编辑状态加画幅（135、645/66、67、69），参数栏“负片”节加分段胶囊（规格第 19.1 节、`film-data.md` 第 5.2 节、SIM-03）

**第 3 批**（2026-11-26 完成，合并进 main；四项原排在下面专项的 Phase 2、Phase 3，已从那里划掉）：

- [x] **半格与 Super 16 画幅**（2026-11-25 完成）：编辑状态和场景光源一起升第 6 版（分支上原定第 5 版，合并进 main 时让给阶段 3 黑白、顺延，见 `film-data.md` 第 5.4 节）；Super 16 按 SMPTE 201M-1996 的 12.35 mm、半格按 ISO 1007 的 24 mm；光晕在最小画幅上的截断和不圆修了；分块无缝、UX-06 ≤ 0.54%（规格第 19.1、19.2 节，D-35 补充四）
- [x] **场景标准光源**（2026-11-25 完成；2026-11-30 由色温、色调取代并删除，见下面的基础调参专项，D-43）：匹配胶片（默认，逐位不变）、D55、D65、3200 K、标准光源 A，还原灯光卷 500T / 200T 和日光卷的色温性格（规格第 4.5、18.3 节，D-28、D-29 补充）；黑白负片也接上了：每种光源下五种滤镜各一张表，不偏色、按光谱改变明暗（规格第 22.2 节）。RAW 白平衡滑块没做（D-29）
- [x] **RAW 高光恢复**（2026-11-26 完成）：没饱和的值原样保留，饱和的通道按没饱和的通道估计（Zhang & Brainard 2004），默认开、没有开关（输入转换规格 v6 第 4.6 节，D-24 补充二）。269 张样张里印片 ΔE76 > 2 的像素超过 1% 的 16 张
- [x] **RAW 去马赛克**（2026-11-26 完成）：绿用方向 LMMSE（Zhang & Wu 2005）、红蓝用绿引导的残差插值，替换 rawler 的 PPG，34 张样张 CPSNR 38.8 → 41.8 dB（`docs/specs/demosaic.md`，D-20 补充二）

**成片质量与美观性四阶段优化升级专项**（2026-11-26 立项，总开发计划见 [`docs/image-quality-upgrade-plan.md`](image-quality-upgrade-plan.md)，D-41；已收编原「暂缓」与「跨品牌颗粒锚点定标」，并与 D-39 阶段 3 黑白暗房清晰接力版本号。立项时也收编了原「第 3 批」，第 3 批随后合并进 main，那四项已在下面划掉）：

- [x] **Phase 1：开箱观感与输出链路升级**（2026-11-26 完成）：
  - **智能匹配默认印放介质（修订 D-34）**：彩色负片胶片包维持 `format = 3` 新增可选 `recommended_paper`——人像 5 款（Portra 160 / 400 / 800、Pro 160S / 400H）→ `kodak-supra-endura`（`DEFAULT_PAPER` 同步切换）、通用/高饱和 7 款 → `kodak-endura-premier`、电影负片 4 款 → `kodak-vision-2383`；桌面端切换负片自动跟随（缩略图亦按各卷推荐介质预览），手动点击任一介质后锁定直至「全部复位」，既有 `.spektrum` 附属文件原值保留。
  - **底片直扫 / 数字反转模式（`PrintOutput::DirectNegScan`，规格第 23 节）与 P0-5 暗部颗粒防偏置（D-35 补充五）**：编辑状态升 `format = 7`（1–6 版无损兼容），内置 `direct-scan-standard`（$\Gamma = 2.20$）与 `direct-scan-soft`（$\Gamma = 1.75$）两档确定性曲线（窄带 `(655, 545, 450) nm` 透射读取 + 固定参考染料基 `33³` 四面体去串色 + 统一标量缩放 + 精确黑点补偿，不做分通道矫正与逐帧漂移），桌面左栏新增「底片直扫」分组、复用右侧印放曝光与 CMY 滤色并补齐中英双语与 EXIF；`NegativeStage` 新增 $C^1$ 低密度颗粒包络 `smoothstep(0, 3*sigma_px, c)`，暗部偏置降至 `ΔE00 = 0.0020 / 0.0136`（≤ 1.0）。
  - **反转片精修（D-35 补充五 / D-39 补充）**：解耦 DIR 对角扩散与非对角局部层间，修复 `pack` 归零 `Astia 100F` / `Ektachrome E100` / `E100VS` 层间 DIR 的问题；`reversal_scan` 末端补温和 SDR 高光肩部（$k = 0.82$、$x \le 0.82$ 逐位不变，坚守 D-39 原厂白平衡）。
  - **验证结果**：`check` 38 册 141 项、`chain-check` 41 对 360 项全过（7 款静物负片默认 CIE 224 中位彩度比均值升至 `0.945`、直扫 `1.113` 且 $L^*(-3\text{ EV}) \le 2.5$）；macOS Metal 与 Linux Docker lavapipe 双后端 `clippy` 零警告且 `436/436` 全过、`aarch64-apple-ios` 与双 `cargo deny` 全过；集中更新 5 张负片 + 3 张反转片金样图并新增 3 张底片直扫金样图（黑白/输入/显示/导出金样图逐字节不变）；实测性能见 `docs/measurements/2026-11-26-phase1-macos.md`（底片直扫引擎拖印放 `p95 6.63 ms`、桌面 `--bench` 拖印放 `p95 7.06 ms`、45 MP 出图 `362.4 ms`；默认光学 45 MP 出图 `384.4 ms`、桌面 `--bench` 守住 D-40 60 Hz 硬底线）。
- [x] **Phase 2：胶片核心色彩化学层升级**（2026-11-26 完成）：
  - **C-41 静物负片有色成色剂（橘色色罩）副吸收抵消（修订 D-31，规格第 24.1 节）**：完全从每款官方手册自有的 `dmin(λ)` 提取底雾基准、分离短波 UV 吸收剂并分账红橙/黄成色剂包络，8 参数联合 LM + ISO Status M 副吸收正则求解净染料光谱，保证中灰严格守恒（`< 1e-15`）；VISION3 250D / 200T / 500T 盲拆检验全部通过（灰阶 `0.07–0.21`、色均 `1.34–1.37`、p95 `3.48–4.40`），12 款静物负片中灰残差降 12%–35%，打破染料同质化。
  - **非线性竞争释放 DIR + 前向中性补偿 + 1D MTF 彻底解耦 + 可审计分档不对称先验矩阵（修订 D-35，规格第 24.2 节）**：统一第一阶段显影度 $a_j \in [0, 1]$ 与 Hill / QDI 竞争释放律，以 4096 点前向中性补偿表取代旧 `DirRawCurve` 与 `dir_sign`（大面积灰阶精确不变、永久消除 `DirNonMonotonic`）；依据公开文献与厂商定位在 `stocks.toml` 建立 23 卷四档洁净室不对称先验矩阵。
  - **富士第 4 青感层（CL 捐助层）原生建模与场景光源全覆盖（规格第 24.3 节）**：从 4 份 SHA-256 校验的富士官方 PDF 增量提取 `cyan_sensitive` 虚线（`Pro 400H`、`Superia X-TRA 400`、`Pro 160S`、`Pro 160C`；核实 `Fujicolor C200` 仅三层实线不启用），接入 L1 全 `SceneLight` 第 4 曝光表与 L2 红层抑制耦合，GPU 侧全部打包进既有 `vec4`/`rgba32float` 的 `.w` 通道（零额外纹理/零额外 Pass）；~~场景标准光源 / 色温错配~~（第 3 批已完成，本次补齐第 4 层全光源覆盖）。
  - **版本与验证结果**：`FilmStock` 升 `format = 4`（当时兼容 v2 / v3；2026-11-27 起只读第 4 版，D-41 补充六），`EditState` 维持 `format = 7`（全 v1–v7 迁移单测全过）；`check` 38 册 141 项、`chain-check` 41 对 362 项全过（7 款静物负片饱和色卷间平均 ΔE00 在 `Endura Premier` 达 `4.70 / 4.98`、在底片直扫达 `4.84 / 6.17`，远超 `≥ 3.2` 门禁；CIE 224 最大色相偏降至 `77.05°`；26 卷 MTF 全绿）；macOS Metal 与 Linux Docker lavapipe 双后端均 `440/440` 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；集中更新 11 张彩色金样图（黑白/输入/显示/导出金样图逐字节不变）；实测性能见 `docs/measurements/2026-11-26-phase2-macos.md`（45 MP 出图 `326.8–399.0 ms`，桌面 `--bench` 4 层 Pro 400H 仅比 Portra 400 多 `+0.11 ms`，全面守住 D-40 与 PERF-03 红线）。
- [x] **Phase 3：RAW 源头画质与暗房质感精修**（2026-11-27 完成）：
  - ~~RAW 去马赛克算法升级 + DNG/RAW 物理高光重建~~（第 3 批已完成，见上）；~~半格与 16 mm 画幅收口~~（第 3 批已完成半格与 Super 16，见上）；
  - **`VISION 2383` 电影正片放映厅 LAD 白适应与 3 通道窄带加法印片灯（D-28 补充二，规格第 25.1 节）**：按 Kodak H-1-2383 官方 gross Status A LAD `(1.09, 1.06, 1.03)` 定时，以 5400 K 黑体近似氙灯透过 LAD 灰片作影院白适应点（Bradford 至 D65）+ 清片基最大通道标量归一（LAD 中灰 `[0.1099, 0.1099, 0.1098]` `ΔE00 = 0.0112`、暖白高光 `[1.000, 0.983, 0.837]`、−2 EV 青冷暗部 `B/R = 1.2028`），L3 印放表采用 UV 截止 `(685, 548, 455) nm` FWHM `35 nm` 3 通道窄带加法印片灯（复用 `33³` LUT，零运行期开销），第三层校验新增 4 卷 VISION3 `print_film_lad` 专项全过；
  - **实体反射相纸可选表面质感（D-28 补充二 / D-29 补充二，规格第 25.2 节）**：默认 `Clean`（100% 理想纸基白、零眩光，既有 30 张金样图逐字节不变），新增 `Glossy`（`0.5%` / `98.5%`）、`Lustre`（`1.2%` / `97.0%`）、`Matte`（`2.5%` / `95.0%`），同时覆盖彩色与黑白反射相纸（彩色在 L5 `65³` 扫纸表建表期吸收，黑白在 `bw_print_stage` 线性映射，零运行期开销，`ModelCache` 纳入 `surface` 键与 `trim_caches` 回收）；`EditState` 升 `format = 8`（v1–v7 无损迁移全过）；桌面右侧印放节接入 `ui::PillSwitch` 胶囊并同步预设、剪贴板、舞台配方、EXIF 与中英双语（电影正片/底片直扫/反转片隐藏并保留原值）；
  - **跨品牌颗粒锚点收口（D-35 补充七，规格第 25.3 节）**：核实无官方双标 RMS+PGI 文献桥，实测 16 款彩色负片在 ISO 5-3 净视觉密度 1.0 处等效 48 μm 视觉 RMS 已自然收口（`Portra 160 / Pro 160S = 0.7933`、`Portra 400 / Pro 400H = 0.9086`、`UltraMax 400 / Superia 400 = 1.1751`），维持 `template_pgi = 34.0` 不动并新增 `cross_brand_granularity` 回归门禁；
  - **验证结果**：`FilmStock` 维持 `format = 4`；`check` 38 册 141 项、`chain-check` 41 对 363 项全过；既有 30 张金样图逐字节不变、新增 2 张 Phase 3 金样图；macOS Metal 与 Linux Docker lavapipe 双后端均 `450/450` 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；实测性能见 `docs/measurements/2026-11-27-phase3-macos.md`（45 MP 出图 `314.0–413.3 ms`，桌面 `--bench` 拖 2383 印放 `p95 6.74 ms`、拖负片 `p95 12.06–12.37 ms`，内存趋势 `+0.000 MiB/min`，守住 D-40 与 PERF-03 红线）。
- [x] **Phase 4A：物理毫米坐标晶体 / 染料云预计算瓦片颗粒（2026-11-27 完成，D-35 补充八、D-38 补充二、规格第 26 节）**：
  - 全量替换旧像素网格滤波噪声，在物理毫米坐标（`256 × 256` 纹元、`1.5 μm/纹元` 覆盖 `384 μm × 384 μm`、`17` 档单调共享显影）上构建泊松涂布三速级卤化银晶体群 + C-41 Jarvis 扩散饱和平顶 / E-6 二显留存逆序 / 黑白 Nutting 4 阶超高斯单色银粒模型，覆盖全部 3 类胶片与全部 6 个 `Frame::ALL`（7 种物理画幅）；
  - 采用两级 GPU 加速架构：Tier 1 经 `grain_tile.wgsl` 11 个 Compute 入口生成精确零均值 Q14 `i32` 2D SAT（`S[256, 256] ≡ 0` 跨后端逐位成立、零浮点漂移，4 卷 LRU 池 ≤ `51 MiB`）与 48 μm 圆孔径弦积分标定；Tier 2 经 `grain_bake.wgsl` 按当前帧 `pt` 预烘焙自适应步长（`1 / 2 / 4`）`Rgba32Float` 2D 数组纹理（2 槽 LRU，峰值 `36 MiB`，原写 22.5 MiB；2026-11-27 改为半精度存储加手动插值，峰值 `18 MiB`，D-35 补充十），渲染期采用 3 层 3-着色互斥 $D_4$ 正交旋转单纯形无缝拼接 + 三通道独立 `ch_hash = tile_ch` + 标量化 `dot` 双线性读取与 P0-5 防偏置包络回转密度域；`grain == 0.0` 零分配，`Stage::release_caches` 接入 `Scheduler::release_caches` 一键回收显存；
  - **版本与验证结果**：`FilmStock` 维持 `format = 4`、`EditState` 维持 `format = 8`；`check` 38 册 141 项、`chain-check` 41 对 363 项全过（19 卷 `negative_granularity` 相对差 ≤ `1.80%`、7 尺度孔径 ≤ `4.44%`；`direct_scan_shadow_grain` 纯黑 `L* = 0`、−3 EV 偏置 `0.0034 / 0.0068 ΔE00`；`cross_brand_granularity` 完整承接 Phase 3）；UX-06 18 组（含 Super 16）标准差差 `-0.29% .. +3.13%`（≤ `4%`）；集中刷新 16 张胶片链金样图（16 张输入/显示/导出金样图逐字节未变）；macOS Metal 与 Linux Docker lavapipe 双后端均 **`450/450`** 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；实测见 `docs/measurements/2026-11-27-phase4a-macos.md`（M1 Pro 换卷建表 `11.8–33.6 ms`、预烘焙 `0.82–1.70 ms`（64² 网格；预览和出图用的 128² / 256² 是 2.3–3.8 ms）、45 MP 出图 `329.2–437.5 ms`、拖负片交互 `p95 6.77–9.65 ms`、桌面 `--bench` 合计 `p95 5.03–11.50 ms`、内存趋势 `+0.000 MiB/min`，全面守住 D-40 与 PERF-03 红线）。
  - **2026-11-27 审计后修正**（审计报告 `audits/2026-11-27-image-quality-phase4a-audit.md`）：
    - 颗粒原先每隔 384 μm 重复一次（单纯形边长是瓦片周期的两倍），着色公式也写错了。现在边长改成 192 μm，着色改成 `(vx + vy) mod 3`，重刷 16 张金样图（`5ce6e71`）；
    - 左侧胶片栏缩略图批次关颗粒，每批从 0.8 秒降回约 0.1 秒；
    - 颗粒度第三层校验的基准改为 15 条带平均（D-35 补充九，`09aba04`）。现在最坏 `1.88%`（VISION3 200T 蓝层净密度 0.5），7 尺度孔径 ≤ `4.12%`，UX-06 18 组 `+0.10% .. +3.40%`；全量测试 452 项通过；
    - 性能按同条件 A/B 重新记：和 Phase 3 比，拖负片 p50 `4.34 → 7.63 ms`，丢了 120 Hz 加分线；45 MP 出图 `288 → 390–413 ms`，修正单纯形边长后又多 15–19 ms。都在硬预算内。上面原写的“全面守住”只对硬预算成立。
- [ ] **Phase 4B–4D：微质感与光谱天花板其余子项（按需子会话 4B–4D）**：4B 多层光学传输片基光晕；4C 宽域光谱重建与宽松许可相机 SSF 先验（开工时重审 D-23、D-24，并评估 DNG `ProfileHueSatMap` 与高 ISO 彩噪轻度抑制）；4D HDR 预览与导出管线（重审 D-02）

没有批次的：

- [x] **基础调参扩展与既有参数重构专项**（2026-11-30 立项，2026-12-01 完成，专项方案见 [`docs/basic-adjustments-plan.md`](basic-adjustments-plan.md)，审计见 `audits/2026-11-30-basic-adjustments-plan-audit.md`，D-43；SIM-03、SIM-04、WEB-03）：新增色温、色调、反差、高光、阴影、色彩、色彩深度 7 项，删除场景光源，DIR 固定 1.0 并移除滑块，光晕重做（两组统计光晕源 + 高光软阈值 + 只加溢出，0–100 刻度），编辑状态升第 9 版，桌面与 Web 同步
  - [x] 阶段 1：书面规格与决策落档（2026-11-30 完成）：胶片模型规格第 3.4、4.5、7、18.3、19.2、19.3、24.2 节和新增第 27 节，输入转换规格 v7 第 3.4 节，胶片数据格式第 5.7 节，决定记录 D-43 及 D-24、D-28、D-29、D-35、D-37、D-39、D-42 的补充；需求、架构、界面规范、Web 计划、AGENTS.md 同步
  - [x] 阶段 2（2026-12-01 完成；光晕定稿常量 $g_0$ 系数 0.18、$g_{\max}$ 1.30，色彩深度 $C_0$ 维持 0.18，见胶片模型规格第 19.2、27.3 节与 D-43 补充）：`spektrum-core` 引擎（`edit` 第 9 版与 `migrate_8_to_9`、删除 `SceneLight`、DIR 固定 1.0、输入转换的 `halation_stats`、所有模式共用光晕统计与光晕图缓存、7 项新参数与新光晕的 f64 参考 + WGSL + 探针）；真实样张目视核验新光晕常量和色彩深度的 $C_0$，项目所有者确认后按 QA-04 刷新 16 张胶片金样图；`spektrum-digitize` 收口（删 `scene_light`，重新生成 `chain.toml`）；Metal 与 lavapipe 双后端全绿
  - [x] 阶段 3（2026-12-01 完成；新参数栏浅色、深色截图在 `bench-out/2026-12-01-stage3-ui/`，观感待项目所有者过目）：桌面端（`theme.rs` 色温 / 色调渐变令牌、`editor/param.rs` 与 `editor/mod.rs` 新排布、`locales/app.yml` 双语）与 Web 端（`spektrum-web-render` 协议、`web/` 面板 / 类型 / URL 配方 v1 → v2 / 双语 / SEO 页）同步；端到端核查预设、v1–v8 历史文件迁移、剪贴板、撤销重做、100% 缩放无接缝、黑白逐位灰度
  - [x] 阶段 4（2026-12-01 完成，[`docs/measurements/2026-12-01-basic-adjustments-macos.md`](measurements/2026-12-01-basic-adjustments-macos.md)）：性能基准 60 Hz 硬底线全部通过（拖动帧引擎 p95 ≤ 10.5 ms、预览链路 p95 ≤ 9.9 ms、45 MP 出图 ≤ 506 ms；120 Hz 加分线命中负片缓存的拖动达到，拖负片 / 色温 / 光晕在电池与高负载下没达到，改动前同条件同样没达到）；打开 2400 万 / 4500 万像素照片时光晕源统计约 9–12 / 11–13 ms，拖色温每帧光晕源约 0.74 ms，内存多 2–9 MiB；桌面基准加 `temperature` / `halation` / `tone` 三个目标并补上参数栏滚动；Metal 与 lavapipe 全量测试、iOS clippy、双 `cargo deny`、`web/` 四项检查全过

- [ ] **胶片库扩容、彩色正片（反转片）与黑白暗房专项**（2026-11-26 立项，专项方案见 [`docs/film-expansion-plan.md`](film-expansion-plan.md)，D-39）：
  - [x] 阶段 0：候选彩色负片、彩色相纸/电影正片、彩色正片（反转片）与黑白胶片/相纸官方 PDF 手册检索与曲线完备度盘点（2026-11-26 完成并经项目所有者拍板，入库 20 款，名单见专项方案 2.4.7、D-39 补充）
  - [x] 阶段 1：先给 `spektrum-digitize` 补上加密 PDF（空用户密码）和 LZW 的读取，再不动引擎完成新增彩色负片（VISION3 50D、Pro 160C、Pro 800Z、C200、Pro Image 100）与彩色相纸（Supra Endura、Ultra Endura、Fujicolor Ever-Beauty Paper Type II）的数字化、打包与全量三层校验
    - 进展（2026-11-26）：工具的解密和 LZW 做完；8 份手册都读了，入库 7 款（共 22 款胶片包，原有 15 款逐字节不变），桌面胶片栏、「关于」页跟上。项目所有者定了 VISION3 50D 借 250D 的 MTF、Pro Image 100 单独成系列、Ultra Endura 染料图按 350–700 nm 读，Pro 800Z 校验不过、暂不收（见专项方案 3.3 节、D-39 补充）。第二层 85 项、第三层 165 项全过；macOS 本地 fmt、clippy、`SPEKTRUM_REQUIRE_GPU=1` 的全部测试通过，既有金样图逐位不变；Linux（lavapipe）没跑
  - [x] 阶段 2：引擎、工具与桌面 UI 支持彩色正片（`StockKind::Reversal`，单一标量曝光锚定保原厂色偏、DIR 符号翻转、透射直扫、界面方案 A），上线首批经典反转片（Velvia 50、Provia 100F、Ektachrome E100、Astia 100F、Kodachrome 64、Velvia 100、Ektachrome E100VS）
    - 完成结果（2026-11-26）：规格（`film-model.md` 第 21 节、`film-data.md`）、`spektrum-core`（递减 Status A 反向牛顿法反解、`dir_sign`、`PrintOutput::DirectScan` / `reversal_scan`、`ModelCache::reversals` 与 `trim_caches`）、`spektrum-digitize`（7 款全部数字化并过 29 册 119 项第二层与 27 组 221 项第三层校验；原有 22 款胶片包零改动）、`spektrum-desktop` 方案 A（左栏新增彩色正片组、选中正片隐藏/禁用印放区并保留 `EditState.print` 原值不升版、导出 EXIF 与关于页适配、中英双语）全部落地。macOS Metal 与 Linux Docker lavapipe 双后端 `clippy` 零警告且 377/377 全过、`aarch64-apple-ios` 与双 `cargo deny` 全过，既有 5 张负片金样图逐位不变、新增 3 张反转片金样图；性能验收见 `docs/measurements/2026-11-26-stage2-reversal-macos.md`（Velvia 50 引擎交互 `p95 6.20 ms`、桌面预览链路 `p95 7.15 ms`、45 MP 出图 `284.6 ms`，双达 D-40 60 Hz 硬底线与 120 Hz 加分目标）
  - [x] 阶段 3：引擎、工具与桌面 UI 支持黑白负片与可变反差黑白相纸（`StockKind::BwNegative` / `BwPaper`，光谱级镜头色滤镜无/黄/橙/红/绿、单色银盐颗粒、Grade 00–5 反差插值，胶片包升 `format = 3`、编辑状态升 `format = 5`），上线首批经典黑白胶片（Tri-X 400、T-Max 100、T-Max 400；缺 MTF 或颗粒数据的 Ilford 胶片和 Acros 暂不收）与 Ilford Multigrade V RC Deluxe、Multigrade FB Warmtone 相纸
    - 完成结果（2026-11-26；真 DNG 对比图在本地 `bench-out/2026-11-26-stage3-bw-compare/`，等项目所有者目检）：开工前项目所有者定了绿镜改用 Kodak WRATTEN 2 No. 58、滤镜光谱写进黑白负片的胶片包、MG FB Warmtone 先按中性、显影取 D-76 最接近推荐时间的已印曲线、正常曝光点 lg(8.125/ISO)，并改写 D-38 第 4 条（移动端不加密公开胶片包），见 D-38、D-39 补充。规格（`film-model.md` 第 22 节、`film-data.md` 第 3.2、5.3 节）、`spektrum-core`（`film::bw`：五种滤镜的 TTL 曝光表、净银密度曲线、32768 点号数表与号数插值、中灰闭式锁定；`NegativeStage` 单色颗粒、`bw_print_stage`；`ModelCache` 黑白相纸池；`EditState` 第 5 版与 1–4 版无损迁移）、`spektrum-digitize`（9 份手册：3 款柯达黑白负片、2 款 Ilford 相纸（MG V RC 是位图，手工描）、4 片 Kodak 滤镜（配方加 `rotate = 90`）；第二层 38 册 141 项、第三层 31 组 247 项全过；原有 29 款胶片包只改 `format` 一行）、`spektrum-desktop`（左栏黑白负片 / 黑白相纸分组、右栏镜头滤镜胶囊与反差号数滑块、EXIF / 预设 / 剪贴板 / 关于页、中英双语）全部落地。macOS Metal 与 Linux Docker lavapipe 双后端 `clippy` 零警告且 398/398 全过、`aarch64-apple-ios` 与双 `cargo deny` 全过；既有 8 张彩色金样图逐位不变，新增 3 张黑白金样图。性能见 `docs/measurements/2026-11-26-stage3-bw-macos.md`（Tri-X 引擎拖负片曝光 `p95 7.83 ms`、桌面预览链路 `p95 5.49 ms`（拖印放 `7.64 ms`）、45 MP 出图 `298.8 ms`，守 60 Hz 硬底线，预览链路也在 120 Hz 加分线以内）。
- [ ] **拍真胶片冲印扫描对照验证**（需求第 8 节）

### 输入、显示与格式扩展

- [ ] **HDR 预览和导出**
- [ ] **RAW 与图片格式扩展**：富士 X-Trans/RAF 原生支持；随 `rawler` 上游发版复查机内缩小 RAW（佳能 sRAW/mRAW 等）与新机型（D-20 补充）；HEIC 输入（需确认宽松许可解码方案）
- [ ] **扫描负片的数字印放**：支持翻拍/扫描负片输入（扫描校准、去片基色罩等）

### 平台与协作

- [ ] **Web 端开源在线暗房专项（本仓库 GPL-3.0，2026-11-28 定稿，D-42，总开发计划见 [`docs/web-plan.md`](web-plan.md)）**：
  - [x] **W0 引擎 `wasm32` 兼容与真实浏览器 Go/No-Go 验证闸门（2026-11-28 完成，三浏览器全量通过）**：`Stage: wgpu::WasmNotSend`、4 处 `std::thread::scope` 串行退路及逐位一致单测、`deny*.toml` 增 `wasm32`、`crates/spektrum-web-render` 原型（`wasm-opt -O3` 后 `1.83 MiB` / `gzip -9` `866.6 KiB`）在 M1 Pro 的 Chrome 152 / Safari 27.2 / Firefox 152.0 全部于 Dedicated Worker + `OffscreenCanvas` 一次跑通：纯 GPU 批测拖印放 `2.57–3.50 ms`、拖负片 `8.02–8.63 ms`、真实 `rAF` 120 帧稳锁 60 Hz 零积压（守住 D-40 ≤ 16 ms 硬底线），45 MP 分块出图 `323–617 ms`（≤ 2000 ms），金样图 8 位不一致率 `≤ 0.008%`、QA-02 `≤ 0.0027` 码值；实测底片直扫单线程建表 `4.1–4.5 s`（支撑 W1/W2 OPFS 建表缓存），详记于 [`docs/measurements/2026-11-28-web-w0-macos.md`](measurements/2026-11-28-web-w0-macos.md)
  - [x] **W1 三层共享抽离与双 Worker RAW 闭环（2026-11-28 完成）**：抽出 `crates/spektrum-photo`（常规解码、EXIF、内嵌预览 `StagePreview` 与 JPEG 95 / 16 位无损 TIFF 导出打包，严格零 `rawler`）、下沉 `ParamSpec` 与 `StockGallery::build_states` 至 `spektrum-core`、`spektrum-raw::decode_bytes` 内存入口逐位一致且桌面 `--bench` 零退化；落地双独立 WASM（`spektrum-web-render` `brotli 882.5 KiB` 常驻零 `rawler` + `spektrum-web-raw` `brotli 1.05 MiB` 按需懒加载与 `terminate()` 秒取消/15 s 空闲回收）与 `web/`（Vite 6 + React 19 + TS + Tailwind 3，84/84 依赖 100% 宽松许可、零第三方 CDN）；真机 Arc 实测 Canon CR2 / Nikon 9 款 NEF（含 45 MP Z9）全链路跑通，并经批准在 `vendor/rawler-0.8.0` 以 2 行 `#[cfg(not(target_arch = "wasm32"))]` 补丁修通 Canon CR3 `Instant::now()` WASM 陷阱，详记于 [`docs/measurements/2026-11-28-web-w1-macos.md`](measurements/2026-11-28-web-w1-macos.md)
  - [x] **W2 React + Tailwind 悬浮磨砂暗房工作台（2026-11-28 完成）**：1:1 复刻 [desktop-ui.md](design/desktop-ui.md) 与 `theme.rs` 中性零饱和浅/深双套令牌（`web/src/styles/tokens.css`，8 级毛玻璃层次、1 px 顶内高光、同心圆角、100% 不透明默认 18% 暗房中灰衬底与 `18 px` 装裱边距，零业务硬编码色值）；落地双语单一来源构建校验脚手架（`web/scripts/build-locales.mjs`，桌面 `app.yml` 319 条 + `web.yml` 31 条 = 350 条零误差同步）；上线一体顶栏 + 上三浮卡（左 36 槽实时 GPU 缩略图胶片/相纸选区 + 中暗房舞台 100% 缩放平移/按住 `\` 原图对比 + 右参数工坊 64 px 隔离直方图/全量 `EditState format = 8` 控件/剪贴板 TOML 拷贝粘贴）+ 底照片条与全套快捷键，并修复 `RenderWorker` 缩略图/导出取消重入借用；新增 `lucide-react`（ISC，85/85 npm 依赖 100% 宽松许可，0 第三方外链，打开非 RAW 零下载 `spektrum-web-raw.wasm`）
  - [x] **W3 无限制导出、本地工作流与离线可用（2026-11-28 完成）**：补强 `spektrum-web-render`（`DeviceLostMonitor` 异步监听 `device.lost`、导出 EXIF 配方名 100% 对齐桌面含黑白滤镜/反差号数/纸面质感、纯函数 `parse_toml_json` 结构化区分 `NewerFormat` 与损坏文件、`state_to_toml` / `validate_state_json` / `reset_history`）；上线完整毛玻璃导出模态框（`⌘E` / `Ctrl+E`，JPEG 95 sRGB/P3 与 16 位无损 TIFF sRGB/P3/Adobe RGB、切回 JPEG 自动回落、正片直扫隐藏相纸项、同步用户手势内调用 `showSaveFilePicker()` 流式落盘 + `Blob` 降级 + 舞台内嵌分块进度/取消）；底照片条接入本地文件夹工作流（Chrome/Edge `showDirectoryPicker({ mode: 'readwrite' })` 旁写 `<完整文件名>.spektrum` 与只读降级、`webkitdirectory` 与拖拽文件夹展开、遵循 D-18 遇到高版本/损坏文件严禁覆盖并标「参数不会保存」、非目录/只读自动退回 IndexedDB 轻量指纹持久化）；右侧参数工坊接入「预设」平铺分组（IndexedDB 标准 `EditState format = 8` TOML 存储、保存/命名二次确认删除、持久化「包含负片曝光」开关覆盖预设与 `⌘⇧V` 粘贴、`.spektrum` 导入导出双向互通与纯本地 `/#r=...` URL Hash 配方分享）；上线原生零外部依赖生产期 Service Worker 离线缓存（外壳 + 常驻 WASM + 按需 RAW WASM 与胶片包）、`device.lost` 自动重建恢复照片与历史栈、`RAW Worker` 崩溃隔离提示、2 组 CC0 真引擎本地自托管无 WebGPU 对比拉杆画廊与手机/平板悬浮磨砂下载引导页（D-42 1A）；零新增第三方依赖（85/85 npm 宽松许可、403 条双语词条 0 错误、全工作区 Rust/iOS/wasm32/双 `cargo deny` 全绿）
  - [x] **W4 强 SEO 静态预渲染（68 双语页）、按 OS 导流与合规「关于」页（2026-11-28 完成）**：新增构建期元数据提取脚本 `web/scripts/build-catalog.mjs`（仅读 34 份第 4 版胶片包、排除 `stocks.toml` 且严守 D-27 不泄露 81 点原始光谱数组，建立胶片↔推荐相纸双向内链并同步 `vendor/rawler-0.8.0/LICENSE` 原文与原稿 `/favicon.svg`）与基于 `react-dom/server` (`renderToStaticMarkup`) 的零重型框架 SSG 脚本 `web/scripts/prerender.mjs`，为全部 **76 个静态路由**（`/`、`/zh/`、`/films/`、`/zh/films/`、34×2 单品双语页、`/download/`、`/zh/download/`、`/about/`、`/zh/about/`）产出独立 `<route>/index.html`、`sitemap.xml` 与 `robots.txt`（通过 `VITE_SITE_URL` 一键切换正式域名，不内置示例样张，D-42 补充二）；单品详情页支持桌面端直达 `/?stock=<id>` / `/zh/?stock=<id>` 锁定胶片或相纸、移动端提示导流 `/download/`；按访客 OS 智能高亮 `/download/` 推荐入口并呈现三端能力矩阵；独立 `/about/` 页与暗房内「关于」弹窗完整呈现 GPL-3.0、`rawler 0.8.0` LGPL-2.1 完整文本与 `vendor/rawler-0.8.0` CR3 补丁说明、SIM-06 商标声明、D-27 胶片数据声明与 34 款官方手册出处；暗房路由按需代码分割且 SW 仅在桌面暗房注册，全站统一根绝对路径；新增零第三方 CDN 审计脚本 `web/scripts/check-no-external.mjs` 与通用 Cloudflare Pages (`web/public/_headers`) / Vercel (`web/vercel.json`) 严格 CSP 模板；零新增第三方 npm 依赖（85/85 宽松许可、582 条双语词条 0 错误），本地 `vite preview` 实测桌面与手机（390×844）全端自适应、静态页与移动端零 `.wasm` 下载、0 第三方外链与 0 CSP 报错
  - [x] **RAW 多 Worker 分带并行解码（2026-11-29 完成，D-42 补充三，设计稿 `docs/web-plans/raw-band-parallel.md`）**：高光恢复挪进 `spektrum-raw` 流水线（裁切量化 → 高光恢复 → 转向，桌面输出逐位不变）；`spektrum-raw` 拆出 `prepare` / `band_input` / `develop_band`，`spektrum-core` 公开高光恢复分段接口；Web 端 `RawDecodePool` 用 1 个协调 + 至多 6 个带 Worker，结果与单 Worker 逐位相同。M1 Pro Chrome 解 A7CR（61 MP）到纹理就绪约 6 s → 2.1–2.4 s（闸门 ≤ 2.5 s 通过），见 `docs/measurements/2026-11-29-web-raw-bands-macos.md`；Safari、Firefox 待实测（W5）
  - [ ] **W5 跨浏览器兼容矩阵、Web 基准页与 CI 集成**：`/bench` 基准页（对齐桌面 `--bench`）、macOS / Windows / 双显卡 / Linux 真机实测记录、连续 20 张 45 MP RAW 内存回归、CI 接入 `wasm32` / 前端构建 / npm 宽松许可检查与线上 CSP 配置
- [ ] **移动端双轨闭源版（iOS 先行 → 鸿蒙 / 安卓，独立私有仓库 `spektrum-mobile`，D-38）**：
  - [x] **iOS-M0a 开源引擎前置增强（2026-11-25）**：`input_transform` 升 v5 支持 `Rgba16Float`/`Rgba32Float` 线性浮点输入、`Scheduler` 开放 `RenderBudget` 与 `release_caches`、`FilmLibrary::trim_caches`、新增 `spektrum_core::histogram` 64 档 GPU 直方图、核心错误统一结构化 `code()`、`deny-core.toml` 覆盖 iOS/Android/HarmonyOS 目标
  - [ ] **iOS-M0b～M4（在私有仓库 `spektrum-mobile` 推进）**：跨三端纯 C ABI + `wgpu::Surface` 零拷贝上屏 + 加密胶片包 + SwiftUI 暗房界面 + StoreKit 2 订阅/买断 + 合规代号上架
- [ ] **外部代码贡献机制**：按需要开启外部贡献接收，届时启用授权式 CLA（见 [CONTRIBUTING.md](../CONTRIBUTING.md)）
