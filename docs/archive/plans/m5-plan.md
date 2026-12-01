> **【历史归档】** 本文是 2026-11-24 完成的 M5 专项施工方案，其中阶段 3 原设计的独立试条/胶片对比已由 D-37 移除；现行实现请以 [文档总索引](../../README.md)、[开发历程](../../development-history.md)、[技术架构](../../architecture.md) 与 [决定记录](../../decisions.md) 为准（正文内历史相对链接对应原 `docs/` 目录）。

# M5 专项拆解开发方案：完整的暗房体验

> 状态：**阶段 0 全部拍板完成（2026-11-24，详见 D-36），进入阶段 1（`m5` 分支）**。对应[路线图](roadmap.md) M5、需求 `IN-01` / `IN-03` / `SIM-02` / `SIM-05` / `SIM-06` / `UX-04` / `UX-05` / `COL-01` / `OUT-01`，以及[决定记录](decisions.md) D-14、D-15、D-20、D-24、D-28、D-32、D-34、D-36。
>
> - 每个新增或升版的引擎环节照旧严格走验证闭环：**书面规格 → f64 参考实现 → WGSL + GPU 逐级对比 → 金样图 → Metal / lavapipe 双后端验证**（[AGENTS.md](../AGENTS.md)）。
> - `spektrum-core` 零新增非宽松许可依赖且继续通过 `aarch64-apple-ios` clippy 检查；桌面侧新增依赖须全部为宽松许可并通过两条 `cargo deny` 检查。

---

## 1. M5 目标与硬性验收线

M4 完成了胶片物理空间效果、物理颗粒、按图块渲染与 100% 视图（45 MP 出图实测 `461.4 ms`）。M5 的目标是把 Spektrum 补全为一个**从导入、暗房调片、试条/对比到导出成品全流程闭环的桌面暗房软件**。

| 维度 | 验收标准 | 对应编号 |
|---|---|---|
| 完整胶片库与透射正片 | 支持彩色负片（柯达 + 富士公开完整手册）与两类印放介质（彩色相纸 + 电影正片 VISION 2383），界面自由搭配并分组显示；全部胶片包通过一/二/三层校验（含全量 `chain-check`） | SIM-02、SIM-05 |
| 主流 RAW 与 8 位导入 | `spektrum-raw` 支持 DNG + 佳能（CR2/CR3）、尼康（NEF/NRW）、索尼（ARW）、松下（RW2）、奥林巴斯/OM System（ORF）、宾得（PEF）；`input_transform` v4 支持 8 位 JPEG/PNG/8 位 TIFF 导入并界面提示画质有限；导入链路统一提取保留原图 EXIF | IN-01、IN-03 |
| 自动测光（手动触发） | 负片曝光保持 `0.0` 打开，不改 `EditState` 格式；引擎提供确定性自动测光函数，界面负片曝光旁设手动「自动测光」按钮，点击填入 EV 并记一步撤销 | D-33、D-36 |
| 显示与导出编码 | Windows/Linux 读取显示器 ICC（Matrix-TRC，不支持的 LUT 型退回 sRGB 并提示）交引擎显示编码转换；新增导出编码环节（JPEG 8 位固定质量 95：sRGB/Display P3；TIFF 16 位无损 Deflate 压缩：sRGB/Display P3/Adobe RGB），16 位走更严精度阈值；程序按 ICC.1:2022 自行生成并嵌入标准 Matrix-TRC ICC，保留原图 EXIF 并写入 `Software` 与胶片/相纸名；导出用 `1024×1024` 分块且块间检查取消/让路预览 | COL-01、OUT-01、PERF-03 |
| 预设与复制设置 | 预设存 `<用户目录>/Presets/*.spektrum`（复用 `EditState` TOML，整份保存/应用）；系统剪贴板复制/粘贴参数（`⌘⇧C` / `⌘⇧V`） | UX-04、底线 4 |
| 试条与胶片对比 | 试条以缩略图网格并排渲染一组曝光/滤色步进变体；胶片对比支持多选 2–6 款胶片或相纸同屏网格并排渲染；点击任一格即应用到主编辑并记一步撤销 | UX-05 |
| 关于页与声明 | 桌面菜单可打开「关于」页，展示版本、商标声明（SIM-06）及全部胶片/相纸数据依据的手册出处与版本日期 | SIM-06 |
| 双后端与 iOS 兼容 | Apple M1 Pro（Metal）和 Linux Docker（lavapipe）上 `fmt`、`clippy`、`SPEKTRUM_REQUIRE_GPU=1 cargo test --workspace --all-features` 全绿；`spektrum-core` 通过 `aarch64-apple-ios` clippy；`cargo deny` 两条检查全绿 | QA-01–QA-04、D-03 |

---

## 2. 阶段 0：开工前实测与盘点结果（2026-11-24 已完成）

### 0A. M4 全效果（含 DIR = 1.0 + 新负片）色域裁剪率复测（D-34、A5）

使用当前 M4 参考实现（`halation = 1.0, dir = 1.0, grain = 1.0`）对 CIE 13.3 + CIE 224（共 113 块色样）与 3 张真实相机 DNG（`canon-5d3`、`galaxy-s23`、`iphone-12-pro`）实测目标色域的裁剪比例与最大 ΔE00（直接裁剪 vs 原始输出）：

**1. 3 张真相机 DNG（完整 M4 空间 + DIR + 颗粒）：**

| 组合 | 照片 | Display P3 | sRGB | Adobe RGB |
|---|---|---:|---:|---:|
| Portra 400 → Portra Endura（默认） | 全部 3 张 | `0.000%` | `0.000%` | `0.000%` |
| VISION3 250D → 两款相纸 | 全部 3 张 | `0.000%` | `0.000%` | `0.000%` |
| Portra 400 → Endura Premier | `galaxy-s23`（其余 ≤ 0.02%） | `0.000%` | **`8.797%`**（max ΔE `2.81`） | `0.000%` |
| Ektar 100 → Portra Endura | `galaxy-s23`（其余 0%） | `0.000%` | **`4.111%`**（max ΔE `1.60`） | `0.000%` |
| Ektar 100 → Endura Premier | `galaxy-s23` | **`4.841%`**（max ΔE `1.31`） | **`21.172%`**（max ΔE `4.58`） | `0.000%` |
| Ektar 100 → Endura Premier | `iphone-12-pro` | `0.000%` | **`3.924%`**（max ΔE `2.84`） | `0.000%` |

**2. CIE 113 块色样（均匀块 `dir = 1.0`）：**
- 默认组合 `Portra 400 → Portra Endura`：P3 `1.8%`（max ΔE `1.49`）、sRGB `9.7%`（max ΔE `4.35`）、Adobe RGB `0.0%`。
- 极端组合 `Ektar 100 → Endura Premier`：P3 `13.3%`（max ΔE `3.53`）、sRGB **`19.5%`**（min `-0.1102`，max ΔE **`7.16`**）、Adobe RGB `5.3%`（max ΔE `0.66`）。

> **0A 结论与已拍板决定（D-36 第 9 条）**：Display P3 与 Adobe RGB 裁剪极少；但加入 DIR 与 Ektar 100 后，sRGB 在饱和照片上出现 4%–21% 的负通道裁剪（ΔE00 最高 4.6–7.2）。项目所有者已拍板**方案 A**：在显示/导出编码的原色转换后、裁剪前，仅对负分量做**域内无损、保亮度往目标空间同亮度中灰收域**（域内像素 100% 逐位不变，与 L1 规格 4.1 节同构），消除硬裁色相漂移。

### 0B. 印放光源隔热玻璃（Schott KG3）敏感度实测（D-28、A6）

对比纯 `3200 K` 黑体 vs `3200 K × Schott KG3`（官方标准内部透过率，2 mm / 3 mm，各自重新求解自动平衡）：

| 组合 | KG3 厚度 | CIE 224 mean / p95 / max ΔE00 | 灰阶（-3..+3 档）max ΔE00 |
|---|---:|---:|---:|
| Portra 400 → Portra Endura | 2 mm | `1.04 / 1.65 / 1.97` | `1.69` |
| Portra 400 → Portra Endura | 3 mm | `1.61 / 2.57 / 3.01` | `2.66` |
| Portra 400 → Endura Premier | 2 mm | `0.71 / 1.20 / 1.41` | `1.40` |
| Ektar 100 → Portra Endura | 2 mm | `1.03 / 1.64 / 2.29` | `1.59` |
| Ektar 100 → Portra Endura | 3 mm | `1.59 / 2.59 / 3.49` | `2.48` |

> **0B 结论与已拍板决定（D-36 第 10 条）**：隔热玻璃对长波红光的截断会改变青染料在相纸红感层上的有效印放斜率（1–3.5 ΔE00），但柯达手册（E-4070 / E-4021）并未指明玻璃牌号、厚度或光谱透过率（仅 2 mm 与 3 mm KG3 自身就差 > 1 ΔE00）。项目所有者已正式确认**维持 D-28（纯 3200 K 黑体，不猜玻璃参数、不改动既有金样图）**。

### 0C. 1.0 胶片与相纸公开手册候选清单（SIM-02、A1/A2）

**仓库已有（8 个胶片包 + 1 份待补 MTF/颗粒度）**：
- 负片（已打包 6 款）：Kodak Portra 160 / 400 / 800、Kodak Ektar 100、Kodak VISION3 200T / 250D
- 负片（已有 2015 矢量手册，补读 MTF/颗粒度并打包 1 款）：Kodak VISION3 500T（H-1-5219t）
- 相纸（已打包 2 款）：Kodak Portra Endura（默认）、Kodak Endura Premier

**已获授权下载并核验的公开官方手册 PDF（2026-11-24 项目所有者同意下载；逐份核验同时具备特性曲线 + 光谱感光度 + 染料光谱密度，缺任一项不入库）**：
1. **电影正片**：`Kodak VISION 2383`（H-1-2383；先检索旧版矢量 PDF，若无则用 kodak.com 2022 版位图半手工描点 + 叠图验证）。
2. **富士彩色相纸**：`Fujicolor Crystal Archive Paper`（Type II / Super Type C / Digital Paper Type DPII，官方 PIB `AF3-*`；优先选同时含完整三曲线且矢量可读的 1–2 款）。
3. **新增柯达负片**：`Kodak Gold 200`（E-7022）、`Kodak UltraMax 400`（E-7023）、`Kodak VISION3 50D`（H-1-5203t 2015 矢量版，对照仓库已有 2022 位图核验）。
4. **新增富士负片**：`Fujicolor Pro 400H`（官方 PIB）、`Fujicolor Superia X-TRA 400`、`Fujicolor C200`（如官方手册含三组独立/合成曲线则收录，并顺带交叉验证 D-31 染料拆分）。

### 0D. `rawler 0.8.0` 拜耳 RAW 盘点（IN-01、A3）

- 已核实 `rawler 0.8.0` 内置 6 个承诺品牌共 **535 款**相机配置：Canon（142）、Nikon（91）、Sony（107）、Panasonic（93）、Olympus / OM Digital（72）、Pentax（30）。
- `rawler` 解码返回未白平衡拜耳图、黑/白电平、`wb_coeffs` 及 `color_matrix: HashMap<Illuminant, FlatColorMatrix>`；我们在 `spektrum-raw` 中复用自研黑/白电平线性化 + PPG 去马赛克，组装标准 `CameraColor` 交给引擎同一条 DNG 第 6 章链路（D-24）。
- 富士 X-Trans / RAF、尼康高效率压缩 NEF（HE/HE*）等不支持的子格式返回明确报错并提示使用 Adobe DNG Converter 转线性 DNG。

---

## 3. 四阶段开发拆解（阶段 0 已完成，阶段 1–3 按依赖推进）

```mermaid
flowchart LR
  P0["阶段 0（已完成）<br/>裁剪率复测 · KG3 敏感度<br/>手册盘点 · rawler 盘点"] --> P1["阶段 1<br/>2383 透射正片模型<br/>完整 1.0 胶片包 + 全量校验<br/>确定性自动测光算法"]
  P1 --> P2["阶段 2<br/>8 位输入 v4 · 6 品牌 RAW + EXIF<br/>显示器 ICC · 8/16 位导出编码<br/>JPEG/TIFF 写出 + 自生成 ICC"]
  P2 --> P3["阶段 3<br/>预设与剪贴板复制<br/>试条与胶片对比网格<br/>导出交互 · 关于页"]
```

### 阶段 1：透射正片模型、完整 1.0 胶片库与自动测光（引擎核心 + 数据）

1. **透射电影正片（VISION 2383）规格与引擎支持**
   - 更新 `docs/specs/film-model.md`（L5 透射扫描分支：透射率 $T(\lambda) = 10^{-(D_{\min}(\lambda) + \sum p_j d_j(\lambda))}$，D65 观看白点归一，保持与反射相纸相同的自动平衡定义；D-28）。
   - 更新 `docs/specs/film-data.md`：胶片包格式 `format = 2` 扩展 `kind = "print_film"`（含正片片基 `dmin` 与透射 Status A 特性曲线，若向后兼容则保持 `format = 2` 或按需升 `format = 3` 并在同次提交更新规格）。
   - `spektrum_core::film`：`FilmModel::build` 支持 `StockKind::Paper | StockKind::PrintFilm`（放开自由搭配），参考实现、GPU `PrintStage`、逐级对比测试同步覆盖透射正片，Metal + lavapipe 双后端验证。
2. **完整 1.0 胶片与相纸数字化与打包**
   - `spektrum-digitize` 视 2383 实际情况补充位图半手工描点/核验工具（若找到矢量旧版则走现有矢量路径 + 2022 位图 `[[compare]]`）。
   - 补读 `VISION3 500T` 的 MTF/颗粒度并打包；数字化并打包经确认的 2383、富士相纸、柯达/富士新增负片。
   - 扩充 `spektrum-digitize check` 与 `chain-check`（覆盖全部 1.0 正式组合：静物负片→相纸、电影负片→2383、交叉代表组合），刷新 `checks.toml` 与 `data/validation/chain.toml`。
3. **确定性自动测光算法（引擎 `spektrum-core`，A4 方案一）**
   - 写规格小节（`docs/specs/film-model.md` 或独立小节）：基于输入转换后的线性 Rec.2020 亮度（例如裁剪极值后的对数几何平均 / 中位数亮度映射到 0.18 灰，限定合理补偿范围如 `±4.0` 档），输出建议的 `film.exposure`（f64，步长按 0.01 档取整）。
   - 纯确定性 CPU/缩略图统计，走单元测试；**打开照片仍默认 `0.0`**，`EditState` 维持 `format = 3` 不变。

### 阶段 2：引擎编解码扩展、全格式导入与成品导出链路

1. **8 位照片输入（IN-03）**
   - `docs/specs/input-transform.md` 升 **v4**：新增 8 位输入支持（`rgba8uint` 或 256 项查表，按规格走 f64 参考 + GPU 逐级对比 + 金样图，16 位已有金样图逐位不变）。
   - 桌面 `src/photo/` 支持 JPEG、PNG、8 位 TIFF（复用工作区已有 `png`、`tiff` 及启用宽松许可的 JPEG 解码，如 `zune-jpeg` 或 `image` 的 `jpeg` feature，提交前过 `cargo deny`），读取嵌入 ICC 交引擎 `SourceColorSpace::from_icc`，无 ICC 按 sRGB 提示；标记 `is_8bit` 在工具栏/提示里说明 8 位画质有限（IN-03）。
2. **主流 6 品牌拜耳 RAW 导入与统一 EXIF 提取（IN-01、OUT-01）**
   - `spektrum-raw` 扩展 `decode_file`：非 DNG 文件按魔数/扩展名分发到 `rawler` 支持的 6 品牌（CR2/CR3、NEF/NRW、ARW、RW2、ORF、PEF），校验 2×2 RGB 拜耳阵列（拒绝 X-Trans/单色/四色并给出清晰原因），用自研黑/白电平线性化 + PPG 去马赛克 + `CameraColor` 组装。
   - 统一提取原图 EXIF 元数据块/关键拍摄标签（RAW 从 `rawler`/TIFF IFD 取，JPEG 从 APP1 取，TIFF 从 IFD 取），挂在 `Photo` 上供导出透传。
   - 用 `raw.pixls.us` CC0 样张按品牌逐一核验方向、白平衡、色彩与画质（原 RAW 不进仓库）。
3. **Windows / Linux 显示器 ICC 转换（COL-01）**
   - 引擎 `display_encode` 升 **v5**（如 0A 拍板做保亮度域内无损收域则一并纳入）：支持自定义目标显示配置（由 ICC 字节解析 Matrix-TRC 得到 `working → display` 3×3 矩阵 + 反传递曲线 LUT，复用 `input_transform::icc` 解析逻辑，不引入 lcms2），sRGB / Display P3 预设路径保持不变。
   - 桌面按平台读当前窗口所在显示器的 ICC 路径/字节（Windows 用 `WcsGetDefaultColorProfile` / `GetICMProfileW`；Linux X11 读 `_ICC_PROFILE` 原子、Wayland 读 color-management / colord），读不到或为纯 cLUT 型配置时退回 sRGB 并提示。真机验证留 M6，但本地确保三平台代码与单元测试完整。
4. **导出编码环节与文件写出（OUT-01）**
   - 新增引擎模块 `spektrum_core::export_encode`（规格 `docs/specs/export-encode.md`）：
     - 目标色彩空间：`sRGB`、`Display P3`、`Adobe RGB (1998)`（含 8 位与 16 位）；
     - 8 位输出：支持 TPDF 抖动（与 `display_encode` 同构，支持 `tile_origin`）；
     - **16 位输出**：`rgba16uint` 纹理，独立制定更严的误差阈值（16 位 1 LSB ≈ `1.5×10⁻⁵`，在编码阶段严格控制 `pow` 误差或用高精度表/f32 验证并在 Metal/lavapipe 双后端实测）。
     - 内置 **ICC.1:2022 Matrix-TRC ICC 字节生成器**（sRGB、Display P3、Adobe RGB），零第三方版权风险，单元测试用 `SourceColorSpace::from_icc` 往返自检。
   - 导出调度：复用 `Scheduler::render_tiled`（块大小 `1024×1024`），每块检查取消与预览优先级；桌面写 JPEG 8 位（质量固定 `95`）和 TIFF 16 位（无损 Deflate 压缩），嵌入生成 ICC、保留原图 EXIF 并写入 `Software = "Spektrum <版本>"` 及所用胶片/相纸名。

### 阶段 3：完整暗房交互（桌面外壳 `spektrum-desktop`）

1. **手动「自动测光」按钮（D-36）**
   - 在右侧面板「负片」曝光控件旁添加小按钮，点击运行引擎自动测光并 `commit` 一步撤销；同步补齐双语词条。
2. **预设与复制设置（UX-04）**
   - 预设读写模块 `src/presets.rs`：存放于 `<用户目录>/Presets/<名称>.spektrum`（复用 `edit::to_toml`/`from_toml`），支持新建保存、应用、重命名、删除；应用预设记一步撤销。
   - 剪贴板复制/粘贴参数：`⌘⇧C`（Ctrl+Shift+C）将当前 `EditState` TOML 写入系统剪贴板，`⌘⇧V`（Ctrl+Shift+V）校验解析后应用到当前照片并记一步撤销；无效文本提示原因。
3. **试条与胶片对比（UX-05）**
   - 渲染线程支持批量缩略图请求（每张低分辨率如长边 ≤ 600 px，按需复用输入转换缓存、仅切换编辑状态或胶片/相纸模型，用独立 `RequestClock` 与主预览隔离，退出视图立即取消并 `drop_image` 释放图集）。
   - **试条模式**：支持选维度（负片曝光 / 印放曝光 / 滤色）与步进（如 ±1/3、±1/2、±1 档，5 格或 7 格），缩略图网格并排显示，每格标注参数值；点击任意一格应用参数并返回主预览（记一步撤销）。
   - **胶片对比模式**：支持勾选 2–6 款胶片（或相纸）同屏缩略图网格并排对比，点击任意一格切换胶片/相纸并返回主预览（记一步撤销）。
4. **导出对话框、下拉分组与「关于」页（OUT-01、SIM-02、SIM-06）**
   - 印放介质下拉框按「彩色相纸 / 电影正片」分组展示，支持自由搭配。
   - 导出对话框（`⌘E` / 菜单 / 工具栏）：选格式（JPEG 8 位 / TIFF 16 位）、色彩空间（JPEG 供 sRGB / Display P3；TIFF 供 sRGB / Display P3 / Adobe RGB）、保存路径；后台线程分块渲染并显示进度与可取消按钮。
   - 「关于」页窗口/弹窗：应用版本、开源许可、SIM-06 商标声明，以及动态读取 `FilmLibrary` 列出每款胶片/相纸依据的手册编号、标题、版本日期和版权出处。

---

## 4. 依赖许可证前置审核清单（桌面侧，不进 `spektrum-core`）

| 用途 | 拟选 crate / 方案 | 许可 | 备注 |
|---|---|---|---|
| JPEG 解码与编码（IN-03 / OUT-01） | `zune-jpeg`（解码）+ `jpeg-encoder`（编码，支持写 APP2 ICC / APP1 EXIF）或 `image` 对应宽松子 crate | MIT / Apache-2.0 / Zlib | 仅进 `spektrum-desktop`，加之前先查传递依赖并跑 `cargo deny` |
| PNG 解码（IN-03） | 工作区已有 `png 0.18.1` | MIT OR Apache-2.0 | 零新增依赖 |
| TIFF 8/16 位读写（IN-02 / IN-03 / OUT-01） | 工作区已有 `tiff 0.11.3`（deflate + lzw） | MIT | 零新增依赖 |
| EXIF 解析与写回（OUT-01） | `img-parts`（读写 JPEG/PNG/TIFF 容器块）+ `kamadak-exif` 或轻量自写 EXIF IFD 合并 | MIT / Apache-2.0 / BSD-2-Clause | 保持纯 Rust、零 C 依赖，提交前跑 `cargo deny` |
| Windows / Linux 显示器 ICC 读取（COL-01） | Windows 用 `windows-sys`（工作区依赖树已有）；Linux 用 X11 原子查询 / 轻量读取 | MIT OR Apache-2.0 | 仅对应 `cfg(target_os)` 启用 |
| 导出嵌入 ICC 文件（OUT-01） | `spektrum-core` 自研 Matrix-TRC ICC.1:2022 字节生成 | 本项目自有 | 零第三方版权风险，不打包专有 `.icc` |
