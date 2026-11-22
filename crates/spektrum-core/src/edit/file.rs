//! 编辑状态的 TOML 文本格式。参数附属文件、预设、复制设置都用它（UX-04、UX-07）。
//!
//! 第 1 版写出来是这样：
//!
//! ```toml
//! format = 1
//! app = "0.1.0"
//!
//! [exposure]
//! ev = 0.5
//! ```
//!
//! 规则（和 `docs/architecture.md` 第 3 节一致）：
//!
//! - `format`：格式版本，整数。写出的内容有任何变化（加参数、删参数、改名、改单位或含义）
//!   都要把 [`FORMAT_VERSION`] 加一，同时改测试里的格式样本（`tests.rs` 的 `FORMAT_1_SAMPLE`），
//!   并在本文件写明这一版改了什么。版本号不加，旧程序读到新文件就可能悄悄丢参数。
//! - `app`：写入它的程序版本，由外壳给出。只做记录，读的时候不看，缺了也能读。
//! - 读到比 [`FORMAT_VERSION`] 新的格式：报 [`FileError::NewerFormat`]。外壳不能覆盖这样的文件，
//!   否则新版本写的参数会丢。
//! - 读到旧格式：逐版迁移到当前版本，迁移代码写在 [`from_toml`] 里标出的位置。
//!   只加参数的那一版不用写迁移代码：缺的参数本来就取默认值。
//! - 缺的节、缺的参数取默认值；认不得的键报错，不悄悄丢掉；数值必须是有限数（[`EditState::validate`]）。
//!
//! 各版的变化：
//!
//! - 第 1 版（M2）：只有占位的 `[exposure] ev`。

use std::fmt;

use serde::Serialize;

use super::{EditState, InvalidParam};

/// 这个程序读写的格式版本。改了格式就加一，规则见本文件开头。
pub const FORMAT_VERSION: u32 = 1;

/// 能读的最旧的格式版本。第 1 版就是第一版。
const OLDEST_FORMAT_VERSION: u32 = 1;

/// 写文件时的顶层结构：先写格式版本和程序版本，再写各节参数。
#[derive(Serialize)]
struct Document<'a> {
    format: u32,
    app: &'a str,
    #[serde(flatten)]
    state: &'a EditState,
}

/// 把编辑状态写成 TOML 文本。`app` 是写入它的程序版本，由外壳给出（例如桌面版写
/// `CARGO_PKG_VERSION`）。参数不在有效范围内时返回错误，不写出读不回来的文件。
pub fn to_toml(state: &EditState, app: &str) -> Result<String, InvalidParam> {
    state.validate()?;
    let document = Document {
        format: FORMAT_VERSION,
        app,
        state,
    };
    // 编辑状态里只有表、字符串和有限的数，TOML 都能表示，序列化不会失败。
    Ok(toml::to_string(&document).expect("编辑状态总能写成 TOML"))
}

/// 读出来的文件。
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// 编辑状态，已经迁移到当前格式。
    pub state: EditState,
    /// 文件里写的格式版本（迁移前）。比 [`FORMAT_VERSION`] 小，说明下次保存会升级这个文件。
    pub format: u32,
    /// 文件里写的程序版本；文件里没有时是 `None`。
    pub app: Option<String>,
}

/// 读 TOML 文本：先检查格式版本，必要时迁移，再读出参数并检查范围。
pub fn from_toml(text: &str) -> Result<Loaded, FileError> {
    let mut table: toml::Table = text.parse().map_err(FileError::Syntax)?;

    let format = match table.remove("format") {
        Some(toml::Value::Integer(format)) => format,
        Some(_) => return Err(FileError::FormatNotInteger),
        None => return Err(FileError::MissingFormat),
    };
    if format > i64::from(FORMAT_VERSION) {
        return Err(FileError::NewerFormat { found: format });
    }
    if format < i64::from(OLDEST_FORMAT_VERSION) {
        return Err(FileError::UnsupportedFormat { found: format });
    }
    let format = u32::try_from(format).expect("已经检查过范围");

    let app = match table.remove("app") {
        Some(toml::Value::String(app)) => Some(app),
        Some(_) => return Err(FileError::AppNotString),
        None => None,
    };

    // 迁移：格式升到第 n 版时，在这里按 `format` 逐版把 `table` 改成第 n 版的样子
    // （n−1 → n 各写一个函数）。第 1 版是第一版，现在还没有要迁移的。

    let state: EditState = table.try_into().map_err(FileError::Params)?;
    state.validate().map_err(FileError::Invalid)?;
    Ok(Loaded { state, format, app })
}

/// 读编辑状态文件出的错。
#[derive(Clone, Debug, PartialEq)]
pub enum FileError {
    /// 不是合法的 TOML。
    Syntax(toml::de::Error),
    /// 没有 `format`。
    MissingFormat,
    /// `format` 不是整数。
    FormatNotInteger,
    /// 文件来自更新的程序，格式比 [`FORMAT_VERSION`] 新。外壳不能覆盖这个文件。
    NewerFormat { found: i64 },
    /// 格式版本比能读的最旧的版本还旧（目前就是小于 1）。
    UnsupportedFormat { found: i64 },
    /// `app` 不是字符串。
    AppNotString,
    /// 参数的键或类型不对：认不得的键、类型错误。
    Params(toml::de::Error),
    /// 参数的值不在有效范围内。
    Invalid(InvalidParam),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => write!(f, "不是合法的 TOML：{error}"),
            Self::MissingFormat => write!(f, "缺少格式版本 format"),
            Self::FormatNotInteger => write!(f, "格式版本 format 应该是整数"),
            Self::NewerFormat { found } => write!(
                f,
                "文件的格式版本是 {found}，比本程序支持的 {FORMAT_VERSION} 新，请升级程序"
            ),
            Self::UnsupportedFormat { found } => write!(
                f,
                "文件的格式版本 {found} 太旧，本程序最早支持 {OLDEST_FORMAT_VERSION}"
            ),
            Self::AppNotString => write!(f, "程序版本 app 应该是字符串"),
            Self::Params(error) => write!(f, "参数不对：{error}"),
            Self::Invalid(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Syntax(error) | Self::Params(error) => Some(error),
            Self::Invalid(error) => Some(error),
            _ => None,
        }
    }
}
