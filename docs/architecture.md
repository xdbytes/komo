# Spektrum 技术架构

> 状态：**已确认（2026-11-22）**。2026-11-21 由 AI 根据架构审计和 M1 的实现整理；2026-11-22 按确认后的需求补了导出编码、参数附属文件、界面语言和联网，同日项目所有者定了 M2 要用的接口：编辑状态的格式、新请求怎么作废旧渲染、界面语言文件、引擎输入；做渲染调度时又定了“过时”的判定、拖动中的像素门槛和拆块提交的切法（D-15、D-16）；M3 开工前定了 RAW 解码用 rawler，只进桌面专用的 `spektrum-raw`（D-20）；同日胶片模型规格第一轮定了胶片流水线的分级、查找表和精度的量法、输入转光谱、RAW 相机色彩的交法，复核了工作空间（D-21～D-25，`docs/specs/film-model.md`）。
>
> - 本文件讲“东西怎么分、数据怎么走”。规则（底线、依赖、怎么写模块）见 [AGENTS.md](../AGENTS.md)，决定的理由见 [决定记录](decisions.md)，要做什么见 [产品需求](product/requirements.md) 和 [路线图](roadmap.md)。
> - 架构变了，在同一次提交里改本文件。标“规划中”的部分还没有代码，括号里是路线图上的里程碑。写着“已定”的做法照着实现，要改先问项目所有者。

## 1. 总览

一个 Rust 引擎，开源桌面端、开源 Web 端与闭源移动端（iOS、鸿蒙 HarmonyOS、安卓 Android）多端共用。引擎只写一份，GPU 部分统一用 wgpu；各端只在界面、照片解码和上屏方式上不同（D-03、D-38、D-42）。所有引擎代码都要先过验证闭环（规格 → f64 参考 → GPU 逐级对比 → 金样图 → 三平台 CI；CI 到 M6 才在 GitHub 上运行，见第 6 节）。

```mermaid
flowchart TB
  desktop["桌面版 spektrum-desktop（本开源仓库）<br/>GPUI + gpui-kit"] -->|Rust 直接调用| core
  web["Web 端（规划中 · 本开源仓库 · D-42）<br/>React/TS/Tailwind · 双 Worker · OffscreenCanvas 零拷贝"] -->|wasm32 WebGPU| core
  mobile["移动共享 FFI 层（独立私有仓库 spektrum-mobile）<br/>纯 C ABI · wgpu::Surface 零拷贝"] -->|Rust 依赖引用| core
  ios["iOS 壳（SwiftUI · CAMetalLayer · XCFramework）"] --> mobile
  android["Android 壳（规划中 · Compose · ANativeWindow）"] --> mobile
  harmony["鸿蒙壳（规划中 · ArkUI · OHNativeWindow）"] --> mobile
  core["引擎 spektrum-core<br/>编辑状态 · 渲染调度 · 输入转换 v6 · 胶片环节 · 显示/导出编码 · GPU 直方图"] --> wgpu["wgpu 30 + WGSL"]
  wgpu --> metal["Metal：macOS、iOS"]
  wgpu --> dx["DX12 或 Vulkan：Windows"]
  wgpu --> vk["Vulkan：Linux、Android、HarmonyOS"]
  wgpu --> webgpu["WebGPU：桌面浏览器（Chrome / Edge / Safari 26+ / Firefox）"]
```

## 2. 仓库和 crate

| crate / 目录 | 状态 | 内容 | 依赖限制 |
|---|---|---|---|
| `crates/spektrum-core` | 已有 | 引擎，桌面、Web 与移动端共用；含编辑状态、流水线接口、输入转换（v6，支持 16/8 位整数与线性浮点输入、ICC 与 DNG 相机色彩换算、RAW 高光恢复；v7 另给光晕算每张照片一次的“两组统计”，2026-11-30 定、基础调参阶段 2 实现）、胶片环节（含 16 款彩色负片 + 7 款彩色正片反转片 + 3 款黑白负片 + 6 款反射/透射印放介质 + 2 款黑白可变反差相纸的解析、建表、`ModelCache::trim` 与自动测光；黑白的镜头色滤镜、号数插值在 `film::bw`；色温、色调与影调、色彩的 7 项基础调参在负片、印放环节里，D-43）、显示编码（v5，方案 A 收域 + 自定义 Matrix-TRC 显示器 ICC）、导出编码（v1，8/16 位 + 自生成 ICC.1:2022）、GPU 实时直方图、胶片流水线、渲染调度、CIE 数表和密度计响应 | 只用宽松许可；不依赖任何界面库或 Web 绑定库（`deny-core.toml` 检查，含 iOS/Android/HarmonyOS/`wasm32` 目标） |
| `crates/spektrum-desktop` | 已有 | 桌面程序 `spektrum`：界面（含手动自动测光、相纸分组、预设、剪贴板、导出对话框与关于页）、照片导入（TIFF/JPEG/PNG/DNG/6 品牌 RAW + 统一 EXIF）、预览与批量缩略图通道（含 Windows/Linux 显示器 ICC 读取）、分块成品导出、基准测试 | 工作区许可规则（`deny.toml`，含 3 个已接受的 MPL-2.0 例外和 `spektrum-raw` 的 LGPL-2.1 例外） |
| `crates/spektrum-photo` | 规划中（Web W1，D-42） | 开源桌面端与开源 Web 端共用的纯 Rust 字节流常规解码（JPEG/PNG/TIFF）、ICC/EXIF、内嵌预览提取与 JPEG 95 / 16 位无损 TIFF 导出打包层（从 `spektrum-desktop` 抽出，无 GPUI 与路径依赖） | 宽松许可，不反向污染 `spektrum-core` |
| `crates/spektrum-raw` | 已有（M3 DNG；M5 6 品牌；Web W1 补 `decode_bytes`） | 开源桌面端与开源 Web 端共用的 RAW 解码：包装 rawler，解码 DNG（M3）和 6 个主流拜耳品牌（Canon/Nikon/Sony/Panasonic/Olympus-OM/Pentax，M5）；rawler 不执行的 DNG OpcodeList（GainMap、WarpRectilinear 等）在这里按 DNG 规范 1.7 第 7 章自己写，它解不对的无损 JPEG（带重启标记的）照 ITU-T T.81 自己解。交给引擎相机原生的线性 RGB（未白平衡）、DNG 第 6 章色彩标签原样（D-24）和统一 `RawExif`。做法见第 4 节“照片导入” | 只给开源桌面端与开源 Web 端用（严禁进 `spektrum-core` 与闭源移动端）；rawler（LGPL-2.1）经项目所有者同意（D-20、D-42），记在 AGENTS.md 底线 3 和 `deny.toml` |
| `crates/spektrum-web-render` / `crates/spektrum-web-raw` / `web/` | 规划中（Web W0–W5，D-42） | 开源 Web 端：常驻渲染 WASM（`spektrum-core` + `spektrum-photo` + WebGPU Blit 上屏）、按需懒加载可销毁 RAW WASM（`spektrum-raw` + `recover_highlights`）与 React + TypeScript + Tailwind + SSG 静态站点（见第 8 节与 `docs/web-plan.md`） | 工作区许可规则；前端 npm 依赖同样仅限宽松许可并由 CI 检查 |
| `crates/spektrum-digitize` | 已有（M3） | 开发工具：从厂商手册 PDF 的矢量图形里读出胶片曲线，按刻度文字自动定标，记录出处；不进发行版。做法见下面“胶片数据的数字化工具” | 工作区许可规则；只用依赖树里已有的库 |
| `data/datasheets/` | 已有（M3） | 数字化的胶片数据：每份手册一个目录，手写的配方、工具生成的 CSV 和清单。手册的 PDF 不进仓库 | 数据保留所有权利，不随代码的 GPL 授权（D-27） |
| `data/films/` | 已有（M3，格式见 `docs/specs/film-data.md`，D-32） | 胶片包：手写的 `stocks.toml` 加数字化工具生成的每款一个 TOML（补齐到模型的波长格子、外推、拆分染料），外壳读文件交给引擎 | 同上（D-27） |
| `data/validation/` | 已有（M3） | 第三层校验：结果 `chain.toml`（数字化工具生成）和 CIE 的色样光谱（`cie/`） | 色样是 CIE 的数据集，CC BY-SA 4.0，照 D-25 署名；只用于校验，不编进程序 |
| 移动端外壳（iOS / 安卓 / 鸿蒙） | 进行中（独立私有仓） | 独立私有仓库 `spektrum-mobile`，不进本仓库（D-38） | — |

### 胶片数据的数字化工具（M3，代码在 `crates/spektrum-digitize`，数据在 `data/datasheets/`）

- 开发工具，不进发行版。读厂商手册的 PDF：只实现数字化要用的部分（对象和对象流、FlateDecode 和 LZWDecode、用户密码为空的标准安全处理器解密（RC4 40/128 位、AES-128，2026-11-26 胶片扩容阶段 1 加的，D-39 补充）、页面树、内容流里的路径和文字、简单字体和 Type0 字体的编码和字宽、表单 XObject），不依赖 PDF 库（MD5、AES 的分组运算用依赖树里已有的 md-5、aes，LZW 用 weezl）。只有位图的手册用 `dump --images` 存出位图半手工描线（D-36 A2）。
- 每份手册一个目录：手写的 `recipe.toml`（出处、各图的页号和区域、坐标轴是什么量、曲线叫什么、怎么认），工具生成的 `digitized.toml`（出处、定标的刻度和残差、图里的文字、每条曲线的概况、和别版位图的对照）和每张图一个 CSV（列 `curve,x,y`）。工具先核对 PDF 的 SHA-256 和配方一致，用法见 `data/datasheets/README.md`。
- 定标按刻度文字自动做：坐标框是区域里长横线、长竖线的外接矩形；刻度数字是框外一行（列）横排的数，刻度线是碰到这条边的竖线（横线），框的两条边也算；画成细长矩形的线取中线。先用数字的中心粗拟合一条直线（数字和刻度线的固定偏移被截距吸收），预测每个数字的刻度线位置，挑离预测最近的刻度线，再用刻度线的位置重新拟合。对数轴拟合 lg。残差超过 0.3 点报错；八份手册 55 根轴实测最大 0.054 点。
- 手册印错的刻度数字、画偏的刻度（第二层校验查到的一种手册错误）：定标对不上时，工具试着去掉一个（数字够多时两个）数字重新拟合，对得上就报出是哪个。核对原图后在配方里写明：`misprints = [[印的, 应是]]` 更正（几条同时换，对调的两个数也能写），`exclude = [数]` 不参与定标；每一条都必须用到，清单里照记。
- 认曲线：框里描边的、不全是横竖线的子路径；同一条线被画图软件拆成几段的接起来（接点重合到 0.05 点以内、两侧走向夹角小于 60°、1 点以内没有别的端点：几条线从同一点出发时不接，MTF 和 Endura 的特性曲线就是这样）；按配方里的标注文字（离它最近的线）或数据点认是哪条，可以限定实线或虚线。贝塞尔曲线按 0.005 点展平。数据是展平后的折线顶点，不重采样、不平滑，重采样归胶片数据格式（第二轮）。
- 第一层校验（叠图比对，需求第 8 节）：每张图出一个 SVG，写到命令行指定的目录，不进仓库（里面有手册原图的线条）。原图的线画灰色，读出的数据换回页面坐标画彩色，刻度标红圈。矢量图的读数没有描线误差，误差只有定标残差；叠图主要看曲线认得对不对。配方的 `[[compare]]` 把读出的曲线叠到别的手册的位图上逐点量（同一款的另一版，或同系列只有位图的另一款，`--compare` 可以给几份，按 SHA-256 配）。
- 第二层校验（手册自身的一致性和同系列互相核对，需求第 8 节）：`spektrum-digitize check data/datasheets` 读每份手册的配方、清单和 CSV，结果写进 `data/datasheets/checks.toml`，有不通过的就报错；`cargo test` 也跑，并核对 `checks.toml` 是最新的。配方的 `[check]` 记手册里写着的事实（同系列、标称感光度、测定光源），每条附原文出处。查的是：曲线单值、特性曲线到最高密度为止不下降、峰值归一的染料峰值是 1；中灰 = 青、品、黄各乘一个量 + 最小密度（最小二乘）；光谱感光度在测定光源（日光按 CIE D55，钨丝灯按 3200 K 黑体）下按 1 lx·s 积分，得出每层到达 D-min + 0.2 的 lg H，和特性曲线比三层平均（绝对位置）和各层偏离平均（平衡）；同系列的 lg 感光度 + Log H Ref、lg 感光度 + 绿层感光度点各自一样；同一套染料各款的曲线重合；分层给的 MTF 在 40 c/mm 红层最低（红感层在乳剂最下面，2026-11-25 加，查出 VISION3 500T 手册把 R、B 标注印反）。阈值只抓量级上的错（印错的刻度、认错的曲线、搞错的单位），依据写在代码里（`src/check/mod.rs` 的 `LIMITS`）。
- 第二层的结果（2026-11-23，八份手册 34 项全过）：VISION3 三款中灰 = 三种染料 + 最小密度，均方根 0.002–0.008 个密度（放开最小密度的系数拟合出 0.94–1.00），说明手册里的 “D-mins subtracted” 只对三条染料曲线；光谱感光度推出的位置和特性曲线比，有绝对曝光的六款负片三层平均差 −0.11 到 +0.12 lg，七款各层偏离平均最大 0.17（VISION3 三款的蓝层都偏低 0.11–0.17），VISION3 250D 横轴没印单位，按 lx·s 算对得上；四款 Kodak Professional 负片 lg ISO + Log H Ref 都在 1.153–1.163；VISION3 三款矢量图的染料曲线互差最大 0.08，叠到 50D 位图上中位 0.6–0.95 像素。查到的手册错误：Portra 800 EI 800 特性曲线横轴第二、三个数字印反了（工具查到），Portra 160 光谱感光度纵轴把 2.0 印成 20（工具查到，需求第 8 节早就记了）、特性曲线的框底边比 0.0 刻度高 1.1 点（工具查到），VISION3 500T 特性曲线上边的 lx·s 刻度不等距、和下边的挡数对不上（只按挡数读，没有绝对曝光），“Densitometry: ECN-2” 应是 Status M。都记在各自的配方里。
- 第三层校验（整条链路，需求第 8 节，2026-11-23）：`spektrum-digitize chain-check data/films data/validation` 用胶片包建引擎的模型（`spektrum_core::film` 的参考实现），只查 1.0 的组合（M3 是第一对）。灰阶：自动平衡、正常曝光点 −3 到 +3 档的中性（分中间调和暗部）、负片欠曝过曝时用界面上的印放曝光和滤色能不能调回中性，并记下偏色来自负片还是相纸。颜色：CIE 13.3 的 14 块、CIE 224 的 99 块色样，比“按 RGB 重建光谱”和“用真光谱”的负片三层曝光（D-23 的代价），以及印片和色样本身的色相、彩度。锐度（每款负片，2026-11-25 加）：引擎的散射 + DIR 在中性正弦靶上的 MTF 和手册的 MTF 在 5–30 c/mm 比，8192、6000、2560 px 三个渲染宽度各一遍（手册从 `films` 旁边的 `datasheets/` 读）。颗粒度（VISION3 三款、富士三款，2026-11-25 加）：引擎的颗粒换成密度计读到的 σ 和手册比，折回 48 μm 孔径的和真的用 48 μm 圆孔径在七个像素尺度的渲染图上量的都比。结果写进 `data/validation/chain.toml`，`cargo test` 核对是最新的；Lab 和 CIEDE2000 在工具里自己写（照 CIE 015:2018、Sharma 等 2005，用它的测试数据核对），产品不用。结果见胶片模型规格第 18 节。
- VISION3 250D（2026-11-23 定，D-10 的更正）：kodak.com 上 2022 年 3 月版的图是位图，用 2015 年 7 月版（H-1-5207t，矢量图，取自经销商网站上的副本）读数，再叠到 2022 年版的位图上，沿曲线每半个像素量到最近的深色像素：16 条实线中位 0.39–0.41 像素、最大 0.78 像素（1 像素约 0.34–0.42 点），已是位图分辨率的极限；4 条虚线因为有空档，95% 分位 2.7–4.1 像素。2022 年版的图就是 2015 年版同一批数据转成的位图。

## 3. 引擎 spektrum-core

### 对外接口

- 外壳创建 `wgpu::Device`，交给引擎使用；引擎和外壳的读回或上屏在同一个设备上。
- 输入（已定，M2；M5 升 v4 支持 8 位；2026-11-26 升 v6 加 RAW 高光恢复）：外壳只负责解码，交给引擎像素值和色彩空间说明。像素值保留原有精度（IN-02、IN-03），16 位整数用 `rgba16uint` 纹理，8 位整数（JPEG、PNG、8 位 TIFF）用 `rgba8uint` 纹理（不强行扩展到 16 位，引擎内用 256 项线性化表）。色彩空间说明（`input_transform::SourceColorSpace`：三条传递曲线加原色矩阵）有 ICC 配置时由引擎解析：外壳把文件里嵌入的 ICC 字节原样交给 `SourceColorSpace::from_icc`，自己不读 ICC（D-14）；没有 ICC 时由色度坐标构造（TIFF/JPEG/PNG 没有 ICC 时按 sRGB，见第 4 节“照片导入”，D-17）。线性化、缩小到渲染尺寸、转到工作空间是引擎的“输入转换”环节（`spektrum_core::input_transform`，规格 `docs/specs/input-transform.md` v6），走验证闭环；除了 RAW 解码，外壳不做颜色运算。RAW 的解码（含去马赛克）留在外壳（D-03）：外壳交给引擎相机原生的线性 RGB（未白平衡）和 DNG 的色彩标签原样（`input_transform::CameraColor`），引擎按 DNG 规范第 6 章算相机 → 工作空间的矩阵（`SourceColorSpace::from_camera`），BaselineExposure 也在引擎里；高光不裁到相机白，外壳在上传前调用引擎的 `recover_highlights` 原地恢复饱和的通道，比相机白亮的值用 A 通道当分母存（D-24 和它的补充二，胶片模型规格第 3 节；输入转换规格第 4.5、4.6 节）。
- 工作空间（已定，D-13）：线性 Rec.2020 原色、D65 白点，1.0 是原图的白；值可以是负数或大于 1，各环节之间不裁剪。M3 胶片模型规格第一轮复核过，不改（2026-11-22，规格第 5 节）。
- 输出：一张 wgpu 纹理，内容是工作空间里的线性 RGB。
- 显示编码（`spektrum_core::display_encode::DisplayEncoder`，规格 v5）把工作空间的线性 RGB 转到显示目标的原色（`DisplayTarget::Preset(DisplaySpace)`：sRGB / Display P3，或 `DisplayTarget::Icc(DisplayProfile)`：自定义显示器 Matrix-TRC ICC），对负分量做域内无损保亮度直线收域（方案 A，D-36 第 9 条），裁剪后按解析 sRGB 或 4096 项 `u = √c` 反 TRC 查表编码、加 TPDF 抖动（支持 `tile_origin`）、量化成 8 位，可以按 RGBA 或 BGRA 字节顺序输出。macOS 预览用 Display P3；Windows、Linux 预览读显示器 Matrix-TRC ICC 交给引擎转换（不支持的纯 LUT 配置退回 sRGB 并提示），见第 4 节。
- 导出编码（`spektrum_core::export_encode::ExportEncoder`，规格 `docs/specs/export-encode.md` v1，M5 实现）支持 sRGB、Display P3、Adobe RGB (1998) 与 8 位（`rgba8unorm` + TPDF 抖动）/ 16 位（`rgba16uint` 无抖动就近取整），同样采用方案 A 收域与 `tile_origin`，并内置符合 ICC.1:2022 v4.4 的 Matrix-TRC ICC 配置字节生成器（`export_encode::icc_profile`）。`chain::export_scheduler` + `Scheduler::render_tiled`（默认块大小 `EXPORT_TILE_SIZE = 1024`）驱动全分辨率分块导出。
- 胶片数据由外壳交给引擎，不编进引擎：iOS 版的胶片包要能加密（需求第 8 节）。格式是每款一个“胶片包”（TOML 文本，内部编号、显示名、出处、许可、模型格子上的光谱数据和特性曲线），外壳读出文本交给 `FilmStock::from_toml`，引擎解析、校验、建表；见 `docs/specs/film-data.md`（2026-11-23 定，D-32）。

### 每个环节的写法

每个环节只有一份实现，都放在引擎里，外壳不得自带副本。每个模块都有：规格 `docs/specs/<模块>.md`、f64 参考实现 `reference.rs`、GPU 版本（`.wgsl` + `gpu.rs`）、逐级对比和金样图测试 `tests.rs`。范例是 `display_encode`，细节见 AGENTS.md 的“架构约定”。GPU 版本按下面的流水线接口接进来。

### 流水线接口（已实现，M2，代码在 `spektrum_core::pipeline`）

- **环节**：实现 `Stage`。声明接受哪些输入纹理格式、输出什么格式；`record` 把这一环节的 GPU 命令记进调用方的 `CommandEncoder`：读一张输入纹理，写一张输出纹理。输入转换、胶片、显示编码都实现了它（显示编码的字节顺序在创建时定）。
- **胶片流水线**（M3 初始实现，M4 2026-11-24 拆分与扩展，2026-11-26 扩展彩色正片直扫与黑白暗房，`spektrum_core::chain`）：输入转换 → `NegativeStage`（负片/正片曝光 L1 + Frieser 乳剂散射 + ≤ 512 px 圆形片基反射光晕 + L2 冲洗（负片递增 Status M / 正片递减 Status A 反向续接反解）+ Nelson/Hunt DIR 耦合剂（通过 `dir_sign = ±1` 统一负片减号与正片加号，扩散大的在整图坐标对齐的低分辨率格子上算）+ 物理瓦片颗粒（2026-11-27 Phase 4A 起，规格第 26 节；下面“颗粒”一条有显存）；尺度按 `[film] frame` 的画幅换算；L1 之前按 `[film] temperature`、`tint` 做相对白平衡，光晕按 `[film] halation` 用两组统计光晕源、高光软阈值、只加溢出，DIR 恒按标称 1.0，2026-11-30 起，D-43；原来 L1 的照明光谱按场景光源 `[film] light` 换，已删除）→ `PrintStage`（彩色负片走 L3 印放 + L4 相纸/电影正片冲洗 + L5 扫描；彩色正片 `PrintOutput::DirectScan` 走独立 `reversal_scan` 入口，跳过 L3/L4 直接查 65³ 透射扫描表；黑白负片 `PrintOutput::Bw` 走 `bw_print_stage` 入口：一维印放 `u = −d + b + lg2·E_p` → 相邻两号相纸曲线按号数线性插值（32768 点号数表，中灰锁在 0.18）→ 中性反射，R = G = B 逐位相同）；`PrintStage` 另读 `[tone]`：反差、高光、阴影接在各路径的印放曝光（或对应位置）之后，色彩、色彩深度在 Oklab 里、接在扫描之后（规格第 27 节）。黑白负片在 `NegativeStage` 里是“三层相同”的特例：五种滤镜的曝光表首尾相接、着色器参数里的表下标选滤镜，单色标志让颗粒三个通道共用一份单通道的银粒瓦片场，彩色胶片的分支不变（规格第 22、26 节）→ 显示编码。`chain::pipeline` 给出负片/正片、印放/直扫和显示编码三个环节，`chain::scheduler` 用它建好渲染调度（输入转换由渲染调度单独跑并缓存，L1–L2 输出由 `Pipeline` 按 `[film]` 缓存，见下面“渲染调度”）。胶片包（`FilmLibrary`，format = 4，引擎只读第 4 版，D-41 补充六）按编辑状态的编号取（黑白负片的印放介质取 `[print] bw_paper`，彩色取 `[print] paper`），换胶片/印放介质时在 CPU 上按 f64 建表、存 f32 上传并留存在 `ModelCache`（分 `pairs`、`reversals` 和黑白相纸 `bw_papers` 三池，均支持 `trim_caches` 按活跃项回收，规格 `docs/specs/film-model.md` 第 1.4、17、19、21、22、26 节）。整条链和参考实现接起来比（QA-02，D-22），有负片、反转片与黑白合成图及真相机 DNG 金样图，以及整幅 vs 分块零接缝集成测试。
- **串起来**：`Pipeline` 按顺序持有环节。创建时检查相邻环节接得上（前一个的输出格式在后一个接受的格式里），接不上就报错，不等到渲染时才发现。渲染时 `Pipeline::record` 依次记录各环节，返回最后一个环节的输出纹理；每个环节的输出纹理由 Pipeline 持有，按尺寸各留一份（最多两种：拖动中、松手后，D-40 补充一）复用，且支持声明 `Stage::cache_key` 的前缀环节复用上次结果（M4 用于缓存 `NegativeStage`，拖印放参数时跳过负片）。`Stage` 另支持 `halo`（声明空间边距）和 `prepare_global` / `clear_global`（预计算整图低频光晕；2026-11-30 起整幅、100% 视口、分块所有模式都调用，交光晕统计，D-43）。它只记录、不提交：什么时候提交、要不要拆开提交，由渲染调度决定。桌面预览已经经过它调用显示编码。
- **环节之间传什么**：一张 2D 纹理，4 个通道（存储纹理没有 3 通道的格式，A 不用）。
  - 格式由各环节声明，写进该环节的规格：f16 还是 f32，看那一级的精度预算（见下面“数值和性能的设计约束”）。显示编码接受 `rgba16float`、`rgba32float`，输出 `rgba8unorm`。
  - 尺寸：每个环节的输出都是渲染尺寸 `RenderGeometry::size`。输入转换读的是原图尺寸 `RenderGeometry::source`，其余环节的输入和输出一样大。拖动时先出低分辨率，就是 `size` 比 `source` 小，缩小在输入转换里做；空间效果（M4）按 `size / source` 把物理尺寸换算成像素。渲染调度单独调用输入转换并缓存它的输出，交给 `Pipeline` 的是它后面的环节（下面“渲染调度”）。
  - 输出纹理的用途是 `STORAGE_BINDING`、`TEXTURE_BINDING`、`COPY_SRC`：环节用计算着色器写，下一个环节读，中间结果也能拷出来检查。
- **参数怎么进来**：每次渲染，调用方给出 `RenderParams`（整个编辑状态和渲染几何），Pipeline 原样交给每个环节。环节只读编辑状态里属于自己的那一节（例如胶片环节读 `[film]`、`[print]`），自己换算成 GPU 参数；换算规则属于该环节的规格。参数用 `queue.write_buffer` 写，提交时才生效，所以同一个 Pipeline 实例在一次提交里只能记录一次；一次渲染一组变体（试条，UX-05）用几个实例。
- 请求序号、过时结果、拖动时选低分辨率、拆块提交都在 Pipeline 外面的渲染调度里做，见下面两小节。

### 渲染调度（已实现，M2，代码在 `spektrum_core::schedule`）

做法 2026-11-22 定（D-16）。引擎不开线程，线程归外壳管：桌面有渲染线程，iOS 以后自己安排。引擎提供下面这些，外壳的渲染线程调用。

- **请求序号**：`RequestClock` 是一路请求的计数，外壳的界面线程发号（`issue`），渲染线程查有没有更新的请求（`is_superseded`）。每一路各一个：预览一路，导出（M5）一路，拖动预览不会作废正在进行的导出。
- **两种请求**（`Phase`）：拖动中（拖滑块、拖窗口大小这类连续操作）和松手补全。松手时外壳发一个补全请求。
- **渲染尺寸**（`render_size` / `render_size_with_budget`，UX-01、D-16、D-35、D-40）：先取照片在屏幕上占的物理像素（外壳按版面算，照片周围的空白不算），每个方向都不超过原图（输入转换只缩小；照片显示得比原图大时由外壳放大）。拖动中常规门槛为 2560×1600 = 409.6 万像素（`INTERACTIVE_PIXEL_BUDGET`，在 M1 Pro 上拖印放参数命中负片缓存时可达 120 Hz 加分体验）；当存在已缓存环节且拖动中未命中该缓存（即拖动负片曝光/色温/色调/光晕/颗粒需重跑负片环节）时，默认改用 `NEGATIVE_INTERACTIVE_PIXEL_BUDGET = 1536×960`（147.5 万像素）兼顾高刷机 120 Hz 加分体验与中低端显卡 60 Hz 流畅度；超过对应门槛时两个方向按同一比例缩小；松手补全不缩小。例：5K 屏全屏看 3:2 的照片是 4320×2880，拖印放参数渲染 2478×1652，拖负片参数渲染 1486×990，松手补全 4320×2880。
- **过时的结果**（UX-02）：
  - 还没开始的请求，渲染线程只做最新的一个；
  - 拖动中的结果，比已显示的新就显示，即使已经有了更新的请求。渲染线程先提交下一帧再取回上一帧，取回时下一帧的请求总已经发出了，要是“有更新的请求就丢”，连续拖动时一帧也显示不出来；
  - 补全的请求（以后还有分块任务），一有更新的请求，剩下的步不再提交，已经出来的结果也不显示。这样松手以后、或者松手又马上再拖，都不会闪出过时的画面；
  - 外壳显示前问 `DisplayGate::admit`，上面的规则都在里面。越晚问越准：桌面在读回之后、交给界面线程之前问。
- **输入转换的缓存**：输入转换不读编辑状态，调度对象单独调用它，输出按渲染尺寸缓存，最多两份（拖动中的和补全的），满了挤掉最久没用的；换照片清空。
- **光晕统计的数据流**（2026-11-30 定，D-43，方案阶段 2 实现；输入转换规格 v7 第 3.4 节、胶片模型规格第 19.2 节）：输入转换的新入口 `halation_stats` 在打开照片时按原图分辨率、给光晕网格（长边 ≤ 512 px，`halation_size(full_size)`）每格算一次“两组统计”（两张 `rgba32float`），调度对象缓存它（随换照片与 `release_caches` 清空，取代原来的 `hal_input`）→ 整幅、100% 视口、降分辨率拖动、分块出图都经 `prepare_global` 交给负片环节（整幅在 `prepare_global_context` 里和流水线记在同一次提交，100% 视口和分块由 `ensure_global_context` 单独提交一次）（去掉整幅模式每帧的 `clear_global()`）→ 负片环节在参数变了时两组颜色各走一次 L1、取高光软阈值、三级高斯扩散成全图光晕低频图，所有模式共用这一张（缓存键 `HalCacheKey` 含照片代号、网格尺寸、胶片、画幅、负片曝光、色温、色调、镜头滤镜，不含光晕强度），各像素按整图坐标双线性采样后只加溢出。原来整幅模式从 `e_tex` 面积缩小、100% 视口和分块从缩小后的输入走 L1 的两条路都去掉。拖动参数时只跑后面的流水线。400 万像素以内的视口两种尺寸相同，只占一份（约 65 MB，f32）；5K 屏全屏两份约 265 MB。
- **分步提交**：`Scheduler::start` 把请求拆成 `Job`，`Scheduler::step` 一次提交一步，每步之前按上面的规则检查；`Scheduler::render` 一口气做完。现在一个 Job 最多两步：输入转换（缓存里没有这个尺寸才有，它可能要读几百 MB 的原图）、后面的流水线。已经提交的步照常在 GPU 上跑完（wgpu 打断不了），只是不再往下提交。照片换了，之前的 Job 都作废。
- **结果**：`Rendered` 带序号、几何和流水线最后一个环节的输出纹理。尺寸不变时流水线每次写同一张输出纹理，所以外壳要在下一次 `step` 之前把读回或上屏的命令提交上去（同一个队列按提交顺序执行，后面的渲染不会抢先覆盖）。
- **外壳接入**：桌面的渲染线程用 `chain::scheduler` 建的调度对象（M2 接入占位流水线，2026-11-23 换成胶片流水线，第 4 节）。

### 拆块提交：整条流水线按图块走（已实现，M4，2026-11-24，D-15）

100% 放大局部视口和全分辨率出图（M4，导出写文件在 M5）按**整条流水线按图块走**实现：把输出切成方块，每块从输入转换一直走到显示编码，块与块之间用 `RequestClock::is_superseded` 检查打断。常驻显存只有原图（4500 万像素约 360 MB）与单块中间结果（1536² 的 f32 约 38 MB），iOS 4800 万像素也能放下。理由和放弃的方案见 D-15。

M4 已落地的接口与机制：

- `RenderGeometry` 增加 `tile_origin: [u32; 2]`（输出图块左上角在整幅 `size` 中的坐标）与 `tile_size: Option<Size>`（`output_size()` 返回实际写入尺寸；适应窗口整幅渲染时为 `(0, 0)` 和 `None`）。
- 输入转换升 v3（`transform_region`），只读原图对应扩展区域并按整幅 `size / source` 权重做面积平均，结果与整幅渲染逐位相同。
- 显示编码升 v4（`encode_at`），用 `tile_origin + local_pos` 作为全局坐标算 TPDF 抖动噪声，消除块间抖动接缝。
- `Stage::halo` 声明每环节所需空间边距（`NegativeStage` 返回散射半径 + DIR 扩散的边距；颗粒只由整图坐标决定，不用边距），`Stage::prepare_global` 在分块开始前于长边 ≤ 512 px 缩小版上预计算并缓存整幅大半径光晕，各块按整图坐标双线性采样，零接缝且无大边距冗余（2026-11-30 起光晕源改为输入转换给的光晕统计，所有模式共用同一张光晕图，见上面“光晕统计的数据流”）。
- `Scheduler::render_region` 渲染 100% 放大时的可见视口（含 halo 扩展与 GPU 中心裁剪，并缓存同区域的输入转换）；`Scheduler::render_tiled` 执行整幅全分辨率按块循环并经回调逐块交出。
- 100% 视口拖动中（`Phase::Interactive`）可见区域超过交互像素预算时降分辨率（D-40 补充一）：负片缓存命中用 `INTERACTIVE_PIXEL_BUDGET`，不命中用 `NEGATIVE_INTERACTIVE_PIXEL_BUDGET` 的 25/36（默认 1280×800：每帧还要重做区域的输入转换、多算 halo，比整幅拖动贵约 1/4），把整幅缩小（比例取 1/20 的整数倍，预算留 1% 余量，可见区域缩小时沿用上次的比例），渲染盖住可见区域的那一块；`Rendered::geometry` 的 `size` 是这次的整幅尺寸、`tile_origin` / `tile_size` 是输出纹理的位置，外壳按 `RenderGeometry::source_rect`（原图像素）放大落位。松手补全照旧满分辨率。拖动中和松手后两种尺寸的中间纹理各留一份（流水线各环节的输出、负片环节的中间纹理、100% 视口的输入和裁剪输出；负片缓存满了优先淘汰同尺寸的那份），来回切换不重建。
- 读取窗口（核心两侧各加 halo）每个方向取固定长度 `min(核心 + 2·halo, 整幅)`，贴边时整体往里移、不裁短，分块出图每块的窗口一样大；100% 视口另外沿用上次的窗口尺寸（够用、又没长出 128 px 以上时），长大时按 64 px 取整。窗口尺寸不随贴边变，流水线各环节的中间纹理就一直复用（2026-11-27 之前贴边平移每帧重建 17 张纹理，p50 52.6 ms → 24.3 ms，见 `docs/measurements/2026-11-27-perf-opt-macos.md`）。多出来的边距只让核心离窗口边缘更远，核心像素和窗口放在哪无关、逐位相同（D-15 补充一）。
- 实测（M1 Pro Metal，8192×5464，详见 `docs/measurements/2026-11-24-m4-fullres-macos.md`）：最优默认块大小为 `1536×1536`（24 块），全链路含读回与拼接总耗时 **`461.4 ms`**（PERF-03 目标 ≤ 2000 ms）；647×431 接缝测试（Metal 与 lavapipe）分块拼接与整幅一致，100% 视口与分块拼接逐位相同。

### 编辑状态（已实现，M2；M3 升第 2 版；M4 升第 3 版；120 画幅升第 4 版；阶段 3 黑白升第 5 版；半格、Super 16 和场景光源升第 6 版；Phase 1 升第 7 版；Phase 3 纸面升第 8 版；2026-11-30 基础调参定第 9 版（D-43，方案阶段 2 实现），代码在 `spektrum_core::edit`）

- `EditState`：一张照片的全部参数，是一个普通的值（可以克隆、比较），每个字段对应文件里的一节。格式第 9 版（2026-11-30，SIM-03、D-43；字段表和迁移见 `docs/specs/film-data.md` 第 5.7 节）：`[film]` 含 `stock`、`frame`、`exposure`、`temperature`、`tint`、`halation`、`grain`、`bw_filter`（负片内部编号、画幅、负片曝光、色温、色调（引擎 ±200、界面 ±100）、光晕（0–100，默认 25）、颗粒（默认 `1.0`、引擎 `[0.0, 5.0]`、界面 `0.0–2.0`）、黑白负片的镜头滤镜），`[print]` 含 `paper`、`bw_paper`、`bw_grade`、`surface`、`exposure`、`cyan`、`magenta`、`yellow`（彩色相纸内部编号、黑白相纸内部编号、反差号数、纸面、印放曝光、滤色），`[tone]` 含 `contrast`、`highlights`、`shadows`、`saturation`（各 ±100）、`color_depth`（0–100）；范围见胶片模型规格第 1.5、13.2、19、22、27 节，`validate` 检查，非法时报稳定错误码 `edit.invalid_param`。第 1 版（`[exposure] ev`）、第 2 版（缺 `halation`/`dir`/`grain`）、第 3 版（缺 `frame`，按 135）、第 4 版（缺黑白三项，取默认）、第 5 版（缺 `light`）、第 6 版（第 7 版字段不变，只改默认相纸和直扫编号的含义）、第 7 版（缺 `surface`，按 `clean`）、第 8 版自动迁移到当前版本；`migrate_8_to_9` 对第 1–8 版静默去掉旧的 `light`（场景光源，已删除）和 `dir`（DIR 恒为 1.0），旧 `halation` 倍率 ×25 换到 0–100，缺的色温、色调和 `[tone]` 取 0。胶片、相纸存内部编号（SIM-06）：找不到对应的胶片包时用默认的一对（Portra 400 → Portra Endura，D-34）渲染、界面提示，编号原样保留（`docs/specs/film-data.md` 第 5 节）。
- `History`：撤销、重做（UX-03）。`commit` 记一步（值没变不算），`undo`、`redo` 换回旧值；每一步存一份完整的值，不限步数。拖动滑块时外壳拿临时值去渲染，松手才 `commit`，一次拖动算一步。撤销历史不存进文件。
- 读写：`to_toml(编辑状态, 程序版本)`、`from_toml(文本)`。参数附属文件、预设、复制设置都用这一种格式（UX-04、UX-07）；文件放在哪里由外壳决定（桌面的附属文件见第 4 节）。
- 文件格式的规则：
  - 开头是 `format = <整数>`（格式版本）和 `app = "<写入它的程序版本>"`。`app` 由外壳给出，只做记录，读的时候不看，缺了也能读。后面是各节参数。
  - 写出的内容有任何变化（加参数、删参数、改名、改单位或含义），格式版本都要加一，同时换掉测试里的格式样本（`edit/tests.rs` 的格式样本，第 9 版是 `FORMAT_9_SAMPLE`，它和写出的文本逐字比对）。不加的话，旧程序读到新文件可能悄悄丢参数。
  - 读到比程序新的格式：报错，外壳不能覆盖这个文件，否则新版本写的参数会丢。读到旧格式：逐版迁移到当前版本（第 9 版要覆盖第 1–8 版的迁移测试）。
  - 缺的节、缺的参数取默认值（默认就是“不调整”或标称物理量），认不得的键报错，不悄悄丢掉；数值必须是有限数（TOML 能写 `nan`、`inf`）。
- 软件更新改了胶片数据或模型时，旧照片按新版本渲染，不做“处理版本”（需求第 9 节）；文件里的 `app` 只用来查问题。

参数附属文件（格式第 9 版）示例：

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

### 规划中的部件

| 部件 | 做法 | 对应需求 |
|---|---|---|
| 输入转换（M2 实现，M5 升 v4，2026-11-26 升 v6，2026-11-30 定 v7，`spektrum_core::input_transform`） | 按色彩空间说明把外壳交来的 16 位（`rgba16uint`）或 8 位（`rgba8uint`）像素查表线性化（RAW 的 A 通道是分母，见 `recover_highlights`），按面积平均缩小到渲染尺寸（支持按图块区域 `transform_region`），乘矩阵转到工作空间；输出 `rgba32float`。v7 加 `halation_stats`：打开照片时给光晕网格每格算“两组统计”（D-43）。不读编辑状态，渲染调度缓存其输出 | IN-01、IN-02、IN-03、SIM-04 |
| 渲染调度（M2 实现，M4 扩展，`spektrum_core::schedule`） | 请求序号、过时结果的判定、拖动先出低分辨率（含 M4 负片交互预算 `1536×960`）、输入转换与负片前缀缓存、分步提交、100% 局部视口（`render_region`）与全分辨率分块（`render_tiled`）。桌面预览、批量缩略图（试条/胶片对比）与后台分块导出各用独立 `Scheduler` 实例与独立 `RequestClock`，互不干扰 | UX-01、UX-02、UX-05、UX-06、PERF-03 |
| 胶片流水线（M3 实现，M4 拆分与空间/颗粒，M5 透射正片与自动测光，2026-11-26 扩展彩色正片，`spektrum_core::film`、`spektrum_core::chain`） | 拆分为 `NegativeStage`（L1 前的色温、色调 + L1–L2 + 散射/光晕/DIR（`dir_sign = ±1`，强度恒为 1.0）/颗粒）和 `PrintStage`（另含 `[tone]` 的影调与 Oklab 色彩；负片走 L3–L5 反射相纸或透射电影正片 VISION 2383；彩色正片走 `reversal_scan` 透射直扫跳过 L3/L4），按 `[film]` 缓存 L1–L2 输出，均输出 `rgba32float`；接 `DisplayEncoder`（v5）或 `ExportEncoder`（v1）；内置确定性自动测光 | SIM-01、SIM-02、SIM-04 |
| 胶片数据（M3 实现，M4 升 v2，M5 扩至 1.0 全库，2026-11-26 阶段 1–3 扩容，阶段 3 升 v3） | 胶片和印放介质的光谱数据、MTF 拟合空间参数与 48 μm 颗粒度曲线，全部自己从厂商数据手册数字化（D-10），格式 v3 见 `docs/specs/film-data.md`（D-32、D-35、D-39）。含 16 款彩色负片 + 7 款彩色正片（反转片）+ 3 款黑白负片（带 Kodak WRATTEN 2 No. 8、21、25、58 四片滤镜的光谱）+ 6 款印放介质 + 2 款黑白可变反差相纸共 34 款胶片包，外壳读出文本交给 `FilmStock::from_toml` | SIM-05、SIM-06 |
| 导出编码（M5 阶段 2 已实现，`spektrum_core::export_encode`） | 把线性结果转换到导出色彩空间（sRGB、Display P3、Adobe RGB），方案 A 收域，编成 8 位（TPDF 抖动）或 16 位（无抖动就近取整），并提供自生成的 ICC.1:2022 Matrix-TRC 配置文件字节 | OUT-01 |

### 数值和性能的设计约束

下面几条原来来自架构审计时的数值实验，M3 胶片模型规格第一轮（2026-11-22）复核过，改了的地方写明了；实现后用本项目自己的 f64 参考和数字化的手册数据重新验证：

- 光谱采样 380–780 nm，每 5 nm 一个，共 81 个（确认；第二轮用真数据量过，5 nm 对 1 nm 最大 0.64 个码值、ΔE00 0.07，仍按 5 nm），积分按 5 nm 求和；标准观察者 CIE 1931 2°，数表照 D-25 使用。厂商手册的染料光谱密度有的只画到 400–700 nm（Portra 400、Endura Premier），外推规则和敏感度见胶片模型规格第 16 节：负片青染料在 700 nm 以外几种合理的形状之间输出只差 ≤ 0.2 ΔE00。
- 计算用 f32。级间存储改为 `rgba32float`（D-21）：负片染料量存 f16 时，合成链路上整条链最大差 0.54 个码值（按 D-22 的量法），按 sRGB 原色量是 5.1 个。输入转换的输出本来就是 f32（IN-02，它的规格第 2 节）。检查点一带宽紧时，胶片环节的输出是第一个可以改 f16 的地方（代价最大 0.16 个码值）。
- 查找表是模型的一部分（D-22），在着色器里手动插值：曝光表二维，3 × 65²（光谱重建，D-23、D-28）；染料量曲线 4096 点；印放 33³、扫描 65³（存 lg XYZ），都用四面体插值。真数据（Portra 400 → Endura）上的离散误差：印放 33³ 0.12 个码值，扫描 65³ 0.11 个，组合 0.11 个（胶片模型规格第 6.4 节）。
- QA-02 量的是胶片流水线的输出（显示编码之前），按工作空间原色、sRGB 传递函数编码成 10 位比较（D-22）。
- 查找表只在第一次用到某款胶片、相纸时在 CPU 上按 f64 建（参考实现和 GPU 用同一张表），存 f32 上传，不做磁盘缓存；建好的留在 `FilmLibrary` 里，预览、缩略图、导出共用（胶片模型规格第 17 节），缩略图选区刷新一批不再逐格重建；实验程序单线程，换胶片约 0.1 s、换相纸约 0.2 s（胶片模型规格第 7.1 节）。印放曝光和滤色（D-28）都只是相纸三层的 log 曝光各加一个数，拖动时不重建任何表。
- 性能的大头是光晕、DIR 扩散这类空间运算，不是逐像素的查表。
- 不用 double-float 这类依赖精确浮点的技巧：Metal 后端默认开着快速数学。
- 颗粒：缩小显示时只要求统计上一致，100% 放大时才按图块渲染真实颗粒。
  - 2026-11-27 Phase 4A 起，颗粒是固定在胶片物理坐标上的预计算瓦片（胶片模型规格第 26 节），只由整图坐标决定，所以整幅、100% 视口、分块逐位一致。
  - GPU 上每个 `NegativeStage` 实例各有一套颗粒缓存：每卷一份 Q14 `i32` SAT（彩色 12.75 MiB、黑白 4.25 MiB，最多 4 卷，≤ 51 MiB）；按本帧像素边长预烘焙的半精度纹理 2 槽（每槽 0.56–9 MiB，峰值 18 MiB；2026-11-27 之前是 `Rgba32Float`，峰值 36 MiB，D-35 补充十）；建表时还有一块 4.32 MiB 的临时缓冲。
  - 颗粒为 0 时一点都不分配。桌面有预览、缩略图、导出三个实例；左侧胶片栏的缩略图批次把颗粒置 0（`editor/stock.rs`），缩略图实例因此不分配颗粒显存，也不会每批在 GPU 上轮流重建 26 款胶片的瓦片。

每帧预算（UX-01，2026-11-26 按 D-40 修订）：**硬底线为 60 Hz**（每帧 16.67 ms），扣掉读回与界面 GPU 开销，留给整条引擎（含显示编码）的硬预算约 **14 ms**（预览链路 PERF-01 硬底线 p95 ≤ 16 ms）；**120 Hz 降级为高端高刷机型的加分项**（每帧 8.33 ms，引擎参考目标约 7 ms，预览链路参考目标 ≤ 8 ms）。早期 M3/M4 检查点按 7 ms / 120 Hz 严口径推进，使 M1 Pro 实测已具备充足性能余量（详见第 4 节与 `docs/measurements/`）。

## 4. 桌面外壳 spektrum-desktop

### 线程

- 界面线程：GPUI，负责布局、事件、把图片交给 GPUI 显示。
- 界面线程发请求：用 `RequestClock` 发序号，带上编辑状态、照片在屏幕上占的物理像素和请求的种类（拖动中、松手补全）。还没被渲染线程取走的请求只留最新的一个。
- 渲染线程：持有外壳创建的 wgpu 设备，上传照片、运行引擎和读回。用引擎的渲染调度跑胶片流水线（第 3 节，`chain::scheduler`，BGRA 字节顺序）：`Scheduler` 选尺寸、一步一步提交，最后一步一出来就提交读回；读回之后、交给界面线程之前用 `DisplayGate` 决定显不显示。桌面没有自己的一套序号或过时判定。

### 预览通道（已实现，代码在 `src/preview/`）

1. 照片适应视口（可以放大），居中，起点对齐物理像素；照片占的这块物理像素就是请求里的显示尺寸（`RenderRequest::display`），周围的空白不算。
2. 渲染线程经渲染调度跑胶片流水线（输入转换 → 胶片 → 显示编码），得到 8 位、BGRA 字节顺序的纹理；macOS 编到 Display P3，其他平台暂时是 sRGB（下面“显示色彩管理”）。输入转换的输出按渲染尺寸缓存，拖参数时只跑后两个环节。
3. `copy_texture_to_buffer` 读回内存，每行按 256 字节对齐，两块缓冲轮换。读回后问 `DisplayGate`，过时的不交给界面。
4. 包成 `RenderImage`，界面线程用 `paint_image` 画进照片占的那块区域（拖动中先出低分辨率时由 GPUI 放大）；新图进图集后，用 `drop_image` 释放上一帧。

什么时候发哪种请求：拖曝光滑块时每次变化发“拖动中”，松手发“补全”；拖窗口大小时尺寸每次变化发“拖动中”，停下 150 ms 后发“补全”；打开照片、撤销、重做、在数值框里定下值时直接发“补全”。

macOS（M1 Pro，120 Hz）实测：2560×1600 视口，读回 0.71 ms、上传 2.44 ms、显示 0.49 ms（p50），合计 p95 4.18 ms。上传约占三分之二，是 GPUI 图片通道固有的开销。整帧拷贝的耗时大致是 0.5 ms 加每百万像素 0.77 ms：4K 视口 p95 7.28 ms，已经接近 8 ms；5K、6K 全屏估计要 12–16 ms（没有实测），只能靠渲染调度的“拖动时先出低分辨率”。详见 `docs/measurements/2026-11-21-m1-preview-macos.md`。

M3 接上胶片流水线后的 UX-01 检查点一（2026-11-23，同样的视口和合成照片，拖负片曝光，内建屏 120 Hz，接电源）：引擎渲染 p50 5.19 ms、p95 5.42 ms（预算约 7 ms，占位链是 2.80 ms）；合计 p95 6.08 ms，平均 119.7 帧/秒，7199 次变化里 20 次少一帧；读回的 GPU 部分 p50 从约 0.2 ms 变成 1.79 ms（GPU 一直被引擎占着，拷贝排在后面），上传略快；连续 10 分钟 119.8 帧/秒、合计 p95 6.09 ms，内存不涨。详见 `docs/measurements/2026-11-23-m3-checkpoint1-macos.md`。

M2 接上占位流水线后（2026-11-22，合成照片 3840×2400 适应 2560×1600 视口，拖曝光 60 秒）：合计 p95 5.1 ms（M1 测试图时 3.86 ms），平均 118.4 帧/秒，内存拖动开始 10 秒后持平（约 545 MiB，多出的是原图纹理和 f32 中间结果）。多出来的耗时主要在上传（p50 2.38 → 2.72 ms）、读回（p95 0.75 → 1.38 ms）和布局（0.09 → 0.24 ms）：引擎每帧读写的数据比测试图多（曝光的输出是 f32），和 GPUI 抢显存带宽；界面元素也多了。仍在 8 ms 以内；新图跳帧 78 次（上次 3 次），其中约 20 次集中在 12.7 秒附近的一次 0.5 秒卡顿（present 等了 13 ms）。M3 的 UX-01 检查点带胶片引擎重测。

GPUI 自己的渲染器在 macOS 用 Metal，Windows 用 DirectX 11，Linux 用 wgpu。引擎的 wgpu 设备和它互不相干，两边只交换一张 8 位图片。Windows 和 Linux 的图集实现和 macOS 不同（Linux 每帧多一到两次 CPU 拷贝），要在真机上测过才算数（M6）。

### 编辑器（M2 实现，M3 加胶片参数，M4 加空间/颗粒控制与 100% 缩放，M5 补全暗房交互，2026-11-24 重构为悬浮磨砂暗房工作台，代码在 `src/theme.rs`、`src/settings.rs`、`src/ui/`、`src/assets.rs`、`src/editor/`、`src/presets.rs`）

- 主题、用户设置与毛玻璃基础组件（`src/theme.rs`、`src/settings.rs`、`src/ui/glass.rs`、`src/assets.rs`，规格见 `docs/design/desktop-ui.md`）：内置中性无色偏的 `Spektrum Studio Light` 与 `Spektrum Studio Dark` 双套主题，默认深色，可改为跟随系统或锁定浅色；窗口打开时显式将 `gpui_kit::base::Root` 底色设为透明（覆盖 `gpui-component` 的不透明背景插件），透出 macOS `WindowBackgroundAppearance::Blurred`（Windows 11 为 `MicaBackdrop`）硬件级模糊底层；所有壳层、主浮卡、页头、对话框分组卡、印样卡、胶囊切换器与微徽标统一复用 `GlassSurface` / `GlassTier` / `GlassStyleExt` 毛玻璃基础原语，透明度（0%–85%，默认 48%）、照片画布纯中性衬底明暗与左侧文件栏偏好均持久化到 `<用户目录>/settings.toml`（底线 4）；`SpektrumAssets` 组合 `assets/logo/` 矢量徽标、按需嵌入的 Lucide 摄影图标与 `gpui-kit` 默认组件图标。
- 主窗口：采用无割裂一体式透明顶栏（`gpui_kit::component::TitleBar`，左区为侧栏开关 `⌘B`、Spektrum 光谱徽标、当前照片/配方身份与「打开文件…」，中区为悬浮磨砂胶囊模式切换器「预览 / 试条 / 对比」，右区为撤销/重做、精致主视觉「导出…」与关于），下方磨砂壳层以统一 `0.5rem` 外边距与间距托起三张等高页头（38 px）的圆角浮卡——左侧可折叠「文件浏览器浮卡」（`editor/browser.rs`，浏览文件夹/受支持照片并标出 `.spektrum` 参数指示点，左下角停靠「设置」入口 `⌘,`）、中间「暗房舞台浮卡」（页头带文件名/像素尺寸/状态徽标与「适应 / 100%」胶囊切换，后台导出时页头下方内嵌非阻塞进度条与取消按钮，主体为中性画廊/暗房底衬上的预览、试条或胶片对比网格，无照片时为美术馆级空状态，打开设置时通透承载 `editor/settings_page.rs` 实时预览毛玻璃透明度）与右侧「参数工坊浮卡」（页头带拷贝/粘贴参数快捷按钮，主体为三个平铺分组，可用 `⌥⌘B` / `Ctrl+Alt+B` 折叠）。打不开时弹出通知说明原因。
- 参数面板（SIM-03，D-29、D-35、D-36、D-43）平铺分组（`ui::PanelSection`，不套卡片），比窗口高时可以滚动。2026-11-30 定（D-43，方案阶段 3 实现）按修图高频优先排为 预设 → 负片 / 正片 / 黑白负片 → 影调与色彩 → 印放：
  - “预设”（`src/presets.rs`，UX-04）：整份保存、应用与删除 `<用户目录>/Presets/<名称>.spektrum`（复用引擎 `edit::to_toml`/`from_toml`，底线 4）；应用预设记一步撤销，删除走明确命名对象的 `AlertDialog` 确认。
  - “负片”：胶片（下拉选择，列出全部负片，按商品名显示、存内部编号，`editor/stock.rs`）、曝光（±5 档，步长 0.01，步进 0.1 档，打开默认仍为 `0.0`，标签旁设手动「自动测光」微胶囊按钮，经 `InputTransform` 降采样 ≤ 512 px 读回调用引擎 `film::auto_exposure_rgba32f` 并记一步撤销），色温、色调（各 ±100，步长 1，步进 5，冷—暖、偏绿—偏品低饱和微渐变轨道，黑白时隐藏）、光晕（0–100，默认 25，步长 1，步进 5）、颗粒（0.00–2.00，默认 1.00，步长 0.05，步进 0.1，0 为关闭）。最上面是画幅（分段胶囊 S16、半格、135、645/66、67、69，默认 135，点一下记一步撤销，`ui::PillSwitch`）。原来的场景光源胶囊和 DIR 效应滑块去掉（D-43）。
  - “影调与色彩”（2026-11-30 加，D-43；命中负片缓存）：反差、高光、阴影、色彩（各 ±100）、色彩深度（0–100），高光、阴影左暗右亮；彩色正片同样全开，黑白负片只有高光、阴影。
  - “印放”：印放介质（`SelectGroup` 分「彩色相纸」「电影正片」两组显示，默认 Kodak Portra Endura，允许与任意负片自由搭配，D-34、D-36）、曝光（±3 档，步长 0.01，步进 0.1）、滤色青、品、黄（各 ±50 CC，步长 1 CC，步进 5 CC，标签前附低饱和光学滤片圆点）。印放曝光和滤色的范围是界面定的（胶片模型规格第 13.2 节），比引擎的有效范围（±20 档、±200 CC）小，滑块才调得细；第三层校验核对过负片欠曝 2 档到过曝 3 档都能在这个范围里把中灰调回中性（规格第 18.1 节）。
  - 数值参数都用同一个控件（`editor/param.rs`：滑块加等宽右对齐数值框，支持非对称 `[min, max]`、自定义默认值、偏离默认值微圆点指示、双击标签一键复位记一步撤销、光学色点与标签旁动作按钮）；同一面板里有两个“曝光”，读屏软件念的名字写全（“负片曝光”“印放曝光”）。
  - 参数里的胶片、印放介质编号找不到对应的胶片包时，选择框什么也选不中、写明缺哪款，预览用默认的一对（film-data.md 第 5 节）。
- 试条与胶片对比（`editor/darkroom.rs`、`preview/thumbnails.rs`，UX-05）：独立 `ThumbnailRenderer` 线程持有独立 `Scheduler` 与 `RequestClock`，复用主预览已上传的 `wgpu::Texture`（零额外原图显存拷贝），长边 ≤ 560 px 批量渲染；同批自动复用输入转换缓存（印放类试条同时命中负片缓存）。试条支持选维度（负片曝光、印放曝光、青/品/黄滤色）、步进（±1/3、±1/2、±1 档或 ±5、±10、±20 CC）与格数（5 或 7 格）；胶片对比支持在负片或印放介质间多选 2–6 款同屏网格并排。点击任一格直接应用到主编辑并记一步撤销；退出视图或换批立即取消剩余格并通过 `window.drop_image` 释放图集。
- 导出对话框与「关于」页：`editor/export_dialog.rs`（`⌘E` / `Ctrl+E`）选择 JPEG 8 位（sRGB / Display P3）或 TIFF 16 位（sRGB / Display P3 / Adobe RGB）并经系统保存框指定路径，在独立 `"spektrum-export"` 线程共用 `wgpu::Device`/`Queue` 与原图纹理分块渲染写出，导出途中不阻塞主预览（选中彩色正片时隐藏印放介质并仅在 EXIF `ImageDescription` 写入 `Film: <正片>`）；`editor/about.rs` 展示版本、许可、SIM-06 商标声明，并动态按四组（彩色负片、彩色正片、彩色相纸、电影正片）列出 `FilmLibrary` 中全部 29 款胶片/印放介质依据的厂商手册编号、标题、版本日期与版权出处。
- 彩色正片（反转片）界面交互遵循 D-39 方案 A：左侧胶片工坊新增「彩色正片」分组（`FUJIFILM` / `KODAK`）；选中任意彩色正片时，舞台页头仅显示正片名，右栏胶片节动态切换为「正片 / 正片曝光」，右栏「印放」节折叠为「正片直扫」说明卡，左栏「印放介质」节灰显禁用并标注「正片直扫」，底层 `EditState.print` 原值保留不清空（`EditState` 维持 `format = 4`），切回任意负片即无缝恢复印放参数。
- 黑白暗房（阶段 3，D-39）：左栏胶片工坊新增「黑白负片」分组（`KODAK`），印放介质节在选中黑白负片时换成「黑白相纸」（`ILFORD` 两款），选中彩色负片时换回彩色相纸；`[print] paper` 和 `[print] bw_paper` 各存各的（`EditState` 升 `format = 5`，第 1–4 版无损迁移；现行第 9 版）。右栏胶片节在黑白时多一行「镜头滤镜」胶囊切换（无 / 黄 / 橙 / 红 / 绿，色点用 `theme.rs` 的镜片令牌），印放节把 CMY 滤色换成「反差号数」滑块（00、0、½ … 5，每半号一档，数字按等宽排版）；导出 EXIF、预设、剪贴板、关于页都带上滤镜和号数。
- 编辑状态归编辑器：撤销历史是 `edit::History`（UX-03）。拖滑块时拿临时值渲染，松手才 `commit`，一次拖动算一步；在数值框里回车、离开或点步进按钮、换胶片/印放介质、自动测光、应用预设、粘贴参数、点选试条/对比格也各算一步。数值按各自的步长取整后才记下来，附属文件里不会出现 f32 的尾数。换胶片、相纸时渲染线程先建表（约 0.1 s）再渲染。
- 打开（⌘O）、导出（⌘E）、撤销（⌘Z）、重做（⇧⌘Z / Ctrl+Y）、拷贝参数（⌘⇧C）、粘贴参数（⌘⇧V，读写 `EditState` TOML 到系统剪贴板，UX-04）、视图切换（⌘1 缩放、⌘2 试条、⌘3 对比）与关于均在应用一级注册，菜单、快捷键和工具栏调同一组方法。数值框有焦点时，⌘Z 先撤销框里的文字。
- 解码在后台线程做，不卡界面；命令行给了照片路径时启动就打开它。

### 界面文字（M2，语言文件在 `locales/app.yml`，代码在 `src/locale.rs`）

做法 2026-11-22 定（UX-08）：

- 用 rust-i18n（MIT，gpui-kit 用的同一个库）的 YAML，和 gpui-kit 自己的语言文件同一种写法（`_version: 2`）：一条文字下中英写在一起。代码里用 `t!("键", 占位符 = 值)` 取，键按用途分组（`menu`、`command`、`editor`、`photo_error`……），描述意图，不描述字面。
- 跟随系统语言：启动时用 sys-locale 读系统语言，`zh` 开头（简体、繁体都算）用中文 `zh-CN`，其他情况（包括读不到）用英文 `en`。这是 rust-i18n 的全局设置，gpui-kit 组件自带的文字也跟着换。英文缺了的条目退回中文。
- 先写中文；M2 的条目英文也已写上，M6 发布前再整体检查一遍（路线图）。
- 完整的句子带句号，按钮、菜单、标签不带；省略号用“…”一个字符。整句放进一个条目，不在代码里拼接译文片段。
- 引擎（spektrum-core）和第三方库（tiff、系统 I/O）给的出错细节原样填进 `%{detail}`，不翻译。引擎要给 iOS 共用，不放界面文字；它的出错细节现在是中文，英文界面里会夹着中文细节，M6 补英文时再看要不要给引擎的错误加编号、由外壳翻译。
- 不算界面文字的照旧写在代码里：日志、命令行提示、基准测试的输出和报告。产品名 Spektrum 不翻译。
- 测试（`src/locale/tests.rs`）检查：代码里 `t!` 用到的键中英都有；中英的键和占位符一致；语言文件里没有闲置条目；英文里没有汉字；不用三个点代替省略号。

### 参数附属文件（M2，代码在 `src/sidecar.rs`）

规则 2026-11-22 定（UX-07，D-18）：

- 编辑状态用 `edit::to_toml` 写成 TOML 文本，存在照片旁边：照片的完整文件名后面加 `.spektrum`（`IMG_0001.tif.spektrum`）。写的程序版本是桌面版的版本号。
- 照片旁边写不进去（没有权限、只读的卷、磁盘满……写临时文件或改名时出任何错）时，改存用户目录，这张照片以后也一直存那里：`<用户目录>/Sidecars/<照片文件名>.<照片绝对路径的 FNV-1a 64 位哈希，16 位十六进制>.spektrum`。路径先规范化（`canonicalize`）再算哈希；哈希自己实现，不用标准库的 `DefaultHasher`（算法不保证稳定）。用户目录：macOS `~/Library/Application Support/Spektrum`，Windows `%LocalAppData%\Spektrum`，Linux `$XDG_DATA_HOME/spektrum`（没设时 `~/.local/share/spektrum`）。
- 读：打开照片时和解码一起在后台读。先找照片旁边，再找用户目录；两处都有时取最近改过的那个（照片旁边的文件写不进去以后，新的参数在用户目录里）。读到哪个，以后就往哪写。
- 写：每记一步、每次撤销重做都写一次（文件只有几十字节，在界面线程上直接写）。先写 `<文件名>.tmp` 再改名，不会留下半个文件。两处都写不进去时提示一次（每张照片），修改留在内存里。
- 读不了的文件不覆盖：格式比本程序新（`FileError::NewerFormat`）、内容坏了、没权限读，都提示原因，参数从默认值开始，这张照片这次的修改不保存，工具栏标出“参数不会保存”。
- 刚打开、还没改过的照片不写文件；基准测试的合成照片没有附属文件。

### 照片导入（16 位 TIFF 已实现，M2；DNG 已实现，M3；代码在 `src/photo/` 和 `crates/spektrum-raw`）

外壳只解码，交给引擎像素值和色彩空间说明（第 3 节）。规则 2026-11-22 定（D-17）：

- 用 `tiff` crate（MIT）解码，支持不压缩、LZW、Deflate、PackBits，交错和分通道存放都行；多页 TIFF 只读第一页。方向标签（Orientation）在解码时转正。
- 只收 16 位无符号整数的 RGB。带 Alpha 或其他附加通道的也收，只取 R、G、B。8 位、浮点、有符号整数、灰度、CMYK、YCbCr、Lab、调色板都打不开，提示具体原因（8 位在 M5，IN-03）。
- 嵌入的 ICC 字节原样交给 `SourceColorSpace::from_icc`。引擎读不了的配置（例如只有查找表，输入转换规格第 1 节），照片打不开，不悄悄换成别的色彩空间。没有 ICC 时按 sRGB 处理，界面提示一句。
- 宽或高超过设备的 `max_texture_dimension_2d`（M1 Pro 是 16384）时打不开，在解码像素之前就查。
- 像素排成 RGBA（A 填 65535，引擎不读）上传成 `rgba16uint` 纹理，每次 `write_texture` 最多 32 MB，免得一次要一块和原图一样大的中转缓冲。

DNG（IN-01，2026-11-23 实现）。文件的 IFD 0 里有 DNGVersion 就当 DNG（只读文件头和 IFD 0 判断），交给 `spektrum-raw`：

- rawler 只用来解析 TIFF 结构、解压原始图（不压缩、有损 JPEG、JPEG XL）；去马赛克 2026-11-26 起自己按论文写（`spektrum-raw` 的 `demosaic`，规格 `docs/specs/demosaic.md`，D-20 补充二），在白平衡后的平方根域里算，交给引擎的仍是未白平衡的值。它的线性化查表带随机抖动、遇到不支持的写法有时 `todo!()`，所以线性化表、黑电平、白电平（DNG 第 5 章）自己做，解压交给它之前去掉 LinearizationTable 标签，它的 panic 接住当成解码失败。
- 无损 JPEG（压缩方式 7，相机和手机 DNG 最常用的）自己解（`spektrum-raw` 的 `ljpeg`，照 ITU-T T.81 附录 H）：rawler 0.8.0 的解码器不认重启标记（DRI、RSTm），三星 Galaxy S23 的 DNG 从第一个重启点起就解坏了。支持预测器 1–7、点变换、重启间隔（整行的倍数）、1–4 个分量，条带和瓦片（瓦片并行）；JPEG 帧的宽、高、分量数不必和块一致，样本按顺序铺进块里（DNG 规范第 21 页）；DNG 1.1 以前的 16 位差值写法照第 123 页。2026-11-23 用 4 张没有重启间隔的真 DNG（Ricoh GR III、Canon 5D Mark III 经 DNG Converter、Pixel 7 Pro、iPhone 12 Pro）对照 rawler，逐位相同（`real_files_match_rawler`，要手动指定样张目录）。
- 顺序照 DNG 规范：文件里的原始值 → OpcodeList1 → 第 5 章（线性化表、BlackLevel 加 BlackLevelDeltaH/V、除以白电平减最大黑电平，裁到有效区）→ OpcodeList2 → 去马赛克 → OpcodeList3 → 默认裁切并量化成 16 位（0 是黑电平、65535 是白电平；黑电平以下的值留到这一步才裁成 0）→ 引擎的高光恢复（输入转换规格第 4.6 节，2026-11-26；写回的 A 通道是分母）→ 方向。高光恢复 2026-11-29 起挪进 `spektrum-raw` 的流水线（D-42 补充三；以前是外壳在转向之后调 `recover_highlights`，两种顺序逐位相同），桌面和 Web 拿到的像素已经恢复过，只调用引擎、不自己写。
- 分带（D-42 补充三，`spektrum-raw` 的 `develop`）：`prepare_bytes` / `prepare_file` 做到去马赛克之前；拜耳图、没有 OpcodeList3 的得到 `PreparedBayer`，可以按行带切成 `band_input`（固定小端字节）交给 `develop_band`，各带去马赛克（子图 + 16 行余量 + `trim` 平移 CFA 相位）→ 裁切量化 → 两道汇合（高光恢复的直方图、二阶矩）→ 恢复 → 转向，交出输出空间里的矩形，拼起来和整图路径（`develop_all`，`decode_*` 由它实现）逐位相同。LinearRaw 和带 OpcodeList3 的 DNG 在 `prepare` 里就按整图路径解完。
- OpcodeList（第 7 章）全部 14 种操作都做了：WarpRectilinear、WarpRectilinear2、WarpFisheye（三次卷积重采样）、FixVignetteRadial、FixBadPixelsConstant/List、TrimBounds、MapTable、MapPolynomial、GainMap、DeltaPerRow/Column、ScalePerRow/Column；规范没写的细节（增益图的像素中心、空区域等于整幅图、第 1 阶段的单位）照 Adobe DNG SDK 1.4。不认识的、版本比 1.7.1 新的操作：可选的跳过并写日志，必需的打不开并说明。“可选的 WarpRectilinear2 后面紧跟的 WarpRectilinear / WarpFisheye 跳过”的规则照做。
- 主图取 NewSubFileType 为 0 的 CFA 或 LinearRaw 图（IFD 0、SubIFD、IFD 链里找），DNG 1.6 起的增强图、深度图、语义蒙版不会被选中。
- 这一版只收：颜色通道 3 个（2×2 的 RGB 拜耳阵列、方格排列，或 LinearRaw）、整数采样、位深不超过 16、方形像素。浮点 DNG、四色 CFA、单色、非方形像素（DefaultScale 不是 1）、分平面存放、分块或交错存放（SubTileBlockSize、RowInterleaveFactor、ColumnInterleaveFactor 不是默认值；只有非无损 JPEG 的 2×2 交错交给 rawler 还原）的打不开，提示具体原因；OpcodeList1 里的 TrimBounds 也不支持（会让第 5 章的有效区对不上）。非方形像素先不支持，项目所有者 2026-11-23 同意。
- 两处容错（2026-11-25，各由一张真 DNG 查出）：不压缩的条带 StripByteCounts 写小、但数据完整而且不和下一条重叠的（大疆 Mavic 3 的哈苏 L2D-20c），按尺寸和位深算的大小读；BaselineExposure、BaselineExposureOffset 分母是 0 的（小蚁 M1）当作没有。文件里字节真不够的、别的色彩标签不是有限数的，照旧打不开。
- DNG 的色彩标签原样放进 `CameraColor` 交给引擎（胶片模型规格第 3.1 节的表）。AsShotNeutral 和 AsShotWhiteXY 都没有时，白点按 D65，工具栏提示一句（D-24 的补充）。
- 宽或高超过 GPU 纹理上限时打不开，按默认裁切和方向算出的输出尺寸在解压之前查。
- 内存：解码途中整幅图存 f32，每一步的结果替换上一步的；线性化和畸变校正时同时有两份，4800 万像素的 LinearRaw 峰值约 1.2 GB，打开以后释放。

### 显示色彩管理（COL-01；macOS 已实现，M3）

- macOS（M3，2026-11-22 实现）：GPUI 默认不给窗口图层标色彩空间（`WindowOptions` 的 `use_display_p3` 默认关），系统不做颜色转换，码值按显示器自己的色彩空间解释，sRGB 的预览在 P3 屏上偏艳。做法：
  - 主窗口打开 `use_display_p3`，GPUI 把 `CAMetalLayer` 的色彩空间标成 Display P3（`vendor/gpui-pre-apple-0.3.12/src/metal_renderer.rs` 的 `configure_layer`）；
  - 引擎的显示编码输出 Display P3（显示编码规格 v3），由系统转换到实际的显示器；
  - 两处由桌面的 `preview::DISPLAY_SPACE` 一个常量决定（`USE_DISPLAY_P3` 由它推出），不会一边改了另一边忘改。
  - 这个开关对整个窗口生效：GPUI 只给图层标色彩空间，不转换界面自己的颜色，界面颜色的码值也按 Display P3 解释。在 P3 屏（M1 Pro 内建屏、Studio Display）上，以前不标时也是按屏幕的 P3 解释，所以看起来几乎没变；在 sRGB 外接屏上，界面里的彩色（主题色、选中态）会稍艳一点，灰色不受影响。暂时接受，不另做界面颜色的转换。
  - 核实（2026-11-22）：项目所有者在内建屏上用一张嵌 Display P3 配置的 16 位测试图（P3 纯色、sRGB 纯色、常见色、灰阶）和系统的“预览”对照，颜色一致，界面颜色没有明显变化。预览基准测试（同一块屏，电池，60 秒）合计 p95 4.42 ms，120.0 帧/秒，新图跳帧 0，标了 Display P3 以后没有变慢。
- Windows、Linux（M5 阶段 2 实现，代码在 `src/preview/display_icc.rs`；真机验证在 M6）：
  - Windows：通过 `GetDC(null)` + `GetICMProfileW` 读取主显示器默认 ICC 文件路径并读入字节；
  - Linux：优先检查调试环境变量 `SPEKTRUM_DISPLAY_ICC`，否则在运行时 `dlopen("libX11.so.6")` 读取根窗口 `_ICC_PROFILE` 原子（不增加构建期 C 依赖）；
  - 读到的 ICC 字节交给 `DisplayProfile::from_icc`（仅支持 Matrix-TRC）构建 `DisplayTarget::Icc` 传给引擎 `chain::scheduler_with_target`；读不到配置或遇到纯 cLUT / `BToA` 配置时退回 sRGB 并记录日志/提示（D-36 第 8 条）。

### 照片导入（M5 阶段 2 扩展，代码在 `src/photo/` 和 `crates/spektrum-raw`）与成品导出（`src/export.rs`）

- 照片条的缩略图（`photo/embedded.rs`）只用于浏览选片，不进引擎：按 TIFF 结构（IFD、SubIFD、IFD 链）找文件内嵌的 JPEG 或不压缩 RGB 预览，只读预览那一段；不是 TIFF 结构的（CR3）和预览记在厂商私有标签里的，在文件开头 8 MB 里找完整的 JPEG。文件里没有预览时显示图片图标，不为缩略图做整张去马赛克。

- **8 位与 16 位常见格式（IN-02、IN-03）**：在 16 位 TIFF 基础上新增 JPEG（`image::codecs::jpeg::JpegDecoder` 底层 `zune-jpeg`）、PNG（`png` crate 0.18，8 位与 16 位，读 `iCCP` 与 `eXIf`）和 8 位 RGB TIFF 支持；8 位像素直接上传 `rgba8uint` 纹理，不强行扩成 16 位，工具栏提示“8 位图片（宽容度有限）”；无嵌入 ICC 时按 sRGB 并提示。
- **6 品牌主流拜耳 RAW（IN-01，M5 阶段 2）**：`spektrum-raw` 在 DNG 之外通过 `rawler 0.8.0` 支持佳能（CR2/CR3）、尼康（NEF/NRW）、索尼（ARW）、松下（RW2）、奥林巴斯/OM System（ORF/ORI）、宾得（PEF）的拜耳解码，统一走自有线性化、自有去马赛克（`docs/specs/demosaic.md`）与 `CameraColor` 组装进入引擎 DNG 第 6 章色彩链路；富士 X-Trans/RAF、单色/四色传感器与不支持的子格式明确拒收并提示转 Adobe DNG Converter 线性 DNG。机内缩小的 RAW（佳能 sRAW/mRAW、尼康 sNEF、索尼小尺寸 RAW，rawler 给 3 通道 LinearRaw）和非方形像素的（尼康 D1X，按 rawler 机型表的比例）也拒收；尼康 HE/HE* 归到“子格式不支持”，不说成文件损坏。rawler 0.8.0 没实现的索尼 ARW6（A7 V 的有损压缩）和没登记的新机型（FX2）等 rawler 发布新版再升级（D-20）。
- **统一 EXIF 与成品导出（OUT-01，D-36 第 7 条）**：`spektrum_raw::RawExif`（桌面别名 `photo::exif::ExifData`）在 DNG、6 品牌 RAW、TIFF、JPEG、PNG 间统一提取拍摄参数与 GPS。`src/export.rs` 调用 `chain::export_scheduler` + `Scheduler::render_tiled`（`1024×1024` 分块，块间查 `RequestClock` 取消），原子写临时文件并改名输出 JPEG 8 位（固定质量 95，sRGB/Display P3）或 TIFF 16 位（无损 Deflate + 水平预测，sRGB/Display P3/Adobe RGB），嵌入引擎自生成的 ICC.1:2022 配置与合并 EXIF（保留 GPS、固定 `Orientation = 1`、写入 `Software = "Spektrum <版本>"` 与 `ImageDescription = "Film: <胶片> | Print: <相纸>"`）。导出对话框（`src/editor/export_dialog.rs`）与后台非阻塞进度/取消交互已在 M5 阶段 3 接入。
- **联网与基准测试**：只有 Velopack 的检查更新，可以关掉；不接任何统计或崩溃上报服务（PRV-01）；基准测试 `--features bench`，见 AGENTS.md。

## 5. 移动端外壳（iOS 先行，独立私有仓库 `spektrum-mobile`，D-38）

- 位于独立私有仓库 `spektrum-mobile`，严禁进入本开源仓库（D-09）；内部分跨三端共享 Rust 层 `crates/spektrum-mobile-ffi`（纯 C ABI）与 `apple/`（iOS SwiftUI）、`android/`（规划中）、`harmony/`（规划中）。开发期通过本地路径引用 `spektrum-core`，开源仓库建远端后切为锁定 SHA 的 Git Submodule。
- **跨三端统一零拷贝上屏**：由各平台原生视图提供窗口层句柄（iOS `CAMetalLayer`、Android `ANativeWindow`、鸿蒙 `OHNativeWindow`），在 `spektrum-mobile-ffi` 内直接创建 `wgpu::Surface`（Display P3）零拷贝呈现，零整帧 CPU 读回；实时直方图调用引擎 `spektrum_core::histogram::GpuHistogram`，每帧仅回读 1,040 字节。
- **照片解码与输入**：iOS 端用 `CIRAWFilter` 解码 Apple ProRAW / DNG / 主流相机 RAW，输出扩展线性浮点 `RGBAh`（`Rgba16Float`）配合线性色彩空间交引擎 `input_transform` v5（D-24）；HEIC / 16 位 TIFF / JPEG / PNG 用 `ImageIO` 解码并保留原样 ICC 交 `SourceColorSpace::from_icc`。FFI 同时保留 16 位原生 + `CameraColor` 入口供未来安卓/鸿蒙纯宽松许可解码器接入；走这个入口的外壳 A 通道要填 65535，上传前调用 `recover_highlights`（v6 起 A 是分母，D-24 补充二）。
- **性能预算与内存保护**：通过 `Scheduler::set_budget(RenderBudget)` 按机型 GPU 档位配置交互像素预算，收到系统内存告警或退后台时调用 `Scheduler::release_caches()` 与 `FilmLibrary::trim_caches()` 主动释放中间显存与非活跃查找表。`Scheduler::release_caches()` 会调到 `Pipeline::release_resources()`：它清掉前缀缓存和各环节的输出纹理，再对每个环节调 `Stage::release_caches()`（D-38 补充二，trait 默认空实现）。`NegativeStage` 借此清掉颗粒的 SAT 池、预烘焙纹理、建表临时缓冲、自己的暂存纹理和已上传的模型表；`PrintStage` 清掉已上传的模型表。下次渲染按需重建，输出逐位不变。CPU 侧的参考颗粒瓦片按需惰性构建，随 `FilmLibrary::trim_caches()` 回收。
- **胶片包加密与合规代号**：离线打包为 AEAD 加密资产包 `stocks.spkp`，运行期在 Rust 内存解密交 `FilmStock::from_toml` 后立即清零（D-27、D-32）。内部胶片编号与桌面端完全一致（`.spektrum` 跨端互通），移动端界面与商店元数据使用中性代号规避商标拒审风险（D-11、D-38）。
- 本仓库对移动端只守引擎侧通用能力、宽松许可（`deny-core.toml` 覆盖 iOS / Android / HarmonyOS 目标）与 `aarch64-apple-ios` 编译检查（M6 建好远端后进 CI）。

## 6. 验证和 CI

- 验证闭环：规格 → f64 参考 → GPU 逐级对比（阈值写进测试）→ 金样图。金样图由 f64 参考生成，只在有意改变输出时用 `cargo update-golden` 重新生成。
- CI（`.github/workflows/ci.yml`，已写好）：
  - 格式检查；
  - 许可证和来源检查：整个工作区用 `deny.toml`，引擎单独用 `deny-core.toml`；
  - 三个平台各跑 clippy、测试和桌面构建：Linux 用 lavapipe，Windows 用 WARP，macOS 用 Metal。CI 里设了 `SPEKTRUM_REQUIRE_GPU=1`，找不到 GPU 时测试失败，而不是跳过。
- GitHub 远端到 M6 才建（2026-11-22 定），在那之前 CI 不运行，靠本地验证：
  - 每次提交前在 macOS 上跑格式、clippy 和测试（命令见 AGENTS.md）；
  - 里程碑验收时，在本地 Docker（Ubuntu 24.04）里用 lavapipe 跑一遍 Linux 的测试，M1 就是这样验证的；
  - Windows（WARP）的测试到 M6 才第一次跑。
- CI 的软件 GPU 只验证对错，不测性能。性能靠真机上的基准测试，记录放 `docs/measurements/`：macOS 在 M1 Pro 上测（M3、M4 各有一个 UX-01 检查点），Windows、Linux 的真机测试在 M6。

## 7. 依赖和版本

- 工具链锁定在 Rust 1.100.0（`rust-toolchain.toml`），`Cargo.lock` 提交进仓库。
- `gpui-kit` 用 `=0.10.0` 锁死，它再锁死 `gpui-pre` 0.3.12。GPUI 系的 28 个 crate 原样放在 `vendor/`，经 `[patch.crates-io]` 使用。
- wgpu 30.0.2，和 GPUI 在 Linux 上用的是同一个大版本。
- 引擎的编辑状态用 serde 1.0.229 和 toml 1.2.2（都是 MIT OR Apache-2.0，2026-11-22 加入；版本和依赖树里已有的相同，没有新增下载）。
- 桌面的 16 位 TIFF 导入用 tiff 0.11.3（MIT，原来只是引擎的测试依赖），开 deflate 和 lzw 两种解压（flate2、weezl，都是 MIT OR Apache-2.0）。2026-11-22 加入，都是依赖树里已有的版本。
- 桌面的界面文字用 rust-i18n 4.2.4（MIT）和 sys-locale 0.3.2（MIT OR Apache-2.0）。2026-11-22 加入，都是依赖树里已有的版本（gpui-component、gpui-base 已经在用）。
- RAW 解码用 rawler 0.8.0（LGPL-2.1，2026-11-22 项目所有者同意，D-20），2026-11-23 做 DNG 导入时加进 `spektrum-raw`，不开可选功能 `rawdb`、`clap`。Cargo.lock 新增 25 个包（rawler 自己、jxl-oxide 一族、libflate、brotli-decompressor、md5、num_enum 等），都是宽松许可（MIT、Apache-2.0、BSD、Zlib），两条 `cargo deny` 检查通过；没有改动已有包的版本。`spektrum-raw` 另用 rayon 1.12.0（MIT OR Apache-2.0，依赖树里已有）。发行包附上 rawler 的许可证文本（M6 打包时做）。
- 引擎的 `cie` 模块放 CIE 1931 2° 色匹配函数（360–830 nm，每 1 nm），照 D-25 署名使用，不是依赖。
- 数字化工具 `spektrum-digitize`（开发工具，不进发行版）用 flate2 1.1.11、sha2 0.11.1、base64 0.22.1（都是 MIT OR Apache-2.0）和工作区已有的 serde、toml、png、anyhow。2026-11-23 加入，都是依赖树里已有的版本，Cargo.lock 只多了这个 crate 自己。第二层校验另用本仓库的 `spektrum-core`（CIE 1931 数表的 V(λ)）和工具里自带的 CIE D55 数表（照 D-25 署名，出处在 `src/check/d55.rs`），没有新的第三方依赖。
- 桌面的 JPEG / PNG 导入与 JPEG 导出（2026-11-24，M5 阶段 2）启用工作区已有的 `image`（0.25.10，MIT OR Apache-2.0，仅开 `jpeg`、`png` 特性，底层为 `zune-jpeg` 0.5.15 与 `png` 0.18.1）和 `png`（0.18.1，MIT OR Apache-2.0），并扩展 `libc` 至 Linux（运行时 `dlopen("libX11.so.6")`）；均为 `Cargo.lock` 中已锁定的包，零新增第三方 crate。
- 升级规则见 AGENTS.md 的“依赖和工具链”。

## 8. Web 端外壳（规划中，开源放本仓库，D-42）

详细设计与 W0–W5 拆解见 [`docs/web-plan.md`](web-plan.md)。

- **双独立 WASM + 双 Worker 生命周期隔离**：
  - **Worker 1（常驻 `Render Worker`，`spektrum-web-render.wasm`）**：封装 `spektrum-core`、`spektrum-photo` 与极简全屏 Blit Render Pass；通过 `OffscreenCanvas` 直接创建 `wgpu::Surface` 零拷贝上屏（利用 `wgpu 30.0.2` 原生 `SurfaceColorSpace::DisplayP3` 支持广色域，经 `RenderGeometry::source_rect` 继承 D-40 补充一的 100% 拖动降分辨率优化），每帧经 `GpuHistogram` 仅异步回读 1,040 字节；仅支持 WebGPU，绝不另写 WebGL2 着色器副本（D-04）；
  - **Worker 2（按需懒加载 `RAW Worker`，`spektrum-web-raw.wasm`）**：封装 `spektrum-raw`（含 `rawler 0.8.0` + `uuid/js`，Brotli 实测 811 KiB）（流水线里含高光恢复）；仅在用户打开 DNG / 6 品牌 RAW 时加载，打开时先由 `spektrum-photo::embedded` `< 50 ms` 秒提内嵌 JPEG 预览上屏，解码后以 `Transferable ArrayBuffer` 零拷贝移交 `Render Worker`（按 32 MiB 分块写入 GPU 显存），随后即 `terminate()` 彻底归还峰值线性内存，同时隔离 `wasm32` 默认 `panic = "abort"` 对主渲染器的冲击。**多核渐进增强（D-42 补充三）**：同一个 WASM 起 1 个协调 Worker 加至多 6 个带 Worker（`RawDecodePool`，主线程只编译一次 `WebAssembly.Module` 发给各 Worker）：协调 Worker 解包、线性化后按行带切开并立即 `terminate()`，各带 Worker 跑同一份去马赛克 → 裁切量化 → 两道汇合（直方图、二阶矩，主线程只转发不透明字节）→ 高光恢复 → 转向，各块经 `begin_raw_photo` / `upload_raw_block` / `commit_raw_photo` 按矩形写进待提交纹理，到齐后安装；结果与单 Worker 逐位相同。不用 SharedArrayBuffer、COOP/COEP。LinearRaw、带 OpcodeList3 的 DNG、裁切后不足 800 万像素的走单 Worker；任一带 Worker 出错就全部终止、单 Worker 重解一次。M1 Pro Chrome 解 61 MP 从约 6 s 降到约 2.1–2.4 s（`docs/measurements/2026-11-29-web-raw-bands-macos.md`）。
- **三层共享与引擎兼容**：`spektrum-core` 将 `Stage: Send` 改为 `wgpu::WasmNotSend` 并为 4 处 `std::thread::scope` 补 `threads <= 1` 串行退路；桌面与 Web 共用 `spektrum-photo`（常规解码、EXIF、内嵌预览、JPEG 95 / 16 位无损 TIFF 导出打包）、下沉的 `ParamSpec` 与缩略图 `StockGallery::build_states`。
- **前端界面、本地工作流与强 SEO**：采用 React + TypeScript + Tailwind（Vite + `pnpm`，`wasm-bindgen-cli` + `wasm-opt` 锁版本构建），在线暗房面向桌面浏览器并沿用 [docs/design/desktop-ui.md](design/desktop-ui.md) 悬浮磨砂暗房设计系统（手机/平板访问暗房时引导下载 App）；全站零第三方 CDN（字体/图标/WASM 全自托管并配 CSP，严守 PRV-01），设置与预设存本地 OPFS / IndexedDB（Chrome/Edge 目录授权支持旁写 `.spektrum`），支持纯本地 URL Hash 配方分享与 Service Worker 离线使用；构建期静态预渲染（SSG）68 个原厂品牌名双语胶片/相纸 SEO 页与 `/download` 导流页（桌面与手机均自适应阅读）。
