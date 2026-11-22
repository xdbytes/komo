//! 编辑状态：一张照片的全部参数是一个可以保存的值。
//!
//! - [`EditState`]：参数本身。普通的值，可以克隆、比较；渲染时整个交给流水线
//!   （[`crate::pipeline`]），每个环节只读属于自己的那一节。
//! - [`History`]：撤销和重做只是换值，不限步数（UX-03）。
//! - [`to_toml`]、[`from_toml`]：存成 TOML 文本。参数附属文件、预设、复制设置都用这一种格式
//!   （UX-04、UX-07）；文件放在哪里由外壳决定。格式规则见 `file.rs` 开头和
//!   `docs/architecture.md` 第 3 节。
//!
//! 目前只有占位的曝光。胶片和相纸的参数随胶片模型规格第二轮和胶片数据格式加（M3），胶片、相纸存
//! 内部编号（SIM-06）。

mod file;
mod history;

pub use file::{FORMAT_VERSION, FileError, Loaded, from_toml, to_toml};
pub use history::History;

use std::fmt;

use crate::exposure::EV_LIMIT;

use serde::{Deserialize, Serialize};

/// 一张照片的全部参数。
///
/// 每个字段对应文件里的一节（`[exposure]` 等）。读文件时缺的节、缺的参数取默认值，
/// 认不得的键报错（规则见 `file.rs`）。默认值就是“不调整”。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditState {
    /// 曝光（占位，M2）。
    pub exposure: Exposure,
}

/// 曝光参数（占位）。M2 的占位流水线里，曝光环节读这一节；
/// 它就是胶片流水线的负片曝光：格式第 2 版改名为 `[film] exposure`，读第 1 版时把值搬过去
/// （`docs/specs/film-model.md` 第 1.5 节，D-21）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Exposure {
    /// 曝光补偿，单位是档（EV）：+1 档光量加倍，0 是不调整。有效范围 ±[`EV_LIMIT`]
    /// （曝光规格第 2 节）。
    pub ev: f64,
}

impl EditState {
    /// 检查每个参数都在有效范围内。读文件和写文件时都会检查。
    ///
    /// 都必须是有限数（TOML 能写 `nan`、`inf`），各参数的范围写在对应环节的规格里：
    /// 曝光见 `docs/specs/exposure.md` 第 2 节。
    pub fn validate(&self) -> Result<(), InvalidParam> {
        within("exposure.ev", self.exposure.ev, EV_LIMIT)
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
    /// 参数在文件里的位置，例如 `exposure.ev`。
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
