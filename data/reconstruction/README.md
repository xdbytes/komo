# 光谱重建统计校正的训练数据

- 用途：胶片模型规格 `docs/specs/film-model.md` 第 4.6 节、决定记录 D-45。引擎（`spektrum-core` 的 `film::residual`）里的对数残差光谱场用这份数据拟合；引擎只带拟合出的系数（`crates/spektrum-core/src/film/residual_field.bin`），不带这份数据。
- 测试 `residual_field_matches_training_data` 每次从 `training.csv` 重新拟合，核对仓库里的系数和数据对得上。改了数据或拟合做法以后，重新生成系数（同金样图，要显式运行）：

  ```sh
  cargo test -p spektrum-core --release --lib -- --ignored update_residual_field
  ```

  系数是模型的一部分（D-22），改了就是改输出，金样图和 `data/validation/chain.toml` 要跟着重新生成。

## 文件

| 文件 | 内容 |
|---|---|
| `training.csv` | 1688 条反射率（USGS 1588 条、NIST 100 条）。表头 `id,source,category,instrument,380,…,780`；值是 380–780 nm 每 5 nm 的反射率，裁到 [0, 1]，6 位小数。SHA-256 `d617ab6e8fd00ae89c106812ad1801ea2e164807e6af2f344efb08a04c7bb89b` |
| `prep_training.py` | 由下载的原始数据生成 `training.csv`，只用标准库，输出逐字节相同 |

`category` 是 USGS 的章节字母，或者 `skin`（NIST 100 人）：

| 字母 | 章节 | 条数 |
|---|---|---|
| A | 人造材料 | 275 |
| C | 涂层 | 12 |
| L | 液体 | 23 |
| M | 矿物 | 759 |
| O | 有机物 | 140 |
| S | 土壤与混合物 | 145 |
| V | 植被 | 234 |
| `skin` | NIST 皮肤 | 100 |

拟合时皮肤占总权重的 20%（D-45）。

## 来源和许可

1. **USGS Spectral Library Version 7（splib07a）**
   - 引用：Kokaly, R.F., Clark, R.N., Swayze, G.A., Livo, K.E., Hoefen, T.M., Pearson, N.C., Wise, R.A., Benzel, W.M., Lowers, H.A., Driscoll, R.L., and Klein, A.J., 2017, USGS Spectral Library Version 7 Data: U.S. Geological Survey data release, https://doi.org/10.5066/F7RR1WDJ 。配套报告是 USGS Data Series 1035（https://doi.org/10.3133/ds1035）。
   - 用到的文件：数据发布 ASCII 子项里的 `ASCIIdata_splib07a.zip`，2026-12-03 下载。
     - 大小 21,812,828 字节。
     - MD5 `bfe74068d85811e52e5e07d017720a17`，和 ScienceBase 上列的一致。
     - SHA-256 `d232645740869a82aafcad5839448c50b1dc72965ce042d1374f29b7a798a91c`。
   - 许可：数据发布页写的是 CC0 1.0。元数据的使用条款另有三点：
     - 改动数据的人要说明改了什么，见下面的“整理”；
     - 不得歪曲数据，不得暗示改动经过 USGS 认可；
     - 希望在衍生产品里注明 USGS。

     本项目照此注明。这里的整理和用法没有经过 USGS 审查或认可。
2. **NIST 人体皮肤反射率参考数据集**
   - 引用：Cooksey, C.C., Allen, D.W., and Tsai, B.K., 2017, Reference Data Set of Human Skin Reflectance, Journal of Research of the National Institute of Standards and Technology 122, 26, https://doi.org/10.6028/jres.122.026 。数据集 DOI：https://doi.org/10.18434/M38597 。
   - 用到的文件：opendata.nist.gov 上的 `1832_Data_JResNIST_skinrefl v3.txt`，2026-12-03 下载。
     - 大小 2,119,696 字节。
     - SHA-256 `ce9aac735d9d83b4b874b98d45f1ebda682cdc0e652f804efe00ab2fce0c25d9`。
   - 许可：美国联邦政府的作品，在美国属于公有领域（NIST 开放数据许可），要求注明出处。

两份数据都允许由它们拟合出的系数随闭源移动版分发（AGENTS.md 底线 3）。原始下载包不进仓库。

## 整理（`prep_training.py`）

- USGS 只取实验室和野外光谱仪测的绝对反射率，即文件名为 `_BECK*_AREF`、`_ASDFR*_AREF`、`_ASDHR*_AREF`、`_ASDNG*_AREF` 的。不要的有四类：
  - Nicolet（只测红外）；
  - AVIRIS 机载谱（`RTGC`，带大气残差）；
  - 透射率（`TRAN`）；
  - `errorbars/`。
- 同一块样品被几台仪器测过时，只留一条，优先级 BECK > ASDFR > ASDNG > ASDHR。
- 380–780 nm 附近的删除值（−1.23e34）：
  - 两侧都有有效点、缺口不超过 20 nm、最多两段的，线性补上。共 192 条，大多是野外谱在 760 nm 氧气吸收带的缺口。
  - 开头就缺、缺口太宽、零碎多段的，整条不要，共 39 条。
- 剔除两类：
  - 不是实测的派生谱 `LawnGrass_GDS91b_*`：同一条草地谱人为平移波长、加常数的变体，5 条；
  - 最大反射率超过 1.05 的低温有机物（定标可疑），2 条。
- NIST：100 位受试者，每人取三次测量的平均（`Average` 列）。
- 重采样到 380–780 nm 每 5 nm：
  - 每个网格点取 ±5 nm 内的原始点按三角权重平均，等效半高宽 5 nm；
  - 窗口里不足 2 个点时，用两侧最近的点线性插值，两点相距不超过 20 nm；
  - 不外推。
- 负值裁到 0、超过 1 的裁到 1；超过 1 的只有 1 条，最大 1.016。
- 结果：2457 个 USGS 光谱文件，留下 1588 条。

重新生成。下载的数据只当数据读，放在单独的目录里：

```sh
python3 -I data/reconstruction/prep_training.py <解压后的 ASCIIdata_splib07a 目录> "<NIST 文件>" data/reconstruction/training.csv
shasum -a 256 data/reconstruction/training.csv
```

覆盖面的不足（高彩度样本少，没有印刷品和果蔬，NIST 以浅肤色为主）见规格第 4.6 节。
