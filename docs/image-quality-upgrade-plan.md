# 成片质量与美观性四阶段优化升级总开发计划

> 状态：**总体方向与关键设计决策已拍板（2026-11-26，详见 [决定记录 D-41](decisions.md#d-41-成片质量与美观性四阶段优化升级总方案)）；Phase 1（2026-11-26）、Phase 2（2026-11-26）与 Phase 3（2026-11-27）均已实施完成，下一步按需推进 Phase 4（子项 4A–4D）**。
>
> 对应[路线图](roadmap.md)「胶片模拟与画质进阶」、[产品需求](product/requirements.md) `SIM-01`–`SIM-06` / `UX-01` / `UX-05` / `UX-06` / `OUT-01` / `QA-01`–`QA-04`，以及[决定记录](decisions.md) `D-02`、`D-05`、`D-10`、`D-20`、`D-23`、`D-24`、`D-28`、`D-29`、`D-31`、`D-34`、`D-35`、`D-36`、`D-38`、`D-39`、`D-40`、`D-41`。
>
> **致后续执行会话的工作 Agent**：本文件是跨多会话分期施工的总蓝图。开工前必须先读完 [AGENTS.md](../AGENTS.md)、本文件及当前阶段涉及的 `docs/specs/`；每个阶段独立闭环推进，严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + GPU 逐级对比 → 金样图 → Metal / lavapipe 双后端验证 → iOS 目标编译检查 → 预览基准测试**），检查全过后按 AGENTS.md 自动提交到本地，未获项目所有者明确同意前不推送，严守洁净室底线。

>
> **2026-11-26 合并第 3 批后的更新**：第 3 批（审计 v2 复核的最后一批）在本计划立项前已在分支上做完，合并进 main 后，第 3.4 节场景标准光源、第 4.1 节去马赛克与高光恢复、第 4.4 节的半格与 Super 16 **已完成**（各节开头另有说明），第 6.1 节的版本接力表随之改写（D-41 补充）。
---

## 1. 诊断背景、已拍板决策与架构红线

### 1.1 问题根因总结（为何需要本专项）

在完成 M1–M5 及彩色正片专项后，Spektrum 已具备严谨的底层物理管线、单引擎（Rust + WGSL）跨平台架构与三层自动校验闭环。但在实际成片观感与横向对比中暴露出两类核心痛点——**默认出片偏灰/偏素/暗部发浮**，以及**不同彩色负片之间的视觉风格区分度偏小**：

1. **默认输出介质过软且锁死**：所有 16 款彩色负片（含高饱和卷 Ektar 100、Superia 400 与电影卷 VISION3）默认均印到刻意低反差、低饱和的人像相纸 `Kodak Portra Endura`（7 款主流静物负片 CIE CRI 中位彩度比仅 `0.695`、−3 EV 暗部浮灰至 `L* ≈ 8.2`、`Portra 400` 与 `Ektar 100` 平均色差仅 `ΔE00 = 1.5`）。
2. **静物负片染料未建模 C-41 橘色色罩的副吸收抵消，且 12 卷共用 250D 模板**：真实 C-41 负片在形成青/品染料的同时消耗有色成色剂以抵消寄生副吸收；当前 12 款静物负片统一借用 `VISION3 250D` 模板拆分，带来明显正向副吸收串色（例如 `Portra 400` 受到纯红光曝光时在相纸绿/蓝通道反而产生负向压制），既拉低饱和度又抹平品牌间发色差异。
3. **DIR 层间抑制过弱、高度趋同，反转片被 MTF 误归零，且缺富士第四青感层**：当前 12 款静物负片非对角层间项均为保守手填的对称小数（`0.07–0.12 / 0.02`）且为线性释放，层间提纯不足 ~0.1 档；`spektrum-digitize pack` 将非对角色彩 DIR 绑死在 1D 中性 MTF 拟合上，导致 `Astia 100F`、`Ektachrome E100`、`E100VS` 层间 DIR 被归零；富士负片手册已印出的第 4 青感层尚未建模。
4. **缺少面向现代审美的「底片直扫」输出路径与场景光源错配能力**：目前负片只能走暗房光学印放且 L1 强制按胶片自身标定光源照亮（导致 `VISION3 500T / 200T` 在日光照片下不会自然呈现钨丝灯冷青调）；反转片缺少 SDR 高光肩部滚降。
5. **RAW 前端与远期物理上限仍可提升**：去马赛克仍用 `rawler` 的 PPG 且缺物理高光重建；`VISION 2383` 尚未引入影院 LAD 白适应；颗粒仍停留在像素网格滤波噪声，尚未达到物理毫米坐标晶体/染料云瓦片层级。

> **关键物理纪律（绝不走弯路）**：本计划**明确拒绝**在实体相纸或反转片端做非物理的逐像素 3D `StatusADyeUnmix`（那种做法会强行剥除相纸/正片染料固有的物理副吸收，导致实体相纸超物理过饱和）。Spektrum 坚持 1D 中灰反解分析染料量，通过补齐**真实物理与化学机制（C-41 色罩抵消、非线性与分卷 DIR、富士第 4 层、场景光源、LAD 适应）** + **独立的底片直扫输出模式**，在保持更高物理真实度的前提下获得通透、鲜活且卷间辨识度极高的成片表现。

### 1.2 项目所有者已拍板的关键决策（2026-11-26，D-41）

| 序号 | 决策项 | 已定方案 |
|---|---|---|
| 1 | 总体范围与排除项 | **完整纳入 Phase 1 → Phase 2 → Phase 3 → Phase 4**；**排除「真胶片实拍对照标定（原层面 5）」**（当前不具备实拍条件；模型接口预留参数结构，未来有条件时可直接精调） |
| 2 | Phase 1 彩色负片开箱默认输出与介质匹配 | **默认仍走物理光学印放**，但按胶片品类智能匹配默认介质（通用/高饱和负片 → `Endura Premier`，人像柔调负片 → `Supra Endura` / `Portra Endura`，电影负片 → `VISION 2383`；用户手动切换后锁定）；**「底片直扫」作为并列输出模式供一键切换**，采用固定定标确定性曲线（含黑点补偿，不做随帧漂移的自动色阶） |
| 3 | Phase 1 彩色正片（反转片）处理 | **坚守 D-39 保留原厂白平衡色偏**，仅增加温和的 SDR 高光肩部滚降（平滑亮部过渡、不改中灰与暗部），并修复 `pack` 中 MTF 拟合将 `Astia 100F` / `Ektachrome E100` / `E100VS` 层间 DIR 归零的问题 |
| 4 | Phase 2 C-41 色罩抵消与分卷 DIR 策略 | **C-41 色罩抵消纯从手册 `dmin` 物理推导**；**DIR 升级为非线性竞争释放**，与 1D MTF 拟合解耦，并基于公开摄影化学文献与厂商产品线定位建立**可审计的分卷不对称先验矩阵**（写入 `stocks.toml` 并经 `chain-check` 约束）；**富士第 4 青感层（CL）从现有官方手册原生提取** |
| 5 | Phase 2 场景标准光源 / 色温错配默认行为 | **默认「随胶片标定（中性）」**（不破坏既有中性开箱预期），用户可一键切换「日光 D55 / 阴天 D65 / 钨丝灯 3200K」等标准光源主动触发 500T / 200T 等真实色温错配 |
| 6 | 与 D-39 黑白暗房专项的排期与版本接力 | **与 D-39 阶段 3（黑白暗房，已写好规格：`FilmStock format = 3`、`EditState format = 5`）清晰接力、互不抢占版本号**；Phase 4 四大远期天花板项（物理晶体瓦片颗粒、多层光学传输光晕、宽域光谱/SSF、HDR）全部纳入总蓝图分期推进 |

### 1.3 不可违反的工程、许可与洁净室红线

1. **洁净室与底线 1（最严格约束）**：
   - 严禁读取、搜索、参照同类开源项目的任何源码或胶片数据；
   - **严禁照抄任何外部开源项目的代码或胶片 JSON 数值**；所有公式、先验矩阵、染料抵消与直扫曲线均须依据公开学术论文、厂商技术手册与本项目独立编写的 `docs/specs/` 推导实现，并在文档与注释中写明出处。
2. **底线 3（许可与移动端共用）**：
   - `spektrum-core` 保持纯宽松许可（MIT / Apache-2.0 / BSD / ISC / Zlib）、零界面库依赖；每阶段收尾须通过 `cargo deny check licenses bans sources` 与 `deny-core.toml` 检查及 `cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings`；
   - 持续遵守 D-38 移动端约定（`ModelCache::trim_caches`、`Scheduler::release_caches`、结构化错误 `code()`，且不在本仓库放入移动端 UI / FFI / 密钥代码）。
3. **单一真相源与验证闭环（D-04 / D-05）**：
   - 每个处理环节只在 `spektrum-core` 实现一份；所有新算法先写书面规格（`docs/specs/`）与 f64 参考实现，再写 WGSL 与 `probe*.wgsl` 逐级对比，双后端（macOS Metal + Linux Docker lavapipe）全绿。
4. **性能硬底线（D-40）**：
   - 所有新增计算优先离线预建表（LUT 或预计算瓦片），每阶段结束必跑 `--bench` 并将记录归档到 `docs/measurements/`：守住 **60 Hz 硬底线（预览链路 p95 ≤ 16 ms、引擎 ≤ 14 ms）**、45 MP 分块出图 ≤ 2 s，并在 M1 Pro 基准机上尽量维持 **120 Hz（≤ 8 ms / ≤ 7 ms）** 加分体验。
5. **格式版本与金样图纪律（QA-04）**：
   - 每次涉及默认观感变化的阶段只**集中刷新一次金样图**，并在提交说明里列明原因与指标变化；
   - 格式版本号与 D-39 阶段 3 严格对齐接力（见第 6.1 节总表），旧版本 `.spektrum` 附属文件必须全部无损自动迁移。

---

## 2. Phase 1：开箱观感与输出链路升级（2026-11-26 已完成）

> **完成小结（2026-11-26）**：已按项目所有者确认的规格细节闭环落地——① 16 款彩色负片按品类写入可选 `recommended_paper`（`FilmStock` 维持 `format = 3`）：5 款人像卷（Portra 160 / 400 / 800、Pro 160S / 400H）→ `kodak-supra-endura`（`DEFAULT_PAPER = "kodak-supra-endura"`）、7 款通用/高饱和卷 → `kodak-endura-premier`、4 款 VISION3 电影卷 → `kodak-vision-2383`，桌面端切换负片自动跟随、手动选介质后锁定至「全部复位」，既有 `.spektrum` 原值不受影响；② `PrintOutput::DirectNegScan` 新增内置 `direct-scan-standard`（$\Gamma = 2.20$）与 `direct-scan-soft`（$\Gamma = 1.75$）（`EditState` 升 `format = 7`，1–6 版无损兼容），窄带 `(655, 545, 450) nm` FWHM 22 nm 透射扫描 + 固定参考染料基 `33³` 四面体去串色 + 确定性 $C^\infty$ Grade-2 S 曲线与黑点补偿，复用右侧印放曝光与 CMY 滤色，同步在 `NegativeStage` 实施 P0-5 低密度 $C^1$ 颗粒包络 `smoothstep(0, 3*sigma_px, c)`（`chain-check` 暗部偏置 `ΔE00 = 0.002 / 0.0136 ≤ 1.0`）；③ 解耦 DIR 对角扩散与非对角层间，修复 `Astia 100F` / `E100` / `E100VS` / `Velvia 100` 等层间 DIR 归零问题，并为反转片 `reversal_scan` 末端增加温和 SDR 高光肩部（拐点 $k = 0.82$、双曲滚降 $f(1.0) \approx 0.9473$、$x \le 0.82$ 逐位不变，坚守 D-39 原厂白平衡）。详细精度、色度与性能验收见 [`docs/measurements/2026-11-26-phase1-macos.md`](measurements/2026-11-26-phase1-macos.md)。
>
> **阶段定位**：投入最小、视觉跃升最快，立即解决“默认发灰发闷、黑位发浮、电影片配错相纸、反转片高光硬切与 DIR 被误归零”问题；不触碰 L1/L2 核心化学结构，风险极低。
>
> **涉及修订/补充决定**：修订 `D-34`（默认相纸），补充 `D-35`（DIR 解耦与 P0-5 低密度颗粒包络）、`D-36`（输出介质分组）、`D-39`（反转片 SDR 肩部）。

### 2.1 按胶片品类智能匹配默认印放介质（修订 D-34）

1. **胶片包元数据声明默认推荐介质（或按胶片品类表映射）**：
   - 取消 `DEFAULT_PAPER = "kodak-portra-endura"` 对全库的一刀切绑定，为每款彩色负片定义推荐默认印放介质（`recommended_paper`）：

   | 胶片品类 | 包含型号 | 推荐默认印放介质 | 理由 |
   |---|---|---|---|
   | 通用 / 消费 / 高饱和静物负片 | `kodak-ektar-100`、`kodak-gold-200`、`kodak-ultramax-400`、`kodak-pro-image-100`、`fujicolor-c200`、`fujicolor-superia-xtra-400`、`fujicolor-pro-160c` | `kodak-endura-premier` | 中性高通透、扎实黑位与鲜明色彩，告别 Portra Endura 的过度压平 |
   | 人像柔调静物负片 | `kodak-portra-160`、`kodak-portra-400`、`kodak-portra-800`、`fujicolor-pro-160s`、`fujicolor-pro-400h` | `kodak-supra-endura`（`portra-160` / `pro-160s` 可选 `kodak-portra-endura`） | 兼顾肤色柔顺与正常反差通透感，不显得发闷 |
   | 电影彩色负片 | `kodak-vision3-50d`、`kodak-vision3-250d`、`kodak-vision3-200t`、`kodak-vision3-500t` | `kodak-vision-2383` | 匹配正统电影拷贝正片链路，开箱即呈现电影反差与色域 |

2. **交互与状态规则（不破坏既有 `.spektrum` 附属文件）**：
   - 新开照片首次生成 `EditState` 时，默认 `stock = "kodak-portra-400"` 配其推荐介质（`kodak-supra-endura` 或 `kodak-endura-premier`，开工规格时由项目所有者二选一终定）；
   - 桌面 UI 切换彩色负片时：若当前印放介质仍等于上一款胶片的推荐介质（说明用户未手动覆写），则自动同步切到新胶片的推荐介质；一旦用户主动点击了任意其他相纸或「底片直扫」，视为手动锁定，之后切换胶片保持用户所选介质不变，直到点击复位；
   - 已有 `.spektrum` 附属文件（记录了显式 `print.paper`）按原值读取，不擅自篡改旧照片设置。

### 2.2 「底片直扫 / 数字反转」输出模式（`DirectNegScan`）

1. **物理与数学架构（写入 `docs/specs/film-model.md` 新节）**：
   - **定位**：模拟现代专业底片扫描仪（窄带 LED/RGB 透射扫描 + 规范化光学去串色 + 黑点锚定反转曲线），跳过实体相纸的宽带二次染料吸收与低 `D_max` 限制；
   - **L3 扫描读取**：用三支窄带扫描通道（峰值对准负片青/品/黄主吸收带，如半高宽 ~20–25 nm 的规范化高斯透射通道，光源为等能白光）读取已冲洗负片的透射光谱 $T_{\text{neg}}(\lambda)$，得三通道光学密度 $D_{\text{scan}}$；
   - **规范化去染料串色**：针对一套固定的标准负片参考染料基（与具体选中的胶片无关，以免抹平卷间染料差异）执行非线性宽带去串色，求解去除宽带串色后的等效净负片记录密度 $u = (u_R, u_G, u_B)$，并以正常曝光 18% 中灰 $u_{\text{mid}}$ 为零点居中：$\Delta u_k = u_{\text{mid},k} - u_k$（使更浓的负片高光对应更亮输出）；
   - **确定性黑点补偿与 S 曲线映射**：
     - 以每款负片绿层从片基到中灰的净密度跨度 $\Delta D_{\text{base},G} = D_G(\lg H_{\text{ref}}) - D_{\min,G}$ 计算**统一标量缩放因子**（三通道同乘同一标量，**严禁做分通道反差矫正**，以完整保留各卷红/绿/蓝曲线斜率差导致的高光与暗部特色偏色）；
     - 经一条平滑 $C^1$ 的 Grade-2 级摄影 S 曲线（软高光肩部 + 紧实暗部趾部）映射至线性反射率，并对片基底密做黑点补偿，使未曝光片基（$c = 0$）精确落在显示纯黑 `0.0`，正常中灰精确锚定 `0.18`；
     - 印放曝光（`print.exposure`）与印放滤色（`print.cyan / magenta / yellow`）直接作用于 $\Delta u$ 偏置，保证右侧暗房参数栏对直扫模式完全有效、直觉一致；
     - **零单帧直方图自适应漂移**：全链路保持逐像素确定性，保证分块导出零接缝、同卷照片批次色调一致、拖动零闪烁。
   - **提供两档标定曲线（可选）**：`direct-scan-standard`（标准对比度，黑位沉实）与 `direct-scan-soft`（柔顺高宽容度，适合高反差场景或后期微调）。
   - **低密度暗部颗粒截断偏置处理（承接 2026-11-25 审计 P0-5 预警）**：现行负片颗粒在极低密度片基附近使用 `max(0, c + σz)`，在默认 RA-4 相纸 EV 0 下因相纸 D-max 肩部吞掉而不可见（≤ 0.11 ΔE00），但在「底片直扫」或提亮暗部时单边截断均值上移会显现蓝紫暗部色偏。本阶段须同步评估并处理直扫链路下的低密度暗部颗粒过渡（例如按暗部密度包络平滑衰减低密度颗粒截断偏置，或采用保持期望不变的截断分布/对数空间加噪，并纳入 `chain-check` 暗部中性验证）。
2. **引擎与缓存接入**：
   - `PrintOutput` 枚举新增 `DirectNegScan` 分支，沿用 `PrintStage` 的 33³ 3D 查找表（`direct_scan_lut`，将负片染料量 $c \in \mathbb{R}^3$ 直接映射到线性 Rec.2020 输出，**运行期与光学印放共用同一套四面体查表着色器逻辑，GPU 开销持平甚至略低！**）；
   - `ModelCache` 复用 `pairs` 池（或以 `(stock_id, output_id)` 建键，完整纳入 `trim_caches` 预算回收）。
3. **桌面 UI 与导出适配**：
   - 左侧印放介质列表新增「底片直扫」分组（与「彩色相纸」「电影正片」并列），实时渲染 GPU 缩略图；
   - 导出 EXIF 与舞台底部标签正确显示 `<胶片名> → 底片直扫`；中英双语键同步写入 `crates/spektrum-desktop/locales/app.yml`。

### 2.3 反转片两项精修（补充 D-35 / D-39）

1. **修复 `spektrum-digitize pack` 归零层间 DIR 的 Bug**：
   - 问题根因：[pack/mod.rs](file:///Users/void/Projects/spektrum/crates/spektrum-digitize/src/pack/mod.rs) 中拟合 MTF 增益时将整行（对角 + 非对角）捆绑进同一 1D 中性 MTF 上限约束，当手册 MTF 曲线无明显 >100% 过冲时将非对角项缩放到 `0.0000` 倍（导致 `fujichrome-astia-100f`、`kodak-ektachrome-e100` 全零、`kodak-ektachrome-e100vs` 红行归零）；
   - 修正方案：将 MTF 拟合限制仅作用于**对角自抑制项** $A_{jj}$（保证中性 MTF 拟合精度与既有第三层 `negative_mtf` 全部通过），**层间非对角色彩抑制项独立保留**（在大面积中性灰上由 `dir_raw_curve` 严格抵消，不影响 1D 中性灰阶；在高频边缘上若需限制 MTF 过冲，可通过分离高频扩散核或单独设定高频对角上限处理，具体公式在 Phase 1 规格中明确）。
2. **反转片温和 SDR 高光肩部滚降（补充 D-39）**：
   - 反转片透射直扫（`PrintOutput::DirectScan`）的物理片基白为 `1.0`，过曝高光直接硬裁切会失去反转片胶片肩部的顺滑亮部质感；
   - 在 `reversal_scan` 末端（显示编码前、线性 Rec.2020 / 亮度空间）对超过拐点 $k = 0.78$ 的线性光施加 $C^1$ 连续有理滚降：
     $$f(x) = \begin{cases} x, & x \le k \\ k + (1 - k)\dfrac{x - k}{(x - k) + (1 - k)}, & x > k \end{cases}$$
   - **严格性质**：$x \le 0.78$（包含全部暗部、18% 中灰、正常肤色与绝大多数反射色块）**逐位不变**，完整保留 D-39 的原厂白平衡与色彩性格，仅柔化极亮高光过渡（未来 Phase 4 开启 HDR 时自动旁路或按 HDR 峰值上限平滑拉伸）。

### 2.4 Phase 1 验收门禁

- 书面规格更新 `docs/specs/film-model.md`（底片直扫 + 反转片高光肩部 + MTF/DIR 拆分说明）与 `docs/specs/film-data.md`；
- f64 参考 + WGSL + `probe_print.wgsl` 逐级对比通过（误差 ≤ QA-01/QA-02）；
- `spektrum-digitize check` 与 `chain-check` 全绿；7 款静物负片默认开箱中位彩度比提升至 `0.85+`（直扫模式达到 `0.95–1.05` 且暗部 `L*(-3EV) ≤ 2.5`）；`Astia 100F` / `E100` / `E100VS` 层间 DIR 恢复非零；
- Metal + Linux Docker lavapipe + `aarch64-apple-ios` + 双 `cargo deny` 全过；
- 集中更新一次金样图，并补充「底片直扫」独立金样图；
- M1 Pro `--bench` 预览链路 p95 ≤ 16 ms（目标维持 ≤ 8 ms / 120 Hz），45 MP 分块出图 ≤ 2 s。

---

## 3. Phase 2：胶片核心色彩化学层升级

> **阶段定位**：全计划最核心的“治本”阶段——彻底解决彩度发闷、12 卷静物负片染料同质化、柯达/富士风格拉不开、500T 灯光片没有色温性格四大根本问题。
>
> **涉及修订决定**：修订 `D-24` / `D-29`（场景光源）、`D-31`（C-41 色罩抵消染料拆分）、`D-35`（非线性竞争释放 DIR 与分卷先验）。

### 3.1 C-41 静物负片「有色成色剂（橘色色罩）副吸收抵消」模型（修订 D-31）

1. **物理机理（公开摄影化学第一性原理，Hunt §15.3 / Kodak 专利文献）**：
   - C-41 彩色负片的最小密度 $D_{\min}(\lambda)$ 在蓝/绿波段高达 `0.6–1.4 D`，主要来自未反应的有色成色剂（品红层中的黄着色成色剂、青层中的红橙着色成色剂）；
   - 显影形成 $c_C$ 单位青染料和 $c_M$ 单位品红染料时，会同步**等比例消耗**对应层的有色成色剂，其净效果是抵消青染料在蓝/绿波段、品红染料在蓝波段的寄生副吸收。
2. **纯手册推导算法（写入 `spektrum-digitize pack` 与 `docs/specs/film-model.md` 第 12 节）**：
   - 不引入任何外部黑盒染料数据，完全基于每款负片手册自带的 `dmin(λ)` 与 `neutral(λ)` 两条合成曲线：
     1. 从 `dmin(λ)` 中分离出基片中性底雾 + 绿/蓝波段的橘色色罩吸收包络 $M_C(\lambda), M_M(\lambda)$；
     2. 在用三染料基础形状拟合 `neutral(λ) - dmin(λ)` 时，青、品染料的**微分净光谱**表示为 $d_C^{\text{eff}}(\lambda) = d_C^{\text{raw}}(\lambda) - \eta_C M_C(\lambda)$、$d_M^{\text{eff}}(\lambda) = d_M^{\text{raw}}(\lambda) - \eta_M M_M(\lambda)$，其中掩膜抵消系数 $\eta_C, \eta_M$ 通过最小化非主相纸波段副吸收残差并满足物理界限（总光谱 $D_{\min}(\lambda) + \sum c_j d_j^{\text{eff}}(\lambda) \ge D_{\text{fog}}$ 处处非负）自动求解；
     3. 保持 $D_{\text{neutral}}(\lambda) = D_{\min}(\lambda) + \sum c_j^* d_j^{\text{eff}}(\lambda)$ 对手册中灰合成曲线的拟合残差不劣于现行 D-31；
   - **预期效果**：12 款静物负片在相纸/直扫波段的非对角寄生副吸收从当前 `+0.06..+0.16` 降至物理真实的近零区间（同时各卷因手册 `dmin` 和中灰曲线不同而自然产生各自独立的净染料主峰与宽度），直接消除“纯色净降饱和”缺陷。
   - **自检校验**：沿用 D-31 的“藏起来再拆回来”校验（在公开了三染料的 `VISION3 250D / 500T / 200T` 上验证物理一致性与误差界）。

### 3.2 非线性竞争释放 DIR + 分卷不对称先验矩阵（修订 D-35）

1. **数学模型升级（`docs/specs/film-model.md` 第 19.3 节）**：
   - 将线性释放 $c_j$ 升级为基于归一化显影度 $a_j = \operatorname{clamp}(c_j / c_{\max,j},\ 0,\ 1)$ 的**竞争动力学非线性释放函数**（Hill / QDI 形式）：
     $$r_j(a_j) = \frac{a_j^{\gamma_r}}{a_j^{\gamma_r} + \kappa_j (1 - a_j)^{\gamma_r}}$$
     其中 $\kappa_j \in (0, 1]$ 控制低中密度区的竞争释放斜率（$\kappa_j = 1, \gamma_r = 1$ 严格退化为线性）；
   - **中性灰阶零畸变保障（前向中性补偿）**：
     - 对像素任意曝光 $(\lg H_R, \lg H_G, \lg H_B)$，由初始无抑制显影量算出空间扩散后的释放场 $\bar{r}_k$，对通道 $j$ 施加：
       $$\Delta \lg H_j = \pm \left( \sum_{k=0}^{2} A_{jk}\,\bar{r}_k + \sum_{m} B_{j,m}\,\bar{r}_{\text{donor},m} - \text{NeutralComp}_j(\lg H_j) \right)$$
       其中 $\text{NeutralComp}_j(\lg H_j)$ 为大面积中性灰在曝光 $\lg H_j$ 处释放的抑制总和（负片取减号、反转片取加号）；
     - **数学保证**：在任意大面积中性灰阶（$\lg H_R = \lg H_G = \lg H_B$）上，括号内严格等于 `0`，**100% 精确还原厂商手册特性曲线**，同时消除固定点迭代不收敛风险，且 GPU 上单遍前向计算即可完成、性能更快更稳！
   - **空间高频 MTF 与色彩层间彻底解耦**：
     - 对角自抑制项继续按手册 MTF 拟合确定（确保 `negative_mtf` 校验通过）；
     - 非对角层间色彩抑制项独立工作于色度层间耦合，不再被无过冲 MTF 强行压零。
2. **洁净室可审计分卷不对称先验体系（写入 `data/films/stocks.toml`）**：
   - 在无实拍条件下，严守底线 1 与洁净室原则（**完全不参考或复制任何外部数值**），依据公开文献（Hunt《The Reproduction of Colour》第 15 章、Giorgianni & Madden、厂商官方产品定位说明）将现有 23 款彩色胶片划分为清晰可审计的物理先验档位，每条先验附书面依据并通过 `chain-check` 的色相偏移与彩度上下界门禁：
     - **人像柔肤档**（Portra 160 / 400 / 800、Pro 160S / 400H、Astia 100F）：红行受抑制相对克制（防止暖红与肤色过饱和），绿蓝层间保持适度分离，肤色通透柔和；
     - **高饱和鲜艳档**（Ektar 100、Velvia 50 / 100、Ektachrome E100VS）：显著提高红—绿与绿—蓝双向层间抑制，突出高饱和红黄与纯净绿蓝；
     - **消费通用暖调档**（Gold 200、UltraMax 400、Pro Image 100、C200、Superia 400）：三行均衡的中高强度互抑（富士系叠加第 4 青感层塑造标志性青绿分离）；
     - **标准全能与电影档**（VISION3 50D / 250D / 200T / 500T、Provia 100F、Ektachrome E100、Kodachrome 64）：按宽容度与中性还原定位设定中等精准互抑。
   - **未来可扩展性**：矩阵与 $(\kappa_j, \gamma_r)$ 均存储在胶片包 TOML 中，未来若具备实拍色卡条件，可直接平滑替换为实测拟合值而无需改动引擎代码。

### 3.3 富士第 4 青感层（CL 捐助层）原生建模

1. **数字化补读（零臆造曲线，100% 源自官方手册）**：
   - 在已有验证通过的富士 PDF 配方中增量补读手册已绘制的第 4 青感层（Cyan-sensitive Layer，峰值约 490–540 nm，虚线）光谱感光度曲线：
     - `fujicolor-pro-400h-af3207u`（AF3-207U）
     - `fujicolor-superia-xtra-400-af3207u`（AF3-207U）
     - `fujicolor-pro-160s-af3174e`（AF3-174E）
     - `fujicolor-pro-160c-af3175e`（AF3-175E）
     - `fujicolor-c200-af30249e`（AF3-0249E，核实是否存在虚线，有则读、无则标明不启用）
2. **引擎接入（L1 + L2）**：
   - **胶片包扩展**：新增可选节 `[spectral.donor]`（81 点第 4 层光谱感光度）与 `[spatial.donor]`（抑制目标层权重，默认定向抑制红感层，及对应响应曲线/释放参数）；无第 4 层的胶片完全省略该节，零额外开销；
   - **L1 曝光计算**：对含第 4 层的胶片，在 CPU 建表时同步生成第 4 通道的 2D 光谱曝光表（1 × 65²，与主 3 × 65² 曝光表并列上传 GPU），在 `negative.wgsl` 的 L1 中顺带查一次 2D 纹理即可得到 $\lg H_{\text{CL}}$（计算开销 < 0.1 ms）；
   - **L2 显影耦合**：将 $\lg H_{\text{CL}}$ 经捐助层响应与非线性释放后并入 3.2 节的红层前向中性补偿公式中，准确还原富士胶片在青绿、草木与肤色过渡上的独特分离感。

### 3.4 场景标准光源 / 色温错配（修订 D-24 / D-29）

> **已由第 3 批完成（2026-11-25 做、2026-11-26 合并进 main）**，实际做法以胶片模型规格第 4.5、18.3 节和 D-28、D-29 补充为准，和下面原计划的出入：字段是 `[film] light`（编号 `matched`、`D55`、`D65`、`blackbody-3200`、`A`，`A` 是 CIE 标准光源 A，约 2856 K），在编辑状态第 6 版；两个光源按亮度（ȳ）对齐，下面的式子少了这一项；曝光表按光源用到才建、留在负片模型里（`ExposureTables`），换光源要重传一张表；黑白负片按同一式子接上（第 22.2 节）。下面保留原计划，只作记录。

1. **物理定义（`docs/specs/film-model.md` 第 4.4 节）**：
   - 区分两个此前混为一谈的光源：
     - **胶片标定光源 $I_{\text{cal}}(\lambda)$**：决定各层感光度归一分母与中性平衡（日光卷 D55，灯光卷 3200 K 黑体）；
     - **场景拍摄光源 $I_{\text{scene}}(\lambda)$**：照亮 L1 重建反射率光谱 $R(\lambda)$ 的实际光源：
       $$H_k = \frac{\int R(\lambda)\,I_{\text{scene}}(\lambda)\,S_k(\lambda)\,\mathrm{d}\lambda}{\int I_{\text{cal}}(\lambda)\,S_k(\lambda)\,\mathrm{d}\lambda}$$
   - **默认策略（已拍板）**：`EditState.film.scene_light` 默认为 `MatchStock`（$I_{\text{scene}} \equiv I_{\text{cal}}$），保持与既有版本 100% 一致的中性开箱体验；
   - **可选标准预设**：`随胶片标定（默认）` / `日光（D55）` / `阴天日光（D65）` / `钨丝灯（3200 K）` / `暖室内（2850 K）`（全部采用 CIE 标准照明体与普朗克黑体解析公式，零外部数据依赖）。当选择 `日光（D55）` 配合 `VISION3 500T / 200T` 时，天然呈现正宗的电影钨丝灯片冷蓝调，且可用右侧暗房印放滤色做经典暗房校色。
2. **性能与缓存**：
   - 曝光表仅 3 × 65²（约 50 KB，含第 4 层约 67 KB），按 `(stock_id, scene_light)` 键入 `ModelCache`，切光源毫秒级建表、运行期零额外 GPU 开销。

### 3.5 Phase 2 验收门禁

- 胶片包格式升级至 `format = 4`（接力 D-39 阶段 3 黑白暗房的 `format = 3`）；`EditState` 只在新增字段时顺延升版（第 6 版已由第 3 批的场景光源用掉，见第 6.1 节），覆盖全部旧版本自动迁移单测；
- 7 款静物负片在 `Endura Premier` 与「底片直扫」上的**饱和四色卷间平均色差 `ΔE00 ≥ 3.2`**；人像、通用、高饱和、富士系、电影系五大产品线的彩度与色相分布清晰分层；大面积中性灰阶在 `MatchStock` 下零退化；
- `VISION3 500T` 在 `D55` 场景光源下呈现符合色温物理的冷青蓝偏移（第 3 批已做到，第三层校验 `scene_light`）；
- Metal + Linux lavapipe + `aarch64-apple-ios` + 双 `cargo deny` 全绿；集中刷新一次金样图；M1 Pro `--bench` 保持 60 Hz 硬底线（目标 ≤ 8 ms / 120 Hz）。

> **Phase 2 完成小结（2026-11-26）**：已全部落地并通过双后端、三层校验与性能验收。`FilmStock` 升至 `format = 4`（当时兼容 v2 / v3；2026-11-27 起只读第 4 版，D-41 补充六），全部 34 份胶片包由 `spektrum-digitize pack` 统一生成；因场景光源已在第 3 批纳入 v6、Phase 2 未新增用户编辑字段，`EditState` 维持 `format = 7` 不空升版。VISION3 250D / 200T / 500T 盲拆通过（灰阶 `0.07–0.21`、色均 `1.34–1.37`、p95 `3.48–4.40`）；富士 4 卷（`Pro 400H` / `Superia X-TRA 400` / `Pro 160S` / `Pro 160C`）原生提取第 4 青感层并以零额外纹理/零额外 Pass 打包入 `.w` 通道（`C200` 核实仅三层不启用）；`check` 38 册 141 项、`chain-check` 41 对 362 项全过（7 款静物负片饱和色卷间平均 ΔE00 在 `Endura Premier` 达 `4.70 / 4.98`、在 `direct-scan-standard` 达 `4.84 / 6.17`，远超 `≥ 3.2` 门禁；CIE 224 最大色相偏收敛至 `77.05°`）；macOS Metal 与 Linux Docker lavapipe 双后端均 `440/440` 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；集中更新 11 张彩色金样图（黑白/输入/显示/导出逐字节不变）；实测性能详记于 [`docs/measurements/2026-11-26-phase2-macos.md`](measurements/2026-11-26-phase2-macos.md)。

---

## 4. Phase 3：RAW 源头画质与暗房质感精修

> **阶段定位**：在 Phase 1–2 解决色彩、反差与卷间性格后，本阶段把 RAW 输入源头、电影正片放映逻辑、实体相纸表面观感与画幅/颗粒一致性全部打磨至专业级水准。
>
> **涉及修订/补充决定**：修订 `D-20`（去马赛克）、`D-24`（高光重建），补充 `D-28`（可选实体相纸纸面）、`D-35`（跨品牌颗粒定标与 16 mm 画幅）。

### 4.1 RAW 前端画质升级（`spektrum-raw` + `input_transform`）

> **已由第 3 批完成（2026-11-26 合并进 main）**：去马赛克是绿用方向 LMMSE（Zhang & Wu 2005）、红蓝用绿引导的残差插值（`docs/specs/demosaic.md`，D-20 补充二）；高光恢复在输入转换 v6（输入转换规格第 4.6 节，Zhang & Brainard 2004，D-24 补充二）。下面保留原计划，只作记录。

1. **论文级去马赛克替换 PPG（遵循 D-20 / D-06）**：
   - 在 `crates/spektrum-raw` 中按公开学术论文独立实现 **Menon (2007)** 或 **LMMSE (Zhang & Wu, 2005)** 方向自适应去马赛克算法（严禁参照 GPL 源码如 RCD / AMaZE，以保版权归属清晰与未来移动端可复用性）；
   - 显著降低高频纹理摩尔纹与高反差边缘拉链伪色，为胶片锐度（MTF）和颗粒提供更干净的线性质料。
2. **DNG / RAW 物理高光重建（Highlight Reconstruction）**：
   - 在 `input_transform`（或 `spektrum-raw` 交接前，按规格定责）对单通道或双通道触及传感器白电平（`WhiteLevel`）的像素，基于邻域未饱和像素的通道色比做物理高光外推，救回约 0.5–1 档亮部信息；
   - 与胶片高光肩部联动后，天空云层、逆光皮肤与灯具高光过渡更自然，彻底消除数码洋红高光断层。

### 4.2 电影正片 `VISION 2383` 放映厅 LAD 白适应与 3 通道窄带印片光路

1. **LAD 定时与放映厅观影白适应**：
   - 依据 Kodak H-1-2383 手册公布的 gross Status A LAD 目标（`1.09 / 1.06 / 1.03`）完成印片定时；
   - 放映观看光源采用 5400 K 氙灯近似光谱，以**氙灯透过 LAD 灰片的光谱三刺激值**作为影院观众的白适应点（Bradford 色适应至 D65），而非强行把 18% 灰按裸 D65 归零。如此清片基呈现略暖的电影银幕亮白，暗部青冷厚重，中灰自然中性。
2. **3 通道窄带加法印片灯建模**：
   - 对 `StockKind::PrintFilm` 的 L3 印放表采用更贴合电影光学印片机的 UV 截止 RGB 加法窄带灯（仍保持与现有 L3 33³ 查表结构完全一致，零运行期开销增长）。

### 4.3 实体相纸表面质感（可选，补充 D-28）

- 默认保持 `Clean`（100% 理想纸基白、零眩光，与既有金样图一致）；
- 为反射相纸（`StockKind::Paper`）提供可选表面模式：`Clean`（默认）/ `Glossy`（光泽纸：低漫反射眩光 ~0.5%，深黑）/ `Lustre`（绒面纸：~1.2% 眩光）/ `Matte`（哑光纸：~2.5% 眩光，柔和抬黑），并结合合理的树脂涂布纸基微反射率，在 `PrintStage` 扫描表（L5）建表期直接吸收，运行期零开销。

### 4.4 画质收口项

- ~~**半格（Half-Frame 18×24 mm）与 16 mm 电影画幅**~~：已由第 3 批完成（半格 18 × 24 mm、Super 16 片窗 12.35 mm，编辑状态第 6 版，D-35 补充四）；
- **跨品牌颗粒锚点定标**：结合公开光学微密度计文献与实测对比图，校准柯达静物片（PGI 换算）与富士/VISION3（48 μm RMS）之间的相对强弱基准，使切换品牌时颗粒强弱符合摄影常识。

### 4.5 Phase 3 验收门禁

- 对比测试集（仓库既有 DNG + 实拍高反差 RAW）高光肩部无洋红断层、斜边无拉链伪色；
- `VISION 2383` LAD 定时精度与 `chain-check` 电影正片专项全部通过；
- Metal + Linux lavapipe + `aarch64-apple-ios` + 双 `cargo deny` 全过；45 MP 全分辨率分块出图保持 ≤ 1.0 s（远优于 PERF-03 2 s 门槛）。

> **Phase 3 完成小结（2026-11-27）**：已按项目所有者拍板方案（`1A / 2A / 3B`）全部闭环落地。① `VISION 2383` 电影正片采用 Kodak H-1-2383 官方 gross Status A LAD `(1.09, 1.06, 1.03)` 定时 + 5400 K 黑体近似氙灯 LAD Bradford 色适应至 D65 + 清片基最大通道标量归一（LAD 中灰 `[0.1099, 0.1099, 0.1098]` `ΔE00 = 0.0112`、暖白高光 `[1.000, 0.983, 0.837]`、−2 EV 青冷暗部 `B/R = 1.2028`）+ UV 截止 `(685, 548, 455) nm` FWHM `35 nm` 3 通道窄带加法印片灯（复用 `33³` LUT，零运行期开销，D-28 补充二）；② 实体反射相纸可选表面质感 `PrintSurface`（`Clean` / `Glossy` / `Lustre` / `Matte`）同时覆盖彩色相纸（L5 `65³` 扫纸表建表期吸收）与黑白相纸（`bw_print_stage` 线性映射），默认 `Clean` 逐位不变，`EditState` 升 `format = 8`（v1–v7 无损迁移全过），桌面右侧印放节接入 `ui::PillSwitch` 胶囊并同步预设、剪贴板、舞台配方、EXIF 与中英双语（电影正片/底片直扫/反转片隐藏并保留原值）；③ 跨品牌颗粒锚点收口（方案 3B，D-35 补充七）：核实无官方双标 RMS+PGI 文献桥，且 16 款彩色负片在 ISO 5-3 净视觉密度 1.0 的等效 48 μm 视觉 RMS 已自然收口至常识区间（`Portra 160 / Pro 160S = 0.7933`、`Portra 400 / Pro 400H = 0.9086`、`UltraMax 400 / Superia 400 = 1.1751`），维持 `template_pgi = 34.0` 并新增 `cross_brand_granularity` 门禁。`FilmStock` 维持 `format = 4`；`check` 38 册 141 项、`chain-check` 41 对 363 项全过；既有 30 张金样图逐字节不变、新增 2 张 Phase 3 金样图；macOS Metal 与 Linux Docker lavapipe 双后端均 `450/450` 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；性能详记于 [`docs/measurements/2026-11-27-phase3-macos.md`](measurements/2026-11-27-phase3-macos.md)（45 MP 出图 `314.0–413.3 ms`，桌面 `--bench` 拖 2383 印放 `p95 6.74 ms`、拖负片 `p95 12.06–12.37 ms`，全面守住 D-40 与 PERF-03 红线）。

---

## 5. Phase 4：微质感与光谱天花板（中远期代际领先）

> **阶段定位**：将 Spektrum 的物理天花板推向行业顶级——在单引擎 Rust + WGSL 架构下吸收并超越现代胶片模拟最硬核的四大物理特性。每一项体量较大，建议拆成独立子会话（4A–4D）按需逐一攻克。

### 5.1 子项 4A：物理毫米坐标晶体 / 染料云预计算瓦片颗粒

- **核心原理（公开文献：Siedentopf、Nutting、Jarvis 1992/1995）**：
  - 彻底告别与输出分辨率绑定的像素网格加性高斯噪声；
  - 按胶片物理毫米坐标（如 `256 μm × 256 μm` 无缝周期正方形、1 μm 纹元），依据各卷特性曲线拟合多速级卤化银晶体群，模拟显影概率 + Jarvis 染料云扩散 + 成色剂池饱和平顶效应，对 17 级密度分别生成光透射率残差的 **Summed-Area Table（SAT）前缀和瓦片**；
  - 换卷时用 WGSL Compute 一次性生成瓦片（目标 M1 Pro < 0.2 s，驻留 `ModelCache` 并在 `trim_caches` 中受控回收）；
  - 渲染期每个像素按物理画幅坐标（mm）通过双层错位旋转无缝拼接块查 SAT（仅 4 次角点采样即可得任意像素面积的精确光透射率均值，再取 $-\lg T$），完美实现“100% 放大见真晶体染料云、缩略图与高分降采样强一致、暗部/高光颗粒统计自然且零帧率回退”。

> **Phase 4A 完成小结（2026-11-27）**：已按项目所有者拍板方案（`1A / 2A / 3A / 4A`）全部闭环落地。① 彻底替换旧像素网格滤波噪声（移除 `GRAIN_RADIUS = 1..8` 16 份特化管线与共享内存卷积），新建 [`crates/spektrum-core/src/film/grain.rs`](../crates/spektrum-core/src/film/grain.rs)、[`grain_tile.wgsl`](../crates/spektrum-core/src/film/grain_tile.wgsl) 与 [`grain_bake.wgsl`](../crates/spektrum-core/src/film/grain_bake.wgsl)，在固定物理毫米坐标（`256 × 256` 纹元、`1.5 μm/纹元` 覆盖 `384 μm × 384 μm`、17 档单调共享显影）上构建泊松涂布三速级卤化银晶体群 + C-41 Jarvis 扩散饱和平顶染料云 / E-6 二显留存逆序 / 黑白 Nutting 4 阶超高斯单色银粒模型，覆盖全部 3 类胶片与全部 6 个 `Frame::ALL`（7 种物理画幅）；② 采用两级 GPU 加速与 D-04 零漂移方案：Tier 1 经 11 个 WGSL Compute 入口生成精确零均值 Q14 `i32` 2D SAT（`S[256, 256] ≡ 0` 逐位成立，4 卷 LRU ≤ `51 MiB`）与 48 μm 精确圆孔径弦积分标定，Tier 2 按当前帧共享物理像素尺寸 `pt` 预烘焙自适应步长（`1 / 2 / 4`）`Rgba32Float` 2D 数组纹理（2 槽 LRU ≤ `22.5 MiB`），渲染期以 3 层 3-着色互斥 $D_4$ 正交旋转单纯形无缝拼接 + 三通道独立 `ch_hash = tile_ch` + 标量化 `dot` 双线性读取并叠 P0-5 防偏置包络回转密度域；`grain == 0.0` 惰性零分配，`Stage::release_caches` 接入 `Scheduler::release_caches` 落实 D-38 显存回收；③ `FilmStock` 维持 `format = 4`、`EditState` 维持 `format = 8`；`check` 38 册 141 项、`chain-check` 41 对 363 项全过（19 卷 `negative_granularity` ≤ `1.80%` / 7 尺度 ≤ `4.44%`、`direct_scan_shadow_grain` 纯黑 `L* = 0` 与 −3 EV 偏置 `0.0034 / 0.0068 ΔE00`、`cross_brand_granularity` 完整承接 Phase 3）；UX-06 18 组（含 Super 16）标准差差 `-0.29% .. +3.13%`（≤ `4%`）；集中刷新 16 张胶片链金样图（16 张输入/显示/导出金样图逐字节未变）；macOS Metal 与 Linux Docker lavapipe 双后端均 **`450/450`** 全过、`aarch64-apple-ios` 与双 `cargo deny` 全绿；性能详记于 [`docs/measurements/2026-11-27-phase4a-macos.md`](measurements/2026-11-27-phase4a-macos.md)（M1 Pro 换卷建表 `11.8–33.6 ms`、预烘焙 `0.82–1.70 ms`、45 MP 出图 `329.2–437.5 ms`、拖负片交互 `p95 6.77–9.65 ms`、桌面 `--bench` 合计 `p95 5.03–11.50 ms`、内存趋势 `+0.000 MiB/min`，全面守住 D-40 与 PERF-03 红线）。

### 5.2 子项 4B：多层光学传输片基光晕

- **核心原理**：
  - 将当前经验三高斯片基光晕升级为多层光学传输求解（乳剂各层物理深度：蓝 / 绿 / CL / 红，片基厚度与折射率，防光晕底层/碳层波长相关吸收率）；
  - 离线/换卷时求解物理径向点扩散函数（PSF）并分解为少量可分离或径向高斯分量，复用现有 `prepare_global` 全局低频光晕通道与分块架构；
  - 不仅让现有胶片光晕形态更真实，也为未来零臆造地推导去碳层/无防光晕特殊卷（如扩展型号）奠定物理底座。

### 5.3 子项 4C：宽域光谱重建与相机 SSF 先验（重审 D-23）

- **宽域反射率光谱重建**：将当前 Rec.2020 单切片 Jakob & Hanika 2019 曝光表扩展至覆盖完整光谱轨的宽色域基（如 ACES AP0 域 + 实测自然反射率平滑先验 + 边界单色光渐近），消除 Rec.2020 边界外的色度压缩与窄带灯光偏色；
- **相机传感器实测光谱灵敏度（SSF）先验**：仅收录宽松许可（CC0 / CC-BY / MIT / 公开学术数据集）的主流相机 380–780 nm 实测 SSF，结合 EXIF 机型自动匹配（无实测数据时无缝回落 DNG 第 6 章矩阵），进一步降低“从 RAW 到胶片 L1”的同色异谱误差。

### 5.4 子项 4D：HDR 预览与导出管线（重审 D-02）

- 结合 `D-02` 重新评估预览通道（零拷贝外部纹理 / 16-bit 浮点预览路径，兼顾 macOS EDR 与 Windows/Linux HDR）；
- 扩展反转片直扫、底片直扫与电影正片在 HDR 模式下释放 > 1.0 高光余量（绕过 Phase 1 的 SDR 0.78 肩部），并扩展 `export_encode` 支持 PQ / HLG / 扩展线性 HDR 导出。

---

## 6. 分会话施工顺序、版本接力总表与每会话必查清单

### 6.1 与既有专项（D-39 黑白暗房）的版本接力总表

为防止与已定稿的 [`docs/film-expansion-plan.md`](film-expansion-plan.md) 阶段 3（黑白暗房）发生版本号碰撞，明确约定以下**严格版本接力序列**：

| 执行顺序 | 所属专项 | 胶片包格式 `FilmStock` | 编辑状态 `EditState` | 金样图变更策略 |
|---|---|---|---|---|
| **前置接力（既有计划）** | D-39 阶段 3：黑白负片与可变反差黑白相纸 | `format = 2 → 3`（黑白负片 `[filters]` / 黑白相纸多 Grade） | `format = 4 → 5`（镜头滤镜、黑白相纸、`bw_grade`） | 既有 8 张彩色金样图逐位不变；仅新增黑白金样图 |
| **已完成（2026-11-26 合并）** | 第 3 批：半格与 Super 16、场景光源、RAW 高光恢复、去马赛克（原 Phase 2 的场景光源、原 Phase 3 的 RAW 前端与画幅） | 不变（`format = 3`） | `format = 5 → 6`（`[film] light`，`frame` 加 `super16`、`half`） | 3 张 DNG 金样图、2 张输入转换金样图更新；其余逐位不变 |
| **已完成（2026-11-26）** | **Phase 1**：默认介质匹配 + 底片直扫 + 反转片 DIR 修复与 SDR 肩部 | 维持 `format = 3`（彩色负片新增可选 `recommended_paper`，向后兼容） | `format = 6 → 7`（`DEFAULT_PAPER = "kodak-supra-endura"`，`[print] paper` 接受内置 `direct-scan-standard` / `direct-scan-soft`） | 集中更新 5 张负片与 3 张反转片金样图；新增 3 张底片直扫金样图；黑白/输入/显示/导出金样图逐字节不变 |
| **已完成（2026-11-26）** | **Phase 2**：C-41 色罩抵消 + 非线性分卷 DIR + 富士第 4 青感层 | 升级 `format = 4`（新增可选 `[spectral.donor]`、`[spatial.donor]`、`dir_kappa`、`dir_gamma`，当时兼容 v2–v4；2026-11-27 起只读第 4 版，D-41 补充六） | 维持 `format = 7`（未新增编辑字段；场景光源已在第 6 版，v1–v7 无损迁移全过） | 集中更新 11 张彩色金样图（5 负片 + 3 直扫 + 3 反转片）；黑白/输入/显示/导出金样图逐字节不变 |
| **已完成（2026-11-27）** | **Phase 3**：2383 LAD 与窄带加法印片灯 + 彩/黑白相纸纸面 + 跨品牌颗粒收口 | 维持 `format = 4`（34 份胶片包零改动） | `format = 7 → 8`（新增 `[print] surface`，v1–v7 无损迁移全过） | 既有 30 张金样图逐字节不变；新增 2 张 Phase 3 金样图（2383 LAD、Matte 纸面） |
| **已完成（2026-11-27）** | **Phase 4A**：物理毫米坐标晶体 / 染料云预计算瓦片颗粒（WGSL Compute Q14 `i32` SAT + 两级 `Rgba32Float` 预烘焙） | 维持 `format = 4`（34 份胶片包零改动） | 维持 `format = 8`（未新增编辑字段，v1–v8 无损兼容） | 集中刷新全部 16 张胶片链金样图（含彩负/直扫/反转/黑白/Phase 3）；16 张输入/显示/导出金样图逐字节未变 |
| **Session 4B–4D** | **Phase 4 其余子项**：多层光晕 / 宽域光谱与 SSF / HDR（每项独立会话） | 按各子项规格逐项评审升版 | 按各子项规格逐项评审升版 | 每子项单独验收并记录测量基线 |

> **若项目所有者决定先做 Phase 1 再做 D-39 黑白暗房**：只需在开工会话中将两者对调版本号，并在同一提交中更新本表与 `docs/specs/film-data.md`、`docs/architecture.md` 即可，确保任何时刻版本号单调递增、旧 `.spektrum` 无损迁移。

### 6.2 每个执行会话的标准收尾验收清单

任意阶段（Phase 1–4）代码开发完成后，必须全部通过以下检查方可提交到本地并向项目所有者交付验收（按 AGENTS.md 自动提交，未经同意不推送）：

1. **规格与文档同步**：更新对应 `docs/specs/*.md`、`docs/decisions.md`（若修订既有决定）、`docs/roadmap.md`（打勾并记录实测指标）与本计划对应阶段的完成小结；
2. **三层数据校验**（动了胶片包或模型时）：`spektrum-digitize check` 与 `spektrum-digitize chain-check` 全绿且 `checks.toml` / `chain.toml` 为最新；
3. **代码格式与静态检查**：
   ```sh
   cargo fmt --all
   cargo clippy --workspace --all-targets --all-features -- -D warnings
   ```
4. **双 GPU 后端全量测试**：macOS Metal 与 Linux Docker（lavapipe）均运行 `SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 全绿；
5. **跨端与许可证检查**：
   ```sh
   cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings
   cargo deny check licenses bans sources
   cargo deny --manifest-path crates/spektrum-core/Cargo.toml --config deny-core.toml check licenses bans sources
   ```
6. **性能基准回归**：在基准机上跑 `cargo run --release -p spektrum-desktop --features bench -- --bench`，结果写入 `docs/measurements/`，确认守住 D-40 的 **60 Hz 硬底线（120 Hz 加分项）** 与 PERF-03（45 MP ≤ 2 s）。
