# 第三层校验（整条链路）

需求第 8 节的第三层校验：用胶片包（`data/films/`）建引擎的模型，看整条链路的灰阶和颜色。

- `chain.toml`：结果，由开发工具生成，不要手改：
  ```sh
  cargo run -p spektrum-digitize -- chain-check data/films data/validation
  ```
  `cargo test` 会核对它是最新的。改了胶片包、引擎的模型或检查以后重新生成。做法和阈值的依据见 `crates/spektrum-digitize/src/chain/`，结果的解读见胶片模型规格第 18 节。
- `cie/`：CIE 公开的色样光谱反射率（辐亮度因数），原样下载，没有改动：

  | 文件 | 内容 | 出处 |
  |---|---|---|
  | `CIE_srf_cri.csv`（SHA-256 f461dece…e05c0ad） | 显色指数的 14 块测试色样，360–830 nm，每 5 nm | CIE 1995, Spectral radiance factors of 14 test samples for the CIE colour rendering index calculation, International Commission on Illumination (CIE), Vienna, AT, DOI: 10.25039/CIE.DS.wuiuu9cz |
  | `CIE_srf_cfi_1nm.csv`（SHA-256 32327de8…5742db63） | 颜色保真指数的 99 块色样（皮肤、植物、织物、颜料等真实材料），380–780 nm，每 1 nm | CIE 2017, Spectral radiance factors of 99 test samples for the CIE colour fidelity index calculation, 1nm wavelength steps, International Commission on Illumination (CIE), Vienna, AT, DOI: 10.25039/CIE.DS.8svs5rqd |

  两个 `_metadata_v2.json` 是 CIE 给的元数据（出处、校验和、许可）。2026-11-23 经项目所有者同意从 files.cie.co.at 下载，校验和和元数据一致。

  **许可：Creative Commons Attribution-ShareAlike 4.0 International（CC BY-SA 4.0）**，https://creativecommons.org/licenses/by-sa/4.0/ 。按 CIE 给的引用格式署名（上表），照决定记录 D-25 的做法使用。这些数据只用于开发时的校验，不编进程序，也不随代码的 GPL 授权。
