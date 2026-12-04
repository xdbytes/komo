# Spektrum 实现路线图

> 状态：**已同步（2026-12-01）**。本文件是 Spektrum 当前的**进度总览与待办清单**；详细开发脉络与历史验收流水请查阅 [development-history.md](development-history.md)，历史性能实测见 [measurements/README.md](measurements/README.md)。
>
> - 排期原则（2026-11-25 项目所有者定）：不再设“1.0 之后才能做”的时间门槛，下方「按需开发需求池」中的条目随时可与 M6 / Web W5 穿插推进；开工前按规矩确认范围与涉及的决定记录。
> - 写着“开工前要定”的事项，到期前先问项目所有者，定了再动手。

---

## 1. 当前总体状态（2026-12-01）

**胶片仿真引擎（`spektrum-core` / `spektrum-raw` / `spektrum-photo` / `spektrum-digitize`）、开源桌面端（`spektrum-desktop`）与开源 Web 端主体（`spektrum-web-*` / `web/`）已基本开发完毕**：

- 引擎覆盖 4 条完整渲染路径（彩负光学印放 / 彩负底片直扫 / 彩色正片反转直扫 / 黑白暗房）、34 款经三层校验的胶片与相纸（`FilmStock format = 4`）、`EditState format = 9`、Phase 4A 物理毫米坐标瓦片颗粒与 D-43 全套基础调参 + 新光晕；
- 桌面端与 Web 端均已统一重构为 **工业机械仪器风（Silver / Titanium 双主题，D-44）**，并在 M1 Pro 上全面通过 60 Hz 预览硬底线与 ≤ 2 s 45 MP 出图门禁。
- **下一步核心主线**：**Web W5**（`/bench` 基准页、跨浏览器矩阵与 CI 集成）与 **M6**（建远端、三平台真机验收、Velopack 打包签名与 1.0 公开发布），并同步推进独立私有仓库 `spektrum-mobile`（移动端）。

---

## 2. 已完成里程碑总表（详史见 [development-history.md](development-history.md)）

| 里程碑 / 专项 | 完成日期 | 核心交付物 | 关键决定与归档 |
|---|---|---|---|
| **M1 仓库骨架与验证闭环** | 2026-11-22 | Cargo 工作区、GPUI 预览通道原型（p95 `4.18 ms`）、`display_encode` v1 首个验证闭环 | D-01～D-09 |
| **M2 引擎骨架与端到端链路** | 2026-11-22 | Rec.2020 工作空间、`input_transform` v1、`EditState` v1、`Scheduler`、16 位 TIFF、`.spektrum` 附属文件、双语框架 | D-13～D-18 |
| **M3 光谱引擎与首对胶片** | 2026-11-23 | macOS Display P3、DNG 解码/LJPEG/OpcodeList、`spektrum-digitize` 与三层校验、L1–L5 光谱模型、Portra 400 → Endura Premier、检查点一 | D-10、D-19～D-33 |
| **M4 空间效果、颗粒与分块** | 2026-11-24 | `NegativeStage`/`PrintStage` 拆分与缓存、散射/光晕/DIR/初版颗粒、全流水线分块与 100% 视图（45 MP `461 ms`）、检查点二 | D-15、D-34、D-35、[归档](archive/plans/m4-plan.md) |
| **M5 完整暗房体验与导出** | 2026-11-24 | 2383 透射正片、6 品牌拜耳 RAW、8 位输入、自动测光、方案 A 收域与 Win/Linux 显示器 ICC、`export_encode` v1、桌面暗房重构（移除试条/对比） | D-36、D-37、[归档](archive/plans/m5-plan.md) |
| **iOS-M0a 移动端引擎增强** | 2026-11-25 | `input_transform` v5 线性浮点、`RenderBudget`/`release_caches`/`trim_caches`、`GpuHistogram` v1、结构化错误码 `code()` | D-38 |
| **审计第 1–3 批物理精修** | 2026-11-26 | 圆形光晕、区间积分散射、颗粒口径、低分辨率 DIR 大核、6 档画幅（S16～6×9）、LMMSE 去马赛克、RAW 物理高光恢复 | D-20/24/35 补充、[审计](../audits/2026-11-25-film-digitization-and-simulation-audit.md) |
| **胶片库扩容 + 反转片 + 黑白暗房** | 2026-11-26 | 全库扩至 34 款（含 7 款反转片、3 款黑白负片、2 款黑白相纸、4 片 WRATTEN 2 滤镜），加密 PDF / LZW 支持 | D-39、[归档](archive/plans/film-expansion-plan.md) |
| **成片质量升级 Phase 1–4A** | 2026-11-27 | 智能默认相纸、底片直扫、C-41 色罩抵消、非线性分卷 DIR、富士第 4 青感层、2383 LAD、纸面质感、物理毫米坐标瓦片颗粒 + 100% 拖动降分辨率优化 | D-40、D-41、[归档](archive/plans/image-quality-upgrade-plan.md) |
| **开源 Web 端 W0–W4 + RAW 分带** | 2026-11-29 | 引擎 `wasm32` 兼容与三浏览器 W0 闸门、`spektrum-photo` 抽离、双独立 WASM、多 Worker 分带解码（61 MP ~2.2 s）、OPFS LUT 缓存、无限制导出、76 个 SSG 静态双语页 | D-42、[归档](archive/plans/web-plan.md)、[分带](archive/plans/raw-band-parallel.md) |
| **基础调参扩展与光晕重做** | 2026-12-01 | 新增色温/色调与影调色彩 5 项、删场景光源、DIR 后台恒 1.0、`input_transform` v7 两组统计光晕（`0–100`）、`EditState` v9、双端同步与阶段 4 基准 | D-43、[归档](archive/plans/basic-adjustments-plan.md) |
| **双端工业机械仪器风 UI 重构** | 2026-12-01 | 桌面端与 Web 端（含 68 SEO 页）统一升级为 Silver/Titanium 零饱和哑光金属机身、CNC 刻槽凹槽、深炭观片舱、立式推子与正红信号色；升级「中性暗钛镜腔红晕」Logo | D-44、[desktop-ui.md](design/desktop-ui.md) |
| **光谱重建统计校正** | 2026-12-03（12-05 加天光颜色带） | `film::residual` 对数残差场（USGS splib07a + NIST 皮肤，皮肤占 20%），调色温按原图颜色取校正，训练数据进 `data/reconstruction/`，金样图与 `chain.toml` 重生成；天光颜色带让蓝天、天光阴影、冷光灰卡不再被当成蓝颜料，第三层校验加天光重建 | D-45、[审计](../audits/2026-12-03-film-simulation-quality-audit.md) |

---

## 3. 待办主线一：Web 端收尾（W5）

> 对应需求 `WEB-01`–`WEB-06`、`PERF-01`–`PERF-03`、`QA-01`–`QA-04`，决定记录 D-42。W0–W4 与 RAW 多 Worker 分带已全部完成。

- [ ] **Web 性能基准页 `/bench`**：对齐桌面 `--bench` 口径（固定视口连续拖动负片/色温/光晕/印放/影调、100% 平移与 45 MP 分块出图统计 p50/p95 与帧率）。
- [ ] **跨浏览器与跨 OS 兼容矩阵实测**：
  - macOS（Chrome / Safari 26+ / Firefox）补测 RAW 多 Worker 分带与完整暗房回归；
  - Windows（Chrome / Edge / Firefox）、双显卡笔记本（核显/独显选择指引）与 Linux 真机实测并记录至 `docs/measurements/`；
  - 连续切 20 张 45 MP RAW 内存回归与 45 MP 16-bit TIFF 流式导出稳定性验证。
- [ ] **共享内存卷积三家浏览器实测（D-04 补充“方案乙”）**：在 Chrome、Safari、Firefox 上比较 DIR 直接卷积的共享内存版（`convolve_h_smem` / `convolve_v_smem`）和原有路径（浏览器强制清零工作组内存；Firefox 走 wgpu + naga 很可能单线程清零），三家都不变慢才让 `wasm32` 也走共享内存、两端统一；否则维持方案甲（原生端共享内存、`wasm32` 原有路径）。
- [ ] **Web CI 集成**（随 M6 开启远端运行）：在 `.github/workflows/ci.yml` 增加 `wasm32-unknown-unknown` 编译与 clippy、双 WASM 构建校验、`web/` TypeScript 类型检查、`pnpm build`、`check:licenses`、`check:no-external` 及 Playwright 基础冒烟测试。
- [ ] **正式线上部署配置**（开工前定域名与托管商）：填入正式 `VITE_SITE_URL`，启用 Cloudflare Pages `_headers` 或 Vercel `vercel.json` 严格 CSP。

---

## 4. 待办主线二：M6 发布 1.0（桌面版公开发版）

> 开工前要定：**GitHub 远端建在哪个账号下**（D-09）；**Windows、Linux 的性能基准机**（需求第 6 节）。
> （2026-11-25 项目所有者定前四项暂缓以优先完成引擎/画质/Web 专项；现引擎与双端主体已成型，随时可启动。）

### 第一步：远端 CI、跨平台真机与证书前置
- [ ] 建 GitHub 远端，跑通三平台 CI（Linux lavapipe、Windows WARP 首次运行、macOS Metal）
- [ ] CI 增加 `spektrum-core` 的 `aarch64-apple-ios` 编译检查（同步合入 Web W5 CI 任务）
- [ ] Windows、Linux 真机跑预览基准测试（按 D-40 60 Hz / p95 ≤ 16 ms 硬底线验收，确立基准机；同步验证显示器 Matrix-TRC ICC 读取并按需补齐退回 sRGB 的界面提示）
- [ ] 申请 Windows 代码签名用的 Certum 开源证书（需实名核验与寄送实体卡，预留数周，D-08）

### 第二步：发布验收与打包公开
- [ ] Windows、Linux 真机性能与画质最终验收（PLT-01、QA-03）
- [ ] 按三平台实测填齐最低内存与显存门槛（PLT-02）
- [ ] 英文界面母语润色与引擎 `%{detail}` 错误码本地化复查（UX-08；双语词条覆盖率已 100% 达标）
- [ ] Velopack 安装包与自动更新接入（设置页增加可关闭的检查更新开关，PRV-01）；Windows 签名、macOS 签名与公证；发行包附上 `rawler` LGPL-2.1 许可证文本
- [ ] 合规洁净室扫描并存档（D-07）：由项目所有者在 AI 上下文之外准备特征词清单扫描仓库；复查 `cargo deny` 全部依赖许可证
- [ ] 在 GitHub 正式公开发布 1.0

---

## 5. 待办主线三：移动端双轨闭源版（独立私有仓 `spektrum-mobile`）

- [x] **iOS-M0a 开源引擎前置增强（2026-11-25 完成）**：本仓库已完成线性浮点输入、显存预算/回收、`GpuHistogram`、错误码与三端 `deny-core.toml`。
- [ ] **iOS-M0b～M4（在独立私有仓库 `spektrum-mobile` 推进）**：跨三端纯 C ABI + `wgpu::Surface` 零拷贝上屏 + 公开胶片包原样明文打包（D-38 补充）+ SwiftUI 实时胶片相机与暗房界面 + StoreKit 2 订阅/买断 + 合规中性代号上架（随后按需推进鸿蒙 / 安卓）。

---

## 6. 按需开发需求池（不设 1.0 后置限制，随时可按需排期）

### 胶片物理与画质远期天花板（D-41 Phase 4B–4D）
- [ ] **Phase 4B 多层光学传输片基光晕**：从乳剂各层物理深度、片基厚度/折射率与防光晕层波长吸收率推导物理径向 PSF，替换现行手定光晕半径与三层权重
- [ ] **Phase 4C 宽域光谱重建与相机 SSF 先验**：扩展 Rec.2020 单切片至宽色域反射率重建，接入宽松许可的主流相机实测光谱灵敏度（开工时重审 D-23、D-24、D-45，并评估 DNG `ProfileHueSatMap` 与高 ISO 彩噪轻度抑制）
- [ ] **D-45 训练数据补种类**：找许可合适的印刷品（四色网点色块）、果蔬和花、染色织物、深肤色实测反射率，补进 `data/reconstruction/` 重新拟合（审计第六节第 4 小节）
- [ ] **Phase 4D HDR 预览与导出管线**：结合 macOS EDR 与 Windows/Linux HDR 重审 D-02 预览通道，放开反转片/直扫/电影正片 > 1.0 高光余量并支持 PQ / HLG 导出
- [ ] **拍真胶片冲印扫描对照验证**（需求第 8 节）：具备实拍条件后对照冲印扫描样张精调分卷 DIR 先验与跨品牌颗粒基准

### 输入格式与暗房扩展
- [ ] **RAW 与图片格式扩展**：富士 X-Trans/RAF 原生去马赛克；随 `rawler` 上游发版升级并移除 `vendor/rawler-0.8.0` 补丁，复查机内缩小 RAW（佳能 sRAW/mRAW 等）与索尼 ARW6 等新机型（D-20 补充）；宽松许可 HEIC 解码
- [ ] **扫描负片的数字印放**：支持翻拍/扫描物理底片输入（扫描校准、去片基色罩）
- [ ] **外部代码贡献机制**：正式公开后若开启外部 PR，启用授权式 CLA（见 [CONTRIBUTING.md](../CONTRIBUTING.md)）
