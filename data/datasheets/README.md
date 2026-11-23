# 数字化的胶片数据

从厂商公开的数据手册里读出的曲线（D-10、SIM-05）。每份手册一个目录：

| 文件 | 内容 |
|---|---|
| `recipe.toml` | 手写的配方：手册的出处（名称、编号、版本日期、下载地址、SHA-256、版权）、读哪几张图（页号、区域）、坐标轴是什么量、曲线叫什么、怎么认 |
| `digitized.toml` | 工具生成，不要手改：出处、每张图的坐标框、定标用的刻度和残差、图里的文字、每条曲线的概况，和别版手册位图的对照结果 |
| `<图>.csv` | 工具生成，不要手改：一张图一个文件，列是 `curve,x,y`，单位见 `digitized.toml` 里各轴的 `quantity`、`unit`、`scale` |

现有三份：

| 目录 | 手册 |
|---|---|
| `kodak-portra-400-e4050` | Kodak Professional Portra 400，E-4050，2025 年 1 月 |
| `kodak-endura-premier-e4070` | Kodak Professional Endura Premier 相纸，E-4070，2017 年 12 月 |
| `kodak-vision3-250d-5207` | Kodak VISION3 250D 5207/7207，H-1-5207t，2015 年 7 月（和 2022 年 3 月版的位图对照过，见配方的说明） |

## 重新生成

手册的 PDF 不进仓库，按 `recipe.toml` 里的地址下载，工具会核对 SHA-256：

```sh
cargo run --release -p spektrum-digitize -- extract data/datasheets/<目录>/recipe.toml <手册.pdf> --check <核对目录>
```

VISION3 250D 还要 `--compare <2022 年版.pdf>`。叠图核对用的 SVG 写到 `--check` 指定的目录，不进仓库
（里面有手册原图的线条）：原图画灰色，读出的数据换回页面坐标画彩色，刻度标红圈。写配方时用
`spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]` 查坐标。做法见架构文档第 2 节“胶片数据的数字化工具”。

## 许可

手册的版权归各自的厂商。这里的曲线数值由本项目从手册数字化；放进公开仓库时用什么许可，在胶片数据
格式定稿时定（需求第 11 节），在那之前每份的 `data_license` 写的是“待定”。
