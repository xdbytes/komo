# 胶片包

胶片模型用的胶片、相纸数据，每款一个文件（`<编号>.toml`），格式见 [`docs/specs/film-data.md`](../../docs/specs/film-data.md)。

- `stocks.toml` 是手写的清单；其余的 `.toml` 由开发工具生成，不要手改：
  ```sh
  cargo run -p spektrum-digitize -- pack data/datasheets data/films
  ```
  `cargo test` 会核对这里的胶片包是最新的。
- 数据来自 `data/datasheets/` 里数字化的厂商手册，每个胶片包都写着出处（`[[source]]`）和处理说明（`notes`）。
- 特性曲线按读出的折线原样放。唯一的例外是 `stocks.toml` 用 `characteristic_smoothing` 指定的、判为手册画图痕迹的局部一段：`pack` 把它修平，读数本身不动，修平的范围和改动量写在胶片包的 `notes` 里（胶片数据规格第 2 节，D-10 补充）。现在只有 Gold 200 的蓝层用到。
- 负片的片基光晕（`halation_radius_um`、`halation_weight`）和 DIR 层间项（`dir_interlayer`）是 `stocks.toml` 里手定的常数，不是手册的数；DIR 的散射半径、扩散和对角项由 `pack` 按手册 MTF 拟合（胶片模型规格第 19.3 节，D-35 补充）。
- **许可：保留所有权利。** 这些数值由 Spektrum 的作者从厂商手册数字化、按胶片模型规格补齐和拆分，不授权他人使用，不随本仓库代码的 GPL 授权（决定记录 D-27）。手册本身的版权归各自的厂商；Kodak、Portra、VISION3、Endura 是各自所有者的商标。
