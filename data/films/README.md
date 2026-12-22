# 胶片包

胶片模型用的胶片、相纸数据，每款一个文件（`<编号>.toml`），格式见 [`docs/specs/film-data.md`](../../docs/specs/film-data.md)。

- D-53 片单含 21 款拍摄胶片和全部 8 款印放介质。原始手册继续用于校验和建模，手册数与在库包数分别统计。两档直扫由引擎内置。
- `stocks.toml` 是手写的清单；其余的 `.toml` 由开发工具生成，不要手改：
  ```sh
  cargo run -p komo-digitize -- pack data/datasheets data/films
  ```
  `cargo test` 会核对这里的胶片包是最新的。
- 数据来自 `data/datasheets/` 里数字化的厂商手册，每个胶片包都写着出处（`[[source]]`）和处理说明（`notes`）。
- 负片的片基光晕（`halation_radius_um`、`halation_weight`）和反转片的 DIR 层间项（`dir_interlayer`）是 `stocks.toml` 里手定的常数，不是手册的数；彩色负片只写层间强度（`interlayer`，按产品定位定的先验），由 `pack` 按依据厂商专利和 ACES 数据定的公共图样换算（D-54，胶片模型规格第 24.2 节）；DIR 的散射半径、扩散和对角项由 `pack` 按手册 MTF 拟合（胶片模型规格第 19.3 节，D-35 补充）。
- **许可：保留所有权利。** 这些数值由 Komo 的作者从厂商手册数字化、按胶片模型规格补齐和拆分，不授权他人使用，不随本仓库代码的 GPL 授权（决定记录 D-27）。手册本身的版权归各自的厂商；Kodak、Portra、VISION3、Endura 是各自所有者的商标。
