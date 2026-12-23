# Komo 文档总索引

> 最后核对：2026-12-23（`main` 基线）。本目录是 Komo 项目的权威文档库；**写代码或改文档前先读 [AGENTS.md](../AGENTS.md) 与本索引，明确每类信息的单一真相源（Single Source of Truth）**。

## 1. 快速导航：查什么看哪份文档

| 你想了解什么 | 权威文档 | 职责定位 |
|---|---|---|
| **开发守则与底线**（洁净室、许可证、提交命令） | [AGENTS.md](../AGENTS.md) | 面向 AI 与开发者的协作铁律 |
| **项目是怎么一步步开发过来的** | [development-history.md](development-history.md) | 完整开发历程（M1→M5→扩容→画质→Web→基础调参→UI 重构）与格式版本演进总表 |
| **要做什么、不做什么、需求验收线** | [product/requirements.md](product/requirements.md) | 产品需求与验收基线（需求编号 `IN` / `SIM` / `UX` / `COL` / `OUT` / `PLT` / `PRV` / `WEB` / `PERF` / `QA`） |
| **现在做到哪一步、接下来做什么** | [roadmap.md](roadmap.md) | 实现路线图：已完成里程碑总表 + 当前剩余待办（Web W5、M6 发版、移动端对接、远期按需池） |
| **模块怎么分、数据怎么流、各端怎么对接** | [architecture.md](architecture.md) | 技术架构：7 个 Rust crate + `web/` + 移动私有仓边界 + 验证与依赖 |
| **为什么这样定、什么时候重新考虑** | [decisions.md](decisions.md) | 关键决定记录 `D-01`–`D-56`（文首附按主题分类的生效状态速查表；历史条目只增不删） |
| **跨平台统一视觉宪法与令牌源**（桌面/Web/官网/移动端） | [design/design-system.md](design/design-system.md) · [design/tokens.json](design/tokens.json) | 工业机械仪器风总纲、5 大材质原语、10 条反模式红线与 W3C DTCG 令牌真相源 |
| **桌面端与 Web 端暗房特化布局与差异** | [design/desktop-ui.md](design/desktop-ui.md) | 继承 `design-system.md`，记录桌面/Web 空间骨架、组件与平台差异 |
| **暗房工作台重构计划（已确认，待实施）** | [design/darkroom-workspace.md](design/darkroom-workspace.md) | UX-09 / D-47 双端四工作页、操作状态、五阶段交付与验收矩阵 |
| **引擎各环节公式、精度阈值与数据结构** | [specs/](#3-引擎书面规格docsspecs) | 12 份底层规格（规格 → f64 参考 → WGSL 探针 → 金样图验证闭环） |
| **性能到底有多快、历次改动有没有退化** | [measurements/README.md](measurements/README.md) | 最新性能基线总表 + 全部历史实测记录索引 |
| **桌面端怎么打包、签名与发版** | [release.md](release.md) | macOS（`.dmg` 签名/公证）与 Windows（便携 `.zip`）打包脚本与 GitHub Actions 发布指南 |
| **历史独立审计报告** | [../audits/](../audits/) | 10 份专项独立审计报告（数据数字化、画质 Phase 1–4A、基础调参、光晕提交、引擎性能与复核补充、胶片仿真质量与复核补充，以及 [2026-12-19 当前仿真与性能复核](../audits/2026-12-19-current-film-simulation-and-performance-audit.md)） |
| **已完结的历史专项施工方案** | [archive/plans/](archive/plans/) | M4/M5、胶片扩容、画质升级、基础调参、Web 计划与 RAW 分带设计原稿（归档备查） |

---

## 2. 当前系统版本与核心数字速查

| 项目 | 当前基线值 | 真相源 |
|---|---|---|
| **Rust 工具链 / Edition** | Rust `1.100.0` / Edition `2024` / `wgpu 30.0.2` / `gpui-kit =0.10.0` | `rust-toolchain.toml`、`Cargo.toml` |
| **Cargo 工作区成员** | 7 个：`komo-core`、`komo-photo`、`komo-raw`、`komo-desktop`（bin `Komo`）、`komo-digitize`、`komo-web-render`、`komo-web-raw` | `Cargo.toml`、`docs/architecture.md` |
| **编辑状态存档格式** | `EditState format = 18`（兼容读取 v1–v17 自动迁移；v18 颗粒只留档位、去掉尺寸，D-56；v17 重定推荐相纸，D-54） | `crates/komo-core/src/edit/file.rs`、`docs/specs/film-data.md` |
| **胶片包数据格式** | `FilmStock format = 4`（仅读 v4） | `crates/komo-core/src/film/stock.rs`、`docs/specs/film-data.md` §3.4 |
| **Web 配方 URL Hash** | URL Hash `v: 3`（兼容 `v: 1` / `v: 2`）；查找表不落盘（2026-12-05 删去二进制模型缓存，D-42 补充五） | `web/src/utils/recipeHash.ts` |
| **胶片与印放介质库** | **29 款**胶片包（12 彩负 + 6 反转片 + 3 黑白负片 + 5 彩色反射相纸 + 1 电影正片 + 2 黑白相纸）+ **2 档**内置底片直扫 | `data/films/stocks.toml` |
| **默认配对** | `kodak-portra-400` → `kodak-portra-endura`（彩负按品类智能匹配推荐介质） | `crates/komo-core/src/film/library.rs`、D-54 |
| **数字化手册与校验** | `data/datasheets/` **41 目录**（37 手册 + 4 WRATTEN 2 滤镜）；二层 `checks.toml` **151/151**；三层 `chain.toml` **305/305** | `data/datasheets/checks.toml`、`data/validation/chain.toml` |
| **金样图** | **33 个文件**（2 显示编码 + 6 导出编码 + 8 输入转换 + 16 胶片链 + 1 RAW 降噪） | `crates/komo-core/testdata/golden/` |
| **Web 静态预渲染页** | **231 个** 7 语路由（33 × 7，含 29 × 7 = **203 个**胶片/相纸专属 SEO 页），零第三方 CDN | `web/scripts/prerender.mjs` |
| **性能硬底线（D-40）** | 400 万像素视口预览链路 **p95 ≤ 16 ms（60 Hz 硬底线）**，引擎 ≤ 14 ms；45 MP 全分辨率出图 **≤ 2 s**（120 Hz / ≤ 8 ms 为高刷机型加分项） | `docs/measurements/README.md`、D-40 |

---

## 3. 引擎书面规格（`docs/specs/`）

| 规格文档 | 当前版本 | 对应代码模块 | 覆盖内容 |
|---|---|---|---|
| [specs/input-transform.md](specs/input-transform.md) | **v8** | `komo-core::input_transform` | 16/8 位整数与线性浮点输入、ICC 解析、DNG 第 6 章相机色彩、RAW 高光恢复 |
| [specs/raw-denoise.md](specs/raw-denoise.md) | **v1** | `komo-core::raw_denoise`、`komo-raw::noise` | 打开 RAW 时的降噪（多尺度 DCT 收缩，彩噪全去、亮度去一半，D-55）、从 CFA 实测噪声参数、用去马赛克标定噪声表 |
| [specs/film-model.md](specs/film-model.md) | **L1–L5 + D-43/D-50/D-54/D-56 + 曲线** | `komo-core::film`、`chain` | 光谱重建（对数域张力样条，D-54）、彩负/反转/黑白/电影正片/底片直扫、纸面质感、乳剂散射、新光晕、层间 DIR（公共图样 × 每卷强度，线性释放）、富士第 4 青感层、成片域双尺度结构颗粒（D-50、D-56：一个参数，强弱和影调按每卷底片算，固定 135 36.0 mm）、自动测光、色温/色调、影调/Oklab 色彩与四通道色调曲线 |
| [specs/film-data.md](specs/film-data.md) | **包 v4 / 状态 v18** | `komo-core::{film::stock, edit}`、`komo-digitize` | 胶片包 TOML 规格、数据版本与 `FilmLibrary`、`EditState` v1–v18 字段与迁移规则 |
| [specs/composition.md](specs/composition.md) | **v1** | `komo-core::composition` | 无损裁剪、固定/自由比例、旋转、镜像、±45° 水平校正的几何映射、线性 Rec.2020 整数直通与 Lanczos-3 重采样、裁剪预览与分块契约（移动端接入见 [specs/composition-integration.md](specs/composition-integration.md)） |
| [specs/border.md](specs/border.md) | **v1** | `komo-core::border` | 外扩胶片边框（135 / 120 / Super 16 片边、手锉暗房片夹、相纸留白、反转片幻灯片框）、40 字形原创解析 SDF 图集与照片确定性指纹 |
| [specs/vignette.md](specs/vignette.md) | **v1** | `komo-core::edit::Vignette` | 构图后四档印放暗角、高光保护与分块坐标 |
| [specs/date-stamp.md](specs/date-stamp.md) | **v1** | `komo-core::date_stamp` | 胶片日期印记：真实当地拍摄时间解析校验、程序化七段电子数字 SDF、自适应右下角安全布局与线性 Rec.2020 光学曝光合成（移动端接入见 [specs/date-stamp-integration.md](specs/date-stamp-integration.md)） |
| [specs/display-encode.md](specs/display-encode.md) | **v5** | `komo-core::display_encode` | Rec.2020 → sRGB / Display P3 / 自定义显示器 Matrix-TRC ICC、方案 A 负分量收域、TPDF 抖动、图块偏移 |
| [specs/export-encode.md](specs/export-encode.md) | **v1** | `komo-core::export_encode` | sRGB / Display P3 / Adobe RGB 的 8 位抖动与 16 位无抖动导出编码、自生成 ICC.1:2022 配置文件 |
| [specs/histogram.md](specs/histogram.md) | **v1** | `komo-core::histogram` | 8 位输出纹理的 64 档 GPU 实时直方图与溢出计数（1,040 B 回读，支持按照片有效区 `image_rect` 裁剪统计，供全端使用） |
| [specs/demosaic.md](specs/demosaic.md) | **v2** | `komo-raw::demosaic` | 平方根白平衡域 2×2 拜耳（方向 LMMSE + 绿引导残差插值）与 6×6 富士 X-Trans（四方向同色归一化梯度 + 绿引导残差插值）去马赛克及跨 Worker 分带逐位等价 |

---

## 4. 文档维护规矩

1. **改实现必同步活文档**：需求、路线图、架构、规格或决定有实质变更时，在同一次提交中更新对应的活文档，不要另起新的 `*-plan.md` 长期堆积在 `docs/` 根目录。
2. **决定只增不删**：推翻或修订既有决定前须经项目所有者确认；修改时在 `decisions.md` 原条目更新状态、顶部速查表同步刷新，并在末尾新增或补充条目。
3. **规格路径保持稳定**：`crates/` 与 `web/` 中大量源码注释直接引用 `docs/specs/*.md`、`docs/architecture.md`、`docs/decisions.md` 的文件名与章节号，不要随意重命名核心文档路径。
4. **阶段计划用完归档**：后续新开大型专项（如 Web W5、M6、Phase 4B–4D）若需临时施工稿，完成后应将结论沉淀进活文档与 `development-history.md`，原施工稿移入 `docs/archive/plans/` 或清理。
