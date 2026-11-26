# 胶片数据格式（胶片包）

> 状态：**已定（2026-11-23，项目所有者照推荐定）**，和[胶片模型规格](film-model.md)第二轮一起定（路线图 M3“胶片数据格式”，决定记录 D-32）。许可是保留所有权利（D-27）。2026-11-23 随“按规格逐级实现”做了：工具 `spektrum-digitize pack`（`crates/spektrum-digitize/src/pack/`），引擎 `spektrum_core::film::FilmStock`、`FilmLibrary`，桌面 `crates/spektrum-desktop/src/films.rs`；生成的胶片包在 `data/films/`。

胶片模型要的胶片、相纸数据怎么存、怎么生成、怎么交给引擎。要满足的（需求 SIM-05、SIM-06、第 8 节）：

- 内部编号和显示名分开：改显示名不影响预设、参数附属文件和金样图（SIM-06）。
- 每款数据都带出处（手册名称、编号、版本日期）和许可（SIM-05、D-27）。
- 数据由外壳交给引擎，不编进引擎，这样 iOS 版的胶片包才能加密（需求第 8 节）。
- 能追溯、能重新生成：都由 `data/datasheets/` 里数字化的手册数据经离线工具生成，不手改。

## 1. 流程

```
data/datasheets/<手册>/      手册的数字化数据（已有：配方、清单、CSV）
data/films/stocks.toml       手写：有哪些胶片包，每款用哪份手册、怎么处理
        │  spektrum-digitize pack（离线，开发工具）：补齐到 380–780 nm 每 5 nm、外推、拆分染料
        ▼
data/films/<编号>.toml       胶片包：工具生成，不手改，进仓库
        │  外壳读文件（桌面：程序的资源目录；iOS：解密）
        ▼
FilmStock::from_toml(文本)   引擎解析、校验；换胶片、相纸时建表（胶片模型规格第 7.1 节）
```

- **为什么处理放在离线工具里**：染料拆分是一次最小二乘优化（胶片模型规格第 12 节），结果的最后几位可能随平台、初值变；放在离线工具里算一次、写进文件，各平台用同一组数，和 JH 系数表同样的理由（D-28）。外推、重采样也是“把手册的数据补齐成模型要的格子”，一起放在这里。引擎只做模型本身的换算（Status M、A 的反解，建表），这些都在规格里有公式，走验证闭环。
- **为什么引擎解析文本**：编辑状态已经由引擎解析 TOML（`spektrum_core::edit`），引擎不读文件，只收外壳给的文本，和编辑状态一样；两个外壳共用一份解析和校验。
- 工具：`spektrum-digitize pack data/datasheets data/films`，按 `stocks.toml` 生成全部胶片包；`cargo test` 核对胶片包是最新的（同 `checks.toml`）。重新生成胶片包等于改输出，金样图跟着重新生成，提交说明写明原因（QA-04）。

## 2. `stocks.toml`（手写）

```toml
[[stock]]
id = "kodak-portra-400"
name = "Kodak Portra 400"
kind = "negative"
datasheet = "kodak-portra-400-e4050"
log_h_ref = -1.44            # 特性曲线图上的 “Log H Ref: −1.44”（D-28）
illuminant = "D55"           # 手册：Exposure: Daylight（D-28）
dyes = { split = "kodak-vision3-250d-5207" }   # 只有中灰：按胶片模型规格第 12 节拆，模板取这份手册

[[stock]]
id = "kodak-endura-premier"
name = "Kodak Endura Premier"
kind = "paper"
datasheet = "kodak-endura-premier-e4070"
```

- 每个数（`log_h_ref`、`illuminant`）旁边写手册原文的出处，和 `recipe.toml` 的 `[check]` 一样。
- 手册给了三条染料的（VISION3）不写 `dyes`，直接用。
- 负片与反转片的空间效果（格式第 2 版，第 3.1 节）：`halation_radius_um`、`halation_weight`、`dir_interlayer`（DIR 抑制矩阵的层间项，对角写 0）、`granularity`，手册没附 MTF 的写 `mtf_template`。`granularity` 没有自己的颗粒度曲线时：
  - 负片写 `template`（形状模板的手册）和富士的 `rms_at_1`（手册的单个 48 μm Diffuse RMS × 1000，净密度 1.0，按视觉密度理解，是推断），或柯达的 `pgi`（135 底片印片的 PGI，`pgi_print` 是印片尺寸 `4x6`、`8x10`、`16x20`，缺省 `4x6`）加 `template_pgi`（模板当作 4×6 的 PGI，手定），换算见胶片模型规格第 19.4 节；
  - 反转片写 `rms_at_1`（不写 `template`）和 `rms_basis`（`"gross"` 表示手册原文的毛漫射视觉密度 1.0，扣除绿层最小密度 $D_{\min,G}$ 后标定；`"net"` 表示手册原文的净密度 1.0 above D-min），按 Siedentopf 平方根物理模型 $\sigma_{c,j}(c_j) = k\sqrt{c_j}$ 标定（胶片模型规格第 21.4 节）。
- 反转片的 `log_h_ref` 可显式写数值，或写 `"auto_y18"` 由 `pack` 离线求解工作空间 18% 中灰输出亮度 $Y_{\text{out}} = 0.18$ 的共同横坐标并固化写入胶片包（胶片模型规格第 21.1 节，D-39）。
- `halation_*` 和 `dir_interlayer` 是手定的常数，没有手册或论文给的数（2026-11-25 复核时查明，D-35 补充）；DIR 的对角项由 `pack` 按手册 MTF 拟合（胶片模型规格第 19.3、21.3 节）。
- M3 只生成第一对（Portra 400、Endura Premier）和 VISION3 250D（检验和 M5 用）。

## 3. 胶片包

一款一个文件，`data/films/<编号>.toml`，UTF-8 的 TOML，几十 KB。

```toml
# 由 spektrum-digitize pack 生成，不要手改。
format = 1
id = "kodak-portra-400"
kind = "negative"
name = "Kodak Portra 400"
data_version = "2026-11-23"
generated_by = "spektrum-digitize 0.1.0"
license = "保留所有权利：……（D-27）"
notes = ["染料：中灰按胶片模型规格第 12 节拆分，模板 kodak-vision3-250d-5207；青 +21.5 nm……", "外推：第 16 节……"]

[[source]]
publisher = "Eastman Kodak Company"
publication = "E-4050"
title = "KODAK PROFESSIONAL PORTRA 400 Film"
edition = "2025-01"
url = "https://……"
sha256 = "……"
copyright = "© Eastman Kodak Company, 2025"
used_for = ["characteristic", "spectral_sensitivity", "spectral_dye_density"]

[[source]]   # 拆分的模板也是出处
publication = "H-1-5207t"
used_for = ["dye_template"]
# ……

[exposure]
illuminant = "D55"
log_h_ref = -1.44

[spectral]                     # 380–780 nm，每 5 nm，81 个（格式 1 固定）
start = 380
step = 5
sensitivity = { red = [……], green = [……], blue = [……] }   # lg(cm²/erg)，按感光层（红感层 = 青染料形成层）
dye = { cyan = [……], magenta = [……], yellow = [……] }       # 光谱密度，峰值归一
dmin = [……]                                                # 最小密度（只有负片有）

[characteristic]               # 中灰的特性曲线，读出的折线原样（不重采样）
densitometry = "status-m"      # 负片 status-m，相纸 status-a
red = [[-3.44, 0.2195], ……]    # [lg H（lx·s）, 积分密度]，横坐标严格递增
green = [……]
blue = [……]
```

| 字段 | 含义 |
|---|---|
| `format` | 胶片包格式的版本。引擎只认得的版本；以后加 MTF、颗粒（M4）、透射的正片（M5）时升版 |
| `id` | **内部编号**（SIM-06）：小写字母、数字、连字符，“厂商-型号”；定了就不改、不重用。编辑状态、预设、金样图都只记它。手册换版不换编号（`kodak-portra-400` 不带手册号） |
| `kind` | `negative`（彩色负片）、`reversal`（彩色正片 / 反转片，阶段 2，D-39；Status A 递减特性曲线，必需 `[exposure]`/`[spatial]`/`[granularity]`，可选 `spectral.dmin`，跳过印放直连 L5 透射扫描）、`paper`（彩色相纸，反射）或 `print_film`（电影正片，透射，M5；Status A 特性曲线，可选 `spectral.dmin`，界面按介质分组并与负片自由搭配，D-36） |
| `name` | **显示名**：商品名（D-11），中英文界面一样，不进语言文件 |
| `data_version` | 这一版数据生成的日期：数字变了它就变（数字没变、只改说明的不变）。“关于”页显示；金样图测试记下它，对不上时提示重新生成 |
| `license`、`[[source]]` | 许可和出处（SIM-05）。“关于”页按它列出每款数据依据的手册（SIM-06） |
| `notes` | 处理的说明（拆分的参数、外推），注明规格的节号 |
| `[exposure]` | 只有负片：标定光源（`D55`；以后的灯光型 `blackbody-3200`）和正常曝光点（胶片模型规格第 4.4 节） |
| `[spectral]` | 模型格子上的光谱数据，已经补齐（第 16 节）、拆分（第 12 节）。染料按青、品、黄，感光度按红、绿、蓝感层 |
| `[characteristic]` | 手册的中灰特性曲线，按读出的折线原样放（光谱的 5 nm 是模型的一部分，曲线的折线不是，所以不重采样）；引擎线性插值，范围外取端点值，再按规格第 11、14 节换成染料量 |

印放光源（3200 K 黑体）和观看光源（D65）是模型的常数（D-28），不放进胶片包。

### 3.1 格式第 2 版（M4，2026-11-24 定，D-35）

`format = 2` 保持已有 `[exposure]`、`[spectral]`、原样折线 `[characteristic]` 不变（D-33），为相机胶片（`kind = "negative"` 与 `kind = "reversal"`）包含 `[spatial]` 和 `[granularity]` 两节（相纸与电影正片不含这两节）；所有 MTF 拟合、反转片 `log_h_ref` 求解与颗粒度标定都在 `spektrum-digitize pack` 离线算一次写入胶片包（D-32、D-39）。阶段 2 仅放宽 `kind = "reversal"` 的组合校验，胶片包维持 `format = 2` 不升版，既有彩色胶片包文件逐字节不变：

```toml
[spatial]
# Frieser 指数乳剂散射半径（μm，红/绿/蓝层，由手册 MTF 离线拟合）
scatter_um = [4.5, 3.5, 3.0]
# 片基反射大半径光晕：半径（μm）与各层反射占比（红/绿/蓝层，∈ [0, 0.5]）
halation_radius_um = 250.0
halation_weight = [0.035, 0.007, 0.0]
# DIR 化学扩散高斯标准差（μm，由手册 MTF 离线拟合）与 3×3 抑制矩阵 A（行优先，非负）：
# 层间项取 stocks.toml 的 dir_interlayer，对角项由 pack 按手册 MTF 拟合（胶片模型规格第 19.3 节）
dir_sigma_um = [39.0, 25.0, 30.0]
dir_matrix = [
    [0.31, 0.09, 0.02],
    [0.09, 0.56, 0.09],
    [0.02, 0.09, 0.31],
]

[granularity]
# 测量孔径直径（μm，通常 48.0）与染料云直径（μm，手定；引擎按标准差 d/4 的高斯云用，胶片模型规格第 19.4 节）
aperture_um = 48.0
cloud_diameter_um = 12.0
# 各层 [染料量, 染料量的 sigma_aperture] 折线（横坐标严格递增，值 ≥ 0）：染料量是这款负片峰值归一的染料的量，
# 同 L2 输出的 c；sigma 是测量孔径下染料量的标准差，不是密度计读到的 σ
red = [[0.0, 0.0057], ...]
green = [[0.0, 0.0056], ...]
blue = [[0.0, 0.0123], ...]
```

**字段含义的更正（2026-11-25）**：`[granularity]` 的折线原来写的是“净染料密度”，`spektrum-digitize pack` 实际填的却是手册的 Status M 净密度和 σ；引擎从一开始就按染料量 c、染料量的 σ 用（第 19.4 节）。现在 `pack` 换算成染料量（胶片模型规格第 19.4 节），和引擎的用法一致。格式不升版：引擎怎么读、怎么校验都没变，变的只是生成的数字（`data_version` 记着），旧的第 2 版文件照样能读。

引擎同时校验：`scatter_um` ≥ 0、`halation_radius_um` > 0、`halation_weight` ∈ [0, 0.5]、`dir_sigma_um` ≥ 0、`dir_matrix` 各元素 ≥ 0 且行和使中灰反推曲线严格单调、`aperture_um` > 0、`cloud_diameter_um` ≥ 0、三条颗粒度曲线至少 2 点且横坐标严格递增。

## 4. 引擎怎么用

- `spektrum_core::film::FilmStock::from_toml(&str) -> Result<FilmStock, FilmDataError>`：解析并校验，错误说明是哪一项。校验：`format` 认得；`id` 合规；`kind` 和需要的字段一致（负片 `status-m`、必需 `dmin`、`[exposure]`、`[spatial]`、`[granularity]`；反转片 `status-a`、必需 `[exposure]`、`[spatial]`、`[granularity]`、可选 `dmin`；相纸 `status-a`、无 `dmin`/`[exposure]`/`[spatial]`/`[granularity]`；电影正片 `status-a`、可选 `dmin`、无 `[exposure]`/`[spatial]`/`[granularity]`）；光谱数组都是 81 个有限值；每条染料的最大值是 1（差 ≤ 10⁻⁹）；特性曲线至少 2 点、横坐标严格递增、密度有限；`log_h_ref` 在相机胶片特性曲线的范围里；`illuminant` 认得。
- 引擎不持有、不内嵌任何胶片数据；外壳把读出的全部胶片包交给 `FilmLibrary::new`（编号不能重复，至少一款负片、一款印放介质），`FilmLibrary::resolve(film, paper)` 允许 `film` 匹配负片或反转片：解析为负片时组合印放介质建表，解析为反转片时直连透射扫描且不将无关的 `paper` 记入 `missing`；`FilmLibrary::trim_caches` 同步支持保留活跃的反转片缓存（D-38、D-39）。
- 测试用仓库里的 `data/films/*.toml`（`include_str!` 只在测试里）。

## 5. 编辑状态（格式第 2 版）

随“按规格逐级实现”换掉占位流水线时升版（胶片模型规格第 1.5 节，D-21）：

```toml
[film]
stock = "kodak-portra-400"
exposure = 0.0        # 负片曝光，档，±20（原来的 [exposure] ev）

[print]
paper = "kodak-endura-premier"
exposure = 0.0        # 印放曝光，档，±20，0 = 自动（胶片模型规格第 13.2 节）
cyan = 0.0            # 印放滤色，CC，−200 到 +200，0 = 自动
magenta = 0.0
yellow = 0.0
```

- 默认值是第一对（Portra 400 印到 Endura Premier）和全 0。读第 1 版时 `[exposure] ev` 搬到 `[film] exposure`，其余取默认值。
- 编号找不到对应的胶片包（数据被删、版本更旧）：用默认的一对渲染，界面提示缺哪款数据；编辑状态里的编号不改，保存时原样写回（同 D-18 不动用户数据的态度）。
- `kind` 不对（把相纸填进 `stock`）按找不到处理。

### 5.1 编辑状态（格式第 3 版，M4，2026-11-24 定，D-34、D-35）

M4 阶段 3 升版，默认值换为 `kodak-portra-endura`（D-34），并在 `[film]` 中新增克制型 3 项强度倍率（默认 `1.0`，`0.0` 为关闭，引擎有效范围 `[0.0, 5.0]`，界面滑块 `[0.0, 2.0]` 步长 `0.05`）：

```toml
format = 3

[film]
stock = "kodak-portra-400"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0

[print]
paper = "kodak-portra-endura"
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0
```

读第 1、2 版文件时，缺省的 `halation`、`dir`、`grain` 取 `1.0`，保留原有 `stock`、`paper` 和曝光/滤色值。

### 5.2 编辑状态（格式第 4 版，120 画幅，2026-11-25 定，SIM-03）

`[film]` 加一个画幅 `frame`，写画幅的编号（字符串，含义和尺寸见胶片模型规格第 19.1 节）：

```toml
format = 4

[film]
stock = "kodak-portra-400"
frame = "135"         # "135"、"6x6"（6×4.5 和 6×6）、"6x7"、"6x9"，默认 "135"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
```

- 读第 1–3 版文件时 `frame` 取 `"135"`：以前渲染的就是 135，画面不变。
- 认不得的编号按参数错误处理，不悄悄换成 135（和认不得的键一样）。编号定了不改、不重用；第 5 版加了半格和 Super 16（第 5.3 节）。
- 画幅算“风格”：预设、复制粘贴参数都带上它（2026-11-25 项目所有者定）。旧预设没有 `frame`，套用后是 135，和 `halation`、`dir`、`grain` 的缺省做法一致。
- 任何负片或正片都能选任何画幅，没有 120 规格的胶片也不限制、不提示（同日项目所有者定，照 D-36）。
- **彩色正片兼容（阶段 2，D-39 方案 A）**：`EditState` 维持 `format = 4` 不升版。`[film] stock` 可填反转片内部编号；选中反转片时界面隐藏/禁用 `[print]` 区，而 `EditState.print` 原值原样保留，切回负片时无缝还原，旧附属文件与预设 100% 向前向后兼容。

### 5.3 编辑状态（格式第 5 版，半格、Super 16、场景光源，2026-11-25 定，SIM-03）

`[film] frame` 多两个编号，`[film]` 另加一个场景光源 `light`（字符串，含义见胶片模型规格第 4.5 节）：

```toml
format = 5

[film]
stock = "kodak-portra-400"
frame = "135"         # "super16"、"half"、"135"、"6x6"、"6x7"、"6x9"，默认 "135"
light = "matched"     # "matched"（匹配胶片）、"D55"、"D65"、"blackbody-3200"、"A"，默认 "matched"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
```

- 读第 1–4 版文件时 `light` 取 `"matched"`：以前渲染的就是按胶片的标定光源，画面不变。
- 认不得的光源编号按参数错误处理，不悄悄换成匹配胶片。编号定了不改、不重用。
- 场景光源算“风格”：预设、复制粘贴参数都带上它（2026-11-25 项目所有者定）；照片的白平衡已按拍摄时校正，它只是“假装在哪种标准光下拍”。旧预设没有 `light`，套用后是匹配胶片。

## 6. 放在哪

- **仓库**：`data/films/`（`stocks.toml` 和生成的胶片包）。和 `data/datasheets/` 一样保留所有权利，不随代码的 GPL 授权（D-27），`data/films/README.md` 写明。
- **桌面版**：打包时把胶片包放进程序的资源目录（macOS 是程序包的 `Contents/Resources/films/`，Windows、Linux 是程序目录下的 `films/`），只读；开发时（`cargo run`）读仓库的 `data/films/`（按这个顺序找，用第一个存在的目录）。启动时扫一遍目录（除了 `stocks.toml` 的 `.toml` 都当胶片包读，读不了的记日志后跳过），按 `id` 建索引。只读程序目录不违反 AGENTS.md 底线 4（那一条管的是写）。数据文件和 GPL 的程序分开存放、分发，M6 打包时核对（D-27）。
- **iOS 版**：外壳把胶片包加密放进 App，运行时解密成同样的文本交给引擎。在 iOS 仓库里做，本仓库只保证引擎收的是文本、不内嵌数据。

## 7. 放弃的方案

- **只放手册的原始读数，引擎自己补齐、拆分**：拆分的优化结果可能随平台差最后几位，各平台的金样图就对不齐；引擎也要多一套优化代码。
- **胶片包里放算好的染料量曲线、甚至整张表**：引擎更简单，但胶片包里就不再是“手册的数据”，出处说不清；建表的算法分到工具和引擎两处，违反“每个环节一份实现”。
- **二进制格式**：几十 KB 的文本读起来不慢，能直接看、能 diff；iOS 要加密的话，加密的是整个文件，和格式无关。
- **编进引擎（`include_bytes!`）**：iOS 版的胶片包就没法单独加密、单独更新（需求第 8 节）。
