# Spektrum 技术架构

> 状态：**草稿，待项目所有者确认**。2026-11-21 由 AI 根据架构审计和 M1 的实现整理；2026-11-22 按确认后的需求文档补了导出编码、参数附属文件、界面语言和联网。
>
> - 本文件讲“东西怎么分、数据怎么走”。规则（底线、依赖、怎么写模块）见 [AGENTS.md](../AGENTS.md)，决定的理由见 [决定记录](decisions.md)，要做什么见 [产品需求](product/requirements.md) 和 [路线图](roadmap.md)。
> - 架构变了，在同一次提交里改本文件。标“规划中”的部分还没有代码。

## 1. 总览

一个 Rust 引擎，两个外壳。引擎只写一份，GPU 部分统一用 wgpu；桌面版和 iOS 版只在界面、照片解码和上屏方式上不同。所有引擎代码都要先过验证闭环（规格 → f64 参考 → GPU 逐级对比 → 金样图 → 三平台 CI）。

```mermaid
flowchart TB
  desktop["桌面版 spektrum-desktop（本仓库）<br/>GPUI + gpui-kit"] -->|Rust 直接调用| core
  ios["iOS 版（另一个私有仓库，规划中）<br/>SwiftUI"] -->|C 接口 · XCFramework| core
  core["引擎 spektrum-core<br/>编辑状态 · 渲染调度 · 胶片环节 · 显示编码 · 导出编码"] --> wgpu["wgpu 30 + WGSL"]
  wgpu --> metal["Metal：macOS、iOS"]
  wgpu --> dx["DX12 或 Vulkan：Windows"]
  wgpu --> vk["Vulkan：Linux"]
```

## 2. 仓库和 crate

| crate / 目录 | 状态 | 内容 | 依赖限制 |
|---|---|---|---|
| `crates/spektrum-core` | 已有 | 引擎，桌面和 iOS 共用；目前只有显示编码 | 只用宽松许可；不依赖任何界面库（CI 用 `deny-core.toml` 检查） |
| `crates/spektrum-desktop` | 已有 | 桌面程序 `spektrum`：界面、预览通道、基准测试 | 工作区许可规则（`deny.toml`，含 3 个已接受的 MPL-2.0 例外） |
| 桌面专用的 RAW 解码 crate | 规划中，名字待定 | 包装 rawler（LGPL） | 只给桌面用，加之前要项目所有者同意 |
| iOS 外壳 | 规划中 | 另一个私有仓库，不进本仓库 | — |

## 3. 引擎 spektrum-core

### 对外接口

- 外壳创建 `wgpu::Device`，交给引擎使用；引擎和外壳的读回或上屏在同一个设备上。
- 引擎的结果是一张 wgpu 纹理，内容是线性 RGB。
- 显示编码（`spektrum_core::display_encode::DisplayEncoder`）把线性 RGB 编成 sRGB、加抖动、量化成 8 位，可以按 RGBA 或 BGRA 字节顺序输出。

### 每个环节的写法

每个环节只有一份实现，都放在引擎里，外壳不得自带副本。每个模块都有：规格 `docs/specs/<模块>.md`、f64 参考实现 `reference.rs`、GPU 版本（`.wgsl` + `gpu.rs`）、逐级对比和金样图测试 `tests.rs`。范例是 `display_encode`，细节见 AGENTS.md 的“架构约定”。

### 规划中的部件

| 部件 | 作用 | 对应需求 |
|---|---|---|
| 编辑状态 | 一张照片的全部参数，是一个可以保存的值，能存成文本；撤销、预设、复制设置、照片旁边的附属文件都只是存取这个值 | UX-03、UX-04、UX-07 |
| 渲染调度 | 拖动时先出低分辨率、松手补全；新请求取消旧请求；一次渲染一组变体（试条、胶片对比）；100% 放大时按图块渲染 | UX-01、UX-02、UX-05、UX-06 |
| 胶片流水线 | 输入转光谱 → 负片曝光 → 冲洗 → 印放 → 扫描 → 显示编码，分级以胶片模型规格为准。印放介质有两种：反射的相纸和透射的电影正片 | SIM-01、SIM-02 |
| 胶片数据 | 胶片和相纸的光谱数据，自己从厂商数据手册数字化（D-10）；每条带出处和许可；用不随显示名变化的内部编号 | SIM-05、SIM-06 |
| 导出编码 | 把线性结果转换到导出的色彩空间（sRGB、Display P3、Adobe RGB），编成 8 位或 16 位。和显示编码一样是引擎环节，要走验证闭环 | OUT-01 |

### 数值和性能的设计约束

下面几条来自架构审计时的数值实验。写胶片模型规格时要确认，实现后用本项目自己的 f64 参考重新验证：

- 光谱采样 380–780 nm，每 5 nm 一个，共 81 个。厂商手册的光谱曲线有的只画到 400–700 nm（例如 Endura Premier 相纸的手册），两头怎么外推要在胶片模型规格里写清。
- 存储用 f16，计算用 f32。负片密度用 f16 存，最终 10 位输出的最大误差约 0.49 个码值。
- 印放用 33³ 的三维查找表（误差约 0.45 个码值）；扫描表在对数空间里存，用 65³（约 0.31）。
- 参数变化时实时重建查找表：33³ 的印放表即使用纯 Python 重建也只要约 0.2 秒，所以不需要按参数做磁盘缓存。
- 性能的大头是光晕、DIR 扩散这类空间运算，不是逐像素的查表。
- 不用 double-float 这类依赖精确浮点的技巧：Metal 后端默认开着快速数学。
- 颗粒：缩小显示时只要求统计上一致，100% 放大时才按图块渲染真实颗粒。

## 4. 桌面外壳 spektrum-desktop

### 线程

- 界面线程：GPUI，负责布局、事件、把图片交给 GPUI 显示。
- 渲染线程：持有外壳创建的 wgpu 设备，运行引擎和读回。

### 预览通道（已实现，代码在 `src/preview/`）

1. 渲染线程按视口分辨率运行引擎（目前是测试图替身），得到线性 RGB 纹理。
2. 引擎的显示编码把它编成 8 位、BGRA 字节顺序。
3. `copy_texture_to_buffer` 读回内存，每行按 256 字节对齐，两块缓冲轮换。
4. 包成 `RenderImage`，界面线程用 `paint_image` 交给 GPUI 的图集；新图进图集后，用 `drop_image` 释放上一帧。

macOS（M1 Pro，120 Hz）实测：2560×1600 视口，读回 0.71 ms、上传 2.44 ms、显示 0.49 ms（p50），合计 p95 4.18 ms。上传约占三分之二，是 GPUI 图片通道固有的开销。整帧拷贝的耗时大致是 0.5 ms 加每百万像素 0.77 ms：4K 视口 p95 7.28 ms，已经接近 8 ms；5K、6K 全屏估计要 12–16 ms（没有实测），只能靠渲染调度的“拖动时先出低分辨率”。详见 `docs/measurements/2026-11-21-m1-preview-macos.md`。

GPUI 自己的渲染器在 macOS 用 Metal，Windows 用 DirectX 11，Linux 用 wgpu。引擎的 wgpu 设备和它互不相干，两边只交换一张 8 位图片。Windows 和 Linux 的图集实现和 macOS 不同（Linux 每帧多一到两次 CPU 拷贝），要在真机上测过才算数。

### 规划中

- 显示色彩管理：macOS 交给 GPUI 图层的色彩空间；Windows、Linux 在交给 GPUI 之前按显示器的 ICC 配置转换（COL-01）。
- 照片导入：16 位 TIFF；JPEG、PNG 等 8 位图片；DNG 和主流拜耳机型的 RAW 经桌面专用的 crate 调用 rawler（IN-01、IN-02、IN-03）。富士 X-Trans 不在 1.0。
- 导出：调用引擎的导出编码，写 JPEG 或 16 位 TIFF，嵌入 ICC 配置文件，保留 EXIF（OUT-01）。
- 参数附属文件：编辑状态存在照片旁边（如 `IMG_0001.CR3.spektrum`）；照片所在位置不可写时存到用户目录（UX-07）。
- 界面文字：集中放在语言文件里，用 gpui-kit 已经带着的 rust-i18n（MIT），中英双语，跟随系统语言（UX-08）。
- 联网：只有 Velopack 的检查更新，可以关掉；不接任何统计或崩溃上报服务（PRV-01）。
- 基准测试：`--features bench`，见 AGENTS.md。

## 5. iOS 外壳（规划中，1.0 之后）

- 在另一个私有仓库。SwiftUI 写界面。
- 引擎经 C 接口（UniFFI 或 cbindgen）打包成 XCFramework。iOS 仓库怎么引用本仓库的引擎，待定，最晚 iOS 版开工前定（D-09）。
- 预览不读回：通过 wgpu 的 Metal 互操作接口取出引擎输出的纹理，直接交给 MTKView。
- RAW 用系统的 Core Image 解码。
- 胶片数据是本项目自己数字化的（D-10），iOS 版的胶片包可以加密。商品名的用法写 iOS 版需求时另外考虑（D-11）。
- 1.0 之前，本仓库的 CI 只检查 `spektrum-core` 能编译到 iOS（见路线图 M1）。

## 6. 验证和 CI

- 验证闭环：规格 → f64 参考 → GPU 逐级对比（阈值写进测试）→ 金样图。金样图由 f64 参考生成，只在有意改变输出时用 `cargo update-golden` 重新生成。
- CI（`.github/workflows/ci.yml`）：
  - 格式检查；
  - 许可证和来源检查：整个工作区用 `deny.toml`，引擎单独用 `deny-core.toml`；
  - 三个平台各跑 clippy、测试和桌面构建：Linux 用 lavapipe，Windows 用 WARP，macOS 用 Metal。CI 里设了 `SPEKTRUM_REQUIRE_GPU=1`，找不到 GPU 时测试失败，而不是跳过。
- CI 的软件 GPU 只验证对错，不测性能。性能靠真机上的基准测试，记录放 `docs/measurements/`。

## 7. 依赖和版本

- 工具链锁定在 Rust 1.100.0（`rust-toolchain.toml`），`Cargo.lock` 提交进仓库。
- `gpui-kit` 用 `=0.10.0` 锁死，它再锁死 `gpui-pre` 0.3.12。GPUI 系的 28 个 crate 原样放在 `vendor/`，经 `[patch.crates-io]` 使用。
- wgpu 30.0.2，和 GPUI 在 Linux 上用的是同一个大版本。
- 升级规则见 AGENTS.md 的“依赖和工具链”。
