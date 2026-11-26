//! 配方：一份手册要读哪几张图、每张图的坐标轴是什么量、曲线叫什么。手写，放在仓库里
//! （`data/datasheets/<编号>/recipe.toml`），和读出的数据放在一起，谁拿到同一份 PDF 都能重做一遍。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub source: Source,
    #[serde(default)]
    pub figure: Vec<FigureRecipe>,
    #[serde(default)]
    pub compare: Vec<CompareRecipe>,
    /// 第二层校验要用的、手册里写着的事实（`spektrum-digitize check`）。
    #[serde(default)]
    pub check: Option<CheckFacts>,
}

/// 第二层校验（需求第 8 节）要用的、手册里写着的事实；每条都附上原文在哪。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckFacts {
    /// 同系列的组名，同组的手册互相核对，例如 `kodak-professional-c41`、`kodak-vision3`。
    pub series: String,
    /// 标称感光度（ISO 或 EI）和原文。
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub speed_text: Option<String>,
    /// 测特性曲线和光谱感光度时的光源和原文。
    #[serde(default)]
    pub light: Option<Light>,
    #[serde(default)]
    pub light_text: Option<String>,
    /// 手册写明青、品、黄三条染料曲线是峰值归一的。
    #[serde(default)]
    pub dyes_peak_normalized: bool,
    /// 胶片带有第四感色层（如富士第四青感层 PRO 400H），单色光谱感光度下红层相对蓝层平衡偏差略大，
    /// 平衡阈值放宽至 `LIMITS.sensitivity_balance_fourth_layer`（0.25 lg）。
    #[serde(default)]
    pub has_fourth_layer: bool,
    /// 特性曲线随曝光的变化方向（默认 Rising 负片/相纸/电影正片；反转片写 `decreasing`）。
    #[serde(default)]
    pub curve_direction: CurveDirection,
    /// 光谱感光度图的规定密度标准（默认负片 `D-min + 0.2`；反转片常为 `above_dmin = 1.0` 或绝对密度 `gross = 1.0`）。
    #[serde(default)]
    pub sensitivity_criterion: Option<SensitivityCriterion>,
    /// 黑白负片：胶片包用的那条特性曲线、那条光谱感光度（胶片模型规格第 22.2、22.4 节）。
    #[serde(default)]
    pub bw_curve: Option<String>,
    #[serde(default)]
    pub bw_sensitivity: Option<String>,
    /// 黑白负片：手册的日光滤镜因数，键是 Kodak WRATTEN 编号（"8"、"25"…），和原文出处。
    #[serde(default)]
    pub filter_factors: BTreeMap<String, f64>,
    #[serde(default)]
    pub filter_factors_text: Option<String>,
    /// 黑白相纸：手册的 ISO 范围 R（ISO 6846），键是号数（"00"、"0"…"5"），和原文出处。
    #[serde(default)]
    pub iso_range: BTreeMap<String, f64>,
    #[serde(default)]
    pub iso_range_text: Option<String>,
}

/// 特性曲线随曝光的变化方向。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CurveDirection {
    /// 递增（负片、相纸、电影正片）。
    #[default]
    Rising,
    /// 递减（彩色正片 / 反转片，D-39）。
    Decreasing,
}

/// 光谱感光度图的规定密度标准。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SensitivityCriterion {
    /// D-min 以上多少密度（例如富士反转片 `above_dmin = 1.0`）。
    AboveDmin(f64),
    /// 绝对密度 / 等效中性密度（例如柯达反转片 `gross = 1.0`）。
    Gross(f64),
}

/// 测定用的光源。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Light {
    /// 日光，按 CIE D55 算（手册写 “Daylight” 或 “5500 K Daylight”）。
    D55,
    /// 3200 K 钨丝灯，按 3200 K 的黑体算。
    #[serde(rename = "3200K")]
    Tungsten3200,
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
    /// 这一页的字工具读不出（CID 字体没有 ToUnicode，如富士的日文 PIB），标题没法核对：配方里照
    /// 手册写标题，页号靠叠图核对；清单里记一条注意。
    #[serde(default)]
    pub title_unreadable: bool,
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
    /// 框里多条曲线互相交叉且各自拆成多段按绘图顺序画出的短线（如 E-4021 特性曲线）：
    /// 按 PDF 绘图指令顺序拼接（横坐标回跳时切分下一条），不走默认端点几何连接。
    #[serde(default)]
    pub join_by_draw_order: bool,
    /// 图在页面上转了 90°（Kodak WRATTEN 2 滤镜的曲线页：横轴沿页面 y 向上、纵轴沿页面 x 向左）：
    /// 写 `90`，读的时候先把这一页的内容转回来，(x, y) → (y, −x)。`region` 照页面坐标写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate: Option<i32>,
    /// 接线时线宽相差多少（点）以内算同一样式，缺省 0.01。同一条曲线被拆成线宽略不同的几段时放宽
    /// （E-4020 光谱感光度的黄感层：峰顶一段 1.00 点，两边 0.96 点）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_width_tolerance: Option<f64>,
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
    /// 手册印错的刻度数字：[印的, 应是]，定标前先换掉（各条同时换，所以对调的两个数也能写）。
    /// 例如 Portra 160 光谱感光度的纵轴把 2.0 印成了 20：`misprints = [[20, 2.0]]`。
    /// 每一条都必须在这根轴上用到；清单里照记，算第二层校验查到的手册错误（需求第 8 节）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub misprints: Vec<[f64; 2]>,
    /// 不参与定标的刻度数字（按更正后的数）：手册把这个刻度（多半是框的边）画偏了，和其余刻度对不上。
    /// 例如 Portra 160 特性曲线的框底边画在密度 0.0 往上 1.1 点：`exclude = [0.0]`。
    /// 每一个都必须在这根轴上用到；清单里照记。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<f64>,
    /// 显式给出坐标框两端对应的数据范围 `[min, max]`：用于刻度数字被转为轮廓路径（无 PDF 文字，如富士 PIB）
    /// 或横杠负号与正数同字面（如 Gold 200 的 1̄.0 与 1.0）的场景。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f64; 2]>,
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
    /// 几条曲线重合的部分只画了一条线、这条只在分开的那段单独画出时（Ever-Beauty 相纸特性曲线的
    /// G、B 只画了肩部，趾部和直线段和 R 是同一条线）：写那条共用线的曲线名（要在本条前面、用同一
    /// 个纵轴），本条画出的范围以外取那条的点。
    #[serde(default)]
    pub base: Option<String>,
}

/// 和别的手册的位图对照：同一款的另一版（VISION3 250D：2015 年版矢量，2022 年版位图），
/// 或者同系列的另一款（`product`，第二层校验的同系列互相核对）。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompareRecipe {
    /// 本配方里的哪张图。
    pub figure: String,
    /// 对照的是另一款胶片时写它的名字，例如 `KODAK VISION3 50D 5203 / 7203（H-1-5203）`；
    /// 不写就是同一款的另一版。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// 另一版的版本日期、来源、SHA-256。
    pub edition: String,
    pub url: String,
    pub sha256: String,
    pub page: usize,
    /// 这一页上的第几张图片，按画的顺序，从 0 起。
    pub image: usize,
}
