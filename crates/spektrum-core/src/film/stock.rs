//! 胶片包：一款胶片或相纸的数据（`docs/specs/film-data.md`，D-32）。
//!
//! 引擎不读文件、不内嵌数据：外壳把胶片包的文本交给 [`FilmStock::from_toml`]，这里解析并校验
//! （film-data.md 第 4 节），错误说明是哪一项。

use std::fmt;

use serde::{Deserialize, Serialize};

use super::spectral::{self, COUNT, Spectrum};
use crate::densitometry::{self, Response};

/// 引擎认得的最新胶片包格式版本（film-data.md 第 3–3.4 节），`spektrum-digitize pack` 写这一版。
pub const FORMAT: i64 = 4;
/// 引擎还认得的最旧的格式版本。第 4 版起 `spatial.dir_matrix` 乘的是归一化释放量 `r = c / c_max`，第 2/3 版
/// 乘的是染料量 `c`：旧数按新含义读，DIR 只剩 25%–61%，又不报错，所以不再读第 2/3 版，要用
/// `spektrum-digitize pack` 重新生成（film-data.md 第 3.4 节，2026-11-27 项目所有者定）。
pub const OLDEST_FORMAT: i64 = 4;
/// 黑白相纸每条号数曲线必须能达到的密度（纸基以上）：中灰 −lg 0.18（胶片模型规格第 22.7 节）。
const BW_PAPER_MIDDLE_DENSITY: f64 = 0.744_727_494_896_693_9;

/// 峰值归一的染料曲线，最大值离 1 允许的差（film-data.md 第 4 节）。
const DYE_PEAK_TOLERANCE: f64 = 1e-9;

/// 胶片、反转片、相纸还是电影正片。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockKind {
    /// 彩色负片。
    Negative,
    /// 彩色正片（反转片，直扫透射，D-39）。
    Reversal,
    /// 彩色相纸（反射）。
    Paper,
    /// 电影正片（透射，例如 Kodak VISION 2383，M5）。
    PrintFilm,
    /// 黑白负片（阶段 3，胶片模型规格第 22 节）。
    BwNegative,
    /// 黑白可变反差相纸（阶段 3，第 22.7 节）。
    BwPaper,
}

impl StockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Negative => "negative",
            Self::Reversal => "reversal",
            Self::Paper => "paper",
            Self::PrintFilm => "print_film",
            Self::BwNegative => "bw_negative",
            Self::BwPaper => "bw_paper",
        }
    }

    /// 是否为相机拍摄胶片（彩色负片、彩色正片/反转片或黑白负片）。
    pub fn is_camera_film(self) -> bool {
        matches!(self, Self::Negative | Self::Reversal | Self::BwNegative)
    }

    /// 是否为黑白负片（第 22 节）。
    pub fn is_bw_negative(self) -> bool {
        matches!(self, Self::BwNegative)
    }

    /// 是否为黑白相纸（第 22.7 节）。
    pub fn is_bw_paper(self) -> bool {
        matches!(self, Self::BwPaper)
    }

    /// 是否为彩色正片（反转片，冲洗后直接透射扫描，无相纸印放阶段，D-39）。
    pub fn is_reversal(self) -> bool {
        matches!(self, Self::Reversal)
    }

    /// 是否为彩色印放介质（反射相纸或透射电影正片，界面允许与任意彩色负片自由搭配，D-36）。
    /// 黑白相纸不算（只配黑白负片，见 [`StockKind::is_bw_paper`]）。
    pub fn is_print_media(self) -> bool {
        matches!(self, Self::Paper | Self::PrintFilm)
    }
}

/// 负片的标定光源（胶片模型规格第 4.4 节，D-28）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Illuminant {
    /// CIE D55：日光型胶片。
    D55,
    /// 3200 K 黑体：以后的灯光型（M5）。
    Blackbody3200,
}

impl Illuminant {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "D55" => Some(Self::D55),
            "blackbody-3200" => Some(Self::Blackbody3200),
            _ => None,
        }
    }

    /// 网格上的光谱。
    pub fn spectrum(self) -> Spectrum {
        match self {
            Self::D55 => spectral::d55(),
            Self::Blackbody3200 => spectral::blackbody(3200.0),
        }
    }
}

/// 特性曲线用的密度计响应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Densitometry {
    /// 负片（第 11 节）。
    StatusM,
    /// 相纸（第 14 节）。
    StatusA,
    /// 黑白负片、黑白相纸：ISO 5-3 漫射视觉密度（第 22.4、22.7 节）。
    Visual,
}

impl Densitometry {
    /// 红、绿、蓝三个通道的光谱乘积表；视觉密度（黑白）只有一个通道，引擎也不用它反解，返回 `None`。
    pub fn responses(self) -> Option<&'static [Response; 3]> {
        match self {
            Self::StatusM => Some(&densitometry::STATUS_M),
            Self::StatusA => Some(&densitometry::STATUS_A),
            Self::Visual => None,
        }
    }
}

/// 一份出处（SIM-05）。
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub publisher: String,
    pub publication: String,
    pub title: String,
    pub edition: String,
    pub url: String,
    pub sha256: String,
    pub copyright: String,
    /// 用在哪些数据上（`characteristic`、`spectral_sensitivity`、`spectral_dye_density`、`dye_template`）。
    pub used_for: Vec<String>,
}

/// 相机胶片的曝光约定（第 4.4、21.1 节）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraExposure {
    pub illuminant: Illuminant,
    /// 正常曝光点：工作空间的 0.18 灰在负片曝光 0 档时落在特性曲线横轴上的 lg H（D-28）。
    pub log_h_ref: f64,
    /// 反转片三层锚点相对 `log_h_ref` 的 lg H 平移 `[δ_R, δ_G, δ_B]`（第 21.1 节，2026-12-04 修订 D-39）：
    /// 第 k 层的锚点是 `log_h_ref + layer_shift[k]`。胶片包 `[exposure] layer_shift`，只有反转片能写，
    /// 不写是 0（格式第 4 版向后兼容扩展，film-data.md 第 3.5 节）；别的种类恒为 0。
    pub layer_shift: [f64; 3],
}

impl CameraExposure {
    /// 三层的锚点 `log_h_ref + layer_shift[k]`（第 4.4、21.1 节）。
    pub fn anchors(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.log_h_ref + self.layer_shift[k])
    }
}

/// 第 4 青感捐助层的显影抑制参数（film-data.md 第 3.4 节，Phase 2）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DonorSpatial {
    /// 捐助层对红/绿/蓝三层的定向抑制权重 B_j ≥ 0（单位：满释放时的最大有效曝光偏移 lg H）。
    pub weights: [f64; 3],
    /// 捐助层 Hill 竞争释放参数 κ_CL ∈ (0, 1]。
    pub kappa: f64,
}

/// 负片的空间效果参数：乳剂散射、片基反射光晕与非线性 DIR 化学扩散（film-data.md 第 3.1、3.4 节，D-35）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialParams {
    /// Frieser 指数乳剂散射半径（μm，红/绿/蓝层，由手册 MTF 离线拟合）。
    pub scatter_um: [f64; 3],
    /// 片基反射大半径光晕的径向剖面 exp(−ρ / r) 的半径 r（μm，> 0）。
    pub halation_radius_um: f64,
    /// 各层片基反射占比（红/绿/蓝层，∈ [0, 0.5]）。
    pub halation_weight: [f64; 3],
    /// DIR 化学扩散高斯标准差（μm，红/绿/蓝层，由手册 MTF 离线拟合）。
    pub dir_sigma_um: [f64; 3],
    /// 3×3 DIR 抑制矩阵 A（行优先，元素 ≥ 0，单位：满释放 r = 1 时的最大有效曝光偏移 lg H）。
    pub dir_matrix: [[f64; 3]; 3],
    /// Hill 竞争动力学释放参数 κ_j ∈ (0, 1]（默认 [1.0; 3]，线性退化）。
    pub dir_kappa: [f64; 3],
    /// Hill 竞争动力学释放指数 γ_r ∈ (0, 4]（默认 1.0，线性退化）。
    pub dir_gamma: f64,
    /// 富士第 4 青感捐助层显影抑制耦合参数（无第 4 层为 `None`）。
    pub donor: Option<DonorSpatial>,
}

/// 负片的物理颗粒度数据（film-data.md 第 3.1 节，D-35）。
#[derive(Clone, Debug, PartialEq)]
pub struct GranularityData {
    /// 测量孔径直径（μm，通常 48.0）。
    pub aperture_um: f64,
    /// 有效染料云直径（μm，典型 12.0）。
    pub cloud_diameter_um: f64,
    /// 红/绿/蓝层的 `[染料量, 染料量的 sigma_aperture]` 折线（染料量同 L2 的 c），横坐标严格递增，值 ≥ 0。
    pub curves: [Vec<[f64; 2]>; 3],
}

/// 黑白相纸的一条号数曲线（film-data.md 第 3.2 节）。
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperGrade {
    /// 反差号数：−1 是 00 号，0–5 是 0–5 号。
    pub grade: f64,
    /// `[相对 lg H, 反射密度]` 的折线，横坐标严格递增。
    pub curve: Vec<[f64; 2]>,
}

/// 一款胶片或相纸，已经校验过。光谱都在胶片模型的网格上（380–780 nm，每 5 nm）。
///
/// 黑白负片是“三层相同”的特例（胶片模型规格第 22.1 节）：`sensitivity`、`characteristic` 三项都是
/// 胶片包里那一条，`dye` 三条都是 1（银近乎中性，不用），空间参数的三层写同样的数、DIR 矩阵是标量乘单位阵，
/// 颗粒度三条相同。黑白相纸只有 `grades`；`sensitivity` 是 0、`dye` 是 1、`characteristic` 是空的，都不用。
#[derive(Clone, Debug, PartialEq)]
pub struct FilmStock {
    /// 内部编号（SIM-06）。
    pub id: String,
    pub kind: StockKind,
    /// 显示名。
    pub name: String,
    /// 彩色负片按品类推荐的默认印放介质编号（向后兼容扩展，格式第 3 版，见 `film-data.md` 第 3.3 节）。
    pub recommended_paper: Option<String>,
    pub data_version: String,
    pub generated_by: String,
    pub license: String,
    pub notes: Vec<String>,
    pub sources: Vec<Source>,
    /// 只有负片有。
    pub exposure: Option<CameraExposure>,
    /// 光谱感光度 lg(cm²/erg)，按感光层：红感（青染料形成）、绿感、蓝感。
    pub sensitivity: [Spectrum; 3],
    /// 富士第 4 青感捐助层光谱感光度 lg(cm²/erg)（仅含第 4 层的彩色负片，格式第 4 版）。
    pub donor_sensitivity: Option<Spectrum>,
    /// 染料光谱密度，青、品、黄，峰值归一。
    pub dye: [Spectrum; 3],
    /// 最小密度，只有负片有。
    pub dmin: Option<Spectrum>,
    pub densitometry: Densitometry,
    /// 中灰的特性曲线（红、绿、蓝），[lg H, 积分密度] 的折线，横坐标严格递增。
    pub characteristic: [Vec<[f64; 2]>; 3],
    /// 空间效果参数，只有负片有（格式第 2 版）。
    pub spatial: Option<SpatialParams>,
    /// 颗粒度曲线，只有负片有（格式第 2 版）。
    pub granularity: Option<GranularityData>,
    /// 镜头滤镜的漫射光谱密度：黄、橙、红、绿（Kodak WRATTEN 2 No. 8、21、25、58），只有黑白负片有
    /// （格式第 3 版，第 22.2 节）。
    pub filters: Option<[Spectrum; 4]>,
    /// 黑白相纸的号数曲线，号数严格递增（格式第 3 版，第 22.7 节）；别的种类是空的。
    pub grades: Vec<PaperGrade>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStock {
    id: String,
    kind: String,
    name: String,
    #[serde(default)]
    recommended_paper: Option<String>,
    data_version: String,
    generated_by: String,
    license: String,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default, rename = "source")]
    sources: Vec<Source>,
    exposure: Option<RawExposure>,
    spectral: RawSpectral,
    characteristic: RawCharacteristic,
    spatial: Option<RawSpatial>,
    granularity: Option<RawGranularity>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDonorSpatial {
    weights: [f64; 3],
    kappa: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpatial {
    scatter_um: [f64; 3],
    halation_radius_um: f64,
    halation_weight: [f64; 3],
    dir_sigma_um: [f64; 3],
    dir_matrix: [[f64; 3]; 3],
    #[serde(default)]
    dir_kappa: Option<[f64; 3]>,
    #[serde(default)]
    dir_gamma: Option<f64>,
    #[serde(default)]
    donor: Option<RawDonorSpatial>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGranularity {
    aperture_um: f64,
    cloud_diameter_um: f64,
    red: Vec<[f64; 2]>,
    green: Vec<[f64; 2]>,
    blue: Vec<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExposure {
    illuminant: String,
    log_h_ref: f64,
    /// 只有反转片能写（film-data.md 第 3.5 节）。
    #[serde(default)]
    layer_shift: Option<[f64; 3]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDonorSpectral {
    cyan_sensitive: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpectral {
    start: i64,
    step: i64,
    sensitivity: RawLayers,
    dye: RawDyes,
    dmin: Option<Vec<f64>>,
    #[serde(default)]
    donor: Option<RawDonorSpectral>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLayers {
    red: Vec<f64>,
    green: Vec<f64>,
    blue: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDyes {
    cyan: Vec<f64>,
    magenta: Vec<f64>,
    yellow: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCharacteristic {
    densitometry: String,
    red: Vec<[f64; 2]>,
    green: Vec<[f64; 2]>,
    blue: Vec<[f64; 2]>,
}

impl FilmStock {
    /// 解析并校验胶片包的文本（film-data.md 第 4 节）。
    pub fn from_toml(text: &str) -> Result<Self, FilmDataError> {
        let mut table: toml::Table = text.parse().map_err(FilmDataError::Syntax)?;
        match table.remove("format") {
            Some(toml::Value::Integer(found)) if (OLDEST_FORMAT..=FORMAT).contains(&found) => {}
            Some(toml::Value::Integer(found)) => return Err(FilmDataError::Format { found }),
            Some(_) => return Err(invalid("format", "应该是整数")),
            None => return Err(invalid("format", "缺少格式版本")),
        }
        let bw = match table.get("kind") {
            Some(toml::Value::String(kind)) if kind == "bw_negative" => Some(StockKind::BwNegative),
            Some(toml::Value::String(kind)) if kind == "bw_paper" => Some(StockKind::BwPaper),
            _ => None,
        };
        match bw {
            Some(StockKind::BwNegative) => {
                let raw: RawBwNegative = table.try_into().map_err(FilmDataError::Fields)?;
                raw.validate()
            }
            Some(_) => {
                let raw: RawBwPaper = table.try_into().map_err(FilmDataError::Fields)?;
                raw.validate()
            }
            None => {
                let raw: RawStock = table.try_into().map_err(FilmDataError::Fields)?;
                raw.validate()
            }
        }
    }
}

/// 黑白的两种 kind 有自己的字段布局（film-data.md 第 3.2 节），`RawStock` 不收；`from_toml` 按 kind 分流，
/// 走不到这里。
fn bw_in_color_layout() -> FilmDataError {
    invalid("kind", "黑白负片、黑白相纸按格式第 3 版的黑白布局读")
}

/// 内部编号只能用小写字母、数字、连字符。
fn check_id(id: &str) -> Result<(), FilmDataError> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(invalid(
            "id",
            format!("“{id}” 只能用小写字母、数字、连字符"),
        ));
    }
    Ok(())
}

impl RawStock {
    fn validate(self) -> Result<FilmStock, FilmDataError> {
        check_id(&self.id)?;
        let kind = match self.kind.as_str() {
            "negative" => StockKind::Negative,
            "reversal" => StockKind::Reversal,
            "paper" => StockKind::Paper,
            "print_film" => StockKind::PrintFilm,
            other => return Err(invalid("kind", format!("认不得 “{other}”"))),
        };
        let densitometry = match (kind, self.characteristic.densitometry.as_str()) {
            (StockKind::Negative, "status-m") => Densitometry::StatusM,
            (StockKind::Reversal | StockKind::Paper | StockKind::PrintFilm, "status-a") => {
                Densitometry::StatusA
            }
            (_, other) => {
                return Err(invalid(
                    "characteristic.densitometry",
                    format!(
                        "{} 不能用 “{other}”（负片 status-m，反转片、相纸与电影正片 status-a）",
                        kind.as_str()
                    ),
                ));
            }
        };

        let spectral = self.spectral;
        if spectral.start != i64::from(spectral::LAMBDA_MIN)
            || spectral.step != i64::from(spectral::STEP)
        {
            return Err(invalid(
                "spectral",
                format!(
                    "网格是 start = {}、step = {}，格式 1 固定为 {}、{}",
                    spectral.start,
                    spectral.step,
                    spectral::LAMBDA_MIN,
                    spectral::STEP
                ),
            ));
        }
        let sensitivity = [
            spectrum("spectral.sensitivity.red", spectral.sensitivity.red)?,
            spectrum("spectral.sensitivity.green", spectral.sensitivity.green)?,
            spectrum("spectral.sensitivity.blue", spectral.sensitivity.blue)?,
        ];
        let dye = [
            spectrum("spectral.dye.cyan", spectral.dye.cyan)?,
            spectrum("spectral.dye.magenta", spectral.dye.magenta)?,
            spectrum("spectral.dye.yellow", spectral.dye.yellow)?,
        ];
        for (name, curve) in ["cyan", "magenta", "yellow"].iter().zip(&dye) {
            let peak = curve.iter().copied().fold(f64::MIN, f64::max);
            if (peak - 1.0).abs() > DYE_PEAK_TOLERANCE {
                return Err(invalid(
                    format!("spectral.dye.{name}"),
                    format!("峰值归一的曲线最大值是 {peak}，应该是 1"),
                ));
            }
        }
        let dmin = spectral
            .dmin
            .map(|values| spectrum("spectral.dmin", values))
            .transpose()?;
        let donor_sensitivity = match spectral.donor {
            Some(_) if kind != StockKind::Negative => {
                return Err(invalid(
                    "spectral.donor",
                    "只有彩色负片可以写 spectral.donor",
                ));
            }
            Some(d) => Some(spectrum("spectral.donor.cyan_sensitive", d.cyan_sensitive)?),
            None => None,
        };

        let characteristic = [
            ("red", self.characteristic.red),
            ("green", self.characteristic.green),
            ("blue", self.characteristic.blue),
        ]
        .map(|(name, points)| curve(name, points));
        let [red, green, blue] = characteristic;
        let characteristic = [red?, green?, blue?];

        let exposure = match (kind, self.exposure, &dmin) {
            (StockKind::Negative, Some(exposure), Some(_))
            | (StockKind::Reversal, Some(exposure), _) => {
                let illuminant = Illuminant::parse(&exposure.illuminant).ok_or_else(|| {
                    invalid(
                        "exposure.illuminant",
                        format!("认不得 “{}”", exposure.illuminant),
                    )
                })?;
                let log_h_ref = exposure.log_h_ref;
                let inside = characteristic
                    .iter()
                    .all(|c| c[0][0] <= log_h_ref && log_h_ref <= c[c.len() - 1][0]);
                if !log_h_ref.is_finite() || !inside {
                    return Err(invalid(
                        "exposure.log_h_ref",
                        format!("{log_h_ref} 不在特性曲线的范围里"),
                    ));
                }
                let layer_shift = match exposure.layer_shift {
                    None => [0.0; 3],
                    Some(_) if kind != StockKind::Reversal => {
                        return Err(invalid("exposure.layer_shift", "只有反转片能写"));
                    }
                    Some(shift) => {
                        validate_layer_shift(shift, log_h_ref, &characteristic)?;
                        shift
                    }
                };
                Some(CameraExposure {
                    illuminant,
                    log_h_ref,
                    layer_shift,
                })
            }
            (StockKind::Negative | StockKind::Reversal, None, _) => {
                return Err(invalid("exposure", "负片和反转片要有 [exposure]"));
            }
            (StockKind::Negative, _, None) => {
                return Err(invalid("spectral.dmin", "负片要有最小密度"));
            }
            (StockKind::Paper, None, None) => None,
            (StockKind::Paper, _, _) => {
                return Err(invalid(
                    "exposure",
                    "相纸没有 [exposure] 和 spectral.dmin（胶片模型规格第 14 节）",
                ));
            }
            // 电影正片（透射，M5）：没有 [exposure]；手册给出片基最小密度光谱时允许带 spectral.dmin，未给时按清晰片基（0）处理。
            (StockKind::PrintFilm, None, _) => None,
            (StockKind::PrintFilm, Some(_), _) => {
                return Err(invalid("exposure", "电影正片没有 [exposure]"));
            }
            (StockKind::BwNegative | StockKind::BwPaper, _, _) => return Err(bw_in_color_layout()),
        };

        let spatial = match (kind, self.spatial) {
            (StockKind::Negative | StockKind::Reversal, Some(raw)) => {
                Some(validate_spatial(raw, kind)?)
            }
            (StockKind::Negative | StockKind::Reversal, None) => {
                return Err(invalid("spatial", "负片和反转片要有 [spatial]"));
            }
            (StockKind::Paper | StockKind::PrintFilm, None) => None,
            (StockKind::Paper | StockKind::PrintFilm, Some(_)) => {
                return Err(invalid("spatial", "相纸和电影正片没有 [spatial]"));
            }
            (StockKind::BwNegative | StockKind::BwPaper, _) => return Err(bw_in_color_layout()),
        };
        let has_spatial_donor = spatial.as_ref().is_some_and(|sp| sp.donor.is_some());
        if donor_sensitivity.is_some() != has_spatial_donor {
            return Err(invalid(
                if donor_sensitivity.is_some() {
                    "spatial.donor"
                } else {
                    "spectral.donor"
                },
                "spectral.donor 与 spatial.donor 必须同时出现或同时省略",
            ));
        }
        let granularity = match (kind, self.granularity) {
            (StockKind::Negative | StockKind::Reversal, Some(raw)) => {
                Some(validate_granularity(raw)?)
            }
            (StockKind::Negative | StockKind::Reversal, None) => {
                return Err(invalid("granularity", "负片和反转片要有 [granularity]"));
            }
            (StockKind::Paper | StockKind::PrintFilm, None) => None,
            (StockKind::Paper | StockKind::PrintFilm, Some(_)) => {
                return Err(invalid("granularity", "相纸和电影正片没有 [granularity]"));
            }
            (StockKind::BwNegative | StockKind::BwPaper, _) => return Err(bw_in_color_layout()),
        };

        let recommended_paper = match (kind, self.recommended_paper) {
            (StockKind::Negative, Some(paper)) => {
                check_id(&paper).map_err(|_| {
                    invalid(
                        "recommended_paper",
                        format!("“{paper}” 只能用小写字母、数字、连字符"),
                    )
                })?;
                Some(paper)
            }
            (StockKind::Negative, None) => None,
            (_, Some(_)) => {
                return Err(invalid(
                    "recommended_paper",
                    "只有彩色负片可以写 recommended_paper",
                ));
            }
            (_, None) => None,
        };

        Ok(FilmStock {
            id: self.id,
            kind,
            name: self.name,
            recommended_paper,
            data_version: self.data_version,
            generated_by: self.generated_by,
            license: self.license,
            notes: self.notes,
            sources: self.sources,
            exposure,
            sensitivity,
            donor_sensitivity,
            dye,
            dmin,
            densitometry,
            characteristic,
            spatial,
            granularity,
            filters: None,
            grades: Vec::new(),
        })
    }
}

// ---------------------------------------------------------------------------
// 格式第 3 版：黑白负片、黑白相纸（film-data.md 第 3.2 节）
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwNegative {
    id: String,
    #[allow(dead_code)]
    kind: String,
    name: String,
    data_version: String,
    generated_by: String,
    license: String,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default, rename = "source")]
    sources: Vec<Source>,
    exposure: RawExposure,
    spectral: RawBwSpectral,
    filters: RawFilters,
    characteristic: RawBwCharacteristic,
    spatial: RawBwSpatial,
    granularity: RawBwGranularity,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwSpectral {
    start: i64,
    step: i64,
    sensitivity: RawMono,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMono {
    mono: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFilters {
    yellow: Vec<f64>,
    orange: Vec<f64>,
    red: Vec<f64>,
    green: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwCharacteristic {
    densitometry: String,
    mono: Vec<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwSpatial {
    scatter_um: f64,
    halation_radius_um: f64,
    halation_weight: f64,
    dir_sigma_um: f64,
    dir_self: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwGranularity {
    aperture_um: f64,
    cloud_diameter_um: f64,
    mono: Vec<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwPaper {
    id: String,
    #[allow(dead_code)]
    kind: String,
    name: String,
    data_version: String,
    generated_by: String,
    license: String,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default, rename = "source")]
    sources: Vec<Source>,
    characteristic: RawBwPaperCharacteristic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBwPaperCharacteristic {
    densitometry: String,
    #[serde(default, rename = "grade")]
    grades: Vec<PaperGrade>,
}

fn check_visual(densitometry: &str, kind: StockKind) -> Result<(), FilmDataError> {
    if densitometry != "visual" {
        return Err(invalid(
            "characteristic.densitometry",
            format!("{} 不能用 “{densitometry}”（应该是 visual）", kind.as_str()),
        ));
    }
    Ok(())
}

fn check_grid(start: i64, step: i64) -> Result<(), FilmDataError> {
    if start != i64::from(spectral::LAMBDA_MIN) || step != i64::from(spectral::STEP) {
        return Err(invalid(
            "spectral",
            format!(
                "网格是 start = {start}、step = {step}，固定为 {}、{}",
                spectral::LAMBDA_MIN,
                spectral::STEP
            ),
        ));
    }
    Ok(())
}

impl RawBwNegative {
    fn validate(self) -> Result<FilmStock, FilmDataError> {
        let kind = StockKind::BwNegative;
        check_id(&self.id)?;
        check_visual(&self.characteristic.densitometry, kind)?;
        check_grid(self.spectral.start, self.spectral.step)?;
        let sensitivity = spectrum("spectral.sensitivity.mono", self.spectral.sensitivity.mono)?;
        let filters = [
            ("yellow", self.filters.yellow),
            ("orange", self.filters.orange),
            ("red", self.filters.red),
            ("green", self.filters.green),
        ]
        .map(|(name, values)| {
            let key = format!("filters.{name}");
            let values = spectrum(&key, values)?;
            if values.iter().any(|v| *v < 0.0) {
                return Err(invalid(key, "滤镜的密度必须 ≥ 0"));
            }
            Ok(values)
        });
        let [yellow, orange, red, green] = filters;
        let filters = [yellow?, orange?, red?, green?];
        let mono = curve("mono", self.characteristic.mono)?;

        let illuminant = Illuminant::parse(&self.exposure.illuminant).ok_or_else(|| {
            invalid(
                "exposure.illuminant",
                format!("认不得 “{}”", self.exposure.illuminant),
            )
        })?;
        let log_h_ref = self.exposure.log_h_ref;
        if !log_h_ref.is_finite() || log_h_ref < mono[0][0] || log_h_ref > mono[mono.len() - 1][0] {
            return Err(invalid(
                "exposure.log_h_ref",
                format!("{log_h_ref} 不在特性曲线的范围里"),
            ));
        }
        if self.exposure.layer_shift.is_some() {
            return Err(invalid("exposure.layer_shift", "只有反转片能写"));
        }

        let sp = self.spatial;
        if !sp.dir_self.is_finite() || sp.dir_self < 0.0 {
            return Err(invalid("spatial.dir_self", "必须是 ≥ 0 的有限数"));
        }
        let a = sp.dir_self;
        let spatial = validate_spatial(
            RawSpatial {
                scatter_um: [sp.scatter_um; 3],
                halation_radius_um: sp.halation_radius_um,
                halation_weight: [sp.halation_weight; 3],
                dir_sigma_um: [sp.dir_sigma_um; 3],
                dir_matrix: [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]],
                dir_kappa: None,
                dir_gamma: None,
                donor: None,
            },
            StockKind::BwNegative,
        )?;
        let g = self.granularity;
        let granularity = validate_granularity(RawGranularity {
            aperture_um: g.aperture_um,
            cloud_diameter_um: g.cloud_diameter_um,
            red: g.mono.clone(),
            green: g.mono.clone(),
            blue: g.mono,
        })
        .map_err(|error| match error {
            FilmDataError::Invalid { key, reason } => FilmDataError::Invalid {
                key: key.replace("granularity.red", "granularity.mono"),
                reason,
            },
            other => other,
        })?;

        Ok(FilmStock {
            id: self.id,
            kind,
            name: self.name,
            recommended_paper: None,
            data_version: self.data_version,
            generated_by: self.generated_by,
            license: self.license,
            notes: self.notes,
            sources: self.sources,
            exposure: Some(CameraExposure {
                illuminant,
                log_h_ref,
                layer_shift: [0.0; 3],
            }),
            sensitivity: [sensitivity; 3],
            donor_sensitivity: None,
            dye: [[1.0; COUNT]; 3],
            dmin: None,
            densitometry: Densitometry::Visual,
            characteristic: [mono.clone(), mono.clone(), mono],
            spatial: Some(spatial),
            granularity: Some(granularity),
            filters: Some(filters),
            grades: Vec::new(),
        })
    }
}

impl RawBwPaper {
    fn validate(self) -> Result<FilmStock, FilmDataError> {
        let kind = StockKind::BwPaper;
        check_id(&self.id)?;
        check_visual(&self.characteristic.densitometry, kind)?;
        let mut grades = self.characteristic.grades;
        if grades.len() < 2 {
            return Err(invalid("characteristic.grade", "至少要 2 条号数曲线"));
        }
        for (n, grade) in grades.iter_mut().enumerate() {
            let key = format!("characteristic.grade[{n}]");
            if !grade.grade.is_finite() || !(-1.0..=5.0).contains(&grade.grade) {
                return Err(invalid(
                    key,
                    format!("号数 {} 不在 [-1, 5] 里", grade.grade),
                ));
            }
            grade.curve = curve(&format!("grade[{n}]"), std::mem::take(&mut grade.curve))?;
            let lo = grade.curve.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
            let hi = grade.curve.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
            if hi - lo < BW_PAPER_MIDDLE_DENSITY {
                return Err(invalid(
                    key,
                    format!(
                        "纸基以上最高只到 {:.4}，达不到中灰的 {BW_PAPER_MIDDLE_DENSITY:.6}",
                        hi - lo
                    ),
                ));
            }
        }
        if let Some(pair) = grades.windows(2).find(|w| w[1].grade <= w[0].grade) {
            return Err(invalid(
                "characteristic.grade",
                format!(
                    "号数没有严格递增：{} 之后是 {}",
                    pair[0].grade, pair[1].grade
                ),
            ));
        }
        Ok(FilmStock {
            id: self.id,
            kind,
            name: self.name,
            recommended_paper: None,
            data_version: self.data_version,
            generated_by: self.generated_by,
            license: self.license,
            notes: self.notes,
            sources: self.sources,
            exposure: None,
            sensitivity: [[0.0; COUNT]; 3],
            donor_sensitivity: None,
            dye: [[1.0; COUNT]; 3],
            dmin: None,
            densitometry: Densitometry::Visual,
            characteristic: [Vec::new(), Vec::new(), Vec::new()],
            spatial: None,
            granularity: None,
            filters: None,
            grades,
        })
    }
}

/// 反转片三层锚点平移的上限（lg H）：7 款解出来最大约 0.14（第 21.1 节），0.5 lg（约 1.7 档）只防写错。
const LAYER_SHIFT_LIMIT: f64 = 0.5;

/// 反转片 `[exposure] layer_shift`（film-data.md 第 3.5 节）：三个有限数，每个不超过 [`LAYER_SHIFT_LIMIT`]，
/// 各层的锚点 `log_h_ref + layer_shift[k]` 在这一层特性曲线的范围里。
fn validate_layer_shift(
    shift: [f64; 3],
    log_h_ref: f64,
    characteristic: &[Vec<[f64; 2]>; 3],
) -> Result<(), FilmDataError> {
    for (k, (&delta, curve)) in shift.iter().zip(characteristic).enumerate() {
        if !delta.is_finite() || delta.abs() > LAYER_SHIFT_LIMIT {
            return Err(invalid(
                "exposure.layer_shift",
                format!("第 {k} 层 {delta} 不是绝对值 ≤ {LAYER_SHIFT_LIMIT} 的有限数"),
            ));
        }
        let anchor = log_h_ref + delta;
        if anchor < curve[0][0] || anchor > curve[curve.len() - 1][0] {
            return Err(invalid(
                "exposure.layer_shift",
                format!("第 {k} 层的锚点 {anchor} 不在特性曲线的范围里"),
            ));
        }
    }
    Ok(())
}

fn validate_spatial(raw: RawSpatial, kind: StockKind) -> Result<SpatialParams, FilmDataError> {
    if raw.scatter_um.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(invalid("spatial.scatter_um", "必须是 ≥ 0 的有限数"));
    }
    if !raw.halation_radius_um.is_finite() || raw.halation_radius_um <= 0.0 {
        return Err(invalid("spatial.halation_radius_um", "必须是 > 0 的有限数"));
    }
    if raw
        .halation_weight
        .iter()
        .any(|v| !v.is_finite() || *v < 0.0 || *v > 0.5)
    {
        return Err(invalid("spatial.halation_weight", "必须在 [0, 0.5] 内"));
    }
    if raw.dir_sigma_um.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(invalid("spatial.dir_sigma_um", "必须是 ≥ 0 的有限数"));
    }
    if raw
        .dir_matrix
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || *v < 0.0)
    {
        return Err(invalid("spatial.dir_matrix", "各元素必须是 ≥ 0 的有限数"));
    }
    let dir_kappa = match raw.dir_kappa {
        Some(k) => {
            if k.iter().any(|v| !v.is_finite() || *v <= 0.0 || *v > 1.0) {
                return Err(invalid("spatial.dir_kappa", "各元素必须在 (0, 1] 内"));
            }
            k
        }
        None => [1.0; 3],
    };
    let dir_gamma = match raw.dir_gamma {
        Some(g) => {
            if !g.is_finite() || g <= 0.0 || g > 4.0 {
                return Err(invalid("spatial.dir_gamma", "必须在 (0, 4] 内"));
            }
            g
        }
        None => 1.0,
    };
    let donor = match raw.donor {
        Some(_) if kind != StockKind::Negative => {
            return Err(invalid("spatial.donor", "只有彩色负片可以写 spatial.donor"));
        }
        Some(d) => {
            if d.weights.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return Err(invalid(
                    "spatial.donor.weights",
                    "各元素必须是 ≥ 0 的有限数",
                ));
            }
            if !d.kappa.is_finite() || d.kappa <= 0.0 || d.kappa > 1.0 {
                return Err(invalid("spatial.donor.kappa", "必须在 (0, 1] 内"));
            }
            Some(DonorSpatial {
                weights: d.weights,
                kappa: d.kappa,
            })
        }
        None => None,
    };
    Ok(SpatialParams {
        scatter_um: raw.scatter_um,
        halation_radius_um: raw.halation_radius_um,
        halation_weight: raw.halation_weight,
        dir_sigma_um: raw.dir_sigma_um,
        dir_matrix: raw.dir_matrix,
        dir_kappa,
        dir_gamma,
        donor,
    })
}

fn validate_granularity(raw: RawGranularity) -> Result<GranularityData, FilmDataError> {
    if !raw.aperture_um.is_finite() || raw.aperture_um <= 0.0 {
        return Err(invalid("granularity.aperture_um", "必须是 > 0 的有限数"));
    }
    if !raw.cloud_diameter_um.is_finite() || raw.cloud_diameter_um < 0.0 {
        return Err(invalid(
            "granularity.cloud_diameter_um",
            "必须是 ≥ 0 的有限数",
        ));
    }
    let curves = [("red", raw.red), ("green", raw.green), ("blue", raw.blue)]
        .map(|(name, points)| granularity_curve(name, points));
    let [red, green, blue] = curves;
    Ok(GranularityData {
        aperture_um: raw.aperture_um,
        cloud_diameter_um: raw.cloud_diameter_um,
        curves: [red?, green?, blue?],
    })
}

fn granularity_curve(name: &str, points: Vec<[f64; 2]>) -> Result<Vec<[f64; 2]>, FilmDataError> {
    let key = format!("granularity.{name}");
    if points.len() < 2 {
        return Err(invalid(key, "至少要 2 个点"));
    }
    if points.iter().flatten().any(|v| !v.is_finite()) {
        return Err(invalid(key, "有不是有限数的值"));
    }
    if points.iter().any(|p| p[0] < 0.0 || p[1] < 0.0) {
        return Err(invalid(key, "染料量和颗粒度必须 ≥ 0"));
    }
    if let Some(pair) = points.windows(2).find(|pair| pair[1][0] <= pair[0][0]) {
        return Err(invalid(
            key,
            format!("横坐标没有严格递增：{} 之后是 {}", pair[0][0], pair[1][0]),
        ));
    }
    Ok(points)
}

/// 81 个有限值。
fn spectrum(key: &str, values: Vec<f64>) -> Result<Spectrum, FilmDataError> {
    if values.len() != COUNT {
        return Err(invalid(
            key,
            format!("有 {} 个值，应该是 {COUNT} 个", values.len()),
        ));
    }
    if let Some(bad) = values.iter().find(|v| !v.is_finite()) {
        return Err(invalid(key, format!("{bad} 不是有限数")));
    }
    Ok(values.try_into().expect("个数已经查过"))
}

/// 至少 2 点、横坐标严格递增、都是有限数。
fn curve(name: &str, points: Vec<[f64; 2]>) -> Result<Vec<[f64; 2]>, FilmDataError> {
    let key = format!("characteristic.{name}");
    if points.len() < 2 {
        return Err(invalid(key, "至少要 2 个点"));
    }
    if points.iter().flatten().any(|v| !v.is_finite()) {
        return Err(invalid(key, "有不是有限数的值"));
    }
    if let Some(pair) = points.windows(2).find(|pair| pair[1][0] <= pair[0][0]) {
        return Err(invalid(
            key,
            format!("横坐标没有严格递增：{} 之后是 {}", pair[0][0], pair[1][0]),
        ));
    }
    Ok(points)
}

fn invalid(key: impl Into<String>, reason: impl Into<String>) -> FilmDataError {
    FilmDataError::Invalid {
        key: key.into(),
        reason: reason.into(),
    }
}

/// 胶片包读不了。
#[derive(Clone, Debug, PartialEq)]
pub enum FilmDataError {
    /// 不是合法的 TOML。
    Syntax(toml::de::Error),
    /// 格式版本引擎不认得。
    Format { found: i64 },
    /// 字段缺了、类型不对或认不得。
    Fields(toml::de::Error),
    /// 某一项的值不对。
    Invalid { key: String, reason: String },
}

impl FilmDataError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Syntax(_) => "film_data.syntax",
            Self::Format { .. } => "film_data.unsupported_format",
            Self::Fields(_) => "film_data.fields",
            Self::Invalid { .. } => "film_data.invalid",
        }
    }
}

impl fmt::Display for FilmDataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => write!(f, "胶片包不是合法的 TOML：{error}"),
            Self::Format { found } => {
                let supported = if OLDEST_FORMAT == FORMAT {
                    format!("第 {FORMAT} 版")
                } else {
                    format!("第 {OLDEST_FORMAT}–{FORMAT} 版")
                };
                write!(f, "胶片包的格式版本是 {found}，本程序只认得{supported}")?;
                if *found < OLDEST_FORMAT {
                    write!(f, "；旧版胶片包请用 spektrum-digitize pack 重新生成")?;
                }
                Ok(())
            }
            Self::Fields(error) => write!(f, "胶片包的字段不对：{error}"),
            Self::Invalid { key, reason } => write!(f, "胶片包的 {key}：{reason}"),
        }
    }
}

impl std::error::Error for FilmDataError {}
