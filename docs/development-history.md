# Komo 项目开发历程与演进总览

> 本文完整梳理 Komo 从 2026-11-21 启动到 2026-12-01 胶片仿真引擎及桌面/Web 双端基本成型之间的**开发脉络、关键里程碑、架构演进与格式版本接力**，为后续维护与新功能排期提供清晰的历史上下文。
>
> - 当前仍待完成的事项见 [roadmap.md](roadmap.md)；
> - 每项关键取舍的详细理由与重新考虑条件见 [decisions.md](decisions.md)；
> - 历次性能实测数据汇总见 [measurements/README.md](measurements/README.md)；
> - 历史阶段施工原稿归档于 [archive/plans/](archive/plans/)，独立审计报告位于 [../audits/](../audits/)。

---

## 1. 一句话看懂 Komo 是怎么开发出来的

Komo 遵循 **「先立验证闭环 → 再搭骨架通路 → 逐级落地物理光谱模型 → 扩充胶片品类与打磨成片画质 → 复用同一引擎向外拓展移动端底座与开源 Web 端 → 补齐基础调参与工业机械仪器 UI 定型」** 的演进路径：

```mermaid
flowchart LR
  M1["M1 骨架与验证闭环<br/>11-21 ~ 11-22"] --> M2["M2 端到端占位链<br/>11-22"]
  M2 --> M3["M3 光谱引擎与首对胶片<br/>11-22 ~ 11-23"]
  M3 --> M4["M4 空间效果/颗粒/分块<br/>11-24"]
  M4 --> M5["M5 完整暗房与导出<br/>11-24"]
  M5 --> Q1["桌面暗房重构 + iOS-M0a<br/>+ 审计第 1–3 批<br/>11-24 ~ 11-26"]
  Q1 --> EXP["胶片库扩容 34 款<br/>彩负 / 反转 / 黑白<br/>11-26"]
  EXP --> IQ["画质升级 Phase 1–4A<br/>直扫 / 色罩 / DIR / 瓦片颗粒（已撤回）<br/>11-26 ~ 11-27"]
  IQ --> WEB["开源 Web 端 W0–W4<br/>+ RAW 多 Worker 分带<br/>11-28 ~ 11-29"]
  WEB --> ADJ["基础调参 D-43 +<br/>工业机械仪器风 UI<br/>11-30 ~ 12-01"]
```

整个开发过程严格坚守四条工程方法论：
1. **洁净室与自行数字化（D-07、D-10）**：不读、不借鉴外部项目源码与数据；所有 34 款胶片/相纸与 4 片滤镜曲线全部自研 `komo-digitize` 从厂商公开手册 PDF 提取，并过三层自动化校验（叠图比对 → 手册自洽与同系核对 → 整链灰阶/色卡/MTF/颗粒度校验）。
2. **验证闭环先行（D-04、D-05）**：引擎每个环节都先写书面规格（`docs/specs/`）与 f64 CPU 参考实现，再写 WGSL 与 `probe*.wgsl` 逐级对比、固定金样图，在 macOS Metal 与 Linux Docker lavapipe 双后端验收。
3. **单一引擎真相源（D-03、D-38、D-42）**：桌面端、开源 Web 端、闭源移动端共用同一份纯宽松许可的 `komo-core`，外壳不自带任何图像处理或着色器副本。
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
  - 实现 `input_transform` v1 与占位曝光流水线、16 位 TIFF 导入（D-17）、`.komo` 附属文件自动保存与用户目录退路（D-18）、`rust-i18n` 中英双语框架（UX-08），并确认 `komo-core` 可编译到 `aarch64-apple-ios`。

### 阶段二：光谱胶片核心引擎与完整桌面暗房（M3–M5，2026-11-22 ~ 11-24）
- **M3 光谱胶片模型规格与第一对胶片（D-10、D-19～D-33）**：
  - macOS 预览接入 Display P3 色彩管理（`display_encode` v3 + `CAMetalLayer`）。
  - 引入 `rawler`（LGPL-2.1，仅限开源 `komo-raw`，D-20），自研 DNG 第 5 章线性化、ITU-T T.81 无损 JPEG（补齐重启标记支持）及第 7 章全部 14 种 OpcodeList；引擎实现 DNG 第 6 章相机色彩换算（`input_transform` v2，D-24）。
  - 编写 Rust 开发工具 `komo-digitize`，从官方手册矢量 PDF 自动定标抽线，建立三层校验体系与 `data/films/<id>.toml` 胶片包格式（D-27、D-32）。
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
  - 确立单一私有移动端仓库 `komo-mobile`（iOS 先行 → 鸿蒙 / 安卓，纯 C ABI + `wgpu::Surface` 零拷贝，公开胶片包不加密，D-38），并在本仓库完成 **iOS-M0a** 引擎增强：`input_transform` v5 线性浮点输入、`RenderBudget` / `release_caches` / `trim_caches`、GPU 64 档直方图 `histogram` v1、结构化错误码 `code()`。
- **专项审计与第 1–3 批物理精修（D-20 补充二、D-24 补充二、D-35 补充一～四）**：
  - 依据独立审计报告 [2026-11-25-film-digitization-and-simulation-audit.md](../audits/2026-11-25-film-digitization-and-simulation-audit.md) 分三批落地：
    - 第 1 批：圆形各向同性三高斯片基光晕、像素区间积分乳剂散射、Status M → 染料量颗粒度口径与富士视觉密度口径修正；
    - 第 2 批：解析空间相关颗粒核、低分辨率格子无截断 DIR 大核、120 中画幅（645/66、67、69）；
    - 第 3 批：半格与 Super 16 画幅、自研方向 LMMSE + 绿引导残差插值拜耳去马赛克（替代 `rawler` PPG，CPSNR `38.8 → 41.8 dB`，`docs/specs/demosaic.md`）、Zhang & Brainard (2004) RAW 物理高光恢复（`input_transform` v6）。
- **胶片库扩容、反转片与黑白暗房（D-39，2026-11-26）**：
  - `komo-digitize` 补齐加密 PDF（空用户密码 RC4/AES）与 LZW 读取，全库扩容至 **34 款**（新增 4 彩负 + 3 彩纸 + **7 款经典彩色正片/反转片** + **3 款柯达黑白负片** + **2 款 Ilford 可变反差黑白相纸** + 4 片 Kodak WRATTEN 2 光学滤镜）。
  - 引擎新增反转片直扫路径（递减 Status A 反解、单标量曝光保留原厂白平衡；2026-12-04 改为三层锚点、0 档中灰按 D65 视觉中性，见阶段七）与黑白暗房路径（`film::bw`，光谱级镜头滤镜、Grade 00–5 32768 点反差号数表、单色银粒）。

### 阶段四：成片质量四阶段升级（Phase 1–4A，2026-11-26 ~ 11-27，D-41）
针对“默认出片偏素、静物负片卷间辨识度偏小”的核心痛点，按 D-41 实施四个闭环阶段：
- **Phase 1（开箱观感与输出链）**：取消 `Portra Endura` 一刀切绑定，改为按彩负品类智能匹配默认介质（人像 → `Supra Endura`、通用/高饱和 → `Endura Premier`、电影 → `VISION 2383`）；新增确定性**底片直扫**模式（`direct-scan-standard` / `direct-scan-soft`）；修复反转片 DIR 归零问题并加入温和 SDR 高光肩部（2026-12-05 撤回，见阶段七“第一性原理精简清理”）；加入暗部 $C^1$ 低密度颗粒防偏置包络。
- **Phase 2（色彩化学核心）**：C-41 静物负片升级为从手册 `dmin` 物理推导的**有色成色剂（橘色色罩）副吸收抵消**模型（修订 D-31）；DIR 升级为**非线性竞争释放 + 前向中性补偿**（永久消除单调性报错、1D MTF 彻底解耦；消除单调性报错实际靠的是前向中性补偿，Hill 非线性释放于 2026-12-05 撤回，见阶段七）与洁净室四档分卷不对称先验矩阵；从 4 份富士手册原生提取**第 4 青感层（CL）**并以零额外纹理打包入 `.w` 通道；胶片包升 `format = 4`（后按审计定为仅读 v4）。
- **Phase 3（暗房质感精修）**：`VISION 2383` 升级为官方 LAD 定时 + 5400 K 放映白适应 + 3 通道窄带加法印片灯；实体反射相纸新增可选纸面质感 `Clean / Glossy / Lustre / Matte`（`EditState` v8）；完成跨品牌颗粒锚点收口与回归门禁。
- **Phase 4A（物理毫米坐标瓦片颗粒 + 100% 性能优化；瓦片颗粒已于 2026-12-05 撤回，见阶段七“回到 Phase 3 颗粒”）**：
  - 全量替换旧像素网格噪声为固定在胶片物理毫米坐标上的多速级晶体/染料云预计算瓦片（`grain.rs`、`grain_tile.wgsl`、`grain_bake.wgsl`）：Q14 `i32` 精确零均值 SAT（Tier 1）+ 自适应步长半精度 `Rgba16Float` 预烘焙 + 手动双线性（Tier 2）+ 3 层 3-着色互斥 $D_4$ 单纯形无缝拼接（审计后修正边长为 192 μm 消除重复周期，D-35 补充八～十）。
  - 同步落地 D-15 补充一（读取窗口不随贴边裁切变）与 D-40 补充一（100% 视口拖动中降分辨率、停手补全、两套尺寸中间纹理复用）。

### 阶段五：开源 Web 端在线暗房与多 Worker 分带解码（W0–W4，2026-11-28 ~ 11-29，D-42）
- **W0 Go/No-Go 真机闸门**：`komo-core` 完成 `wasm32` 兼容（`Stage: wgpu::WasmNotSend` + 4 处串行退路），在 M1 Pro 的 Chrome / Safari / Firefox 三浏览器一次跑通 Dedicated Worker + `OffscreenCanvas` WebGPU 零拷贝渲染，三端均稳锁 60 Hz 且 QA-02 ≤ 0.0027 码值。
- **W1 三层共享与双 Worker RAW 闭环**：抽出桌面与 Web 共用的 `crates/komo-photo`，下沉 `ParamSpec` 与 `StockGallery`；落地常驻 `komo-web-render.wasm`（零 `rawler`）与按需懒加载/用完 `terminate()` 回收内存的 `komo-web-raw.wasm`；在 `vendor/rawler-0.8.0` 打 2 行 `#[cfg(not(target_arch = "wasm32"))]` 补丁修通 Canon CR3 解码。
- **W2–W4 完整暗房、本地工作流与强 SEO 静态站点**：落地 React 19 + TS + Tailwind 完整暗房、OPFS/IDB 3D LUT 缓存（`film/cache_io.rs`，2026-12-05 删去，见阶段七）、无限制 JPEG 95 / 16 位 TIFF 导出、Chrome/Edge 目录授权旁写 `.komo`、URL Hash 配方分享、Service Worker 离线可用、构建期 SSG 预渲染 **76 个双语路由**（含 68 个胶片/相纸 SEO 页，无内置样张，零第三方 CDN，严格 CSP）。
- **RAW 多 Worker 分带并行解码（D-42 补充三）**：将高光恢复挪进 `komo-raw` 流水线（裁切量化 → 高光恢复 → 转向），实现 1 协调 + 至多 6 带 Worker 并行解码（不用 `SharedArrayBuffer` / COOP-COEP），M1 Pro Chrome 解 61 MP ARW 从 ~6.0 s 降至 **2.06–2.43 s** 且与单 Worker 逐位相同。

### 阶段六：基础调参定稿与工业机械仪器风 UI 统一重构（2026-11-30 ~ 12-01，D-43、D-44）
- **品牌图标升级**：`assets/logo/icon.svg` 2026-11-30 升级为「暗房红晕 / Darkroom Halation」方案；2026-12-02 配合四端工业机械仪器风升级为「中性暗钛镜腔红晕」定稿并同步至桌面端、Web 端、官网与 iOS AppIcon（原无镜腔版归档于 `assets/logo/variants/icon-darkroom-halation.svg`）。
- **基础调参扩展与既有参数重构（D-43）**：
  - 新增 7 项基础参数：入片前相对 Bradford **色温 / 色调** + 后段**反差 / 高光 / 阴影 / Oklab 色彩 / 色彩深度**；删除离散 5 档场景光源 `SceneLight`；DIR 下沉为后台恒定 `1.0` 运行并移除滑块。
  - 重做光晕算法：输入转换升 **v7** 新增打开照片时一次计算的“两组统计” `halation_stats`；光晕改为高光软阈值 + 只加溢出 + 0–100 整数刻度（默认 25，实拍定稿 `g0` 系数 `0.18`、`g_max = 1.30`），全模式共用光晕低频图。
  - `EditState` 升至 **`format = 9`**（v1–v8 无损迁移），Web 配方链接升 **`v: 2`**（兼容 `v: 1`），桌面与 Web 同步完成四阶段交付与性能基准回归。
- **双端 UI 统一重构为「工业机械仪器风」（D-44，2026-12-01）**：
  - 桌面端（GPUI，`theme.rs` + `ui/instrument.rs`）与 Web 端（React + Tailwind，`tokens.css` + 68 个 SEO 页）全面告别毛玻璃与彩色渐变滑轨，升级为 **Silver 银白浅色（默认）/ Titanium 暗钛深色** 双主题不透明哑光金属机身、CNC 刻槽与凹槽、阳极氧化深炭观片舱、精密立式推子与唯一正红信号色。

### 阶段七：光谱重建统计校正（2026-12-03 ~ 12-05，D-45，已撤回）
- **胶片仿真质量审计**（`audits/2026-12-03-film-simulation-quality-audit.md`）发现 JH 光谱重建的误差有方向，经方案甲原型与 USGS + NIST 外部数据实测后落地 **D-45**：`film::residual` 用 1688 条实测反射率（皮肤占 20%）拟合一份和胶片无关的对数残差场（二次式 + 软锚定、保色、凸包外淡出），建曝光表前校正 12675 个节点光谱；11 个组合平均印片色差 CIE 224 4.32 → 2.63、CIE 13.3 3.24 → 1.45（两套都只当检验）。调色温、色调时按原图颜色取校正，中灰滑块响应逐位不变。训练数据与来源进 `data/reconstruction/`，金样图与 `chain.toml` 重新生成；第三层校验的卷间区分度门限改为和真光谱比、色相偏移平均上限放到 22°（项目所有者定）。
- **反转片中灰改为 D65 视觉中性（2026-12-04，D-39 第 3 点修订）**：同一份审计第二节第 2 项查出 7 款反转片 0 档中灰带原厂色偏（CIEDE2000 3.25–9.34，Status A 中性在 D65 下并不中性）。项目所有者选方案丙：每层沿曝光轴各平移一点（`layer_shift`，相当于 CC 滤色片，曲线形状、Dmin、Dmax 不动），由 `komo-digitize pack` 按胶片包自身染料光谱牛顿法解出（`log_h_ref = "auto_neutral"`），中灰偏差降到 ≤ 0.0003；DIR 中性补偿沿平移后的灰线建表，均匀灰的 DIR 仍为零。胶片包加可选字段、不升版；负片逐位不变。第三层校验同时把引擎 MTF 改为按同幅度的大面积响应归一化（去掉 ±0.005 中心差分带来的约 0.5% 假象）。7 款反转片包、`chain.toml` 与金样图重新生成；移动端要随引擎更新。
- **Gold 200 蓝层鼓包修平（2026-12-04，D-10 补充；2026-12-05 已撤回）**：复核数字化数据时，查出 Gold 200 手册（E-7022）的蓝层特性曲线在 Log H Ref 处有一个 0.034 D 的 S 形鼓包，曾于 `pack` 新增 `characteristic_smoothing` 局部三次修平并将卷间辨识度真光谱门限降到 3.1。2026-12-05 按精简与忠实原始手册折线原则彻底撤回修平器，恢复 `kodak-gold-200.toml` 原始折线与 3.2 门限。
- **D-45 加天光颜色带（2026-12-05，D-45 第 6 点）**：
  - 起因：E-6 蓝天偏紫的排查查出，统计校正把天光、天光照的阴影当成了蓝颜料，照颜料在 650 nm 以后回升的样子给红层加曝光。所有胶片的蓝天往品红偏 10–18°；冷光下拿色温纠白平衡的灰卡也跟着偏暖。
  - 原型：先在临时副本里试“天光颜色带”和“训练集加天光样本重新拟合”两种改法，按项目所有者定的五条标准出报告和对照图（`bench-out/2026-12-04-d45-sky-mask/`，本地，不进仓库）。所有者定按颜色带修，不撤 D-45。
  - 做法：`film::residual::sky_mask` 在瑞利家族的色度方向（199.0°–209.1°，青一侧 15°–22°、品红一侧 10°–16° 斜坡）、彩度 0.19–0.22 以内关掉校正，那里的节点就是 JH 光谱本身。
  - 结果：天光回到和不校正时逐位相同；CIE 224、CIE 13.3 的改进保住 86%、83%，皮肤不变；冷光纠白平衡的偏暖 8000 K 降到 0.7–1.35；53 张实拍的蓝天品红偏 +11–13° → +1.5°。
  - 代价：和天空同色的蓝色物体退回不校正时的水平。
  - 校验：第三层校验每对加一项天光重建（322 → 363 项），金样图和 `chain.toml` 重新生成；移动端要随引擎更新。
- **光晕源截顶白以上改按对数延续（2026-12-05，D-43 补充）**：
  - 起因：出片对比报告第六节第 2 项“大面积过曝边缘光晕过强”。12-01 定光晕增益时看的是曝光 0 档，软件打开照片却会自动测光，高光被推高 1–4 档；高光软阈值 ψ 在截顶白以上近似线性增长，RAW 不截顶的高光照样乘上给截顶数码高光的补偿，默认设置下的光晕普遍比定稿时强。
  - 原型：在工作区试了 k = 1 / 0.5 / 0.25 和把默认增益降到 0.12 / 0.09 几种组合，出对照图（`bench-out/2026-12-05-光晕源原型/`，本地，不进仓库）。所有者定 k = 0.5，增益系数不动。
  - 做法：ψ 在 v ≤ 1 原样不变，以上改为 ψ(1) + ψ′(1)·k·ln(1 + (v − 1)/k)，v = 1 处 C¹ 连续；ψ(4) 8.06 → 2.80、ψ(100) 248 → 6.53。JPEG 照片的光晕不受影响。
  - 结果：12-01 定稿用的逆光帽檐测光后和定稿时 0 档看到的一样强（ΔE00 3.75 → 2.13，定稿 2.12）；城市夜景、宫殿廊灯不再满屏橙雾；巷子遮阳篷、白马耳朵只改善一部分（9.87 → 5.72、3.97 → 2.96），剩下的来自默认增益和半径。
  - 代价：RAW 4.0 的 3 / 6 px 小亮点光晕源保留率稠密扫描最差 0.676 / 0.897 → 0.494 / 0.812，验收下限相应 0.60 / 0.85 → 0.48 / 0.80。金样图重新生成；移动端要随引擎更新。
- **D-45 整体撤回（2026-12-05，项目所有者定方案 A）**：
  - 起因：开关对照 49 张 RAW，“D-45 加颜色带”对“不校正”的整幅差（每张 P95 中位 2.38、最大 11.49）几乎全出在霓虹、舞台灯、屏幕这类发光体和彩色光照明上，方向一致地把品红、玫红推向橘红；这些不在反射率训练数据的适用范围里，相机 RGB 也没有 650 nm 以后的信息。天光颜色带已经是第一层补丁，又补出新问题，所有者不要继续加层。
  - 做法：引擎删掉 `film::residual`（系数、天光颜色带、测试）和调色温时多建的那张不校正曝光表，曝光表回到直接用 JH 节点光谱、只有一张表，色温和色调照 D-43 原样乘在入片前；`data/reconstruction/` 删掉；两端「关于」页去掉 USGS splib07a、NIST 两条出处。输出和开关原型 `SPK_D45=off` 逐位相同；模型缓存不含曝光表，`MODEL_CACHE_FORMAT_VERSION` 不变。
  - 代价：色卡准确度回到不校正（37 个彩色组合平均印片 ΔE00：CIE 224 2.87 → 4.30、CIE 13.3 1.76 → 3.18，74 组均值 2.32 → 3.74），皮肤逐人留一法的改进一起放弃。
  - 校验：第三层校验 363 项全过、项数不变；色相偏移平均上限 22° 改回 16°（实测最大 15.32°）；卷间辨识度和真光谱比、天光重建两组和光谱重建无关，留作独立检验。金样图和 `chain.toml` 重新生成；移动端要随引擎更新。
- **第一性原理精简清理（2026-12-05）**：继 D-45 撤回后，连续完成多项代码精简：移除 Web 国旗 Emoji 并统一默认主题 `Titanium` 与 7 语 / 266 SSG 路由文档；撤回无内嵌预览 TIFF 照片条全图缩略图解码（瘦身 `komo-photo` 与 `komo-web-raw.wasm`）；撤回 DIR 共享内存原生/wasm32 双路径分叉（`6d4dec3`）与全部关工作组清零特判（`9d143eb`）；撤回 Gold 200 蓝层 `characteristic_smoothing` 局部修平器（`189f99d`，恢复原始折线与 `3.2` 真光谱门限，`data_version` 升至 `2026-12-05`）；删除 `input_transform::halation_stats` 双遍两组统计（规格升 **v8**），复用 `InputTransform::transform` 面积平均单张 ≤ 512 px 纹理，并将光晕软阈值 $\psi(v) = \ln(1 + t^3/(t^2+1))$（$E_{\text{thr}} = 0.48, w = 0.38$）与增益 $g(u) = g_{\max} u^p$ 化简为单段光滑函数，重新生成 16 张胶片金样图；DIR 释放改为线性 $r = a$（撤回 Phase 2 的 Hill / QDI 非线性释放及 23 卷手写的 `dir_kappa`、`dir_gamma` 和富士 `donor.kappa`，手册无出处；D-35 补充十四），23 份彩色胶片包重新生成（对角项按手册 MTF 重拟合）、13 张金样图重刷，卷间辨识度真光谱门限 3.2 → 3.1（实测 Endura Premier 3.187、底片直扫 3.487）；前向中性补偿表合并成一条路径（负片也沿中灰查表建，只差浮点舍入）；撤回 Phase 1 给反转片加的温和 SDR 高光肩部（拐点 0.82、余量 0.18 的平方根滚降，两个常数手定、动机只是观感；D-39 补充），反转片直扫输出就是透射扫描，透光片基白 0.947 → 1.0，超过 1 的由显示、导出编码截顶，2 张反转片金样图重刷，第三层校验 363 项全过；片基光晕常数按片基背面结构收成 4 档（C-41 静物 / Remjet / E-6 AHU / 黑白，D-35 补充十五），12 卷 C-41 统一用 Portra 400 那组 250 μm、`[0.035, 0.007, 0]`，8 份胶片包重新生成（默认增益 $g_0$ 由逐卷 0.144–0.18 统一为 0.1575），金样图与 `chain.toml` 不变；删去 Web 端查找表持久化缓存（引擎 `film::cache_io` SPKLUT01 编解码与 `web/src/engine/lutCache.ts` 的 OPFS / IndexedDB 读写，D-42 补充五）：它当初为 W0 单线程冷建底片直扫去串色表 4.1–4.5 s 而加，同一次提交的建表加速已降到 179 ms（冷负片直接选底片直扫 183 ms），各项切卷都在 ≤ 250 ms 预算内，缓存只剩回访时缩略图后台补全省约 1.2 s，却要约 1,190 行代码和每用户约 54 MB 浏览器存储；33³ 去串色表本身保留（3×3 矩阵最大误差 3.4 码值，[测量记录](measurements/2026-12-05-web-lut-cold-build-macos.md)）。
- **回到 Phase 3 颗粒（2026-12-05，D-35 补充十三）**：
  - 起因：一份 Phase 4A 颗粒复盘报告的成本账属实，但没提 UX-06 本来就不要求逐粒相同。按项目所有者要求出同条件 A/B（`5d5b1fc` 对 `5ce6e71`，5 个 RAW 场景，`bench-out/2026-12-05-颗粒AB对照/`，本地，不进仓库）：强度对齐后天空和中间调几乎分不出，4A 在低密度层冒出孤立的彩色单像素点（彩负暗部离群点 1.30% → 6.50%，反转片白云 0.01% → 2.68%）。项目所有者判为减分，定“回 Phase 3”。
  - 做法：删 `film/grain.rs`、`grain_tile.wgsl`、`grain_bake.wgsl` 和负片环节的两级瓦片池，恢复像素相关核（整数哈希 + 可分离相关核，DIR 最后一遍里用工作组共享内存求，按核半宽特化管线）；工作组共享内存按 wgpu 默认清零，不再关清零。颗粒度第三层校验回到折回量法。保留 `release_caches` 入口和缩略图关颗粒。代码净减约 3500 行。
  - 结果：第三层校验 363 项全过（颗粒度最坏 0.97%，7 尺度孔径最坏 3.25%），16 张胶片链金样图重新生成；Portra 400 拖负片 p50 6.50 → 4.49 ms、松手补全 23.1 → 16.0 ms、100% 视口平移 6.73 → 4.76 ms，每个负片环节实例省下约 79 MiB 颗粒显存，换卷不再建表。实测见 `docs/measurements/2026-12-05-grain-phase3-revert-macos.md`。移动端要随引擎更新。

### 阶段八：引擎侧物理胶片边框与桌面/Web 同步交付（2026-12-07）
- **引擎侧统一实现（`komo-core::border` v1、`docs/specs/border.md`）**：
  - `EditState` 升至 **`format = 10`**（v1–v9 无损兼容，缺省 `[border]` 为无边框），新增 `[border]` 节（`style`、`width`、`paper_tone`、`inner_black`）与 `BORDER_WIDTH` 参数规格。
  - 在线性 Rec.2020 工作空间新增单遍 WGSL 合成器 `BorderComposer` 与完整 `f64` 参考实现，独立提供全部 6 款物理边框（`strip_135` 135 双排 8 齿孔、`strip_120` 120 双 V 缺口与定位圆点、`strip_super16` Super 16 单排电影齿孔、`carrier` 手锉暗房片夹、`paper` Baryta 暖白/纯白/暗房黑相纸留白 + 可选内黑边、`slide` 45° 斜切 35mm 幻灯片框，与画幅解耦自由组合）；内建 60 KiB 原创 40 字形单通道 SDF 图集（零第三方字体），所有帧号、DX 码与毛边由跨平台确定性照片像素指纹自动生成。
  - `Scheduler` 保持 `NegativeStage → PrintStage` 零侵入：无边框零开销且 32 份既有金样图逐位不变；开启边框时外扩画布不裁切原图，调边框参数命中线性成片缓存跳过胶片链路，分块/100% 视口落在纯边框区跳过胶片链路；`Scheduler::render_original` 原位切回匹配曝光原图而保持边框不动；`GpuHistogram::record_in_rect` 按 `image_rect` 仅统计照片有效区防止白/黑边框污染直方图与溢出红点；`StockGallery` 缩略图强制关闭边框。
- **桌面端与 Web 端同步交付**：
  - 桌面端（`komo-desktop`）与 Web 端（`komo-web-render` + `web/`）同步接入边框参数节、7 语词条（671 条全校验）、外扩画布 Fit/100%/缩放/平移、导出尺寸摘要与分块出图、以及 Web URL Hash `v: 3`（兼容 `v: 1` / `v: 2`）。

### 阶段九：发布后首批用户反馈专项修复与四通道色调曲线（2026-12-13）
- **macOS 桌面端预览读回竞态与画面闪烁根治（`komo-desktop/src/preview/`）**：
  - 修复 `StagingRing` 与 `HistogramReadback` 在 `wgpu-core 30.0.2` 下与缩略图/自动测光后台线程共享 `wgpu::Device` 时 `map_async` 回调竞态导致的永久卡槽（黑屏/不显示图片）：改为阻塞 `mpsc::Receiver` + `wait_map_result` 确保每槽必 `unmap()`，异常时自动重建槽位；`RequestClock::issue()` 移入锁内消除并发抢占；
  - `PreviewPane` 引入 `backdrop_full` 整图底幕（100% 缩放/平移不再出现“只显示中间一块”闪烁）、2 帧延迟 `retire_queue` 释放旧纹理避免 Metal 三重缓冲竞态，并忽略初始化阶段 0×0 视口。
- **富士 Lightroom 转出 DNG 低饱和度修复与 6×6 X-Trans / 原生 `.RAF` 支持（`komo-raw`、`komo-photo`、`docs/specs/demosaic.md` v2，D-20 补充三）**：
  - 检测 DNG 中非恒等 `ProfileHueSatMapData1/2/3`（Tag `50938`/`50939`/`52538`）或 `ProfileLookTableData`（Tag `50982`），当与 `ColorMatrix1` 共存时清空 `ForwardMatrix1/2` 回退标准 `ColorMatrix1/2` 色彩矩阵，避免单用“去饱和基底” `ForwardMatrix` 导致所有胶片模式严重灰暗；
  - 针对 Lightroom 默认转富士 DNG 保留 6×6 X-Trans 阵列（实测 `DSCF2281.dng`）以及富士原生 `.RAF` 需求，基于公开论文在 `komo-raw::demosaic::xtrans` 自研 6×6 X-Trans 去马赛克（平方根白平衡域、6 周期同色相边界延拓、4 方向同色距离归一化梯度融合绿 + 绿引导残差插值红/蓝，跨 Worker 分带逐位等价，6 组斜边误差均优于或持平拜耳 LMMSE），同步接入 `rawler` 已有 86 款富士机型 `.RAF` 解码、`komo-photo::embedded` 的 `.RAF` 文件头 O(1) 内嵌预览读取、桌面/Web 7 语词条与双 WASM 产物。
- **索尼 A7M5（`ILCE-7M5` / α7 V）ARW 6.0 解码支持（`vendor/rawler-0.8.0`）**：
  - 从上游 `dnglab/dnglab` PR #825 零新增依赖移植 ARW 6.0（压缩小波解码 `decompressors/arw6` 与 `ArwDecoder` 接入），同时兼容原生桌面与 `wasm32` Web 端（完整满足 `cargo deny` 许可证检查）。
- **四通道色调曲线（引擎 + 桌面端 + Web 端同步，`EditState format = 12`）**：
  - 引擎 `komo-core::film::curve` 实现 `RGB` 主曲线 + `R / G / B` 分通道 Fritsch–Carlson 单调三次样条，在精确 sRGB 感知域烘焙 1024 点合并 1D LUT 接入 `PrintStage` 末尾（100% 命中 `NegativeStage` 缓存、恒等完全旁路、黑白负片仅走 `RGB` 主曲线并保留 `R/G/B` 原值），规格落盘 `docs/specs/film-model.md` §27.4；
  - 桌面端（`ToneCurvePanel`）与 Web 端（`ToneCurvePanel.tsx`）同步上线独立可折叠「曲线」分组（位于「影调与色彩」与「边框」之间），含 7 语词条、实时直方图背景、非恒等通道虚影、单通道/整节复位、单击加点拖动、内点双击/右键/拖出画布删除与 0–255 实时坐标读数。

### 阶段十：`EDIT-01` 无损裁剪与单张构图（2026-12-13，D-46，`EditState format = 13`）
- **共享引擎后置线性 Rec.2020 构图管线（`komo-core::composition` v1 + `Scheduler`）**：
  - 遵循 D-46，在 `PrintStage` 之后、`BorderComposer` / `DisplayEncoder` / `ExportEncoder` 之前的线性 Rec.2020 空间接入 `CompositionComposer`：纯裁剪 / 90° 旋转 / 水平镜像走零插值精确整数 `textureLoad` 路径（与未裁对应子区域逐位一致 `0.00e0`）；±45° 水平校正走可分离 6×6 Lanczos-3（GPU vs f64 误差 ≤ `3.95e-6`）；默认构图 0 额外开销直接旁路；
  - 胶片链始终在完整原片坐标与 `virtual_source_size` 上运行，保障物理画幅、颗粒尺寸/位置、光晕尺度与自动测光基准完全独立不变；`Scheduler::render_crop_preview` 内置 `UncroppedFilmedCache` 支撑拖动水平校正 120 Hz 跟手；16 位分块导出与整幅输出最大差 ≤ 1 LSB；
  - 升级 `.komo` 配方至 `format = 13`（完整向后兼容 v1–v12），新增 `stripped_for_style_copy` / `apply_style` / `reset_composition`，并在 `docs/specs/composition-integration.md` 提供跨端与移动端接入契约及 V1–V7 确定性测试向量。
- **桌面端与 Web 端平行同步交付**：
  - 桌面端（`PreviewPane` + `Editor`）与 Web 端（`komo-web-render` 零拷贝 `render_crop_frame` + 纯 SVG `CropOverlay` + `InspectorPane`）同步交付完整无损裁剪交互：观片舱入口（`C`）、2×4 比例矩阵（自由 / 原比例 / 1:1 / 3:2 / 4:3 / 4:5 / 16:9 / 65:24）、横竖切换、±90° 旋转、屏幕水平镜像（`flip_horizontal`）、±45° 水平校正推子（拖动自动切 9×9 对齐网格）、3×3 九宫格、暗化遮罩、四角 L 柄与四边中段柄、单步撤销历史、焦点安全 `Enter`/`Esc` 及 7 语词条全校验。

### 阶段十一：颜色组——光谱重建、层间效应、推荐相纸与直扫一起重定（2026-12-22，D-54，`EditState format = 17`）
- **起因**：引擎审计发现三处误差互相掩盖。JH 光谱重建会把颜色推浓，层间效应又比厂商专利弱得多，推荐相纸再用偏高的反差去补颜色。只改一处都会变差，所以一起改。
- **引擎**：
  - 光谱重建换成对数域张力样条（ℓ = 80 nm，`film::reconstruct`，节点表 507 KB），JH 代码和系数表删掉；色域外的颜色改成负分量逐个截零，纯蓝灯光不再印成黑的；
  - 彩色负片的层间项由一张公共图样乘每卷强度算出，依据富士、柯达专利和 ACES 公布的 ADX 换算；三层散射半径连同对角项一起重新拟合手册 MTF，12 份彩负胶片包重新生成；
  - 底片直扫建去串色表时折回标准负片的层间，标准档不再偏浓。
- **默认值和旧文件**：Portra 配 Portra Endura（库默认）、其余柯达静物卷配 Supra Endura、富士静物卷配 Ever-Beauty Type II，电影负片不变。旧配方里正好等于旧推荐的相纸自动换成新推荐，桌面与 Web 共用引擎的迁移。
- **校验**：色样和天光改按照片真实的来路算，彩色组合换成 30 组，合计 285 项全过。30 个组合按 RGB 走对真光谱的印片 ΔE00 平均：CIE 224 4.42 → 3.41，CIE 13.3 3.34 → 2.26（同样的胶片包和算法，只换重建）。16 张胶片链金样图重新生成，另外 16 张不变。

---

## 3. 核心格式与规格版本演进总表

### 3.1 `EditState`（`.komo` 存档格式）v1 → v17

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
| **v10** | 2026-12-07（边框） | 新开 `[border]` 节（`style`、`width`、`paper_tone`、`inner_black`），外扩物理胶片边框 | 缺省按无边框（`style = "none"`） |
| **v11** | 2026-12-08（D-36 补充四） | `[film]` 加照片级自动测光基准 `base_exposure`，用户侧负片曝光以 `0.00` 起步 | 缺省取 `0.0` |
| **v12** | 2026-12-13（色调曲线） | 新开 `[curve]` 节（`rgb` / `r` / `g` / `b` 四通道感知域单调三次样条控制点，2–16 点） | 缺省按四通道恒等直线 `[[0, 0], [1, 1]]` |
| **v13** | 2026-12-13（`EDIT-01` 构图） | 新开 `[composition]` 节（`crop`、`aspect`、`quarter_turns`、`mirror_x`、`straighten_degrees`），无损裁剪与单张构图 | 缺省按完整原图（`[0, 0, 1, 1]`、无旋转/镜像/校正） |
| **v14** | 2026-12-13（CAM-04） | 新开 `[date_stamp]` 节（`mode`） | 缺省按 `off` |
| **v15** | 2026-12-19（D-49 印放暗角） | 顶层加 `vignette` | 缺省按 `off` |
| **v16** | 2026-12-20（D-50 颗粒重构） | 删 `film.frame`、`film.grain`；新开 `[grain]` 节（`roughness`、`size`） | `migrate_15_to_16` 静默移除旧字段，新节取默认 `weak + small` |
| **v17** | 2026-12-22（D-54 颜色组） | 键不变；默认相纸改 `kodak-portra-endura` | `migrate_16_to_17`：相纸等于这卷旧推荐的换成新推荐，其他选择不动 |

### 3.2 `FilmStock`（胶片包）v1 → v4

| 版本 | 引入日期与里程碑 | 核心变化 |
|---:|---|---|
| **v1** | 2026-11-23（M3） | 380–780 nm 每 5 nm 光谱数据、特性曲线折线、出处与许可 |
| **v2** | 2026-11-24（M4） | 新增 `[spatial]`（MTF 拟合散射/DIR、光晕）与 `[granularity]`（48 μm 颗粒度曲线） |
| **v3** | 2026-11-26（扩容阶段 3） | 支持 `bw_negative`（含 `[filters]` 光谱）与 `bw_paper`（多号数曲线族）；Phase 1 增可选 `recommended_paper` |
| **v4** | 2026-11-26（Phase 2） | C-41 色罩抵消净染料、非线性 DIR 参数（`dir_kappa`/`dir_gamma`，2026-12-05 删去、改线性释放，不升版）与归一化释放量口径、富士第 4 青感层 `[spectral.donor]` / `[spatial.donor]`；2026-11-27 起引擎仅读 v4（D-41 补充六）；2026-12-04 反转片加可选 `layer_shift`（三层锚点，不升版，D-39 修订） |

### 3.3 输入转换与显示编码版本演进

- **`input_transform`**：`v1`（16 位 TIFF）→ `v2`（DNG 第 6 章相机色彩）→ `v3`（图块区域 `transform_region`）→ `v4`（8 位 `rgba8uint`）→ `v5`（线性浮点 `rgba16/32float`）→ `v6`（RAW 高光恢复 + A 通道分母）→ `v7`（光晕源两组统计 `halation_stats`）→ **`v8`**（2026-12-05 删两组统计，光晕源复用 `transform` 面积平均）。
- **`display_encode`**：`v1`（sRGB 线性输入）→ `v2`（Rec.2020 工作空间）→ `v3`（Display P3 输出）→ `v4`（图块偏移 `tile_origin`）→ **`v5`**（方案 A 负分量保亮度收域 + 自定义显示器 Matrix-TRC ICC）。
