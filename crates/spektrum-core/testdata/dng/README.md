# DNG 测试数据

引擎金样图用的真相机数据（路线图 M3 验收；项目所有者 2026-11-23 定：用这三张，放缩小的解码结果，按 CC0）。

| 名字 | 相机 | 原文件 | raw.pixls.us |
|---|---|---|---|
| `canon-5d3` | Canon EOS 5D Mark III，经 Adobe DNG Converter 9.8 的无损 DNG | `5G4A9394-compressed-lossless.DNG` | 编号 1024 |
| `galaxy-s23` | Samsung Galaxy S23 | `20230715_154550.dng` | 编号 6734 |
| `iphone-12-pro` | Apple iPhone 12 Pro（ProRAW，线性 DNG） | `IMG_1361.DNG` | 编号 4264 |

- **出处和许可**：都来自 [raw.pixls.us](https://raw.pixls.us/)，许可是 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)（公有领域贡献）。每个 `.toml` 的 `[source]` 记着原文件的地址、SHA-256 和许可，2026-11-23 在 raw.pixls.us 的仓库列表里核对过。
- **是什么**：同名的 `.png` 是用 `spektrum-raw` 解码出的相机原生线性 RGB（16 位，未白平衡，0 是黑电平、65535 是白电平），每 f × f 个像素平均成一个（f 见 `[source] factor`），长边不超过 512；`.toml` 的 `[color]` 是 DNG 的相机色彩标签原样。PNG 里没有任何元数据，原图里的 GPS 不在这里；原 DNG 不进仓库。
- **怎么生成**：`spektrum-raw` 的 `update_core_dng_fixtures`（`crates/spektrum-raw/src/fixtures.rs`），要原 DNG。改了这里，DNG 金样图（`testdata/golden/film_dng_*.png`）跟着重新生成，提交说明写明原因（QA-04）。
- **怎么用**：`crates/spektrum-core/src/chain/dng.rs`：按 DNG 第 6 章构造色彩说明，走输入转换 → 胶片 → 显示编码，和 f64 参考比（QA-02），再和金样图比。
