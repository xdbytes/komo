# 胶片引擎扩展与胶片库扩容专项开发方案（彩色负片扩容 · 彩色正片/反转片 · 黑白暗房）

> 状态：**方向与总体架构已拍板（2026-11-26，详见 [决定记录 D-39](decisions.md#d-39-引擎扩展支持彩色正片反转片黑白胶片相纸与胶片库扩容)），待阶段 0 启动**。
>
> 对应[路线图](roadmap.md)「胶片模拟与画质进阶」、[产品需求](product/requirements.md) `SIM-01`–`SIM-06` / `UX-04`–`UX-08` / `OUT-01` / `QA-01`–`QA-04`，以及[决定记录](decisions.md) D-10、D-11、D-18、D-21、D-22、D-27、D-28、D-32、D-35、D-36、D-37、D-38、D-39。
>
> **致后续执行会话的工作 Agent**：本文件是跨多会话分期施工的总蓝图。开工前必须先读完 [AGENTS.md](../AGENTS.md)、本文件及当前阶段涉及的 `docs/specs/`；每个阶段独立闭环推进，严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + GPU 逐级对比 → 金样图 → Metal / lavapipe 双后端验证 → iOS 目标编译检查**），未获项目所有者明确同意前不提交、不推送、不自造无出处的手册曲线。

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

---

## 3. 阶段 1：彩色负片与彩色印放介质扩容（不动引擎，快速交付）

本阶段**不修改 `spektrum-core` 引擎与任何数据格式版本**，验证数据驱动架构的零引擎改造成本。

### 3.1 开发任务清单

1. **手册数字化（`data/datasheets/`）**：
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
   - 检查 `crates/spektrum-desktop/src/editor/stock.rs` 中 `split_brand_and_short`、`tile_label`、`is_cinema`（如识别富士 `eterna-cp` 标为电影正片）及缩略图单元测试里的固定数量断言（`gallery.total_tiles` 等），同步更新测试。
   - 检查「关于」页动态列出全部新胶片/相纸出处无截断。

### 3.2 阶段 1 验收标准

- `cargo fmt --all`、`cargo clippy --workspace --all-targets --all-features -- -D warnings` 全绿。
- `SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 在 Metal 与 Linux Docker (lavapipe) 全绿。
- 既有 5 张金样图**逐位不变**；桌面端打开照片后，左侧胶片工坊实时显示全部新负片与新相纸缩略图且点击切换流畅。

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
2. 新胶片/正片/黑白胶片包同样完全由外部传入 TOML 文本给 `FilmStock::from_toml`，不内嵌进引擎，保障移动端加密打包机制（D-27 / D-38）；
3. 阶段 2 / 3 完成后，在 `spektrum-mobile` 侧跟进扩展 C ABI 枚举与 App Store 5.2.1 合规中性代号映射表（如 `V50`、`P100F`、`E100`、`TX400`、`HP5`、`MG-V`）。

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
