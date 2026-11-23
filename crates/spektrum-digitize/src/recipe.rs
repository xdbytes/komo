//! 配方：一份手册要读哪几张图、每张图的坐标轴是什么量、曲线叫什么。手写，放在仓库里
//! （`data/datasheets/<编号>/recipe.toml`），和读出的数据放在一起，谁拿到同一份 PDF 都能重做一遍。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub source: Source,
    #[serde(default)]
    pub figure: Vec<FigureRecipe>,
    #[serde(default)]
    pub compare: Vec<CompareRecipe>,
}

/// 手册的出处（SIM-05）：名称、编号、版本日期、从哪下的、文件的 SHA-256、版权和本数据的许可。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// 本数据的编号，也是目录名，例如 `kodak-portra-400-e4050`。
    pub id: String,
    pub title: String,
    pub publisher: String,
    /// 手册编号，例如 `E-4050`。
    pub publication: String,
    /// 版本日期，按手册上印的，例如 `2025-01`。
    pub edition: String,
    pub url: String,
    pub sha256: String,
    /// 下载日期。
    pub retrieved: String,
    /// 手册上印的版权行。
    pub copyright: String,
    /// 数字化数据本身的许可。
    pub data_license: String,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FigureRecipe {
    /// 图的编号，也是数据文件名，例如 `characteristic`。
    pub id: String,
    /// 图的标题，必须在这一页上找得到（防止页号写错）。
    pub title: String,
    /// 页号，从 1 起。
    pub page: usize,
    /// 在哪个区域里找这张图：[x0, y0, x1, y1]，页面坐标（点）。要包住坐标框和刻度数字，
    /// 不要包进图外的线（标题下的粗线之类）。
    pub region: [f64; 4],
    pub x: AxisRecipe,
    pub y: AxisRecipe,
    /// 右边的第二个纵轴（颗粒度图的 σD）。
    #[serde(default)]
    pub y2: Option<AxisRecipe>,
    pub curves: Vec<CurveRecipe>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AxisRecipe {
    /// 量的名字，例如 `log_exposure`、`density`、`wavelength`。
    pub quantity: String,
    /// 单位，按手册写，例如 `lg(lx·s)`、`nm`。
    pub unit: String,
    #[serde(default)]
    pub scale: Scale,
    /// 刻度数字在框的哪一边。默认：横轴在下，纵轴在左，第二纵轴在右。
    #[serde(default)]
    pub side: Option<Side>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scale {
    #[default]
    Linear,
    /// 刻度按 lg 均匀（MTF 的响应、空间频率，颗粒度的 σD）。
    Log10,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurveRecipe {
    /// 曲线的名字，例如 `red`、`yellow_forming`、`midscale_neutral`。
    pub name: String,
    /// 认曲线：离这个标注（图里的文字，可以是几个词）最近的那条。
    #[serde(default)]
    pub label: Option<String>,
    /// 认曲线：离这个数据坐标点 [x, y] 最近的那条（标注认不准时用）。
    #[serde(default)]
    pub near: Option<[f64; 2]>,
    /// 只在虚线（true）或实线（false）里找。
    #[serde(default)]
    pub dashed: Option<bool>,
    /// 用哪个纵轴：`y`（默认）或 `y2`。
    #[serde(default)]
    pub axis: Option<String>,
}

/// 和另一版手册的位图对照（VISION3 250D：2015 年版矢量，2022 年版位图）。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompareRecipe {
    /// 本配方里的哪张图。
    pub figure: String,
    /// 另一版的版本日期、来源、SHA-256。
    pub edition: String,
    pub url: String,
    pub sha256: String,
    pub page: usize,
    /// 这一页上的第几张图片，按画的顺序，从 0 起。
    pub image: usize,
}
