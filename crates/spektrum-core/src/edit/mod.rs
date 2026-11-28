//! 编辑状态：一张照片的全部参数是一个可以保存的值。
//!
//! - [`EditState`]：参数本身。普通的值，可以克隆、比较；渲染时整个交给流水线
//!   （[`crate::pipeline`]），每个环节只读属于自己的那一节。
//! - [`History`]：撤销和重做只是换值，不限步数（UX-03）。
//! - [`to_toml`]、[`from_toml`]：存成 TOML 文本。参数附属文件、预设、复制设置都用这一种格式
//!   （UX-04、UX-07）；文件放在哪里由外壳决定。格式规则见 `file.rs` 开头和
//!   `docs/architecture.md` 第 3 节。
//!
//! 格式第 8 版（2026-11-27，成片质量升级 Phase 3，D-28 / D-41）：`[print]` 新增反射相纸表面质感
//! `surface`（`clean` / `glossy` / `lustre` / `matte`，默认 `clean`，同时适用于彩色与黑白反射相纸，
//! `docs/specs/film-data.md` 第 5.6 节）。各版的变化见 `file.rs` 开头。

mod file;
mod history;
pub mod param;

pub use file::{FORMAT_VERSION, FileError, Loaded, from_toml, to_toml};
pub use history::History;
pub use param::{EFFECT, FILTER, GRADE, NEGATIVE_EXPOSURE, PRINT_EXPOSURE, ParamSpec, ValueStyle};

use std::fmt;

use crate::film::{
    BW_GRADE_MAX, BW_GRADE_MIN, BwFilter, DEFAULT_BW_GRADE, DEFAULT_BW_PAPER, DEFAULT_NEGATIVE,
    DEFAULT_PAPER, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT, Frame, PrintSurface, SceneLight,
};

use serde::{Deserialize, Serialize};

/// 一张照片的全部参数。
///
/// 每个字段对应文件里的一节（`[film]`、`[print]`）。读文件时缺的节、缺的参数取默认值，
/// 认不得的键报错（规则见 `file.rs`）。默认值是默认一对（Portra 400 印到 Supra Endura）、
/// 曝光滤色全 0、空间与颗粒强度均为 1.0。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditState {
    /// 负片（胶片模型规格第 1.2 节 L1、L2 与第 19 节空间效果/颗粒）。
    pub film: Film,
    /// 印放（L3–L5）。
    pub print: Print,
}

fn default_effect() -> f64 {
    1.0
}

/// `[film]`：负片、画幅、场景光源、负片曝光和空间/颗粒强度倍率。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Film {
    /// 胶片的内部编号。找不到对应的胶片包时用默认的渲染，编号原样保留（film-data.md 第 5 节）。
    pub stock: String,
    /// 画幅（胶片模型规格第 19.1 节）：照片的长边对上这种底片的长边，空间效果和颗粒按它换算尺度。
    pub frame: Frame,
    /// 场景光源（胶片模型规格第 4.5 节）：默认匹配胶片的标定光源，选别的会偏色。
    pub light: SceneLight,
    /// 负片曝光，单位是档：场景光乘 2^exposure，0 是不调整，有效范围 ±[`EXPOSURE_LIMIT`]
    /// （胶片模型规格第 1.5 节；第 1 版的 `[exposure] ev`）。
    pub exposure: f64,
    /// 片基反射光晕强度倍率：1.0 为标称物理值，0.0 关闭，有效范围 [0, [`EFFECT_LIMIT`]]（D-35）。
    #[serde(default = "default_effect")]
    pub halation: f64,
    /// DIR 耦合剂效应强度倍率：1.0 为标称物理值，0.0 关闭，有效范围 [0, [`EFFECT_LIMIT`]]（D-35）。
    #[serde(default = "default_effect")]
    pub dir: f64,
    /// 物理颗粒强度倍率：1.0 为标称物理值，0.0 关闭，有效范围 [0, [`EFFECT_LIMIT`]]（D-35）。
    #[serde(default = "default_effect")]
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

impl Default for Film {
    fn default() -> Self {
        Self {
            stock: DEFAULT_NEGATIVE.to_string(),
            frame: Frame::F135,
            light: SceneLight::Matched,
            exposure: 0.0,
            halation: 1.0,
            dir: 1.0,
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
    /// 都必须是有限数（TOML 能写 `nan`、`inf`），各参数的范围写在胶片模型规格第 1.5、13.2、19 节。
    /// 胶片、相纸的编号不在这里查：找不到时照样渲染（用默认的）并原样保存。
    pub fn validate(&self) -> Result<(), InvalidParam> {
        within("film.exposure", self.film.exposure, EXPOSURE_LIMIT)?;
        within_range("film.halation", self.film.halation, 0.0, EFFECT_LIMIT)?;
        within_range("film.dir", self.film.dir, 0.0, EFFECT_LIMIT)?;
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
        within("print.yellow", self.print.yellow, FILTER_LIMIT)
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
