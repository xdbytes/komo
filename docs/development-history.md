# Spektrum 项目开发历程与演进总览

> 本文完整梳理 Spektrum 从 2026-11-21 启动到 2026-12-01 胶片仿真引擎及桌面/Web 双端基本成型之间的**开发脉络、关键里程碑、架构演进与格式版本接力**，为后续维护与新功能排期提供清晰的历史上下文。
>
> - 当前仍待完成的事项见 [roadmap.md](roadmap.md)；
> - 每项关键取舍的详细理由与重新考虑条件见 [decisions.md](decisions.md)；
> - 历次性能实测数据汇总见 [measurements/README.md](measurements/README.md)；
> - 历史阶段施工原稿归档于 [archive/plans/](archive/plans/)，独立审计报告位于 [../audits/](../audits/)。

---

## 1. 一句话看懂 Spektrum 是怎么开发出来的

Spektrum 遵循 **「先立验证闭环 → 再搭骨架通路 → 逐级落地物理光谱模型 → 扩充胶片品类与打磨成片画质 → 复用同一引擎向外拓展移动端底座与开源 Web 端 → 补齐基础调参与工业机械仪器 UI 定型」** 的演进路径：

```mermaid
flowchart LR
  M1["M1 骨架与验证闭环<br/>11-21 ~ 11-22"] --> M2["M2 端到端占位链<br/>11-22"]
  M2 --> M3["M3 光谱引擎与首对胶片<br/>11-22 ~ 11-23"]
  M3 --> M4["M4 空间效果/颗粒/分块<br/>11-24"]
  M4 --> M5["M5 完整暗房与导出<br/>11-24"]
  M5 --> Q1["桌面暗房重构 + iOS-M0a<br/>+ 审计第 1–3 批<br/>11-24 ~ 11-26"]
  Q1 --> EXP["胶片库扩容 34 款<br/>彩负 / 反转 / 黑白<br/>11-26"]
  EXP --> IQ["画质升级 Phase 1–4A<br/>直扫 / 色罩 / DIR / 瓦片颗粒<br/>11-26 ~ 11-27"]
  IQ --> WEB["开源 Web 端 W0–W4<br/>+ RAW 多 Worker 分带<br/>11-28 ~ 11-29"]
  WEB --> ADJ["基础调参 D-43 +<br/>工业机械仪器风 UI<br/>11-30 ~ 12-01"]
```

整个开发过程严格坚守四条工程方法论：
1. **洁净室与自行数字化（D-07、D-10）**：不读、不借鉴外部项目源码与数据；所有 34 款胶片/相纸与 4 片滤镜曲线全部自研 `spektrum-digitize` 从厂商公开手册 PDF 提取，并过三层自动化校验（叠图比对 → 手册自洽与同系核对 → 整链灰阶/色卡/MTF/颗粒度校验）。
2. **验证闭环先行（D-04、D-05）**：引擎每个环节都先写书面规格（`docs/specs/`）与 f64 CPU 参考实现，再写 WGSL 与 `probe*.wgsl` 逐级对比、固定金样图，在 macOS Metal 与 Linux Docker lavapipe 双后端验收。
3. **单一引擎真相源（D-03、D-38、D-42）**：桌面端、开源 Web 端、闭源移动端共用同一份纯宽松许可的 `spektrum-core`，外壳不自带任何图像处理或着色器副本。
4. **性能门禁与实测留档（D-40）**：每个重要阶段都跑真实预览基准与 45 MP 分块出图基准并落盘至 `docs/measurements/`，守住 60 Hz 预览硬底线（高刷机 120 Hz 加分）与 ≤ 2 s 全分辨率出图。

---

## 2. 分阶段演进大事记

### 阶段一：地基、验证闭环与端到端链路（M1–M2，2026-11-21 ~ 11-22）
- **M1 仓库骨架与验证闭环（D-01～D-09）**：
  - 确立桌面端采用 GPUI + `gpui-kit`（28 个 GPUI 系 crate 锁定源码 vendor 进仓库），预览走 GPUI `RenderImage` 图片通道（不做窗口叠放，D-02），GPU 管线统一 `wgpu + WGSL`（D-04）。
  - 在 M1 Pro 上测通 2560×1600 预览原型（p95 `4.18 ms`，连续拖动 10 分钟内存不涨，PERF-01/02）。
  - 以 `display_encode` v1 跑通首个「规格 → f64 参考 → WGSL → 逐级对比 → 金样图」验证闭环，删除桌面侧副本。
- **M2 引擎骨架与端到端链路（D-13～D-18）**：
  - 确立工作空间为**线性 Rec.2020、D65**（D-13），ICC 解析收归引擎（D-14），设计 `Stage` / `Pipeline`、可保存的 `EditState` v1 + `History` 无限步撤销、`Scheduler` + `RequestClock` + `DisplayGate`（D-15、D-16）。
  - 实现 `input_transform` v1 与占位曝光流水线、16 位 TIFF 导入（D-17）、`.spektrum` 附属文件自动保存与用户目录退路（D-18）、`rust-i18n` 中英双语框架（UX-08），并确认 `spektrum-core` 可编译到 `aarch64-apple-ios`。

### 阶段二：光谱胶片核心引擎与完整桌面暗房（M3–M5，2026-11-22 ~ 11-24）
- **M3 光谱胶片模型规格与第一对胶片（D-10、D-19～D-33）**：
  - macOS 预览接入 Display P3 色彩管理（`display_encode` v3 + `CAMetalLayer`）。
  - 引入 `rawler`（LGPL-2.1，仅限开源 `spektrum-raw`，D-20），自研 DNG 第 5 章线性化、ITU-T T.81 无损 JPEG（补齐重启标记支持）及第 7 章全部 14 种 OpcodeList；引擎实现 DNG 第 6 章相机色彩换算（`input_transform` v2，D-24）。
  - 编写 Rust 开发工具 `spektrum-digitize`，从官方手册矢量 PDF 自动定标抽线，建立三层校验体系与 `data/films/<id>.toml` 胶片包格式（D-27、D-32）。
  - 完成 L1–L5 光谱胶片模型（Jakob & Hanika 2019 固定亮度切片光谱重建 D-23、ANSI IT2.18-1996 Status A/M 密度计响应 D-26、中灰染料拆分 D-31、33³ 印放 / 65³ 扫描四面体 LUT），跑通第一对 **Kodak Portra 400 → Kodak Endura Premier**（D-19），固定 3 张真相机 CC0 DNG 金样图，通过 UX-01 检查点一（引擎 p95 `5.42 ms`）。
- **M4 空间效果、物理颗粒与按图块渲染（D-15、D-34、D-35，2026-11-24）**：
  - 开箱观感实验后默认相纸由 Endura Premier 换为 Portra Endura（D-34），拆出 `NegativeStage` / `PrintStage` 并缓存负片输出（D-21），启用负片拖动交互像素预算 `1536×960`（D-16、D-35）。
  - 落地 Frieser 乳剂散射、≤ 512 px 降采样片基反射光晕、Nelson/Hunt DIR 耦合剂效应与初版物理颗粒；整条流水线升级为按图块渲染（`input_transform` v3、`display_encode` v4、`render_region` / `render_tiled`），100% 视口与分块零接缝，45 MP 全链路出图实测 **`461.4 ms`**（PERF-03 目标 ≤ 2 s）。
- **M5 完整暗房体验与成品导出（D-36、D-37，2026-11-24）**：
  - 扩展支持透射电影正片 `Kodak VISION 2383`、6 个主流拜耳品牌 RAW（Canon/Nikon/Sony/Panasonic/Olympus-OM/Pentax，535 机型）、8 位图片导入（`input_transform` v4）、确定性自动测光、方案 A 负分量保亮度收域与 Windows/Linux 显示器 Matrix-TRC ICC（`display_encode` v5）、独立导出编码 `export_encode` v1（JPEG 95 / 16 位无损 TIFF + 自生成 ICC.1:2022 + 完整 EXIF/GPS）。
  - 桌面端按 D-37 定型专业暗房工作台布局：**左实时胶片缩略图选区 + 中暗房舞台（18% 中灰、按住 `\` 匹配曝光原图对比、自由缩放）+ 右参数工坊（实时直方图 + 预设 + 剪贴板）+ 底照片条**，移除独立的试条与胶片对比页面。

### 阶段三：移动端底座、深度审计精修与胶片库扩容至 34 款（2026-11-25 ~ 11-26）
- **排期原则与移动双轨架构（D-38、D-40）**：
  - 取消“1.0 之后才能做”的时间设限，将需求池改为随时按需推进；确立预览硬底线调整为 **60 Hz（p95 ≤ 16 ms）**，120 Hz 保留为高刷机型加分项（D-40）。
  - 确立单一私有移动端仓库 `spektrum-mobile`（iOS 先行 → 鸿蒙 / 安卓，纯 C ABI + `wgpu::Surface` 零拷贝，公开胶片包不加密，D-38），并在本仓库完成 **iOS-M0a** 引擎增强：`input_transform` v5 线性浮点输入、`RenderBudget` / `release_caches` / `trim_caches`、GPU 64 档直方图 `histogram` v1、结构化错误码 `code()`。
- **专项审计与第 1–3 批物理精修（D-20 补充二、D-24 补充二、D-35 补充一～四）**：
  - 依据独立审计报告 [2026-11-25-film-digitization-and-simulation-audit.md](../audits/2026-11-25-film-digitization-and-simulation-audit.md) 分三批落地：
    - 第 1 批：圆形各向同性三高斯片基光晕、像素区间积分乳剂散射、Status M → 染料量颗粒度口径与富士视觉密度口径修正；
    - 第 2 批：解析空间相关颗粒核、低分辨率格子无截断 DIR 大核、120 中画幅（645/66、67、69）；
    - 第 3 批：半格与 Super 16 画幅、自研方向 LMMSE + 绿引导残差插值拜耳去马赛克（替代 `rawler` PPG，CPSNR `38.8 → 41.8 dB`，`docs/specs/demosaic.md`）、Zhang & Brainard (2004) RAW 物理高光恢复（`input_transform` v6）。
- **胶片库扩容、反转片与黑白暗房（D-39，2026-11-26）**：
  - `spektrum-digitize` 补齐加密 PDF（空用户密码 RC4/AES）与 LZW 读取，全库扩容至 **34 款**（新增 4 彩负 + 3 彩纸 + **7 款经典彩色正片/反转片** + **3 款柯达黑白负片** + **2 款 Ilford 可变反差黑白相纸** + 4 片 Kodak WRATTEN 2 光学滤镜）。
  - 引擎新增反转片直扫路径（递减 Status A 反解、单标量曝光保留原厂白平衡；2026-12-04 改为三层锚点、0 档中灰按 D65 视觉中性，见阶段七）与黑白暗房路径（`film::bw`，光谱级镜头滤镜、Grade 00–5 32768 点反差号数表、单色银粒）。

### 阶段四：成片质量四阶段升级（Phase 1–4A，2026-11-26 ~ 11-27，D-41）
针对“默认出片偏素、静物负片卷间辨识度偏小”的核心痛点，按 D-41 实施四个闭环阶段：
- **Phase 1（开箱观感与输出链）**：取消 `Portra Endura` 一刀切绑定，改为按彩负品类智能匹配默认介质（人像 → `Supra Endura`、通用/高饱和 → `Endura Premier`、电影 → `VISION 2383`）；新增确定性**底片直扫**模式（`direct-scan-standard` / `direct-scan-soft`）；修复反转片 DIR 归零问题并加入温和 SDR 高光肩部；加入暗部 $C^1$ 低密度颗粒防偏置包络。
- **Phase 2（色彩化学核心）**：C-41 静物负片升级为从手册 `dmin` 物理推导的**有色成色剂（橘色色罩）副吸收抵消**模型（修订 D-31）；DIR 升级为**非线性竞争释放 + 前向中性补偿**（永久消除单调性报错、1D MTF 彻底解耦）与洁净室四档分卷不对称先验矩阵；从 4 份富士手册原生提取**第 4 青感层（CL）**并以零额外纹理打包入 `.w` 通道；胶片包升 `format = 4`（后按审计定为仅读 v4）。
- **Phase 3（暗房质感精修）**：`VISION 2383` 升级为官方 LAD 定时 + 5400 K 放映白适应 + 3 通道窄带加法印片灯；实体反射相纸新增可选纸面质感 `Clean / Glossy / Lustre / Matte`（`EditState` v8）；完成跨品牌颗粒锚点收口与回归门禁。
- **Phase 4A（物理毫米坐标瓦片颗粒 + 100% 性能优化）**：
  - 全量替换旧像素网格噪声为固定在胶片物理毫米坐标上的多速级晶体/染料云预计算瓦片（`grain.rs`、`grain_tile.wgsl`、`grain_bake.wgsl`）：Q14 `i32` 精确零均值 SAT（Tier 1）+ 自适应步长半精度 `Rgba16Float` 预烘焙 + 手动双线性（Tier 2）+ 3 层 3-着色互斥 $D_4$ 单纯形无缝拼接（审计后修正边长为 192 μm 消除重复周期，D-35 补充八～十）。
  - 同步落地 D-15 补充一（读取窗口不随贴边裁切变）与 D-40 补充一（100% 视口拖动中降分辨率、停手补全、两套尺寸中间纹理复用）。

### 阶段五：开源 Web 端在线暗房与多 Worker 分带解码（W0–W4，2026-11-28 ~ 11-29，D-42）
- **W0 Go/No-Go 真机闸门**：`spektrum-core` 完成 `wasm32` 兼容（`Stage: wgpu::WasmNotSend` + 4 处串行退路），在 M1 Pro 的 Chrome / Safari / Firefox 三浏览器一次跑通 Dedicated Worker + `OffscreenCanvas` WebGPU 零拷贝渲染，三端均稳锁 60 Hz 且 QA-02 ≤ 0.0027 码值。
- **W1 三层共享与双 Worker RAW 闭环**：抽出桌面与 Web 共用的 `crates/spektrum-photo`，下沉 `ParamSpec` 与 `StockGallery`；落地常驻 `spektrum-web-render.wasm`（零 `rawler`）与按需懒加载/用完 `terminate()` 回收内存的 `spektrum-web-raw.wasm`；在 `vendor/rawler-0.8.0` 打 2 行 `#[cfg(not(target_arch = "wasm32"))]` 补丁修通 Canon CR3 解码。
- **W2–W4 完整暗房、本地工作流与强 SEO 静态站点**：落地 React 19 + TS + Tailwind 完整暗房、OPFS/IDB 3D LUT 缓存（`film/cache_io.rs`）、无限制 JPEG 95 / 16 位 TIFF 导出、Chrome/Edge 目录授权旁写 `.spektrum`、URL Hash 配方分享、Service Worker 离线可用、构建期 SSG 预渲染 **76 个双语路由**（含 68 个胶片/相纸 SEO 页，无内置样张，零第三方 CDN，严格 CSP）。
- **RAW 多 Worker 分带并行解码（D-42 补充三）**：将高光恢复挪进 `spektrum-raw` 流水线（裁切量化 → 高光恢复 → 转向），实现 1 协调 + 至多 6 带 Worker 并行解码（不用 `SharedArrayBuffer` / COOP-COEP），M1 Pro Chrome 解 61 MP ARW 从 ~6.0 s 降至 **2.06–2.43 s** 且与单 Worker 逐位相同。

### 阶段六：基础调参定稿与工业机械仪器风 UI 统一重构（2026-11-30 ~ 12-01，D-43、D-44）
- **品牌图标升级**：`assets/logo/icon.svg` 2026-11-30 升级为「暗房红晕 / Darkroom Halation」方案；2026-12-02 配合四端工业机械仪器风升级为「中性暗钛镜腔红晕」定稿并同步至桌面端、Web 端、官网与 iOS AppIcon（原无镜腔版归档于 `assets/logo/variants/icon-darkroom-halation.svg`）。
- **基础调参扩展与既有参数重构（D-43）**：
  - 新增 7 项基础参数：入片前相对 Bradford **色温 / 色调** + 后段**反差 / 高光 / 阴影 / Oklab 色彩 / 色彩深度**；删除离散 5 档场景光源 `SceneLight`；DIR 下沉为后台恒定 `1.0` 运行并移除滑块。
  - 重做光晕算法：输入转换升 **v7** 新增打开照片时一次计算的“两组统计” `halation_stats`；光晕改为高光软阈值 + 只加溢出 + 0–100 整数刻度（默认 25，实拍定稿 `g0` 系数 `0.18`、`g_max = 1.30`），全模式共用光晕低频图。
  - `EditState` 升至 **`format = 9`**（v1–v8 无损迁移），Web 配方链接升 **`v: 2`**（兼容 `v: 1`），桌面与 Web 同步完成四阶段交付与性能基准回归。
- **双端 UI 统一重构为「工业机械仪器风」（D-44，2026-12-01）**：
  - 桌面端（GPUI，`theme.rs` + `ui/instrument.rs`）与 Web 端（React + Tailwind，`tokens.css` + 68 个 SEO 页）全面告别毛玻璃与彩色渐变滑轨，升级为 **Silver 银白浅色（默认）/ Titanium 暗钛深色** 双主题不透明哑光金属机身、CNC 刻槽与凹槽、阳极氧化深炭观片舱、精密立式推子与唯一正红信号色。

### 阶段七：光谱重建统计校正（2026-12-03 ~ 12-05，D-45）
- **胶片仿真质量审计**（`audits/2026-12-03-film-simulation-quality-audit.md`）发现 JH 光谱重建的误差有方向，经方案甲原型与 USGS + NIST 外部数据实测后落地 **D-45**：`film::residual` 用 1688 条实测反射率（皮肤占 20%）拟合一份和胶片无关的对数残差场（二次式 + 软锚定、保色、凸包外淡出），建曝光表前校正 12675 个节点光谱；11 个组合平均印片色差 CIE 224 4.32 → 2.63、CIE 13.3 3.24 → 1.45（两套都只当检验）。调色温、色调时按原图颜色取校正，中灰滑块响应逐位不变。训练数据与来源进 `data/reconstruction/`，金样图与 `chain.toml` 重新生成；第三层校验的卷间区分度门限改为和真光谱比、色相偏移平均上限放到 22°（项目所有者定）。
- **反转片中灰改为 D65 视觉中性（2026-12-04，D-39 第 3 点修订）**：同一份审计第二节第 2 项查出 7 款反转片 0 档中灰带原厂色偏（CIEDE2000 3.25–9.34，Status A 中性在 D65 下并不中性）。项目所有者选方案丙：每层沿曝光轴各平移一点（`layer_shift`，相当于 CC 滤色片，曲线形状、Dmin、Dmax 不动），由 `spektrum-digitize pack` 按胶片包自身染料光谱牛顿法解出（`log_h_ref = "auto_neutral"`），中灰偏差降到 ≤ 0.0003；DIR 中性补偿沿平移后的灰线建表，均匀灰的 DIR 仍为零。胶片包加可选字段、不升版；负片逐位不变。第三层校验同时把引擎 MTF 改为按同幅度的大面积响应归一化（去掉 ±0.005 中心差分带来的约 0.5% 假象）。7 款反转片包、`chain.toml` 与金样图重新生成；移动端要随引擎更新。
- **Gold 200 蓝层鼓包修平（2026-12-04，D-10 补充）**：复核数字化数据时，查出 Gold 200 手册（E-7022）的蓝层特性曲线在 Log H Ref 处有一个 0.034 D 的 S 形鼓包（同图红、绿 ≤ 0.009），让中灰以外的灰偏黄、蓝天偏淡。项目所有者看过实拍对照图后定为画图痕迹、抹平：`stocks.toml` 新增 `characteristic_smoothing`，`pack` 用窗口外读数的三次最小二乘局部修平，读数原样不动（胶片数据规格第 2 节）。配 Endura Premier 的中间调灰阶最大 ΔE00 3.36 → 0.93；卷间辨识度真光谱那一半因此 3.257 → 3.194，门限由 3.2 降到 3.1（项目所有者定，D-45 第 5 点补充）。
- **D-45 加天光颜色带（2026-12-05，D-45 第 6 点）**：
  - 起因：E-6 蓝天偏紫的排查查出，统计校正把天光、天光照的阴影当成了蓝颜料，照颜料在 650 nm 以后回升的样子给红层加曝光。所有胶片的蓝天往品红偏 10–18°；冷光下拿色温纠白平衡的灰卡也跟着偏暖。
  - 原型：先在临时副本里试“天光颜色带”和“训练集加天光样本重新拟合”两种改法，按项目所有者定的五条标准出报告和对照图（`bench-out/2026-12-04-d45-sky-mask/`，本地，不进仓库）。所有者定按颜色带修，不撤 D-45。
  - 做法：`film::residual::sky_mask` 在瑞利家族的色度方向（199.0°–209.1°，青一侧 15°–22°、品红一侧 10°–16° 斜坡）、彩度 0.19–0.22 以内关掉校正，那里的节点就是 JH 光谱本身。
  - 结果：天光回到和不校正时逐位相同；CIE 224、CIE 13.3 的改进保住 86%、83%，皮肤不变；冷光纠白平衡的偏暖 8000 K 降到 0.7–1.35；53 张实拍的蓝天品红偏 +11–13° → +1.5°。
  - 代价：和天空同色的蓝色物体退回不校正时的水平。
  - 校验：第三层校验每对加一项天光重建（322 → 363 项），金样图和 `chain.toml` 重新生成；移动端要随引擎更新。

---

## 3. 核心格式与规格版本演进总表

### 3.1 `EditState`（`.spektrum` 存档格式）v1 → v9

| 版本 | 引入日期与里程碑 | 核心变化 | 向后兼容迁移 |
|---:|---|---|---|
| **v1** | 2026-11-22（M2） | 占位曝光 `[exposure] ev` | — |
| **v2** | 2026-11-23（M3） | 正式胶片链：`[film] stock / exposure`，`[print] paper / exposure / cyan / magenta / yellow` | `ev` 迁入 `[film] exposure` |
| **v3** | 2026-11-24（M4） | `[film]` 加 `halation`、`dir`、`grain`（默认 1.0）；默认相纸改 `kodak-portra-endura` | 缺省取默认 |
| **v4** | 2026-11-25（第 2 批） | `[film]` 加 `frame`（135 / 645·66 / 67 / 69） | 缺省按 `135` |
| **v5** | 2026-11-26（扩容阶段 3） | 黑白暗房：`[film] bw_filter`，`[print] bw_paper / bw_grade` | 缺省取默认 |
| **v6** | 2026-11-26（第 3 批） | `frame` 增 `half` / `super16`；`[film]` 曾加 `light`（已于 v9 删除） | 缺省取默认 |
| **v7** | 2026-11-26（Phase 1） | 默认相纸改 `kodak-supra-endura`；`[print] paper` 识别内置 `direct-scan-standard` / `soft` | 原值保留 |
| **v8** | 2026-11-27（Phase 3） | `[print]` 加反射纸面质感 `surface`（`clean` / `glossy` / `lustre` / `matte`） | 缺省按 `clean` |
| **v9** | 2026-11-30（D-43） | `[film]` 加 `temperature` / `tint`，删 `light` / `dir`，`halation` 改 `0–100`（默认 25）；新开 `[tone]` 5 项 | `migrate_8_to_9` 静默去 `light`/`dir`，旧 `halation × 25` |

### 3.2 `FilmStock`（胶片包）v1 → v4

| 版本 | 引入日期与里程碑 | 核心变化 |
|---:|---|---|
| **v1** | 2026-11-23（M3） | 380–780 nm 每 5 nm 光谱数据、特性曲线折线、出处与许可 |
| **v2** | 2026-11-24（M4） | 新增 `[spatial]`（MTF 拟合散射/DIR、光晕）与 `[granularity]`（48 μm 颗粒度曲线） |
| **v3** | 2026-11-26（扩容阶段 3） | 支持 `bw_negative`（含 `[filters]` 光谱）与 `bw_paper`（多号数曲线族）；Phase 1 增可选 `recommended_paper` |
| **v4** | 2026-11-26（Phase 2） | C-41 色罩抵消净染料、非线性 DIR 参数（`dir_kappa`/`dir_gamma`）与归一化释放量口径、富士第 4 青感层 `[spectral.donor]` / `[spatial.donor]`；2026-11-27 起引擎仅读 v4（D-41 补充六）；2026-12-04 反转片加可选 `layer_shift`（三层锚点，不升版，D-39 修订） |

### 3.3 输入转换与显示编码版本演进

- **`input_transform`**：`v1`（16 位 TIFF）→ `v2`（DNG 第 6 章相机色彩）→ `v3`（图块区域 `transform_region`）→ `v4`（8 位 `rgba8uint`）→ `v5`（线性浮点 `rgba16/32float`）→ `v6`（RAW 高光恢复 + A 通道分母）→ **`v7`**（光晕源两组统计 `halation_stats`）。
- **`display_encode`**：`v1`（sRGB 线性输入）→ `v2`（Rec.2020 工作空间）→ `v3`（Display P3 输出）→ `v4`（图块偏移 `tile_origin`）→ **`v5`**（方案 A 负分量保亮度收域 + 自定义显示器 Matrix-TRC ICC）。
