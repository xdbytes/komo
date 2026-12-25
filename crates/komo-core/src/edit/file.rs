//! 编辑状态的 TOML 文本格式。参数附属文件、预设、复制设置都用它（UX-04、UX-07）。
//!
//! 第 9 版写出来是这样：
//!
//! ```toml
//! format = 9
//! app = "0.1.0"
//!
//! [film]
//! stock = "kodak-portra-400"
//! frame = "135"
//! exposure = 0.5
//! temperature = 0.0
//! tint = 0.0
//! halation = 25.0
//! grain = 1.0
//! bw_filter = "none"
//!
//! [print]
//! paper = "kodak-supra-endura"
//! bw_paper = "ilford-multigrade-v-rc"
//! bw_grade = 2.0
//! surface = "clean"
//! exposure = 0.0
//! cyan = 0.0
//! magenta = 0.0
//! yellow = 0.0
//!
//! [tone]
//! contrast = 0.0
//! highlights = 0.0
//! shadows = 0.0
//! saturation = 0.0
//! color_depth = 0.0
//! ```
//!
//! 规则（和 `docs/architecture.md` 第 3 节一致）：
//!
//! - `format`：格式版本，整数。写出的内容有任何变化（加参数、删参数、改名、改单位或含义）
//!   都要把 [`FORMAT_VERSION`] 加一，同时改测试里的格式样本（`tests.rs` 的 `FORMAT_9_SAMPLE`），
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
//! - 第 2 版（M3，胶片流水线换掉占位流水线）：`[exposure] ev` 改名为 `[film] exposure`（含义不变：
//!   场景光乘 2^ev，D-21）；加上 `[film] stock`、`[print] paper、exposure、cyan、magenta、yellow`
//!   （`docs/specs/film-data.md` 第 5 节）。读第 1 版时把 `ev` 搬过去，其余取默认值。
//! - 第 3 版（M4，空间效果与颗粒，D-34、D-35）：`[film]` 新增 `halation`、`dir`、`grain`（默认 1.0），
//!   默认相纸换为 `kodak-portra-endura`（`docs/specs/film-data.md` 第 5.1 节）。读第 1、2 版时
//!   缺省字段自动取默认值，原 `paper` 保留。
//! - 第 4 版（120 画幅，SIM-03）：`[film]` 新增画幅 `frame`（`135`、`6x6`、`6x7`、`6x9`，默认 `135`，
//!   `docs/specs/film-data.md` 第 5.2 节）。读旧版时缺省取 135。
//! - 第 5 版（阶段 3 黑白，D-39）：`[film]` 新增镜头滤镜 `bw_filter`（`none`、`yellow`、`orange`、`red`、
//!   `green`，默认 `none`），`[print]` 新增黑白相纸 `bw_paper`（默认 `ilford-multigrade-v-rc`，和彩色
//!   `paper` 分开存）和反差号数 `bw_grade`（[−1, 5]，−1 是 00 号，默认 2，`docs/specs/film-data.md`
//!   第 5.3 节）。只加参数，读旧版时三项取默认值，不用迁移代码。
//! - 第 6 版（第 3 批：半格、Super 16、场景光源，SIM-03）：`frame` 多 `super16`、`half` 两个编号，`[film]`
//!   新增场景光源 `light`（`matched`、`D55`、`D65`、`blackbody-3200`、`A`，默认 `matched`，
//!   `docs/specs/film-data.md` 第 5.4 节）。读旧版时缺省取 `matched`。
//! - 第 7 版（成片质量升级 Phase 1，D-41）：默认相纸修订为 `kodak-supra-endura`（修订 D-34），`[print] paper`
//!   新增识别引擎内置底片直扫编号 `direct-scan-standard` / `direct-scan-soft`（`docs/specs/film-data.md`
//!   第 5.5 节）。读第 1–6 版文件时，原文件里写明的 `paper` 原样保留。
//! - 第 8 版（成片质量升级 Phase 3，D-28 / D-41）：`[print]` 新增实体反射相纸表面质感 `surface`
//!   （`clean`、`glossy`、`lustre`、`matte`，默认 `clean`，同时适用于彩色与黑白反射相纸，
//!   `docs/specs/film-data.md` 第 5.6 节）。只加参数，读第 1–7 版文件时缺省取 `clean`，不用迁移代码。
//! - 第 9 版（基础调参，D-43）：`[film]` 加色温 `temperature`、色调 `tint`（默认 0），去掉场景光源 `light`
//!   和 `dir`（DIR 恒按标称 1.0 运行），光晕 `halation` 由倍率改为 0–100 刻度（默认 25）；新开 `[tone]` 节放
//!   `contrast`、`highlights`、`shadows`、`saturation`、`color_depth`（默认 0，`docs/specs/film-data.md`
//!   第 5.7 节）。读第 1–8 版时由 [`migrate_8_to_9`] 静默去掉 `light`、`dir`，旧 `halation` 乘 25。
//! - 第 10 版（胶片边框，`docs/specs/border.md`）：新开 `[border]` 节放 `style`（默认 `none`）、
//!   `width`（`[0.5, 2.0]`，默认 `1.0`）、`paper_tone`（默认 `warm_white`）与 `inner_black`（默认 `true`）。
//!   只加参数，读第 1–9 版文件时缺省自动取默认值，不用迁移代码。
//! - 第 11 版（自动测光归零基准，D-36）：`[film]` 新增照片级测光基准 `base_exposure`（默认 `0.0`），
//!   让用户侧 `exposure` 以自动测光结果为 `0.00` 起点、引擎 L1 有效曝光为 `base_exposure + exposure`；
//!   预设与配方链接写 `base_exposure = 0.0`，单张照片的 `.komo` 附属文件持久化保存。
//!   只加参数，读第 1–10 版文件时缺省自动取 `0.0`，不用迁移代码。
//! - 第 12 版（四通道色调曲线，`docs/specs/film-model.md` 第 27.4 节）：新开 `[curve]` 节放
//!   `rgb`、`r`、`g`、`b` 控制点列表（各通道默认 `[[0.0, 0.0], [1.0, 1.0]]`，2–16 个点，横坐标严格递增）。
//!   只加参数，读第 1–11 版文件时缺省自动取默认恒等直线，不用迁移代码。
//! - 第 13 版（无损构图与裁剪，`docs/specs/composition.md` v1，EDIT-01 / D-46）：新开 `[composition]` 节放
//!   `crop`（原片归一化 `[l, t, r, b]`）、`mirror_x`、`quarter_turns`（0..=3）、`straighten_degrees`（±45°）
//!   与可选 `aspect`（`[w, h]`）。只加参数，读第 1–12 版文件时缺省自动取默认完整原图，不用迁移代码。
//! - 第 14 版（胶片日期印记，`docs/specs/date-stamp.md` v1，CAM-04 / D-48）：新开 `[date_stamp]` 节放
//!   `mode`（`off` / `date` / `date_time`，默认 `off`）。只加参数，读第 1–13 版文件时缺省自动取 `off`，
//!   不用迁移代码；具体拍摄时间由照片元数据独立提供，不写入配方风格字段。
//! - 第 15 版：顶层 vignette，缺省 off。参见 docs/specs/vignette.md。
//! - 第 16 版（2026-12-20，成片域双尺度结构颗粒重构，D-50）：移除 `[film] frame` 与 `[film] grain`，
//!   新开独立节 `[grain]`（`roughness`: `off` / `weak` / `medium` / `strong`，默认 `weak`；
//!   `size`: `small` / `medium` / `large`，默认 `small`）。读第 1–15 版时由 [`migrate_15_to_16`]
//!   静默移除旧 `film.frame`、`film.grain`，新颗粒直接取默认值 `weak + small`。
//! - 第 17 版（2026-12-22，推荐相纸重定，D-54）：键不变，默认相纸换为 `kodak-portra-endura`，各卷的推荐相纸
//!   跟着换（`docs/specs/film-data.md` 第 5.13 节）。读第 1–16 版时，型号归一之后，相纸正好等于这卷旧推荐的
//!   换成新推荐（[`migrate_16_to_17`]），界面上仍是“自动跟随”；其他相纸（含直扫）原样保留。
//! - 第 18 版（2026-12-23，颗粒只留一个参数，D-56）：`[grain]` 去掉 `size`，只剩 `roughness`；`weak` 改为这款
//!   胶卷的现实颗粒，`medium` / `strong` 是把底片多放大 √2 / 2 倍（`docs/specs/film-data.md` 第 5.14 节）。
//!   读第 16、17 版时保留 `roughness`、静默丢掉 `size`（[`migrate_17_to_18`]）；更早的仍取默认 `weak`。
//! - 第 19 版（2026-12-25，颗粒三档上移一级，D-57）：键不变，`weak` / `medium` / `strong` 改为把底片多放大
//!   √2 / 2 / 2√2 倍（`docs/specs/film-data.md` 第 5.15 节）。读第 16–18 版时 `medium` 改成 `weak`、`strong`
//!   改成 `medium`，放大倍数不变（[`migrate_18_to_19`]）；`weak`（原 1 倍）没有对应的档，仍是 `weak`。

use std::fmt;

use serde::Serialize;

use super::{EditState, InvalidParam};

/// 这个程序读写的格式版本。改了格式就加一，规则见本文件开头。
pub const FORMAT_VERSION: u32 = 19;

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

    // 迁移：按 `format` 逐版把 `table` 改成当前版的样子（n−1 → n 各写一个函数）。
    if format < 2 {
        migrate_1_to_2(&mut table)?;
    }
    if format < 9 {
        migrate_8_to_9(&mut table)?;
    }
    if format < 16 {
        migrate_15_to_16(&mut table);
    }
    if format < 18 {
        migrate_17_to_18(&mut table);
    }
    if format < 19 {
        migrate_18_to_19(&mut table);
    }

    let mut state: EditState = table.try_into().map_err(FileError::Params)?;
    for id in [&mut state.film.stock, &mut state.print.paper] {
        let canonical = crate::film::canonical_stock_id(id);
        if canonical != *id {
            *id = canonical.to_string();
        }
    }
    if format < 17 {
        migrate_16_to_17(&mut state);
    }
    state.validate().map_err(FileError::Invalid)?;
    Ok(Loaded { state, format, app })
}

/// 第 1 版 → 第 2 版：`[exposure] ev` 搬到 `[film] exposure`。第 1 版的 `[exposure]` 只认 `ev`。
fn migrate_1_to_2(table: &mut toml::Table) -> Result<(), FileError> {
    #[derive(Default, serde::Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct ExposureV1 {
        ev: Option<toml::Value>,
    }
    let Some(exposure) = table.remove("exposure") else {
        return Ok(());
    };
    let exposure: ExposureV1 = exposure.try_into().map_err(FileError::Params)?;
    if let Some(ev) = exposure.ev {
        let mut film = toml::Table::new();
        film.insert("exposure".to_string(), ev);
        table.insert("film".to_string(), toml::Value::Table(film));
    }
    Ok(())
}

/// 第 3–8 版光晕倍率的有效上限（原来的 `EFFECT_LIMIT`）。
const HALATION_MULTIPLIER_LIMIT_V8: f64 = 5.0;

/// 第 3–8 版的光晕倍率换到第 9 版的 0–100 刻度要乘的数（旧默认 1.0 → 25）。
const HALATION_MULTIPLIER_TO_V9: f64 = 25.0;

/// 第 1–8 版 → 第 9 版（`docs/specs/film-data.md` 第 5.7 节）：`[film]` 里的 `light`、`dir` 静默去掉；
/// 旧的光晕倍率（有限、在 [0, 5] 里）乘 25、夹到 [0, 100]。缺的 `temperature`、`tint` 和整个 `[tone]`
/// 节读的时候取默认值，不用这里管。
fn migrate_8_to_9(table: &mut toml::Table) -> Result<(), FileError> {
    let Some(toml::Value::Table(film)) = table.get_mut("film") else {
        // 没有 `[film]` 节（全取默认值），或者 `film` 不是表（读参数时按类型错误报）。
        return Ok(());
    };
    film.remove("light");
    film.remove("dir");
    let old = match film.get("halation") {
        Some(toml::Value::Float(v)) => *v,
        Some(toml::Value::Integer(v)) => *v as f64,
        // 不是数：留给读参数时按类型错误报。
        _ => return Ok(()),
    };
    if !old.is_finite() || !(0.0..=HALATION_MULTIPLIER_LIMIT_V8).contains(&old) {
        return Err(FileError::Invalid(InvalidParam {
            key: "film.halation",
            reason: format!("{old} 超出第 3–8 版的倍率范围 [0, {HALATION_MULTIPLIER_LIMIT_V8}]"),
        }));
    }
    let new = (old * HALATION_MULTIPLIER_TO_V9).clamp(0.0, 100.0);
    film.insert("halation".to_string(), toml::Value::Float(new));
    Ok(())
}

/// 第 1–15 版 → 第 16 版（D-50）：静默丢弃已移除的 `[film] frame` 与 `[film] grain`，
/// 新颗粒节 `[grain]` 缺省自动取默认值。
fn migrate_15_to_16(table: &mut toml::Table) {
    let Some(toml::Value::Table(film)) = table.get_mut("film") else {
        return;
    };
    film.remove("frame");
    film.remove("grain");
}

/// 第 16、17 版 → 第 18 版（D-56）：静默丢弃 `[grain] size`，`roughness` 原样保留。
fn migrate_17_to_18(table: &mut toml::Table) {
    if let Some(toml::Value::Table(grain)) = table.get_mut("grain") {
        grain.remove("size");
    }
}

/// 第 18 版 → 第 19 版（D-57）：三档上移一级，原来的 `medium`、`strong` 改名，放大倍数不变。
fn migrate_18_to_19(table: &mut toml::Table) {
    if let Some(toml::Value::Table(grain)) = table.get_mut("grain")
        && let Some(toml::Value::String(roughness)) = grain.get_mut("roughness")
    {
        match roughness.as_str() {
            "medium" => *roughness = "weak".to_string(),
            "strong" => *roughness = "medium".to_string(),
            _ => {}
        }
    }
}

/// 第 1–16 版 → 第 17 版（D-54）：相纸等于这卷旧推荐的，换成新推荐。两边的编号是当时的历史值，以后推荐再变
/// 也不改这里。反转片、黑白负片和认不得的编号没有自己的推荐，旧推荐就是旧的库默认相纸；三款电影负片的推荐
/// 没有变（VISION 2383）。型号要先归一（[`crate::film::canonical_stock_id`]）。
fn migrate_16_to_17(state: &mut EditState) {
    const PORTRA: &str = "kodak-portra-endura";
    const SUPRA: &str = "kodak-supra-endura";
    const PREMIER: &str = "kodak-endura-premier";
    const EVER_BEAUTY: &str = "fujicolor-ever-beauty-type-ii";
    let (old, new) = match state.film.stock.as_str() {
        "kodak-ektar-100" | "kodak-gold-200" | "kodak-ultramax-400" | "kodak-pro-image-100" => {
            (PREMIER, SUPRA)
        }
        "fujicolor-pro-400h" => (SUPRA, EVER_BEAUTY),
        "fujicolor-pro-160c" | "fujicolor-superia-xtra-400" => (PREMIER, EVER_BEAUTY),
        "kodak-vision3-500t" | "fujifilm-reala-500d" | "fujifilm-eterna-vivid-160" => return,
        _ => (SUPRA, PORTRA),
    };
    if state.print.paper == old {
        state.print.paper = new.to_string();
    }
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

impl FileError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Syntax(_) => "edit.file.syntax",
            Self::MissingFormat => "edit.file.missing_format",
            Self::FormatNotInteger => "edit.file.format_not_integer",
            Self::NewerFormat { .. } => "edit.file.newer_format",
            Self::UnsupportedFormat { .. } => "edit.file.unsupported_format",
            Self::AppNotString => "edit.file.app_not_string",
            Self::Params(_) => "edit.file.params",
            Self::Invalid(error) => error.code(),
        }
    }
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
