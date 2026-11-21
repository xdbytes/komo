# Spektrum

光谱胶片模拟软件。桌面版（macOS、Windows、Linux）用 Rust 写，按 GPL-3.0-or-later 开源。

Spectral film simulation. The desktop app (macOS, Windows, Linux) is written in Rust and licensed under GPL-3.0-or-later.

> 开发中：目前只有仓库骨架和桌面预览通道的原型（M1），还没有胶片引擎。
>
> Work in progress: only the repository skeleton and the desktop preview prototype (M1) exist so far.

## 构建 / Build

```sh
cargo run --release
```

工具链版本由 `rust-toolchain.toml` 锁定，rustup 会自动安装。

预览链路基准测试 / preview pipeline benchmark:

```sh
cargo run --release -p spektrum-desktop --features bench -- --bench
```

## 参与 / Contributing

1.0 之前只收 issue，不收代码 PR，见 [CONTRIBUTING.md](CONTRIBUTING.md)。

Until 1.0, issues are welcome but code pull requests are not accepted; see [CONTRIBUTING.md](CONTRIBUTING.md).

## 许可 / License

GPL-3.0-or-later，见 [LICENSE](LICENSE)。
