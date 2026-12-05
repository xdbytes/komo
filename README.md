# Spektrum

光谱胶片模拟软件。开源桌面版（macOS、Windows、Linux，Rust + GPUI）与开源 Web 端（React + TypeScript + WebGPU 双 WASM）共用同一个 Rust + WGSL 光谱引擎 `spektrum-core`，按 GPL-3.0-or-later 开源。

Spectral film simulation. The open-source desktop app (macOS, Windows, Linux; Rust + GPUI) and open-source web darkroom (React + TypeScript + WebGPU dual-WASM) share the same Rust + WGSL spectral engine (`spektrum-core`), licensed under GPL-3.0-or-later.

> **当前进展 / Status**：引擎主体、桌面暗房与 Web 在线暗房（W0–W4）已基本开发完毕，当前正向 Web W5 兼容矩阵与桌面 1.0 发版（M6）推进。支持 DNG、6 品牌主流拜耳 RAW（Canon/Nikon/Sony/Panasonic/Olympus-OM/Pentax）、8/16 位 TIFF、JPEG 与 PNG；内置 34 款从厂商公开手册数字化的胶片/相纸（彩负、反转片、黑白负片、彩色相纸、电影正片 VISION 2383、黑白可变反差相纸）+ 2 档底片直扫；支持按手册 48 μm RMS 颗粒度定标的物理颗粒、新光晕、完整基础调参（`EditState format = 9`）、工业机械仪器风银白/暗钛双主题与全分辨率 JPEG 95 / 16 位无损 TIFF 分块导出（嵌入自生成 ICC.1:2022 与 EXIF）。详情见 [文档总索引](docs/README.md) 与 [路线图](docs/roadmap.md)。
>
> **Status**: Core engine, desktop darkroom, and web darkroom (W0–W4) are feature-complete and moving toward Web W5 verification and desktop 1.0 release (M6). Supports DNG, 6 mainstream Bayer RAW brands, 8/16-bit TIFF, JPEG, and PNG; 34 film/paper stocks digitized from manufacturer datasheets (color negative, reversal/slide, B&W negative, color/B&W papers, VISION 2383 print film) plus 2 direct negative scan profiles; physical grain calibrated to datasheet 48 μm RMS granularity, highlight-spill halation, full basic adjustments (`EditState format = 9`), Silver/Titanium industrial instrument UI, and tiled JPEG 95 / 16-bit lossless TIFF export with embedded ICC.1:2022 and EXIF. See [docs/README.md](docs/README.md) and [docs/roadmap.md](docs/roadmap.md).

## 构建与运行 / Build & Run

桌面版 / Desktop app：

```sh
cargo run --release -p spektrum-desktop
```

工具链版本由 `rust-toolchain.toml` 锁定，rustup 会自动安装。

Linux（Ubuntu / Debian）要先装这些系统库 / On Linux, install these system libraries first:

```sh
sudo apt-get install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev
```

Web 端 / Web darkroom（需要 `pnpm`、`wasm-bindgen-cli` 与 `wasm-opt`）：

```sh
pnpm --dir web install
pnpm --dir web build:wasm
pnpm --dir web dev
```

`pnpm --dir web build` 会先重建两个 WASM 和胶片包资源；`dev` 不会，改了引擎或胶片包后要先跑一次 `build:wasm`。 / `build` rebuilds both WASM modules and film packs first; `dev` does not, so rerun `build:wasm` after engine or film-pack changes.

## 测试 / Tests

```sh
cargo test --workspace --all-features
```

引擎的 GPU 测试把 WGSL 实现和 f64 参考实现逐级对比，并和 `crates/spektrum-core/testdata/golden/` 里的 32 个金样图比对；没有 GPU 时自动跳过。Linux 上可以用 Mesa 的 lavapipe（`mesa-vulkan-drivers`）软件渲染跑：`WGPU_BACKEND=vulkan`。

The engine's GPU tests compare the WGSL implementation stage by stage against an f64 reference and against 32 golden images; they are skipped when no GPU is available. On Linux, Mesa's lavapipe (`mesa-vulkan-drivers`) works as a software renderer: `WGPU_BACKEND=vulkan`.

预览链路基准测试 / preview pipeline benchmark:

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench
```

## 文档 / Documentation

完整文档索引见 [docs/README.md](docs/README.md)，包含[开发历程](docs/development-history.md)、[产品需求](docs/product/requirements.md)、[路线图](docs/roadmap.md)、[技术架构](docs/architecture.md)、[决定记录](docs/decisions.md)、[UI 设计规范](docs/design/desktop-ui.md)、[引擎规格](docs/specs/)与[性能基线](docs/measurements/README.md)。

## 参与 / Contributing

1.0 之前只收 issue，不收代码 PR，见 [CONTRIBUTING.md](CONTRIBUTING.md)。

Until 1.0, issues are welcome but code pull requests are not accepted; see [CONTRIBUTING.md](CONTRIBUTING.md).

## 许可 / License

GPL-3.0-or-later，见 [LICENSE](LICENSE)。RAW 解码组件 `spektrum-raw` 使用 LGPL-2.1 的 `rawler`（按 LGPL-2.1 第 3 条在本开源仓库下以 GPL-3.0-or-later 使用）。

胶片数据（`data/datasheets/`、`data/films/`）由本项目从厂商公开的数据手册数字化，保留所有权利，不随代码的 GPL 授权，见 [data/films/README.md](data/films/README.md)。

The film data (`data/datasheets/`, `data/films/`) was digitized by this project from manufacturers' published datasheets. All rights are reserved; it is not covered by the GPL that applies to the code. See [data/films/README.md](data/films/README.md).

## 商标 / Trademarks

Kodak、Portra、Endura、Ektar、Ektachrome、Kodachrome、Tri-X、T-Max、VISION3、Fujifilm、Fujicolor、Fujichrome、Velvia、Provia、Astia、Ilford、Multigrade 等胶片和相纸的商品名是各自所有者的商标。Spektrum 用这些名字只是为了说明模拟的是哪一款胶片或相纸；本软件和这些公司没有关联，也没有得到它们的认可。

Kodak, Portra, Endura, Ektar, Ektachrome, Kodachrome, Tri-X, T-Max, VISION3, Fujifilm, Fujicolor, Fujichrome, Velvia, Provia, Astia, Ilford, Multigrade and other film and paper product names are trademarks of their respective owners. Spektrum uses these names only to identify the film or paper being simulated. Spektrum is not affiliated with, endorsed by, or sponsored by these companies.
