//! 编辑状态：一张照片的全部参数是一个可以保存的值。
//!
//! - [`EditState`]：参数本身。普通的值，可以克隆、比较；渲染时整个交给流水线
//!   （[`crate::pipeline`]），每个环节只读属于自己的那一节。
//! - [`History`]：撤销和重做只是换值，不限步数（UX-03）。
//! - [`to_toml`]、[`from_toml`]：存成 TOML 文本。参数附属文件、预设、复制设置都用这一种格式
//!   （UX-04、UX-07）；文件放在哪里由外壳决定。格式规则见 `file.rs` 开头和
//!   `docs/architecture.md` 第 3 节。
//!
//! 格式第 2 版（M3）：胶片环节的参数，`[film]`（负片和负片曝光）和 `[print]`（相纸、印放曝光、
//! 滤色），胶片、相纸存内部编号（SIM-06，`docs/specs/film-data.md` 第 5 节）。

mod file;
mod history;

pub use file::{FORMAT_VERSION, FileError, Loaded, from_toml, to_toml};
pub use history::History;

use std::fmt;

use crate::film::{DEFAULT_NEGATIVE, DEFAULT_PAPER, EXPOSURE_LIMIT, FILTER_LIMIT};

use serde::{Deserialize, Serialize};

/// 一张照片的全部参数。
///
/// 每个字段对应文件里的一节（`[film]`、`[print]`）。读文件时缺的节、缺的参数取默认值，
/// 认不得的键报错（规则见 `file.rs`）。默认值是第一对（Portra 400 印到 Endura Premier）、不调整。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditState {
    /// 负片（胶片模型规格第 1.2 节 L1、L2）。
    pub film: Film,
    /// 印放（L3–L5）。
    pub print: Print,
}

/// `[film]`：负片和负片曝光。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Film {
    /// 胶片的内部编号。找不到对应的胶片包时用默认的渲染，编号原样保留（film-data.md 第 5 节）。
    pub stock: String,
    /// 负片曝光，单位是档：场景光乘 2^exposure，0 是不调整，有效范围 ±[`EXPOSURE_LIMIT`]
    /// （胶片模型规格第 1.5 节；第 1 版的 `[exposure] ev`）。
    pub exposure: f64,
}

/// `[print]`：相纸、印放曝光和滤色（胶片模型规格第 13.2 节）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Print {
    /// 相纸的内部编号。
    pub paper: String,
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
            exposure: 0.0,
        }
    }
}

impl Default for Print {
    fn default() -> Self {
        Self {
            paper: DEFAULT_PAPER.to_string(),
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
    /// 都必须是有限数（TOML 能写 `nan`、`inf`），各参数的范围写在胶片模型规格第 1.5、13.2 节。
    /// 胶片、相纸的编号不在这里查：找不到时照样渲染（用默认的）并原样保存。
    pub fn validate(&self) -> Result<(), InvalidParam> {
        within("film.exposure", self.film.exposure, EXPOSURE_LIMIT)?;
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

/// 某个参数的值不在有效范围内。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidParam {
    /// 参数在文件里的位置，例如 `film.exposure`。
    pub key: &'static str,
    /// 哪里不对。
    pub reason: String,
}

impl fmt::Display for InvalidParam {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "参数 {}：{}", self.key, self.reason)
    }
}

impl std::error::Error for InvalidParam {}

#[cfg(test)]
mod tests;
