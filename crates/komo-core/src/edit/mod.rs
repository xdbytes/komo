//! 编辑状态：一张照片的全部参数是一个可以保存的值。
//!
//! - [`EditState`]：参数本身。普通的值，可以克隆、比较；渲染时整个交给流水线
//!   （[`crate::pipeline`]），每个环节只读属于自己的那一节。
//! - [`History`]：撤销和重做只是换值，不限步数（UX-03）。
//! - [`to_toml`]、[`from_toml`]：存成 TOML 文本。参数附属文件、预设、复制设置都用这一种格式
//!   （UX-04、UX-07）；文件放在哪里由外壳决定。格式规则见 `file.rs` 开头和
//!   `docs/architecture.md` 第 3 节。
//!
//! 格式第 14 版（2026-12-13，胶片日期印记 CAM-04，D-48）：新开 `[date_stamp]` 节放
//! 日期印记模式（`off` / `date` / `date_time`，默认 `off`）。各版的变化见 `file.rs` 开头。

mod file;
mod history;
pub mod param;

pub use file::{FORMAT_VERSION, FileError, Loaded, from_toml, to_toml};
pub use history::History;
pub use param::{
    BORDER_WIDTH, COLOR_DEPTH, FILTER, GRADE, GRAIN, HALATION, NEGATIVE_EXPOSURE, PRINT_EXPOSURE,
    ParamSpec, STRAIGHTEN, TONE, ValueStyle, WB,
};

use std::fmt;

pub use crate::composition::Composition;
pub use crate::date_stamp::{DateStamp, DateStampMode};

use crate::film::{
    BW_GRADE_MAX, BW_GRADE_MIN, BwFilter, COLOR_DEPTH_LIMIT, DEFAULT_BW_GRADE, DEFAULT_BW_PAPER,
    DEFAULT_HALATION, DEFAULT_NEGATIVE, DEFAULT_PAPER, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT,
    Frame, HALATION_LIMIT, PrintSurface, TONE_LIMIT, WB_LIMIT,
};
pub use crate::film::{
    CURVE_MAX_POINTS, CURVE_MIN_X_GAP, CurveChannel, DEFAULT_CURVE_POINTS, ToneCurve,
};

use serde::{Deserialize, Serialize};

/// 边框宽度倍率的下限、上限与默认值（`docs/specs/border.md` 第 2 节）。
pub const BORDER_WIDTH_MIN: f64 = 0.5;
pub const BORDER_WIDTH_MAX: f64 = 2.0;
pub const DEFAULT_BORDER_WIDTH: f64 = 1.0;

/// 胶片边框样式（`docs/specs/border.md` 第 2 节）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    /// 无边框（默认，零开销直通）。
    #[default]
    None,
    /// 135 双排 8 齿孔片边（与 `[film].frame` 解耦，可自由搭配任意画幅）。
    #[serde(rename = "strip_135", alias = "strip")]
    Strip135,
    /// 120 中画幅无齿孔片边（双 V 缺口与定位圆点）。
    #[serde(rename = "strip_120")]
    Strip120,
    /// Super 16 单排电影齿孔片边。
    #[serde(rename = "strip_super16")]
    StripSuper16,
    /// 暗房手工锉边片夹黑边。
    Carrier,
    /// 暗房相纸留白（可选叠内细黑边与纸基色）。
    Paper,
    /// 反转片硬卡纸幻灯片装裱框。
    Slide,
}

impl BorderStyle {
    /// 界面按此顺序列出全部边框样式（双行网格：首行 `无 / 135 / 120 / S16`，次行 `片夹 / 相纸 / 幻灯`）。
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Strip135,
        Self::Strip120,
        Self::StripSuper16,
        Self::Carrier,
        Self::Paper,
        Self::Slide,
    ];

    /// 编辑状态文件里的编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Strip135 => "strip_135",
            Self::Strip120 => "strip_120",
            Self::StripSuper16 => "strip_super16",
            Self::Carrier => "carrier",
            Self::Paper => "paper",
            Self::Slide => "slide",
        }
    }

    /// 宽度倍率是否对该样式生效（三款片边按物理胶片标准比例锁定）。
    pub const fn supports_width(self) -> bool {
        matches!(self, Self::Carrier | Self::Paper | Self::Slide)
    }
}

/// 相纸留白的纸基色调（仅 `BorderStyle::Paper` 生效，`docs/specs/border.md` 第 2 节）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperBorderTone {
    /// 经典 Baryta 纤维暖白（默认）。
    #[default]
    WarmWhite,
    /// 中性相纸白。
    White,
    /// 暗房深炭黑。
    Black,
}

impl PaperBorderTone {
    pub const ALL: [Self; 3] = [Self::WarmWhite, Self::White, Self::Black];

    pub const fn id(self) -> &'static str {
        match self {
            Self::WarmWhite => "warm_white",
            Self::White => "white",
            Self::Black => "black",
        }
    }
}

fn default_border_width() -> f64 {
    DEFAULT_BORDER_WIDTH
}

fn default_inner_black() -> bool {
    true
}

/// `[border]`：胶片边框参数（格式第 10 版，`docs/specs/border.md`）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Border {
    /// 边框样式；默认 `None` 关闭。
    pub style: BorderStyle,
    /// 边框宽度倍率，范围 `[0.5, 2.0]`，默认 `1.0`；`Strip` 忽略并保留原值。
    #[serde(default = "default_border_width")]
    pub width: f64,
    /// 相纸留白的纸基色调；仅 `Paper` 生效，其余原值保留。
    pub paper_tone: PaperBorderTone,
    /// 相纸留白是否叠加经典暗房内细黑边；仅 `Paper` 生效，默认 `true`，其余原值保留。
    #[serde(default = "default_inner_black")]
    pub inner_black: bool,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            style: BorderStyle::None,
            width: DEFAULT_BORDER_WIDTH,
            paper_tone: PaperBorderTone::WarmWhite,
            inner_black: true,
        }
    }
}

/// 构图后的印放暗角（配方 v15，见 docs/specs/vignette.md）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vignette {
    #[default]
    Off,
    Weak,
    Medium,
    Strong,
}

impl Vignette {
    pub const ALL: [Self; 4] = [Self::Off, Self::Weak, Self::Medium, Self::Strong];

    pub const fn corner_ev(self) -> f64 {
        match self {
            Self::Off => 0.0,
            Self::Weak => 0.55,
            Self::Medium => 1.20,
            Self::Strong => 1.95,
        }
    }
}

/// 一张照片的全部参数。
///
/// 除顶层暗角外，各字段对应文件里的一节（`[film]`、`[print]`、`[tone]`、`[curve]`、`[border]`、`[composition]`、`[date_stamp]`）。读文件时缺的节、缺的参数取默认值，
/// 认不得的键报错（规则见 `file.rs`）。默认值是默认一对（Portra 400 印到 Supra Endura）、
/// 曝光滤色全 0、色温色调与影调色彩全 0、曲线恒等直线、光晕 25、颗粒 1.0、边框关闭、完整原图构图、日期印记关闭。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditState {
    pub vignette: Vignette,
    /// 负片（胶片模型规格第 1.2 节 L1、L2 与第 19 节空间效果/颗粒）。
    pub film: Film,
    /// 印放（L3–L5）。
    pub print: Print,
    /// 影调与色彩（胶片模型规格第 27.2、27.3 节，格式第 9 版）。
    pub tone: Tone,
    /// 四通道色调曲线（胶片模型规格第 27.4 节，格式第 12 版）。
    pub curve: ToneCurve,
    /// 胶片边框（`docs/specs/border.md`，格式第 10 版）。
    pub border: Border,
    /// 无损构图与裁剪（`docs/specs/composition.md`，格式第 13 版，照片级状态）。
    pub composition: Composition,
    /// 胶片日期印记模式（`docs/specs/date-stamp.md`，格式第 14 版，纯风格模式开关；具体时间由照片元数据提供）。
    pub date_stamp: DateStamp,
}

fn default_grain() -> f64 {
    1.0
}

fn default_halation() -> f64 {
    DEFAULT_HALATION
}

/// `[film]`：负片、画幅、负片曝光、入片前的色温色调、光晕与颗粒。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Film {
    /// 胶片的内部编号。找不到对应的胶片包时用默认的渲染，编号原样保留（film-data.md 第 5 节）。
    pub stock: String,
    /// 画幅（胶片模型规格第 19.1 节）：照片的长边对上这种底片的长边，空间效果和颗粒按它换算尺度。
    pub frame: Frame,
    /// 照片级自动测光基准，单位是档（格式第 11 版，D-36）：入片测光写入此字段，让用户侧
    /// `exposure` 滑块从 `0.00` 起步；预设与配方链接不携带此基准（为 `0.0`），仅单张照片的
    /// `.komo` 附属文件持久化保存。有效范围 ±[`EXPOSURE_LIMIT`]。
    pub base_exposure: f64,
    /// 用户负片曝光调整，单位是档：相对 `base_exposure` 的偏移（0 为自动测光基准），
    /// 送入胶片模型 L1 的总有效曝光为 `base_exposure + exposure`（场景光乘 2^(base_exposure + exposure)），
    /// 有效范围 ±[`EXPOSURE_LIMIT`]（胶片模型规格第 1.5 节；第 1 版的 `[exposure] ev`）。
    pub exposure: f64,
    /// 色温：入片前相对的 Bradford 色适应，正为暖，0 是不调整，有效范围 ±[`WB_LIMIT`]
    /// （胶片模型规格第 27.1 节，格式第 9 版）。黑白负片不看它，原值保留。
    pub temperature: f64,
    /// 色调：正为偏品、负为偏绿，有效范围 ±[`WB_LIMIT`]（第 27.1 节）。黑白负片不看它，原值保留。
    pub tint: f64,
    /// 片基反射光晕：0 关闭，默认 [`DEFAULT_HALATION`]，有效范围 [0, [`HALATION_LIMIT`]]
    /// （第 19.2 节；第 3–8 版是倍率，读的时候乘 25）。
    #[serde(default = "default_halation")]
    pub halation: f64,
    /// 物理颗粒强度倍率：1.0 为标称物理值，0.0 关闭，有效范围 [0, [`EFFECT_LIMIT`]]（D-35）。
    #[serde(default = "default_grain")]
    pub grain: f64,
    /// 镜头色滤镜：只对黑白负片起作用，别的胶片原样保留（胶片模型规格第 22.2 节，格式第 5 版）。
    pub bw_filter: BwFilter,
}

/// `[print]`：相纸、印放曝光和滤色（胶片模型规格第 13.2 节）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Print {
    /// 彩色相纸、电影正片或内置底片直扫档案（`direct-scan-standard` / `direct-scan-soft`）的内部编号（彩色负片用）。
    pub paper: String,
    /// 黑白相纸的内部编号（黑白负片用，和 `paper` 分开存，格式第 5 版，film-data.md 第 5.3 节）。
    pub bw_paper: String,
    /// 黑白相纸的反差号数：−1 是 00 号，有效范围 [[`BW_GRADE_MIN`], [`BW_GRADE_MAX`]]（第 22.7 节）。
    pub bw_grade: f64,
    /// 实体反射相纸表面质感（彩色与黑白反射相纸生效，电影正片/底片直扫/反转片忽略并保留原值，第 25.2 节，格式第 8 版）。
    pub surface: PrintSurface,
    /// 印放曝光，档，0 是自动平衡的曝光，有效范围 ±[`EXPOSURE_LIMIT`]。
    pub exposure: f64,
    /// 印放滤色，CC，0 是自动平衡的滤色，有效范围 ±[`FILTER_LIMIT`]。
    pub cyan: f64,
    pub magenta: f64,
    pub yellow: f64,
}

/// `[tone]`：影调与色彩（胶片模型规格第 27.2、27.3 节，格式第 9 版）。全 0 时各路径逐位不变。
///
/// 黑白负片只看 `highlights`、`shadows`，其余原值保留（第 27 节的生效矩阵）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tone {
    /// 反差，有效范围 ±[`TONE_LIMIT`]（第 27.2 节）。
    pub contrast: f64,
    /// 高光，左暗右亮，有效范围 ±[`TONE_LIMIT`]。
    pub highlights: f64,
    /// 阴影，左暗右亮，有效范围 ±[`TONE_LIMIT`]。
    pub shadows: f64,
    /// 色彩（Oklab 彩度倍率），有效范围 ±[`TONE_LIMIT`]（第 27.3 节）。
    pub saturation: f64,
    /// 色彩深度：只压深高饱和区域，有效范围 [0, [`COLOR_DEPTH_LIMIT`]]（第 27.3 节）。
    pub color_depth: f64,
}

impl Film {
    /// 送入胶片模型 L1 的总有效负片曝光（档）：自动测光基准 + 用户相对调整。
    ///
    /// 引擎底层仍严格以 `0.0` 表示工作空间 0.18 灰落在手册 `Log H Ref`；
    /// 界面把自动测光值标定为用户的 `0.00`，即把测光值记入 `base_exposure`、由用户从 `exposure = 0.0` 起调。
    pub fn effective_exposure(&self) -> f64 {
        self.base_exposure + self.exposure
    }
}

impl Default for Film {
    fn default() -> Self {
        Self {
            stock: DEFAULT_NEGATIVE.to_string(),
            frame: Frame::F135,
            base_exposure: 0.0,
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            halation: DEFAULT_HALATION,
            grain: 1.0,
            bw_filter: BwFilter::None,
        }
    }
}

impl Default for Print {
    fn default() -> Self {
        Self {
            paper: DEFAULT_PAPER.to_string(),
            bw_paper: DEFAULT_BW_PAPER.to_string(),
            bw_grade: DEFAULT_BW_GRADE,
            surface: PrintSurface::Clean,
            exposure: 0.0,
            cyan: 0.0,
            magenta: 0.0,
            yellow: 0.0,
        }
    }
}

impl EditState {
    /// 检查每个参数都在有效范围内。读文件和写文件时都会检查。
    ///
    /// 都必须是有限数（TOML 能写 `nan`、`inf`），各参数的范围写在胶片模型规格第 1.5、13.2、19、27 节
    /// 和 `film-data.md` 第 5.7 节。胶片、相纸的编号不在这里查：找不到时照样渲染（用默认的）并原样保存。
    pub fn validate(&self) -> Result<(), InvalidParam> {
        within(
            "film.base_exposure",
            self.film.base_exposure,
            EXPOSURE_LIMIT,
        )?;
        within("film.exposure", self.film.exposure, EXPOSURE_LIMIT)?;
        within("film.temperature", self.film.temperature, WB_LIMIT)?;
        within("film.tint", self.film.tint, WB_LIMIT)?;
        within_range("film.halation", self.film.halation, 0.0, HALATION_LIMIT)?;
        within_range("film.grain", self.film.grain, 0.0, EFFECT_LIMIT)?;
        within_range(
            "print.bw_grade",
            self.print.bw_grade,
            BW_GRADE_MIN,
            BW_GRADE_MAX,
        )?;
        within("print.exposure", self.print.exposure, EXPOSURE_LIMIT)?;
        within("print.cyan", self.print.cyan, FILTER_LIMIT)?;
        within("print.magenta", self.print.magenta, FILTER_LIMIT)?;
        within("print.yellow", self.print.yellow, FILTER_LIMIT)?;
        within("tone.contrast", self.tone.contrast, TONE_LIMIT)?;
        within("tone.highlights", self.tone.highlights, TONE_LIMIT)?;
        within("tone.shadows", self.tone.shadows, TONE_LIMIT)?;
        within("tone.saturation", self.tone.saturation, TONE_LIMIT)?;
        within_range(
            "tone.color_depth",
            self.tone.color_depth,
            0.0,
            COLOR_DEPTH_LIMIT,
        )?;
        self.curve
            .validate()
            .map_err(|(key, reason)| InvalidParam { key, reason })?;
        within_range(
            "border.width",
            self.border.width,
            BORDER_WIDTH_MIN,
            BORDER_WIDTH_MAX,
        )?;
        self.composition
            .validate()
            .map_err(|(key, reason)| InvalidParam { key, reason })
    }

    /// 构造用于跨照片复制/共享的纯风格副本：剥离单张照片级状态（`film.base_exposure` 与 `composition`）。
    pub fn stripped_for_style_copy(&self) -> Self {
        let mut copy = self.clone();
        copy.film.base_exposure = 0.0;
        copy.composition = Composition::default();
        copy
    }

    /// 将外部风格 `style` 应用到当前照片：保留当前照片自身的 `film.base_exposure`、`film.exposure` 与 `composition`。
    pub fn apply_style(&self, style: &Self) -> Self {
        let mut next = style.clone();
        next.film.base_exposure = self.film.base_exposure;
        next.film.exposure = self.film.exposure;
        next.composition = self.composition;
        next
    }

    /// 仅复位构图参数为完整原图，保留全部胶片、印放、影调、曲线与边框调色参数。
    pub fn reset_composition(&mut self) {
        self.composition.reset();
    }
}

/// `value` 是有限数，并且在 [−limit, limit] 里。
fn within(key: &'static str, value: f64, limit: f64) -> Result<(), InvalidParam> {
    let reason = if !value.is_finite() {
        format!("{value} 不是有限数")
    } else if value.abs() > limit {
        format!("{value} 超出范围 ±{limit}")
    } else {
        return Ok(());
    };
    Err(InvalidParam { key, reason })
}

/// `value` 是有限数，并且在 [min, max] 里。
fn within_range(key: &'static str, value: f64, min: f64, max: f64) -> Result<(), InvalidParam> {
    let reason = if !value.is_finite() {
        format!("{value} 不是有限数")
    } else if value < min || value > max {
        format!("{value} 超出范围 [{min}, {max}]")
    } else {
        return Ok(());
    };
    Err(InvalidParam { key, reason })
}

/// 某个参数的值不在有效范围内。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidParam {
    /// 参数在文件里的位置，例如 `film.exposure`。
    pub key: &'static str,
    /// 哪里不对。
    pub reason: String,
}

impl InvalidParam {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        "edit.invalid_param"
    }
}

impl fmt::Display for InvalidParam {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "参数 {}：{}", self.key, self.reason)
    }
}

impl std::error::Error for InvalidParam {}

#[cfg(test)]
mod tests;
