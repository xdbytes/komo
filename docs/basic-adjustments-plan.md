# 基础调参扩展与既有参数重构（方案 B+ · 调参体系定稿）专项开发方案

> 状态：**全部决策已由项目所有者拍板确认（2026-11-30，基于 `HEAD a8bff19` 引擎与 Web 端现状），就绪待开工**。
>
> 对应[产品需求](product/requirements.md) `SIM-03` / `SIM-04` / `UX-01` / `UX-03` / `UX-04` / `UX-05` / `UX-06` / `UX-07` / `UX-08` / `WEB-01`–`WEB-05` / `QA-01`–`QA-04` / `PERF-01`–`PERF-03`，以及[决定记录](decisions.md) `D-04`、`D-05`、`D-13`、`D-15`、`D-16`、`D-21`、`D-22`、`D-24`、`D-28`、`D-29`、`D-35`、`D-37`、`D-38`、`D-39`、`D-40`、`D-41`、`D-42`（开工时将本方案正式落记为 **`D-43`**，并标注扩展 `D-29`、修订 `D-28` 补充、修订 `D-35`、补充 `D-39` 与 `D-42`）。
>
> **致后续执行会话的工作 Agent**：开工前须读完 [AGENTS.md](../AGENTS.md)、本文件及 `docs/specs/film-model.md` / `docs/specs/film-data.md`；严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + 探针逐级对比 → 双后端 Metal / lavapipe 验证 → `aarch64-apple-ios` 与双 `cargo deny` 检查 → 桌面预览基准测试 + Web 端构建与单测**）。因本专项包含「光晕高光软阈值补偿升级（有意提升画质）」，须按 `QA-04` 仅刷新受影响的胶片金样图并在提交说明中写明原因；其余 16 张输入/显示/导出金样图须逐字节零回归。

---

## 1. 背景、目标与已拍板决策

### 1.1 背景与目标

经过 M4–M5、胶片库扩容（[D-39](decisions.md#d-39-引擎扩展支持彩色正片反转片黑白胶片相纸与胶片库扩容)）、成片质量四阶段升级（[D-41](decisions.md#d-41-成片质量与美观性四阶段优化升级总方案)）及 Web 端开源暗房落地（[D-42](decisions.md#d-42-web-端完整开源架构双-worker-隔离强-seo-静态站点与-w0-验证闸门)）后，Spektrum 已拥有 34 款经三层校验的胶片/介质、4 条完备渲染路径与桌面/Web 双端暗房。结合真实修图体验审视，现有参数体系存在两类核心短板：

1. **缺少常用基础影调与色彩抓手**：缺少连续直觉的入片前**色温 / 色调**、大光比**反差 / 高光 / 阴影**，以及独立于化学耦合之外的**色彩 / 色彩深度**调节；
2. **部分既有参数与新体系重叠或体验不佳**：
   - 离散 5 档**场景光源（`SceneLight`）**方向反直觉、粒度粗糙，被入片前连续白平衡全面覆盖；
   - **边缘与色彩（`DIR`）**对普通用户晦涩，在常规预览下边缘变化微弱、色彩部分又与新增「色彩 / 色彩深度」界面定位重叠；
   - **光晕（`Halation`）**因数码照片高光截顶（JPEG 截顶 `1.0`、RAW 满井削顶）+ 电影片/反转片防光晕权重极保守（VISION3 仅 `0.4%`）+ 纯线性混合，导致拖动几乎不可见。

本专项的目标是在**克制、精简、不破坏物理光谱内核与 60 Hz 硬底线 / 120 Hz 加分项性能**的前提下，一次性完成「**新增 7 项基础参数 + 删除场景光源 + DIR 转入后台恒定物理运行 + 光晕专项优化 + 桌面与 Web 双端同步升级**」。

### 1.2 项目所有者已拍板的全部关键决策（2026-11-27 & 2026-11-30）

| 序号 | 决策项 | 已定方案 | 涉及既有决定 |
|---|---|---|---|
| 1 | 新增基础参数（7 项） | 入片前 2 项：**色温 (`temperature`)**、**色调 (`tint`)**；后段影调与色彩 5 项：**反差 (`contrast`)**、**高光 (`highlights`)**、**阴影 (`shadows`)**、**色彩 (`saturation`)**、**色彩深度 (`color_depth`)** | 扩展 `D-29` / `SIM-03` |
| 2 | 删除「场景光源」 | 彻底删除 `SceneLight`（引擎仅保留每款胶片包自身的 `illuminant` 标定光源，删除 5 光源曝光表与界面入口），由连续入片前 `色温 / 色调` 全面替代 | 修订 `D-28` 补充、`D-29` 补充 |
| 3 | 「边缘与色彩 (DIR)」下沉为纯后台物理模拟 | 引擎底层**恒定按物理标称 `1.0` 运行**（完整保留非线性竞争释放、MTF 边缘锐化、不对称层间色彩增强、富士第 4 青感层与黑白邻接效应）；从存档 `EditState` 及桌面/Web 界面**彻底移除 DIR 与黑白「边缘（邻接效应）」滑块** | 修订 `D-35` / `SIM-03` |
| 4 | 「光晕」专项优化（算法 + 跨卷响应用法 + 刻度） | ① 算法升级为**高光软阈值补偿 + 物理圆对称径向指数扩散**（暗部、中灰与正常肤色严格零发雾，针对数码截顶高光/强逆光/夜景亮点自然绽放红橙光晕，黑白为单色光晕）；② **默认档区分物理背层**（VISION3 Remjet 默认极弱、E-6/黑白轻柔、C-41 适中），但**手动拉高滑块时全库所有胶片都能顺畅拉出明显光晕**（不被 Remjet `0.4%` 锁死）；③ 刻度由 `0.00–2.00` 改为直观的 **`0 ~ 100` 整数刻度（默认 `25`）** | 修订 `D-35` / `SIM-04` |
| 5 | 「印放曝光」与「印放滤色（青/品/黄）」 | **完整保留不变**（保留暗房「亮—暗」方向、CMY CC 滤色与“过曝底片 + 印放压暗”及暗房风格偏色能力），位于右侧下方纯物理「印放」分组 | 维持 `D-28` / `D-29` |
| 6 | 彩色正片（反转片）开放范围 | **开放全部新增 7 项**（`色温 / 色调` 走 L1 入片前，`反差 / 高光 / 阴影 / 色彩 / 色彩深度` 在「影调与色彩」节生效）；右侧「印放」节维持收起提示 | 补充 `D-39` 第 4 条 |
| 7 | 黑白负片开放范围 | 新增项**仅开放 `高光` 与 `阴影`**（作用在黑白相纸曝光轴 `u`，严格逐位 `R = G = B`）；`反差` 仍由物理 00–5 号 `bw_grade` 承担，`色温 / 色调 / 色彩 / 色彩深度` 隐藏且忽略（原值保留，切回彩色无损恢复）；光晕保留单色输出 | 协调 `D-39` 阶段 3 |
| 8 | 存档结构与旧版迁移（`format = 9`） | `EditState` 升至 **`format = 9`**：`[film]` 新增 `temperature`、`tint`，移除 `light`、`dir`，`halation` 改为 `0–100`（默认 `25`）；新开 **`[tone]`** 节放 5 项影调色彩；读取 `format = 1..=8` 旧文件时通过 `migrate_8_to_9` **静默移除旧 `light` / `dir`** 并将旧 `halation` 倍率按 `×25` 换算至 `[0, 100]` | 扩展 `docs/architecture.md` 第 3 节 |
| 9 | 面板分组顺序与交互约定 | 按**修图高频优先**排布：**预设 → 负片/正片/黑白负片（含曝光/色温/色调/光晕/颗粒）→ 影调与色彩 → 印放**；`高光 / 阴影` 左暗右亮；预设与剪贴板默认应用全部新参数（仅保留各自 `film.exposure`）；「全部复位」恢复默认值并保留测光基准曝光；按住 `\` 原图对比仍只匹配负片曝光 | 延续 `D-37` |
| 10 | 金样图刷新与双端同步范围 | 因光晕优化属有意改善画质，按 `QA-04` **刷新受影响的 16 张胶片金样图**（其余 16 张输入/显示/导出金样图零变化）；**同步更新桌面端（`spektrum-desktop`）与 Web 端（`spektrum-web-render` + `web/` 面板、URL Hash 配方与双语/SEO 文案）** | 遵循 `QA-04`、补充 `D-42` |

### 1.3 架构、精度、性能与合规红线

1. **零新增查找表重建、零额外显存、零额外 `Stage::halo`**：
   - 新增 7 项均为严格逐像素解析运算，不重建任何查找表，不改变 `Stage::halo`；
   - 新光晕的高光发射源提取在现有 ≤ 512 px 网格上复用 `hal.out` 作为中转（零新增纹理分配，计算耗时 `< 0.03 ms`），与 100% 局部视口及 45 MP 分块导出（`render_tiled`）100% 共享定义、零接缝（[D-15](decisions.md#d-15-拆块提交时整条流水线按图块走)）；
   - 删去 `SceneLight` 后，每款相机胶片曝光表从最多 5 份懒加载缩减为 1 份，内存与缓存键结构同步精简。
2. **缓存与性能红线（[D-40](decisions.md#d-40-预览交互性能硬底线调整为-60-hz120-hz-降级为高端机型加分项)）**：
   - 拖动 `[tone]` 5 项或 `[print]` 参数：**100% 命中 `NegativeStage` 缓存**，只跑 `PrintStage` + `DisplayEncoder`，全 `2560×1600` 保持 120 Hz 加分线（引擎 ≤ 7 ms）；
   - 拖动 `[film] temperature / tint / halation`：**不击穿 `InputTransform` 缓存**，且画幅与像素尺度 `pt` 不变、100% 命中 Phase 4A 预烘焙颗粒纹理池；拖 `halation` 时复用已缓存的 `hal_tex` 低频图（不重算光晕模糊！仅变更混合标量 $g(u)$），拖 `temperature / tint` 仅 `l1_linear` 多 3 次 `dot`，守住 60 Hz 硬底线（引擎 ≤ 14 ms）与 45 MP 出图 ≤ 2 s。
3. **洁净室与跨端共用（底线 1、底线 3、[D-38](decisions.md#d-38-移动端双轨制ios--鸿蒙--安卓架构纯-c-abi零拷贝上屏与合规代号)）**：全部公式依据公开标准与论文（Robertson 1968、ICC.1:2022 Bradford、Ottosson 2020 Oklab）及本文自研解析软阈值，**零新增第三方依赖**，保持 `spektrum-core` 纯宽松许可并通过 `deny-core.toml` 与 `aarch64-apple-ios` clippy 检查。

---

## 2. 数据模型、`EditState`（`format = 9`）与跨路径生效矩阵

### 2.1 参数清单与校验边界（桌面、Web、移动端共用 `edit::param`）

| 节 | 字段名 | 引擎常量边界 | 界面滑块范围 | 步长 / 步进 | 默认值 | 变更说明 |
|---|---|---|---|---|---|---|
| `[film]` | `exposure: f64` | `±EXPOSURE_LIMIT`（`±20.0`） | `−5.00 ~ +5.00` | `0.01 / 0.10` | `0.0` | 不变 |
| `[film]` | `temperature: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `tint: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `halation: f64` | `[0.0, HALATION_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `25.0` | **刻度重定 & 算法升级** |
| `[film]` | `grain: f64` | `[0.0, EFFECT_LIMIT]`（`[0.0, 5.0]`） | `0.00 ~ 2.00` | `0.05 / 0.10` | `1.0` | 不变（`GRAIN`） |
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
| **① 彩色负片 → 光学相纸 / 2383**（`print_stage`） | **生效**（L1 前） | **生效**（红橙光晕，L1→L2） | **生效**（L3→L4） | **生效**（L3→L4） | **生效**（L5 后） |
| **② 彩色负片 → 底片直扫**（`direct_neg_scan`） | **生效**（L1 前） | **生效**（红橙光晕，L1→L2） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（Rec.2020 后） |
| **③ 彩色正片 / 反转片**（`reversal_scan`） | **生效**（L1 前） | **生效**（红橙光晕，L1→L2） | **生效**（线性透射光对数域、肩部前） | **生效**（肩部前标量增益） | **生效**（肩部后） |
| **④ 黑白负片 → 黑白相纸**（`bw_print_stage`） | 忽略（$M_{\text{WB}} = I$） | **生效**（单色白晕，严格 `R=G=B`） | 忽略（由 `bw_grade` 承担） | **生效**（相纸曝光轴 `u`，逐位灰度） | 忽略（逐位 `R = G = B`） |

> 忽略项在 `EditState` 中的原值始终保留不清空；用户在彩负、反转片与黑白之间来回切换时参数无损还原。

---

## 3. 数学规格与算法设计（写入 `docs/specs/film-model.md`）

### 3.1 入片前相对白平衡：`temperature` 与 `tint`（`NegativeStage` · `l1_linear`，第 27.1 节）

**适用**：所有彩色胶片（`!model.mono`）；黑白负片与 `temperature == 0 && tint == 0` 时跳过，令 `wb_active = false`（$M_{\text{WB}} = I$，逐位恒等）。

**依据**：
- Robertson (1968) 等温线表（Wyszecki & Stiles《Color Science》第 2 版 p.228，复用 `input_transform::camera::ROBERTSON` 31 行 `[mired, u_p, v_p, slope]`）；
- 线性 Bradford 色适应矩阵（ICC.1:2022 式 E.1，复用 `input_transform::reference::bradford`）。

**CPU 端 f64 矩阵构造**（每次 `NegativeStage::record` 按当前参数算一次，零查表重建）：

1. **CIE 1960 UCS $(u, v)$ 与 $(x, y)$ 互转**：
   $$u = \frac{2x}{1.5 - x + 6y}, \quad v = \frac{3y}{1.5 - x + 6y}; \qquad x = \frac{3u}{2u - 8v + 4}, \quad y = \frac{2v}{2u - 8v + 4}$$
2. **D65 基准坐标 $(m_{\text{D65}}, \Delta uv_{\text{D65}})$**：
   - 将 `D65 = (0.3127, 0.3290)` 转为 $(u_{\text{D65}}, v_{\text{D65}})$，按 `camera::xy_temperature` 相同的 Robertson 等温线间距法求得 $m_{\text{D65}} \approx 153.75\text{ mired}$；
   - 在相邻表行 $[i-1, i]$ 按 $m$ 线性插值普朗克点 $(u_p(m), v_p(m))$ 与斜率 $t(m) < 0$；
   - 定义指向普朗克轨迹上方（绿色、`+Duv` 方向）的单位等温线向量（全表 31 行均有 $t < 0$，故 $\hat{n}_v > 0$ 恒成立）：
     $$(\hat{n}_u, \hat{n}_v) = \left(\frac{-1}{\sqrt{1 + t^2}}, \; \frac{-t}{\sqrt{1 + t^2}}\right)$$
   - 取 $\Delta uv_{\text{D65}} = (u_{\text{D65}} - u_p(m_{\text{D65}}))\hat{n}_u + (v_{\text{D65}} - v_p(m_{\text{D65}}))\hat{n}_v \approx +0.0032$，保证经过 $(0, 0)$ 点完全连续。
3. **相对偏移映射（每单位色温 $1.25\text{ mired}$、每单位色调 $3 \times 10^{-4}\;\Delta uv$）**：
   $$m = \text{clamp}(m_{\text{D65}} - 1.25 \cdot \text{temperature},\; 10.0,\; 580.0)$$
   $$\Delta uv = \text{clamp}(\Delta uv_{\text{D65}} + 0.0003 \cdot \text{tint},\; -0.05,\; +0.05)$$
   - 方向检验：
     - `temperature > 0` → $m$ 减小（假定源光源更冷/偏蓝）→ 适应到 D65 后画面**变暖**；`±100` 覆盖 `±125 mired`（近似日光 5500 K ↔ 钨丝灯 3200 K 全跨度）；
     - `tint > 0` → $\Delta uv$ 增大（假定源光源偏绿）→ 适应到 D65 后画面**偏品红**；`±100` 覆盖 `±0.030 Δuv`。
   - 得等效源白点 $(u, v) = (u_p(m), v_p(m)) + \Delta uv \cdot (\hat{n}_u(m), \hat{n}_v(m))$，转回 $(x, y)$ 与 $Y=1$ 的 $\text{XYZ}_{\text{src}}$。
4. **线性 Rec.2020 色适应矩阵与中灰亮度归一**：
   $$M_0 = M_{\text{Rec2020}}^{-1} \cdot \text{bradford}(\text{XYZ}_{\text{src}},\; \text{XYZ}_{\text{D65}}) \cdot M_{\text{Rec2020}}$$
   $$M_{\text{WB}} = \frac{1}{Y_{\text{Rec2020}}(M_0 \cdot (1, 1, 1)^\top)}\, M_0$$
   - 亮度归一保证拖色温/色调时中性灰的光度亮度 $Y$ 严格不变；
   - 着色器 `l1_linear` 在读取 `tex_a` 后、进入 `linear_exposure`（含已有保亮度 `gamut_map` 与第 4 青感层 `.w` 查表）之前计算 $x \leftarrow M_{\text{WB}} x$。

---

### 3.2 光晕专项优化：高光软阈值补偿 + 物理径向指数扩散（修订第 19.2 节、`NegativeStage`）

**目标**：彻底解决“数码照片在 `1.0` 附近截顶 + 防光晕层权重过低导致光晕几乎不可见”的痛点，实现**暗部/中灰/正常肤色严格零发雾、强高光/逆光/夜景自然绽放红橙光晕（默认区分物理背层，拉高全库均顺畅可控）**。

1. **物理径向核复用（零改动）**：继续在固定降采样网格（长边 $\le 512\text{ px}$，`halation_size`）上使用既有 3 级圆对称高斯拟合径向指数核 $K(\rho) \propto e^{-\rho / r_{\text{hal}}}$（`HALATION_GAUSSIANS`，半径取胶片包 `halation_radius_um` 按画幅换算），保证点光源各向同性误差 `< 2%`、与 45 MP 分块渲染严格一致。
2. **高光软阈值发射源提取 `halation_source(E)`（作用在 ≤ 512 px 网格 `hal_src` 上，`halation_blur` 之前）**：
   - 定义紧支撑 $C^2$ 光滑高光超额补偿函数（常数：$E_0 = 0.48$ 为严格零起晕阈值，高于 18% 中灰 `0.18` 与正常肤色 `0.35–0.45`；$w_{\text{knee}} = 0.35$ 为平滑拐点宽；$\beta_{\text{comp}} = 1.50$ 为数码截顶高光能量补偿系数）：
     $$q = \max(v - E_0,\; 0), \qquad \psi(v) = \begin{cases} 0, & v \le E_0 \\[6pt] \dfrac{q^3}{q^2 + w_{\text{knee}}^2}\left(1 + \beta_{\text{comp}}\,\dfrac{q}{q + 0.5}\right), & v > E_0 \end{cases}$$
   - 典型数值特性：
     - $v \le 0.48$（所有暗部、18% 中灰、正常人像肤色）：$\psi(v) \equiv 0$，**严格零发雾、零肤色泛红**；
     - $v = 0.65$（亮白墙）：$\psi \approx 0.045$（微弱，不溢红边）；
     - $v = 1.00$（JPEG 截顶纯白高光/亮窗/路灯）：$\psi \approx 0.632$；
     - $v = 1.80$（RAW 高光恢复亮点）：$\psi \approx 2.576$（高动态 RAW 保留比 SDR 更饱满的物理梯度）。
   - 取穿透底层的红层线性曝光 $v = E_R$（黑白负片三层相同，取 $v = E_0$），经 `halation_extract` 写出单通道高光发射源 $S = \psi(E_R)$，再经 `halation_blur` 得圆对称径向扩散低频图 $H$。
   - **纯红光穿透物理**：仅红光（长波）能大量穿透上层乳剂到达片基背面反射；白路灯、太阳、暖灯与红色尾灯 $E_R$ 高，产生自然红橙热晕，而纯蓝冷光 $E_R \approx 0$ 不会凭空冒红晕。
   - **GPU 零新增显存布局**：`halation_extract` 读取 `hal.src` 写入 `hal.out`（该纹理在 3 级高斯前两级完全空闲，仅最后一级 `halation_v_mix` 写回），随后 `record_halation_blur` 以 `hal.out` 为输入、`hal.out` 为最终输出，**零新增纹理分配**；常规预览、100% 局部视口与 45 MP 分块导出 `build_halation_map` 走完全一致的计算链路。
3. **跨卷背层感知 + 全跨度增益映射（滑块 $h \in [0, 100]$，默认 $h_0 = 25$）**：
   - 从胶片包既有 `sp.halation_weight[0]` 计算相对物理背层反射因子（无需修改任何胶片包）：
     $$\rho_{\text{stock}} = \operatorname{clamp}\!\left(\frac{h_R}{0.04},\; 0.0,\; 1.0\right)$$
     （C-41 静物卷 $0.80\text{–}1.00$；E-6 反转片与黑白负片 $0.25$；VISION3 电影片与 Kodachrome 64 带 Remjet 为 $0.10$）。
   - 令 $u = h / 100 \in [0, 1]$，$u_0 = 0.25$，本卷默认档增益 $g_0 = 0.35 \cdot \rho_{\text{stock}}$，全库统一强光晕上限 $g_{\max} = 2.60$：
     $$g(u) = \begin{cases} g_0 \cdot \dfrac{u}{u_0}, & u \le u_0 \\[6pt] g_0 + (g_{\max} - g_0)\cdot \left(\dfrac{u - u_0}{1 - u_0}\right)^{1.35}, & u > u_0 \end{cases}$$
   - 行为核查：
     - `h = 0`：$g = 0$，完全跳过光晕模糊与叠加；
     - `h = 25`（默认）：C-41 静物卷 $g \approx 0.28\text{–}0.35$（逆光窗/车灯旁出现克制自然、肉眼可见的暖红晕），E-6/黑白 $g \approx 0.088$（轻柔微晕），VISION3 电影片 $g \approx 0.035$（忠于原厂 Remjet 防光晕层）；
     - `h = 50 ~ 100`：所有胶片（含 VISION3 500T）均平滑拉升至 $g \in [0.62, 2.60]$，可顺畅调出类似无 Remjet 电影卷（如 CineStill 800T）的饱满红橙光晕。
4. **加法反射叠回（`scatter_blend_c0`）**：
   - 物理上片基反射是对底层乳剂的**二次附加曝光**（高光本体不再被 `(1 - w)` 扣暗），双线性采样 $H(g_x, g_y)$ 后按通道色比叠加：
     - 彩色胶片（`!model.mono`）：$c_{\text{ref}} = (1.0,\; 0.22,\; 0.0)$（红感层主晕 + 22% 绿感层溢出，在强高光边缘自然形成**白芯 → 暖橙内晕 → 深红外尾**的热晕渐变，蓝层为 `0`）；
     - 黑白负片（`model.mono`）：$c_{\text{ref}} = (1.0,\; 1.0,\; 1.0)$（三通道逐位相同，保证严格灰度 `R = G = B`）；
     $$E'_k = E_{\text{scat},k} + g(u)\cdot c_{\text{ref},k}\cdot H$$
   - **缓存红利**：低频图 $H$ 只依赖 `(原图, stock, frame, exposure, temperature, tint)`，**不依赖滑块值 `halation`**！拖动 `halation`（非 0 ↔ 非 0）时 `HalCacheKey` **100% 命中**，跳过全部 3 级高斯卷积，仅在 `scatter_blend_c0` 里改写标量 `hal_gain = g(u) * c_ref`，响应更快。

> **注（施工验收实测微调条款）**：阶段 2 落地后，在真实 RAW 夜景/逆光样张与 8 位 JPEG 样张上实拍目视验收 $E_0 = 0.48$、$g_0$ 系数 `0.35` 与 $g_{\max} = 2.60$；若在实图上观感偏弱或过冲，先与项目所有者确认常量微调后再最终锁定金样图与规格书数字。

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
   - 因 $\alpha_h > -1$ 且 $\alpha_s > -1$，沿中性灰轴的导数 $\gamma_p \cdot (1 + \alpha \cdot \phi'_{s_0}(|d|)) > 0$ 恒成立，**全域严格单调，绝不产生色调翻转或发灰起雾**。
3. **三通道影调映射 `tone_shape_3(x, γ_p, α_h, α_s, s_0)`**：
   $$x_k^{(1)} = \gamma_p \cdot x_k, \qquad d = 0.2627\,x_R^{(1)} + 0.6780\,x_G^{(1)} + 0.0593\,x_B^{(1)}$$
   $$\delta(d) = \begin{cases} +\alpha_h\,\phi_{s_0}(d), & d > 0 \quad(\text{高光}) \\ -\alpha_s\,\phi_{s_0}(-d), & d < 0 \quad(\text{阴影}) \\ 0, & d = 0 \end{cases}, \qquad x_{\text{out}, k} = x_k^{(1)} + \delta(d)$$
   - 高光/阴影对三层加**同一标量 $\delta(d)$**，等价于暗房按明度遮罩的纯中性加减光，不产生人为色相扭曲。

**4 条路径的具体接入与膝部尺度**：

| 路径 | 接入位置 | 输入 $x$ 定义与膝部 $s_0$ | 还原与特例处理 |
|---|---|---|---|
| **① `print_stage`（光学相纸 / 2383）** | `print_exposure(c)` 后、`develop_paper` 前 | 建表期记录 $\lg H'_{\text{mid}} = \lg H'^0(c_{\text{mid}}) + b$（反射纸与 2383 LAD 统一成立）；因相纸曝光为暗正亮负，令 $x = \lg H'_{\text{mid}} - \lg H'$，$s_0 = 0.15\;\lg H'$ | $\lg H'_{\text{eff}} = \lg H'_{\text{mid}} - x_{\text{out}}$；全 0 时旁路逐位不变 |
| **② `direct_neg_scan`（底片直扫）** | `u + print_offsets` 后、Grade-2 S 曲线前 | `d_rel = (u + print_offsets) - deltas`（中灰处为 0，天然亮正暗负，单位同为净密度），$s_0 = 0.15$ | `d_eff = x_out + deltas`；CPU 按相同 `tone_shape_3` 映射片基 `d_base = u_zero - u_mid` 重算黑点补偿 `y_base_eff = s_curve(Γ, d_base_out + deltas)` 与 `inv_span_eff = 1/(1 - y_base_eff)`，确保未曝光片基 $c = 0$ 严格保持 `0.0` 纯黑；全 0 时旁路逐位不变 |
| **③ `reversal_scan`（反转片）** | `scan_rgb(scan_xyz(c))` 后、`reversal_shoulder`（`0.82`）前 | 线性透射光 `rgb` 经亮度 $Y = Y_{\text{Rec2020}}(\text{rgb})$ 定锚：若 $Y \le 0$ 返回原值；仅调高光/阴影（$\gamma_p = 1$）时直接算 $d = \lg(\max(Y, 10^{-6})/0.18)$ 并乘纯标量 $10^{\delta(d)}$；调反差（$\gamma_p \neq 1$）时按通道取 $x_k = \lg(\max(\text{rgb}_k, 10^{-6})/0.18)$ 施加 $\gamma_p x_k + \delta(d)$（原 $\text{rgb}_k \le 0$ 保持 `0`）；膝部取 $s_{0,\text{rev}} = 0.35\;\lg$（约 1.16 档输出） | 输出随后再经 `reversal_shoulder` 滚降；拉低高光可把 $> 0.82$ 的亮部真实拉回细节；全 0 时旁路逐位不变 |
| **④ `bw_print_stage`（黑白相纸）** | `u = b + lg2·E_p - d` 后、`grade_lookup` 前 | 仅响应 `highlights` / `shadows`（$\gamma_p \equiv 1$），令 $x = -u$（亮正暗负），$s_0 = 0.15\;\lg H'$ | `u_eff = -x_out`；输出仍为 `vec3(rho)` 严格逐位灰度；全 0 时旁路逐位不变 |

---

### 3.4 L5 后感知均匀色彩调节：`saturation` 与 `color_depth`（`PrintStage` 末尾，第 27.3 节）

**适用**：路径 ① / ② / ③（彩负光学、2383、底片直扫、反转片）；路径 ④（黑白）及 `saturation == 0 && color_depth == 0` 时完全旁路（`color_active = false`，逐位恒等）。

**依据**：Björn Ottosson (2020), *"A perceptual color space for image processing"*（Oklab）。

1. **常量矩阵**：
   - 将 Ottosson 公布的 $M_{1,\text{XYZ}}$ 乘以 `rgb_to_xyz(REC2020_PRIMARIES, D65)`，并对三行分别除以各自和，得到 `REC2020_TO_OKLAB_LMS`（保证线性 Rec.2020 灰阶 $(g, g, g)$ 精确映射至 $(g, g, g)$、Oklab 彩度 $C \equiv 0$，拖色彩/色彩深度对灰阶严格零漂移）及其精确逆矩阵 `OKLAB_LMS_TO_REC2020`；
   - 采用 Ottosson 公布的 $M_2$ 及其逆矩阵 $M_2^{-1}$（均固化为 Rust f64 常量与 WGSL f32 常量）。
2. **正向 Oklab（兼容极暗轻微超域负分量）**：
   $$(l, m, s) = M_{\text{RGB}\to\text{LMS}} \cdot \text{rgb}, \qquad (l', m', s') = \text{scbrt}(l, m, s), \qquad (L, a, b) = M_2 \cdot (l', m', s')$$
   其中带符号立方根 $\text{scbrt}(v) = \text{sign}(v)|v|^{1/3}$（$v = 0$ 时直接返回 `0`，避免 WGSL `pow(0.0, 1.0/3.0)` 在部分后端产生 NaN）。
3. **色彩（`saturation`，$s_{\text{sat}} = \text{saturation}/100 \in [-1, +1]$）**：
   $$k_{\text{sat}} = \begin{cases} 1 + s_{\text{sat}}, & s_{\text{sat}} \le 0 \quad(\text{降至 } 0\times \text{ 灰度}) \\ 1 + 0.6\,s_{\text{sat}}, & s_{\text{sat}} > 0 \quad(\text{克制增至 } 1.6\times) \end{cases}, \qquad (a', b') = k_{\text{sat}} \cdot (a, b)$$
4. **色彩深度（`color_depth`，$d_c = \text{color\_depth}/100 \in [0, 1]$，类富士 Color Chrome Effect）**：
   $$C' = \sqrt{a'^2 + b'^2}, \qquad w(C') = \frac{C'^3}{C'^3 + C_0^3} \quad (C_0 = 0.18)$$
   $$m = 2^{-0.4 \cdot d_c \cdot w(C')}, \qquad (L'', a'', b'') = m \cdot (L, a', b')$$
   - $C' = 0$（中性灰、哑光纸面眩光基底）处 $w = w' = w'' = 0$，**严格不变**；
   - 浅肤色（$C' \approx 0.05$）处 $w \approx 0.021$，拉满 100 仅压深约 `0.025` 档，**人像肤色零脏感**；
   - 浓郁红花/蓝天/绿叶（$C' \approx 0.16\text{–}0.26$）处压深 `0.45–0.90` 档，拉出厚实减色法正片层次；
   - 在 Oklab 内等比缩放 $(L, a', b')$ 等价于在线性光乘以标量 $m^3 \in (0, 1]$，**保持色相与纯度且数学上绝不溢出色域**。
5. **逆 Oklab**：
   $$(l'', m'', s'') = M_2^{-1} \cdot (L'', a'', b''), \qquad \text{rgb}_{\text{out}} = M_{\text{RGB}\to\text{LMS}}^{-1} \cdot (l''^3, m''^3, s''^3)$$

---

## 4. 引擎、着色器、缓存与开发工具改造清单

### 4.1 核心引擎（`crates/spektrum-core`）

| 文件 | 具体改造内容 |
|---|---|
| `src/edit/mod.rs` & `param.rs` | ① `EditState` 新增 `tone: Tone`（5 项默认 `0.0`）；② `Film` 新增 `temperature`、`tint`（默认 `0.0`），移除 `light`、`dir`，`halation` 默认改为 `25.0`；③ `param.rs` 新增 `WB`（`−100..=100`）、`TONE`（`−100..=100`）、`COLOR_DEPTH`（`0..=100`）、`HALATION`（`0..=100`，默认 `25.0`），`GRAIN`（或保留 `EFFECT` 专供颗粒 `0.00..=2.00`）；④ 更新 `EditState::validate`。 |
| `src/edit/file.rs` & `tests.rs` | `FORMAT_VERSION` 升至 **`9`**；实现 `migrate_8_to_9`（静默移除旧 `light` / `dir`，旧 `halation` 倍率 `×25` 换算至 `[0, 100]`）；补齐 v1–v8 历史迁移测试与 `FORMAT_9_SAMPLE` 逐字比对测试。 |
| `src/pipeline/mod.rs` | `StageCacheKey::Film` 移除 `light` 与 `dir_bits`，新增 `temperature_bits: u64`、`tint_bits: u64`（`halation_bits` 保留）。 |
| `src/input_transform/camera.rs` | 暴露（`pub(crate)`）由 `(mired, duv)` 反算 `(x, y)` 的 Robertson 辅助函数，直接复用现有 `ROBERTSON` 表。 |
| `src/film/scene_light.rs` & `mod.rs` | **删除 `scene_light.rs`** 及 `SceneLight` 全部公开导出。 |
| `src/film/model.rs` & `bw.rs` & `cache_io.rs` | ① `ExposureTables` 简化为单标定光源曝光表（去除 5 光源 `OnceLock` 数组与 `scene_illumination` 错配逻辑，保留胶片包自身 `illuminant` 标定）；② `OpticalPrint` 新增 `mid_log_h: [f64; 3]`（建表期即 `printed_mid + balance`）。 |
| `src/film/spatial.rs` & `spatial.wgsl` | 新增新光晕高光软阈值源提取 `halation_source(v)` 与 WGSL 计算入口 `halation_extract`（读取 `hal.src` 写入 `hal.out`，零额外纹理分配）；新增跨卷增益映射 `halation_gain(halation_ui, halation_weight_r)`。 |
| `src/film/reference.rs` | ① `FilmParams` 移除 `light`、`dir`（如需在引擎内部单测或 `spektrum-digitize` 做无 DIR 对照，提供 `pub(crate)` / `dir_override` 测试接口，正式链路恒定 `1.0`），新增 7 项参数并更新 `halation` 默认 `25.0`；② 实现 `white_balance_matrix(temp, tint)`、新光晕加法叠加、`tone_shape_3` / `tone_shape_1`、`reversal_tone`、`oklab_color_adjust`；③ 接入全部 4 条路径与单像素 `trace`。 |
| `src/film/negative.wgsl` & `probe_negative.wgsl` | ① `NegativeParams` 新增 `wb_rows: array<vec4<f32>, 3>`（`wb_rows[0].w > 0.5` 旁路开关）；② `l1_linear` 与探针条件应用 `apply_wb(x)`；③ `scatter_blend_c0` 光晕混合改为加法叠加 `e = e + params.hal_weight.xyz * hal`（其中 `.xyz` 存 `g(u) * c_ref`）；④ `develop` 固定按 `1.0` 运行 DIR（不再读用户 `dir` 滑块，探针仍可校验）。 |
| `src/film/print.wgsl` & `probe_print.wgsl` | `PrintParams` 扩展 3 个 `vec4`（`tone_mid`、`tone_hs`、`tone_flags`，共 192 B）；实现 `tone_shape_3`、`tone_shape_1`、`reversal_tone`、`apply_oklab_color`，接入 4 条路径并补齐探针。 |
| `src/film/gpu.rs` | ① 同步更新 `NEGATIVE_PARAMS_SIZE` / `PRINT_PARAMS_SIZE`；② **`HalCacheKey` 移除 `light`、新增 `temperature_bits` / `tint_bits`**（且不含 `halation` 值本身，保证拖动光晕滑块 100% 命中已模糊好的 `hal_tex`，仅改叠加增益）；③ `record_halation_blur` 接入 `halation_extract`（`hal.src → hal.out → blur → hal.out`）；④ `print_params_bytes` 填充 4 条路径新参数（含底片直扫动态黑点补偿）。 |
| `src/film/tests/` & `src/chain/tests.rs` | 清理 `SceneLight` 测试，补充新光晕、WB、影调、Oklab 全部单测与 GPU 逐级对比，并刷新 16 张受光晕优化影响的胶片金样图。 |

### 4.2 开发校验工具（`crates/spektrum-digitize`）

- `src/chain/`：移除 `scene_light` / `bw_scene_light` 校验项（`data/validation/chain.toml` 重新生成），同步适配移除 `SceneLight` 与 `FilmParams.dir` 的签名变化（`mtf.rs` 通过显式开关验证无光晕/标准 DIR 的 MTF）。

> **移动端（D-38）边界核查**：零新增第三方依赖，`EditState` v9 迁移与全部新参数元规格共享于 `spektrum-core`，`release_caches` / `trim_caches` 机制不变，同步验证 `aarch64-apple-ios` 编译。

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
   - **`光晕`**（`0 ~ 100`，默认 `25`，悬停提示说明：暗部与肤色零发雾，针对强高光/夜景呈现胶片红橙光晕，黑白为单色光晕）
   - `颗粒`（`0.00 ~ 2.00`，默认 `1.00`）
   - *（彻底移除：「场景光源」、「边缘与色彩 (DIR)」与黑白「边缘（邻接效应）」）*
3. **影调与色彩**（新增平铺分组，**位于负片与印放之间**，100% 命中负片缓存，120 Hz 加分线）：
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
  - `Param` 枚举移除 `Dir`，新增 7 个变体（`Temperature`、`Tint`、`Contrast`、`Highlights`、`Shadows`、`Saturation`、`ColorDepth`）；`Halation` 切换至 `HALATION` 规格；
  - 移除 `scene-light` `PillSwitch` 及 `on_light` 回调与相关菜单/状态逻辑；
  - 按「预设 → 负片 → 影调与色彩 → 印放」重组右侧面板；
  - 「全部复位」归零新增 7 项、`halation` 归 `25`、`grain` 归 `1.0` 且保留测光基准曝光；按住 `\` 原图对比仅匹配 `film.exposure`；左侧实时缩略图自动同步新参数；
- `locales/app.yml`：移除废弃的 `inspector.light*` / `inspector.dir*` / `inspector.bw_adjacency*` 键，补齐新参数标签、读屏全称、两端方向标注与悬停解释，通过 `src/locale/tests.rs` 完整性校验。

### 5.3 Web 端（`crates/spektrum-web-render` + `web/`）改造要点

- `crates/spektrum-web-render/src/protocol.rs`、`web.rs`、`golden.rs`：
  - 导出完整 `ParamSpecs`（`negativeExposure`、`wb`、`halation`、`grain`、`tone`、`colorDepth`、`printExposure`、`filter`、`grade`），适配 `EditState format = 9` 与新版光晕金样图校验；
- `web/src/engine/types.ts` & `web/src/App.tsx`：
  - 同步 `EditState`、`ParamSpecs` 与参数派发路径（移除 `film.light`、`film.dir`，新增 7 项，更新默认 `halation = 25`）；
- `web/src/components/inspector/InspectorPane.tsx` & `ParamControl.tsx`：
  - 与桌面端 100% 对齐：删除场景光源与 DIR 控件，光晕切为 `0–100`，按「预设 → 负片 → 影调与色彩 → 印放」排布，支持色温/色调微渐变轨道；
- `web/src/utils/recipeHash.ts`：
  - 升级紧凑 URL 配方编码（引入版本标识 `v: 2`），新增 `tp`（temperature）、`tt`（tint）、`ct`（contrast）、`hl`（highlights）、`sh`（shadows）、`sa`（saturation）、`cd`（color_depth）短键；
  - **兼容旧版无 `v` 标识的分享链接**：静默忽略旧键 `l`（light）与 `d`（dir），旧键 `h`（倍率制）自动按 `(h * 25).clamp(0, 100)` 转换；
- `web/locales/web.yml` & 68 个胶片 SEO 静态页脚本（`web/scripts/`）：
  - 重新生成 `web/src/i18n/generated.ts`；移除 `stock_feature_scene_light` 旧特性文案，更新为新版基础调参与高光物理光晕说明，确保桌面与 Web 语义一致。

---

## 6. 施工顺序与验收门禁

### 6.1 分步实施计划

1. **阶段 1 · 书面规格与决策落档**：
   - 更新 `docs/specs/film-model.md`（删除第 4.5 节场景光源、修订第 19.2 节光晕高光软阈值补偿与跨卷增益、更新第 19.3/24.2 节 DIR 恒定 `1.0` 说明、新增第 27 节 7 项基础参数公式与精度表）；
   - 更新 `docs/specs/film-data.md`（新增第 5.7 节 `EditState format = 9` 及 `migrate_8_to_9` 规则）；
   - 更新 `docs/decisions.md`（新增 **`D-43`**，标注扩展 `D-29`、修订 `D-28` 补充、修订 `D-35`、补充 `D-39` / `D-42`）、`docs/product/requirements.md`（修订 `SIM-03` / `SIM-04` / `WEB-03`）、`docs/architecture.md`（同步 `EditState` v9 与面板排布）。
2. **阶段 2 · `spektrum-core` 引擎、新光晕目视核验与 `spektrum-digitize` 收口**：
   - 落地 `edit` v9 + `migrate_8_to_9`、删除 `SceneLight`、下沉 `DIR` 恒定 `1.0`、落地新光晕与 7 项新参数的 f64 参考 + WGSL + GPU 管线 + 探针；
   - 使用真实 RAW（逆光/夜景/人像）与 8 位 JPEG 实测验证新光晕常量（默认克制、拉高明显、肤色零发雾、VISION3 500T 默认干净且可拉出明显红晕）；确认后按 `QA-04` 执行 `cargo update-golden` 仅刷新受影响的 16 张胶片金样图并重跑 `spektrum-digitize chain-check` 更新 `data/validation/chain.toml`；
   - 双后端（macOS Metal + Linux Docker lavapipe）逐级探针与全量单测全绿。
3. **阶段 3 · 桌面端（`spektrum-desktop`）与 Web 端（`spektrum-web-render` + `web/`）同步落地**：
   - 桌面端：完成 `theme.rs` 微渐变令牌、`editor/param.rs`、`editor/mod.rs` 新排布与 `locales/app.yml` 双语；
   - Web 端：完成 `spektrum-web-render` WASM 协议适配、`web/` 面板/类型/URL 配方 v2 兼容/双语/SEO 静态页构建与验证；
   - 端到端核查预设保存/加载、v1–v8 历史文件迁移、剪贴板粘贴、撤销重做、100% 缩放拖动色温/光晕无接缝、黑白逐位灰度输出。
4. **阶段 4 · 性能基准、跨平台合规检查与自动提交**：
   - 跑全套提交前门禁 + M1 Pro 预览基准测试（`--target print` 与 `--target negative`），记录归档至 `docs/measurements/`；
   - 更新本方案文档状态与 `docs/roadmap.md`，自动提交到本地 `main`。

### 6.2 精度阈值与测试验收矩阵

| 验证维度 | 测试覆盖与通过标准 |
|---|---|
| **金样图管理（QA-04）** | ① 16 张输入/显示/导出金样图**逐字节零回归**；② 16 张胶片金样图因光晕高光软阈值补偿升级经实图验收后有意刷新（`cargo update-golden`），并在提交说明注明变更原因；③ 新增 7 项在全 `0` 默认值下对新光晕基准输出**逐位恒等**；④ 清理 `scene_light` 后其余全部 `chain-check` 校验全绿。 |
| **物理与数学不变量** | ① `white_balance_matrix(0, 0) == I`，非零时中灰光度亮度 $Y$ 误差 `< 1e-12`，且 `+temp` 暖（R↑ B↓）、`+tint` 品（G↓）；② 新光晕在 $E \le 0.48$（暗部/中灰/肤色）处发射源严格为 `0`（零发雾），在 `h = 0` 时完全关闭，在 `h = 25` 时 VISION3 极弱而 C-41 克制可见，在 `h = 75~100` 时 VISION3 与 C-41 均明显出红橙晕，黑白模式严格 `R = G = B`；③ `tone_shape` 全域严格单调、中灰零偏移且 $C^2$ 光滑；④ Oklab 中性灰经任意 `saturation` / `color_depth` 严格保持 `R = G = B`（`< 1e-12`），浅肤色压深 `< 0.05` 档、高饱和零溢色；⑤ 黑白模式在任意非零色彩参数 + 非零高光/阴影/光晕下严格逐位 `R = G = B`。 |
| **GPU vs f64 逐级对比（QA-01 / QA-02）** | 4 条路径各自构造极端非零组合（含新光晕高值如 `halation = 80` + 7 项非零组合），GPU 对 f64 参考全链误差 **≤ 1 个 10 位码值**（目标实测 `< 0.05` 码值），覆盖 Metal 与 Linux lavapipe 双后端。 |
| **缓存、分块零接缝与旧版迁移（D-15 / D-21）** | ① 拖 `[tone]` 5 项时 `Pipeline::cache_hits` 递增（100% 命中 `NegativeStage` 缓存）；② 拖 `halation`（非 0 之间）100% 命中 `HalCacheKey`（不重算光晕卷积）；③ 拖 `temperature` / `tint` 时 `StageCacheKey::Film` 与 `HalCacheKey` 正确失效重算，100% 局部视口与 `render_tiled` 分块拼接零接缝（≤ 0.1%）；④ `EditState` v1–v8 历史样本（含 `light`、`dir` 与旧倍率 `halation`）无损迁移至 v9、`FORMAT_9_SAMPLE` 逐字通过，Web `recipeHash` 兼容旧版链接。 |
| **工具链、Web 端与许可门禁** | `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features`（Metal + Docker lavapipe）、`cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings`、双 `cargo deny`、以及 `web/` 类型检查/单测/静态预渲染构建全部通过。 |
| **性能验收（D-40 / PERF-03）** | M1 Pro 2560×1600 `--bench` 拖印放/影调 `p95 ≤ 8 ms`（稳守 120 Hz 加分线）、拖负片/色温/光晕守住 60 Hz 硬底线（引擎 `p95 ≤ 14 ms`），45 MP 分块出图 `≤ 2 s`，内存零泄漏。 |
