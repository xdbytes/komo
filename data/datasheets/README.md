# 数字化的胶片数据

从厂商公开的数据手册里读出的曲线（D-10、SIM-05）。每份手册一个目录：

| 文件 | 内容 |
|---|---|
| `recipe.toml` | 手写的配方：手册的出处（名称、编号、版本日期、下载地址、SHA-256、版权）、读哪几张图（页号、区域）、坐标轴是什么量、手册印错或画偏的刻度怎么更正、曲线叫什么、怎么认；`[check]` 是第二层校验要用的手册事实（同系列、标称感光度、测定光源），每条附原文出处 |
| `digitized.toml` | 工具生成，不要手改：出处、每张图的坐标框、定标用的刻度和残差、图里的文字、每条曲线的概况，和别的手册位图的对照结果 |
| `<图>.csv` | 工具生成，不要手改：一张图一个文件，列是 `curve,x,y`，单位见 `digitized.toml` 里各轴的 `quantity`、`unit`、`scale` |

本目录下的 `checks.toml` 是第二层校验的结果（工具生成，不要手改），见下面“校验”。

现有四十二份目录（38 份胶片/相纸数据手册 + 4 份 Kodak WRATTEN 2 光学滤镜曲线；2026-11-26 胶片扩容阶段 1–3 完成，D-39；2026-12-21 新增 4 款经典电影胶片，D-52；Pro 800Z（AF3-177E）读过、校验不过，暂不收）：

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
| `kodak-vision3-50d-5203` | Kodak VISION3 50D 5203/7203，H-1-5203t，2015 年 7 月（和 2022 年 3 月版的位图对照过，见配方的说明） | 特性曲线（相机挡数）、颗粒度、光谱感光度、染料光谱密度（MTF 拟合不了、不用，胶片包借 250D 的，见配方的说明） |
| `fujicolor-pro-160c-af3175e` | Fujicolor Pro 160C Professional，AF3-175E，2005 年 1 月 | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `fujicolor-c200-af30249e` | Fujicolor C200，AF3-0249E，2017 年 5 月（加密 PDF，嵌入位图半手工描线并叠图目检，D-36 A2） | 特性曲线、光谱感光度、染料光谱密度、MTF |
| `kodak-pro-image-100-e4l` | Kodak Professional Pro Image 100，E-4L，1997 年 7 月 | 特性曲线、光谱感光度、染料光谱密度 |
| `kodak-supra-endura-e4021` | Kodak Professional Supra Endura 相纸，E-4021，2008 年 9 月（和 Portra Endura 同册） | 特性曲线、光谱感光度、染料光谱密度 |
| `kodak-ultra-endura-e4020` | Kodak Professional Ultra Endura 相纸，E-4020，2008 年 9 月 | 特性曲线、光谱感光度、染料光谱密度（横轴按框是 350–700 nm 读，见配方的说明） |
| `fujicolor-ever-beauty-paper-type-ii-013ar294a` | Fujicolor Ever-Beauty Paper Type II（日本国内型号），富士 PIB 013AR294A，2004 年 6 月 | 特性曲线（相对曝光）、光谱感光度（相对）、染料光谱密度 |
| `fujichrome-velvia-50-af30221e2` | Fujichrome Velvia 50 Professional [RVP50] 彩色正片，AF3-0221E2，2007 年 3 月（600 dpi 1 位位图追踪、特性曲线局部二次平滑并叠图目检，D-36 A2） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `fujichrome-provia-100f-af3036e` | Fujichrome Provia 100F Professional [RDP III] 彩色正片，AF3-036E，2000 年 10 月（RC4-40 加密；光谱感光度矢量提取，其余三图为 600 dpi 分色位图追踪、特性曲线局部二次平滑并叠图目检） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `fujichrome-astia-100f-af3149e` | Fujichrome Astia 100F Professional [RAP100F] 彩色正片，AF3-149E，2003 年 11 月（RC4-40 + LZW 加密，纯矢量，网格线定标） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `fujichrome-velvia-100-af3202e` | Fujichrome Velvia 100 Professional [RVP100] 彩色正片，AF3-202E，2005 年 2 月（纯矢量，网格线定标） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `kodak-ektachrome-e100-e4000` | Kodak Professional Ektachrome E100 彩色正片，E-4000，2018 年 8 月（纯矢量） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `kodak-ektachrome-e100vs-e163` | Kodak Professional Ektachrome E100VS 彩色正片，E-163，2005 年 9 月（纯矢量，上划线负号刻度） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `kodak-kodachrome-64-e88` | Kodak Professional Kodachrome 64 (PKR) 彩色正片，E-88，2009 年 6 月（纯矢量；MTF 纵轴顶部 150 印错按 1–100 网格定标，见配方说明） | 特性曲线（递减 Status A）、光谱感光度、染料光谱密度、MTF |
| `kodak-tri-x-400-f4017` | Kodak Professional Tri-X 320 and 400 黑白负片，F-4017，2021 年 10 月（纯矢量；光谱感光度两条判据的图例和画法对调，按画法认，见配方说明） | 特性曲线（D-76 一族，漫射视觉密度）、光谱感光度、MTF；颗粒度 RMS 和滤镜因数在第二层的事实里 |
| `kodak-t-max-100-f4016` | Kodak Professional T-Max 100 黑白负片，F-4016，2018 年 6 月（纯矢量） | 同上 |
| `kodak-t-max-400-f4043` | Kodak Professional T-Max 400 黑白负片，F-4043，2016 年 2 月（纯矢量） | 同上 |
| `ilford-multigrade-v-rc-2020` | HARMAN Multigrade RC Papers（Multigrade V RC Deluxe），2020 年 10 月（特性曲线是位图，按网格线定标、半手工描线并叠图目检，D-36 A2） | 00–3、4–5 两张号数特性曲线（相对 lg 曝光，反射视觉密度）；ISO 范围 R 在第二层的事实里 |
| `ilford-multigrade-fb-warmtone-2013` | HARMAN Multigrade FB Warmtone，2013 年 11 月（经销商转载的手册；纯矢量） | 同上 |
| `fujifilm-reala-500d-kb111e` | Fujifilm REALA 500D（35mm 8592 / 16mm 8692）电影负片，KB-111E，2001 年 12 月（纯矢量，轮廓字，网格线定标） | 特性曲线（Status M，4̄.5–1.0 即 −3.5–1.0）、光谱感光度（含第 4 青感层虚线）、染料光谱密度、CTF/MTF |
| `fujifilm-eterna-vivid-160-kb0701e` | Fujifilm ETERNA Vivid 160（35mm 8543 / 16mm 8643）电影负片，KB-0701E，2007 年 3 月（纯矢量） | 特性曲线（Status M，相机挡数 −7–+7）、光谱感光度（三层）、染料光谱密度、CTF/MTF |
| `kodak-double-x-5222-h15222` | Kodak EASTMAN DOUBLE-X 5222 / 7222 黑白电影负片，H-1-5222，2015 年 7 月（纯矢量） | 特性曲线（D-96 一族，Status M Blue）、光谱感光度（D=0.3/1.0）、MTF；RMS 颗粒度与滤镜因数在第二层的事实里 |
| `kodak-vision-premier-2393-h12393t` | Kodak VISION Premier 2393 电影正片，H-1-2393t，1998 年 9 月（纯矢量） | 特性曲线（Status A，ECP-2B）、光谱感光度、染料光谱密度 |
| `kodak-wratten-2-no-8`、`-21`、`-25`、`-58` | Kodak WRATTEN 2 Optical Filter No. 8（黄）、21（橙）、25（红）、58（绿）的光谱曲线页（文件上没印日期；整页转了 90°，配方写 `rotate = 90`） | 光谱漫射密度（0–3.0，出了图顶的按 3.0） |

VISION3 50D 在 kodak.com 上有两版：2022 年 3 月版（H-1-5203）的图是位图，2015 年 7 月版（H-1-5203t）
是矢量图。从 2015 年版读数，再叠到 2022 年版的位图上逐点对照（50D 配方里的 `[[compare]]`）；250D 配方里
把 250D 的染料叠到 50D 2022 年版位图上的那一组对照照旧保留（同系列互相核对）。

## 重新生成

手册的 PDF 不进仓库，按 `recipe.toml` 里的地址下载，工具会核对 SHA-256：

```sh
cargo run --release -p komo-digitize -- extract data/datasheets/<目录>/recipe.toml <手册.pdf> --check <核对目录>
```

VISION3 250D 还要给对照的两份手册：`--compare <250D 2022 年版.pdf> --compare <50D 2022 年版.pdf>`；VISION3 50D
要给 `--compare <50D 2022 年版.pdf>`。

Kodak WRATTEN 2 的滤镜曲线页整页转了 90°（横轴沿页面向上），配方里写 `rotate = 90`，工具读的时候先转回来，`region` 仍照页面坐标写。
Ilford 官网的现行手册下载要过人机验证，没有绕过：Multigrade FB Warmtone 用的是经销商转载的 2013 年版（SHA-256 写在配方里）。

富士的 PDF 多数加密（标准安全处理器，用户密码为空，普通阅读器不问密码就能打开）：工具读的时候自己解密
（RC4 40/128 位、AES-128，`crates/komo-digitize/src/pdf/crypt.rs`），也认 LZWDecode。C200（AF3-0249E）
的权限位禁止复制和提取，项目所有者决定照样读数（D-39 补充）。

只有位图的手册（VISION 2383、C200、Multigrade V RC 的特性曲线）不经 `extract`：用 `komo-digitize dump <手册.pdf> <页号> --images <目录>`
存出位图，按位图里的网格线定标、半手工描线，叠图目检（D-36 A2）；做法、定标的网格线和残差写在各自配方的
说明里，数据和清单是描线的结果。
叠图核对用的 SVG 写到 `--check` 指定的目录，不进仓库（里面有手册原图的线条）：原图画灰色，读出的
数据换回页面坐标画彩色，刻度标红圈。写配方时用 `komo-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]`
查坐标（加 `--lines` 逐条列出横线、竖线：刻度数字转成了轮廓、只能按网格线定 `bounds` 的图要用）。做法见架构
文档第 2 节“胶片数据的数字化工具”。

## 校验

需求第 8 节的三层校验，前两层在这里做：

1. 叠图比对：`extract` 出的 SVG 叠图，逐张看；定标时刻度数字和刻度线对不上（手册印错了数字、画偏了
   刻度）会报错并指出是哪个，核对原图后在配方里用 `misprints` 更正或用 `exclude` 去掉，配方里写明。
2. 手册自身的一致性和同系列互相核对：

   ```sh
   cargo run --release -p komo-digitize -- check data/datasheets
   ```

   读每份手册的配方、清单和 CSV，结果写进 `checks.toml`，有不通过的就报错退出。`cargo test` 也会
   跑一遍，并核对 `checks.toml` 是最新的。查什么、阈值的依据见 `crates/komo-digitize/src/check/mod.rs`。

第三层校验（整条链路的灰阶、色卡、MTF 与颗粒度，现 334 项）见 [`data/validation/README.md`](../validation/README.md)。

## 许可

手册的版权归各自的厂商。这里的曲线数值由 Komo 的作者从手册数字化，保留所有权利，不授权他人使用，
也不随代码的 GPL 授权（2026-11-23 定，决定记录 D-27）；每份的 `data_license` 照写。第二层校验用的 CIE D55
数表照 D-25 署名使用，出处写在 `crates/komo-digitize/src/check/d55.rs`。
