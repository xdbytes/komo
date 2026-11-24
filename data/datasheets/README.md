# 数字化的胶片数据

从厂商公开的数据手册里读出的曲线（D-10、SIM-05）。每份手册一个目录：

| 文件 | 内容 |
|---|---|
| `recipe.toml` | 手写的配方：手册的出处（名称、编号、版本日期、下载地址、SHA-256、版权）、读哪几张图（页号、区域）、坐标轴是什么量、手册印错或画偏的刻度怎么更正、曲线叫什么、怎么认；`[check]` 是第二层校验要用的手册事实（同系列、标称感光度、测定光源），每条附原文出处 |
| `digitized.toml` | 工具生成，不要手改：出处、每张图的坐标框、定标用的刻度和残差、图里的文字、每条曲线的概况，和别的手册位图的对照结果 |
| `<图>.csv` | 工具生成，不要手改：一张图一个文件，列是 `curve,x,y`，单位见 `digitized.toml` 里各轴的 `quantity`、`unit`、`scale` |

本目录下的 `checks.toml` 是第二层校验的结果（工具生成，不要手改），见下面“校验”。

现有十五份：

| 目录 | 手册 | 读了什么 |
|---|---|---|
| `kodak-portra-400-e4050` | Kodak Professional Portra 400，E-4050，2025 年 1 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `kodak-endura-premier-e4070` | Kodak Professional Endura Premier 相纸，E-4070，2017 年 12 月 | 特性曲线、光谱感光度、染料光谱密度 |
| `kodak-portra-endura-e4021` | Kodak Professional Portra Endura 相纸，E-4021，2008 年 9 月 | 特性曲线、光谱感光度、染料光谱密度 |
| `kodak-vision3-250d-5207` | Kodak VISION3 250D 5207/7207，H-1-5207t，2015 年 7 月（和 2022 年 3 月版的位图对照过，见配方的说明） | 特性曲线、颗粒度、光谱感光度、染料光谱密度、MTF |
| `kodak-portra-160-e4051` | Kodak Professional Portra 160，E-4051，2025 年 1 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `kodak-portra-800-e4040` | Kodak Professional Portra 800，E-4040，2025 年 1 月 | 特性曲线（EI 800）、光谱感光度、染料光谱密度、MTF |
| `kodak-ektar-100-e4046` | Kodak Professional Ektar 100，E-4046，2025 年 1 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `kodak-vision3-500t-5219` | Kodak VISION3 500T 5219/7219，H-1-5219t，2015 年 7 月 | 特性曲线（相机挡数）、颗粒度、光谱感光度、染料光谱密度、MTF |
| `kodak-vision3-200t-5213` | Kodak VISION3 200T 5213/7213，H-1-5213t，2015 年 7 月 | 特性曲线、颗粒度、光谱感光度、染料光谱密度、MTF |
| `kodak-gold-200-e7022` | Kodak Gold 200，E-7022，2016 年 2 月 | 特性曲线、光谱感光度、染料光谱密度 |
| `kodak-ultramax-400-e7023` | Kodak UltraMax 400，E-7023，2016 年 2 月 | 特性曲线、光谱感光度、染料光谱密度 |
| `fujicolor-pro-160s-af3174e` | Fujicolor Pro 160S Professional，AF3-174E，2005 年 1 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `fujicolor-pro-400h-af3207u` | Fujicolor Pro 400H Professional，AF3-207U，2005 年 7 月 | 特性曲线（相对曝光）、光谱感光度、染料光谱密度、MTF |
| `fujicolor-superia-xtra-400-af3207u` | Fujicolor Superia X-TRA 400，AF3-207U，2005 年 7 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `kodak-vision-2383-h12383` | Kodak VISION Color Print Film 2383 / 3383，H-1-2383，2022 年 3 月（嵌入位图追踪并叠图目检，D-36 A2） | 特性曲线（Status A）、光谱感光度、染料光谱密度 |

VISION3 50D（H-1-5203，2022 年 3 月）只有位图，没有另读，把 250D 的染料光谱密度叠到它的位图上对照
（250D 配方里的 `[[compare]]`）。

## 重新生成

手册的 PDF 不进仓库，按 `recipe.toml` 里的地址下载，工具会核对 SHA-256：

```sh
cargo run --release -p spektrum-digitize -- extract data/datasheets/<目录>/recipe.toml <手册.pdf> --check <核对目录>
```

VISION3 250D 还要给对照的两份手册：`--compare <250D 2022 年版.pdf> --compare <50D 2022 年版.pdf>`。
叠图核对用的 SVG 写到 `--check` 指定的目录，不进仓库（里面有手册原图的线条）：原图画灰色，读出的
数据换回页面坐标画彩色，刻度标红圈。写配方时用 `spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]`
查坐标。做法见架构文档第 2 节“胶片数据的数字化工具”。

## 校验

需求第 8 节的三层校验，前两层在这里做：

1. 叠图比对：`extract` 出的 SVG 叠图，逐张看；定标时刻度数字和刻度线对不上（手册印错了数字、画偏了
   刻度）会报错并指出是哪个，核对原图后在配方里用 `misprints` 更正或用 `exclude` 去掉，配方里写明。
2. 手册自身的一致性和同系列互相核对：

   ```sh
   cargo run --release -p spektrum-digitize -- check data/datasheets
   ```

   读每份手册的配方、清单和 CSV，结果写进 `checks.toml`，有不通过的就报错退出。`cargo test` 也会
   跑一遍，并核对 `checks.toml` 是最新的。查什么、阈值的依据见 `crates/spektrum-digitize/src/check/mod.rs`。

第三层（整条链路的灰阶和色卡）在第一对胶片和相纸跑通时做。

## 许可

手册的版权归各自的厂商。这里的曲线数值由 Spektrum 的作者从手册数字化，保留所有权利，不授权他人使用，
也不随代码的 GPL 授权（2026-11-23 定，决定记录 D-27）；每份的 `data_license` 照写。第二层校验用的 CIE D55
数表照 D-25 署名使用，出处写在 `crates/spektrum-digitize/src/check/d55.rs`。
