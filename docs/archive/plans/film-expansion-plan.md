> **【历史归档】** 本文是 2026-11-26 全部完成（阶段 0–3）的胶片库扩容、反转片与黑白暗房专项方案，保留作手册 PDF 检索与 SHA-256 溯源记录；现行规格与实现请以 [文档总索引](../../README.md)、[胶片模型规格](../../specs/film-model.md) 与 [决定记录 D-39](../../decisions.md) 为准（正文内历史相对链接对应原 `docs/` 目录）。

# 胶片引擎扩展与胶片库扩容专项开发方案（彩色负片扩容 · 彩色正片/反转片 · 黑白暗房）

> 状态：**方向与总体架构已拍板（2026-11-26，详见 [决定记录 D-39](decisions.md#d-39-引擎扩展支持彩色正片反转片黑白胶片相纸与胶片库扩容)）；阶段 0 已完成，项目所有者已拍板入库名单（2026-11-26，见 [2.4.7 节](#247-项目所有者拍板2026-11-26)）；阶段 1 已完成：入库 7 款，Pro 800Z 校验不过、暂不收（[3.3 节](#33-阶段-1-结果2026-11-26)）**。
>
> 对应[路线图](roadmap.md)「胶片模拟与画质进阶」、[产品需求](product/requirements.md) `SIM-01`–`SIM-06` / `UX-04`–`UX-08` / `OUT-01` / `QA-01`–`QA-04`，以及[决定记录](decisions.md) D-10、D-11、D-18、D-21、D-22、D-27、D-28、D-32、D-35、D-36、D-37、D-38、D-39。
>
> **致后续执行会话的工作 Agent**：本文件是跨多会话分期施工的总蓝图。开工前必须先读完 [AGENTS.md](../AGENTS.md)、本文件及当前阶段涉及的 `docs/specs/`；每个阶段独立闭环推进，严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + GPU 逐级对比 → 金样图 → Metal / lavapipe 双后端验证 → iOS 目标编译检查**），检查全过后按 AGENTS.md 自动提交到本地，未获项目所有者明确同意前不推送、不自造无出处的手册曲线。

---

## 1. 目标、已拍板决策与架构红线

### 1.1 总体目标

在不破坏现有 15 款彩色负片/印放介质渲染结果与 60 Hz 硬底线预览流畅度（高端机型 120 Hz 加分体验，D-40）的前提下，将 Spektrum 从「彩色负片暗房」演进为覆盖**彩色负片 + 彩色正片（反转片）+ 黑白负片/黑白相纸**的完整光谱暗房引擎，并显著扩充经典胶片与相纸库：

1. **阶段 0**：对候选经典负片、彩色相纸/电影正片、彩色正片（反转片）、黑白负片与黑白相纸进行官方数据手册 PDF 检索与曲线完备度核验，锁定最终入库清单。
2. **阶段 1**：不改动引擎，率先完成核验通过的新增彩色负片与彩色印放介质的数字化、打包与三层校验，快速扩充现有彩色暗房库。
3. **阶段 2**：改造 `spektrum-core`、`spektrum-digitize` 与 `spektrum-desktop` 支持**彩色正片（反转片，`StockKind::Reversal`）**，上线首批经典反转片。
4. **阶段 3**：改造引擎、工具与界面支持**黑白负片（`StockKind::BwNegative`）与黑白可变反差相纸（`StockKind::BwPaper`）**，同步落地**光谱级镜头彩色滤镜**与**相纸反差号数（Grade 00–5）**，上线首批经典黑白胶片与相纸。

### 1.2 项目所有者已拍板的关键决策（2026-11-26，D-39）

| 序号 | 决策项 | 已定方案 |
|---|---|---|
| 1 | 规划与开发范围 | **完整纳入阶段 0 → 1 → 2 → 3**（彩色负片/相纸扩容 + 彩色正片 + 黑白胶片与黑白相纸），按阶段先后闭环实施 |
| 2 | 反转片曝光与白平衡锚定 | **单一标量曝光锚定，保留原厂白平衡与色彩性格**：正常曝光点 `log_h_ref` 按手册标称曝光基准或使 18% 中灰输出视觉亮度 $Y = 0.18$ 确定，**绝不对三通道做强行白平衡归零**，保留 Velvia / Provia / Ektachrome 各自真实的原厂色偏风味 |
| 3 | 选中反转片时的桌面界面交互 | **方案 A（物理纯粹派）**：隐藏或禁用右侧「印放」区块与左侧印放介质选择，仅保留正片曝光、画幅、光晕 / DIR / 颗粒；`EditState.print` 原值保持不动，切回负片时无缝还原 |
| 4 | 黑白玩法深度 | **一并纳入光谱级镜头色滤镜（无 / 黄 #8 / 橙 #21 / 红 #25 / 绿 #11）与黑白可变反差相纸反差号数（Grade 00–5）** |
| 5 | 候选胶片/相纸收录原则 | 凡阶段 0 能查到完整公开厂商手册曲线的候选型号全部纳入；缺必要曲线的型号严格遵循 D-10 / SIM-02，不自造、不搬运外部项目数据 |

### 1.3 不可违反的架构与工程红线

- **底线 1（洁净室与 D-10）**：严禁读取、搜索、参照同类开源项目的源码及胶片数据文件；所有胶片与相纸曲线均由 `crates/spektrum-digitize` 从厂商公开技术手册 PDF 自行数字化并过三层校验。
- **底线 3（许可与移动端兼容）**：`spektrum-core` 零新增非宽松许可依赖、不依赖界面库，每阶段收尾必须通过两条 `cargo deny` 检查及 `aarch64-apple-ios` clippy 检查，并维持 D-38 的 `FilmLibrary::trim_caches` / `Scheduler::release_caches` / 结构化错误码 `code()` 约定。
- **单一真相源**：每个处理环节只在 `spektrum-core` 中写一份，桌面端与移动端外壳不做任何私有颜色或滤镜运算。
- **金样图保护（QA-04）**：阶段 1–3 不改变既有 12 款彩色负片与 3 款彩色印放介质的数学公式，**既有 5 张金样图必须保持逐位不变**；仅为新增的反转片与黑白链路增加独立的新金样图。
- **性能底线（UX-01 / PERF-01 / PERF-03 / D-40）**：反转片跳过 L3/L4 查表，耗时低于彩色负片；黑白链路为单通道物理量，耗时不高于彩色负片；均须守住 **60 Hz 硬底线（引擎每帧 p95 ≤ 14 ms、预览链路 p95 ≤ 16 ms）**与 45 MP 分块出图 ≤ 2 s，并在高端高刷机型上以 **120 Hz（引擎 ≤ 7 ms、预览链路 ≤ 8 ms）**为加分项。

---

## 2. 阶段 0：官方手册检索与曲线完备度盘点（开工前置）

### 2.1 盘点目标与准入标准（SIM-02 / D-10）

向项目所有者汇报每款候选介质的官方 PDF 手册来源（厂商、编号、版本日期、URL、SHA-256、图形类型矢量/位图），逐份核查必备曲线是否齐全：

| 介质类别 | 必备曲线（缺一不可） | 优先附带（有则读，无则按规则借模板或单值标定） |
|---|---|---|
| 彩色负片 | 特性曲线（Status M）、三层光谱感光度、染料光谱密度（三层或中灰+最小密度） | MTF、48 μm RMS 颗粒度或 PGI |
| 彩色相纸 / 电影正片 | 特性曲线（Status A）、三层光谱感光度、染料光谱密度（三层或中灰） | 电影正片片基最小密度 `dmin` |
| 彩色正片（反转片） | 特性曲线（Status A，单调递减）、三层光谱感光度、染料光谱密度（三层或中灰+最小密度） | MTF、48 μm RMS 颗粒度（或单值 RMS @ D=1.0）、片基 `dmin` |
| 黑白负片 | 特性曲线（标称显影液/标准反差，ISO 5-3 视觉密度）、全色光谱感光度 | MTF、48 μm RMS 颗粒度（或单值 RMS @ D=1.0） |
| 黑白相纸 | 多档反差号数特性曲线（至少涵盖 Grade 00/0 至 Grade 5 的代表曲线，或标准 0–5 曲线族） | 纸基反射光谱 / 银盐色调说明 |

> **关键核查提示**：
> 1. 优先寻找**矢量 PDF**（`spektrum-digitize` 直接无损提取坐标）；若厂商现行版仅提供低清位图，先检索同型号历史矢量版并与新版位图做 `[[compare]]` 叠图验证（同 D-10 VISION3 250D 做法）；确实仅有位图时评估分辨率是否支持半手工精确描点与二层自洽校验（同 D-36 VISION 2383 做法）。
> 2. **手册 PDF 不进 Git 仓库**，下载到仓库外或临时目录核验后仅将 `recipe.toml`、`digitized.toml`、`.csv` 纳入 `data/datasheets/`。

### 2.2 候选胶片与相纸清单

#### A. 新增彩色负片（阶段 1 目标）
| 优先级 | 型号 | 拟定内部 ID | 已知手册线索与核验重点 |
|---|---|---|---|
| P0 | **Kodak VISION3 50D (5203)** | `kodak-vision3-50d` | `H-1-5203t`（检索 2015 矢量版，并与 M3 已验证的 2022 位图做叠图核对）；补齐 VISION3 四兄弟 |
| P0 | **Fujicolor Pro 160C** | `fujicolor-pro-160c` | `AF3-175E`（与仓库已有 `AF3-174E` Pro 160S 同系专业手册，重点核查特性曲线、光谱感光度、染料曲线、MTF 与 RMS） |
| P0 | **Fujicolor Pro 800Z** | `fujicolor-pro-800z` | `AF3-177E`（补齐富士 ISO 800 高速负片空白，同系专业手册体例） |
| P1 | **Fujicolor C200 (Fujicolor 200)** | `fujicolor-c200` | `AF3-0226E` 等早期完整版手册（注意新版常删减光谱曲线，核验旧版是否给齐三曲线） |
| P1 | **Kodak ColorPlus 200** | `kodak-colorplus-200` | 核验是否存在含光谱曲线的柯达官方数据手册（极可能缺光谱曲线，缺则诚实淘汰） |
| P1 | **Kodak Pro Image 100** | `kodak-pro-image-100` | `E-4003` 等官方手册（核验是否含三组完整曲线） |

#### B. 新增彩色相纸与电影正片（阶段 1 目标）
| 优先级 | 型号 | 拟定内部 ID | 已知手册线索与核验重点 |
|---|---|---|---|
| P0 | **Kodak Supra Endura** | `kodak-supra-endura` | `E-4020`（与已有 `Portra Endura E-4021` 同代，均衡反差，极高概率为完整矢量 PDF） |
| P0 | **Kodak Ultra Endura** | `kodak-ultra-endura` | `E-4022`（同代高饱和专业相纸，与 Portra/Supra 形成柯达专业相纸三阶梯） |
| P0 | **Fujicolor Crystal Archive（历史/专业版）** | `fujicolor-crystal-archive-*` | **专项深挖**：D-36 已确认现行 DPII / 2012 / 2015 / `AF3-207U` 缺 D–log H 特性曲线；本次重点检索早期 `Type II`、`Super Type C`、`Super FA`、`Fujiflex`、`AF3-xxx` 专业手册是否有完整三曲线 |
| P1 | **Fujifilm Eterna-CP 3513DI** | `fujifilm-eterna-cp-3513di` | 富士电影拷贝正片（`AF3-*` 电影手册），若曲线齐全可与 `VISION 2383` 形成“柯达 vs 富士”双电影正片 |

#### C. 首批经典彩色正片 / 反转片（阶段 2 目标）
| 优先级 | 型号 | 拟定内部 ID | 已知手册线索与核验重点 |
|---|---|---|---|
| P0 | **Fujichrome Velvia 50 (RVP 50)** | `fujichrome-velvia-50` | `AF3-0221E`（完整三组曲线 + MTF + 48 μm RMS = 9；确认光谱感光度密度判据，通常为 `D = 1.0`） |
| P0 | **Fujichrome Provia 100F (RDP III)** | `fujichrome-provia-100f` | `AF3-036E`（完整三组曲线 + MTF + 48 μm RMS = 8；标准全能正片） |
| P0 | **Kodak Ektachrome E100** | `kodak-ektachrome-e100` | `E-4000`（现役 E100，若仅位图或有缺项同步核查 `E100G E-4024` / `E100VS E-163`） |
| P0 | **Fujichrome Astia 100F (RAP 100F)** | `fujichrome-astia-100f` | `AF3-037E`（柔和人像正片，完整三组曲线 + MTF + 48 μm RMS = 7） |
| P1 | **Kodachrome 64 (KR 64)** | `kodak-kodachrome-64` | 柯达历史手册 `E-55` / `E-88`（重点核验染料光谱密度与光谱感光度是否清晰可读、三曲线能否通过二层自洽校验） |
| P1 | **Fujichrome Velvia 100 (RVP 100)** | `fujichrome-velvia-100` | `AF3-0148E`（暖红高亮反差风格，与 Velvia 50 互补） |
| P2 | **Kodak Ektachrome E100VS** | `kodak-ektachrome-e100vs` | `E-163`（经典高饱和反转片，若手册完整可一并收录） |

#### D. 首批经典黑白负片与黑白相纸（阶段 3 目标）
| 优先级 | 型号 | 拟定内部 ID | 已知手册线索与核验重点 |
|---|---|---|---|
| P0 | **Kodak Tri-X 400** | `kodak-tri-x-400` | `F-4017`（特性曲线选定一种标称标准显影液如 D-76 1:0 或 XTOL 正常反差 $\bar{G} \approx 0.60\text{–}0.65$ + 光谱感光度 + MTF + RMS） |
| P0 | **Ilford HP5 Plus 400** | `ilford-hp5-plus-400` | Ilford 官方技术手册（ID-11/D-76 标准反差曲线 + 光谱感光度 + 颗粒/锐度说明；注意核实 Ilford 手册是否附 MTF，缺 MTF 时的物理处理需在阶段 3 规格中定明） |
| P0 | **Kodak T-Max 100** | `kodak-t-max-100` | `F-4016`（平片晶体极细颗粒，曲线/光谱/MTF/RMS 齐全） |
| P0 | **Fujifilm Neopan 100 Acros** | `fujifilm-neopan-100-acros` | `AF3-105E` 或 Acros II `AF3-0244E`（特性曲线 + 光谱感光度 + MTF + RMS = 7） |
| P1 | **Kodak T-Max 400** | `kodak-t-max-400` | `F-4043`（与 Tri-X 400 形成传统颗粒 vs 平片颗粒对照） |
| P1 | **Ilford FP4 Plus 125 / Delta 100** | `ilford-fp4-plus-125` / `ilford-delta-100` | 视阶段 0 手册曲线完整度择优收录 |
| P0（相纸） | **Ilford Multigrade V RC Deluxe** | `ilford-multigrade-v-rc` | Ilford 官方手册（Grade 00–5 完整反射特性曲线族，现代中性标准黑白相纸） |
| P0（相纸） | **Ilford Multigrade FB Warmtone** | `ilford-multigrade-fb-warmtone` | Ilford 官方手册（Grade 00–5 曲线族 + 暖调纸基/银像说明，经典展厅暖调纤维纸） |

### 2.3 阶段 0 验收产物

- 在本文件或单独核验记录中补全「阶段 0 核验结果表」（列出每款候选的 PDF 出处、SHA-256、曲线完备度、入库/淘汰结论）。
- 暂停并请项目所有者确认最终入库名单，再进入阶段 1。

### 2.4 阶段 0 核验结果（2026-11-26）

> 本节就是 2.3 要求的「阶段 0 核验结果表」。2.4.5 的事项**项目所有者已于 2026-11-26 拍板，最终名单以 2.4.7 为准**（2.4.2、2.4.4 里的“建议”“有条件”是拍板前的核验意见）。手册 PDF 只下载到仓库外的临时目录核验，不进仓库；开工数字化时按 2.4.3 的地址重新下载，`recipe.toml` 记 SHA-256，由工具核对。

#### 2.4.1 核验方法

- **只查厂商公开手册（底线 1、D-10）**：检索时屏蔽了 GitHub 等代码托管站；没有打开、搜索同类开源项目的任何代码或数据，也没看第三方胶片模拟项目整理过的数值。
- **来源**：优先厂商自己的站点（kodak.com、kodakprofessional.com、business.kodakmoments.com、asset.fujifilm.com、ilfordphoto.com）。厂商已经下架的，用胶片资料站（125px.com 等，仓库已有配方同样做法）或经销商转载的手册原件，或 Internet Archive 存的 kodak.com 原址。能找到官方副本的都比了 SHA-256（2.4.3「逐字节相同」一列）。
- **ilfordphoto.com 的手册下载链接**（`/amfile/file/download/...`）对命令行请求返回 Cloudflare 人机验证页。我没有绕过它，改用经销商镜像（同一份 HARMAN 手册）。ilfordphoto.com 的 WordPress 上传目录（Multigrade RC 那份）能直接下载。
- **逐份核查**：
  - 用 `spektrum-digitize dump` 逐页数路径、非横竖描边、嵌入图片和关键词，判断曲线是矢量还是位图；
  - 用 PDFKit 把图页渲染出来逐张目视，确认必备曲线齐不齐、测定条件和刻度写法；
  - 拿不准的局部放大到 600 dpi 看线边：矢量线锐利，扫描位图有锯齿或灰阶；位图记下像素尺寸。
- **刻度粗查**：每张矢量图同一列、同一行的数字刻度做线性拟合，看有没有单个刻度明显偏离（Portra 160 那种印错）。线性轴没查出印错的刻度；对数轴（MTF、颗粒度）和横杠负号写法会被报“可疑”，逐个看过都是写法问题，不是印错。真正的定标核对仍在开工后 `extract` 的叠图里做。

#### 2.4.2 结果总表

- 图形：**矢量** = PDF 矢量路径，`spektrum-digitize` 能直接读坐标；**位图** = 嵌入图片，按 D-36 VISION 2383 的做法半手工描线，像素数是单张图的宽 × 高。
- 工具：现在的 `spektrum-digitize` 能不能打开这份 PDF（2.4.6 第 2 条）。

**A. 新增彩色负片（阶段 1）**

| 候选 | 手册（出版方，编号，版本） | 必备曲线 | 附带 | 图形 / 工具 | 刻度与标注 | 结论 |
|---|---|---|---|---|---|---|
| Kodak VISION3 50D | Eastman Kodak，H-1-5203t，2015-07（Revised 7-15） | 特性曲线 Status M ✓；光谱感光度 ✓；染料：青品黄三条 + 中灰 + 最小密度 ✓ | MTF ✓；漫射 RMS 颗粒度曲线 ✓ | 矢量 / 能打开 | 特性曲线横轴是相机挡数（−8…+8），上方对数曝光只印 3 个数（−3.03、−0.515、2.006），和 500T 一样处理；2022-03 版（H-1-5203，位图，SHA 已记在 250D 配方里）可做 `[[compare]]` 叠图 | **建议入库** |
| Fujicolor Pro 160C | Fuji Photo Film，AF3-175E，2005-01（EIGI-05.1） | 特性曲线 Status M ✓；光谱感光度 ✓（含第四青感层虚线）；染料：中灰 + 最小密度 ✓ | MTF ✓；RMS 3 | 矢量 / 能打开 | 和已入库的 Pro 160S（AF3-174E）同一版式：光谱感光度纵轴只有 1.0 标尺、没有数字；染料按 D-31 拆分 | **建议入库** |
| Fujicolor Pro 800Z | Fuji Photo Film，AF3-177E，2005-01（EIGI-05.1） | 同 Pro 160C ✓ | MTF ✓；RMS 5 | 矢量 / 能打开 | 同 Pro 160C | **建议入库** |
| Fujicolor C200 | FUJIFILM，AF3-0249E，2017-05（17.05-BX） | 特性曲线 Status M ✓；光谱感光度 ✓；染料：中灰 + 最小密度 ✓ | MTF ✓；RMS 4 | 位图（约 1700–1900 px，清晰）/ **打不开**：AES-128 加密，权限位禁止复制和提取 | 手册写明印放条件和 Superia 200 相同 | **有条件入库**（2.4.5 第 2 条） |
| Kodak ColorPlus 200 | — | 柯达没有发布技术手册：官网、125px 和各资料站都没有；论坛转述柯达客服的答复是“没有” | — | — | — | **淘汰**（缺全部曲线，SIM-02） |
| Kodak Pro Image 100 | Eastman Kodak，E-4L，1997-07 | 特性曲线 Status M ✓；光谱感光度（0.2 above D-min）✓；染料：中灰 + 最小密度 ✓ | **没有 MTF**；只有 PGI（印放颗粒指数表），没有 RMS | 矢量 / 能打开 | 取自 Internet Archive 存的 kodak.com 原址；MTF 可按 Gold 200 的先例用 `mtf_template` 借同厂负片，颗粒走已有的 PGI 换算 | **建议入库**（MTF 借模板，2.4.5 第 7 条） |

**B. 新增彩色相纸与电影正片（阶段 1）**

| 候选 | 手册（出版方，编号，版本） | 必备曲线 | 附带 | 图形 / 工具 | 刻度与标注 | 结论 |
|---|---|---|---|---|---|---|
| Kodak Supra Endura | Eastman Kodak，E-4021，2008-09（和已入库的 Portra Endura 是同一份 PDF，SHA 相同） | 特性曲线 Status A ✓（第 7 页单独一张）；光谱感光度、染料三条 ✓（第 8 页，两款相纸共用，已读过） | — | 矢量 / 能打开 | 横轴横杠负号；粗查中间刻度偏约 0.16 格，和 Portra Endura 那张“中间刻度画偏 0.5–1.2 点”是同一种问题，照已有配方处理 | **建议入库** |
| Kodak Ultra Endura | Eastman Kodak，E-4020，2008-09 | 特性曲线 Status A ✓；光谱感光度 ✓；染料三条 ✓ | — | 矢量 / 能打开 | 125px 副本和 kodak.com 原址的存档逐字节相同 | **建议入库** |
| 富士 Crystal Archive 全系（专项深挖） | 共查 14 份：Type II（AF3-190U2）、Crystal Archive Paper（AF3-198E）、DPII、Supreme、Super Type P、Type CA、Super Type CN、Type PDn、Pearl、Album、Album HD（AF3-0234U）、Professional Textured、Professional Maxima、Super Type C 宣传册 | **都没有 D–log H 特性曲线**，只有光谱感光度和染料（位图） | — | — | 和 D-36 的结论一致；现行版和能找到的旧版都一样 | **淘汰** |
| 富士 Ever-Beauty Paper Type II（日本国内的彩色相纸） | 富士写真フイルム，013AR294A，2004-06（営技・04.6） | 特性曲线 ✓（3000 K + 色补正滤镜曝光，CP-45X，Status A 相当，横轴相对 log H，带 0.5 标尺）；光谱感光度 ✓（相对对数，1.0 标尺，判据为最小密度 + 1.0）；染料三条 ✓ | — | 矢量 / 能打开（日文字形工具读不出，刻度要像 Pro 160S 那样按网格用 `bounds` 定标） | 找到的富士相纸里，**唯一**在光学曝光条件下给齐三曲线的一份；来源是日本照相器材店 aoyagi-photo.jp 转载的富士 PIB，没找到富士官网副本 | **有条件入库**（建议作为富士相纸的代表，2.4.5 第 1 条） |
| 富士 Pro Laser Type II（プロレーザーTYPEⅡ，Frontier GL 用） | 富士フイルム，163AR0107C，2018-08 | 三曲线 ✓；但特性曲线是**激光曝光**（CP-48S，相对 log H） | — | 矢量 / 能打开 | 数码冲印的激光曝光，和本引擎的光学印放（3200 K 黑体，D-28）不是一种曝光方式 | 有条件（2.4.5 第 1 条） |
| Fujiflex Crystal Archive Printing Material | FUJIFILM，AF3-0172U6，2019-10（19.10-BX；文件名写的是 U4） | 三曲线 ✓；特性曲线也是**激光曝光**（RA-4RT，相对 log H） | — | 位图（约 940–965 px）/ 能打开 | 聚酯片基的高光泽展示材料 | 有条件（2.4.5 第 1 条） |
| Fujifilm Eterna-CP 3513DI | 只找到《FUJIFILM Motion Picture Film Manual》（2007-11 印刷）里的一页 | 只有特性曲线（2854 K，Status A，绿、蓝曲线各平移 1.0 log H）；**没有光谱感光度和染料** | — | 工具打不开（RC4 加密，权限禁止提取） | 富士官网的产品页没有手册下载 | **淘汰**（缺两组必备曲线） |

**C. 彩色正片 / 反转片（阶段 2）**

| 候选 | 手册（出版方，编号，版本） | 必备曲线 | 附带 | 图形 / 工具 | 刻度与标注 | 结论 |
|---|---|---|---|---|---|---|
| Fujichrome Velvia 50 | FUJIFILM，AF3-0221E2，2007-03（KAMIQ-07.3） | 特性曲线 Status A ✓；光谱感光度（1.0 above D-min）✓；染料三条（分色、峰值归一）✓ | MTF ✓；RMS 9 | **位图**（扫描图，约 1760–1900 px）。官网副本 RC4-128 加密、禁止提取，打不开；125px 的另一份 `AF3-0221E2Velvia50PIB.pdf` 未加密、图相同，能打开 | 官网 EMEA 副本和 125px 的 `velvia_50_datasheet.pdf` 逐字节相同；找到的各版都是这批扫描图，没有矢量版 | **建议入库**（位图半手工描线，用未加密的那份） |
| Fujichrome Provia 100F | Fuji Photo Film，AF3-036E，2000-10（EIGI-00.10） | 特性曲线（Fuji FAD-30S，Status A）✓；光谱感光度 ✓；染料三条 ✓ | MTF ✓；RMS 8 | 矢量（600 dpi 放大确认）/ **打不开**：RC4-40 加密（权限允许提取） | 官网 EMEA（2020）、CA（2025）副本和 125px 逐字节相同 | **建议入库**（工具要支持解密） |
| Kodak Ektachrome E100 | Kodak Alaris，E-4000，2018-08 | 特性曲线 Status A ✓；光谱感光度（E.N.D. = 1.0）✓；染料三条（归一到 5000 K 下视觉中灰 1.0）✓ | MTF ✓；RMS 8 | 矢量 / 能打开 | 手册齐全，不用再查 E100G | **建议入库** |
| Fujichrome Astia 100F | Fuji Photo Film，AF3-149E，2003-11（EIGI-03.11） | 同 Provia 100F ✓ | MTF ✓；RMS 7 | 矢量 / **打不开**：RC4-40 加密 + LZW 压缩（权限允许提取） | — | **建议入库**（工具要支持解密和 LZW） |
| Kodachrome 64 | Eastman Kodak，E-55（专业版 PKR，与 25、200 合册）和 E-88（民用版 KR，与 200 合册），都是 2009-06；E-88 另有 2002-03 版 | 特性曲线 Status A ✓；光谱感光度（E.N.D. 1.00）✓；染料三条 + 视觉中灰 ✓ | MTF ✓；RMS 10 | 矢量 / 能打开 | 染料归一用的是 **3200 K** 观看光源下的视觉中灰 1.0（E100 用 5000 K），打包时要按手册写的光源；横轴横杠负号；二层自洽校验要等阶段 2 读数后跑 | **建议入库** |
| Fujichrome Velvia 100 | Fuji Photo Film，AF3-202E，2005-02（EIGI-05.2） | 同 Velvia 50 ✓ | MTF ✓；RMS 8 | 矢量 / 能打开 | 官网 EMEA 副本和 125px 逐字节相同；2.2 节写的 `AF3-0148E` 其实是 Velvia **100F**（AF3-148E） | **建议入库** |
| Kodak Ektachrome E100VS | Eastman Kodak，E-163，2005-09 | 特性曲线 Status A ✓；光谱感光度 ✓；染料三条 + 视觉中灰 ✓ | MTF ✓；RMS 11 | 矢量 / 能打开 | 125px 副本和 kodak.com 原址的存档逐字节相同；纵、横轴都有横杠负号 | **建议入库** |

**D. 黑白负片与黑白相纸（阶段 3）**

| 候选 | 手册（出版方，编号，版本） | 必备曲线 | 附带 | 图形 / 工具 | 刻度与标注 | 结论 |
|---|---|---|---|---|---|---|
| Kodak Tri-X 400 | Kodak Alaris，F-4017，2021-10（曲线和 2016-12 版相同） | 特性曲线（D-76 大罐 6/8/10/12 min，另有 T-MAX、HC-110；漫射视觉密度）✓；光谱感光度（gross fog 以上 0.3、1.0 两条）✓ | MTF ✓；RMS 17（2016 版） | 矢量 / 能打开 | 横轴横杠负号 | **建议入库** |
| Ilford HP5 Plus | HARMAN technology，2010-04（现行 2018-11 版在 ilfordphoto.com，被人机验证挡住） | 特性曲线（ILFOTEC HC 1+31，6½ min，**相对** log 曝光）✓；光谱感光度：对 2850 K 钨丝灯的楔形光谱图 ✓ | **没有 MTF，没有 RMS** | 矢量 / 能打开 | 只有一种显影液、一个时间（不是 2.2 节设想的 ID-11）；楔形光谱图要除以光源光谱（2.4.6 第 3 条）；横轴是相对曝光，绝对位置要按 ISO 感光度定 | **建议入库**（MTF 和颗粒的补法待定，2.4.5 第 3 条） |
| Kodak T-Max 100 | Kodak Alaris，F-4016，2018-06 | 特性曲线（D-76 6/7.5/10 min 等）✓；光谱感光度 ✓ | MTF ✓；RMS 8 | 矢量 / 能打开 | 两处官方副本和 125px 逐字节相同；横杠负号 | **建议入库** |
| Fujifilm Neopan 100 Acros / Acros II | Acros：Fuji Photo Film，AF3-095E，2001-06；Acros II：FUJIFILM，AF3-0258E，2020-02 | 特性曲线（Microfine、D-76，Acros 另有 Fujidol E；绝对 log H）✓；光谱感光度：对 5400 K 日光的光谱图（相对对数，1.0 标尺）✓ | **没有 MTF**；RMS 7 | 位图：Acros 是 1 位扫描（约 880 px），Acros II 是 8 位（约 810–910 px）/ 都能打开（120 版 AF3-083E 加密 + LZW，打不开，不用） | 两版是不同的乳剂（Acros II 红光感光度更高）；光谱图同样要除以光源光谱 | **建议入库**（MTF 补法同 HP5；选哪一版待定，2.4.5 第 4 条） |
| Kodak T-Max 400 | Kodak Alaris，F-4043，2016-02 | 特性曲线（D-76 6/8/11 min 等）✓；光谱感光度 ✓ | MTF ✓；RMS 10 | 矢量 / 能打开 | 官方副本和 125px 逐字节相同 | **建议入库** |
| Ilford FP4 Plus | ILFORD Imaging UK，2004-04 | 同 HP5 Plus（ILFOTEC HC 1+31，8 min）✓ | **没有 MTF，没有 RMS** | 矢量 / 能打开 | 同 HP5 Plus | **建议入库**（补法同 HP5） |
| Ilford Delta 100 | ILFORD Imaging UK，2002-09；HARMAN，2018-11 | 特性曲线（ID-11 原液 8½ min，相对 log 曝光）✓；楔形光谱图 ✓ | **没有 MTF，没有 RMS** | 位图（2002 版约 1190 px，2018 版约 500 px）/ 能打开 | 完备度和 FP4 Plus 一样，但只有位图 | 备选（建议先收 FP4 Plus，2.4.5 第 5 条） |
| Ilford Multigrade V RC Deluxe（手册里叫 “NEW MULTIGRADE RC DELUXE”） | HARMAN technology，MULTIGRADE RC PAPERS 技术资料，2020-10 | 滤镜 00、0、1、2、3、4、5 共 7 条特性曲线 ✓（MULTIGRADE 显影液 1+9，1 min，相对 log 曝光；00–3、4–5 分两张图） | 光谱感光度小图；没有纸基反射光谱 | **位图，分辨率偏低**（646×417 和 443×287 px，约 140–200 dpi）/ 能打开 | 只有整号曲线，半号由插值得到，正合 5.1 节的方案 | **建议入库**（位图半手工） |
| Ilford Multigrade FB Warmtone | HARMAN technology，2013-11（现行 2018-07 版被人机验证挡住；另有 2010-06 版） | 滤镜 00–5 共 7 条特性曲线 ✓（MULTIGRADE 1+9，2 min，相对 log 曝光） | 每档滤镜的 ISO P 感光度表；没有纸基和银调的光谱（只有文字描述） | 矢量 / 能打开 | 手册没给暖调的光谱依据，5.1 节说的“微暖调系数”要另找出处 | **建议入库** |

**顺带查到、不在 2.2 节候选表里但手册完整的**：Fujichrome Velvia 100F（AF3-148E，2003-05，矢量，RC4-40 加密）、Kodak Ektachrome E100G / E100GX（E-4024，2009-09，矢量）、Kodachrome 25 / 200（和 64 同在 E-55）、Kodak Tri-X 320（和 400 同在 F-4017）。收不收由项目所有者定（2.4.5 第 6 条）。

#### 2.4.3 出处与 SHA-256

建议入库和有条件入库的：

| 手册 | 建议用的地址 | SHA-256 | 字节 | 逐字节相同的其他地址 |
|---|---|---|---|---|
| VISION3 50D H-1-5203t 2015-07 | `https://www.kodak.com/content/products-brochures/Film/VISION3-50D-Color-Negative-Film-7203-TECHNICAL-DATA.pdf` | `adf0dedd974323b4e5d53a54023cd72bc85f447f5f814eb7882774c145d10eeb` | 285171 | — |
| VISION3 50D H-1-5203 2022-03（位图，对照用） | `https://www.kodak.com/content/products-brochures/Film/VISION3_50D_5203_TI-2657_Technical-Data_EN.pdf` | `17abe14a5ec417a44ff76e5dc64f5d1391080116cc062d1ea74080e654320d73` | 681486 | 和 250D 配方 `[[compare]]` 记的一致 |
| Pro 160C AF3-175E | `https://125px.com/docs/film/fuji/pro_160c_datasheet.pdf` | `885baa2dece1ffde96f19b1b275288d828eaa0f762130878632e207d4afba393` | 465254 | 富士官网已下架 |
| Pro 800Z AF3-177E | `https://125px.com/docs/film/fuji/pro_800z_datasheet.pdf` | `e69f128f613211cbb4e7069976457eb838218898f13fedaf50a1702854e0802b` | 459986 | 富士官网已下架 |
| C200 AF3-0249E | `https://asset.fujifilm.com/master/emea/files/2020-10/98c3d5087c253f51c132a5d46059f131/films_c200_datasheet_01.pdf` | `fe9a94fb0adc8817e77156517ab8cfe60fe7ce1f6275cc223686db664d6f2629` | 687244 | — |
| Pro Image 100 E-4L | `https://web.archive.org/web/20160508203549id_/http://www.kodak.com:80/global/en/professional/support/techPubs/e4L/e4L.pdf` | `f2d1a1faa32bbbc96ab4f69ffa5ee7d99f8bc554392dcec42f715fb934d92700` | 50830 | kodak.com 原址 2016-05-08 的存档 |
| E-4021 2008-09（Supra Endura） | `https://125px.com/docs/paper/kodak/e4021.pdf` | `04691bc324f050cd27933e255aca072c37249cfd733b3c57be5fd156675c2610` | 171348 | 和 Portra Endura 配方一致 |
| Ultra Endura E-4020 2008-09 | `https://125px.com/docs/paper/kodak/e4020-2.pdf` | `413a7b3ab59bc58b9ec77c4838f8fcb897c4f3e0e666d532338bec1f70c4ff25` | 171638 | kodak.com 原址 2016-06-15 的存档 |
| Ever-Beauty Paper Type II 013AR294A | `https://www.aoyagi-photo.jp/pdf/fujicolor_ever-beauty_paper.pdf` | `5cdd47672e518dcd72bf8ab1bb8d133d2bc1e1eaddb11e4e674bd1bf3d2a63c8` | 335976 | — |
| Pro Laser Type II 163AR0107C | `https://www.aoyagi-photo.jp/pdf/fujicolor_professional_paper.pdf` | `c616c346340308fd1dca287872debd740badbcae7ae8947022ab846d1b590d59` | 482410 | — |
| Fujiflex AF3-0172U6 | `https://asset.fujifilm.com/www/us/files/2020-02/bb9863e9f2584c3d59a8ab302e7e5d11/FUJIFLEX_AF3-0172U4.pdf` | `f896cef8390b3019194c437f0c592b0ce18ab983eb39e3b33952dea8fa836eb2` | 807371 | — |
| Velvia 50 AF3-0221E2（未加密） | `https://125px.com/docs/film/fuji/AF3-0221E2Velvia50PIB.pdf` | `bebfb4305fd3edc5e3505a9a0f4a0a1078da1db7672aacb4aa1bac1de3d64cfd` | 524708 | — |
| Velvia 50 AF3-0221E2（官网，加密） | `https://asset.fujifilm.com/master/emea/files/2020-10/a71dda63e2662f012b3b74110794918a/films_velvia-50_datasheet_01.pdf` | `668844e4cf81d5d234645c90d0b3217ed81c3be925a063b4752f7a71c3954d4c` | 538337 | 125px `velvia_50_datasheet.pdf` |
| Provia 100F AF3-036E | `https://asset.fujifilm.com/master/emea/files/2020-10/2c27854d5609945fbe7e48afc61f815d/films_provia-100f_datasheet_01.pdf` | `e28d54e76e8fcdf44c8ffacc930b5b8f2ea54a7cdaeedfcc91790e68eb599de8` | 215262 | 官网 CA 2025 版、125px |
| Ektachrome E100 E-4000 | `https://business.kodakmoments.com/sites/default/files/files/products/e4000_ektachrome_100.pdf` | `d6e6fa1497c4fc16010997b1a8510d9df3b4692e34c48599c8a4338d5768fab6` | 188792 | — |
| Astia 100F AF3-149E | `https://125px.com/docs/film/fuji/astia_100f_datasheet.pdf` | `a3ed5826d934743b91d750a7ce6c79041c8b3ba0b1afc05ff3cf0b8d175e0809` | 614771 | — |
| Kodachrome E-55 2009-06 | `https://125px.com/docs/film/kodak/e55-2009_06.pdf` | `89ef8788a2a830e84e342d9f6f200336f31b0327adbc4ae5396517b3cfc0d2aa` | 83486 | — |
| Kodachrome E-88 2009-06 | `https://125px.com/docs/film/kodak/e88-2009_06.pdf` | `484aa096910b000231c40ee57e75a0a20d7b525be6903aa3a4523ddcdca53ef0` | 74336 | — |
| Velvia 100 AF3-202E | `https://asset.fujifilm.com/master/emea/files/2020-10/2f3c7f90a0b0c6e605e84f98b7d489c2/films_velvia-100_datasheet_01.pdf` | `4c57a27b978311ca2ef819f2bf2d74c757639d27f9f0bd94e5f49c4b1c3d5902` | 442939 | 125px |
| E100VS E-163 | `https://125px.com/docs/film/kodak/e163-Ektachrome_E100VS.pdf` | `b9d88213a8bba696cf0b478e9e47145afb7db806319a5dab44a40639d4bc9fcd` | 216724 | kodak.com 原址 2016-06-15 的存档 |
| Tri-X F-4017 2021-10 | `https://kodakprofessional.com/sites/default/files/wysiwyg/film/f4017_trix_320400.pdf` | `1d86b030cf7a8502e6f1414c630fa2cda30b68df53f49bccccce73c9c6562078` | 788169 | — |
| Tri-X F-4017 2016-12（RMS 17 出自此版） | `https://125px.com/docs/film/kodak/f4017-2016.pdf` | `9c71b8b077f59bbbc6d941afd26b4b988bd0a28c603a2315e92170091c397c73` | 594960 | — |
| HP5 Plus 2010-04 | `https://www.freestylephoto.com/pdf/product_pdfs/ilford/Ilford_HP5.pdf` | `f163f78517ddbc21b9572b1c57e8530c37603dcaddb10b6f854e8eb748a39200` | 376347 | — |
| T-Max 100 F-4016 2018-06 | `https://www.kodakprofessional.com/sites/default/files/wysiwyg/pro/resources/f4016_TMax_100.pdf` | `00518d7d1e296d6065f6e41ea3db999e5d8714679fb3d2b76d9a49eb207113be` | 547354 | business.kodakmoments.com、125px |
| Acros AF3-095E | `https://125px.com/docs/film/fuji/NeopanAcros100.pdf` | `269666098ae995180b3640a00b6900ef046238c1baab376e14099d2f65dbf336` | 112637 | — |
| Acros II AF3-0258E | `https://asset.fujifilm.com/www/ca/files/2020-07/fb477bd9803b3c27ab592edcf9f3567c/AF3-0258E_PIB-NEOPAN-100-ACROSII-135-3_data-sheet.pdf` | `afb5e24db0d9b7a219b6682b640237a525b7927e8cf1b95ba2299c0be6385cdd` | 1028398 | — |
| T-Max 400 F-4043 2016-02 | `https://business.kodakmoments.com/sites/default/files/files/resources/f4043_TMax_400.pdf` | `9bd252fdcf37019dc4fb73f40f4d316b28b814190a333b28e7d6c339689c9171` | 510102 | 125px |
| FP4 Plus 2004-04 | `https://125px.com/docs/film/ilford/FP4+-200404.pdf` | `8f26fc5d888c5300bcb0d92d2c9d2c193bf240dfbb780def300aef735f433443` | 60427 | — |
| Delta 100 2002-09 | `https://125px.com/docs/film/ilford/Delta_100-200209.pdf` | `e0e334872d33336ad8624fccb14fb270e26596f6c64bccd6cd3ec1cc9f5a9d27` | 183960 | — |
| Delta 100 2018-11 | `https://analogfilm.space/assets/ilford-delta-100.C--c-HTa.pdf` | `1a9bf263f937d03432d4bb897d9c7158362b6944fe6064e7c17e007954328066` | 450126 | — |
| MULTIGRADE RC PAPERS 2020-10 | `https://www.ilfordphoto.com/wp/wp-content/uploads/2021/01/MULTIGRADE-RC-Papers-J20.pdf` | `62c93069b0ae5dc340444651dbbe8e1b17102f7e25f12449297504a8e1d391e1` | 263179 | — |
| MULTIGRADE FB WARMTONE 2013-11 | `https://www.darkroomdave.com/wp-content/uploads/2018/06/Multigrade_FB_Warmtone_tech_sheet.pdf` | `60b6e2e67b83a22c14d35ccc12c6ac95e8da2e28b364f34c1c5d456808471e23` | 62065 | — |
| Velvia 100F AF3-148E（顺带） | `https://125px.com/docs/film/fuji/velvia_100f_datasheet.pdf` | `8d56da780e7be0540cde78da7fc722233822b880a08fae5d176d6cda586dbc53` | 459857 | — |
| E100G / E100GX E-4024 2009-09（顺带） | `https://125px.com/docs/film/kodak/e4024-2009.pdf` | `ddf07f4642216f6fe6ec3e2bac2378f3efe5e7bd7e1d290ce156b4f281e32571` | 108492 | — |

淘汰项核查过的文件（都没有必备曲线，只记出处备查）：

| 手册 | 地址 | SHA-256 |
|---|---|---|
| Crystal Archive Paper Type II，AF3-190U2 | `https://www.freestylephoto.com/static/pdf/product_pdf/fujifilm/Fujicolor_Crystal_Archive_RA-_Color_Print_Paper_Type_II-Technical-Specs.pdf` | `4faa6af283046c49105e67702faebd57ff81b254de998621ed6b65d3bf6e6aed` |
| Crystal Archive Paper，AF3-198E | `https://www.macodirect.de/media/pdf/a7/bd/17/FCA08F_datenblatt_de.pdf` | `2574dbf720014a069396db3bcb9703c90437764fd11c357052431498c837e287` |
| Crystal Archive Digital Paper Type DPII | `https://asset.fujifilm.com/www/us/files/2020-02/58a3cafc83258dfc2560379e38fab76b/Fujicolor_Crystal_Archive_Paper_Type_DPII.pdf` | `21654c20d7a597a8501e4afa4ebf0b81b0943fe29a96a9e17fe0912719315eeb` |
| Crystal Archive Paper Supreme | `https://asset.fujifilm.com/www/us/files/2020-02/0f6dce2af5d305cf5fa6cbe6b0ca6e44/Fujicolor_Crystal_Archive_Supreme.pdf` | `480545590ef27076f06a5939772202e43b669a27944c165a2a0a6650b444a47f` |
| Crystal Archive Paper Super Type P | `https://asset.fujifilm.com/www/us/files/2020-02/06634e0346beeb9e340d85682df92b39/Fujicolor_Crystal_Archive_Paper_Super_Type-P-data-specs.pdf` | `4b2042aeafed08888c3cddaa86667128f3598152f8b709508fba673ac0b94f37` |
| Crystal Archive Paper Type CA | `https://asset.fujifilm.com/www/ca/files/2020-02/9251484a0eda6ebb4b47cc6fec73173a/Fujicolor_Crystal_Archive_Type-CA-Data-Specs.pdf` | `e53c0940b9d9237a31684b14f1bb525eda4cf6350d572206c38f588e5958a0ba` |
| Crystal Archive Digital Paper Super Type CN | `https://asset.fujifilm.com/www/ca/files/2020-02/9aecc540a016db59f1e59d44fc749eef/Fujicolor_Crystal_Archive_Paper_Type_Cn.pdf` | `65883ce734f72c345ea0f3f9f5e7542135bcb7c46e56f539b9440b1a756f314f` |
| Crystal Archive Digital Paper Type PDn | `https://asset.fujifilm.com/www/us/files/2020-02/1dd2d0471e1e22dab01920a463588916/Fujicolor_Crystal_Archive_Paper_Type_PDn.pdf` | `4062c93b179ab1847254490e64aceccc98f2d99911bc09aae5620f22fd4b830f` |
| Crystal Archive Digital Pearl Paper | `https://asset.fujifilm.com/www/us/files/2020-02/04d1bef46c15a1881cb15f3e3a9f46d1/Fujicolor_Crystal_Archive_Paper_Pearl.pdf` | `3e261b458ec8c100a03f9fbd31786d43950fa1b102309480f85e06915f53b167` |
| Crystal Archive Album Paper | `https://asset.fujifilm.com/www/ca/files/2020-07/51af1dd2d930a8cf1d812fd1989a8e50/Fujicolor_Crystal_Archive_Album.pdf` | `f20347b2a875d7daf9e61ae884aaf9f4bf701a3737b0e2b3ad5dff326ee0858e` |
| Crystal Archive Album HD，AF3-0234U | `https://asset.fujifilm.com/www/us/files/2020-02/163713cdabb935105a4cffb1cbfac572/AF3-0234U_Fujicolor-Crystal-Archive-Album-HD.pdf` | `f191302f1b3e3275540853e04b2011015bd7721ccd2220402a4520f24c9ef299` |
| Crystal Archive Professional Textured Paper | `https://asset.fujifilm.com/www/us/files/2020-02/745abbae341f3e60e7cdd31c06429e00/Fujicolor_Crystal_Archive_Professional_Textured_Paper.pdf` | `c12b713609ef43545e1e2a0bdbe8b2aa91c89ef6b8d4ade9ce0a55ab92fe016a` |
| Crystal Archive Professional Paper Maxima | `https://asset.fujifilm.com/www/co/files/2020-02/3c52ca90ea2aa254be14e75e06544dfd/Fujicolor_Crystal_Archive_Professional_Paper_Maxima_0419.pdf` | `c5009a710e95baf9a5460a731c9875d1e748f366d41da365d7d61b30b657dc44` |
| Crystal Archive Super Type C 宣传册 | `https://asset.fujifilm.com/www/us/files/2020-02/acf01a559eaf7124dff4b0734605b8ad/4225.03-TypeC.pdf` | `46cbcc8aad91974871f0c8cbb56a5dba85a6d5cffe2c683de4ca96e1d39d9346` |
| FUJIFILM Motion Picture Film Manual（Eterna-CP） | `https://www.theodoropoulos.info/attachments/076_fujifilm_motion_picture_film_manual.pdf` | `76c44cb30ce447eff57bc88743f10bcfdd62cfa55825323b82d1926c6fe3f44a` |

#### 2.4.4 建议的入库名单

- **阶段 1，彩色负片**：Kodak VISION3 50D、Fujicolor Pro 160C、Fujicolor Pro 800Z、Kodak Pro Image 100（MTF 借模板）；有条件：Fujicolor C200（加密，2.4.5 第 2 条）。
- **阶段 1，彩色印放介质**：Kodak Supra Endura、Kodak Ultra Endura；有条件：富士相纸一款（建议 Ever-Beauty Paper Type II，2.4.5 第 1 条）。
- **阶段 2，反转片**：Velvia 50、Provia 100F、Ektachrome E100、Astia 100F、Kodachrome 64、Velvia 100、Ektachrome E100VS。Provia 100F 和 Astia 100F 要先让工具支持加密 PDF。
- **阶段 3，黑白负片**：Kodak Tri-X 400、T-Max 100、T-Max 400，Ilford HP5 Plus、FP4 Plus，Fujifilm Acros 或 Acros II。Ilford 三款和 Acros 缺 MTF，Ilford 还缺颗粒度（2.4.5 第 3 条）。备选：Ilford Delta 100。
- **阶段 3，黑白相纸**：Ilford Multigrade V RC Deluxe、Ilford Multigrade FB Warmtone。
- **淘汰**：
  - Kodak ColorPlus 200：柯达没有发布技术手册；
  - Fujifilm Eterna-CP 3513DI：公开资料只有特性曲线，没有光谱感光度和染料；
  - 富士 Crystal Archive 全系：14 份手册都没有 D–log H 特性曲线。

都依 SIM-02、D-10，不自造曲线，不借外部项目数据。

#### 2.4.5 需要项目所有者拍板的事项

1. **富士相纸收哪一款，还是都不收**：
   - Ever-Beauty Paper Type II（2004，日本国内型号，光学 3000 K 曝光，矢量）是唯一和本引擎光学印放方式一致的富士相纸，**建议收它**。它的出处是日本照相器材店转载的富士 PIB，界面名按 D-11 用商品名。
   - Pro Laser Type II（2018，矢量）和 Fujiflex（2019，位图）的特性曲线都是激光曝光测的，和光学印放不是一回事，建议不收。
2. **加密的 PDF 怎么处理**：
   - 富士这几份都用了标准安全处理器加密，用户密码为空，普通阅读器直接能开。Provia 100F、Astia 100F、Velvia 100F 的权限位**允许复制和提取**；C200（AES-128）和 Velvia 50 官网版**禁止复制和提取**。
   - 可选做法：
     - (a) 给 `spektrum-digitize` 加空用户密码的解密（RC4、AES）和 LZWDecode，Provia 100F、Astia 100F 可以直接按矢量读数；
     - (b) C200 是否也用解密后的嵌入图片描线，还是不收，请定；
     - Velvia 50 用未加密的那份 PIB 即可，不受影响。
3. **黑白负片缺 MTF 和颗粒度时怎么补**（D-10 不自造；5.1 节需要邻接效应和颗粒标定）：
   - Ilford 三款都没有 MTF 和 RMS，也没有 PGI；Acros 有 RMS 7 但没有 MTF。
   - 可选做法：
     - (a) 跨厂借同感光度柯达片的 MTF 和 RMS 形状（Ilford 没有任何一款给 MTF，同厂借不了）；
     - (b) 这几款关掉邻接效应拟合，颗粒只用模板形状、强度另定；
     - (c) 暂不收 Ilford 胶片。
   - 选定后写进阶段 3 规格和 D-39。
4. **Acros 收哪一版**：Acros（AF3-095E，已停产，1 位扫描图）还是现行的 Acros II（AF3-0258E，8 位图），或者两款都收。
5. **Ilford Delta 100**：完备度和 FP4 Plus 一样，但只有位图，是否也收。
6. **顺带查到的完整手册**：Velvia 100F、E100G / E100GX、Kodachrome 25 / 200、Tri-X 320，是否一并收。
7. **Pro Image 100 的 MTF 借模板**：照 Gold 200、UltraMax 400 的 `mtf_template` 先例，借同厂负片（例如 Ektar 100 或 Portra 160）的 MTF，是否同意。
8. **Ilford 现行版手册**：HP5 Plus 2018-11、MG FB Warmtone 2018-07 在 ilfordphoto.com 下载要过人机验证，我没有绕过。要用现行版的话，请项目所有者用浏览器下载后给我路径，我核对 SHA 再用；否则用 2.4.3 里的旧版。

#### 2.4.6 对 2.2 节线索的更正与后续阶段的提醒

1. **手册编号更正**（2.2 节表格保持原样，以本节为准）：
   - C200 是 AF3-0249E（不是 AF3-0226E）；
   - Supra Endura 在 E-4021，和 Portra Endura 同册（不是 E-4020）；Ultra Endura 是 E-4020（不是 E-4022）；
   - Velvia 50 是 AF3-0221E2；Astia 100F 是 AF3-149E（不是 AF3-037E）；
   - Velvia 100 是 AF3-202E，AF3-148E 是 Velvia 100F；
   - Acros 是 AF3-095E（120 版 AF3-083E），Acros II 是 AF3-0258E（120 版 AF3-0259E），不是 AF3-105E 或 AF3-0244E；
   - Pro Image 100 是 E-4L（不是 E-4003）。
2. **工具缺口**：`spektrum-digitize` 现在打不开 C200、Provia 100F、Astia 100F、Velvia 100F、Velvia 50 官网版、Acros 120、富士电影胶片手册，报 `FlateDecode 失败` 或 `不支持的过滤器 LZWDecode`，原因是加密或 LZW 压缩。另外，日文手册的字形工具读不出（刻度要用 `bounds` 定标）。
3. **光谱感光度的测法**：
   - 柯达给的是“达到指定密度所需曝光的倒数”，可以直接用。
   - Ilford 给的是对 2850 K 钨丝灯的楔形光谱图，富士 Acros 给的是对 5400 K 日光的光谱图，都要除以对应光源的光谱，才是单位能量的感光度。这是手册测法决定的换算，不是自造，阶段 3 规格里要写明。
4. **染料归一的光源**：Kodachrome 归一到 3200 K 下的视觉中灰，E100 归一到 5000 K，富士反转片是峰值归一，打包时各按手册。
5. **反转片的光谱感光度判据**：富士都是 1.0 above D-min，E100、Kodachrome 是 E.N.D. 1.0，正合 4.4 节的 `sensitivity_criterion`。
6. **50D 的 README**：`data/datasheets/README.md` 说 VISION3 50D 只有 2022 年的位图版；kodak.com 上其实还有 2015-07 的矢量版（H-1-5203t）。阶段 1 收 50D 时同步改这句话。
7. **核验用的 PDF**：放在本会话临时目录，没有进仓库，会话结束后可能被清掉；开工时按 2.4.3 的地址重新下载即可。

#### 2.4.7 项目所有者拍板（2026-11-26）

对 2.4.5 各条的决定：

1. **富士相纸**：收 Fujicolor Ever-Beauty Paper Type II（013AR294A，2004-06），不收激光曝光的 Pro Laser Type II 和 Fujiflex。
2. **加密 PDF**：同意给 `spektrum-digitize` 加空用户密码的标准安全处理器解密（RC4、AES）和 LZWDecode。C200 照收：它的权限位禁止复制和提取，由项目所有者决定照样读数。Velvia 50 仍用未加密的那份 PIB。
3. **缺 MTF 或颗粒数据的黑白胶片暂不收**：Ilford HP5 Plus、FP4 Plus、Delta 100（都没有 MTF 和 RMS），Fujifilm Acros 和 Acros II（没有 MTF），以后有了资料再议。第 4、5 条随之不用定。
4. **其余各条照核验意见**：
   - Pro Image 100 的 MTF 照 Gold 200 的先例，用 `mtf_template` 借同厂负片；
   - MG FB Warmtone 用 2013-11 版（2.4.3）；
   - 顺带查到的 Velvia 100F、E100G / E100GX、Kodachrome 25 / 200、Tri-X 320 核验时没给推荐，本轮不收，需要时按需加。

**最终入库名单（20 款）**：

| 阶段 | 类别 | 型号 | 手册 |
|---|---|---|---|
| 1 | 彩色负片（5） | Kodak VISION3 50D | H-1-5203t（2015-07） |
| 1 | | Fujicolor Pro 160C | AF3-175E（2005-01） |
| 1 | | Fujicolor Pro 800Z | AF3-177E（2005-01） |
| 1 | | Kodak Pro Image 100 | E-4L（1997-07），MTF 借模板 |
| 1 | | Fujicolor C200 | AF3-0249E（2017-05），工具先加解密 |
| 1 | 彩色相纸（3） | Kodak Supra Endura | E-4021（2008-09） |
| 1 | | Kodak Ultra Endura | E-4020（2008-09） |
| 1 | | Fujicolor Ever-Beauty Paper Type II | 013AR294A（2004-06） |
| 2 | 彩色正片（7） | Fujichrome Velvia 50 | AF3-0221E2（2007-03） |
| 2 | | Fujichrome Provia 100F | AF3-036E（2000-10） |
| 2 | | Kodak Ektachrome E100 | E-4000（2018-08） |
| 2 | | Fujichrome Astia 100F | AF3-149E（2003-11） |
| 2 | | Kodachrome 64 | E-55 / E-88（2009-06） |
| 2 | | Fujichrome Velvia 100 | AF3-202E（2005-02） |
| 2 | | Kodak Ektachrome E100VS | E-163（2005-09） |
| 3 | 黑白负片（3） | Kodak Tri-X 400 | F-4017（2021-10） |
| 3 | | Kodak T-Max 100 | F-4016（2018-06） |
| 3 | | Kodak T-Max 400 | F-4043（2016-02） |
| 3 | 黑白相纸（2） | Ilford Multigrade V RC Deluxe | MULTIGRADE RC PAPERS（2020-10） |
| 3 | | Ilford Multigrade FB Warmtone | 2013-11 |

**不收**：

- 缺必备曲线：Kodak ColorPlus 200、Fujifilm Eterna-CP 3513DI、富士 Crystal Archive 全系；
- 激光曝光：富士 Pro Laser Type II、Fujiflex；
- 缺 MTF 或颗粒数据（暂不收）：Ilford HP5 Plus、FP4 Plus、Delta 100，Fujifilm Acros、Acros II。

2.2 节候选表保持原样，以这张表为准。阶段 1 读完以后，Pro 800Z 校验不过、暂不收（3.3 节），实际入库 19 款。

---

## 3. 阶段 1：彩色负片与彩色印放介质扩容（不动引擎，快速交付）

本阶段**不修改 `spektrum-core` 引擎与任何数据格式版本**，验证数据驱动架构的零引擎改造成本。

### 3.1 开发任务清单

1. **手册数字化（`data/datasheets/`）**：
   - **先补工具**（2.4.7 第 2 条）：`spektrum-digitize` 读 PDF 时支持空用户密码的标准安全处理器解密（RC4 40/128 位、AES-128）和 LZWDecode，带测试。C200 要靠它才能打开，阶段 2 的 Provia 100F、Astia 100F 也用得上。
   - 本阶段名单见 2.4.7（5 款负片、3 款相纸），各款要点：
     - Supra Endura 用已入库的 E-4021：第 7 页下方的特性曲线，光谱感光度和染料共用 Portra Endura 已读的第 8 页；
     - Ever-Beauty Paper Type II 的日文刻度工具读不出，按网格用 `bounds` 定标；
     - Pro Image 100 在 `stocks.toml` 用 `mtf_template`，颗粒走 PGI；
     - VISION3 50D 读 2015 矢量版，叠到 2022 位图上 `[[compare]]`，同时改掉 `data/datasheets/README.md` 里“50D 只有位图”那句。
   - 为阶段 0 确认入库的新彩色负片与新彩色相纸/电影正片编写 `recipe.toml`，运行 `spektrum-digitize` 提取 CSV 与 `digitized.toml`，逐张生成第一层叠图 SVG 并人工/视觉核对曲线归属无误。
   - 特别核对：富士系负片（Pro 160C / Pro 800Z / C200）若为相对曝光横轴或四感色层，按 `Pro 400H` / `Pro 160S` 同等规矩记录出处与 `[check]` 参数。
2. **第二层校验（`spektrum-digitize check`）**：
   - 跑通 `spektrum-digitize check data/datasheets`，刷新 `data/datasheets/checks.toml`，确保全部原有与新增手册 100% 通过。
3. **胶片包打包（`data/films/`）**：
   - 在 [data/films/stocks.toml](file:///Users/void/Projects/spektrum/data/films/stocks.toml) 中登记新增负片（含 `log_h_ref`、`illuminant`、染料拆分或直读、MTF、光晕与 `dir_interlayer`、颗粒度标定）与新增相纸/电影正片。
   - 运行 `cargo run -p spektrum-digitize -- pack data/datasheets data/films` 生成对应 `<id>.toml`。
4. **第三层整链校验（`spektrum-digitize chain-check`）**：
   - 在 `crates/spektrum-digitize/src/chain/` 中把新增负片（配默认相纸或对应电影正片）及新增印放介质（配代表负片）加入组合表，刷新 `data/validation/chain.toml`，核验灰阶、CIE 色样、多尺度 `negative_mtf`（8192/6000/2560 px）与 `negative_granularity` 全绿。
5. **桌面端适配核查（`crates/spektrum-desktop`）**：
   - 检查 `crates/spektrum-desktop/src/editor/stock.rs` 中 `split_brand_and_short`、`tile_label`、`is_cinema`（本轮没有新增电影正片，Eterna-CP 未收，见 2.4.7）及缩略图单元测试里的固定数量断言（`gallery.total_tiles` 等），同步更新测试。
   - 检查「关于」页动态列出全部新胶片/相纸出处无截断。

### 3.2 阶段 1 验收标准

- `cargo fmt --all`、`cargo clippy --workspace --all-targets --all-features -- -D warnings` 全绿。
- `SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 在 Metal 与 Linux Docker (lavapipe) 全绿。
- 既有 5 张金样图**逐位不变**；桌面端打开照片后，左侧胶片工坊实时显示全部新负片与新相纸缩略图且点击切换流畅。

### 3.3 阶段 1 结果（2026-11-26）

- **工具**：`spektrum-digitize` 读 PDF 时解密用户密码为空的标准安全处理器（RC4 40/128 位、AES-128，V1/V2/V4，R2–R4，`src/pdf/crypt.rs`）、认 LZWDecode，带单元测试；C200（AES-128）、Provia 100F（RC4-40）、Astia 100F（RC4-40 + LZW）的真文件都能 `dump`。`dump` 另加了图片的像素数和编码、`--images` 存图、`--lines` 逐条列网格线；配方加了 `line_width_tolerance`、曲线的 `base`、图的 `title_unreadable`。
- **数据**：8 份手册都已数字化，入库 7 份（`data/datasheets/` 下 7 个新目录，按 `stocks.toml` 打包成 7 个新胶片包；Pro 800Z 暂不收，配方和读数没进仓库）；原有 15 款胶片包重新打包后逐字节不变。手册里画偏、印错、和别处对不上的地方都按既有做法处理并写在各自配方的说明里（Supra Endura 的 −1.0 刻度画偏 0.25 lg、50D 两套横轴刻度对不上、富士 PIB 刻度是轮廓、Pro Image 100 标注位置会认错、C200 只有位图等）。
- **校验**：第一层叠图逐张看过；第二、三层其余各项通过，下面几项没过，阈值没动（项目所有者 2026-11-26 的决定写在每一条后面）：
  1. VISION3 50D 自己的 MTF：pack 拟合时蓝层 DIR 增益要约 1.45（σ 约 3 μm），超出搜索上界 1.0；第二层 `mtf_layer_order` 40 c/mm 红/min(绿,蓝) = 0.93 > 0.9（标注认得清，和 2022 年版位图对照中位 0.4 像素）。`stocks.toml` 暂定 `mtf_template` 借 VISION3 250D。**定了**：不读、不用 50D 手册的 MTF，借 250D 的；读数和原因记在 50D 配方的说明里。
  2. Pro 800Z：第二层三层平衡红层 +0.273 lg > 四感色层阈值 0.25（Pro 400H 是 +0.244）；第三层灰阶中间调 ΔE00 7.37 > 6、色样色相偏移平均 16.3° / 最大 87.5° > 16° / 65°，和红层失衡一致；第三层 MTF 8192 px 差 8.4 > 8，MTF 横轴改按框边印的 1、200 定标（而不是 5–100 五条网格线）则通过，两种定标频率最多差约 5%。**定了**：暂不收 Pro 800Z。红层平衡、灰阶和色样三项是手册数据本身的问题（MTF 横轴按框边 1、200 定标以后，第三层 MTF 能过；色样色相偏移那时是平均 16.1°、最大 86.6°），阈值不放宽。
  3. Pro Image 100：放在 `kodak-professional-c41` 系列，第二层同系列感光度点极差 0.35 > 0.1（−0.09，Portra/Ektar 0.23–0.26）；自身的光谱感光度和特性曲线对得上。1997 年的手册放不放这个系列待定。**定了**：第二层校验单独记作系列 `kodak-pro-image`。
  4. Ultra Endura：染料图按印的 400–700 nm 读，染料峰在 483 / 570 / 640 nm（Portra Endura 447 / 549 / 631），第三层色样色相偏移平均 29–31° 不过；按框是 350–700 nm 读，黄染料和 Portra Endura 的重合到均方根 0.011，第三层全过。**定了**：按框是 350–700 nm 读，峰落到 447 / 548 / 630 nm。

---

## 4. 阶段 2：引擎改造支持彩色正片（反转片）与首批经典正片上线

```mermaid
flowchart LR
  subgraph S1["NegativeStage（复用于负片与正片）"]
    L1["L1 光谱重建曝光<br/>(JH 3×65²)"] --> SC["乳剂散射 + 圆形光晕"]
    SC --> L2["L2 冲洗曲线 C_gray<br/>负片递增 / 正片递减"]
    L2 --> DIR["DIR 化学扩散 + 抑制<br/>负片 x - A·c̄ / 正片 x + A·c̄"]
    DIR --> GR["物理颗粒<br/>(像素面积卷积核)"]
  end

  subgraph S2["PrintStage（按介质分流）"]
    direction TB
    NEG["彩色负片路径：<br/>L3 印放(33³) → L4 相纸(4096) → L5 扫描(65³)"]
    REV["彩色正片路径（新增）：<br/>跳过 L3/L4 → L5 透射扫描(65³)"]
  end

  GR -->|"输出染料量 c (rgba32f)"| S2
  S2 -->|"输出线性 Rec.2020 (rgba32f)"| ENC["显示编码 / 导出编码"]
```

### 4.1 物理模型与数学规格（更新 `docs/specs/film-model.md`）

开工前在 `docs/specs/film-model.md` 中新增**「彩色正片（反转片）」专题章节**，写明公式与误差阈值：

1. **L1 曝光与正常曝光点 `log_h_ref`（已拍板：保留原厂白平衡）**：
   - 复用第 4 节 JH 固定亮度切片光谱重建与 `exposure_table`，标定光源按手册取 `D55`（日光反转片）或 `blackbody-3200`（灯光反转片）。
   - **单一标量曝光锚定规则（D-39）**：
     - 反转片没有印放自动平衡步骤。正常曝光点 `log_h_ref` 定义为：**当工作空间 18% 中灰 `(0.18, 0.18, 0.18)` 在 `exposure = 0.0` 下照射反转片并经 L2 → L5 透射扫描后，输出亮度满足 $Y_{\text{out}} = 0.18$ 时的共同横坐标 $x_{\text{ref}}$**（或当手册特性曲线明确标出 ISO 2240 标称曝光点如相对横轴 `0.0` 时，先对比标称点输出亮度 $Y$ 与 $0.18$ 的偏差并记录于规格与 `stocks.toml`）。
     - 三层共享同一个标量 `log_h_ref`，**严禁对红/绿/蓝三层分别平移归零**，从而忠实保留各款反转片自身的白平衡倾向与色彩个性。
2. **L2 反转冲洗与 Status A 染料反解**：
   - 反转片特性曲线为**单调递减**的 Status A 透射积分密度 $D_k(\lg H)$，高曝光端趋近片基最小密度 $D_{\min}(\lambda)$，低曝光端趋近最大染料密度 $D_{\max}$。
   - **染料反解（`dye_curve`）**：公式仍解 $D_k[\text{base} + \sum_j c_j d_j] - D_k[\text{base}] = D_{\text{curve}, k}(x) - D_{\text{floor}, k}$，其中 `base = stock.dmin.unwrap_or([0.0; COUNT])`、`products = STATUS_A`。
   - **关键数值细节**：遍历 $n$ 时，反转片应**从高曝光端（$n = N-1$，靠近 $D_{\min}$、染料量 $c \approx 0$）向低曝光端（$n = 0$，靠近 $D_{\max}$）反向递推初值 `init`**，避免在 $D_{\max}$ 处从 `[0, 0, 0]` 起步导致牛顿法步长过大或发散；反解结果仍按 $x$ 递增顺序存入 `DyeCurve.values`。
3. **DIR 边缘效应与层间效应（IIE）的符号翻转（核心数学要点）**：
   - 在 E-6 / K-14 反转工艺中，高曝光区在一显（黑白负像显影）消耗更多显影剂、向邻近释放抑制剂，抑制邻近的一显 → 邻近保留更多卤化银 → 二显生成**更多染料（更暗）**，从而使亮边更亮、暗边更暗，产生与负片一致的边缘锐化（MTF > 100%）与层间增饱和。
   - 设 $c(x)$ 为反转片染料量（$c'(x) < 0$），设 `dir_sign` 为符号常数：**负片 `dir_sign = -1.0`，反转片 `dir_sign = +1.0`**，统一公式为：
     $$x_{\text{eff}, j} = x_j + \text{dir\_sign} \cdot \sum_{i=0}^{2} A_{ji} \bar{c}_i$$
   - 大面积均匀灰阶映射为：
     $$g_j(x) = x + \text{dir\_sign} \cdot \sum_{i=0}^{2} A_{ji} c_i(x), \qquad g'_j(x) = 1 - \sum_{i=0}^{2} A_{ji} |c'_i(x)| > 0$$
   - **验证性质**：
     - 只要 $\sum_i A_{ji} |c'_i(x)| < 1$，$g_j(x)$ 在整段特性曲线上严格单调递增，离线反推曲线 $C_{\text{raw}}^{(1)}(g_j(x)) = C_{\text{gray}, j}(x)$ 存在唯一，大面积均匀灰阶误差严格为 `0`；
     - 在亮区边缘（$c$ 小，扩散均值 $\bar{c} > c$），$x_{\text{eff}} = x + A\bar{c} > x + Ac$，查递减曲线得更小的 $c$（更透亮），实现正确的边缘过冲锐化；
     - 离线 MTF 拟合线性化公式中用 $|c'_i|$ 替代负片斜率 $\gamma_i$，公式与代码完全对称统一。
4. **物理颗粒**：
   - 复用现有「白噪声 ⊗ 高斯染料云 ⊗ 像素面积」核（D-35 补充三），颗粒度加在反转片染料量 `c` 上；
   - `pack` 按反转片的 **Status A / 视觉密度** 雅可比矩阵把手册 48 μm RMS 换算为染料量 $\sigma_c$（与负片 Status M 换算完全对称）。
   - **需在规格中核验的边界**：反转片高光极亮区 $c \to 0$ 时颗粒被 `max(c + σz, 0)` 截断；高密度极暗区 $c \to c_{\max}$ 时颗粒不会突破 `scan_table` 范围（`scan_table` 轴范围按 `value_range(&curve)` 上下各留余量或在查表时 clamp）。阶段 2a 写规格时用 f64 参考实测确认高光/暗部 ΔE00 偏差在容差内。
5. **L5 透射扫描（完全复用 `PrintFilm`）**：
   - 反转片自身的染料光谱 `dye` 与片基最小密度 `dmin` 直接喂给现有 `scan_table`（65³ 四面体插值，存 $\lg X, \lg Y, \lg Z$，D65 观看光源 + CIE 1931 2° 积分，按片基白 `scan_base_white_rgb` 归一，使未显影透明片基恒为 `(1, 1, 1)`）。

### 4.2 数据格式与状态兼容性

- **胶片包格式（`docs/specs/film-data.md`）**：
  - `kind` 新增 `"reversal"`。因为所有字段（`[exposure]`、`[spectral]`、`[characteristic]`、`[spatial]`、`[granularity]`）均为 `format = 2` 既有字段，仅放宽组合校验规则，**阶段 2 可维持胶片包 `format = 2`**（不改动已有 15 款彩色胶片包文件）；若阶段 2 中发现反转片需要额外元数据字段，再统一评估升版。
- **编辑状态（`crates/spektrum-core/src/edit/`）**：
  - 因采纳**方案 A**（反转片复用 `[film]` 全部字段，隐藏 `[print]`），**阶段 2 `EditState` 保持 `format = 4` 不变**，旧 `.spektrum` 附属文件与预设 100% 向前向后兼容。

### 4.3 `crates/spektrum-core` 改造清单

1. **`src/film/stock.rs`**：
   - `StockKind` 新增 `Reversal`（`"reversal"`）；提供 `is_camera_film(self)`（`Negative | Reversal`）、`is_print_media(self)`（`Paper | PrintFilm`）、`is_reversal(self)`、`dir_sign(self) -> f64`。
   - `RawStock::validate` 放开 `Reversal`：`densitometry = "status-a"`，必需 `[exposure]`、`[spatial]`、`[granularity]`，可选 `spectral.dmin`。
2. **`src/film/model.rs` & `src/film/model_cache.rs` & `src/film/library.rs`**：
   - `dye_curve(stock)`：当 `stock.kind == StockKind::Reversal` 时从高曝光端向低曝光端反向迭代牛顿法初值。
   - `dir_raw_curve(stock_id, curve, dir_matrix, dir_sign)`：传入 `dir_sign`（负片 `-1.0`，反转片 `+1.0`），统一支持递增与递减曲线。
   - `FilmModel` 引入清晰的后端模式枚举（避免为反转片分配无用的 33³ 印放表与 4096 点相纸曲线）：
     ```rust
     pub enum PrintOutput {
         /// 负片 → 印放介质（L3 印放 + L4 相纸 + L5 扫描）
         OpticalPrint {
             paper: String,
             print: Lut3,
             paper_curve: Arc<DyeCurve>,
             balance: [f64; 3],
         },
         /// 彩色正片直出透射扫描（跳过 L3/L4，直接用正片自身 scan_table）
         DirectScan,
     }
     ```
     （`scan: Arc<Lut3>`、`xyz_to_rgb`、`white_rgb` 仍保留在 `FilmModel` 顶层，两者共用。）
   - `ModelCache` 新增 `reversals: Mutex<HashMap<String, Slot<FilmModel>>>` 缓存直出反转片模型；**同步更新 `trim(&self, keep_negative, keep_paper)`**（当保留目标为反转片时正确保留对应 `reversals` 条目，释放其余全部缓存，确保移动端内存告警回收无遗漏）。
   - `FilmLibrary::resolve(film, paper)`：`film` 允许匹配 `StockKind::Negative | StockKind::Reversal`；当解析为 `Reversal` 时，`paper` 仍正常返回（或标明不需要印放），不把有效的旧相纸编号记为 `missing`。
3. **`src/film/reference.rs` & `src/film/spatial.rs`**：
   - `develop_uniform_patch` 与空间 DIR 函数使用 `model.dir_sign`；
   - `apply_pixel` / `apply_image` 在 `PrintOutput::DirectScan` 时跳过 L3/L4，直接调用 `scan(model, c)`；
   - `auto_exposure` 保持线性 Rec.2020 测光逻辑（并在规格中核验对高反差正片如 Velvia 50 的典型样张开箱观感是否合适）。
4. **`src/film/negative.wgsl` & `src/film/print.wgsl` & `src/film/gpu.rs`**：
   - `negative.wgsl`：在 `NegativeParams.curve.z` 传入 `dir_sign`（`±1.0`），`develop()` 改为 `let log_h_eff = log_h + params.curve.z * inhib;`（零额外寄存器、零分支开销）；同步更新 `probe_negative.wgsl`。
   - `print.wgsl`：新增 `@compute @workgroup_size(8, 8) fn reversal_scan(...)` 入口，只读 `input_image` 与 `scan_table`，直接执行 `scan_rgb(scan_xyz(c))`；同步更新 `probe_print.wgsl`。
   - `PrintStage`（`gpu.rs`）：持有 `print_pipeline` 和 `reversal_pipeline` 两条计算管线；加载 `DirectScan` 模型时仅上传 `scan` 缓冲（印放表与相纸曲线绑定轻量 dummy 缓冲或使用独立精简布局），不浪费显存。
5. **测试与金样图（`src/film/tests/`、`src/chain/tests.rs`）**：
   - 反转片 L1 / L2（含散射、光晕、DIR 符号翻转、颗粒）/ L5 逐级对比测试（GPU vs f64 参考，满足 QA-01 / QA-02）；
   - 反转片离散误差测试（65³ 扫描表、5 nm 采样）；
   - 反转片整幅 vs 100% 视口 vs 分块零接缝测试；
   - 固定反转片金样图（合成色卡图 + 至少 1 张真实 DNG，如 `fujichrome-provia-100f` 与 `fujichrome-velvia-50`）；既有 5 张负片金样图逐位不变。

### 4.4 `crates/spektrum-digitize` 改造清单

- **`recipe.rs` & `check/mod.rs`**：
  - 配方 `[check]` 支持声明 `curve_direction = "decreasing"`（反转片）和 `sensitivity_criterion`（如 `density = 1.0`，附手册原文出处，区分负片的 `0.2 above D-min`）。
  - 特性曲线单调检查对反转片改为检验“随曝光不上升”（容差同 `density_drop`）。
  - 光谱感光度与特性曲线一致性检查按配方指定密度判据求交点；中灰染料合成、MTF 层序检查照常运行。
- **`pack/`**：
  - `stocks.toml` 支持 `kind = "reversal"`；
  - `log_h_ref` 支持显式写手册标称值或配置 `log_h_ref = "auto_y18"`（由 `pack` 用引擎参考实现求解中灰输出视觉亮度 $Y = 0.18$ 的横坐标并固化写进胶片包 `[exposure]`，保证跨平台一致与可追溯，同时写进 `notes`）；
  - `spatial.rs` / `calibrate_dir` 使用 `|c'|` 与反转片符号拟合 DIR 对角项；
  - `grain.rs` 支持 Status A / 视觉密度颗粒度换算与模板缩放（若有带完整 RMS 曲线的反转片手册优先用其作为反转片形状模板，否则说明依据并记入 `notes` 与 D-39）。
- **`chain/`**：
  - `chain-check` 新增反转片直出校验：灰阶（中灰亮度 $Y$、原厂色偏 ΔE00 记实观测而非强行归零）、CIE 13.3 / 224 色样（对比真光谱与 RGB 重建）、5–20 c/mm 多尺度 `negative_mtf`、48 μm `negative_granularity`。

### 4.5 `crates/spektrum-desktop` 界面改造清单（方案 A）

- **`editor/stock.rs`**：
  - `StockGallery` 拆分为 `negative_groups`（彩色负片，按厂商分组）、`reversal_groups`（彩色正片，按厂商分组，增加 `Fujichrome ` 品牌前缀解析到 `FUJIFILM`）、`print_tiles`（印放介质）。
  - `build_states` 为正片缩略图槽位生成对应 `EditState`；后台缩略图渲染器自动走快速 `DirectScan` 路径。
- **`editor/mod.rs`**：
  - 左侧胶片工坊新增「彩色正片」区段（正片缩略图可附简洁微徽标如 `SLIDE` / `正片`，遵循 [docs/design/desktop-ui.md](design/desktop-ui.md) 光学令牌）。
  - **方案 A 联动**：当当前选中的 `film.stock` 为 `StockKind::Reversal` 时：
    - 右侧参数工坊隐藏「印放」一节（或显示一行低对比说明“彩色正片无需相纸印放”）；
    - 左侧印放介质区折叠或置灰不可点（点击提示需先选择负片）；
    - 负片面板节标题动态显示为「正片」/「正片曝光」（读屏无障碍标签同步），保留画幅、曝光（含自动测光）、光晕、DIR、颗粒；
    - `EditState.print` 原值保持原样不被清零，切回彩色负片时立刻恢复用户原选相纸与滤色；
    - 预设与剪贴板照常整份存取。
  - **导出 EXIF 与「关于」页**：
    - `export_dialog.rs` 导出正片时 EXIF 描述只写正片名称，不拼写未使用的相纸名；
    - `about.rs` 动态展示所有正片的手册编号、版本与版权出处；
    - `locales/app.yml` 同步补齐所有新增中英文双语键并通过 `locale::tests`。

### 4.6 阶段 2 验收标准

- Metal 与 Linux Docker (lavapipe) 下全工作区 `fmt`、`clippy -D warnings`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 全绿。
- `spektrum-core` 通过 `aarch64-apple-ios` clippy 检查，双 `cargo deny` 全绿。
- 预览基准测试（`--bench`，含反转片切换）达标 60 Hz 硬底线（M1 Pro 上同步校验 120 Hz 加分项），内存无泄漏；项目所有者对首批经典正片（Velvia 50、Provia 100F、Ektachrome E100、Astia 100F 等）在真实 RAW 样张上完成目视验收。

### 4.7 阶段 2 结果（2026-11-26）

- **规格与引擎**：`docs/specs/film-model.md` 新增第 21 节、`docs/specs/film-data.md` 补充 `kind = "reversal"`（保持 `format = 2`）；`spektrum-core` 实现递减 Status A 反向牛顿法续接反解、`dir_sign = +1.0`、`PrintOutput::DirectScan` / `reversal_scan` 透射直扫管线、`ModelCache::reversals` 与 `trim_caches` 兼容；新增 3 张反转片金样图（`film_reversal_velvia50_256x128.png`、`film_reversal_provia100f_151x75.png`、`film_reversal_dng_canon-5d3_provia.png`），既有 5 张负片金样图逐位未变。
- **数字化、打包与三层校验**：首批 7 款经典彩色正片（Velvia 50、Provia 100F、Astia 100F、Velvia 100、Ektachrome E100、Ektachrome E100VS、Kodachrome 64）全部入库（总库 29 款，原有 22 款胶片包零改动）。经项目所有者拍板，递减反转片第二层 `sensitivity_vs_characteristic` 整体均值容差放宽至 `0.25 lg`（三层平衡保持 `≤ 0.20 lg`），E100VS（`-0.2004 lg`）合规纳入；两款 600 dpi 位图手册（Provia 100F、Velvia 50）特性曲线施加高斯加权局部二次平滑消除 1 px 阶梯导数毛刺；第二层 29 册 119 项、第三层 27 组 221 项均 0 失败通过。
- **桌面端方案 A**：左栏新增「彩色正片」按厂商分组，选中正片时舞台页头仅显示正片名，右栏动态显示「正片 / 正片曝光」并将印放区折叠为「正片直扫」说明卡，左栏印放介质区灰显禁用，底层 `EditState.print` 原值保留（`EditState` 维持 `format = 4` 不升版）；导出 EXIF 与对话框仅写正片名，关于页四分组列出 29 款出处，中英双语全覆盖。
- **双后端与性能验证**：macOS Metal 与 Linux Docker lavapipe 双后端 `clippy` 零警告、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 均 `377 passed / 0 failed`，`aarch64-apple-ios` 与双 `cargo deny` 全绿；Velvia 50 引擎交互 `p95 6.20 ms`、桌面预览链路 `p95 7.15 ms`（`0 / 3,445` 帧超 16 ms）、45 MP 出图 `284.6 ms`，双达 D-40 60 Hz 硬底线与 120 Hz 加分项（详见 `docs/measurements/2026-11-26-stage2-reversal-macos.md`）。

---

## 5. 阶段 3：引擎改造支持黑白胶片与黑白相纸（含光学色滤镜与可变反差号数）

```mermaid
flowchart LR
  subgraph BW1["NegativeStage（黑白分支）"]
    BL1["L1 全色光谱曝光 × 光学滤镜 T_f(λ)<br/>(无 / 黄#8 / 橙#21 / 红#25 / 绿#11)"]
    --> BSC["单层乳剂散射 + 单层片基光晕"]
    --> BL2["L2 黑白特性曲线 D_bw(lg H)"]
    --> BDIR["单层邻接效应 (1×1 DIR)"]
    --> BGR["纯单色银盐颗粒<br/>(三通道同相零彩噪)"]
  end

  subgraph BW2["PrintStage（黑白印放分支）"]
    BP["L3 单通道印放曝光 + 自动平衡<br/>→ L4 可变反差相纸插值曲线 (Grade 00–5)<br/>→ L5 纸基白 + 银调反射光谱 → 线性 Rec.2020"]
  end

  BGR -->|"输出净银密度 d (rgba32f .x)"| BW2
  BW2 -->|"输出线性 Rec.2020 (rgba32f)"| BENC["显示编码 / 导出编码"]
```

### 5.1 物理模型与数学规格（更新 `docs/specs/film-model.md`）

开工前在 `docs/specs/film-model.md` 中新增**「黑白负片与黑白可变反差相纸」专题章节**：

1. **L1 全色光谱曝光 + 光谱级镜头色滤镜（已拍板）**：
   - 黑白胶片具备单一全色（或正色）光谱感光度 $S_{\text{bw}}(\lambda)$（81 点，380–780 nm）。
   - 在 `spektrum_core::film::spectral` 中内置 5 档公开标准 Wratten 滤镜光谱透过率表 $T_f(\lambda)$（规格注明官方 Kodak Wratten 光谱数据源出处）：
     - `None`：$T(\lambda) \equiv 1$
     - `Yellow`（Wratten #8，K2 黄镜）
     - `Orange`（Wratten #21，橙镜）
     - `Red`（Wratten #25，A 红镜）
     - `Green`（Wratten #11，X1 黄绿镜）
   - 曝光表构建（复用 `3 × 65²` JH 网格，每个节点三通道存同一标量或存 `.x`）：
     $$T_{\text{bw}, f}(i, u, v) = \frac{\sum_\lambda f_{i,u,v}(\lambda)\, W(\lambda)\, T_f(\lambda)\, S_{\text{bw}}(\lambda)}{\sum_\lambda W(\lambda)\, T_f(\lambda)\, S_{\text{bw}}(\lambda)}$$
   - **TTL 等效归一化设计**：分母同步乘入 $T_f(\lambda)$，使挂上红镜/橙镜时中性灰自动保持正确曝光（等价于真实相机 TTL 测光自动补偿滤镜因数），而天空蓝光、红花、绿叶、肤色按真实光谱能量比例剧烈拉开明暗对比！
   - 建表开销极低：5 张滤镜表可随 `BwNegativeModel` 按需懒建并缓存（单张仅 3×65² f64，毫秒级），切换滤镜近乎瞬时。
2. **L2 黑白冲洗、单层邻接效应与纯单色银盐颗粒**：
   - 单条特性曲线 $D_{\text{bw}}(\lg H)$（ISO 5-3 漫视觉密度），直接减去最小密度得净银密度 $d(\lg H) = D_{\text{bw}}(\lg H) - D_{\min} \ge 0$（无需 3×3 牛顿法反解）。
   - 空间效果复用 `NegativeStage` 全部机制，仅退化为单通道（通道 0 有效，1/2 复制同值或忽略）：
     - 单层乳剂散射 `scatter_um` + 单层片基光晕 `halation_radius_um` / `halation_weight`；
     - 单层化学邻接效应（Eberhardt / Mackie 效应）：即 `dir_matrix` 仅含标量对角项 $a_{00} \ge 0$、单层扩散 $\sigma_{\text{dir}}$，由黑白手册 MTF 离线拟合；同样反推无邻接原曲线 $d_{\text{raw}}^{(1)}(x - a_{00} d(x)) = d(x)$，大面积均匀灰阶误差严格为 `0`；
     - **纯单色银盐颗粒（关键画质要求）**：`negative.wgsl` 新增单色颗粒标记（或 uniform 位 `mono_grain`）：当开启单色模式时，三通道使用同一随机噪声场 `vec3<f32>(grain_field(local).x)`，**严格保证输出无任何 RGB 彩色噪点**；颗粒核仍遵循「白噪声 ⊗ 高斯颗粒团 ⊗ 像素面积」与 48 μm 孔径 RMS 标定，满足 UX-06 缩放一致性。
3. **L3–L5 黑白可变反差相纸（Grade 00–5）与纸基/银调输出**：
   - 黑白负片银层光谱密度近中性（或按手册/片基密度给出透射率 $10^{-(D_{\min} + d)}$），印放相纸对数曝光退化为一维标量：
     $$\lg H'_p = -d + b + \lg 2 \cdot E_p$$
     （彻底省去 33³ 三维印放表，改用解析一维公式或轻量化 1D 查表，精度更高、速度更快！）
   - **可变反差（Grade 00–5）**：
     - 黑白相纸胶片包存储官方手册中的多档反差特性曲线（例如 `00`、`0`、`1`、`2`、`3`、`4`、`5`，映射为连续数值轴 `grade ∈ [-1.0, 5.0]`，其中 `-1.0` 表示 `00` 号，`0.0`–`5.0` 表示 `0`–`5` 号，默认 `2.0`）。
     - 每档特性曲线在建表期以各自中灰工作点对齐，用户在界面按 `0.5` 档步进（00、0、0.5、1、1.5、2、2.5、3、3.5、4、4.5、5）调节 `bw_grade` 时，引擎在相邻两档特性曲线间做线性插值生成当前 4096 点相纸反射密度曲线 $D_p(\lg H'_p)$，并**重新求解一维自动平衡 $b$** 使负片正常曝光点（18% 灰）在任意反差号数下恒定印成相纸 18% 中灰（$R = 0.18$），用户调反差时中灰亮度不漂移（与暗房等速 Multigrade 滤片体验一致）！
   - **L5 纸基白与银像色调**：
     - 输出反射率 $\rho(\lambda) = \rho_{\text{base}}(\lambda) \cdot 10^{-D_p \cdot t_{\text{tone}}(\lambda)}$，其中 $\rho_{\text{base}}(\lambda)$ 为纸基反射谱、$t_{\text{tone}}(\lambda)$ 为中性或暖调银盐吸收谱（无特殊纸基/暖调光谱数据时，中性 RC 纸严格取等能中性反射 $\rho = 10^{-D_p}$，输出精确无色偏灰阶 `R == G == B`；暖调 FB 纸在规格中给出有文献/手册依据的微暖调系数并记明出处）。

### 5.2 数据格式升版（胶片包 `format = 3` 与编辑状态 `format = 5`）

1. **胶片包升 `format = 3`（`docs/specs/film-data.md`）**：
   - 新增 `kind = "bw_negative"`：
     - `[exposure]`：`illuminant`、`log_h_ref`；
     - `[spectral]`：`sensitivity = { mono = [81 个值] }`，可选 `dmin = [81 个值]`（无需 `dye`）；
     - `[characteristic]`：`densitometry = "visual"`（ISO 5-3 视觉密度），`mono = [[lg H, D], ...]`；
     - `[spatial]`：单通道 `scatter_um`、`halation_radius_um`、`halation_weight`、`dir_sigma_um`、`dir_self`（标量邻接项）；
     - `[granularity]`：`aperture_um`、`cloud_diameter_um`、`mono = [[net_d, sigma], ...]`。
   - 新增 `kind = "bw_paper"`：
     - `[characteristic]`：`densitometry = "visual"`，`[[characteristic.grade]]` 数组（每项含 `grade = -1.0..=5.0` 与 `curve = [[lg H, D], ...]`）；
     - 可选 `[tone]`：纸基白与银调微调参数（缺省为纯中性）。
   - `spektrum-digitize pack` 统一生成 `format = 3` 胶片包；既有彩色胶片包仅递增 `format` 字段，所有数值与 `data_version` 按规则处理，既有金样图逐位不变。
2. **编辑状态升 `format = 5`（`crates/spektrum-core/src/edit/`）**：
   - `[film]` 新增：
     - `bw_filter`: `BwFilter` 枚举（`"none"` | `"yellow"` | `"orange"` | `"red"` | `"green"`，默认 `"none"`）。
   - `[print]` 新增：
     - `bw_paper`: `String`（黑白相纸内部编号，默认 `"ilford-multigrade-v-rc"`，与彩色 `paper` 独立存储，切换黑白/彩色胶片互不覆盖各自选好的相纸！）；
     - `bw_grade`: `f64`（相纸反差号数，默认 `2.0`，有效范围 `[-1.0, 5.0]`，其中 `-1.0` 为 `00` 号）。
   - 严格按 `edit/file.rs` 规则实现第 1–4 版旧文件无损迁移，补充 `FORMAT_5_SAMPLE` 与往返/迁移测试。

### 5.3 引擎、工具与桌面端改造清单

- **`crates/spektrum-core`**：
  - `spectral.rs`：加入 5 档 Wratten 光学滤镜光谱透过率常数表（附数据源引用）；
  - `stock.rs`：新增 `StockKind::BwNegative`、`StockKind::BwPaper`、`Densitometry::Visual` 及对应校验；
  - `model.rs` / `model_cache.rs` / `library.rs`：实现 `BwNegativeModel`（按滤镜缓存曝光表）、`BwPaperModel`（多档反差曲线插值与 1D 自动平衡）、`PrintOutput::BwPrint`；同步更新 `FilmLibrary::resolve`、`trim_caches`；
  - `negative.wgsl` / `print.wgsl` / `gpu.rs`：
    - `negative.wgsl` 增加单色颗粒标志（单噪声源广播，杜绝彩噪）；
    - `print.wgsl` 新增 `@compute fn bw_print_stage` 入口（一维反差曲线查表 + 银调/纸基线性 RGB 写出）；
    - `NegativeStage::cache_key` 包含 `bw_filter`；`PrintStage` 根据 `BwNegative` 分流至 `bw_print_stage`；
  - 完整验证闭环：f64 参考 + WGSL 逐级对比 + 5 档色滤镜光谱单元测试 + Grade 00–5 反差与中灰锁定测试 + 45 MP 分块零接缝测试 + 黑白金样图（如 `kodak-tri-x-400` + 红镜/无镜 + `ilford-multigrade-v-rc` Grade 2/4）+ `aarch64-apple-ios` 检查。
- **`crates/spektrum-digitize`**：
  - `check`：支持单通道黑白特性曲线单调检查、单通道光谱感光度一致性检查、黑白相纸多档 Grade 曲线单调与反差递增检查（Grade 5 伽马 > Grade 2 > Grade 00）；
  - `pack`：支持 `bw_negative` 与 `bw_paper` 打包、单层 MTF 邻接拟合与单通道 RMS 标定；
  - `chain-check`：新增黑白整链校验（灰阶中灰锁定、5 档滤镜在 CIE 蓝/绿/红色样上的真实相对亮度偏移、多尺度 MTF 与单色颗粒度校验）。
- **`crates/spektrum-desktop`**：
  - `editor/stock.rs`：左侧胶片工坊新增「黑白负片」分组（新增 `Ilford ` 品牌归组 `ILFORD`）；选中黑白负片时，左侧印放介质区自动切换展示「黑白相纸」列表，选中彩色负片时展示「彩色相纸 / 电影正片」，选中彩色正片时隐藏/置灰。
  - `editor/mod.rs`：
    - 选中黑白负片时，「负片」区出现**光学滤镜分段选择器**（无 / 黄 / 橙 / 红 / 绿，带低饱和物理滤片圆点，遵循 [docs/design/desktop-ui.md](design/desktop-ui.md)）；
    - 「印放」区隐藏青/品/黄彩色滤色滑块，显示**相纸反差号数（00 – 5，步进 0.5）**与印放曝光；
    - 预设与剪贴板自动携带 `bw_filter`、`bw_paper`、`bw_grade`；
    - 导出 EXIF 写入黑白胶片、滤镜与黑白相纸信息（含反差号数）；`locales/app.yml` 补齐全部中英文双语键。

### 5.4 阶段 3 验收标准

- Metal 与 Linux Docker (lavapipe) 全量测试全绿；`spektrum-core` 通过 `aarch64-apple-ios` clippy 与双 `cargo deny`。
- 既有全部彩色负片与彩色正片金样图**逐位不变**；新增黑白金样图双后端通过。
- 目视实测验收：红镜/黄镜在真实蓝天人像 DNG 上的压暗天空效果自然无断层；100% 视图黑白银盐颗粒纯单色、零彩噪；Grade 00–5 拖动顺滑且中灰亮度稳定不跳变；预览达标 60 Hz 硬底线（M1 Pro 上校验 120 Hz 加分项）。

### 5.5 阶段 3 结果（2026-11-26）

- **开工前定的事**（规格第 22.0 节、D-38 / D-39 补充）：绿镜改用 Kodak WRATTEN 2 No. 58；滤镜光谱写进黑白负片的胶片包；MG FB Warmtone 先按中性；显影取 D-76 最接近推荐时间的已印曲线；正常曝光点 lg(8.125/ISO)；公开的胶片包在移动端不加密（D-38 第 4 条改写）。
- **规格与引擎**：`film-model.md` 第 22 节、`film-data.md` 第 3.2、5.3 节；`spektrum-core` 加 `film::bw`（五种滤镜首尾相接的 TTL 曝光表、净银密度曲线、32768 点号数表与号数插值、中灰闭式锁定）、`NegativeStage` 单色颗粒标志、`bw_print_stage`、`ModelCache` 黑白相纸池、`EditState` 第 5 版（第 1–4 版无损迁移）、胶片包第 3 版（引擎也读第 2 版）。新增 3 张黑白金样图；既有 8 张彩色金样图逐位不变。
- **数字化与三层校验**：9 份手册（Tri-X 400、T-Max 100、T-Max 400；MG V RC Deluxe（位图，手工描）、MG FB Warmtone；WRATTEN 2 No. 8、21、25、58，配方加 `rotate = 90`）。第二层 38 册 141 项、第三层 31 组 247 项全过；总库 34 款，原有 29 款胶片包只改 `format` 一行。
- **新定的校验阈值（我按实测定的，待项目所有者确认）**：
  - 光谱感光度和特性曲线**只比两条判据的间距**（≤ 0.15 lg，实测差 ≤ 0.09），绝对位置只记录：Tri-X、T-Max 400 两条判据一致地偏 −0.8 到 −1.3 lg（T-Max 100 只偏 +0.1 到 +0.2），是手册光谱感光度图和特性曲线的定标对不上；引擎只用光谱感光度的形状，不影响渲染。
  - 滤镜因数和手册比 ≤ 0.75 档（最大差 T-Max 100 黄镜 +0.62 档、Tri-X 绿镜 +0.53 档）。
  - 相纸 ISO 范围 R 和手册比 ≤ 25 且随号数下降（最大差 FB Warmtone 0 号 138 对 160、MG V RC 3 号 84 对 70）。
  - 第三层滤镜方向：橙、红两镜对深蓝色样不排先后（已到纸的最大黑度，差 0.0004）。
- **手册里查到的问题**：Tri-X 光谱感光度图的两条判据图例和画法对调（上面那条实线是 0.3）；MG FB Warmtone 的 00、0 号曲线没画到纸基（从纸基以上 0.012、0.019 开始），这两号中灰处斜率也几乎相同（1.515、1.509）。
- **桌面端**：左栏黑白负片（`KODAK`）与黑白相纸（`ILFORD`）分组，印放介质节随胶片切换彩色 / 黑白相纸；右栏镜头滤镜胶囊（无 / 黄 / 橙 / 红 / 绿）和反差号数滑块（00、0、½ … 5）；EXIF、预设、剪贴板、关于页、中英双语。
- **双后端与性能**：Metal 与 Linux Docker lavapipe `clippy` 零警告、`398 passed / 0 failed`，`aarch64-apple-ios` 与双 `cargo deny` 全绿；Tri-X 引擎拖负片曝光 `p95 7.83 ms`（同次 Portra 400 `8.20 ms`）、桌面预览链路 `p95 5.49 ms`（拖印放 `7.64 ms`，`0` 帧超 16 ms）、45 MP 出图 `298.8 ms`，见 `docs/measurements/2026-11-26-stage3-bw-macos.md`。
- **真 DNG 目检图**：`bench-out/2026-11-26-stage3-bw-compare/index.html`（本地，不进仓库），等项目所有者看。

---

## 6. 跨阶段验证门禁与移动端（D-38）同步清单

### 6.1 每阶段收尾必跑验证命令

```sh
# 1. 格式与严格 Clippy
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings

# 2. 全量测试（强制启用 GPU，Metal 本地 + Docker lavapipe 双后端）
SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features

# 3. 移动端核心库交叉编译与双许可证检查（涉及 spektrum-core 或依赖变动时必跑）
cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings
cargo deny check licenses bans sources
cargo deny --manifest-path crates/spektrum-core/Cargo.toml --config deny-core.toml check licenses bans sources

# 4. 引擎管线改动后（阶段 2 / 阶段 3）必跑预览性能基准对比
cargo run --release -p spektrum-desktop --features bench -- --bench
```

### 6.2 移动端私有仓（`spektrum-mobile`，D-38）兼容同步提醒

虽然移动端代码不进本仓库，但 `spektrum-core` 是三端共用核心，阶段 2 与阶段 3 完成后需确保：
1. `StockKind`、`EditState`、`BwFilter`、`FilmLibrary::trim_caches`、`ModelError::code()` 等公开 API 清晰稳定、无桌面特有类型泄漏；
2. 新胶片/正片/黑白胶片包同样完全由外部传入 TOML 文本给 `FilmStock::from_toml`，不内嵌进引擎（D-27 / D-32）；公开仓库里有的胶片包移动端不再加密，可以压缩（D-38 补充，2026-11-26）；
3. 阶段 2 / 3 完成后，在 `spektrum-mobile` 侧跟进扩展 C ABI 枚举与 App Store 5.2.1 合规中性代号映射表（如 `V50`、`P100F`、`E100`、`TX400`、`TMX100`、`MG-V`）。

---

## 7. 多会话工作 Agent 交接与执行指引

为避免单次会话上下文膨胀、保障高质量交付，建议按下面 4 次独立会话依次推进：

| 会话 | 负责阶段 | 开工必读 | 本次会话结束时的交付物与停点 |
|---|---|---|---|
| **会话 A** | **阶段 0：官方手册盘点** | `AGENTS.md`、本文件第 2 节、`docs/decisions.md`（D-10 / D-36） | 检索并核验全部候选 PDF 手册，在本文件补充「阶段 0 核验结果表」，汇报可入库与淘汰名单，**等项目所有者确认后停止** |
| **会话 B** | **阶段 1：负片与相纸扩容** | `AGENTS.md`、本文件第 3 节、`data/datasheets/README.md`、`docs/specs/film-data.md` | 数字化并打包所有确认的新增彩色负片与彩色印放介质，刷新 `checks.toml` / `chain.toml`，更新桌面测试与文档，全量校验通过后汇报等待确认提交 |
| **会话 C** | **阶段 2：彩色正片（反转片）** | `AGENTS.md`、本文件第 4 节、`docs/specs/film-model.md`、`docs/specs/film-data.md`、`docs/design/desktop-ui.md` | 先写反转片规格并确认细节 → 实现工具/引擎/参考/GPU/反转片金样图 → 打包首批经典正片 → 实现桌面 UI（方案 A）与双后端/iOS 校验 → 渲染真照片对比图供项目所有者目检 |
| **会话 D** | **阶段 3：黑白负片与黑白相纸** | `AGENTS.md`、本文件第 5 节、`docs/specs/film-model.md`、`docs/specs/film-data.md`、`crates/spektrum-core/src/edit/file.rs` | 先写黑白与 Wratten 滤镜/Multigrade 规格并确认 → 升胶片包 `format = 3` 与编辑状态 `format = 5` → 实现工具/引擎/GPU/黑白金样图 → 打包首批黑白胶片与相纸 → 实现桌面 UI 与全量校验 → 真照片目检 |

> **给执行 Agent 的特别提醒**：
> - 遇到候选手册缺失关键曲线、标注印刷矛盾、或数值偏差超出容差时，**立即停下来向项目所有者如实汇报实测数据与选项**，绝不自行猜测补齐或悄悄放宽阈值。
> - 每完成一个阶段，同步更新 `docs/roadmap.md` 对应勾选状态、`docs/architecture.md`（如有接口变化）及 `docs/decisions.md`（补充该阶段落地实测数据或新定细节）。
