# Spektrum

光谱胶片模拟软件。桌面版（macOS、Windows、Linux）用 Rust 写，按 GPL-3.0-or-later 开源。

Spectral film simulation. The desktop app (macOS, Windows, Linux) is written in Rust and licensed under GPL-3.0-or-later.

> 开发中：桌面版能打开 DNG 和 16 位 TIFF，按第一对胶片和相纸（Kodak Portra 400 印到 Kodak Endura Premier）实时预览，调负片曝光、印放曝光和印放滤色；还不能导出。进度见 [docs/roadmap.md](docs/roadmap.md)。
>
> Work in progress: the desktop app opens DNG and 16-bit TIFF files and previews them in real time through the first film and paper pair (Kodak Portra 400 printed on Kodak Endura Premier), with negative exposure, print exposure and print filtration controls. Export is not available yet. See [docs/roadmap.md](docs/roadmap.md) for progress.

## 构建 / Build

```sh
cargo run --release
```

工具链版本由 `rust-toolchain.toml` 锁定，rustup 会自动安装。

Linux（Ubuntu / Debian）要先装这些系统库 / On Linux, install these system libraries first:

```sh
sudo apt-get install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev
```

## 测试 / Tests

```sh
cargo test --workspace --all-features
```

引擎的 GPU 测试把 WGSL 实现和 f64 参考实现逐级对比，并和 `crates/spektrum-core/testdata/golden/` 里的金样图比对；没有 GPU 时自动跳过。Linux 上可以用 Mesa 的 lavapipe（`mesa-vulkan-drivers`）软件渲染跑：`WGPU_BACKEND=vulkan`。

The engine's GPU tests compare the WGSL implementation stage by stage against an f64 reference and against golden images; they are skipped when no GPU is available. On Linux, Mesa's lavapipe (`mesa-vulkan-drivers`) works as a software renderer: `WGPU_BACKEND=vulkan`.

预览链路基准测试 / preview pipeline benchmark:

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench
```

## 参与 / Contributing

1.0 之前只收 issue，不收代码 PR，见 [CONTRIBUTING.md](CONTRIBUTING.md)。

Until 1.0, issues are welcome but code pull requests are not accepted; see [CONTRIBUTING.md](CONTRIBUTING.md).

## 许可 / License

GPL-3.0-or-later，见 [LICENSE](LICENSE)。

胶片数据（`data/datasheets/`、`data/films/`）由本项目从厂商公开的数据手册数字化，保留所有权利，不随代码的 GPL 授权，见 [data/films/README.md](data/films/README.md)。

The film data (`data/datasheets/`, `data/films/`) was digitized by this project from manufacturers' published datasheets. All rights are reserved; it is not covered by the GPL that applies to the code. See [data/films/README.md](data/films/README.md).

## 商标 / Trademarks

Kodak、Portra、Endura、VISION3 等胶片和相纸的商品名是各自所有者的商标。Spektrum 用这些名字只是为了说明模拟的是哪一款胶片或相纸；本软件和这些公司没有关联，也没有得到它们的认可。

Kodak, Portra, Endura, VISION3 and other film and paper product names are trademarks of their respective owners. Spektrum uses these names only to identify the film or paper being simulated. Spektrum is not affiliated with, endorsed by, or sponsored by these companies.
