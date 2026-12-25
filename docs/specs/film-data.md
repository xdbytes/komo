# 胶片数据格式（胶片包）

> 状态：**已定（2026-11-23，项目所有者照推荐定）**，和[胶片模型规格](film-model.md)第二轮一起定（路线图 M3“胶片数据格式”，决定记录 D-32）。许可是保留所有权利（D-27）。2026-11-23 随“按规格逐级实现”做了：工具 `komo-digitize pack`（`crates/komo-digitize/src/pack/`），引擎 `komo_core::film::FilmStock`、`FilmLibrary`，桌面 `crates/komo-desktop/src/films.rs`；生成的胶片包在 `data/films/`。

> **阶段 3（2026-11-26 定，D-39）**：胶片包升格式第 3 版（加 `kind = "bw_negative"`、`"bw_paper"`，第 3.2 节），编辑状态升第 5 版（第 5.3 节），和胶片模型规格第 22 节一起定。

> **第 3 批（2026-11-25 定，2026-11-26 合并进 main）**：编辑状态升第 6 版（半格、Super 16、场景光源，第 5.4 节）；胶片包格式不变。

> **成片质量升级 Phase 1（2026-11-26 定，D-41）**：胶片包维持 `format = 3` 不升版，为彩色负片新增向后兼容的可选字段 `recommended_paper`（第 3.3 节）；编辑状态升第 7 版（默认相纸修订为 `kodak-supra-endura`，`[print] paper` 接纳内置底片直扫档案 `direct-scan-standard` / `direct-scan-soft`，第 5.5 节）。

> **成片质量升级 Phase 2（2026-11-26 定，D-41）**：胶片包升格式第 4 版（新增非线性竞争释放 DIR 字段 `spatial.dir_kappa`、`spatial.dir_gamma`（2026-12-05 已删，第 3.4 节）及富士第 4 青感层可选节 `[spectral.donor]`、`[spatial.donor]`，第 3.4 节；当时引擎仍兼容读取第 2–4 版，2026-11-27 起只读第 4 版，见第 3.4 节）；因场景光源（`[film] light`）已在第 3 批第 6 版落地且本阶段未新增用户编辑字段，编辑状态维持 `format = 7` 不空升版。

> **成片质量升级 Phase 3（2026-11-27 定，D-28 / D-35 / D-41）**：胶片包维持 `format = 4` 不升版（VISION 2383 LAD 目标与 3 通道窄带加法印片灯、5400 K 氙灯白适应均为模型常数，第 25.1 节）；编辑状态升格式第 8 版（`[print]` 新增可选反射相纸表面质感 `surface`，覆盖彩色与黑白反射相纸，第 5.6 节；v1–v7 全历史版本无损自动迁移）。

> **基础调参（2026-11-30 定，D-43，原专项方案归档于 [`docs/archive/plans/basic-adjustments-plan.md`](../archive/plans/basic-adjustments-plan.md)）**：编辑状态升格式第 9 版（`[film]` 加色温、色调，去掉场景光源 `light` 和 `dir`，光晕改 0–100 刻度；新开 `[tone]` 节；读旧文件走 `migrate_8_to_9`，第 5.7 节）。胶片包维持 `format = 4`，34 份零改动（新光晕直接读已有的 `halation_weight` 与 `halation_radius_um`）。

> **反转片三层锚点（2026-12-04 定，修订 D-39）**：胶片包维持 `format = 4` 不升版，反转片 `[exposure]` 加可选的 `layer_shift`（第 3.5 节）。`stocks.toml` 反转片的 `log_h_ref = "auto_y18"` 改为 `"auto_neutral"`（第 2 节）。7 份反转片包重新生成；其余 27 份不变，编辑状态不变。

胶片模型要的胶片、相纸数据怎么存、怎么生成、怎么交给引擎。要满足的（需求 SIM-05、SIM-06、第 8 节）：

- 内部编号和显示名分开：改显示名不影响预设、参数附属文件和金样图（SIM-06）。
- 每款数据都带出处（手册名称、编号、版本日期）和许可（SIM-05、D-27）。
- 数据由外壳交给引擎，不编进引擎，这样 iOS 版的胶片包才能加密（需求第 8 节）。
- 能追溯、能重新生成：都由 `data/datasheets/` 里数字化的手册数据经离线工具生成，不手改。

## 1. 流程

```
data/datasheets/<手册>/      手册的数字化数据（已有：配方、清单、CSV）
data/films/stocks.toml       手写：有哪些胶片包，每款用哪份手册、怎么处理
        │  komo-digitize pack（离线，开发工具）：补齐到 380–780 nm 每 5 nm、外推、拆分染料
        ▼
data/films/<编号>.toml       胶片包：工具生成，不手改，进仓库
        │  外壳读文件（桌面：程序的资源目录；iOS：解密）
        ▼
FilmStock::from_toml(文本)   引擎解析、校验；换胶片、相纸时建表（胶片模型规格第 7.1 节）
```

- **为什么处理放在离线工具里**：染料拆分是一次最小二乘优化（胶片模型规格第 12 节），结果的最后几位可能随平台、初值变；放在离线工具里算一次、写进文件，各平台用同一组数，和 JH 系数表同样的理由（D-28）。外推、重采样也是“把手册的数据补齐成模型要的格子”，一起放在这里。引擎只做模型本身的换算（Status M、A 的反解，建表），这些都在规格里有公式，走验证闭环。
- **为什么引擎解析文本**：编辑状态已经由引擎解析 TOML（`komo_core::edit`），引擎不读文件，只收外壳给的文本，和编辑状态一样；两个外壳共用一份解析和校验。
- 工具：`komo-digitize pack data/datasheets data/films`，按 `stocks.toml` 生成全部胶片包；`cargo test` 核对胶片包是最新的（同 `checks.toml`）。重新生成胶片包等于改输出，金样图跟着重新生成，提交说明写明原因（QA-04）。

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
- 负片与反转片的空间效果（格式第 2 版，第 3.1 节）：`halation_radius_um`、`halation_weight`、层间效应、`granularity`，手册没附 MTF 的写 `mtf_template`。层间效应的写法按品类分（2026-12-22，D-54），写错报错：
  - 彩色负片必写 `interlayer = q`（层间强度，> 0），`pack` 按公共图样换算成抑制矩阵的层间项（胶片模型规格第 24.2 节第 5 条）；不许写 `dir_interlayer`；
  - 反转片必写 `dir_interlayer`（抑制矩阵的层间项，对角写 0）；不许写 `interlayer`；
  - 相纸、电影正片和黑白都不写。
- `granularity` 没有自己的颗粒度曲线时：
  - 负片写 `template`（形状模板的手册）和富士的 `rms_at_1`（手册的单个 48 μm Diffuse RMS × 1000，净密度 1.0，按视觉密度理解，是推断），或柯达的 `pgi`（135 底片印片的 PGI，`pgi_print` 是印片尺寸 `4x6`、`8x10`、`16x20`，缺省 `4x6`）加 `template_pgi`（模板当作 4×6 的 PGI，手定），换算见胶片模型规格第 19.4 节；
  - 反转片写 `rms_at_1`（不写 `template`）和 `rms_basis`（`"gross"` 表示手册原文的毛漫射视觉密度 1.0，扣除绿层最小密度 $D_{\min,G}$ 后标定；`"net"` 表示手册原文的净密度 1.0 above D-min），按 Siedentopf 平方根物理模型 $\sigma_{c,j}(c_j) = k\sqrt{c_j}$ 标定（胶片模型规格第 21.4 节）。
- 反转片的 `log_h_ref` 可以写数值（三层同一个锚点，不写 `layer_shift`），也可以写 `"auto_neutral"`：由 `pack` 离线解出三层锚点，固化写进胶片包的 `log_h_ref`（绿层）和 `layer_shift`（第 3.5 节）。解的条件是工作空间 18% 中灰在 D65 观看、片基白归一下输出 $(0.18, 0.18, 0.18)$，即视觉中性、亮度 0.18（胶片模型规格第 21.1 节，2026-12-04 修订 D-39）。7 款都写 `"auto_neutral"`。原来的 `"auto_y18"`（只解一个共同横坐标、亮度 0.18）已去掉。
- `halation_*` 和反转片的 `dir_interlayer` 是手定的常数，没有手册或论文给的数（2026-11-25 复核时查明，D-35 补充）；彩色负片的 `interlayer` 三档 0.75 / 1 / 1.25 是按产品定位定的先验（D-54）。`halation_*` 按片基背面结构分 4 档、档内每卷写相同的值（2026-12-05，D-35 补充；档位和依据写在 `stocks.toml` 文件头，胶片模型规格第 19.2 节）：C-41 静物负片 `250.0`、`[0.035, 0.007, 0.0]`；Remjet 电影负片与 Kodachrome 64 `220.0`、`[0.004, 0.001, 0.0]`；E-6 反转片（AHU）`220.0`、`[0.010, 0.002, 0.0]`；黑白负片 `220.0`、`0.010`。不设“档位名 → 数值”的键，每卷照旧写两个字段；DIR 的对角项由 `pack` 按手册 MTF 拟合（胶片模型规格第 19.3、21.3 节）。
- M3 只生成第一对（Portra 400、Endura Premier）和 VISION3 250D（检验和 M5 用）。

## 3. 胶片包

一款一个文件，`data/films/<编号>.toml`，UTF-8 的 TOML，几十 KB。

```toml
# 由 komo-digitize pack 生成，不要手改。
format = 1
id = "kodak-portra-400"
kind = "negative"
name = "Kodak Portra 400"
data_version = "2026-11-23"
generated_by = "komo-digitize 0.1.0"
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
| `kind` | `negative`（彩色负片）、`reversal`（彩色正片 / 反转片，阶段 2，D-39；Status A 递减特性曲线，必需 `[exposure]`/`[spatial]`/`[granularity]`，可选 `spectral.dmin`，跳过印放直连 L5 透射扫描）、`bw_negative`（黑白负片，阶段 3，格式第 3 版）、`bw_paper`（黑白可变反差相纸，阶段 3，格式第 3 版）、`paper`（彩色相纸，反射）或 `print_film`（电影正片，透射，M5；Status A 特性曲线，可选 `spectral.dmin`，界面按介质分组并与负片自由搭配，D-36） |
| `name` | **显示名**：商品名（D-11），中英文界面一样，不进语言文件 |
| `data_version` | 这一版数据生成的日期：数字变了它就变（数字没变、只改说明的不变）。“关于”页显示；金样图测试记下它，对不上时提示重新生成 |
| `license`、`[[source]]` | 许可和出处（SIM-05）。“关于”页按它列出每款数据依据的手册（SIM-06） |
| `notes` | 处理的说明（拆分的参数、外推），注明规格的节号 |
| `[exposure]` | 只有负片：标定光源（`D55`；以后的灯光型 `blackbody-3200`）和正常曝光点（胶片模型规格第 4.4 节） |
| `[spectral]` | 模型格子上的光谱数据，已经补齐（第 16 节）、拆分（第 12 节）。染料按青、品、黄，感光度按红、绿、蓝感层 |
| `[characteristic]` | 手册的中灰特性曲线，按读出的折线原样放（光谱的 5 nm 是模型的一部分，曲线的折线不是，所以不重采样）；引擎线性插值，范围外取端点值，再按规格第 11、14 节换成染料量 |

印放光源（3200 K 黑体）和观看光源（D65）是模型的常数（D-28），不放进胶片包。

### 3.1 格式第 2 版（M4，2026-11-24 定，D-35）

`format = 2` 保持已有 `[exposure]`、`[spectral]`、原样折线 `[characteristic]` 不变（D-33），为相机胶片（`kind = "negative"` 与 `kind = "reversal"`）包含 `[spatial]` 和 `[granularity]` 两节（相纸与电影正片不含这两节）；所有 MTF 拟合、反转片 `log_h_ref` 求解与颗粒度标定都在 `komo-digitize pack` 离线算一次写入胶片包（D-32、D-39）。阶段 2 仅放宽 `kind = "reversal"` 的组合校验，胶片包维持 `format = 2` 不升版，既有彩色胶片包文件逐字节不变：

```toml
[spatial]
# Frieser 指数乳剂散射半径（μm，红/绿/蓝层，由手册 MTF 离线拟合）
scatter_um = [4.5, 3.5, 3.0]
# 片基反射大半径光晕：半径（μm）与各层反射占比（红/绿/蓝层，∈ [0, 0.5]）
halation_radius_um = 250.0
halation_weight = [0.035, 0.007, 0.0]
# DIR 化学扩散高斯标准差（μm，由手册 MTF 离线拟合）与 3×3 抑制矩阵 A（行优先，非负）：
# 层间项由 pack 按 stocks.toml 的 interlayer（彩色负片）换算，或取 dir_interlayer（反转片）；对角项由 pack 按
# 手册 MTF 拟合（胶片模型规格第 19.3、24.2 节）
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

**2026-12-25 起引擎不用 `[granularity]`（D-58）**：成片颗粒所有胶片同一套。这一节仍是必需的，照旧由 `pack` 生成、由引擎校验，只作手册资料，也供第三层的跨品牌颗粒校验用。

**字段含义的更正（2026-11-25）**：`[granularity]` 的折线原来写的是“净染料密度”，`komo-digitize pack` 实际填的却是手册的 Status M 净密度和 σ；引擎从一开始就按染料量 c、染料量的 σ 用（第 19.4 节）。现在 `pack` 换算成染料量（胶片模型规格第 19.4 节），和引擎的用法一致。格式不升版：引擎怎么读、怎么校验都没变，变的只是生成的数字（`data_version` 记着），旧的第 2 版文件照样能读。

引擎同时校验：`scatter_um` ≥ 0、`halation_radius_um` > 0、`halation_weight` ∈ [0, 0.5]、`dir_sigma_um` ≥ 0、`dir_matrix` 各元素 ≥ 0 且有限（v4 起已改用前向中性补偿，不再做旧版反推单调性上界校验，见第 3.4 节）、`aperture_um` > 0、`cloud_diameter_um` ≥ 0、三条颗粒度曲线至少 2 点且横坐标严格递增。

### 3.2 格式第 3 版（阶段 3，黑白负片与黑白相纸，2026-11-26 定，D-39）

`format = 3`：`komo-digitize pack` 统一生成第 3 版，原有 29 款只是 `format` 由 2 变 3，别的字节不变，`data_version` 不变（数字没变），金样图逐位不变。引擎认第 2、3 版（第 2 版里不能出现两种黑白的 `kind`），移动端已加密的第 2 版包照样能读。（2026-11-27 起引擎只读第 4 版，见第 3.4 节；公开的胶片包移动端也已不再加密，D-38 补充。）

**黑白负片**（`kind = "bw_negative"`）：

```toml
format = 3
id = "kodak-tri-x-400"
kind = "bw_negative"
name = "Kodak Tri-X 400"
# data_version、generated_by、license、notes、[[source]] 同第 3 节；滤镜曲线的出处 used_for = ["lens_filter"]

[exposure]
illuminant = "D55"
log_h_ref = -1.6922            # lg(8.125 / ISO)，胶片模型规格第 22.3 节

[spectral]
start = 380
step = 5
sensitivity = { mono = [……] }  # 81 个，lg(cm²/erg)，全色光谱感光度（第 22.2 节）

[filters]                      # 镜头滤镜的漫射光谱密度，81 个（Kodak WRATTEN 2，第 22.2 节）
yellow = [……]                  # No. 8
orange = [……]                  # No. 21
red = [……]                     # No. 25
green = [……]                   # No. 58

[characteristic]
densitometry = "visual"        # ISO 5-3 漫射视觉密度
mono = [[-3.40, 0.31], ……]     # [lg H（lx·s）, 密度]，读出的折线原样，横坐标严格递增

[spatial]                      # 都是标量（第 22.5 节）
scatter_um = 3.2
halation_radius_um = 220.0
halation_weight = 0.010
dir_sigma_um = 40.0
dir_self = 0.25                # 邻接效应的标量抑制系数 a（A = a·I），由 pack 按手册 MTF 拟合

[granularity]
aperture_um = 48.0
cloud_diameter_um = 13.0
mono = [[0.0, 0.0], ……]        # [净银密度, 48 μm 下净银密度的 σ]，σ = k√d（第 22.6 节）
```

- 没有 `dye`、`dmin`（银近乎中性，L2 用净密度，第 22.4 节）。
- `[filters]` 四条都必需，值是有限数、≥ 0；缺的、多的键报错。引擎按 无、黄、橙、红、绿 建五张曝光表（第 22.2 节）。（滤镜曲线是数字化的 Kodak 数据，同胶片数据保留所有权利，不编进引擎，胶片模型规格第 22.0 节第 2 项。）
- `[exposure]`、`[spatial]`、`[granularity]` 必需，校验同第 3.1 节（`halation_weight` ∈ [0, 0.5]，`dir_self` ≥ 0 且有限；v4 起采用前向中性补偿，不再做反推曲线单调性上界校验）。

**黑白相纸**（`kind = "bw_paper"`）：

```toml
format = 3
id = "ilford-multigrade-v-rc"
kind = "bw_paper"
name = "Ilford Multigrade V RC Deluxe"

[characteristic]
densitometry = "visual"

[[characteristic.grade]]
grade = -1.0                   # 00 号；0–5 号写 0.0–5.0
curve = [[1.52, 0.05], ……]     # [相对 lg H, 反射密度]，读出的折线原样

[[characteristic.grade]]
grade = 0.0
curve = [……]
# ……共 7 条
```

- 没有 `[spectral]`、`[exposure]`、`[spatial]`、`[granularity]`、`[filters]`。
- `grade` 严格递增、在 [−1, 5] 里、至少 2 条；每条至少 2 点、横坐标严格递增、密度有限；每条都要能达到中灰的相纸密度 0.744727（纸基以上，第 22.7 节），否则报错。
- 横坐标只用相对值（第 22.7 节按中灰对齐），各条之间的平移不影响结果。

`stocks.toml` 的写法：黑白负片写 `curve`（用手册里哪一张图、哪一条线，例如 D-76 8 min）、`sensitivity`（用哪一条判据，`"1.0"`）、`filters`（四个键各指向一份 `data/datasheets/` 里的滤镜配方）、`log_h_ref`（数，旁边写 lg(8.125/ISO)）、`halation_*`、`granularity = { rms_at_1, rms_basis = "net", aperture_um, cloud_diameter_um }`；黑白相纸只写 `datasheet`。

### 3.3 格式第 3 版向后兼容扩展：推荐印放介质 `recommended_paper`（Phase 1，2026-11-26 定）

为落实「按胶片品类智能匹配默认印放介质」（修订 D-34），胶片包维持 `format = 3` 不升版（预留 `format = 4` 给 Phase 2），仅在 `kind = "negative"` 的顶层增加可选字符串字段 `recommended_paper`（缺省为 `None`；已有 v2/v3 胶片包无此字段照常解析；非彩色负片不允许写此字段）：

- 柯达人像 2 款（Portra 160 / 400）：`recommended_paper = "kodak-portra-endura"`
- 柯达日常与鲜艳 4 款（Ektar 100、Gold 200、UltraMax 400、Pro Image 100）：`recommended_paper = "kodak-supra-endura"`
- 富士 C-41 3 款（Pro 400H、Pro 160C、Superia X-TRA 400）：`recommended_paper = "fujicolor-ever-beauty-type-ii"`
- 电影负片 3 款（VISION3 500T、Reala 500D、Eterna Vivid 160）：`recommended_paper = "kodak-vision-2383"`

`FilmStock::from_toml` 校验 `recommended_paper` 若存在则必须合规（同 `id` 规则）且仅能出现在 `kind = "negative"`；`FilmLibrary::recommended_paper(stock_id)` 在库中存在匹配印放介质时返回该推荐编号，否则退回库默认相纸 `kodak-portra-endura`。

上面是 2026-12-22 起的推荐（D-54，修订 D-34、D-41）。之前人像 3 款（含 Pro 400H）推荐 Supra Endura、其余 6 款静物卷推荐 Endura Premier、库默认是 Supra Endura：当时层间效应太弱，颜色发灰，靠更硬的相纸撑；层间效应补上以后不需要了。旧文件的迁移见第 5.13 节。

D-53 沿用胶片包 v4 与配方 v16。恢复后的 `fujicolor-pro-160c` 原样读写，`fujicolor-c200` 仍映射到 `fujicolor-superia-xtra-400`。读取旧配方时，`edit::from_toml` 在格式升级后通过 `canonical_stock_id` 将 `film.stock` 与 `print.paper` 中已收敛的编号直接映射到在库型号。仅对已知旧编号生效，其他缺失型号仍按第 5 节处理。保留自选相纸、黑白滤镜与号数、直扫档和其他编辑参数，不因迁移重新应用推荐组合。下次保存写入新编号，映射表见 [D-53](../decisions.md#d-53-恢复-pro-160c-后保留-21-款拍摄胶片和全部印放介质)。

### 3.4 格式第 4 版（Phase 2：归一化释放 DIR、C-41 色罩抵消与富士第 4 青感层，2026-11-26 定，D-31 / D-35 / D-41；2026-12-05 删 Hill 非线性释放字段）

`format = 4`：`komo-digitize pack` 统一生成第 4 版；**引擎只读第 4 版**（`OLDEST_FORMAT = FORMAT = 4`，2026-11-27 项目所有者定，D-41 补充六）。第 4 版把 `spatial.dir_matrix`（黑白是 `dir_self`）乘的量从染料量 $c$ 改成归一化释放量 $r = c / c_{\max}$（胶片模型规格第 24.2 节），第 2/3 版的数按新含义读，DIR 只剩 25%–61%，所以第 2、3 版一律报 `film_data.unsupported_format`，要用 `komo-digitize pack` 重新生成。第 4 版里 `donor` 可以不写，缺省是 `None`。（2026-11-26 Phase 2 时曾兼容读取第 2、3 版并按缺省值补齐，那样读出来的 DIR 偏弱，已取消。）

**2026-12-05 删字段（D-35 补充十四）**：DIR 释放量改为就是归一化显影度 $r = a$（胶片模型规格第 24.2 节），Hill 非线性释放的 `spatial.dir_kappa`、`spatial.dir_gamma` 和 `[spatial.donor]` 的 `kappa` 删掉。格式不升版：`pack` 生成的全部胶片包一起重新生成（23 份彩色胶片包对角项变化），解析器对 `[spatial]`、`[spatial.donor]` 用 `deny_unknown_fields`，带这三个字段的旧包报 `film_data.fields`，不会悄悄按别的含义读；用 `komo-digitize pack` 重新生成即可。仓库发布前没有发到用户手里的胶片包，不写兼容旧字段的代码；移动端要随引擎更新、重跑 `pack-films`。`stocks.toml` 里这几项同样删掉（`pack` 对未知键报错）。

1. **`[spatial]` 的 `dir_matrix` 改乘归一化释放量（彩色负片与反转片；黑白负片保持标量布局）**：
   ```toml
   [spatial]
   scatter_um = [4.25, 3.39, 2.91]
   halation_radius_um = 250.0
   halation_weight = [0.035, 0.007, 0.0]
   dir_sigma_um = [39.0, 25.0, 30.0]
   # 3×3 DIR 抑制矩阵 A（行优先，非负，单位：满释放 r = 1 时的最大有效曝光偏移 lg H）：
   # 非对角层间项：彩色负片由 stocks.toml 的 interlayer 按公共图样换算（D-54），反转片取 dir_interlayer；
   # 对角项由 pack 按解耦 MTF 公式离线拟合
   dir_matrix = [
       [0.4965, 0.6035, 0.1005],
       [0.7841, 0.9397, 0.5985],
       [0.366, 0.5588, 0.5189],
   ]
   ```
   - `dir_matrix` 的量纲由第 2/3 版的“每单位染料量 $c_j$”升级为**无量纲归一化显影度释放场 $r_j \in [0, 1]$ 下的最大 $\lg H$ 偏移**（黑白负片 `dir_self` 同理）；因前向中性补偿彻底废除 `DirRawCurve` 反解，引擎不再校验单调性上限，仅校验非负有限数。
   - 2026-11-26 到 12-05 这里还有 Hill 非线性释放的 `dir_kappa = [κ_R, κ_G, κ_B]`（`(0, 1]`）和 `dir_gamma = γ_r`（`(0, 4]`），已删（见上）。

2. **可选第 4 青感捐助层节（仅含官方手册第 4 青感层虚线的 4 卷富士负片写出：`fujicolor-pro-400h`、`fujicolor-superia-xtra-400`、`fujicolor-pro-160c`、`fujifilm-reala-500d`；其余胶片省略）**：
   ```toml
   [spectral.donor]
   cyan_sensitive = [……]            # 81 个 5 nm 对数感光度 lg(cm²/erg)，380–780 nm，按第 16.1 节外推

   [spatial.donor]
   weights = [0.3005, 0.0, 0.0]     # 捐助层对 [红, 绿, 蓝] 三层的定向抑制权重 B_j ≥ 0（lg H）
   ```
   - 校验规则：`[spectral.donor]` 与 `[spatial.donor]` 必须同时出现或同时省略，且仅允许用于 `kind = "negative"`；`cyan_sensitive` 为 81 个有限值；`weights` 各分量 $\ge 0$ 有限。释放量取绿层的归一化显影度（胶片模型规格第 24.3 节；原来的 `kappa` 2026-12-05 已删）。

3. **`stocks.toml` 扩展**：彩色负片新增可选 `donor = { weights = [0.6, 0, 0] }`（仅当手册 `spectral_sensitivity.csv` 含 `cyan_sensitive` 时允许配置；2026-12-22 起写的是比例：红感层来自绿感层的那一项有多少由第 4 层承担，在 0–1 之间，`pack` 换算成胶片包里的 lg H，D-54；2026-12-05 起不再有 `dir_kappa`、`dir_gamma`、`donor.kappa`），且静物 C-41 负片 `dyes = { split = "..." }` 自动启用修订 D-31 的有色成色剂色罩抵消拆分（胶片模型规格第 12.1 节）。

### 3.5 格式第 4 版向后兼容扩展：反转片三层锚点 `layer_shift`（2026-12-04 定，修订 D-39）

胶片包维持 `format = 4` 不升版，照第 3.3 节的先例加一个可选字段。反转片的 `[exposure]` 可以写：

```toml
[exposure]
illuminant = "D55"
log_h_ref = -0.624786                  # 绿层的锚点
layer_shift = [0.056382, 0, -0.036369] # [δ_R, δ_G, δ_B]：各层锚点相对 log_h_ref 的 lg H 平移，绿层写 0
```

- 第 k 层的锚点是 `log_h_ref + layer_shift[k]`，L1 的 `lgH_k = lg E_k + log_h_ref + δ_k − lg 0.18`（胶片模型规格第 4.4、21.1 节）。这只是曝光轴上的逐层平移，曲线形状、Dmin、Dmax 不变。
- `pack` 写出的 δ_G 恒为 0；引擎不要求，三个数都按锚点处理。
- 不写时是 `[0, 0, 0]`，就是修订前的单一锚点，旧的第 4 版反转片包照常读。
- 校验（`film_data.invalid`，键 `exposure.layer_shift`）：
  - 只有 `kind = "reversal"` 能写，彩色负片、黑白负片写了（哪怕全 0）都报错；
  - 三个数都是有限数，绝对值 ≤ 0.5 lg（7 款解出来最大 0.141，0.5 只防写错）；
  - 各层的锚点在这一层特性曲线的横轴范围里。
- 没有这个字段的旧引擎读到会按未知字段报错（`deny_unknown_fields`），不会悄悄按单一锚点渲染。胶片包和引擎都在仓库里，一起发布。移动端要随引擎更新，移动端代码不在本仓库。
- 前向中性补偿表、DIR 对角项拟合、颗粒标定都按三层锚点做（胶片模型规格第 21.1、24.2 节）。这些都在建表或 `pack` 时完成，渲染每帧没有额外开销；负片环节的 GPU 参数块多一行 `log_h_offset`（16 字节）。

## 4. 引擎怎么用

- `komo_core::film::FilmStock::from_toml(&str) -> Result<FilmStock, FilmDataError>`：解析并校验，错误说明是哪一项。校验：`format` 认得；`id` 合规；`kind` 和需要的字段一致（负片 `status-m`、必需 `dmin`、`[exposure]`、`[spatial]`、`[granularity]`；反转片 `status-a`、必需 `[exposure]`、`[spatial]`、`[granularity]`、可选 `dmin`；相纸 `status-a`、无 `dmin`/`[exposure]`/`[spatial]`/`[granularity]`；电影正片 `status-a`、可选 `dmin`、无 `[exposure]`/`[spatial]`/`[granularity]`）；光谱数组都是 81 个有限值；每条染料的最大值是 1（差 ≤ 10⁻⁹）；特性曲线至少 2 点、横坐标严格递增、密度有限；`log_h_ref` 在相机胶片特性曲线的范围里；反转片可选的 `layer_shift` 按第 3.5 节校验；`illuminant` 认得。
- 引擎不持有、不内嵌任何胶片数据；外壳把读出的全部胶片包交给 `FilmLibrary::new`（编号不能重复，至少一款负片、一款印放介质；支持经 `add_stocks` / `with_added_stocks` 动态增量加载，供 Web 按需拉取胶片包），`FilmLibrary::resolve(film, paper)` / `resolve_state(&EditState)` 允许 `film` 匹配负片、反转片或黑白负片；`FilmLibrary::trim_caches` 同步支持保留活跃的负片、相纸、反转片与黑白相纸缓存（D-38、D-39、D-41）。
- **建好的表只留在进程内**（`ModelCache`，胶片模型规格第 7.1 节），不提供落盘或跨会话缓存。原先给 Web 端 OPFS / IndexedDB 用的二进制模型缓存（`film::cache_io`）已于 2026-12-05 删去：单线程 WASM 冷建最慢一项（冷负片直接选底片直扫）在 M1 Pro 上约 183 ms，在切卷预算 ≤ 250 ms 内（D-42 补充五）。
- **黑白（阶段 3）**：`FilmLibrary` 按编辑状态解析：胶片是黑白负片时，印放介质取 `[print] bw_paper`（必须是 `bw_paper`，找不到或种类不对时用默认黑白相纸 `ilford-multigrade-v-rc` 并记进 `missing`），`[print] paper` 不看；胶片是彩色负片时只看 `paper`（必须是 `paper` 或 `print_film`），`bw_paper` 不看；反转片两个都不看。库里有黑白负片就至少要有一款黑白相纸。`trim_caches` 照样按“保留的胶片 + 保留的相纸”裁。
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
- 认不得的编号按参数错误处理，不悄悄换成 135（和认不得的键一样）。编号定了不改、不重用；第 6 版加了半格和 Super 16（第 5.4 节）。
- 画幅算“风格”：预设、复制粘贴参数都带上它（2026-11-25 项目所有者定）。旧预设没有 `frame`，套用后是 135，和 `halation`、`dir`、`grain` 的缺省做法一致。
- 任何负片或正片都能选任何画幅，没有 120 规格的胶片也不限制、不提示（同日项目所有者定，照 D-36）。
- **彩色正片兼容（阶段 2，D-39 方案 A）**：`EditState` 维持 `format = 4` 不升版。`[film] stock` 可填反转片内部编号；选中反转片时界面隐藏/禁用 `[print]` 区，而 `EditState.print` 原值原样保留，切回负片时无缝还原，旧附属文件与预设 100% 向前向后兼容。

### 5.3 编辑状态（格式第 5 版，阶段 3 黑白，2026-11-26 定，D-39）

```toml
format = 5

[film]
stock = "kodak-tri-x-400"
frame = "135"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
bw_filter = "none"            # 镜头滤镜："none"、"yellow"、"orange"、"red"、"green"，默认 "none"

[print]
paper = "kodak-portra-endura" # 彩色相纸 / 电影正片
bw_paper = "ilford-multigrade-v-rc"  # 黑白相纸，和 paper 分开存
bw_grade = 2.0                # 反差号数，[-1, 5]，-1 是 00 号，默认 2
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0
```

- 只加参数：读第 1–4 版时三项取默认值，不用写迁移代码（`edit/file.rs` 的规矩），其余照原样；测试加 `FORMAT_5_SAMPLE`，并逐版核对第 1–4 版的样本读进来以后原有参数一个不变。
- 认不得的 `bw_filter` 按参数错误处理（同 `frame`）；`bw_grade` 必须是有限数、在 [−1, 5] 里。
- 三项都只在用到时起作用、平时原样保留：选彩色胶片时 `bw_filter`、`bw_paper`、`bw_grade` 不动，选黑白负片时 `paper` 和青、品、黄滤色不动，切回去时各自的选择都在（D-39）。印放曝光 `exposure` 两边共用（含义一样：相对自动平衡的档数）。
- 三项都算“风格”：预设、复制粘贴参数都带上（同 `frame`）。旧预设没有它们，套用后取默认值。

### 5.4 编辑状态（格式第 6 版，半格、Super 16、场景光源，2026-11-25 定，SIM-03）

第 3 批（审计 v2 复核）。原先在分支上定为第 5 版，合并进 main 时第 5 版已给了阶段 3 黑白，顺延为第 6 版（D-41 第 4 条“版本接力、互不抢占”）；内容不变。

`[film] frame` 多两个编号，`[film]` 另加一个场景光源 `light`（字符串，含义见胶片模型规格第 4.5 节）：

```toml
format = 6

[film]
stock = "kodak-portra-400"
frame = "135"         # "super16"、"half"、"135"、"6x6"、"6x7"、"6x9"，默认 "135"
light = "matched"     # "matched"（匹配胶片）、"D55"、"D65"、"blackbody-3200"、"A"，默认 "matched"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
bw_filter = "none"

[print]
paper = "kodak-portra-endura"
bw_paper = "ilford-multigrade-v-rc"
bw_grade = 2.0
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0
```

- 只加参数：读第 1–5 版文件时 `light` 取 `"matched"`：以前渲染的就是按胶片的标定光源，画面不变。测试加 `FORMAT_6_SAMPLE`，第 5 版的样本改成迁移测试。
- 认不得的光源编号按参数错误处理，不悄悄换成匹配胶片。编号定了不改、不重用。
- 场景光源算“风格”：预设、复制粘贴参数都带上它（2026-11-25 项目所有者定）；照片的白平衡已按拍摄时校正，它只是“假装在哪种标准光下拍”。旧预设没有 `light`，套用后是匹配胶片。
- 对所有相机胶片都起作用：彩色负片、彩色正片偏色，黑白负片不偏色、按光谱改变各颜色的明暗（胶片模型规格第 4.5、22.2 节）。

### 5.5 编辑状态（格式第 7 版，成片质量升级 Phase 1，2026-11-26 定，D-41）

第 7 版在字段结构上与第 6 版完全一致，仅扩展 `[print] paper` 的合法取值语义与默认相纸（遵循 `edit/file.rs`“改含义/默认值亦升版”的规矩，防止旧程序读到内置直扫编号后误报缺失胶片包）：

```toml
format = 7

[film]
stock = "kodak-portra-400"
frame = "135"
light = "matched"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
bw_filter = "none"

[print]
paper = "kodak-supra-endura"  # 彩色相纸、电影正片，或内置底片直扫 "direct-scan-standard" / "direct-scan-soft"
bw_paper = "ilford-multigrade-v-rc"
bw_grade = 2.0
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0
```

- **默认相纸修订（修订 D-34）**：`EditState::default()` 与 `FilmLibrary::DEFAULT_PAPER` 均更新为 `"kodak-supra-endura"`（匹配当时默认负片 `kodak-portra-400` 的推荐相纸；第 17 版改为 `"kodak-portra-endura"`，第 5.13 节）。
- **内置底片直扫编号**：`[print] paper` 新增识别两个引擎内置编号 `"direct-scan-standard"`（标准）与 `"direct-scan-soft"`（柔顺）（胶片模型规格第 23 节）；`FilmLibrary::resolve` 在彩色负片搭配这两个编号时不记入 `missing`，并直接构建 `PrintOutput::DirectNegScan` 模型。
- **既有附属文件严格保留原值**：读取第 1–6 版 `.komo` 文件时，文件中显式写明的 `[print] paper`（例如旧默认 `"kodak-portra-endura"` 或 `"kodak-endura-premier"`）原样保留、绝不自动改写（第 17 版起有一个例外：相纸正好等于这卷旧推荐的换成新推荐，第 5.13 节）；桌面端打开无附属文件的新照片时，切换彩色负片自动跟随 `recommended_paper`，用户一旦手动点击任意相纸、电影正片或底片直扫即锁定当前印放介质，直到点击「全部复位」恢复自动跟随。

### 5.6 编辑状态（格式第 8 版，成片质量升级 Phase 3：相纸表面质感，2026-11-27 定，D-28 / D-41）

`[print]` 新增实体反射相纸表面质感 `surface`（`film::PrintSurface`，胶片模型规格第 25.2 节），同时适用于彩色反射相纸（`StockKind::Paper`）与黑白反射相纸（`StockKind::BwPaper`）：

```toml
format = 8

[film]
stock = "kodak-portra-400"
frame = "135"
light = "matched"
exposure = 0.0
halation = 1.0
dir = 1.0
grain = 1.0
bw_filter = "none"

[print]
paper = "kodak-supra-endura"
bw_paper = "ilford-multigrade-v-rc"
bw_grade = 2.0
surface = "clean"             # "clean"（默认，纯净）、"glossy"（光泽）、"lustre"（绒面）、"matte"（哑光）
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0
```

- **向后兼容**：只加参数，读取第 1–7 版 `.komo` 文件与旧预设时缺省 `surface` 自动取 `"clean"`（没有反光），既有相纸渲染与金样图逐位不变；测试加 `FORMAT_8_SAMPLE`，v1–v7 全部保留无损自动迁移单测。
- **严格校验**：认不得的 `surface` 字符串按 `FileError::Params` 报错，不静默回退；编号定了不改、不重用。
- **介质无关保留**：选中电影正片（`VISION 2383`）、底片直扫（`direct-scan-*`）或彩色正片（反转片）时，`surface` 不生效但原值原样保留，切回反射相纸时无缝还原；桌面界面在非反射相纸时自动隐藏纸面胶囊切换器。
- **风格语义**：纸面算“风格”，预设与剪贴板拷贝/粘贴参数均携带 `print.surface`。
- **2026-12-23 简化（D-28 补充五）**：三档实体纸面只剩一个反光数值，纸白不再压暗；纸面改为渲染参数，不进查找表和模型缓存。四个编号、默认值和文件格式都不变，格式不升版；存了 `glossy`、`lustre`、`matte` 的旧文件照读，画面会略亮（平均 ΔE00 约 0.3 / 0.7 / 1.1）。

### 5.7 编辑状态（格式第 9 版，基础调参，2026-11-30 定，D-43）

`[film]` 加入片前的色温 `temperature`、色调 `tint`，去掉场景光源 `light`（胶片模型规格第 4.5 节，已删除）和 `dir`（DIR 恒按标称 1.0 运行，第 19.3 节），光晕 `halation` 改 0–100 刻度（默认 25，第 19.2 节）；新开 `[tone]` 节放反差、高光、阴影、色彩、色彩深度（胶片模型规格第 27 节）：

```toml
format = 9
app = "0.1.0"

[film]
stock = "kodak-portra-400"
frame = "135"
exposure = 0.5
temperature = 0.0
tint = 0.0
halation = 25.0
grain = 1.0
bw_filter = "none"

[print]
paper = "kodak-supra-endura"
bw_paper = "ilford-multigrade-v-rc"
bw_grade = 2.0
surface = "clean"
exposure = 0.0
cyan = 0.0
magenta = 0.0
yellow = 0.0

[tone]
contrast = 0.0
highlights = 0.0
shadows = 0.0
saturation = 0.0
color_depth = 0.0
```

**参数清单与校验边界**（桌面、Web、移动端共用 `edit::param`）：

| 节 | 字段名 | 引擎常量边界 | 界面滑块范围 | 步长 / 步进 | 默认值 | 变更说明 |
|---|---|---|---|---|---|---|
| `[film]` | `exposure: f64` | `±EXPOSURE_LIMIT`（`±20.0`） | `−5.00 ~ +5.00` | `0.01 / 0.10` | `0.0` | 不变 |
| `[film]` | `temperature: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `tint: f64` | `±WB_LIMIT`（`±200.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[film]` | `halation: f64` | `[0.0, HALATION_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `25.0` | **刻度重定 & 算法升级** |
| `[film]` | `grain: f64` | `[0.0, EFFECT_LIMIT]`（`[0.0, 5.0]`，常量名不变） | `0.00 ~ 2.00` | `0.05 / 0.10` | `1.0` | 数值不变；界面元规格 `EFFECT` 改名 **`GRAIN`**（只剩颗粒用它） |
| `[film]` | ~~`light`~~ / ~~`dir`~~ | — | — | — | — | **移除**（`dir` 后台恒定 `1.0`） |
| `[tone]` | `contrast: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `highlights: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `shadows: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `saturation: f64` | `±TONE_LIMIT`（`±100.0`） | `−100 ~ +100` | `1 / 5` | `0.0` | **新增** |
| `[tone]` | `color_depth: f64` | `[0.0, COLOR_DEPTH_LIMIT]`（`[0.0, 100.0]`） | `0 ~ 100` | `1 / 5` | `0.0` | **新增** |
| `[print]` | `exposure / cyan / magenta / yellow / bw_grade / surface` | 不变 | 不变 | 不变 | 不变 | 维持现状 |

- 数值均须通过 `EditState::validate()` 检查有限性与区间，非法时返回稳定错误码 `"edit.invalid_param"`（兼容 D-38 移动端本地化）。
- 界面元规格（`edit::param`）：新增 `WB`（`−100..=100`）、`TONE`（`−100..=100`）、`COLOR_DEPTH`（`0..=100`）、`HALATION`（`0..=100`，默认 `25.0`）；`EFFECT` 改名 `GRAIN`（`0.00..=2.00`，只剩颗粒用；引擎常量 `EFFECT_LIMIT` 不变）。
- **`migrate_8_to_9(&mut table)` 迁移规则（对 `format < 9` 执行）**：
  1. 在 `[film]` 表中若存在旧键 `light` 或 `dir`，静默移除（避免 `deny_unknown_fields` 报错，实现 v1–v8 `.komo` 与预设文件无痛打开）；
  2. 在 `[film]` 表中若存在旧版 `halation`（v3–v8 倍率制浮点数，原范围 `[0.0, 5.0]`、默认 `1.0`），校验其为有限非负数（`<= 5.0`）后按 `(old * 25.0).clamp(0.0, 100.0)` 换算为新版 `0–100` 刻度（旧 `0.0 → 0.0`、旧默认 `1.0 → 25.0`、旧上限 `2.0 → 50.0`）；若原文件缺失 `halation`（v1–v2）则由 `Film::default()` 自动赋 `25.0`；
  3. 缺失的 `temperature`、`tint` 与整个 `[tone]` 节自动取 `0.0` 默认值；
  4. 读 `format = 9` 文件时仍严格执行 `#[serde(deny_unknown_fields)]`，拒绝 `light` / `dir` 等已废弃键。
- 测试加 `FORMAT_9_SAMPLE`（和写出的文本逐字比对），v1–v8 的历史样本（含 `light`、`dir` 与旧倍率 `halation`）都要无损迁移到第 9 版。
- **原值保留**：对当前胶片不起作用的参数（黑白负片的色温、色调、反差、色彩、色彩深度；反转片的印放参数）原值始终保留不清空，切回时无损还原（胶片模型规格第 27 节的生效矩阵）。
- **风格语义**：新参数都算“风格”：应用预设与剪贴板粘贴完整套用 `temperature`、`tint`、`halation`、`grain`、`tone.*` 与 `print.*`，仍只把 `film.exposure` 当作每张照片的独立保留项（「包含负片曝光」勾选时才覆盖，D-37）。「全部复位」把新增 7 项归零、`halation` 归 `25`、`grain` 归 `1.0`，保留测光基准曝光。
- **胶片包**：`FilmStock` 维持 `format = 4`，34 份胶片包零改动（新光晕直接读已有的 `halation_weight` 与 `halation_radius_um`）。
- **Web 配方链接**（D-42 补充四）：URL Hash 配方按 `v` 区分新旧，`v: 1` 的旧链接按上面同样的规则换算（丢 `l`、`d`，`h × 25` 夹到 `[0, 100]`，没有 `h` 时取 `25`），新链接写 `v: 2`（`docs/web-plan.md`）。

### 5.8 编辑状态（格式第 10 版，胶片边框，2026-12-07 定）

新开 `[border]` 节（规格见 `docs/specs/border.md` v1），统一控制桌面端、Web 端与移动端共享的线性 Rec.2020 外扩物理胶片边框（保留 100% 原图构图不裁切，全胶片/印放路径自由搭配）：

```toml
format = 10
app = "0.1.0"

# [film]、[print]、[tone] 同第 9 版

[border]
style = "none"                # "none"（无）| "strip_135"（135 齿孔片边）| "strip_120"（120 中画幅片边）| "strip_super16"（Super 16 单排齿孔）| "carrier"（手锉片夹）| "paper"（相纸留白）| "slide"（幻灯片框）
width = 1.0                   # [0.5, 2.0]，步长 0.05，仅 carrier / paper / slide 生效
paper_tone = "warm_white"     # "warm_white"（暖白）| "white"（纯白）| "black"（暗房黑），仅 paper 生效
inner_black = true            # 仅 paper 生效：是否在照片与相纸之间保留手工锉边黑框
```

- **界面元规格（`edit::param`）**：新增 `BORDER_WIDTH`（`0.50..=2.00`，默认 `1.00`，步长 `0.05`，步进 `0.10`，无符号 2 位小数）；引擎校验常数 `BORDER_WIDTH_MIN = 0.5`、`BORDER_WIDTH_MAX = 2.0`、`DEFAULT_BORDER_WIDTH = 1.0`。
- **向后兼容**：只增新节，读取 v1–v9 的 `.komo` 与预设文件时缺省 `[border]` 自动取 `Border::default()`（`style = "none"`），与旧版渲染输出逐位一致；所有 32 份既有金样图不受影响。
- **确定性指纹不进存档**：帧号、DX 条码与手锉毛边由照片像素指纹（`border::photo_fingerprint_u8`）全自动确定性生成，不在 `[border]` 暴露手动种子字段。
- **风格语义**：`[border]` 全部字段属于“风格”，预设、剪贴板拷贝/粘贴、`.komo` 附属文件与 Web URL Hash 配方（升至 `v: 3`，兼容 `v: 1` / `v: 2`）均完整携带；左侧 31 槽胶片/相纸缩略图强制 `style = "none"`。

### 5.9 编辑状态（格式第 11 版，照片级自动测光基准，2026-12-08 定，D-36 补充四）

`[film]` 新增照片级自动测光基准 `base_exposure`（默认 `0.0`，范围 `±EXPOSURE_LIMIT`），使新照片打开后自动测光结果在用户界面上归零为 `exposure = 0.00`，送入引擎与原图对比的总曝光为 `base_exposure + exposure`：
- **向后兼容**：读取 v1–v10 的 `.komo` 与预设文件时缺省 `base_exposure` 自动取 `0.0`，既有画面逐位不变；
- **风格语义**：`base_exposure` 属于单张照片的测光基准，持久化存于 `.komo` 附属文件；拷贝参数、预设与跨图粘贴时剥离/保留目标照片自身的 `base_exposure`。

### 5.10 编辑状态（格式第 12 版，四通道色调曲线，2026-12-13 定）

新开 `[curve]` 节（规格见 `docs/specs/film-model.md` 第 27.4 节），在感知域（精确 sRGB 传递函数 `[0, 1]`，与实时直方图横轴 1:1 对齐）提供 `RGB` 主曲线与 `R / G / B` 分通道 Fritsch–Carlson 单调三次样条：

```toml
format = 12
app = "0.2.0"

# [film]、[print]、[tone]、[border] 同第 11 版

[curve]
rgb = [[0.0, 0.0], [1.0, 1.0]]
r = [[0.0, 0.0], [1.0, 1.0]]
g = [[0.0, 0.0], [1.0, 1.0]]
b = [[0.0, 0.0], [1.0, 1.0]]
```

- **校验约束**：每条通道控制点数 `∈ [2, 16]`（`CURVE_MAX_POINTS = 16`），坐标有限且 `x, y ∈ [0, 1]`，横坐标严格递增；不合法时返回稳定错误码 `"edit.invalid_param"`。
- **向后兼容与恒等旁路**：读取 v1–v11 的 `.komo` 与旧预设文件时缺省 `[curve]` 自动取四条恒等直线 `[[0.0, 0.0], [1.0, 1.0]]`；四通道全为恒等直线时引擎完全旁路，32 份既有金样图逐位不变。
- **黑白原值保留**：黑白负片仅执行 `curve.rgb` 主曲线，强制 `R = G = B` 逐位灰阶；`curve.r` / `g` / `b` 原值完整保留，切回彩色胶片时无损恢复。
- **风格语义**：`[curve]` 全部四通道属于“风格”，剪贴板拷贝/粘贴、`.komo` 附属文件与撤销/重做均完整携带；拖动控制点 100% 命中 `NegativeStage` 负片缓存。

### 5.11 编辑状态（格式第 13 版，无损构图 EDIT-01，2026-12-13 定，D-46）

新开 `[composition]` 节（规格见 `docs/specs/composition.md` v1），以转正原片归一化坐标无损表达裁剪窗口、自由/固定比例、水平镜像、90° 旋转与 ±45° 水平校正：

```toml
format = 13
app = "0.2.0"

# [film]、[print]、[tone]、[curve]、[border] 同第 12 版

[composition]
crop = [0.0, 0.0, 1.0, 1.0]    # [left, top, right, bottom]，0 ≤ left < right ≤ 1，0 ≤ top < bottom ≤ 1
mirror_x = false                # 先沿原片窗口左右镜像
quarter_turns = 0               # 再顺时针旋转 0..=3 个 90°
straighten_degrees = 0.0        # 当前画面顺时针水平校正 [-45.0, +45.0]（度）
# aspect = [3, 2]               # 可选目标输出宽高比 [w, h]（w > 0, h > 0）；缺省为自由裁剪
```

- **校验约束**：`crop` 四数必须有限且满足 `0.0 ≤ l < r ≤ 1.0`、`0.0 ≤ t < b ≤ 1.0`；`quarter_turns <= 3`；`straighten_degrees` 有限且在 `[-45.0, 45.0]`；`aspect` 若存在须满足 `w > 0 && h > 0`；不合法时返回稳定错误码 `"edit.invalid_param"`。若合法构图在极小尺寸上取整后输出不足 1 px，渲染层安全回落至完整原图。
- **向后兼容与零回归**：只增新节，读取 v1–v12 的 `.komo` 与旧预设文件时缺省 `[composition]` 自动取默认值（完整原图，不镜像、不旋转、0° 校正、自由比例），渲染引擎完全旁路，既有 32 份金样图逐位不变；遇 `format > 13` 返回 `FileError::NewerFormat` 严禁覆盖。
- **界面元规格（`edit::param`）**：新增 `STRAIGHTEN`（`-45.0..=45.0`，默认 `0.0`，步长 `0.1`，步进 `1.0`，带符号 1 位小数）。
- **照片级语义（与 `base_exposure` 一致）**：`[composition]` 属于单张照片的构图状态，持久化存于 `.komo` 附属文件；跨照片拷贝/粘贴风格默认剥离/保留目标照片自身的构图；切换胶片、相纸、画幅与边框绝不重置构图；构图复位仅重置 `[composition]` 保留其他全部调色参数；左侧 31 槽胶片缩略图保持默认构图。

### 5.12 编辑状态（格式第 16 版，成片域双尺度结构颗粒并移除物理画幅 `Frame`，2026-12-20 定，D-50）

（注：格式第 14 版新增 `[date_stamp]`，见 `docs/specs/date-stamp.md`；第 15 版新增顶层 `vignette`，见 `docs/specs/vignette.md`。）

第 16 版移除 `[film] frame` 与 `[film] grain`，新开独立节 `[grain]`（规格见 `docs/specs/film-model.md` 第 19.1、19.4 节），胶片包 `data/films/*.toml` 维持 `format = 4` 不变：

```toml
format = 16
app = "0.2.0"
vignette = "off"

[film]
stock = "kodak-portra-400"
base_exposure = 0.0
exposure = 0.0
temperature = 0.0
tint = 0.0
halation = 25.0
bw_filter = "none"

# [print]、[tone]、[curve]、[border]、[composition]、[date_stamp] 同第 15 版

[grain]
roughness = "weak"   # "off" | "weak"（默认）| "medium" | "strong"
size = "small"       # "small"（默认）| "medium" | "large"
```

- **向后兼容（`migrate_15_to_16`）**：读取 `format = 1..=15` 旧配方时静默移除 `[film] frame` 与 `[film] grain`，新颗粒直接取默认值 `roughness = "weak"`、`size = "small"`（不报错）；读取 `format = 16` 时 `#[serde(deny_unknown_fields)]` 严格拒绝已废弃的 `film.frame`、`film.grain` 与未知枚举值。遇 `format > 16` 返回 `FileError::NewerFormat` 严禁覆盖。
- **风格语义**：`[grain]` 属于“风格”，预设、剪贴板拷贝/粘贴、`.komo` 附属文件与 Web 配方分享链接均完整携带；因独立于 `[film]`，切换粗糙度或尺寸 100% 命中 `NegativeStage` 缓存；左侧胶片缩略图强制 `roughness = "off"`。
- **界面元规格**：移除 `edit::param::GRAIN` 数值滑块元规格。

### 5.13 编辑状态（格式第 17 版，推荐相纸重定，2026-12-22 定，D-54）

键和第 16 版完全一样，变的是默认值和迁移：

- **默认相纸**：`EditState::default()` 与 `FilmLibrary::DEFAULT_PAPER` 改成 `"kodak-portra-endura"`，和默认负片 Portra 400 的推荐一致。各卷的新推荐见第 3.3 节。
- **迁移（`migrate_16_to_17`）**：读第 1–16 版时，在型号归一（`canonical_stock_id`，D-53）之后做一次：

  | 胶片 | 旧推荐（相纸等于它就换） | 换成 |
  |---|---|---|
  | Portra 160 / 400 | `kodak-supra-endura` | `kodak-portra-endura` |
  | Ektar 100、Gold 200、UltraMax 400、Pro Image 100 | `kodak-endura-premier` | `kodak-supra-endura` |
  | Pro 400H | `kodak-supra-endura` | `fujicolor-ever-beauty-type-ii` |
  | Pro 160C、Superia X-TRA 400 | `kodak-endura-premier` | `fujicolor-ever-beauty-type-ii` |
  | 三款电影负片 | — | 不变（VISION 2383） |
  | 反转片、黑白负片、认不得的编号 | `kodak-supra-endura`（旧的库默认） | `kodak-portra-endura` |

  其他情况原样保留，包括底片直扫、VISION 2383 和手选的其他相纸。对照表写死当时的编号，以后推荐再变也不改它。
- **为什么要迁移**：不换的话，旧照片会用“新负片 + 旧相纸”，又硬又浓。桌面和 Web 都按“相纸是否等于推荐”判断有没有锁定，所以迁移后的照片仍显示为自动跟随。两端共用 `edit::from_toml`，外壳不用各写一份。
- **分不清的一种情况**：用户亲手选过、又恰好等于旧推荐的，也会被换。它在界面上本来就显示为未锁定。
- 不管迁不迁移，旧照片重新打开颜色都会变（引擎换了，符合需求“按新版渲染”）；已导出的文件不受影响。胶片包格式仍是第 4 版。
- 遇 `format > 17` 返回 `FileError::NewerFormat`，不覆盖。

### 5.14 编辑状态（格式第 18 版，颗粒只留一个参数，2026-12-23 定，D-56）

`[grain]` 去掉 `size`，只剩档位。别的键和默认值不变，胶片包仍是第 4 版：

```toml
format = 18

[grain]
roughness = "weak"   # "off" | "weak"（默认）| "medium" | "strong"
```

- **含义**：把底片多放大几倍（弱 1、中 √2、强 2）。当时弱就是这款胶卷的现实颗粒，每卷不同；D-58 起所有胶片同一套（`film-model.md` 第 19.4 节）。
- **迁移（`migrate_17_to_18`）**：第 16、17 版保留 `roughness`，丢掉 `size`；第 1–15 版没有 `[grain]` 或已由 `migrate_15_to_16` 清掉旧字段，取默认“弱”。都不报错。
- 第 18 版的文件里出现 `size` 按未知字段拒绝。遇 `format > 18` 返回 `FileError::NewerFormat`，不覆盖。
- 旧照片重新打开颗粒会变（引擎换了，符合需求“按新版渲染”）；已导出的文件不受影响。
- 风格语义不变：预设、复制粘贴、附属文件和 Web 分享链接都带着它；左侧缩略图强制 `off`。
- 档位的放大倍数由第 19 版改过，见第 5.15 节。

### 5.15 编辑状态（格式第 19 版，颗粒三档上移一级，2026-12-25 定，D-57）

键和默认值都不变，变的是三档的意思：

```toml
format = 19

[grain]
roughness = "weak"   # "off" | "weak"（默认）| "medium" | "strong"
```

- **含义**：弱、中、强把底片多放大 √2、2、2√2 倍（第 18 版是 1、√2、2）。放大 1 倍没有对应的档（`film-model.md` 第 19.4.1 节）。
- **迁移（`migrate_18_to_19`）**：第 16–18 版的 `medium` 改成 `weak`，`strong` 改成 `medium`，和第 18 版的放大倍数相同，照片的颗粒不变；`weak` 没有对应的档，仍是 `weak`，会重三分之一；`off` 不变。第 1–15 版没有 `[grain]`，取默认“弱”。
- **强弱和影调（2026-12-25，D-58）**：所有胶片同一套，不再按每卷的 `[granularity]` 算。键、档位和放大倍数都没变，所以不升版；旧照片重新打开颗粒会变（引擎换了，符合需求“按新版渲染”）。
- 遇 `format > 19` 返回 `FileError::NewerFormat`，不覆盖。

## 6. 放在哪

- **仓库**：`data/films/`（`stocks.toml` 和生成的胶片包）。和 `data/datasheets/` 一样保留所有权利，不随代码的 GPL 授权（D-27），`data/films/README.md` 写明。
- **桌面版**：打包时把胶片包放进程序的资源目录（macOS 是程序包的 `Contents/Resources/films/`，Windows、Linux 是程序目录下的 `films/`），只读；开发时（`cargo run`）读仓库的 `data/films/`（按这个顺序找，用第一个存在的目录）。启动时扫一遍目录（除了 `stocks.toml` 的 `.toml` 都当胶片包读，读不了的记日志后跳过），按 `id` 建索引。只读程序目录不违反 AGENTS.md 底线 4（那一条管的是写）。数据文件和 GPL 的程序分开存放、分发，M6 打包时核对（D-27）。
- **iOS 版**：外壳把胶片包（可以压缩）放进 App，运行时读成同样的文本交给引擎；公开仓库里有的胶片包不加密（2026-11-26 改，D-38 补充）。在移动端仓库里做，本仓库只保证引擎收的是文本、不内嵌数据。

## 7. 放弃的方案

- **只放手册的原始读数，引擎自己补齐、拆分**：拆分的优化结果可能随平台差最后几位，各平台的金样图就对不齐；引擎也要多一套优化代码。
- **胶片包里放算好的染料量曲线、甚至整张表**：引擎更简单，但胶片包里就不再是“手册的数据”，出处说不清；建表的算法分到工具和引擎两处，违反“每个环节一份实现”。
- **二进制格式**：几十 KB 的文本读起来不慢，能直接看、能 diff；iOS 要加密的话，加密的是整个文件，和格式无关。
- **编进引擎（`include_bytes!`）**：iOS 版的胶片包就没法单独加密、单独更新（需求第 8 节）。
