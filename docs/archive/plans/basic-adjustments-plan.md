> **【历史归档】** 本文是 2026-12-01 全部完成（阶段 1–4）的基础调参与既有参数重构方案；注意正文初稿常量 `g0=0.35 / g_max=2.60` 已于实拍定稿为 `0.18 / 1.30`，现行规格请以 [胶片模型规格](../../specs/film-model.md)、[胶片数据格式](../../specs/film-data.md) 与 [决定记录 D-43](../../decisions.md) 为准（正文内历史相对链接对应原 `docs/` 目录）。

# 基础调参扩展与既有参数重构（方案 B+ · 调参体系定稿）专项开发方案

> 状态：**全部决策已由项目所有者拍板确认（2026-11-30，基于 `HEAD a8bff19` 引擎与 Web 端现状）；同日按审计报告 [audits/2026-11-30-basic-adjustments-plan-audit.md](../audits/2026-11-30-basic-adjustments-plan-audit.md) 修订（项目所有者定“按推荐修订”）；阶段 1（书面规格与决策落档）已完成（2026-11-30，已落为决定记录 D-43，规格、需求、架构、界面规范、Web 计划已同步）；阶段 2（`spektrum-core` 引擎、新光晕目视核验与 `spektrum-digitize` 收口）已完成（2026-12-01）：项目所有者看实拍后把光晕的 $g_0$ 系数由 0.35 改为 **0.18**、$g_{\max}$ 由 2.60 改为 **1.30**，色彩深度 $C_0$ 维持 0.18（第 3.2、3.4 节的这几个数以胶片模型规格第 19.2、27.3 节为准）；阶段 3（桌面端与 Web 端界面同步）已完成（2026-12-01）：两端参数栏按第 5.1 节排布，Web 暗房换到编辑状态第 9 版、配方链接升第 2 版（旧链接按第 5.3 节迁移），新参数栏观感待项目所有者过目；阶段 4（性能基准、跨平台合规检查与收尾）已完成（2026-12-01）：60 Hz 硬底线全部通过，实测见 [`docs/measurements/2026-12-01-basic-adjustments-macos.md`](measurements/2026-12-01-basic-adjustments-macos.md) 与 D-43 补充。专项全部完成**。
>
> 修订要点（括号里是审计条目号）：光晕源改为每张照片算一次的“两组统计”，先逐组取阈值再扩散，小亮点不再丢（第 1 条）；光晕只加溢出部分，大面积均匀区颜色不变（第 2 条）；色温两侧互逆、都走普朗克轨迹的暖端并锚定 D65（第 3、11 条）；白平衡挪到输入转换之后的取舍写明，改为“修订 D-29”（第 4 条）；反转片影调统一 d 的定义（第 5 条）；Web 配方链接按 `v` 区分新旧（第 6 条）；Oklab $M_2$ 的 a、b 两行调成行和为 0（第 7 条）；光晕低频图缓存覆盖整幅模式（第 8 条）；补齐文档与改动清单（第 9 条）；性能门禁按 D-40（第 10 条）。RAW 过曝高光在改色温时随之染色（审计第三节第 3 项没有推荐项），按原方案保留，记为已知的不足（1.2 节第 11 项）。
>
> 对应[产品需求](product/requirements.md) `SIM-03` / `SIM-04` / `UX-01` / `UX-03` / `UX-04` / `UX-05` / `UX-06` / `UX-07` / `UX-08` / `WEB-01`–`WEB-05` / `QA-01`–`QA-04` / `PERF-01`–`PERF-03`，以及[决定记录](decisions.md) `D-04`、`D-05`、`D-13`、`D-15`、`D-16`、`D-21`、`D-22`、`D-24`、`D-28`、`D-29`、`D-35`、`D-37`、`D-38`、`D-39`、`D-40`、`D-41`、`D-42`（开工时将本方案正式落记为 **`D-43`**，并标注修订 `D-29`、修订 `D-28` 补充、修订 `D-35`、补充 `D-39` 与 `D-42`）。
>
> **致后续执行会话的工作 Agent**：开工前须读完 [AGENTS.md](../AGENTS.md)、本文件、上面的审计报告及 `docs/specs/film-model.md` / `docs/specs/film-data.md` / `docs/specs/input-transform.md`；严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + 探针逐级对比 → 双后端 Metal / lavapipe 验证 → `aarch64-apple-ios` 与双 `cargo deny` 检查 → 桌面预览基准测试 + Web 端构建与单测**）。因本专项包含「光晕优化（有意提升画质）」，须按 `QA-04` 仅刷新受影响的胶片金样图并在提交说明中写明原因；其余 16 张输入/显示/导出金样图须逐字节零回归。

---

## 1. 背景、目标与已拍板决策

### 1.1 背景与目标

经过 M4–M5、胶片库扩容（[D-39](decisions.md#d-39-引擎扩展支持彩色正片反转片黑白胶片相纸与胶片库扩容)）、成片质量四阶段升级（[D-41](decisions.md#d-41-成片质量与美观性四阶段优化升级总方案)）及 Web 端开源暗房落地（[D-42](decisions.md#d-42-web-端完整开源架构双-worker-隔离强-seo-静态站点与-w0-验证闸门)）后，Spektrum 已拥有 34 款经三层校验的胶片/介质、4 条完备渲染路径与桌面/Web 双端暗房。结合真实修图体验审视，现有参数体系存在两类核心短板：

1. **缺少常用基础影调与色彩抓手**：缺少连续直觉的入片前**色温 / 色调**、大光比**反差 / 高光 / 阴影**，以及独立于化学耦合之外的**色彩 / 色彩深度**调节；
2. **部分既有参数与新体系重叠或体验不佳**：
   - 离散 5 档**场景光源（`SceneLight`）**方向反直觉、粒度粗糙，改由入片前连续的色温 / 色调替代（界面范围盖住日光卷在 3200 K 下、灯光卷在日光下的偏色，第 3.1 节）；
   - **边缘与色彩（`DIR`）**对普通用户晦涩，在常规预览下边缘变化微弱、色彩部分又与新增「色彩 / 色彩深度」界面定位重叠；
   - **光晕（`Halation`）**因数码照片高光截顶（JPEG 截顶 `1.0`、RAW 满井削顶）+ 电影片/反转片防光晕权重极保守（VISION3 仅 `0.4%`）+ 纯线性混合，导致拖动几乎不可见。

本专项的目标是在**克制、精简、不破坏物理光谱内核与 60 Hz 硬底线（120 Hz 为加分项）**的前提下，一次性完成「**新增 7 项基础参数 + 删除场景光源 + DIR 转入后台恒定物理运行 + 光晕专项优化 + 桌面与 Web 双端同步升级**」。

### 1.2 项目所有者已拍板的全部关键决策（2026-11-27 & 2026-11-30）

| 序号 | 决策项 | 已定方案 | 涉及既有决定 |
|---|---|---|---|
| 1 | 新增基础参数（7 项） | 入片前 2 项：**色温 (`temperature`)**、**色调 (`tint`)**；后段影调与色彩 5 项：**反差 (`contrast`)**、**高光 (`highlights`)**、**阴影 (`shadows`)**、**色彩 (`saturation`)**、**色彩深度 (`color_depth`)** | 修订 `D-29` / `SIM-03` |
| 2 | 删除「场景光源」 | 彻底删除 `SceneLight`（引擎仅保留每款胶片包自身的 `illuminant` 标定光源，删除 5 光源曝光表与界面入口），由连续入片前 `色温 / 色调` 替代：界面 `±100` 盖住日光卷在 3200 K 下（约 `+96`）、灯光卷在 D55 / D65 下（约 `−84` / `−104`）的偏色；A 光约 `+127`，只能经参数文件或预设在引擎范围 `±200` 内设（第 3.1 节） | 修订 `D-28` 补充、`D-29` 补充 |
| 3 | 「边缘与色彩 (DIR)」下沉为纯后台物理模拟 | 引擎底层**恒定按物理标称 `1.0` 运行**（完整保留非线性竞争释放、MTF 边缘锐化、不对称层间色彩增强、富士第 4 青感层与黑白邻接效应）；从存档 `EditState` 及桌面/Web 界面**彻底移除 DIR 与黑白「边缘（邻接效应）」滑块** | 修订 `D-35` / `SIM-03` |
| 4 | 「光晕」专项优化（算法 + 跨卷响应用法 + 刻度） | ① 算法升级为**高光软阈值补偿 + 物理圆对称径向指数扩散 + 只加溢出**：软阈值取在每张照片算一次的“两组统计”上（不在平均后的曝光上取，小亮点不丢）；叠回只加高出本像素的那一部分，大面积均匀区（白墙、天空、过曝的肤色）颜色不变；暗部、中灰与正常肤色零发雾，截顶高光/强逆光/夜景亮点周围绽放红橙光晕，黑白为单色光晕；② **默认档区分物理背层**（VISION3 Remjet 默认极弱、E-6/黑白轻柔、C-41 适中），但**手动拉高滑块时全库所有胶片都能顺畅拉出明显光晕**（不被 Remjet `0.4%` 锁死）；③ 刻度由 `0.00–2.00` 改为直观的 **`0 ~ 100` 整数刻度（默认 `25`）** | 修订 `D-35` / `SIM-04` |
| 5 | 「印放曝光」与「印放滤色（青/品/黄）」 | **完整保留不变**（保留暗房「亮—暗」方向、CMY CC 滤色与“过曝底片 + 印放压暗”及暗房风格偏色能力），位于右侧下方纯物理「印放」分组 | 维持 `D-28` / `D-29` |
| 6 | 彩色正片（反转片）开放范围 | **开放全部新增 7 项**（`色温 / 色调` 走 L1 入片前，`反差 / 高光 / 阴影 / 色彩 / 色彩深度` 在「影调与色彩」节生效）；右侧「印放」节维持收起提示 | 补充 `D-39` 第 4 条 |
| 7 | 黑白负片开放范围 | 新增项**仅开放 `高光` 与 `阴影`**（作用在黑白相纸曝光轴 `u`，严格逐位 `R = G = B`）；`反差` 仍由物理 00–5 号 `bw_grade` 承担，`色温 / 色调 / 色彩 / 色彩深度` 隐藏且忽略（原值保留，切回彩色无损恢复）；光晕保留单色输出 | 协调 `D-39` 阶段 3 |
| 8 | 存档结构与旧版迁移（`format = 9`） | `EditState` 升至 **`format = 9`**：`[film]` 新增 `temperature`、`tint`，移除 `light`、`dir`，`halation` 改为 `0–100`（默认 `25`）；新开 **`[tone]`** 节放 5 项影调色彩；读取 `format = 1..=8` 旧文件时通过 `migrate_8_to_9` **静默移除旧 `light` / `dir`** 并将旧 `halation` 倍率按 `×25` 换算至 `[0, 100]` | 扩展 `docs/architecture.md` 第 3 节 |
| 9 | 面板分组顺序与交互约定 | 按**修图高频优先**排布：**预设 → 负片/正片/黑白负片（含曝光/色温/色调/光晕/颗粒）→ 影调与色彩 → 印放**；`高光 / 阴影` 左暗右亮；预设与剪贴板默认应用全部新参数（仅保留各自 `film.exposure`）；「全部复位」恢复默认值并保留测光基准曝光；按住 `\` 原图对比仍只匹配负片曝光 | 延续 `D-37` |
| 10 | 金样图刷新与双端同步范围 | 因光晕优化属有意改善画质，按 `QA-04` **刷新受影响的 16 张胶片金样图**（其余 16 张输入/显示/导出金样图零变化）；**同步更新桌面端（`spektrum-desktop`）与 Web 端（`spektrum-web-render` + `web/` 面板、URL Hash 配方与双语/SEO 文案）** | 遵循 `QA-04`、补充 `D-42` |
| 11 | 白平衡的位置与 RAW 过曝高光 | 色温 / 色调是输入转换**之后**、在已按拍摄白平衡校正过的工作空间上做的相对 Bradford 色适应，拖动不重跑输入转换（D-29 当初不做白平衡滑块，正是因为 RAW 白平衡在输入转换里、缩小之前，改它要重跑）。代价：RAW 三通道都饱和、经高光恢复成中性白的地方会随色温染色（和 JPEG 一样）；**记为已知的不足**，需要时再考虑对高光恢复过的像素把 $M_{\text{WB}}$ 渐变到恒等 | 修订 `D-29`、胶片模型规格第 3.4 节 |

### 1.3 架构、精度、性能与合规红线

1. **逐像素、零查找表重建；光晕只多一份每张照片的统计**：
   - 新增 7 项均为严格逐像素解析运算，不重建任何查找表，不改变 `Stage::halo`；
   - 光晕源改为打开照片时在原图分辨率上算一次的“两组统计”（光晕网格每格两组的平均颜色与占比，两张 `rgba32float`；长边 512 时每张约 2.7–4 MiB），由输入转换的新入口算（第 3.2 节第 3 步）。每帧只在 ≤ 512 px 网格上对两组颜色各走一次 L1。整幅预览、100% 局部视口、降分辨率拖动（D-40 补充一）与 45 MP 分块导出（`render_tiled`）用同一张统计、同一张光晕低频图，[D-15](decisions.md#d-15-拆块提交时整条流水线按图块走) 零接缝不变，而且比现在更一致（现在整幅预览从预览分辨率的曝光缩小，100% 视口和分块从缩小后的输入走 L1）。`release_caches` 一并释放，下次按需重建（D-38）；
   - 删去 `SceneLight` 后，每款相机胶片曝光表从最多 5 份懒加载缩减为 1 份，内存与缓存键结构同步精简（磁盘上的模型缓存不存曝光表，`MODEL_CACHE_FORMAT_VERSION` 不用升）。
2. **缓存与性能门禁（[D-40](decisions.md#d-40-预览交互性能硬底线调整为-60-hz120-hz-降级为高端机型加分项)）**：
   - 拖动 `[tone]` 5 项或 `[print]` 参数：**100% 命中 `NegativeStage` 缓存**，只跑 `PrintStage` + `DisplayEncoder`；
   - 拖动 `[film] temperature / tint / halation`：**不击穿 `InputTransform` 缓存、不重建光晕统计**，画幅与像素尺度 `pt` 不变、命中 Phase 4A 预烘焙颗粒纹理池；拖 `halation` 时光晕低频图 $H$ 命中缓存（$H$ 不含强度，整幅模式也用这份缓存，第 4.1 节改调度），只改叠加增益；拖 `temperature / tint` 时 `l1_linear` 多 3 次 `dot`，光晕图在 ≤ 512 px 网格上重算（两组 L1 + ψ + 三级高斯）；
   - **门禁是 60 Hz 硬底线**：引擎 ≤ 14 ms、预览链路 p95 ≤ 16 ms，45 MP 出图 ≤ 2 s；120 Hz 加分线（引擎约 7 ms、预览链路 p95 ≤ 8 ms）只记录、不阻塞（D-40 第 2 条）。打开照片时多出的光晕统计耗时单独记录。
3. **洁净室与跨端共用（底线 1、底线 3、[D-38](decisions.md#d-38-移动端双轨制ios--鸿蒙--安卓架构纯-c-abi零拷贝上屏与合规代号)）**：全部公式依据公开标准与论文（Robertson 1968、ICC.1:2022 Bradford、Ottosson 2020 Oklab，其 $M_2$ 的 a、b 两行调成行和为 0，第 3.4 节）及本文自研解析软阈值与两组统计，**零新增第三方依赖**，保持 `spektrum-core` 纯宽松许可并通过 `deny-core.toml` 与 `aarch64-apple-ios` clippy 检查。

---

## 2. 数据模型、`EditState`（`format = 9`）与跨路径生效矩阵

### 2.1 参数清单与校验边界（桌面、Web、移动端共用 `edit::param`）

| 节 | 字段名 | 引擎常量边界 | 界面滑块范围 | 步长 / 步进 | 默认值 | 变更说明 |
|---|---|---|---|---|---|---|
| `[film]` | `exposure: f64` | `±EXPOSURE_LIMIT`（`±20.0`） | `−5.00 ~ +5.00` | `0.01 / 0.10` | `0.0` | 不变 |
| `[film]` | `temperature: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `tint: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `halation: f64` | `[0.0, HALATION_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `25.0` | **刻度重定 & 算法升级** |
| `[film]` | `grain: f64` | `[0.0, EFFECT_LIMIT]`（`[0.0, 5.0]`，常量名不变） | `0.00 ~ 2.00` | `0.05 / 0.10` | `1.0` | 数值不变；界面元规格 `EFFECT` 改名 **`GRAIN`**（只剩颗粒用它） |
| `[film]` | ~~`light`~~ / ~~`dir`~~ | — | — | — | — | **移除**（`dir` 后台恒定 `1.0`） |
| `[tone]` | `contrast: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `highlights: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `shadows: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `saturation: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `color_depth: f64` | `[0.0, COLOR_DEPTH_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `0.0` | **新增** |
| `[print]` | `exposure / cyan / magenta / yellow / bw_grade / surface` | 不变 | 不变 | 不变 | 不变 | 维持现状 |

> 数值均须通过 `EditState::validate()` 检查有限性与区间，非法时返回稳定错误码 `"edit.invalid_param"`（兼容 D-38 移动端本地化）。

### 2.2 TOML 存档格式第 9 版（`FORMAT_VERSION = 9`）与向后兼容迁移

```toml
format = 9
app = "0.1.0"

[film]
stock = "kodak-portra-400"
frame = "135"
exposure = 0.5
temperature = 0.0
tint = 0.0
halation = 25.0
grain = 1.0
bw_filter = "none"

[print]
paper = "kodak-supra-endura"
bw_paper = "ilford-multigrade-v-rc"
bw_grade = 2.0
surface = "clean"
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0

[tone]
contrast = 0.0
highlights = 0.0
shadows = 0.0
saturation = 0.0
color_depth = 0.0
```

- **`migrate_8_to_9(&mut table)` 迁移规则（对 `format < 9` 执行）**：
  1. 在 `[film]` 表中若存在旧键 `light` 或 `dir`，静默移除（避免 `deny_unknown_fields` 报错，实现 v1–v8 `.spektrum` 与预设文件无痛打开）；
  2. 在 `[film]` 表中若存在旧版 `halation`（v3–v8 倍率制浮点数，原范围 `[0.0, 5.0]`、默认 `1.0`），校验其为有限非负数（`<= 5.0`）后按 `(old * 25.0).clamp(0.0, 100.0)` 换算为新版 `0–100` 刻度（旧 `0.0 → 0.0`、旧默认 `1.0 → 25.0`、旧上限 `2.0 → 50.0`）；若原文件缺失 `halation`（v1–v2）则由 `Film::default()` 自动赋 `25.0`；
  3. 缺失的 `temperature`、`tint` 与整个 `[tone]` 节自动取 `0.0` 默认值；
  4. 读 `format = 9` 文件时仍严格执行 `#[serde(deny_unknown_fields)]`，拒绝 `light` / `dir` 等已废弃键。
- **胶片包格式**：`FilmStock` 维持 **`format = 4`**，34 份胶片包零改动（新光晕直接读取已有的 `halation_weight` 与 `halation_radius_um`）。

### 2.3 4 条引擎渲染路径的完整生效矩阵

| 渲染路径 | `temperature` / `tint` | `halation`（新） | `contrast` | `highlights` / `shadows` | `saturation` / `color_depth` |
|---|---|---|---|---|---|
| **① 彩色负片 → 光学相纸 / 2383**（`print_stage`） | **生效**（L1 前） | **生效**（红橙光晕，只加溢出，L1→L2） | **生效**（L3→L4） | **生效**（L3→L4） | **生效**（L5 后） |
| **② 彩色负片 → 底片直扫**（`direct_neg_scan`） | **生效**（L1 前） | **生效**（同上） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（Rec.2020 后） |
| **③ 彩色正片 / 反转片**（`reversal_scan`） | **生效**（L1 前） | **生效**（同上） | **生效**（线性透射光对数域、肩部前） | **生效**（肩部前） | **生效**（肩部后） |
| **④ 黑白负片 → 黑白相纸**（`bw_print_stage`） | 忽略（$M_{\text{WB}} = I$） | **生效**（单色白晕，严格 `R=G=B`） | 忽略（由 `bw_grade` 承担） | **生效**（相纸曝光轴 `u`，逐位灰度） | 忽略（逐位 `R = G = B`） |

> 忽略项在 `EditState` 中的原值始终保留不清空；用户在彩负、反转片与黑白之间来回切换时参数无损还原。

---

## 3. 数学规格与算法设计（写入 `docs/specs/film-model.md`，光晕统计写入 `docs/specs/input-transform.md`）

### 3.1 入片前相对白平衡：`temperature` 与 `tint`（`NegativeStage` · `l1_linear`，第 27.1 节）

**适用**：所有彩色胶片（`!model.mono`）；黑白负片与 `temperature == 0 && tint == 0` 时跳过，令 `wb_active = false`（$M_{\text{WB}} = I$，逐位恒等）。

**位置与取舍**（1.2 节第 11 项，修订 D-29 与规格第 3.4 节）：输入已按拍摄白平衡校正到工作空间（规格第 3.4 节），这里在其上再做一次相对的色适应，拖动不重跑输入转换。RAW 三通道都饱和、经高光恢复（输入转换规格第 4.6 节）成中性白的地方会随色温偏暖或偏冷，和 JPEG 一样，记为已知的不足。

**依据**：
- Robertson (1968) 等温线表（Wyszecki & Stiles《Color Science》第 2 版 p.228，复用 `input_transform::camera::ROBERTSON` 31 行 `[mired, u_p, v_p, slope]`）；
- 线性 Bradford 色适应矩阵（ICC.1:2022 式 E.1，复用 `input_transform::reference::bradford`）。

**CPU 端 f64 矩阵构造**（每次 `NegativeStage::record` 按当前参数算一次，零查表重建）：

1. **CIE 1960 UCS $(u, v)$ 与 $(x, y)$ 互转**：
   $$u = \frac{2x}{1.5 - x + 6y}, \quad v = \frac{3y}{1.5 - x + 6y}; \qquad x = \frac{3u}{2u - 8v + 4}, \quad y = \frac{2v}{2u - 8v + 4}$$
2. **D65 基准**：
   - 将 `D65 = (0.3127, 0.3290)` 转为 $\mathbf{uv}_{\text{D65}}$，按 `camera::xy_temperature` 相同的 Robertson 等温线间距法求得 $m_{\text{D65}} = 153.758\text{ mired}$（6503.7 K）；
   - 普朗克点 $P(m) = (u_p(m), v_p(m))$ 与斜率 $t(m) < 0$ 在相邻表行按 $m$ 线性插值；指向轨迹上方（偏绿、`+Duv`）的单位等温线向量（全表 31 行均有 $t < 0$，故 $\hat{n}_v > 0$）：
     $$\hat{n}(m) = \left(\frac{-1}{\sqrt{1 + t^2}}, \; \frac{-t}{\sqrt{1 + t^2}}\right)$$
   - $\Delta uv_{\text{D65}} = (\mathbf{uv}_{\text{D65}} - P(m_{\text{D65}}))\cdot\hat{n}(m_{\text{D65}}) = +0.00326$。
3. **色温的暖端白点（两侧共用，锚定 D65）**：
   $$m_w = \min(m_{\text{D65}} + 1.25\,|\text{temperature}|,\; 580), \qquad \mathbf{w} = \mathbf{uv}_{\text{D65}} + \big[P(m_w) + \Delta uv_{\text{D65}}\,\hat{n}(m_w)\big] - \big[P(m_{\text{D65}}) + \Delta uv_{\text{D65}}\,\hat{n}(m_{\text{D65}})\big]$$
   `temperature = 0` 时 $\mathbf{w}$ 正好是 D65。两侧都取轨迹的暖端：普朗克轨迹在高色温一端几乎不动，原稿让正值走向 34800 K，暖侧只有冷侧的约七成、引擎上限 `+200` 也几乎不再变化（审计第 3 条）。
4. **色调的白点**：$\mathbf{c} = \mathbf{uv}_{\text{D65}} + \text{clamp}(0.0003\cdot\text{tint},\, -0.05,\, 0.05)\,\hat{n}(m_{\text{D65}})$（源偏绿 → 适应到 D65 后画面偏品；`±100` 对应 `±0.030 Δuv`）。
5. **合成与亮度归一**（$\mathbf{w}$、$\mathbf{c}$ 转回 $(x, y)$ 与 $Y = 1$ 的 XYZ；Bradford 在锥空间里是对角阵，两项可交换）：
   $$M_{\text{temp}} = \begin{cases} \text{bradford}(\text{XYZ}_{\text{D65}},\; \text{XYZ}_{\mathbf{w}}), & \text{temperature} \ge 0 \quad(\text{中性被染暖}) \\ \text{bradford}(\text{XYZ}_{\mathbf{w}},\; \text{XYZ}_{\text{D65}}), & \text{temperature} < 0 \quad(\text{当作暖光校回，画面变冷}) \end{cases}, \qquad M_{\text{tint}} = \text{bradford}(\text{XYZ}_{\mathbf{c}},\; \text{XYZ}_{\text{D65}})$$
   $$M_0 = M_{\text{Rec2020}}^{-1}\, M_{\text{temp}}\, M_{\text{tint}}\, M_{\text{Rec2020}}, \qquad M_{\text{WB}} = \frac{1}{Y_{\text{Rec2020}}(M_0 \cdot (1, 1, 1)^\top)}\, M_0$$
   - 正负两侧互为逆矩阵（亮度归一后差一个标量）；亮度归一保证拖色温/色调时中性灰的光度亮度 $Y$ 严格不变；
   - `temperature = tint = 0` 时 $M_{\text{WB}}$ 离单位阵 $8.9\times10^{-16}$（引擎实测），旁路条件照旧保留；
   - 着色器 `l1_linear` 在读取 `tex_a` 后、进入 `linear_exposure`（含已有保亮度 `gamut_map` 与第 4 青感层 `.w` 查表）之前计算 $x \leftarrow M_{\text{WB}} x$；光晕统计的两组颜色走同一个 `l1_linear` 逻辑（第 3.2 节第 3 步）。
6. **实测**（引擎 f64 参考，Portra 400 中灰三层 lg H 的偏移，R − B，正为暖；VISION3 500T 相差不超过 4%）：

   | 色温 | −200 | −150 | −100 | −50 | +50 | +100 | +150 | +200 |
   |---|---|---|---|---|---|---|---|---|
   | R − B（lg H） | −1.258 | −0.925 | −0.597 | −0.282 | +0.264 | +0.527 | +0.783 | +1.039 |

   旧场景光源对照：日光卷在 3200 K 下 +0.506（约色温 +96）、A 光 +0.663（约 +127，超出界面范围）；500T 在 D55 下 −0.504（约 −84）、D65 下 −0.634（约 −104）。色调 ±100：Portra 400 中灰的 G 相对 (R + B)/2 为 −0.188 / +0.222 lg（偏品 / 偏绿）。
7. **已知的不足**：`ROBERTSON` 表 325 mired 一行的 u = 0.24702 是 Wyszecki & Stiles 的笔误（应为 0.24792，`camera.rs:236`；与 DNG SDK 相同，相机色彩照旧用它）。界面范围最远到 278.75 mired 用不到；引擎范围里 `|temperature| ≥ 117` 会经过这一段（u 最多差 0.0009）。

---

### 3.2 光晕专项优化：两组统计的高光软阈值 + 物理径向指数扩散 + 只加溢出（修订第 19.2 节、`NegativeStage`；输入转换规格新增第 3.4 节）

**目标**：彻底解决“数码照片在 `1.0` 附近截顶 + 防光晕层权重过低导致光晕几乎不可见”的痛点，实现**暗部/中灰/正常肤色零发雾、大面积均匀区颜色不变、强高光/逆光/夜景亮点（含很小的灯点）周围自然绽放红橙光晕（默认区分物理背层，拉高全库均顺畅可控）**。

1. **物理径向核复用（零改动）**：继续在固定降采样网格（长边 $\le 512\text{ px}$，`halation_size`）上使用既有 3 级圆对称高斯拟合径向指数核 $K(\rho) \propto e^{-\rho / r_{\text{hal}}}$（`HALATION_GAUSSIANS`，半径取胶片包 `halation_radius_um` 按画幅换算），保证点光源各向同性误差 `< 2%`、与 45 MP 分块渲染严格一致。
2. **高光软阈值 $\psi(v)$**（常数：$E_{\text{thr}} = 0.48$ 为零起晕阈值，高于 18% 中灰 `0.18` 与正常肤色 `0.35–0.45`；$w_{\text{knee}} = 0.35$ 为平滑拐点宽；$\beta_{\text{comp}} = 1.50$ 为数码截顶高光能量补偿系数）：
   $$q = \max(v - E_{\text{thr}},\; 0), \qquad \psi(v) = \begin{cases} 0, & v \le E_{\text{thr}} \\[6pt] \dfrac{q^3}{q^2 + w_{\text{knee}}^2}\left(1 + \beta_{\text{comp}}\,\dfrac{q}{q + 0.5}\right), & v > E_{\text{thr}} \end{cases}$$
   - 阈值以下恒为 0，阈值处 $C^2$（$\psi$、$\psi'$、$\psi''$ 都连续）；
   - 典型数值：$v = 0.65$（亮白墙）$\psi = 0.045$；$v = 1.00$（JPEG 截顶）$\psi = 0.632$；$v = 1.80$（RAW 高光恢复亮点）$\psi = 2.575$；
   - 阈值是绝对曝光（含 $2^{\text{exposure}}$）：负片过曝时中灰、肤色本身也会发光，但第 5 步只加溢出，它们所在的大面积区域颜色不变，只在与更暗处的交界向外溢晕，和真实胶片过曝时光晕变强一致。
3. **光晕源：每张照片算一次的“两组统计”**（新增，输入转换规格第 3.4 节 `halation_stats`）：
   - **为什么不在平均后的曝光上取阈值**：光晕网格一格是长边的 1/512（2400 万像素约 11.7 px、4500 万像素 16 px），亮点占不满大半格时先平均就过不了阈值。原稿那样取，JPEG 截顶的亮点直径 9 px 以内光晕为 0，RAW 4.0 的灯 4 px 以内为 0（审计第 1 条）；只在预览分辨率上逐像素取也不行：拖动中（1536×960）和松手后、预览和出图会各不相同。
   - **定义**：光晕网格（`halation_size(full_size)`）的每一格对应原图的一块，像素归属与边缘的小数权重和输入转换的面积平均完全相同（输入转换规格第 3.2 节）。在原图分辨率上，按输入转换同一套线性化与工作空间矩阵得到每个像素的工作空间 RGB $x$ 和亮度 $Y = 0.2627R + 0.6780G + 0.0593B$：
     - 阈值 $t = (Y_{\min} + Y_{\max})/2$（这一格里权重大于 0 的像素的最暗、最亮）；
     - 高组（$Y \ge t$）的加权占比 $f_{\text{hi}}$ 和加权平均颜色 $\bar{x}_{\text{hi}}$，低组的 $\bar{x}_{\text{lo}}$；$Y_{\max} - Y_{\min} \le 10^{-12}$ 时全格一组（$f_{\text{hi}} = 1$）；
     - 存成两张 `rgba32float`：$(\bar{x}_{\text{hi}}, f_{\text{hi}})$ 与 $(\bar{x}_{\text{lo}}, 0)$。
   - 只依赖照片，不随任何参数变；打开照片时和第一次输入转换一起算，整幅、100% 视口、降分辨率拖动（D-40 补充一已保证光晕网格同尺寸）与分块出图共用。GPU 上一次调度：每格一个工作组，先归约最暗最亮，再按阈值累加两组（同一块读两遍）。RAW 的 A 通道分母、8 位查表、浮点输入（`input_transform_float.wgsl`）都走输入转换已有的逐像素函数，不另写。
   - **每帧**（参数变了才算）：两组颜色各走一次 L1（含色温/色调、负片曝光、黑白镜头滤镜），取红层（黑白负片取那一层）线性曝光，
     $$S = f_{\text{hi}}\,\psi\big(E_R(\bar{x}_{\text{hi}})\big) + (1 - f_{\text{hi}})\,\psi\big(E_R(\bar{x}_{\text{lo}})\big)$$
     再经 `halation_blur` 得圆对称径向扩散低频图 $H$。
   - **实测**（一格 12 px ≈ 2400 万像素；3×3 格里随机落点 40 次，对“原图逐像素取 ψ 再平均”的 ψ 总量比例，最差 / 平均）：

     | 画面 | 原稿（先平均后取阈值） | 两组统计 |
     |---|---|---|
     | JPEG 截顶亮点 1.0，背景 0.02，直径 2 / 3 / 6 / 12 px | 0 / 0 / 0 / 0.05（平均） | 0.53–0.80 / 0.75–0.90 / 0.86–0.94 / 0.95–0.97 |
     | RAW 亮点 4.0，直径 3 / 6 px | 0 / 0.07（平均） | 0.67–0.90 / 0.92–0.96 |
     | 直边 1.0 / 0.2（随机角度） | 0.79 | 1.00 |
     | 格内渐变 0.3 → 1.0 | 0.30 | 0.91 |
     | 纹理亮区 0.4–0.9 / 0.7–1.0 | 0.43 / 0.96 | 0.90 / 0.99 |
     | 均匀 0.9 | 1.00 | 1.00 |

     每格只存“最暗 / 平均 / 最亮”三个数的更省做法在纹理和渐变上高估到 1.9–2.3 倍，不用。
   - **纯红光穿透物理**：仅红光（长波）能大量穿透上层乳剂到达片基背面反射；白路灯、太阳、暖灯与红色尾灯 $E_R$ 高，产生自然红橙热晕，而纯蓝冷光 $E_R \approx 0$ 不会凭空冒红晕。
   - **GPU 布局**：新入口 `halation_source`（放在 `negative.wgsl`，要用 L1 曝光表）读两张统计、写 `hal.out`，随后 `record_halation_blur` 以 `hal.out` 为输入和最终输出（三级高斯前两级不用它，已核对 `record_halation_blur`）。原来整幅模式从 `e_tex` 面积缩小（`downsample_area`，只给光晕用，随之删除）和 100% 视口/分块从缩小后的输入走 L1（`build_halation_map`）的两条路，都换成这一条。
4. **跨卷背层感知 + 全跨度增益映射（滑块 $h \in [0, 100]$，默认 $h_0 = 25$）**：
   - 从胶片包既有 `sp.halation_weight[0]` 计算相对物理背层反射因子（无需修改任何胶片包）：
     $$\rho_{\text{stock}} = \operatorname{clamp}\!\left(\frac{h_R}{0.04},\; 0.0,\; 1.0\right)$$
     （C-41 静物卷 $0.80\text{–}1.00$；E-6 反转片与黑白负片 $0.25$；VISION3 电影片与 Kodachrome 64 带 Remjet 为 $0.10$）。
   - 令 $u = h / 100 \in [0, 1]$，$u_0 = 0.25$，本卷默认档增益 $g_0 = 0.35 \cdot \rho_{\text{stock}}$，全库统一强光晕上限 $g_{\max} = 2.60$：
     $$g(u) = \begin{cases} g_0 \cdot \dfrac{u}{u_0}, & u \le u_0 \\[6pt] g_0 + (g_{\max} - g_0)\cdot \left(\dfrac{u - u_0}{1 - u_0}\right)^{1.35}, & u > u_0 \end{cases}$$
   - 行为核查：
     - `h = 0`：$g = 0$，完全跳过光晕统计后的 L1、模糊与叠加；
     - `h = 25`（默认）：C-41 静物卷 $g \approx 0.28\text{–}0.35$（逆光窗/车灯旁出现克制自然、肉眼可见的暖红晕），E-6/黑白 $g \approx 0.088$（轻柔微晕），VISION3 电影片 $g \approx 0.035$（忠于原厂 Remjet 防光晕层）；
     - `h = 50 ~ 100`：所有胶片（含 VISION3 500T）均平滑拉升至 $g \in [0.62, 2.60]$，可顺畅调出类似无 Remjet 电影卷（如 CineStill 800T）的饱满红橙光晕。
5. **只加溢出的反射叠回（`scatter_blend_c0`，取代现行能量守恒式和原稿的整片加法式）**：
   $$E'_k = E_{\text{scat},k} + g(u)\cdot c_{\text{ref},k}\cdot \max\!\big(H - \psi(E_{\text{scat},R}),\; 0\big)$$
   - 通道色比：彩色胶片 $c_{\text{ref}} = (1,\; h_G / h_R,\; h_B / h_R)$，取胶片包 `halation_weight` 的比（现有 34 款为 $(1,\; 0.19\text{–}0.25,\; 0)$：红感层主晕 + 绿感层少量溢出，蓝层为 0）；黑白负片 $(1, 1, 1)$，三通道逐位相同；
   - $H$ 是低频图在本像素的双线性采样，$\psi(E_{\text{scat},R})$ 是本像素（渲染分辨率）的值：亮点内部 $H < \psi$，不加，白芯保持白；亮点外面 $\psi = 0$，整份 $H$ 加上去，形成**白芯 → 暖橙内晕 → 深红外尾**；大面积均匀区 $H = \psi$，**严格不变**——和手册特性曲线一致（曲线是在大块均匀曝光上量的，已含光晕），也守住 D-35 原能量守恒式“均匀区不变”的性质；纹理亮区里比局部平均暗的像素略受光；
   - 不用原稿整片相加 $E + g\,c_{\text{ref}}\,H$ 的原因：均匀亮区会整片偏暖变亮。引擎实测（Portra 400 → Supra Endura，均匀色块对不加光晕的 ΔE00，默认 25 / 50 / 100）：JPEG 截顶的白 1.5 / 2.7 / 4.0，白墙 1.4 / 2.9 / 4.4，过曝 1 档的浅肤色 1.3 / 3.0 / 7.5；底片直扫到 2.3 / 5.5 / 12.6（审计第 2 条）；
   - 预览里小于一个预览像素的亮点，内部被平均后可能低于 $H$ 而带一点晕（白芯略暖），出图不会，可接受；
   - **缓存**：$H$ 只依赖 `(照片的光晕统计, 光晕网格尺寸, stock, frame, exposure, temperature, tint, bw_filter)`，**不含滑块值 `halation`**；拖动 `halation`（非 0 ↔ 非 0）时 `HalCacheKey` 命中，跳过统计后的 L1 与三级高斯，仅改写标量 `hal_gain = g(u) * c_ref`。整幅模式也用这份缓存（现在整幅模式每次都 `clear_global()` 后从头算，第 4.1 节改调度）。

> **注（施工验收实测微调条款）**：阶段 2 落地后，在真实 RAW 夜景/逆光样张（含远处小灯点）、人像（含过曝 1–2 档）、大面积白墙/阴天天空与 8 位 JPEG 样张上实拍目视验收 $E_{\text{thr}} = 0.48$、$g_0$ 系数 `0.35` 与 $g_{\max} = 2.60$。只加溢出后同一个 $g$ 看起来比原稿弱（不再整片相加），常量以实拍为准；$g(u)$ 在 $u_0$ 处一阶导不连续（背层弱的胶片过默认值后斜率跳约 10 倍：VISION3 在 20 / 25 / 30 为 0.028 / 0.035 / 0.101），调手感时一并评估，必要时换成 $C^1$ 曲线（例如 lg g 上的单调三次样条）。若在实图上观感偏弱或过冲，先与项目所有者确认常量微调后再最终锁定金样图与规格书数字。

---

### 3.3 统一对数影调核心：`contrast`、`highlights`、`shadows`（`PrintStage`，第 27.2 节）

定义在**亮正暗负**的相对对数曝光向量 $x = (x_R, x_G, x_B)$ 上（$x = 0$ 为中灰，$x > 0$ 为高光，$x < 0$ 为阴影）：

1. **系数换算（CPU 端预计算进 uniform）**：
   - $c = \text{contrast}/100,\; h = \text{highlights}/100,\; s = \text{shadows}/100$；
   - 反差倍率 $\gamma_p = 2^{0.65\,c} \in [0.637,\; 1.569]$；
   - 高光斜率增量 $\alpha_h = 2^{1.25\,h} - 1 \in [-0.580,\; +1.378]$；
   - 阴影斜率增量 $\alpha_s = 2^{-1.25\,s} - 1 \in [-0.580,\; +1.378]$。
2. **平滑膝部函数（全局 $C^2$ 光滑、严格单调）**：
   $$\phi_{s_0}(u) = u - s_0 \arctan\!\left(\frac{u}{s_0}\right), \qquad u \ge 0$$
   - 导数性质：$\phi_{s_0}(0) = \phi'_{s_0}(0) = \phi''_{s_0}(0) = 0$，且 $\phi'_{s_0}(u) = \frac{u^2}{u^2 + s_0^2} \in [0, 1)$；
   - 因 $\alpha_h > -1$ 且 $\alpha_s > -1$，沿中性灰轴的导数 $\gamma_p \cdot (1 + \alpha \cdot \phi'_{s_0}(|d|)) > 0$ 恒成立；非中性色每个通道对自己的偏导是 $\gamma_p(1 + w_k\,\alpha\,\phi') \ge 0.6\,\gamma_p$（$w_k \le 0.678$、$\alpha \ge -0.58$），**全域严格单调，绝不产生色调翻转或发灰起雾**。
3. **三通道影调映射 `tone_shape_3(x, γ_p, α_h, α_s, s_0)`**：
   $$x_k^{(1)} = \gamma_p \cdot x_k, \qquad d = 0.2627\,x_R^{(1)} + 0.6780\,x_G^{(1)} + 0.0593\,x_B^{(1)}$$
   $$\delta(d) = \begin{cases} +\alpha_h\,\phi_{s_0}(d), & d > 0 \quad(\text{高光}) \\ -\alpha_s\,\phi_{s_0}(-d), & d < 0 \quad(\text{阴影}) \\ 0, & d = 0 \end{cases}, \qquad x_{\text{out}, k} = x_k^{(1)} + \delta(d)$$
   - 高光/阴影对三层加**同一标量 $\delta(d)$**，等价于暗房按明度遮罩的纯中性加减光，不产生人为色相扭曲。
   - 路径 ①②④ 的 $x$ 本来就是对数量（印放 lg H′、净密度），$d$ 取它们的亮度加权平均；路径 ③ 的输入是线性透射光，$d$ 改由线性亮度定（见下表），两种定义在同一条路径里不混用。

**4 条路径的具体接入与膝部尺度**：

| 路径 | 接入位置 | 输入 $x$ 定义与膝部 $s_0$ | 还原与特例处理 |
|---|---|---|---|
| **① `print_stage`（光学相纸 / 2383）** | `print_exposure(c)` 后、`develop_paper` 前 | 建表期记录 $\lg H'_{\text{mid}} = \lg H'^0(c_{\text{mid}}) + b$（`auto_balance` 给中灰定的印放点：反射纸印成 0.18、2383 按 LAD）；因相纸曝光为暗正亮负，令 $x = \lg H'_{\text{mid}} - \lg H'$，$s_0 = 0.15\;\lg H'$ | $\lg H'_{\text{eff}} = \lg H'_{\text{mid}} - x_{\text{out}}$；全 0 时旁路逐位不变 |
| **② `direct_neg_scan`（底片直扫）** | `u + print_offsets` 后、Grade-2 S 曲线前 | `d_rel = (u + print_offsets) - deltas`（中灰处为 0，天然亮正暗负，单位同为净密度），$s_0 = 0.15$ | `d_eff = x_out + deltas`；CPU 按相同 `tone_shape_3` 映射片基 `d_base = u_zero - u_mid` 重算黑点补偿 `y_base_eff = s_curve(Γ, d_base_out + deltas)` 与 `inv_span_eff = 1/(1 - y_base_eff)`，确保未曝光片基 $c = 0$ 严格保持 `0.0` 纯黑；全 0 时旁路逐位不变 |
| **③ `reversal_scan`（反转片）** | `scan_rgb(scan_xyz(c))` 后、`reversal_shoulder`（`0.82`）前 | 线性透射光 `rgb`（5 款反转片正常曝光中灰的输出亮度都是 0.1800，支点 0.18 成立）：按通道 $x_k = \lg(\max(\text{rgb}_k, 10^{-6})/0.18)$，先施加反差 $x_k^{(1)} = \gamma_p x_k$，**$d$ 统一取** $\lg\big(Y(0.18\cdot10^{x^{(1)}})/0.18\big)$（输入的 $Y \le 0$ 时返回原值）；$\gamma_p = 1$ 时它就是 $\lg(Y(\text{rgb})/0.18)$，只调高光/阴影时可直接乘标量 $10^{\delta(d)}$，两种写法同一个 $d$，反差离开 0 时连续；膝部取 $s_{0,\text{rev}} = 0.35\;\lg$（约 1.16 档输出） | $\text{rgb}_{\text{out},k} = 0.18\cdot10^{x_k^{(1)} + \delta(d)}$（原 $\text{rgb}_k \le 0$ 的通道保持 `0`），随后再经 `reversal_shoulder` 滚降；拉低高光可把 $> 0.82$ 的亮部真实拉回细节；全 0 时旁路逐位不变 |
| **④ `bw_print_stage`（黑白相纸）** | `u = b + lg2·E_p - d` 后、`grade_lookup` 前 | 仅响应 `highlights` / `shadows`（$\gamma_p \equiv 1$），令 $x = -u$（亮正暗负；`u` 本就以中灰为 0），$s_0 = 0.15\;\lg H'$ | `u_eff = -x_out`；输出仍为 `vec3(rho)` 严格逐位灰度；全 0 时旁路逐位不变 |

> 路径 ③ 原稿在 $\gamma_p = 1$ 与 $\gamma_p \ne 1$ 时用两种 $d$（线性亮度的对数 / 对数的加权平均），纯红 (1, 0.01, 0.01) 上差 3.0 档，高光或阴影不为 0 时拨动反差画面会跳（审计第 5 条），上表已统一。

---

### 3.4 L5 后感知均匀色彩调节：`saturation` 与 `color_depth`（`PrintStage` 末尾，第 27.3 节）

**适用**：路径 ① / ② / ③（彩负光学、2383、底片直扫、反转片）；路径 ④（黑白）及 `saturation == 0 && color_depth == 0` 时完全旁路（`color_active = false`，逐位恒等）。

**依据**：Björn Ottosson (2020), *"A perceptual color space for image processing"*（Oklab）。

1. **常量矩阵**：
   - 将 Ottosson 公布的 $M_{1,\text{XYZ}}$ 乘以 `rgb_to_xyz(REC2020_PRIMARIES, D65)`，并对三行分别除以各自和，得到 `REC2020_TO_OKLAB_LMS`（线性 Rec.2020 灰阶 $(g, g, g)$ 精确映射至 $(g, g, g)$）及其精确逆矩阵 `OKLAB_LMS_TO_REC2020`；
   - 采用 Ottosson 公布的 $M_2$，但**把 a、b 两行各减去本行行和的三分之一，使行和为 0**（与公布值差 ≤ 1.3e-8），$M_2^{-1}$ 按调整后的 $M_2$ 求；两者固化为 Rust f64 常量与 WGSL f32 常量。原 $M_2$ 的 b 行和为 3.73e-8，灰在 Oklab 里 $b \ne 0$，色彩调节后三通道相对差 2.6e-7，过不了第 6.2 节的 1e-12；调整后实测 3.3e-15（审计第 7 条）。由此拖色彩/色彩深度对灰阶严格零漂移。
2. **正向 Oklab（兼容极暗轻微超域负分量）**：
   $$(l, m, s) = M_{\text{RGB}\to\text{LMS}} \cdot \text{rgb}, \qquad (l', m', s') = \text{scbrt}(l, m, s), \qquad (L, a, b) = M_2 \cdot (l', m', s')$$
   其中带符号立方根 $\text{scbrt}(v) = \text{sign}(v)|v|^{1/3}$（$v = 0$ 时直接返回 `0`，避免 WGSL `pow(0.0, 1.0/3.0)` 在部分后端产生 NaN）。
3. **色彩（`saturation`，$s_{\text{sat}} = \text{saturation}/100 \in [-1, +1]$）**：
   $$k_{\text{sat}} = \begin{cases} 1 + s_{\text{sat}}, & s_{\text{sat}} \le 0 \quad(\text{降至 } 0\times \text{ 灰度}) \\ 1 + 0.6\,s_{\text{sat}}, & s_{\text{sat}} > 0 \quad(\text{克制增至 } 1.6\times) \end{cases}, \qquad (a', b') = k_{\text{sat}} \cdot (a, b)$$
   - $k_{\text{sat}} > 1$ 时饱和色可能超出 Rec.2020（出现负分量），由显示编码与导出编码已有的负分量保亮度收域 `gamut_compress` 处理（显示编码规格第 3.0.1 节）。
4. **色彩深度（`color_depth`，$d_c = \text{color\_depth}/100 \in [0, 1]$，类富士 Color Chrome Effect）**：
   $$C' = \sqrt{a'^2 + b'^2}, \qquad w(C') = \frac{C'^3}{C'^3 + C_0^3} \quad (C_0 = 0.18)$$
   $$m = 2^{-0.4 \cdot d_c \cdot w(C')}, \qquad (L'', a'', b'') = m \cdot (L, a', b')$$
   - $C' = 0$（中性灰、哑光纸面眩光基底）处 $w = w' = w'' = 0$，**严格不变**；
   - 肤色：ColorChecker 浅肤 / 深肤的 Oklab 彩度 0.060 / 0.050，拉满 100 仅压深 0.044 / 0.025 档；偏暖晒黑的肤色约 0.095，压 0.15 档——**人像肤色零脏感**；
   - 浓郁色：ColorChecker 红色块（彩度 0.157）压 0.48 档，彩度 0.20–0.26 的浓郁红花、绿叶压 0.69–0.90 档，拉出厚实减色法正片层次；
   - **典型蓝天彩度只有约 0.06**（ColorChecker 蓝天 0.061，压 0.045 档），几乎不受影响。要像富士 Color Chrome Effect (Blue) 那样压天空，$C_0$ 在阶段 2 拿真照片再调（属施工验收实测微调条款）；
   - 在 Oklab 内等比缩放 $(L, a', b')$ 等价于在线性光乘以标量 $m^3 \in (0, 1]$，**保持色相与纯度且数学上绝不溢出色域**。
5. **逆 Oklab**：
   $$(l'', m'', s'') = M_2^{-1} \cdot (L'', a'', b''), \qquad \text{rgb}_{\text{out}} = M_{\text{RGB}\to\text{LMS}}^{-1} \cdot (l''^3, m''^3, s''^3)$$

---

## 4. 引擎、着色器、缓存与开发工具改造清单

### 4.1 核心引擎（`crates/spektrum-core`）

| 文件 | 具体改造内容 |
|---|---|
| `src/edit/mod.rs` & `param.rs` | ① `EditState` 新增 `tone: Tone`（5 项默认 `0.0`）；② `Film` 新增 `temperature`、`tint`（默认 `0.0`），移除 `light`、`dir`，`halation` 默认改为 `25.0`；③ `param.rs` 新增 `WB`（`−100..=100`）、`TONE`（`−100..=100`）、`COLOR_DEPTH`（`0..=100`）、`HALATION`（`0..=100`，默认 `25.0`），`EFFECT` 改名 `GRAIN`（`0.00..=2.00`，只剩颗粒用；引擎常量 `EFFECT_LIMIT` 不变）；④ 更新 `EditState::validate`。 |
| `src/edit/file.rs` & `tests.rs` | `FORMAT_VERSION` 升至 **`9`**；实现 `migrate_8_to_9`（静默移除旧 `light` / `dir`，旧 `halation` 倍率 `×25` 换算至 `[0, 100]`）；补齐 v1–v8 历史迁移测试与 `FORMAT_9_SAMPLE` 逐字比对测试。 |
| `src/pipeline/mod.rs` | `StageCacheKey::Film` 移除 `light` 与 `dir_bits`，新增 `temperature_bits: u64`、`tint_bits: u64`（`halation_bits` 保留）；`Stage::prepare_global` 的说明改为“所有模式都调用，交光晕统计”。 |
| `src/input_transform/`（`input_transform.wgsl`、`input_transform_float.wgsl`、`gpu.rs`、`reference.rs`、`tests.rs`） | 新增光晕源统计入口 `halation_stats`（规格 v7 第 3.4 节）：f64 参考、GPU（每格一个工作组，两遍归约）、对参考的误差测试，复用已有的逐像素线性化与矩阵；现有 `transform` / `transform_region` 的输出与 16 张输入/显示/导出金样图逐字节不变。 |
| `src/input_transform/camera.rs` | 暴露（`pub(crate)`）按 mired 插值普朗克点、斜率与等温线法向的 Robertson 辅助函数，直接复用现有 `ROBERTSON` 表。 |
| `src/schedule/scheduler.rs` | 打开照片后按光晕网格尺寸建光晕统计（缓存位置与现在的 `hal_input` 相同，随换照片与 `release_caches` 清空；`hal_input` 不再需要，删除）；整幅、100% 视口、分块都经 `ensure_global_context` → `prepare_global` 交给负片环节；去掉整幅模式每帧的 `clear_global()`（`scheduler.rs:477–478`）。 |
| `src/film/scene_light.rs` & `mod.rs` | **删除 `scene_light.rs`** 及 `SceneLight` 全部公开导出。 |
| `src/film/model.rs` & `bw.rs` | ① `ExposureTables` 简化为单标定光源曝光表（去除 5 光源 `OnceLock` 数组与 `scene_illumination` 错配逻辑，保留胶片包自身 `illuminant` 标定）；② `OpticalPrint` 新增 `mid_log_h: [f64; 3]`（建表期即 `printed_mid + balance`）。 |
| `src/film/spatial.rs` & `spatial.wgsl` | 新增 `halation_source(v)`（ψ）与跨卷增益映射 `halation_gain(halation_ui, halation_weight_r)`；删除只给光晕用的 `downsample_area` / `downsample_area_rgb`。 |
| `src/film/reference.rs` | ① `FilmParams` 移除 `light`、`dir`，新增 7 项参数并更新 `halation` 默认 `25.0`；`spektrum-digitize` 与引擎单测要做无 DIR 对照，DIR 开关做成 `pub` + `#[doc(hidden)]`（`pub(crate)` 跨 crate 用不了），正式链路恒定 `1.0`；② 实现 `white_balance_matrix(temp, tint)`（第 3.1 节）、两组统计的光晕源与只加溢出叠回、`tone_shape_3` / `tone_shape_1`、`reversal_tone`（统一 $d$）、`oklab_color_adjust`（调整后的 $M_2$）；③ `trace_negative_image` 改为接收光晕统计（测试里传入像素即原图时由它按同一定义自算）；④ 接入全部 4 条路径与单像素 `trace`。 |
| `src/film/negative.wgsl` & `probe_negative.wgsl` | ① `NegativeParams` 新增 `wb_rows: array<vec4<f32>, 3>`（`wb_rows[0].w > 0.5` 旁路开关）；② `l1_linear` 与探针条件应用 `apply_wb(x)`；③ 新入口 `halation_source`（读两张统计 → L1 → ψ → `hal.out`）；④ `scatter_blend_c0` 改为 `e = e + params.hal_weight.xyz * max(hal - psi(e.x), 0.0)`（`.xyz` 存 `g(u) * c_ref`）；⑤ `develop` 固定按 `1.0` 运行 DIR（不再读用户 `dir` 滑块，探针仍可校验）。 |
| `src/film/print.wgsl` & `probe_print.wgsl` | `PrintParams` 扩展 3 个 `vec4`（`tone_mid`、`tone_hs`、`tone_flags`，共 192 B）；实现 `tone_shape_3`、`tone_shape_1`、`reversal_tone`、`apply_oklab_color`，接入 4 条路径并补齐探针。 |
| `src/film/gpu.rs` | ① 同步更新 `NEGATIVE_PARAMS_SIZE`（176 → 224 B）/ `PRINT_PARAMS_SIZE`（144 → 192 B）；② **`HalCacheKey` 移除 `light`、新增 `temperature_bits` / `tint_bits` 与照片代号**（保留 `bw_filter`，不含 `halation` 值本身）；③ 光晕图在所有模式都由 `halation_source` + `record_halation_blur` 算（`hal.out → blur → hal.out` 或外部缓存纹理），删去 `apply_region` 里从 `e_tex` 缩小的分支与 `build_halation_map` 的 L1 分支；④ `print_params_bytes` 填充 4 条路径新参数（含底片直扫动态黑点补偿）。 |
| `src/film/tests/`、`src/chain/tests.rs`、`src/schedule/tests.rs` | 清理 `SceneLight` 测试，补充第 6.2 节的全部新测试与 GPU 逐级对比，并刷新 16 张受光晕优化影响的胶片金样图。 |

### 4.2 开发校验工具（`crates/spektrum-digitize`）

- `src/chain/light.rs` 删除，`src/chain/bw.rs` 的 `bw_scene_light` 删除（`data/validation/chain.toml` 重新生成）；
- 用到 `FilmParams.dir` / `light` 的地方同步改：`src/chain/mtf.rs`（`engine_mtf` 用标准 DIR）、`src/chain/grain.rs` 与 `src/chain/mod.rs` 的 `direct_scan_shadow_grain`（原来显式 `dir: 0.0`，改用第 4.1 节的 `#[doc(hidden)]` DIR 开关）、`src/chain/samples.rs`、`src/chain/bw.rs`（`develop_uniform_patch` 的 DIR 参数）。

> **移动端（D-38）边界核查**：零新增第三方依赖，`EditState` v9 迁移与全部新参数元规格共享于 `spektrum-core`，光晕统计随 `release_caches` 释放，`trim_caches` 机制不变，同步验证 `aarch64-apple-ios` 编译；iOS 的浮点输入走 `input_transform_float.wgsl` 的统计入口。

---

## 5. 桌面端与 Web 端界面、交互及配方同步方案

桌面端（`crates/spektrum-desktop`）与 Web 端（`crates/spektrum-web-render` + `web/`）严格保持**同一套参数顺序、刻度范围、视觉微渐变语义与双语文案**，遵循 [docs/design/desktop-ui.md](design/desktop-ui.md)。

### 5.1 右侧「参数工坊」统一排布（按修图高频优先，4 种模式）

1. **预设**（顶置，不变）：
   - 应用预设与剪贴板粘贴（`⌘⇧C` / `⌘⇧V`）完整套用 `temperature`、`tint`、`halation`、`grain`、`tone.*` 与 `print.*`；仍仅将 `film.exposure` 作为每张照片的独立保留项（「包含负片曝光」勾选时才覆盖）。
2. **负片 / 正片 / 黑白负片**：
   - `画幅`（`S16 / 半格 / 135 / 645·66 / 67 / 69`）
   - *(仅黑白负片)* `镜头滤镜`（`无 / 黄 / 橙 / 红 / 绿`）
   - `曝光`（负片曝光 / 正片曝光，附「自动测光」微按钮）
   - **`色温`**（`−100 ~ +100`，冷蓝—暖琥珀低饱和微渐变轨道，两端标「冷 / 暖」，**黑白模式隐藏**）
   - **`色调`**（`−100 ~ +100`，偏绿—偏品低饱和微渐变轨道，两端标「偏绿 / 偏品」，**黑白模式隐藏**）
   - **`光晕`**（`0 ~ 100`，默认 `25`，悬停提示说明：暗部与肤色零发雾、大片亮处不变色，只在强高光/夜景亮点周围呈现胶片红橙光晕，黑白为单色光晕）
   - `颗粒`（`0.00 ~ 2.00`，默认 `1.00`）
   - *（彻底移除：「场景光源」、「边缘与色彩 (DIR)」与黑白「边缘（邻接效应）」）*
3. **影调与色彩**（新增平铺分组，**位于负片与印放之间**，命中负片缓存）：
   - 彩色负片（光学 / 2383 / 底片直扫）与彩色正片（反转片）：
     1. **`反差`**（`−100 ~ +100`，柔—硬）
     2. **`高光`**（`−100 ~ +100`，左暗右亮：压低—提亮）
     3. **`阴影`**（`−100 ~ +100`，左暗右亮：压暗—提亮）
     4. **`色彩`**（`−100 ~ +100`，减淡—浓郁）
     5. **`色彩深度`**（`0 ~ 100`，悬停说明：仅压深高饱和区域密度，保留中性灰与肤色）
   - 黑白负片：
     1. **`高光`**（`−100 ~ +100`，压低—提亮）
     2. **`阴影`**（`−100 ~ +100`，压暗—提亮）
4. **印放**（纯物理暗房进阶区，维持现状不变，置于「影调与色彩」之下）：
   - 彩色负片（光学相纸）：`纸面` → `印放曝光`（亮—暗）→ `滤色（CC）`（青 / 品 / 黄）
   - 彩色负片（2383 / 底片直扫）：`印放曝光`（亮—暗）→ `滤色（CC）`（青 / 品 / 黄）
   - 黑白负片：`纸面` → `印放曝光`（亮—暗）→ `反差号数`（00–5，软—硬）
   - 彩色正片（反转片）：维持 D-39 收起卡片与「正片直扫」说明

### 5.2 桌面端（`crates/spektrum-desktop`）改造要点

- `src/theme.rs`：新增色温（冷蓝—暖琥珀）与色调（偏绿—偏品）低饱和轨道微渐变令牌（兼顾浅色与深色主题对比度）；
- `src/editor/param.rs` & `src/editor/mod.rs`：
  - `Param` 枚举（在 `mod.rs`）移除 `Dir`，新增 7 个变体（`Temperature`、`Tint`、`Contrast`、`Highlights`、`Shadows`、`Saturation`、`ColorDepth`）；`Halation` 切换至 `HALATION` 规格，`Grain` 切换至 `GRAIN`；
  - 移除 `scene-light` `PillSwitch`、`on_light` 回调、`light_text` 与相关菜单/状态逻辑；
  - 按「预设 → 负片 → 影调与色彩 → 印放」重组右侧面板；
  - 「全部复位」归零新增 7 项、`halation` 归 `25`、`grain` 归 `1.0` 且保留测光基准曝光；按住 `\` 原图对比仅匹配 `film.exposure`；左侧实时缩略图自动同步新参数；
- `locales/app.yml`：删除 `inspector` 下的 `light`、`light_tooltip`、`light_matched_label`、`light_matched_value`、`light_matched`、`light_d55`、`light_d65`、`light_3200_label`、`light_3200`、`light_a`（以及其余以 `light_` 开头的场景光源键）、`dir`、`dir_strength`、`dir_tooltip`、`bw_adjacency`、`bw_adjacency_strength`（**不要按 `inspector.dir*` 通配**：会连 `direct_neg_scan*`、`direct_scan_badge` 一起删）；补齐新参数标签、读屏全称、两端方向标注与悬停解释，通过 `src/locale/tests.rs` 完整性校验。

### 5.3 Web 端（`crates/spektrum-web-render` + `web/`）改造要点

- `crates/spektrum-web-render/src/protocol.rs`、`web.rs`、`golden.rs`：
  - 导出完整 `ParamSpecs`（`negativeExposure`、`wb`、`halation`、`grain`、`tone`、`colorDepth`、`printExposure`、`filter`、`grade`；原 `effect` 去掉），适配 `EditState format = 9` 与新版光晕金样图校验；
- `web/src/engine/types.ts` & `web/src/App.tsx`：
  - 同步 `EditState`、`ParamSpecs` 与参数派发路径（移除 `film.light`、`film.dir`，新增 7 项，更新默认 `halation = 25`）；
- `web/src/components/inspector/InspectorPane.tsx` & `ParamControl.tsx`、`web/src/utils/format.ts`：
  - 与桌面端 100% 对齐：删除场景光源（含 `format.ts` 第 98–115 行的选项文字）与 DIR 控件，光晕切为 `0–100`，按「预设 → 负片 → 影调与色彩 → 印放」排布，支持色温/色调微渐变轨道；
- `web/src/utils/recipeHash.ts`（URL 配方按版本区分；现有链接都带 `v: 1`，解码时不是 1 就丢弃）：
  - 新链接写 `v: 2`，新增 `tp`（temperature）、`tt`（tint）、`ct`（contrast）、`hl`（highlights）、`sh`（shadows）、`sa`（saturation）、`cd`（color_depth）短键；
  - **`v === 1` 的旧链接**：丢弃 `l`（light）与 `d`（dir），`h`（倍率制）按 `(h * 25).clamp(0, 100)` 换算，没有 `h` 时取 `25`；`v === 2` 走新规则；其余版本仍返回 `null`；
  - 链接只存非默认值，TS 里那份 `DEFAULT_EDIT_STATE` 按版本各留一份（第 1 版：`halation = 1`、带 `light` / `dir`；第 2 版：`halation = 25`、新增 7 项为 0）；
- `web/locales/web.yml`、`web/src/pages/StockDetailPage.tsx` 与 68 个胶片 SEO 静态页脚本（`web/scripts/`）：
  - `StockDetailPage.tsx` 第 148 行不再推 `stock_feature_scene_light`，词条删除，改为新版基础调参与高光物理光晕说明；重新生成 `web/src/i18n/generated.ts`，确保桌面与 Web 语义一致。

---

## 6. 施工顺序与验收门禁

### 6.1 分步实施计划

1. **阶段 1 · 书面规格与决策落档**：
   - 更新 `docs/specs/film-model.md`：删除第 4.5 节场景光源，改写第 3.4 节（白平衡改为输入转换之后的相对色适应，第 3.1 节的取舍与已知的不足），删去第 18.3 节场景光源校验，修订第 19.2 节（两组统计、ψ、只加溢出、跨卷增益），更新第 19.3 / 24.2 节 DIR 恒定 `1.0` 说明，更新第 7 节性能账，新增第 27 节 7 项基础参数公式与精度表；
   - 更新 `docs/specs/input-transform.md`（升 v7，新增第 3.4 节 `halation_stats`）与 `docs/specs/film-data.md`（新增第 5.7 节 `EditState format = 9` 及 `migrate_8_to_9` 规则）；
   - 更新 `docs/decisions.md`（新增 **`D-43`**，标注**修订** `D-29`（推翻“不做白平衡滑块”及其补充里的“RAW 白平衡滑块仍不做”）、修订 `D-28` 补充、修订 `D-35`（光晕不再用能量守恒式，改为只加溢出）、补充 `D-39` / `D-42`）、`docs/product/requirements.md`（修订 `SIM-03` / `SIM-04` / `WEB-03`）、`docs/architecture.md`（同步 `EditState` v9、光晕统计与面板排布）、`docs/design/desktop-ui.md`（第 52–54 行参数栏的场景光源、DIR、黑白邻接效应与新分组）、`docs/web-plan.md`（`format = 8`、场景光源 5 档等处）、`AGENTS.md`（目录表 `film` 一栏的“场景光源”）。
2. **阶段 2 · `spektrum-core` 引擎、新光晕目视核验与 `spektrum-digitize` 收口**：
   - 落地 `edit` v9 + `migrate_8_to_9`、删除 `SceneLight`、下沉 `DIR` 恒定 `1.0`、输入转换的 `halation_stats`、调度改为所有模式共用光晕统计与光晕图缓存、新光晕与 7 项新参数的 f64 参考 + WGSL + GPU 管线 + 探针；
   - 使用真实 RAW（逆光/夜景含远处小灯点/人像含过曝 1–2 档）、大面积白墙或阴天天空与 8 位 JPEG 实测验证新光晕常量（默认克制、拉高明显、肤色零发雾、大片亮处不变色、VISION3 500T 默认干净且可拉出明显红晕）以及色彩深度的 $C_0$；对照图按 `bench-out/` 惯例给项目所有者看，确认后按 `QA-04` 执行 `cargo update-golden` 仅刷新受影响的 16 张胶片金样图并重跑 `spektrum-digitize chain-check` 更新 `data/validation/chain.toml`；
   - 双后端（macOS Metal + Linux Docker lavapipe）逐级探针与全量单测全绿。
3. **阶段 3 · 桌面端（`spektrum-desktop`）与 Web 端（`spektrum-web-render` + `web/`）同步落地**：
   - 桌面端：完成 `theme.rs` 微渐变令牌、`editor/param.rs`、`editor/mod.rs` 新排布与 `locales/app.yml` 双语；
   - Web 端：完成 `spektrum-web-render` WASM 协议适配、`web/` 面板/类型/URL 配方 v1 → v2 兼容/双语/SEO 静态页构建与验证；
   - 端到端核查预设保存/加载、v1–v8 历史文件迁移、剪贴板粘贴、撤销重做、100% 缩放拖动色温/光晕无接缝、黑白逐位灰度输出。
4. **阶段 4 · 性能基准、跨平台合规检查与自动提交**：
   - 跑全套提交前门禁 + M1 Pro 预览基准测试（`--target print`、`--target negative` 与 `--target pan`），另记打开 2400 万 / 4500 万像素照片时光晕统计的耗时，归档至 `docs/measurements/`；
   - 更新本方案文档状态与 `docs/roadmap.md`，自动提交到本地 `main`。
   - **2026-12-01 完成**：门禁与基准结果见 `docs/measurements/2026-12-01-basic-adjustments-macos.md`；桌面基准另加了拖色温、拖光晕、拖高光三个目标（`--target temperature|halation|tone`）。

### 6.2 精度阈值与测试验收矩阵

| 验证维度 | 测试覆盖与通过标准 |
|---|---|
| **金样图管理（QA-04）** | ① 16 张输入/显示/导出金样图**逐字节零回归**（含新增 `halation_stats` 入口后）；② 16 张胶片金样图因光晕优化经实图验收后有意刷新（`cargo update-golden`），并在提交说明注明变更原因；③ 新增 7 项在全 `0` 默认值下对新光晕基准输出**逐位恒等**；④ 清理 `scene_light` 后其余全部 `chain-check` 校验全绿。 |
| **白平衡** | ① `white_balance_matrix(0, 0)` 与单位阵差 `< 1e-14`，非零时中灰光度亮度 $Y$ 误差 `< 1e-12`；② `+temp` 暖（R↑ B↓）、`+tint` 品（G↓）；③ 对称：`temperature = +t` 与 `−t` 的矩阵乘积与单位阵只差一个标量（`< 1e-12`），Portra 400 中灰 R − B 在 `±100` 处的绝对值相差不超过 15%；④ 覆盖：Portra 400 在 `temperature ≤ +100` 内达到日光卷 3200 K 的偏色（R − B ≥ 0.506 lg），500T 在 `≥ −100` 内达到 D55 的偏色（≤ −0.504 lg）。 |
| **光晕** | ① **平场不变**：任意均匀色块（含截顶白 1.0、0.9、过曝 2 档的肤色与中灰）在任意 `halation` 下 f64 输出与 `halation = 0` 相同（`< 1e-12`），GPU 在实现误差内；② **小亮点保留**：24 MP 尺度上直径 3 / 6 / 12 px 的截顶亮点（背景 0.02，随机落点），光晕统计得到的 ψ 总量对“原图逐像素取 ψ 再平均”不低于 0.62 / 0.80 / 0.90（3 px 原定 0.65，实现后稠密扫描最差 0.627，2026-12-01 项目所有者定改 0.62；模拟的最差值 0.75 / 0.86 / 0.95 偏乐观，实测见胶片模型规格第 19.2 节），直边、渐变、纹理亮区在 0.85–1.10 之间；③ 光晕统计 GPU 对 f64 参考的相对误差 `< 1e-5`（有像素贴着分组阈值的格子只比合起来的平均颜色，输入转换规格第 7 节），与输入转换的面积平均像素归属一致；④ 发射源在 $E \le 0.48$ 处严格为 `0`，`h = 0` 时完全关闭，`h = 25` 时 VISION3 极弱而 C-41 克制可见，`h = 75~100` 时 VISION3 与 C-41 均明显出红橙晕，黑白模式严格 `R = G = B`。 |
| **影调与色彩** | ① `tone_shape` 全域严格单调、中灰零偏移且 $C^2$ 光滑；② 反转片路径连续：高光、阴影非零时，反差 `±1` 对 `0` 的输出差随反差趋于 0（饱和红、天蓝、肤色三色块）；③ Oklab（调整后的 $M_2$）中性灰经任意 `saturation` / `color_depth` 严格保持 `R = G = B`（`< 1e-12`），浅肤色压深 `< 0.05` 档、色彩深度零溢色；④ 黑白模式在任意非零色彩参数 + 非零高光/阴影/光晕下严格逐位 `R = G = B`。 |
| **GPU vs f64 逐级对比（QA-01 / QA-02）** | 4 条路径各自构造极端非零组合（含新光晕高值如 `halation = 80` + 7 项非零组合），GPU 对 f64 参考全链误差 **≤ 1 个 10 位码值**（目标实测 `< 0.05` 码值），覆盖 Metal 与 Linux lavapipe 双后端。 |
| **缓存、分块零接缝与旧版迁移（D-15 / D-21）** | ① 拖 `[tone]` 5 项时 `Pipeline::cache_hits` 递增（100% 命中 `NegativeStage` 缓存）；② 拖 `halation`（非 0 之间）时整幅模式与 100% 视口 / 分块都命中 `HalCacheKey`（不重算统计后的 L1 与光晕卷积）；③ 拖 `temperature` / `tint` 时 `StageCacheKey::Film` 与 `HalCacheKey` 正确失效重算，光晕统计不重建；整幅、100% 局部视口、降分辨率拖动与 `render_tiled` 分块用同一张光晕图，拼接零接缝（≤ 0.1%）；④ `EditState` v1–v8 历史样本（含 `light`、`dir` 与旧倍率 `halation`）无损迁移至 v9、`FORMAT_9_SAMPLE` 逐字通过；Web `recipeHash`：`v: 1` 旧链接（含 `l`、`d`、`h`）按旧规则解出且通过引擎 `validateState`，`v: 2` 往返一致。 |
| **工具链、Web 端与许可门禁** | `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features`（Metal + Docker lavapipe）、`cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings`、双 `cargo deny`、以及 `web/` 类型检查/单测/静态预渲染构建全部通过。 |
| **性能验收（D-40 / PERF-01 / PERF-03）** | **门禁**：M1 Pro 2560×1600 `--bench` 拖负片/色温/光晕与拖印放/影调，引擎 p95 ≤ 14 ms、预览链路 p95 ≤ 16 ms（60 Hz 硬底线）；45 MP 分块出图 `≤ 2 s`；内存零泄漏。**只记录**：120 Hz 加分线（引擎约 7 ms、预览链路 p95 ≤ 8 ms）的实测，以及打开 2400 万 / 4500 万像素照片时光晕统计的耗时。 |
