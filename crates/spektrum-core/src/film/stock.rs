//! 胶片包：一款胶片或相纸的数据（`docs/specs/film-data.md`，D-32）。
//!
//! 引擎不读文件、不内嵌数据：外壳把胶片包的文本交给 [`FilmStock::from_toml`]，这里解析并校验
//! （film-data.md 第 4 节），错误说明是哪一项。

use std::fmt;

use serde::Deserialize;

use super::spectral::{self, COUNT, Spectrum};
use crate::densitometry::{self, Response};

/// 引擎认得的胶片包格式版本（film-data.md 第 3、3.1 节）。
pub const FORMAT: i64 = 2;

/// 峰值归一的染料曲线，最大值离 1 允许的差（film-data.md 第 4 节）。
const DYE_PEAK_TOLERANCE: f64 = 1e-9;

/// 胶片、反转片、相纸还是电影正片。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockKind {
    /// 彩色负片。
    Negative,
    /// 彩色正片（反转片，直扫透射，D-39）。
    Reversal,
    /// 彩色相纸（反射）。
    Paper,
    /// 电影正片（透射，例如 Kodak VISION 2383，M5）。
    PrintFilm,
}

impl StockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Negative => "negative",
            Self::Reversal => "reversal",
            Self::Paper => "paper",
            Self::PrintFilm => "print_film",
        }
    }

    /// 是否为相机拍摄胶片（彩色负片或彩色正片/反转片）。
    pub fn is_camera_film(self) -> bool {
        matches!(self, Self::Negative | Self::Reversal)
    }

    /// 是否为彩色正片（反转片，冲洗后直接透射扫描，无相纸印放阶段，D-39）。
    pub fn is_reversal(self) -> bool {
        matches!(self, Self::Reversal)
    }

    /// 是否为印放介质（反射相纸或透射电影正片，界面允许与任意负片自由搭配，D-36）。
    pub fn is_print_media(self) -> bool {
        matches!(self, Self::Paper | Self::PrintFilm)
    }

    /// DIR 化学扩散抑制的符号：负片为 −1（有效曝光 x − A·c̄），反转片为 +1（x + A·c̄，规格第 21.3 节）。
    pub fn dir_sign(self) -> f64 {
        match self {
            Self::Reversal => 1.0,
            Self::Negative | Self::Paper | Self::PrintFilm => -1.0,
        }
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
}

impl Densitometry {
    /// 红、绿、蓝三个通道的光谱乘积表。
    pub fn responses(self) -> &'static [Response; 3] {
        match self {
            Self::StatusM => &densitometry::STATUS_M,
            Self::StatusA => &densitometry::STATUS_A,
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

/// 负片的曝光约定（第 4.4 节）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraExposure {
    pub illuminant: Illuminant,
    /// 正常曝光点：工作空间的 0.18 灰在负片曝光 0 档时落在特性曲线横轴上的 lg H（D-28）。
    pub log_h_ref: f64,
}

/// 负片的空间效果参数：乳剂散射、片基反射光晕与 DIR 化学扩散（film-data.md 第 3.1 节，D-35）。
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
    /// 3×3 DIR 抑制矩阵 A（行优先，元素 ≥ 0）。
    pub dir_matrix: [[f64; 3]; 3],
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

/// 一款胶片或相纸，已经校验过。光谱都在胶片模型的网格上（380–780 nm，每 5 nm）。
#[derive(Clone, Debug, PartialEq)]
pub struct FilmStock {
    /// 内部编号（SIM-06）。
    pub id: String,
    pub kind: StockKind,
    /// 显示名。
    pub name: String,
    pub data_version: String,
    pub generated_by: String,
    pub license: String,
    pub notes: Vec<String>,
    pub sources: Vec<Source>,
    /// 只有负片有。
    pub exposure: Option<CameraExposure>,
    /// 光谱感光度 lg(cm²/erg)，按感光层：红感（青染料形成）、绿感、蓝感。
    pub sensitivity: [Spectrum; 3],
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStock {
    id: String,
    kind: String,
    name: String,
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
struct RawSpatial {
    scatter_um: [f64; 3],
    halation_radius_um: f64,
    halation_weight: [f64; 3],
    dir_sigma_um: [f64; 3],
    dir_matrix: [[f64; 3]; 3],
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpectral {
    start: i64,
    step: i64,
    sensitivity: RawLayers,
    dye: RawDyes,
    dmin: Option<Vec<f64>>,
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
            Some(toml::Value::Integer(FORMAT)) => {}
            Some(toml::Value::Integer(found)) => return Err(FilmDataError::Format { found }),
            Some(_) => return Err(invalid("format", "应该是整数")),
            None => return Err(invalid("format", "缺少格式版本")),
        }
        let raw: RawStock = table.try_into().map_err(FilmDataError::Fields)?;
        raw.validate()
    }
}

impl RawStock {
    fn validate(self) -> Result<FilmStock, FilmDataError> {
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(invalid(
                "id",
                format!("“{}” 只能用小写字母、数字、连字符", self.id),
            ));
        }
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
                Some(CameraExposure {
                    illuminant,
                    log_h_ref,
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
        };

        let spatial = match (kind, self.spatial) {
            (StockKind::Negative | StockKind::Reversal, Some(raw)) => Some(validate_spatial(raw)?),
            (StockKind::Negative | StockKind::Reversal, None) => {
                return Err(invalid("spatial", "负片和反转片要有 [spatial]（格式 2）"));
            }
            (StockKind::Paper | StockKind::PrintFilm, None) => None,
            (StockKind::Paper | StockKind::PrintFilm, Some(_)) => {
                return Err(invalid("spatial", "相纸和电影正片没有 [spatial]"));
            }
        };
        let granularity = match (kind, self.granularity) {
            (StockKind::Negative | StockKind::Reversal, Some(raw)) => {
                Some(validate_granularity(raw)?)
            }
            (StockKind::Negative | StockKind::Reversal, None) => {
                return Err(invalid(
                    "granularity",
                    "负片和反转片要有 [granularity]（格式 2）",
                ));
            }
            (StockKind::Paper | StockKind::PrintFilm, None) => None,
            (StockKind::Paper | StockKind::PrintFilm, Some(_)) => {
                return Err(invalid("granularity", "相纸和电影正片没有 [granularity]"));
            }
        };

        Ok(FilmStock {
            id: self.id,
            kind,
            name: self.name,
            data_version: self.data_version,
            generated_by: self.generated_by,
            license: self.license,
            notes: self.notes,
            sources: self.sources,
            exposure,
            sensitivity,
            dye,
            dmin,
            densitometry,
            characteristic,
            spatial,
            granularity,
        })
    }
}

fn validate_spatial(raw: RawSpatial) -> Result<SpatialParams, FilmDataError> {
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
    Ok(SpatialParams {
        scatter_um: raw.scatter_um,
        halation_radius_um: raw.halation_radius_um,
        halation_weight: raw.halation_weight,
        dir_sigma_um: raw.dir_sigma_um,
        dir_matrix: raw.dir_matrix,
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
                write!(f, "胶片包的格式版本是 {found}，本程序只认得 {FORMAT}")
            }
            Self::Fields(error) => write!(f, "胶片包的字段不对：{error}"),
            Self::Invalid { key, reason } => write!(f, "胶片包的 {key}：{reason}"),
        }
    }
}

impl std::error::Error for FilmDataError {}
