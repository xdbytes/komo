# 基础调参参数扩展（方案 B · 7 项）专项开发方案

> 状态：**开发方案已起草（2026-11-27，基于 `HEAD 8e8f333` 引擎现状），待项目所有者审阅确认后开工**。
>
> 对应[产品需求](product/requirements.md) `SIM-03` / `UX-01` / `UX-03` / `UX-04` / `UX-05` / `UX-06` / `UX-07` / `UX-08` / `QA-01`–`QA-04` / `PERF-01`–`PERF-03`，以及[决定记录](decisions.md) `D-04`、`D-05`、`D-13`、`D-15`、`D-16`、`D-21`、`D-22`、`D-24`、`D-28`、`D-29`、`D-35`、`D-37`、`D-38`、`D-39`、`D-40`、`D-41`（开工时将本方案正式落记为 **`D-42`**，并标注扩展 `D-29`、补充 `D-39`）。
>
> **致后续执行会话的工作 Agent**：开工前须读完 [AGENTS.md](../AGENTS.md)、本文件及 `docs/specs/film-model.md` / `docs/specs/film-data.md`；严格遵守验证闭环（**书面规格 → f64 参考实现 → WGSL + 探针逐级对比 → 双后端 Metal / lavapipe 验证 → `aarch64-apple-ios` 与 `cargo deny` 检查 → 预览基准测试**），默认值全 `0` 须保证现有 32 张金样图与 363 项 `chain-check` 逐字节零回归。

---

## 1. 背景、目标与已拍板决策

### 1.1 背景与目标

经过 M4–M5、胶片库扩容（彩色正片 / 黑白暗房，[D-39](decisions.md#d-39-引擎扩展支持彩色正片反转片黑白胶片相纸与胶片库扩容)）及成片质量四阶段升级 Phase 1–4A（[D-41](decisions.md#d-41-成片质量与美观性四阶段优化升级总方案)）后，Spektrum 已拥有 34 款经三层校验的胶片/介质与 4 条完备的渲染路径。但在实际修图中，套上胶片后摄影师可调的影调与色彩自由度仍然偏窄：

1. 缺少**反差 / 高光 / 阴影**基础影调抓手，大光比场景下难以释放负片本身高达十几档的染料宽容度，也难以微调相纸/直扫/反转片的画面反差；
2. 缺少连续直觉的**入片前色温 / 色调**相对白平衡偏移（离散 5 档 `SceneLight` 模拟现场光谱错配，印放 CMY 滤色作用于负片冲洗之后、无法根治大色偏导致的交叉偏色）；
3. 缺少独立于 `DIR`（耦合边缘锐化过冲）之外的温和**色彩（饱和度）**控制，以及类似富士机内胶片配方 `Color Chrome Effect` 的高饱和减色法**色彩深度**控制。

本专项的目标是在**克制、保守、不破坏物理光谱内核与 60 Hz 硬底线 / 120 Hz 加分项性能**的前提下，新增 **7 项相互正交的基础调参参数**，无缝接入当前引擎的全部 4 条输出路径。

### 1.2 项目所有者已拍板的关键决策（2026-11-27）

| 序号 | 决策项 | 已定方案 | 涉及既有决定 |
|---|---|---|---|
| 1 | 参数清单（方案 B · 7 项） | 负片/入片前 2 项：**色温 (`temperature`)**、**色调 (`tint`)**；后段影调与色彩 5 项：**反差 (`contrast`)**、**高光 (`highlights`)**、**阴影 (`shadows`)**、**色彩 (`saturation`)**、**色彩深度 (`color_depth`)** | 扩展 `D-29` / `SIM-03` |
| 2 | 彩色正片（反转片）开放范围 | **开放全部 7 项**：`色温 / 色调` 走 L1 入片前，`反差 / 高光 / 阴影 / 色彩 / 色彩深度` 在独立「影调与色彩」节生效；右侧「印放」节维持收起提示（无物理放大机与 CMY 滤色） | 补充 `D-39` 第 4 条 |
| 3 | 黑白负片开放范围 | **仅开放 `高光` 与 `阴影`**（直接作用在黑白相纸曝光轴 `u` 上，输出严格逐位 `R = G = B`）；反差仍由物理 00–5 号 `bw_grade` 承担，`色温 / 色调 / 色彩 / 色彩深度` 隐藏且忽略（原值保留，切回彩色无损恢复） | 协调 `D-39` 阶段 3 |
| 4 | 存档结构与界面分组 | `EditState` 升至 **`format = 9`**；`temperature` / `tint` 归入 `[film]`（纳入 `NegativeStage` 与全图光晕缓存键），影调与色彩 5 项独立新开 **`[tone]`** 节；桌面右侧单列「影调与色彩」平铺分组，`[print]` 维持纯物理暗房语义 | 扩展 `docs/architecture.md` 第 3 节 |
| 5 | 预设与剪贴板默认行为（UX-04） | `色温 / 色调` 与 `[tone]` 全部 5 项**默认随预设与粘贴参数一起应用**（类富士胶片配方的 WB Shift 与 Tone/Color 配方）；仍仅把「负片曝光」作为每张照片的独立保留项（勾选「包含负片曝光」时才一并覆盖） | 延续 `D-37` |
| 6 | 滑块方向与按住 `\` 原图对比 | `高光` 与 `阴影` 统一采用桌面修图直觉——**左暗右亮**（`高光 −` 压低救细节、`高光 +` 提亮；`阴影 +` 提亮暗部、`阴影 −` 压深黑位）；「全部复位」将 7 项归 `0` 且保留测光基准负片曝光；按住 `\` 原图对比仍只匹配负片曝光 | 延续 `D-37` |

### 1.3 架构、精度、性能与合规红线

1. **零金样图回归（QA-04）**：全部 7 项默认值为 `0.0`，通过显式旁路标志保证默认状态下执行路径与既有代码逐位一致；**现有 32 张金样图（含 16 张胶片链 + 16 张输入/显示/导出）与 363 项 `chain-check` 不得发生任何变化**。
2. **零 LUT 重建、零额外纹理边界、零额外 halo**：全部 7 项均为严格逐像素解析运算，不重建任何查找表，不改变 `Stage::halo`，100% 兼容 100% 缩放 `render_region` 与全分辨率分块导出 `render_tiled`（[D-15](decisions.md#d-15-拆块提交时整条流水线按图块走)）。
3. **缓存与性能红线（[D-40](decisions.md#d-40-预览交互性能硬底线调整为-60-hz120-hz-降级为高端机型加分项)）**：
   - 拖动 `[tone]` 5 项：**100% 命中 `NegativeStage` 缓存**，只跑 `PrintStage` + `DisplayEncoder`，全 `2560×1600` 保持 120 Hz 加分线（引擎 ≤ 7 ms）；
   - 拖动 `[film] temperature / tint`：**不击穿 `InputTransform` 缓存**，且画幅与像素尺度 `pt` 不变、100% 命中 Phase 4A 预烘焙颗粒纹理池，仅 `l1_linear` 多 3 次 `dot`，守住 60 Hz 硬底线（引擎 ≤ 14 ms）与 45 MP 出图 ≤ 2 s。
4. **洁净室与移动端共用（底线 1、底线 3、[D-38](decisions.md#d-38-移动端双轨制ios--鸿蒙--安卓架构纯-c-abi零拷贝上屏与合规代号)）**：全部公式依据公开标准与论文（Robertson 1968、ICC.1:2022 Bradford、Ottosson 2020 Oklab），**零新增第三方依赖**，保持 `spektrum-core` 纯宽松许可并通过 `deny-core.toml`（含 iOS / Android / HarmonyOS 目标）与 `aarch64-apple-ios` clippy 检查。

---

## 2. 数据模型、`EditState`（`format = 9`）与跨路径生效矩阵

### 2.1 参数清单与校验边界

| 节 | 字段名 | 常量边界（引擎有效范围） | 界面滑块范围 | 步长 / 步进 | 默认值 |
|---|---|---|---|---|---|
| `[film]` | `temperature: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[film]` | `tint: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[tone]` | `contrast: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[tone]` | `highlights: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[tone]` | `shadows: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[tone]` | `saturation: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` |
| `[tone]` | `color_depth: f64` | `[0.0, COLOR_DEPTH_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `0.0` |

> 数值均须通过 `EditState::validate()` 检查有限性与区间，非法时返回稳定错误码 `"edit.invalid_param"`（兼容 D-38 移动端本地化）。

### 2.2 TOML 存档格式第 9 版（`FORMAT_VERSION = 9`）

```toml
format = 9
app = "0.1.0"

[film]
stock = "kodak-portra-400"
frame = "135"
light = "matched"
exposure = 0.5
temperature = 0.0
tint = 0.0
halation = 1.0
dir = 1.0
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

- **向后兼容迁移**：因 `EditState` 与各节均标注 `#[serde(default, deny_unknown_fields)]`，读取 `format = 1..=8` 的旧 `.spektrum` 附属文件和预设时，缺失的 `temperature`、`tint` 与整个 `[tone]` 节自动取 `0.0` 默认值，**无需新增迁移分支代码**；单测需补全 `FORMAT_8_SAMPLE` 历史兼容回归用例与新的 `FORMAT_9_SAMPLE` 逐字比对用例。
- **胶片包格式**：`FilmStock` 维持 **`format = 4`**，34 份胶片包零改动。

### 2.3 4 条引擎渲染路径的完整生效矩阵

| 渲染路径 | `temperature` / `tint` | `contrast` | `highlights` / `shadows` | `saturation` / `color_depth` |
|---|---|---|---|---|
| **① 彩色负片 → 光学相纸 / 2383**（`print_stage`） | **生效**（L1 前） | **生效**（L3→L4） | **生效**（L3→L4） | **生效**（L5 后） |
| **② 彩色负片 → 底片直扫**（`direct_neg_scan`） | **生效**（L1 前） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（S 曲线前 + 重算黑点补偿） | **生效**（Rec.2020 后） |
| **③ 彩色正片 / 反转片**（`reversal_scan`） | **生效**（L1 前） | **生效**（线性透射光对数域、肩部前） | **生效**（肩部前标量增益） | **生效**（肩部后） |
| **④ 黑白负片 → 黑白相纸**（`bw_print_stage`） | 忽略（$M_{\text{WB}} = I$） | 忽略（由 `bw_grade` 承担） | **生效**（相纸曝光轴 `u`，逐位灰度） | 忽略（逐位 `R = G = B`） |

> 忽略项在 `EditState` 中的原值始终保留不清空；用户在彩负、反转片与黑白之间来回切换时参数无损还原。

---

## 3. 数学规格与算法设计（写入 `docs/specs/film-model.md` 第 27 节）

### 3.1 入片前相对白平衡：`temperature` 与 `tint`（`NegativeStage` · `l1_linear`）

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

### 3.2 统一对数影调核心：`contrast`、`highlights`、`shadows`（`PrintStage`）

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
| **③ `reversal_scan`（反转片）** | `scan_rgb(scan_xyz(c))` 后、`reversal_shoulder`（`0.82`）前 | 线性透射光 `rgb` 经亮度 $Y = Y_{\text{Rec2020}}(\text{rgb})$ 定锚：若 $Y \le 0$ 返回原值；仅调高光/阴影（$\gamma_p = 1$）时直接算 $d = \lg(\max(Y, 10^{-6})/0.18)$ 并乘纯标量 $10^{\delta(d)}$；调反差（$\gamma_p \neq 1$）时按通道取 $x_k = \lg(\max(\text{rgb}_k, 10^{-6})/0.18)$ 施加 $\gamma_p x_k + \delta(d)$（原 $\text{rgb}_k \le 0$ 保持 `0`）；因终态线性光对数跨度约为负片密度 ~2.3 倍，膝部取 $s_{0,\text{rev}} = 0.35\;\lg$（约 1.16 档输出） | 输出随后再经 `reversal_shoulder` 滚降；拉低高光可把 $> 0.82$ 的亮部真实拉回细节；全 0 时旁路逐位不变 |
| **④ `bw_print_stage`（黑白相纸）** | `u = b + lg2·E_p - d` 后、`grade_lookup` 前 | 仅响应 `highlights` / `shadows`（$\gamma_p \equiv 1$），令 $x = -u$（亮正暗负），$s_0 = 0.15\;\lg H'$ | `u_eff = -x_out`；输出仍为 `vec3(rho)` 严格逐位灰度；全 0 时旁路逐位不变 |

---

### 3.3 L5 后感知均匀色彩调节：`saturation` 与 `color_depth`（`PrintStage` 末尾）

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
   - 物理与色度学性质：
     - $C' = 0$（中性灰、哑光纸面眩光基底）处 $w = w' = w'' = 0$，**严格不变**；
     - 浅肤色（$C' \approx 0.05$）处 $w \approx 0.021$，拉满 100 仅压深约 `0.025` 档，**人像肤色零脏感**；
     - 浓郁红花/蓝天/绿叶（$C' \approx 0.16\text{–}0.26$）处压深 `0.45–0.90` 档，拉出厚实减色法正片层次；
     - 在 Oklab 内等比缩放 $(L, a', b')$ 等价于在线性光乘以标量 $m^3 = 2^{-1.2 \cdot d_c \cdot w(C')} \in (0, 1]$，**保持色相与纯度且数学上绝不会把域内颜色推出色域**。
5. **逆 Oklab**：
   $$(l'', m'', s'') = M_2^{-1} \cdot (L'', a'', b''), \qquad \text{rgb}_{\text{out}} = M_{\text{RGB}\to\text{LMS}}^{-1} \cdot (l''^3, m''^3, s''^3)$$

---

## 4. 引擎、着色器与缓存改造清单（`crates/spektrum-core`）

| 文件 | 具体改造内容 |
|---|---|
| `src/edit/mod.rs` | 新增 `Tone` 结构体（`contrast`、`highlights`、`shadows`、`saturation`、`color_depth`，默认全 `0.0`），挂到 `EditState.tone`；`Film` 新增 `temperature`、`tint`（默认 `0.0`）；`EditState::validate` 补齐 7 项校验。 |
| `src/edit/file.rs` & `tests.rs` | `FORMAT_VERSION` 升至 **`9`**，文件头注释补充第 9 版说明；保留 v1–v8 历史迁移与无损读取测试，更新 `FORMAT_9_SAMPLE` 逐字比对测试。 |
| `src/pipeline/mod.rs` | `StageCacheKey::Film` 新增 `temperature_bits: u64`、`tint_bits: u64`，`StageCacheKey::from_film` 同步写入。 |
| `src/input_transform/camera.rs` | 暴露（`pub(crate)`）或补充由 `(mired, duv)` 反算 `(x, y)` 的 Robertson 辅助函数，直接复用现有 `ROBERTSON` 表，避免复制常数。 |
| `src/film/model.rs` | `OpticalPrint` 新增 `mid_log_h: [f64; 3]` 字段（建表期即 `printed_mid + balance`，同时覆盖反射相纸与 2383 LAD，零额外建表耗时）。 |
| `src/film/reference.rs` | ① `FilmParams` 新增 7 个字段及常量 `WB_LIMIT`、`TONE_LIMIT`、`COLOR_DEPTH_LIMIT`；② 实现 `white_balance_matrix(temp, tint)`、`tone_shape_3` / `tone_shape_1`、`reversal_tone`、`oklab_color_adjust`；③ 接入 `linear_exposure`、`trace_negative_image`、`apply_print_image` 及单像素 `trace`（覆盖全部 4 条路径）。 |
| `src/film/negative.wgsl` & `probe_negative.wgsl` | `NegativeParams` 新增 `wb_rows: array<vec4<f32>, 3>`（`wb_rows[0].w > 0.5` 为旁路开关）；`l1_linear` 与 `probe_l1` / `probe_l2` 在查表前条件应用 `apply_wb(x)`。 |
| `src/film/print.wgsl` & `probe_print.wgsl` | `PrintParams` 扩展 3 个 `vec4`（`tone_mid`、`tone_hs`、`tone_flags`，总计 12 × `vec4` = 192 B）；实现 `tone_shape_3`、`tone_shape_1`、`reversal_tone`、`apply_oklab_color`，分别接入 `print_stage`、`direct_neg_scan`、`reversal_scan`、`bw_print_stage`；探针补充覆盖非零 `tone` / `oklab` 的验证入口。 |
| `src/film/gpu.rs` | ① `NEGATIVE_PARAMS_SIZE`（`14 * 16`）与 `PRINT_PARAMS_SIZE`（`12 * 16`）同步更新；② **`HalCacheKey` 同步加入 `temperature_bits`、`tint_bits`**（关键：防 100% 视口拖色温时光晕低频图误命中旧缓存）；③ `print_params_bytes` 填充 4 条路径的 `tone_mid` / `tone_hs` / `tone_flags`（含 `direct_neg_scan` 动态重算 `y_base_eff` / `inv_span_eff`）。 |
| `src/film/tests/` & `src/chain/tests.rs` | 新增全覆盖单测与 GPU 逐级对比（见第 6 节验收矩阵）。 |

> **移动端（D-38）零破坏核查**：`EditState` / `FilmParams` / `FilmLibrary` / `Scheduler` 公开方法签名均保持兼容，无新增 crate 依赖，`release_caches` 与 `trim_caches` 逻辑无需改动。

---

## 5. 桌面界面、交互与双语设计（`crates/spektrum-desktop`）

遵循 [docs/design/desktop-ui.md](design/desktop-ui.md) 与现有 `theme.rs` / `ui/glass.rs` / `editor/param.rs` 体系（不散落原始颜色字面量，全部微渐变角色收口进 `theme.rs`）：

### 5.1 右侧「参数工坊」浮卡排布（4 种模式）

1. **预设**（不变）：套预设与剪贴板粘贴（`⌘⇧C` / `⌘⇧V`）完整应用 `film.temperature`、`film.tint` 与 `tone.*`；「包含负片曝光」勾选框语义不变，默认仅保留当前照片的 `film.exposure`。
2. **负片 / 正片 / 黑白负片**：
   - 画幅 → 场景光源 →（黑白：镜头滤镜）→ 曝光（含自动测光）
   - **色温**（冷蓝—暖琥珀低饱和微渐变轨道，两端标「冷 / 暖」，**黑白模式隐藏**）
   - **色调**（偏绿—偏品低饱和微渐变轨道，两端标「偏绿 / 偏品」，**黑白模式隐藏**）
   - 光晕 → 边缘与色彩 (DIR) / 边缘（邻接效应）→ 颗粒
3. **印放**（纯物理暗房区，维持现状不变）：
   - 彩色负片：纸面（反射相纸）→ 印放曝光（亮—暗）→ 滤色（CC：青 / 品 / 黄）
   - 黑白负片：纸面 → 印放曝光（亮—暗）→ 反差号数（00–5，软—硬）
   - 彩色正片（反转片）：维持 D-39 收起卡片与「正片直扫」说明
4. **影调与色彩**（新增平铺分组 `PanelSection`，带分割线，**100% 命中负片缓存**）：
   - 彩色负片（光学 / 2383 / 底片直扫）与彩色正片（反转片）：
     1. **反差**（`−100 ~ +100`，柔—硬）
     2. **高光**（`−100 ~ +100`，左暗右亮：压低—提亮）
     3. **阴影**（`−100 ~ +100`，左暗右亮：压暗—提亮）
     4. **色彩**（`−100 ~ +100`，减淡—浓郁）
     5. **色彩深度**（`0 ~ 100`，附悬停说明：仅压深高饱和区域密度，保留中性灰与肤色）
   - 黑白负片：
     1. **高光**（`−100 ~ +100`，压低—提亮）
     2. **阴影**（`−100 ~ +100`，压暗—提亮）

### 5.2 交互与一致性细节

- **控件复用**：全部 7 项直接接入 `editor/param.rs`（`Param` 枚举扩充 7 个变体），自动获得等宽右对齐数值框、偏离默认值指示点、双击标签/滑块单独复位（记一步撤销）、拖动发 `Phase::Interactive` / 松手 `commit` 发 `Phase::Settled`（一次拖动算一步撤销，UX-03）。
- **「全部复位」**：复用 `EditState::default()` + 恢复 `document.baseline_exposure()`，7 项自动归 `0`。
- **按住 `\` 原图对比**：维持仅匹配 `film.exposure`（不动色温/色调与影调色彩），方便对比整体调色效果。
- **左侧实时缩略图选区**：`stock_gallery.build_states` 基于 `document.state()` 构建，自动同步反映用户的色温/色调与影调色彩设置。
- **中英双语（UX-08）**：在 `crates/spektrum-desktop/locales/app.yml` 补齐全部标签、读屏全称、两端方向标注与悬停解释的中英键，过 `src/locale/tests.rs` 完整性校验。

---

## 6. 施工顺序与验收门禁

### 6.1 分步实施计划（单会话闭环推进）

1. **阶段 1 · 书面规格与决定落档**：
   - 更新 `docs/specs/film-model.md`（新增第 27 节完整公式与精度表）、`docs/specs/film-data.md`（新增第 5.7 节 `EditState format = 9`）；
   - 更新 `docs/decisions.md`（新增 `D-42`，标注扩展 `D-29`、补充 `D-39`）、`docs/product/requirements.md`（修订 `SIM-03`）、`docs/architecture.md`（同步 `EditState` v9 与面板排布）。
2. **阶段 2 · `spektrum-core` 引擎与验证闭环**：
   - 落地 `edit` v9、`pipeline::StageCacheKey`、`film::model` / `reference` / `gpu` / WGSL / `probe_*.wgsl`；
   - 补齐下表全部单测与 GPU 逐级对比测试，双后端（macOS Metal + Linux Docker lavapipe）全绿。
3. **阶段 3 · `spektrum-desktop` 界面、微渐变令牌与中英双语**：
   - 扩展 `theme.rs` 色温/色调微渐变角色、`editor/param.rs`、`editor/mod.rs`（4 种模式分组展示与 `Param` 联动）、`locales/app.yml`；
   - 验证预设保存/加载、剪贴板粘贴、撤销重做、100% 缩放拖动色温无光晕接缝与黑白逐位灰度输出。
4. **阶段 4 · 性能基准、跨平台检查与收口**：
   - 跑全套提交前门禁 + M1 Pro 预览基准测试（`--target print` 与 `--target negative`），记录归档至 `docs/measurements/`；更新本方案文档状态与 `docs/roadmap.md`，自动提交到本地 `main`。

### 6.2 精度阈值与测试验收矩阵

| 验证维度 | 测试覆盖与通过标准 |
|---|---|
| **默认值零回归** | 全 `0` 参数下，全部 **32 张既有金样图** 与 **363 项 `chain-check`** 逐字节不变，禁止运行 `cargo update-golden`。 |
| **物理与数学不变量** | ① `white_balance_matrix(0, 0) == I`，非零时中灰光度亮度 $Y$ 误差 `< 1e-12`，且 `+temp` 暖（R↑ B↓）、`+tint` 品（G↓）；② `tone_shape` 全域严格单调、中灰处零偏移且 $C^2$ 光滑；③ Oklab 中性灰 $(g, g, g)$ 经任意 `saturation` / `color_depth` 严格保持 $R=G=B$（`< 1e-12`），`color_depth` 对浅肤色衰减 `< 0.05` 档、对高饱和色压深且零域外溢色；④ 黑白模式输出在任意非零 `temperature/tint/contrast/saturation/color_depth` + 非零 `highlights/shadows` 下严格逐位 `R = G = B`。 |
| **GPU vs f64 逐级对比（QA-01 / QA-02）** | 4 条路径（彩负光学 + 2383 LAD、彩负底片直扫、彩色反转片、黑白相纸）各自构造极端非零 7 项组合（如 `temp=+75, tint=-60, contrast=+50, highlights=-70, shadows=+65, saturation=+45, color_depth=80`），GPU 对 f64 参考全链误差 **≤ 1 个 10 位码值**（目标实测 `< 0.05` 码值），覆盖 Metal 与 Linux lavapipe 双后端。 |
| **缓存与分块零接缝（D-15 / D-21）** | ① 拖 `[tone]` 5 项时 `Pipeline::cache_hits` 递增（100% 命中 `NegativeStage` 缓存）；② 拖 `temperature` / `tint` 时 `StageCacheKey::Film` 与 `HalCacheKey` 均正确失效重算，100% 局部视口与 `render_tiled` 分块拼接相对整幅零接缝（≤ 0.1%）；③ `EditState` v1–v8 历史样本无损迁移至 v9、`FORMAT_9_SAMPLE` 逐字通过。 |
| **工具链与许可门禁** | `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features`（Metal + Docker lavapipe）、`cargo clippy -p spektrum-core --lib --target aarch64-apple-ios -- -D warnings`、双 `cargo deny` 全部通过。 |
| **性能验收（D-40 / PERF-03）** | M1 Pro 2560×1600 `--bench` 拖印放/影调 `p95 ≤ 8 ms`（稳守 120 Hz 加分线）、拖负片/色温守住 60 Hz 硬底线（引擎 `p95 ≤ 14 ms`），45 MP 分块出图 `≤ 2 s`，内存零泄漏。 |
