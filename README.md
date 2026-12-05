<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/logo/lockup-light.svg">
  <img alt="Spektrum" src="assets/logo/lockup-light.svg" width="260">
</picture>

<br />

<h3>开源物理光谱胶片模拟暗房</h3>

<p>
  基于官方数据手册的 81 波段真实光谱建模 · Rust + GPU 实时预览 · 100% 本地离线运算
</p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/许可证-GPL--3.0--or--later-2f2f2f?style=flat-square" alt="GPL-3.0-or-later" /></a>
  <img src="https://img.shields.io/badge/引擎-Rust%20%2B%20wgpu%20%2B%20WGSL-c83e2b?style=flat-square" alt="Rust + wgpu + WGSL" />
  <img src="https://img.shields.io/badge/胶片与相纸-34%20款手册实测-2f2f2f?style=flat-square" alt="34 款手册实测" />
  <img src="https://img.shields.io/badge/隐私-零云端上传%20·%20离线可用-2f2f2f?style=flat-square" alt="零云端上传 · 离线可用" />
</p>

<p>
  <a href="https://spektrum.cam"><strong>官方网站</strong></a>
  &nbsp;·&nbsp;
  <a href="https://app.spektrum.cam"><strong>Web 在线暗房</strong></a>
  &nbsp;·&nbsp;
  <a href="docs/README.md"><strong>技术文档</strong></a>
  &nbsp;·&nbsp;
  <a href="CONTRIBUTING.md"><strong>反馈与贡献</strong></a>
</p>

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/ui-titanium.webp">
  <source media="(prefers-color-scheme: light)" srcset="assets/readme/ui-silver.webp">
  <img alt="Spektrum 暗房界面" src="assets/readme/ui-titanium.webp" width="100%" />
</picture>

<p><sub>工业机械仪器风界面，支持暗钛（Titanium）与银白（Silver）双主题（上图随 GitHub 深浅模式自动切换）</sub></p>

</div>

---

## 效果示例

Spektrum 不使用套娃式 3D LUT 滤镜，而是沿着真实胶片的物理成像链路——**曝光 → 乳剂散射与光晕 → 冲洗与层间抑制 → 物理颗粒 → 暗房印放 / 扫描**——把数码照片还原为胶片冲印的质感。

### 数码直出 vs 胶片模拟

<table>
  <tr>
    <th width="50%">数码直出</th>
    <th width="50%">Kodak Portra 400 → Kodak Supra Endura</th>
  </tr>
  <tr>
    <td><img src="assets/readme/compare-portrait-before.webp" alt="树荫人像数码直出" /></td>
    <td><img src="assets/readme/compare-portrait-portra400.webp" alt="Kodak Portra 400 树荫人像" /></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><sub>人像肤色柔和过渡，高饱和数码绿叶经真实光谱感光度与 C-41 染料耦合后沉静自然，白花高光过渡丝滑</sub></td>
  </tr>
</table>

<table>
  <tr>
    <th width="50%">数码直出</th>
    <th width="50%">Kodak VISION3 500T → Kodak VISION 2383</th>
  </tr>
  <tr>
    <td><img src="assets/readme/compare-concert-before.webp" alt="夕照音乐厅数码直出" /></td>
    <td><img src="assets/readme/compare-concert-vision3.webp" alt="Kodak VISION3 500T 夕照音乐厅" /></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><sub>玻璃幕墙强反光处的片基红晕、电影正片高光滚降与 48 μm 定标物理颗粒，100% 放大同样经得起细看</sub></td>
  </tr>
</table>

### 四条完整成像路径

<table>
  <tr>
    <td width="50%" align="center">
      <img src="assets/readme/sample-portra400-dunes.webp" alt="Kodak Portra 400 海滨沙丘" />
      <br />
      <strong>彩色负片 × 光学反射相纸</strong><br />
      <sub>Kodak Portra 400 → Kodak Supra Endura</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/readme/sample-velvia50.webp" alt="Fujichrome Velvia 50 雪山公路" />
      <br />
      <strong>彩色正片（反转片直扫）</strong><br />
      <sub>Fujichrome Velvia 50（E-6）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/readme/sample-sunset-2383.webp" alt="Kodak VISION3 500T 日落湖面" />
      <br />
      <strong>电影负片 × 影院发行正片</strong><br />
      <sub>Kodak VISION3 500T → Kodak VISION 2383</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/readme/sample-trix400.webp" alt="Kodak Tri-X 400 运河建筑" />
      <br />
      <strong>黑白负片 × 可变反差相纸</strong><br />
      <sub>Kodak Tri-X 400（橙色 #21 滤镜）→ Ilford Multigrade V RC · 3 号</sub>
    </td>
  </tr>
</table>

---

## 核心特性

- **81 波段物理光谱引擎**：在 `380–780 nm`（每 `5 nm`）光谱网格上逐级模拟乳剂曝光、C-41 有色成色剂色罩、DIR 层间化学抑制、富士第 4 青感层、Frieser 光学散射、片基反射光晕与物理颗粒；所有着色器均经 CPU `f64` 参考实现与 32 份金样图逐级验证。
- **34 款胶片与相纸，独立手册数字化**：全部曲线均由自研工具 `spektrum-digitize` 从柯达、富士、伊尔福公开技术手册提取，通过 **141 项**手册自洽校验与 **363 项**整链色度验证，并内置 2 档确定性底片直扫与 4 片 Kodak WRATTEN 2 黑白光学滤镜。
- **实时跟手的暗房交互**：桌面端采用 Rust + GPUI + wgpu，Web 端采用双 WASM + WebGPU 零拷贝渲染。在 Apple M1 Pro 上，400 万像素（`2560×1600`）视口拖动印放与影调仅约 **2.2 ms**（可达 120 Hz），整条预览链路 **p95 ≤ 9.9 ms**；4500 万像素全分辨率分块导出约 **0.35 秒**。
- **完整本地摄影工作流**：支持 DNG 与 6 大品牌拜耳 RAW、16/8 位 TIFF、JPEG 与 PNG；内置首次入片自动测光、36 槽实时缩略图选片、66 px 极简直方图、按住 `\` 瞬时原图对照、100% 物理颗粒检视，以及可跨端互通的无损 `.spektrum` 附属配方文件。
- **100% 本地离线，隐私零妥协**：无账号、无云端上传、无统计埋点，Web 版亦零第三方 CDN 并支持离线使用；桌面端与 Web 端均内置 7 国语言界面（简体中文、英文、韩语、俄语、德语、西班牙语、日语）。

---

## 双主题界面一览

桌面端与 Web 在线暗房共用同一套工业机械仪器风设计语言与交互逻辑：严格中性不偏色的观片衬底、无彩色干扰的精密机械滑块，以及暗钛 / 银白双外观实时切换。

<table>
  <tr>
    <th width="50%">Titanium 暗钛（默认）</th>
    <th width="50%">Silver 银白</th>
  </tr>
  <tr>
    <td><img src="assets/readme/ui-titanium.webp" alt="Spektrum 暗钛主题界面" /></td>
    <td><img src="assets/readme/ui-silver.webp" alt="Spektrum 银白主题界面" /></td>
  </tr>
</table>

---

## 收录胶片与相纸

全库共收录 **34 款**由厂商公开数据手册数字化的胶片与印放介质，以及 **2 档**内置底片直扫模式（标准 / 柔和）；彩色负片支持按品类智能匹配默认相纸，也可自由跨厂混搭。

| 类别 | 数量 | 收录型号 |
|---|---:|---|
| **彩色负片（C-41 / ECN-2）** | 16 | Kodak Portra 160 / 400 / 800 · Ektar 100 · Gold 200 · UltraMax 400 · Pro Image 100 · VISION3 50D / 200T / 250D / 500T<br />Fujicolor Pro 160S / 160C / 400H · Superia X-TRA 400 · C200 |
| **彩色正片（E-6 / K-14）** | 7 | Fujichrome Velvia 50 / 100 · Provia 100F · Astia 100F<br />Kodak Ektachrome E100 / E100VS · Kodachrome 64 |
| **黑白负片** | 3 | Kodak Tri-X 400 · T-Max 100 · T-Max 400（均配黄 #8 / 橙 #21 / 红 #25 / 绿 #58 光学滤镜） |
| **彩色相纸与电影正片** | 6 | Kodak Supra Endura · Endura Premier · Portra Endura · Ultra Endura · VISION 2383（影院正片）<br />Fujicolor Ever-Beauty Paper Type II（另含 2 档内置底片直扫） |
| **黑白可变反差相纸** | 2 | Ilford Multigrade V RC Deluxe · Multigrade FB Warmtone（支持 00–5 号连续反差与 4 种纸面质感） |

<details>
<summary><strong>展开查看全部 34 款胶片/相纸与 4 片滤镜的官方数据手册出处</strong></summary>

<br />

| 型号 | 官方手册编号 | 版本日期 | 出版方 |
|---|---|---|---|
| **彩色负片** | | | |
| Kodak Portra 160 | `E-4051` | 2025-01 | Kodak Alaris Inc. |
| Kodak Portra 400 | `E-4050` | 2025-01 | Kodak Alaris Inc. |
| Kodak Portra 800 | `E-4040` | 2025-01 | Kodak Alaris Inc. |
| Kodak Ektar 100 | `E-4046` | 2025-01 | Kodak Alaris Inc. |
| Kodak Gold 200 | `E-7022` | 2016-02 | Kodak Alaris Inc. |
| Kodak UltraMax 400 | `E-7023` | 2016-02 | Kodak Alaris Inc. |
| Kodak Pro Image 100 | `E-4L` | 1997-07 | Eastman Kodak Company |
| Kodak VISION3 50D | `H-1-5203t` | 2015-07 | Eastman Kodak Company |
| Kodak VISION3 200T | `H-1-5213t` | 2015-07 | Eastman Kodak Company |
| Kodak VISION3 250D | `H-1-5207t` | 2015-07 | Eastman Kodak Company |
| Kodak VISION3 500T | `H-1-5219t` | 2015-07 | Eastman Kodak Company |
| Fujicolor Pro 160S | `AF3-174E` | 2005-01 | Fuji Photo Film Co., Ltd. |
| Fujicolor Pro 160C | `AF3-175E` | 2005-01 | Fuji Photo Film Co., Ltd. |
| Fujicolor Pro 400H | `AF3-207U` | 2005-07 | Fuji Photo Film Co., Ltd. |
| Fujicolor Superia X-TRA 400 | `AF3-207U` | 2005-07 | Fuji Photo Film Co., Ltd. |
| Fujicolor C200 | `AF3-0249E` | 2017-05 | FUJIFILM Corporation |
| **彩色正片（反转片）** | | | |
| Fujichrome Velvia 50 | `AF3-0221E2` | 2007-03 | FUJIFILM Corporation |
| Fujichrome Velvia 100 | `AF3-202E` | 2005-02 | Fuji Photo Film Co., Ltd. |
| Fujichrome Provia 100F | `AF3-036E` | 2000-10 | Fuji Photo Film Co., Ltd. |
| Fujichrome Astia 100F | `AF3-149E` | 2003-11 | Fuji Photo Film Co., Ltd. |
| Kodak Ektachrome E100 | `E-4000` | 2018-08 | Kodak Alaris Inc. |
| Kodak Ektachrome E100VS | `E-163` | 2005-09 | Eastman Kodak Company |
| Kodak Kodachrome 64 | `E-88` | 2009-06 | Eastman Kodak Company |
| **黑白负片** | | | |
| Kodak Tri-X 400 | `F-4017` | 2021-10 | Kodak Alaris Inc. |
| Kodak T-Max 100 | `F-4016` | 2018-06 | Kodak Alaris Inc. |
| Kodak T-Max 400 | `F-4043` | 2016-02 | Kodak Alaris Inc. |
| **彩色相纸与电影正片** | | | |
| Kodak Endura Premier | `E-4070` | 2017-12 | Kodak Alaris Inc. |
| Kodak Portra Endura | `E-4021` | 2008-09 | Eastman Kodak Company |
| Kodak Supra Endura | `E-4021` | 2008-09 | Eastman Kodak Company |
| Kodak Ultra Endura | `E-4020` | 2008-09 | Eastman Kodak Company |
| Fujicolor Ever-Beauty Paper Type II | `013AR294A` | 2004-06 | 富士写真フイルム株式会社 |
| Kodak VISION 2383 | `H-1-2383` | 2022-03 | Eastman Kodak Company |
| **黑白相纸** | | | |
| Ilford Multigrade V RC Deluxe | `MULTIGRADE RC PAPERS` | 2020-10 | HARMAN technology Limited |
| Ilford Multigrade FB Warmtone | `MULTIGRADE FB WARMTONE` | 2013-11 | HARMAN technology Limited |
| **黑白光学镜头滤镜** | | | |
| Kodak WRATTEN 2 No. 8 / 21 / 25 / 58 | `KODAK WRATTEN 2 Optical Filter` 光谱透过率曲线 | — | Eastman Kodak Company |

</details>

---

## 支持格式与运行环境

| 维度 | 说明 |
|---|---|
| **RAW 输入** | DNG（拜耳与线性，含手机 DNG），以及佳能 `CR2/CR3`、尼康 `NEF/NRW`、索尼 `ARW`、松下 `RW2`、奥林巴斯 / OM System `ORF/ORI`、宾得 `PEF`（自研方向 LMMSE + 残差插值去马赛克与物理高光恢复；富士 X-Trans 等非拜耳 RAW 可先经 Adobe DNG Converter 转为线性 DNG 打开） |
| **常规图片输入** | 16 位 / 8 位 TIFF、JPEG、PNG（保留嵌入 Matrix-TRC ICC 与 EXIF/GPS） |
| **成品导出** | 8 位 JPEG（质量 95，sRGB / Display P3）与 16 位无损 TIFF（Deflate + 水平预测，sRGB / Display P3 / Adobe RGB），嵌入程序自生成的 ICC.1:2022 色彩配置与完整 EXIF/GPS |
| **桌面端支持** | macOS 14+（Apple 芯片，Metal）、Windows 10 22H2 / 11（x64，DX12 / Vulkan）、Linux x86_64（Wayland / X11，Vulkan） |
| **Web 端支持** | 支持 WebGPU 的桌面浏览器（Chrome / Edge / Safari 26+ / Firefox），访问 [app.spektrum.cam](https://app.spektrum.cam) 即开即用 |

---

## 从源码构建

### 环境要求

- Rust 工具链由仓库内的 [`rust-toolchain.toml`](rust-toolchain.toml) 自动锁定（当前为 `1.100.0`，Edition 2024），安装 `rustup` 后会自动拉取对应版本。
- **Linux** 构建桌面端前需先安装基础系统开发库：
  ```sh
  sudo apt-get install -y pkg-config libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev
  ```

### 运行桌面端

```sh
cargo run --release -p spektrum-desktop
```

### 运行 Web 在线暗房

需要 Node.js、pnpm 以及 `wasm-pack`（含 `wasm32-unknown-unknown` 目标）：

```sh
cd web
pnpm install
pnpm run build:wasm
pnpm run dev
```

构建完整静态站点（含 266 个 7 语预渲染页面）：

```sh
cd web
pnpm run build
```

### 运行完整测试与验证

```sh
python3 scripts/gen-design-tokens.py --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

---

## 项目结构

本仓库包含开源核心引擎、开源桌面端与开源 Web 端（移动端 iOS / 鸿蒙 / 安卓复用同一 `spektrum-core` 引擎，位于独立私有仓库）：

| 目录 | 说明 |
|---|---|
| [`crates/spektrum-core`](crates/spektrum-core) | 跨端共享物理光谱胶片引擎（输入转换、L1–L5 胶片四路径、显示/导出编码、GPU 直方图与渲染调度） |
| [`crates/spektrum-desktop`](crates/spektrum-desktop) | 桌面端应用 `Spektrum`（GPUI + gpui-kit 工业机械仪器风界面、照片条、预设与 `.spektrum` 附属文件） |
| [`crates/spektrum-raw`](crates/spektrum-raw) | 桌面与 Web 共用的 RAW 解码层（封装 `rawler` + 自研无损 JPEG、DNG OpcodeList 与拜耳去马赛克、支持多 Worker 分带并行） |
| [`crates/spektrum-photo`](crates/spektrum-photo) | 常规位图编解码、EXIF/GPS/ICC 元数据与 RAW 内嵌预览秒提 |
| [`crates/spektrum-web-render`](crates/spektrum-web-render) · [`spektrum-web-raw`](crates/spektrum-web-raw) | Web 端常驻 WebGPU 渲染 WASM 与按需懒加载 RAW 解码 WASM |
| [`crates/spektrum-digitize`](crates/spektrum-digitize) | 厂商手册 PDF 数字化提取、二/三层自动校验与胶片包打包工具 |
| [`web/`](web) | React 19 + TypeScript + Tailwind 在线暗房与多语种静态站点 |
| [`data/`](data) | 38 册数字化手册数据、34 款第 4 版胶片包与二/三层自动校验记录 |
| [`docs/`](docs/README.md) | 产品需求、技术架构、7 份引擎书面规格、设计宪法与实测性能基线 |

---

## 参与贡献

欢迎通过 GitHub Issue 提交缺陷报告（请附操作系统、显卡型号与复现步骤）、功能建议以及胶片模拟观感反馈。

**1.0 版本发布前暂不接受外部代码 Pull Request**，详细说明与原因请阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。

---

## 开源许可、数据权属与声明

- **程序代码**：本仓库程序代码依据 [GNU General Public License v3.0 or later](LICENSE)（`GPL-3.0-or-later`）开源。开源桌面端与 Web 端的 RAW 解码模块 `spektrum-raw` 使用了基于 `LGPL-2.1` 的 `rawler`（该依赖严格隔离于开源外壳，不进入核心引擎 `spektrum-core`）。
- **胶片数据**：[`data/datasheets/`](data/datasheets) 与 [`data/films/`](data/films) 中由作者从厂商手册独立数字化与拆分的曲线及胶片包数据**保留所有权利**，不随程序代码按 GPL 授权；原始技术手册本身的版权归各厂商所有。
- **公开标准引用**：引擎色彩与密度计换算引用国际公开标准数据——CIE 1931 2° 标准观察者与标准照明体数表、ANSI IT2.18-1996（ISO 5-3:1995）Status A / Status M 密度计响应。
- **商标声明**：Kodak、Portra、Ektar、Gold、UltraMax、Pro Image、Ektachrome、Kodachrome、Endura、Supra、VISION3、VISION、Tri-X、T-Max、WRATTEN、Fujicolor、Fujichrome、Superia、Velvia、Provia、Astia、Ever-Beauty、Ilford、Multigrade 等胶片、相纸与滤镜商品名均为各自所有者的注册商标或商标。Spektrum 使用这些名称仅用于标明所模拟的胶片或印放介质型号；本项目与上述公司无任何关联，亦未获得其认可或赞助。
