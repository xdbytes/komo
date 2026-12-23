# Komo 实现路线图

> 状态：**2026-12-06 总览，2026-12-13 补充 UX-09 专项计划**。本文件是 Komo 当前的**进度总览与待办清单**；详细开发脉络与历史验收流水请查阅 [development-history.md](development-history.md)，历史性能实测见 [measurements/README.md](measurements/README.md)。
>
> - 排期原则（2026-11-25 项目所有者定）：不再设“1.0 之后才能做”的时间门槛，下方「按需开发需求池」中的条目随时可与 M6 / Web W5 穿插推进；开工前按规矩确认范围与涉及的决定记录。
> - 写着“开工前要定”的事项，到期前先问项目所有者，定了再动手。

---

## 1. 当前总体状态（2026-12-06）

**胶片仿真引擎（`komo-core` / `komo-raw` / `komo-photo` / `komo-digitize`）、开源桌面端（`komo-desktop`）与开源 Web 端主体（`komo-web-*` / `web/`）已全部开发完毕，并已完成第一性原理瘦身与线上部署，当前正式进入 M6（1.0 公开构建与三平台 CI 收口）与 Web W5 验收阶段**：

- **引擎与画质**：覆盖 4 条完整渲染路径（彩负光学印放 / 彩负底片直扫 / 彩色正片反转直扫 / 黑白暗房）、21 款拍摄胶片和 8 款印放介质（整链校验 305/305，D-53、D-54、D-56）（`FilmStock format = 4`）、`EditState format = 18`、对数域张力样条光谱重建与按专利重定的彩负层间效应（D-54）、打开 RAW 时的自动降噪（D-55）、按每卷手册算强弱和影调的颗粒（D-56）、`input_transform` v8、反转片 D65 视觉中性、D-43 基础调参 + 单段光滑光晕与 Phase 3 物理相关核颗粒（2026-12-05 按第一性原理撤回 D-45 统计校正、Phase 4A 瓦片颗粒、DIR Hill 非线性、反转片高光肩部等低性价比复杂度，代码大幅瘦身且预览更稳更快）；
- **双端界面与多语**：桌面端与 Web 端统一落地 **工业机械仪器风跨平台设计宪法（Titanium 暗钛默认 / Silver 轻暖银白双主题，D-44）** 与 `tokens.json` 令牌单源生成，平行对齐全部核心暗房交互，完成 **中 / 英 / 韩 / 俄 / 德 / 西 / 日 7 语本地化**（Web 含 **231 个** 7 语静态预渲染路由），并在 M1 Pro 上全面通过 60 Hz 预览硬底线与 ≤ 2 s 45 MP 出图门禁；
- **发布与线上进展**：Web 端已通过 Cloudflare Workers 部署上线（`app.komocam.com`，带严格 CSP 与 WASM 内容版本号缓存）；GitHub 远端 `xdbytes/komo` 与中文开源 README 已就绪，三平台 CI（Linux lavapipe / Windows WARP / macOS Metal）正在最后联调收口；
- **下一步核心主线**：确认三平台 CI 全绿、推进 **Web W5 剩余验收**（`/bench` 基准页、跨浏览器真机矩阵、CI 集成）与 **M6 桌面版 1.0 公开发布**（Win/Linux 真机基准、Certum 证书、Velopack 打包签名公证、洁净室复查），并同步推进独立私有仓库 `komo-mobile`（移动端）。

---

## 专项计划 · 桌面端与 Web 端暗房工作台重构

**2026-12-13 已完成并双端验收**（UX-09 / D-47）。详见[暗房工作台重构计划](design/darkroom-workspace.md)。

- [x] **阶段一 · 参数工坊**　固定「调整 / 曲线 / 印放 / 边框」，重排推子与直方图，验证 1366 × 768 默认首屏可见八项基础调整。
- [x] **阶段二 · 专业工具**　扩大曲线编辑区，按工艺组织印放，提供七种边框样式缩略图。
- [x] **阶段三 · 工作区**　优化全局顶栏、胶片与相纸选区、观片舱和照片条，配方移至观片舱下沿。
- [x] **阶段四 · 操作连续性**　校验快捷键和焦点、切图与换卷、撤销与粘贴、裁剪返回和小窗口适配。
- [x] **阶段五 · 双端验收**　核对暗钛与银白、七语、四档窗口、既有配方和导出，记录同负载预览性能。

---

## 2. 已完成里程碑总表（详史见 [development-history.md](development-history.md)）

| 里程碑 / 专项 | 完成日期 | 核心交付物 | 关键决定与归档 |
|---|---|---|---|
| **M1 仓库骨架与验证闭环** | 2026-11-22 | Cargo 工作区、GPUI 预览通道原型（p95 `4.18 ms`）、`display_encode` v1 首个验证闭环 | D-01～D-09 |
| **M2 引擎骨架与端到端链路** | 2026-11-22 | Rec.2020 工作空间、`input_transform` v1、`EditState` v1、`Scheduler`、16 位 TIFF、`.komo` 附属文件、双语框架 | D-13～D-18 |
| **M3 光谱引擎与首对胶片** | 2026-11-23 | macOS Display P3、DNG 解码/LJPEG/OpcodeList、`komo-digitize` 与三层校验、L1–L5 光谱模型、Portra 400 → Endura Premier、检查点一 | D-10、D-19～D-33 |
| **M4 空间效果、颗粒与分块** | 2026-11-24 | `NegativeStage`/`PrintStage` 拆分与缓存、散射/光晕/DIR/初版颗粒、全流水线分块与 100% 视图（45 MP `461 ms`）、检查点二 | D-15、D-34、D-35、[归档](archive/plans/m4-plan.md) |
| **M5 完整暗房体验与导出** | 2026-11-24 | 2383 透射正片、6 品牌拜耳 RAW、8 位输入、自动测光、方案 A 收域与 Win/Linux 显示器 ICC、`export_encode` v1、桌面暗房重构（移除试条/对比） | D-36、D-37、[归档](archive/plans/m5-plan.md) |
| **iOS-M0a 移动端引擎增强** | 2026-11-25 | `input_transform` v5 线性浮点、`RenderBudget`/`release_caches`/`trim_caches`、`GpuHistogram` v1、结构化错误码 `code()` | D-38 |
| **审计第 1–3 批物理精修** | 2026-11-26 | 圆形光晕、区间积分散射、颗粒口径、低分辨率 DIR 大核、6 档画幅（S16～6×9）、LMMSE 去马赛克、RAW 物理高光恢复 | D-20/24/35 补充、[审计](../audits/2026-11-25-film-digitization-and-simulation-audit.md) |
| **胶片库扩容 + 反转片 + 黑白暗房** | 2026-11-26 | 全库扩至 34 款（含 7 款反转片、3 款黑白负片、2 款黑白相纸、4 片 WRATTEN 2 滤镜），加密 PDF / LZW 支持 | D-39、[归档](archive/plans/film-expansion-plan.md) |
| **成片质量升级 Phase 1–4A** | 2026-11-27 | 智能默认相纸、底片直扫、C-41 色罩抵消、分卷 DIR（Hill 非线性释放 12-05 撤回，改线性）、富士第 4 青感层、2383 LAD、纸面质感、物理毫米坐标瓦片颗粒（12-05 撤回，回到 Phase 3 像素相关核）+ 100% 拖动降分辨率优化 | D-40、D-41、[归档](archive/plans/image-quality-upgrade-plan.md) |
| **开源 Web 端 W0–W4 + RAW 分带与上线** | 2026-11-29<br>（12-05 迭代） | 引擎 `wasm32` 兼容与三浏览器 W0 闸门、`komo-photo` 抽离、双独立 WASM、多 Worker 分带解码（61 MP ~2.2 s，手机/大疆 DNG 提速 2.3–3.5×）、无限制导出、**266 个 7 语 SSG 路由**、Cloudflare Workers 部署上线（`app.komocam.com`）与 WASM 内容版本号缓存（OPFS LUT 缓存 12-05 删去） | D-42、[归档](archive/plans/web-plan.md)、[分带](archive/plans/raw-band-parallel.md) |
| **基础调参扩展与光晕重做** | 2026-12-01<br>（12-05 化简） | 新增色温/色调与影调色彩 5 项、删场景光源、DIR 后台恒 1.0、`EditState` v9、双端同步与基准回归；12-05 化简光晕软阈值与增益为单段光滑函数（`input_transform` v8，复用面积平均） | D-43、[归档](archive/plans/basic-adjustments-plan.md) |
| **双端工业机械仪器风 UI、平行对齐与 7 语本地化** | 2026-12-01 ～ 12-03 | 跨平台设计宪法（`design-system.md` + `tokens.json` 令牌生成器）、桌面与 Web 8 处功能/交互平行对齐（桌面改用 `GpuHistogram`、Web 连续自由缩放/拖动、精密推子与横向照片条）、升级「中性暗钛镜腔红晕」Logo、确立 **Titanium 默认主题**与 **7 语本地化**（中/英/韩/俄/德/西/日，266 SSG 路由） | D-44、[design-system.md](design/design-system.md)、[desktop-ui.md](design/desktop-ui.md) |
| **深度审计、反转片校中灰、D-45 实验与第一性原理大瘦身** | 2026-12-03 ～ 12-05 | ① 反转片 0 档中灰改 D65 视觉中性（`layer_shift`）、16 位 TIFF 改 Deflate Fast 提速；② D-45 光谱重建统计校正落地并加天光颜色带，实拍验证在霓虹/彩灯偏色后按第一性原理整体撤回，天光重建与真光谱卷间辨识度留作三层检验（363/363 全过）；③ 第一性原理精简清理：撤回 Phase 4A 瓦片颗粒回 Phase 3（净减 ~3,500 行、省 ~79 MiB 显存、p50 显著提速）、DIR 改线性、片基光晕收 4 档、撤回反转片高光肩部、删光晕双遍统计与 Web OPFS LUT 缓存 | D-35/39/42 补充、D-45、[质量审计](../audits/2026-12-03-film-simulation-quality-audit.md)、[性能审计](../audits/2026-12-03-engine-performance-audit.md) |
| **开源发布准备与远端 CI 启动** | 2026-12-05 ～ 12-06 | 建立 GitHub 远端 `xdbytes/komo`，完成中文开源 README（含官网 `komocam.com` / Web 暗房 `app.komocam.com` / 双主题与对比样片），启动三平台 CI 并连续修复 Windows 侧 `clippy`、DX12 FXC `X3500` 与 CRLF 胶片包校验 | D-09、D-11 |

---

## 3. 待办主线一：Web 端收尾（W5）

> 对应需求 `WEB-01`–`WEB-06`、`PERF-01`–`PERF-03`、`QA-01`–`QA-04`，决定记录 D-42。W0–W4、RAW 多 Worker 分带、7 语 SSG 与首次部署已完成。D-53 恢复 Pro 160C 后本地构建为 231 页。

- [x] **正式线上部署配置与上线（`app.komocam.com`）**：已落地 Cloudflare Workers 静态资源部署（`web/wrangler.jsonc`）、严格自托管 CSP（`web/public/_headers`）、`pnpm build` 联动双 WASM/胶片包构建及 WASM 内容版本号缓存（待核对线上构建期已传入 `VITE_SITE_URL=https://app.komocam.com` 以替换 `prerender.mjs` 的占位默认值）。
- [ ] **Web 性能基准页 `/bench`**：对齐桌面 `--bench` 口径（固定视口连续拖动负片/色温/光晕/印放/影调、100% 平移与 45 MP 分块出图统计 p50/p95 与帧率）。
- [ ] **跨浏览器与跨 OS 兼容矩阵实测**：
  - macOS（Chrome / Safari 26+ / Firefox）补测 RAW 多 Worker 分带与完整暗房回归；
  - Windows（Chrome / Edge / Firefox）、双显卡笔记本（核显/独显选择指引）与 Linux 真机实测并记录至 `docs/measurements/`；
  - 连续切 20 张 45 MP RAW 内存回归与 45 MP 16-bit TIFF 流式导出稳定性验证。
- [ ] **Web CI 集成**：在 `.github/workflows/ci.yml` 增加 `wasm32-unknown-unknown` 编译与 clippy、双 WASM 构建校验、`web/` TypeScript 类型检查、`pnpm build`、`check:licenses`、`check:no-external` 及 Playwright 基础冒烟测试。

---

## 4. 待办主线二：M6 发布 1.0（桌面版公开发版）

> 开工前要定：**Windows、Linux 的性能基准机**（需求第 6 节）。（GitHub 远端已定 `xdbytes/komo` 并已开启三平台 CI 联调。）

### 第一步：远端 CI、三平台打包与证书前置
- [x] 建立 GitHub 远端（`xdbytes/komo`）与开源发布门面（中文 README、官网与暗房入口、双主题及对比样片素材）
- [x] 落地 macOS（Velopack + `.dmg`，支持 Apple Developer ID 签名与公证）、Windows（无控制台、内嵌 `Komo.ico`、Velopack `Setup.exe` + `Portable.zip`）与 Linux（`ubuntu-22.04` / glibc 2.35 基线，Velopack x86_64 `.AppImage` + 本地便携 `.tar.gz`）三平台打包脚本（`scripts/package-desktop.py`）、`.github/workflows/release.yml` 及应用内 Velopack 自动增量更新（设置页可关闭，锁定 GitHub Releases 源，`PRV-01` / `D-08` / `D-20`，详见 [release.md](release.md)）
- [ ] 配置 Apple Developer 账号与 6 个 GitHub Secrets，跑通 macOS 签名与公证发版（Windows 与 Linux AppImage 已可独立通过 `Desktop Release` 发版）
- [ ] 跑通三平台 CI 全绿（Linux lavapipe、Windows WARP、macOS Metal）——**进行中**（2026-12-06 已修复 Windows `clippy::result_large_err`、DX12 FXC `X3500` 与 CRLF 胶片包新鲜度校验，待三平台最终全绿确认）
- [ ] CI 增加 `komo-core` 的 `aarch64-apple-ios` 编译检查（同步合入 Web W5 CI 任务）
- [ ] Windows、Linux 真机跑预览基准测试（按 D-40 60 Hz / p95 ≤ 16 ms 硬底线验收，确立基准机；同步验证显示器 Matrix-TRC ICC 读取并按需补齐退回 sRGB 的界面提示）
- [ ] 申请 Windows 代码签名用的 Certum 开源证书（需实名核验，1.0 正式版启用，D-08）

### 第二步：发布验收与打包公开
- [ ] Windows、Linux 真机性能与画质最终验收（PLT-01、QA-03）
- [ ] 按三平台实测填齐最低内存与显存门槛（PLT-02）
- [ ] 7 语界面润色（英文母语润色及韩/俄/德/西/日复查）与引擎 `%{detail}` 错误码本地化复查（UX-08；7 语词条覆盖率已 100% 达标）
- [ ] 完成 1.0 正式签名与发布收口：Windows Certum 签名接入与验证、macOS 签名公证最终验证、Linux AppImage 真机运行与自动更新验证（Velopack 三平台打包与 `rawler` LGPL-2.1 随包附带已落地，D-08 / D-20 / PRV-01）
- [ ] 合规洁净室扫描并存档（D-07）：由项目所有者在 AI 上下文之外准备特征词清单扫描仓库；复查 `cargo deny` 全部依赖许可证
- [ ] 在 GitHub 正式公开发布 1.0

---

## 5. 待办主线三：移动端双轨闭源版（独立私有仓 `komo-mobile`）

- [x] **iOS-M0a 开源引擎前置增强（2026-11-25 完成）**：本仓库已完成线性浮点输入、显存预算/回收、`GpuHistogram`、错误码与三端 `deny-core.toml`。
- [x] **EDIT-01 无损裁剪与单张构图第一阶段（2026-12-13，D-46）**：开源仓库完成 `komo-core::composition` v1（几何、f64 参考、GPU 整数直通 + Lanczos-3 重采样、裁剪预览与分块导出）、`EditState format = 13`、桌面端与 Web 端同轮交互，并输出移动端公开接入文档 [specs/composition-integration.md](specs/composition-integration.md)。
- [x] **VIG-01 印放暗角（2026-12-19，D-49）**：配方 v15，桌面/Web 胶片质感四档，默认关闭，沿用整图与分块合成。
- [x] **CAM-04 胶片日期印记第一阶段（2026-12-13，D-48）**：开源仓库完成 `komo-core::date_stamp` v1（真实当地拍摄时间校验、程序化七段电子数字 SDF、自适应右下角布局、线性 Rec.2020 光学曝光扩散、直方图排除与跨块无缝渲染）、`EditState format = 14`、桌面端与 Web 端边框页同轮交互及 7 语本地化，并输出移动端公开接入契约 [specs/date-stamp-integration.md](specs/date-stamp-integration.md)。
- [ ] **EDIT-01 / CAM-04 第二阶段 + iOS-M0b～M4（在独立私有仓库 `komo-mobile` 推进）**：跨三端纯 C ABI（含构图与日期印记接入）+ `wgpu::Surface` 零拷贝上屏 + 公开胶片包原样明文打包（D-38 补充）+ SwiftUI 实时胶片相机与暗房界面（含原生态触控裁剪与快门日期印记）+ StoreKit 2 订阅/买断 + 合规上架（App 内用品牌型号，商店元数据不含第三方商标，D-38 补充三；随后按需推进鸿蒙 / 安卓）。

---

## 6. 按需开发需求池（不设 1.0 后置限制，随时可按需排期）

### 胶片物理与画质远期天花板（D-41 Phase 4B–4D）
- [ ] **Phase 4B 多层光学传输片基光晕**：从乳剂各层物理深度、片基厚度/折射率与防光晕层波长吸收率推导物理径向 PSF，替换现行手定光晕半径与三层权重
- [ ] **Phase 4C 宽域光谱重建与相机 SSF 先验**：扩展 Rec.2020 单切片至宽色域反射率重建，接入宽松许可的主流相机实测光谱灵敏度（开工时重审 D-23、D-24，参考已撤回的 D-45 的撤回理由，并评估 DNG `ProfileHueSatMap` 与高 ISO 彩噪轻度抑制）
- [ ] **Phase 4D HDR 预览与导出管线**：结合 macOS EDR 与 Windows/Linux HDR 重审 D-02 预览通道，放开反转片/直扫/电影正片 > 1.0 高光余量并支持 PQ / HLG 导出
- [ ] **拍真胶片冲印扫描对照验证**（需求第 8 节）：具备实拍条件后对照冲印扫描样张精调分卷 DIR 先验与跨品牌颗粒基准

### 输入格式与暗房扩展
- [ ] **RAW 与图片格式扩展**：随 `rawler` 上游正式发版（已提前最小移植上游 PR #825 支持索尼 A7M5 / ARW 6.0；已自研 6×6 X-Trans 去马赛克并原生支持富士 `.RAF` 与 X-Trans DNG，D-20 补充三）复查机内缩小 RAW（佳能 sRAW/mRAW 等）与新机型（D-20 补充）；跨平台宽松许可 HEIC 解码
- [ ] **扫描负片的数字印放**：支持翻拍/扫描物理底片输入（扫描校准、去片基色罩）
- [ ] **外部代码贡献机制**：正式公开后若开启外部 PR，启用授权式 CLA（见 [CONTRIBUTING.md](../CONTRIBUTING.md)）
