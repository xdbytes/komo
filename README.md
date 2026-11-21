# Spektrum

光谱胶片模拟软件。桌面版（macOS、Windows、Linux）用 Rust 写，按 GPL-3.0-or-later 开源。

Spectral film simulation. The desktop app (macOS, Windows, Linux) is written in Rust and licensed under GPL-3.0-or-later.

> 开发中：目前只有仓库骨架、桌面预览通道的原型和验证流程（M1），还没有胶片引擎。
>
> Work in progress: only the repository skeleton, the desktop preview prototype and the verification setup (M1) exist so far.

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
