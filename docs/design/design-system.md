# Spektrum 跨平台统一设计系统（工业机械仪器风 · Industrial Mechanical Instrument）

> **最高视觉宪法（四端总纲，2026-12-02 确立）**。覆盖 **桌面客户端（GPUI）**、**Web 端在线暗房（React + Tailwind）**、**独立官网（`spektrum-site`，Astro 7 + Tailwind v4）** 与 **iOS 原生移动端（`spektrum-mobile`，SwiftUI）**，并预留 Android（Kotlin / Compose）与鸿蒙（ArkTS / ArkUI）扩展通道。
>
> **唯一令牌真相源**：[tokens.json](tokens.json)（W3C DTCG 格式）→ 由 [`scripts/gen-design-tokens.py`](../../scripts/gen-design-tokens.py) 单向生成各端代码文件，并通过 `--check` 防漂移校验。

---

## 1. 最高审美准则（不可妥协）

> **设计规范原文**：
> 采用银白工业机械仪器风，浅银灰哑光金属底色，用细线、浅凹槽和轻微顶边高光做模块分区与按键凹凸感，小圆角；正文深炭黑，标签简短克制，数值统一用等宽字体；整屏克制留白，只用极少量正红（`#C83322`）标出当前状态或刻度，一屏最多一个深色主按钮，不用花哨彩色渐变和发光装饰。

并同时提供对称的 **暗钛深色（Titanium，默认）** 与 **银白浅色（Silver）** 双主题（默认 Titanium，支持双主题实时切换与本地持久化，零首屏闪烁）：

1. **纯中性暗钛与轻暖自然银双主题**：
   - **暗钛深色（Titanium，默认）**：严格零饱和（`Saturation = 0`）黑漆暗钛哑光机身 `#1A1A1A` + 象牙银白正文 `#EDEDED`；
   - **银白浅色（Silver）**：轻暖自然银哑光阳极氧化金属机身 `#E6E5E0`（蓝通道微收 3–5 级，抵消 D65 广色域屏视觉冷偏，呈现自然铝银质感）+ 深炭正文 `#1F1F1D`；
   - **照片评色区绝对零色偏**：无论银白还是暗钛机身，照片画布正后方衬底（`stageMat`）始终严格保持 `R = G = B`（`Saturation = 0`）且 100% 不透明。
2. **深炭黑光学观片舱（Color-Critical Viewing Chamber）**：
   - 无论银白浅色还是暗钛深色机身，照片、样张前后对比与实时取景画面外围始终包裹阳极氧化深炭观片框（Silver `#232426` / Titanium `#0B0B0B`）与 100% 不透明中性深炭衬底，将成像面与机身彻底隔离。
   - 观片舱内部叠层 HUD 铭牌恒定深炭半透明（`rgba(23, 23, 23, 0.84)` + `#F5F5F5`），不受机身浅深切换影响。
3. **一屏最多一个高对比实心主按钮（银机墨键 / 黑机银键）**：
   - Silver 机身配柔和墨灰主按钮（`#2D2F33` 底 / `#F6F5F2` 字）；
   - Titanium 机身配哑光银白主按钮（`#EAEAEA` 底 / `#141414` 字）；
   - 任何单屏视口内**绝不同时出现两个或以上实心主按钮**（例如官网顶栏导航使用实体机械次按钮，把唯一实心主按钮留给 Hero 首屏主 CTA；移动端相机页留给中央机械快门内芯；暗房页留给顶栏「导出」）。
4. **极少量正红信号色（`#C83322` / `#D83A28`）**：
   - Silver 精确 `#C83322`，Titanium 同色相微提亮度至 `#D83A28` 以保暗底清晰对比度；
   - **仅限 7 类精密信号场景**：当前运行状态微点（`4–6 px`）、刻度游标与基准针、推子偏离基准的偏移段与推子帽准星、选中卡片左侧 `2.5 px` 细竖标与右上微点、次级筛选/步骤栏下方 `2 px` 短标尺杠、直方图溢出警示点、破坏性确认。**禁止将大段标题、整块卡片背景或装饰图形染红**。
5. **数值强制等宽、标签简短克制**：
   - 所有曝光档数（`+0.3 EV`）、波长（`380–780 nm`）、色温（`5500K`）、光圈/快门/ISO、工艺编号（`C-41` / `E-6` / `B&W` / `ECN-2` / `RA-4`）、版本号与像素尺寸强制采用等宽字体 + `tabular-nums`，数值跳动时对齐脊线纹丝不动。

---

## 2. 三层跨平台架构

Spektrum 的跨端一致性不是“桌面界面硬缩到手机”或“官网硬搬工具栏”，而是严格分层：

| 层级 | 范围 | 跨端策略 |
|---|---|---|
| **L1 · 品牌不可变层** | 双主题中性灰阶色板、5 大机械材质原语、小圆角体系、正红信号纪律、一屏单主按钮、等宽数值排版、深炭光学观片舱 | **四端 100% 强制一致**，全部源自 `docs/design/tokens.json` |
| **L2 · 端形态密度层** | `desktop`（高密度暗房工作台：40 px 顶栏 / 36 px 页头 / 26 px 控件）<br>`marketing`（精密仪器画册：56 px 顶栏 / 64 px 节距 / 36–42 px 按钮 / 大留白）<br>`mobile`（拇指单手热区：36 px 仪器顶栏 / ≥42 pt 触控键 / 76 pt 机械快门） | 按设备交互距离与阅读节奏分档定义在 `tokens.json#density` |
| **L3 · 平台原生惯例层** | macOS 交通灯与窗口菜单、Web 路由与 SEO / File System Access、iOS `CoreHaptics` 与底部安全区、Android/鸿蒙系统导航栏 | 保持各平台原生习惯，但外观材质与色彩严格归口 L1 |

---

## 3. 五大统一机械材质原语

| 原语名称 | 桌面（GPUI） | Web / 官网（CSS） | iOS（SwiftUI） | 材质配方与使用场景 |
|---|---|---|---|---|
| **1. `InstrumentDivider`** | `InstrumentDivider` | `.cnc-divider` / `.cnc-divider-v` | `InstrumentDivider()` | `1 px`（iOS `0.5 pt`）暗刻缝 + 紧贴下/右侧亮底唇，用于模块与组间 CNC 铣削接缝 |
| **2. `Recessed` / `RecessedDeep`** | `InstrumentTier::Recessed` / `RecessedDeep` | `.instrument-recessed` / `.instrument-recessed-deep` | `.instrumentRecessed(deep:)` | 略深于底色的哑光凹槽 + 上暗下亮内倒角，用于直方图窗、推子轨道、分段底槽、等宽规格槽、工艺微铭牌、EV 刻度尺槽 |
| **3. `Keycap` / `KeycapActive`** | `InstrumentTier::Keycap` / `KeycapActive` | `.instrument-keycap` / `.instrument-keycap-active` | `.instrumentKey(isActive:)` | 略亮于底色的哑光金属面 + `1 px` 顶边受光高光 + 极细外轮廓 + 短促 `1 px` 底影，用于实体机械键、胶片铭牌卡、分组模块 |
| **4. `PrimaryAction`** | `primary.background` | `.instrument-primary` / `.inst-btn-primary` | `.instrumentPrimaryButton()` | 每屏唯一高对比实心主按钮（银机黑键 `#262626/#F5F5F5`；黑机银键 `#EAEAEA/#141414`） |
| **5. `ViewingChamber`** | `InstrumentTier::ViewingBezel` | `.instrument-bezel` | `StudioTheme.bezelBg` | `6 px` 圆角深炭阳极氧化外框 + `4 px` 圆角 100% 不透明中性深炭画布衬底 + 内部恒定深炭 HUD 铭牌 |

---

## 4. 核心双主题语义色板与圆角尺度（摘要，权威见 `tokens.json`）

| 语义令牌 | Silver（轻暖自然银） | Titanium（默认 · 暗钛深色） | 核心用途 |
|---|---|---|---|
| `chassisBg` | `#E6E5E0` | `#1A1A1A` | 主机身底板 |
| `surfacePanel` | `#E1E0DB` | `#202020` | 侧栏、顶部仪器栏、底部工坊面板 |
| `surfaceRecessed` | `#D4D3CE` | `#111111` | CNC 浅凹槽、分段底座、工艺微铭牌、规格槽 |
| `surfaceRecessedDeep` | `#C9C8C3` | `#0C0C0C` | CNC 深凹槽、直方图窗、机械滑块凹槽轨 |
| `surfaceKey` | `#F3F2EE` | `#292929` | 实体凸起按键、胶片卡片、分组模块 |
| `surfaceActive` | `#FAF9F5` | `#363636` | 选中态实体键面、分段选中滑块 |
| `faderCapFill` | `#FAF9F5` | `#424242` | 机械推子帽表面 |
| `primaryButtonBg` / `Fg` | `#2D2F33` / `#F6F5F2` | `#EAEAEA` / `#141414` | 每屏最多一个实心主按钮 |
| `bezelBg` | `#232426` | `#0B0B0B` | 深炭阳极氧化光学观片舱外框 |
| `textPrimary` / `Secondary` / `Tertiary` | `#1F1F1D` / `#595854` / `#84837E` | `#EDEDED` / `#9A9A9A` / `#666666` | 正文、简短标签、刻度与辅助文字 |
| `accentRed` | `#C83322` | `#D83A28` | 唯一正红信号色 |

**精密小圆角体系**：
- `pane / dialog / card`：`6 px`（移动端分组模块 `7 pt`，底部抽屉顶圆角 `14 pt` 贴合真机圆角）
- `paneInner / control`（按键、胶片卡、凹槽底座）：`5 px`
- `canvas`（观片舱内画布）：`4 px`
- `segment / badge`（内嵌选中块、工艺微标）：`3.5 px`
- `faderCap`（机械推子帽）：`3 px`

---

## 5. 核心组件解剖规范

1. **精密机械推子（Slider / Fader）**：
   - `5 px` 深凹槽轨道（`surfaceRecessedDeep` + 扎实的上暗下亮 CNC 内倒角）+ 垂直基准刻线 + 从基准到当前值的偏移段（**偏离基准时亮起正红 `#C83322` / `#D83A28` 信号条，归零复位即消失**，严禁彩色渐变轨道）；
   - 立式小圆角矩形推子帽（`3 px` 圆角、`faderCapFill`、顶边高光 + 加强细框 + 短硬 `1.5 px` 立体落影），正中垂直准星线（基准位中性灰，偏离基准变正红）；
   - 右侧等宽数值框嵌于浅凹槽，偏离基准时转正红并在标签旁点亮 `4 px` 红点。
2. **直方图示波窗（Histogram）**：
   - 嵌入 `surfaceRecessedDeep` 深凹槽，绘 1/4、1/2、3/4 细刻度网格；中性亮度主导包络 + 极克制低饱和 RGB 细轮廓线；左右暗/高光溢出指示点触发时点亮正红。
3. **胶片 / 相纸实体铭牌卡（Film Card）**：
   - `5–6 px` 小圆角 `Keycap` 实体卡片；附等宽凹槽工艺微标（`C-41` / `E-6` / `B&W` / `ECN-2` / `RA-4` / `SCAN` / `CINE`）；
   - 选中态切至 `surfaceActive` + `hairlineBorderActive`，并在左侧落 `2.5 px` 正红细竖标（需要时右上角配 `4.5 px` 正红微点）。
4. **凹槽分段器与标尺筛选栏（Segmented / Ruler Tabs）**：
   - 互斥档位使用 CNC 浅凹槽底座 + 内部凸起 `KeycapActive` 块；
   - 分类筛选与步骤条采用底部 `InstrumentDivider` 刻线 + 激活项下方 `2 px` 正红短标尺杠（不滥用深色主按钮）。
5. **深炭光学观片舱与前后对比（Viewing Chamber / Before-After）**：
   - `6 px` 圆角 `bezelBg` 阳极氧化外框（内边距 `4–6 px`）包裹 `4 px` 圆角成像画布；
   - 对比拉杆采用小圆角竖向精密机械推子帽（非圆胖大圆球），中央一道 `1.5 px` 正红准星刻线，左上/右上恒定深炭小圆角 HUD 铭牌，下方配 CNC 凹槽等宽比例刻度栏。
6. **弹窗体系（Dialogs / Sheets）**：
   - 哑光不透明面板底色 + 加强细轮廓 + 顶边高光 + 头部 CNC 刻槽分隔线；内部分组采用 `Keycap` 实体模块或 `InstrumentDivider`，拒绝大面积毛玻璃与漂浮重投影。

---

## 6. 官网工业仪器画册化规范（`spektrum-site`）

官网不是 SaaS 落地页，而是 **精密光学仪器的出厂说明书与规格画册**：
- **大留白节奏**：章节之间以宽裕呼吸空间 + 贯穿 `InstrumentDivider` 分割，杜绝密集堆砌与彩色英雄渐变背景；
- **顶栏纪律**：`Header` 保持浅银/暗钛哑光金属栏 + 底沿 CNC 刻槽；导航链接、语言键、主题键与「打开在线暗房」入口统一使用克制的实体机械按键/刻槽态，把首屏唯一高对比实心主按钮留给页面主 CTA；
- **样张必入观片舱**：所有实拍对比样张与成品画面一律嵌于 `bezelBg` 深炭观片舱，并附等宽型号铭牌；
- **图鉴与规格等宽化**：34 款胶片图鉴卡统一展示 `C-41` / `E-6` / `B&W` / `ECN-2` / `RA-4` 工艺微标，技术参数与手册出处排布为 CNC 凹槽规格表。

---

## 7. 跨仓库令牌同步机制与防漂移校验

| 仓库 | 生成文件 | 生成 / 同步命令 |
|---|---|---|
| `spektrum`（源） | `crates/spektrum-desktop/src/theme_tokens.rs`<br>`web/src/styles/tokens.css` | `python3 scripts/gen-design-tokens.py`<br>`python3 scripts/gen-design-tokens.py --check` |
| `spektrum-site` | `src/styles/tokens.css` | `pnpm sync`（内部调用 `../spektrum/scripts/gen-design-tokens.py --emit-css src/styles/tokens.css`） |
| `spektrum-mobile` | `apple/Spektrum/Sources/DesignSystem/StudioThemeTokens.swift` | `python3 ../spektrum/scripts/gen-design-tokens.py --emit-swift apple/Spektrum/Sources/DesignSystem/StudioThemeTokens.swift` |
| Android / 鸿蒙（预留） | `StudioThemeTokens.kt` / `StudioThemeTokens.ets` | `--emit-kotlin <path>` / `--emit-arkts <path>` |

---

## 8. 十大 UI 反模式红线清单（开发与 AI 自查）

每次界面改动提交前逐条核对，违反任一条即视为不合格：

1. **禁止手写散落色值**：视图与样式文件中严禁硬编码 hex / rgb / hsl（照片内容与品牌矢量图除外），所有颜色必须引用生成的令牌层。
2. **禁止彩色渐变与霓虹发光**：严禁背景渐变、按钮渐变、彩虹滑轨、彩色光晕（`box-shadow` 彩色扩散）与玻璃发光描边。
3. **禁止一屏多主按钮**：同一首屏/同一视口内严禁出现 2 个及以上高对比实心主按钮。
4. **禁止滥用正红**：严禁将大号主标题文字、长段落、整块卡片底色或非状态装饰元素染为正红 `#C83322` / `#D83A28`。
5. **禁止机身带色偏**：严禁在中性灰阶中混入暖米黄或冷蓝灰（所有机身/面板/凹槽/衬底色须保持 Saturation = 0）。
6. **禁止裸贴照片于浅银底面**：照片画布、取景流与对比样张外围必须有深炭阳极氧化观片舱与 100% 不透明中性衬底隔离。
7. **禁止圆胖大胶囊与重阴影**：常规控件圆角严格控制在 `3–7 px`（仅移动端底部抽屉顶圆角允许 `14 pt`），按钮投影仅限短促 `1 px` 底影，严禁浮夸毛玻璃与深厚软投影。
8. **禁止比例字体排数值**：所有参数值、版本号、尺寸、EXIF、比例读数必须启用等宽字体与 `tabular-nums`。
9. **禁止手改生成令牌文件**：`theme_tokens.rs`、`tokens.css`、`StudioThemeTokens.swift` 一律由 `gen-design-tokens.py` 生成，改值必须先改 `docs/design/tokens.json` 再重新生成。
10. **禁止单端漂移**：修改令牌或共享交互原语时，须同步校验并通过 `python3 scripts/gen-design-tokens.py --check`，确保桌面端、Web 端、官网与移动端保持同一视觉血统。

---

## 9. 分端特化规范索引

- 桌面端与 Web 端暗房特化布局与双端差异：[desktop-ui.md](desktop-ui.md)
- iOS 移动端相机、暗房与触觉特化规范：`../spektrum-mobile/docs/design/ios-ui.md`
