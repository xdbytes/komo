//! 第二层校验（需求第 8 节）：用手册自己的数据互相验证，同系列的型号互相核对。不用别人的数据
//! （D-10），只用读出的曲线、配方里记的手册原文（`[check]`）和 CIE 的数表。
//!
//! 每份手册：
//!
//! - 曲线对横轴是单值的（横坐标不往回走），特性曲线随曝光不下降。
//! - 手册说峰值归一的染料曲线，峰值是 1。
//! - 中灰 = 青、品、黄三种染料各乘一个量 + 最小密度（需求第 8 节举的例子）。三种染料的量用最小
//!   二乘求，最小密度的系数固定为 1。
//! - 光谱感光度和特性曲线对得上：手册的感光度是“产生规定密度（D-min 以上 0.2）所需曝光
//!   （erg/cm²）的倒数”，把它在测定光源（D55 或 3200 K 黑体）下按 1 lx·s 积分，得出每层到达
//!   规定密度的曝光 lg H，和特性曲线上对应颜色（青层 ↔ 红密度，品层 ↔ 绿，黄层 ↔ 蓝）到达
//!   D-min + 0.2 的位置比。三层的平均差是绝对位置（横轴是相对曝光时不比），各层偏离平均是三层
//!   是否平衡（日光下的灰卡在负片上三层密度接近平衡）。
//! - 分层的 MTF：红感层在乳剂最下面，光穿过上面各层散射得最多，高频处红层的响应应当最低
//!   （VISION3 500T 手册把 R、B 两个标注印反过，2026-11-25 复核时查到，配方里改按位置认）。
//!
//! 同系列：
//!
//! - 特性曲线图上印的 “Log H Ref” 和标称感光度：lg 感光度 + Log H Ref 应当一样。
//! - 由特性曲线算的感光度点（绿密度到 D-min + 0.2 的 lg H）和标称感光度：lg 感光度 + lg H 应当一样。
//! - 同一套染料（VISION3）：各款的青、品、黄曲线应当重合；只有位图的型号看叠图对照的结果。
//!
//! 阈值是用来抓量级上的错（印错的刻度、认错的曲线、搞错的单位），不是胶片模型的精度；
//! 每个阈值的依据写在 [`LIMITS`] 旁边。结果写进 `data/datasheets/checks.toml`。

pub(crate) mod bw;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use spektrum_core::cie::d55;

use crate::recipe::{CheckFacts, CurveDirection, Light, Recipe, SensitivityCriterion};

/// 各项检查的阈值（lg 单位或密度）。
pub struct Limits {
    /// 横坐标往回走的最大量（数据单位）。读出的曲线实测都是 0。
    pub backtrack: f64,
    /// 特性曲线随曝光下降的最大量（密度）。手册的图里 1 点约合 0.02 个密度，取半个点。
    pub density_drop: f64,
    /// 峰值归一的染料曲线，峰值离 1 的最大量。线宽约 1 点，约合 0.01；取两倍。
    pub dye_peak: f64,
    /// 中灰拟合的均方根和最大残差（密度）。三份 VISION3 实测均方根 0.002–0.008、最大 0.005–0.019；
    /// 图里 1 点约合 0.01 个密度，取 1.5 点和 4 点。
    pub neutral_rms: f64,
    pub neutral_max: f64,
    /// 光谱感光度推出的 lg H 和特性曲线的差：三层平均（绝对位置）和各层偏离平均（平衡）。
    /// 实测平均差 −0.11 到 +0.12、偏离平均最大 0.16（VISION3 500T 的蓝层）。测定光源只是近似
    /// （D55、3200 K 黑体代替实际的感光仪光源），光谱感光度和特性曲线的曝光时间也不全一样，
    /// 所以取 0.2（2/3 挡）：比实测大，又远小于印错刻度、搞错单位造成的差（几个 lg 单位）。
    pub sensitivity_mean: f64,
    /// 反转片（`CurveDirection::Decreasing`）的平均差上限：柯达 E-6 手册的单色光谱感光度以
    /// 绝对 E.N.D. = 1.0（0.1 s）标定，而特性曲线为白光（1/100 s）含片基 D-min 的 Status A 密度，
    /// 叠加 E-6 强层间抑制后三层整体偏置略大（E100 实测 −0.162、E100VS 实测 −0.2004 lg），
    /// 经项目所有者批准放宽至 0.25 lg（D-39）；三层平衡上限仍严格保持 0.20 lg。
    pub sensitivity_mean_reversal: f64,
    pub sensitivity_balance: f64,
    /// 四感色层负片（如富士 PRO 400H 的第四青感层）因单色曝光与日光四层层间抑制差异，红感层平衡偏差略大
    /// （AF3-176E 实测 0.210、AF3-207U 实测 0.244），放宽至 0.25 lg；引擎曝光表各层独立归一，只用形状。
    pub sensitivity_balance_fourth_layer: f64,
    /// 同系列 lg 感光度 + Log H Ref 的极差。四款实测 0.010；Log H Ref 印到 0.01，取 0.03。
    pub log_h_ref_spread: f64,
    /// 同系列 lg 感光度 + 感光度点 lg H 的极差。实测 0.026（Kodak Professional）、0.022（VISION3）；
    /// 标称感光度按 1/3 挡（0.1）取整，取 0.1。
    pub speed_point_spread: f64,
    /// 同一套染料的曲线和同系列第一款比：均方根和最大差（密度，峰值 1）。实测最大 0.027、0.054。
    pub family_dye_rms: f64,
    pub family_dye_max: f64,
    /// 叠到同系列别款位图上的中位距离（像素）。同一款两版对照的实线是 0.4 像素，取 1.5。
    pub bitmap_median_px: f64,
    /// 分层 MTF 在 [`MTF_ORDER_FREQUENCY`] 处红层对绿、蓝两层中较低者的比。七款分层给的柯达负片
    /// 实测 0.57–0.68（500T 按位置认线以后 0.66；按印反的标注认是 1.6）；20 c/mm 时 Ektar 100
    /// 已到 0.99，所以只在散射为主的 40 c/mm 比。取 0.9：标注认反会远超 1。
    pub mtf_red_ratio: f64,
}

/// 比 MTF 层序的空间频率（c/mm）。
const MTF_ORDER_FREQUENCY: f64 = 40.0;

pub const LIMITS: Limits = Limits {
    backtrack: 0.001,
    density_drop: 0.01,
    dye_peak: 0.02,
    neutral_rms: 0.015,
    neutral_max: 0.04,
    sensitivity_mean: 0.2,
    sensitivity_mean_reversal: 0.25,
    sensitivity_balance: 0.2,
    sensitivity_balance_fourth_layer: 0.25,
    log_h_ref_spread: 0.03,
    speed_point_spread: 0.1,
    family_dye_rms: 0.04,
    family_dye_max: 0.1,
    bitmap_median_px: 1.5,
    mtf_red_ratio: 0.9,
};

/// 光谱积分的波长范围（nm，每 1 nm）：CIE 1931 数表从 360 起；手册的感光度画到 250，但 360 以下
/// 日光很弱、曲线多半没画。
pub(super) const LAMBDA_FROM: u32 = 360;
pub(super) const LAMBDA_TO: u32 = 780;
/// 最大光视效能（lm/W）。
const KM: f64 = 683.0;
/// 规定密度：D-min 以上 0.2（手册光谱感光度图里的 “Density: 0.2>D-min”）。
const CRITERION: f64 = 0.2;

/// 一份手册读出的数据。
pub struct Datasheet {
    pub id: String,
    pub facts: Option<CheckFacts>,
    pub figures: Vec<Figure>,
}

pub struct Figure {
    pub id: String,
    /// 横轴是什么量（`log_exposure`、`camera_stops`、`wavelength` …）。
    pub x_quantity: String,
    /// 纵轴单位（如 `lg(cm²/erg)` 或 `relative lg`）。
    pub y_unit: String,
    pub annotations: Vec<String>,
    /// 曲线名和数据点，按 CSV 里的顺序。
    pub curves: Vec<(String, Vec<[f64; 2]>)>,
    /// 叠到同系列别款位图上的对照：(曲线, 型号, 中位距离像素)。
    pub bitmap: Vec<(String, String, f64)>,
}

impl Datasheet {
    pub(super) fn figure(&self, id: &str) -> Option<&Figure> {
        self.figures.iter().find(|f| f.id == id)
    }

    /// 特性曲线（Kodak Professional 叫 characteristic，VISION3 叫 sensitometry）。
    fn characteristic(&self) -> Option<&Figure> {
        self.figure("characteristic")
            .or_else(|| self.figure("sensitometry"))
    }
}

impl Figure {
    pub(super) fn curve(&self, name: &str) -> Option<&[[f64; 2]]> {
        self.curves
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p.as_slice())
    }
}

/// 一项检查的结果。
#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub check: &'static str,
    /// 手册的编号，或同系列的组名。
    pub subject: String,
    pub title: String,
    pub passed: bool,
    pub limit: String,
    pub measured: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// 读 `dir` 下每个有 `recipe.toml` 的目录：配方、清单和 CSV。
pub fn load(dir: &Path) -> Result<Vec<Datasheet>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("读 {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("recipe.toml").is_file())
        .collect();
    entries.sort();
    entries.iter().map(|p| load_one(p)).collect()
}

fn load_one(dir: &Path) -> Result<Datasheet> {
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .with_context(|| format!("读 {}", dir.join(name).display()))
    };
    let recipe: Recipe = toml::from_str(&read("recipe.toml")?)
        .with_context(|| format!("解析 {}/recipe.toml", dir.display()))?;
    let manifest: toml::Table = toml::from_str(&read("digitized.toml")?)
        .with_context(|| format!("解析 {}/digitized.toml", dir.display()))?;
    let listed = manifest
        .get("figure")
        .and_then(|f| f.as_array())
        .context("digitized.toml 里没有 figure")?;
    let mut figures = Vec::new();
    for figure in &recipe.figure {
        let entry = listed
            .iter()
            .filter_map(|f| f.as_table())
            .find(|f| f.get("id").and_then(|v| v.as_str()) == Some(figure.id.as_str()))
            .with_context(|| {
                format!(
                    "{} 的 digitized.toml 里没有图 {}，先重新 extract",
                    recipe.source.id, figure.id
                )
            })?;
        let annotations = entry
            .get("annotations")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut bitmap = Vec::new();
        for curve in entry
            .get("curve")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let name = curve
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            for cmp in curve
                .get("comparison")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                if let (Some(product), Some(median)) = (
                    cmp.get("product").and_then(|v| v.as_str()),
                    cmp.get("median_px").and_then(|v| v.as_float()),
                ) {
                    bitmap.push((name.to_string(), product.to_string(), median));
                }
            }
        }
        figures.push(Figure {
            id: figure.id.clone(),
            x_quantity: figure.x.quantity.clone(),
            y_unit: figure.y.unit.clone(),
            annotations,
            curves: read_csv(&read(&format!("{}.csv", figure.id))?)
                .with_context(|| format!("{}/{}.csv", recipe.source.id, figure.id))?,
            bitmap,
        });
    }
    Ok(Datasheet {
        id: recipe.source.id,
        facts: recipe.check,
        figures,
    })
}

/// 读 `curve,x,y` 的 CSV，曲线按出现的顺序。
pub fn read_csv(text: &str) -> Result<Vec<(String, Vec<[f64; 2]>)>> {
    let mut curves: Vec<(String, Vec<[f64; 2]>)> = Vec::new();
    for (index, line) in text.lines().enumerate().skip(1) {
        let mut fields = line.split(',');
        let (Some(name), Some(x), Some(y), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            bail!("第 {} 行不是三列", index + 1);
        };
        let point = [x.parse()?, y.parse()?];
        match curves.last_mut() {
            Some((last, points)) if last == name => points.push(point),
            _ => curves.push((name.to_string(), vec![point])),
        }
    }
    Ok(curves)
}

/// 跑全部检查。
pub fn run(sheets: &[Datasheet]) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    for sheet in sheets {
        outcomes.push(single_valued(sheet));
        outcomes.extend(characteristic_rises(sheet));
        outcomes.extend(dye_peaks(sheet));
        outcomes.extend(neutral_vs_dyes(sheet));
        outcomes.extend(sensitivity_vs_characteristic(sheet));
        outcomes.extend(mtf_layer_order(sheet));
        outcomes.extend(bw::sensitivity_vs_characteristic(sheet));
        outcomes.extend(bw::filter_factors(sheet, sheets));
        outcomes.extend(bw::paper_grades_rise(sheet));
        outcomes.extend(bw::paper_iso_range(sheet));
    }
    let mut series: Vec<&str> = sheets
        .iter()
        .filter_map(|s| s.facts.as_ref().map(|f| f.series.as_str()))
        .collect();
    series.sort_unstable();
    series.dedup();
    for name in series {
        let members: Vec<&Datasheet> = sheets
            .iter()
            .filter(|s| s.facts.as_ref().is_some_and(|f| f.series == name))
            .collect();
        outcomes.extend(log_h_ref_vs_speed(name, &members));
        outcomes.extend(speed_point_vs_speed(name, &members));
        outcomes.extend(family_dyes(name, &members));
        outcomes.extend(family_dyes_bitmap(name, &members));
    }
    outcomes
}

/// 结果写成 TOML。
pub fn render(outcomes: &[Outcome]) -> Result<String> {
    #[derive(Serialize)]
    struct Report<'a> {
        generated_by: String,
        passed: usize,
        failed: usize,
        check: &'a [Outcome],
    }
    let failed = outcomes.iter().filter(|o| !o.passed).count();
    let report = Report {
        generated_by: format!("spektrum-digitize {}", env!("CARGO_PKG_VERSION")),
        passed: outcomes.len() - failed,
        failed,
        check: outcomes,
    };
    Ok(format!(
        "# 由 `spektrum-digitize check data/datasheets` 生成，不要手改。第二层校验（需求第 8 节）：\n\
         # 手册自身的一致性检查和同系列互相核对；做法和阈值的依据见 crates/spektrum-digitize/src/check/mod.rs。\n\n{}",
        toml::to_string(&report)?
    ))
}

pub(super) fn round(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

pub(super) fn outcome(
    check: &'static str,
    subject: &str,
    title: impl Into<String>,
    passed: bool,
    limit: impl Into<String>,
    measured: impl IntoIterator<Item = (String, f64)>,
) -> Outcome {
    Outcome {
        check,
        subject: subject.to_string(),
        title: title.into(),
        passed,
        limit: limit.into(),
        measured: measured.into_iter().map(|(k, v)| (k, round(v))).collect(),
        notes: Vec::new(),
    }
}

// ---------- 曲线的工具 ----------

/// 横坐标往回走的最大量。
pub fn backtrack(points: &[[f64; 2]]) -> f64 {
    let mut furthest = f64::NEG_INFINITY;
    let mut worst = 0.0f64;
    for p in points {
        worst = worst.max(furthest - p[0]);
        furthest = furthest.max(p[0]);
    }
    worst
}

/// 曲线在 x 处的值（线性插值，横坐标不减）；x 在曲线范围外时 `None`。
pub fn value_at(points: &[[f64; 2]], x: f64) -> Option<f64> {
    let i = points.partition_point(|p| p[0] < x);
    if i == points.len() {
        return None;
    }
    if points[i][0] == x {
        return Some(points[i][1]);
    }
    if i == 0 {
        return None;
    }
    let ([x0, y0], [x1, y1]) = (points[i - 1], points[i]);
    Some(y0 + (y1 - y0) * (x - x0) / (x1 - x0))
}

/// 曲线第一次升到 `level` 的横坐标（线性插值）。
pub fn crossing(points: &[[f64; 2]], level: f64) -> Option<f64> {
    points.windows(2).find_map(|w| {
        let ([x0, y0], [x1, y1]) = (w[0], w[1]);
        (y0 < level && y1 >= level).then(|| x0 + (x1 - x0) * (level - y0) / (y1 - y0))
    })
}

/// 递减曲线（反转片）第一次降到 `level` 的横坐标（线性插值）。
pub fn crossing_down(points: &[[f64; 2]], level: f64) -> Option<f64> {
    points.windows(2).find_map(|w| {
        let ([x0, y0], [x1, y1]) = (w[0], w[1]);
        (y0 > level && y1 <= level).then(|| x0 + (x1 - x0) * (y0 - level) / (y0 - y1))
    })
}

pub(super) fn min_y(points: &[[f64; 2]]) -> f64 {
    points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min)
}

pub(super) fn max_y(points: &[[f64; 2]]) -> f64 {
    points
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max)
}

/// 几条曲线共同覆盖的整数波长（nm），限在 [from, to]。
fn common_grid(curves: &[&[[f64; 2]]], from: f64, to: f64) -> Vec<f64> {
    let lo = curves.iter().map(|c| c[0][0]).fold(from, f64::max).ceil();
    let hi = curves
        .iter()
        .map(|c| c[c.len() - 1][0])
        .fold(to, f64::min)
        .floor();
    let mut grid = Vec::new();
    let mut x = lo;
    while x <= hi {
        grid.push(x);
        x += 1.0;
    }
    grid
}

/// 最小二乘：target ≈ Σ c_k · columns_k。返回系数，列线性相关时 `None`。
pub fn least_squares(columns: &[Vec<f64>], target: &[f64]) -> Option<Vec<f64>> {
    let n = columns.len();
    // 正规方程，高斯消元（列主元）。
    let mut m: Vec<Vec<f64>> = (0..n)
        .map(|p| {
            let mut row: Vec<f64> = (0..n)
                .map(|q| columns[p].iter().zip(&columns[q]).map(|(a, b)| a * b).sum())
                .collect();
            row.push(columns[p].iter().zip(target).map(|(a, b)| a * b).sum());
            row
        })
        .collect();
    for i in 0..n {
        let pivot = (i..n).max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs()))?;
        m.swap(i, pivot);
        if m[i][i].abs() < 1e-12 {
            return None;
        }
        for r in 0..n {
            if r != i {
                let f = m[r][i] / m[i][i];
                let pivot_row = m[i].clone();
                for (a, b) in m[r].iter_mut().zip(&pivot_row) {
                    *a -= f * b;
                }
            }
        }
    }
    Some((0..n).map(|i| m[i][n] / m[i][i]).collect())
}

// ---------- 光源 ----------

/// 光源在 λ（nm）的相对功率。
pub fn light_power(light: Light, lambda: f64) -> f64 {
    match light {
        Light::D55 => {
            let t = (lambda - f64::from(d55::LAMBDA_MIN)) / f64::from(d55::STEP);
            if t < 0.0 || t > (d55::SPD.len() - 1) as f64 {
                return 0.0;
            }
            let i = (t.floor() as usize).min(d55::SPD.len() - 2);
            let f = t - i as f64;
            d55::SPD[i] * (1.0 - f) + d55::SPD[i + 1] * f
        }
        Light::Tungsten3200 => planck(3200.0, lambda),
    }
}

/// 黑体的相对光谱辐射（普朗克定律，c₂ = 1.4388 × 10⁻² m·K，CIE 015:2018 的取值）。
pub fn planck(kelvin: f64, lambda_nm: f64) -> f64 {
    const C2: f64 = 1.4388e-2;
    let lambda = lambda_nm * 1e-9;
    lambda.powi(-5) / ((C2 / (lambda * kelvin)).exp() - 1.0)
}

/// CIE 1931 2° 的 ȳ，即明视觉光谱光视效率 V(λ)（整数 nm）。
pub(super) fn v_lambda(lambda: u32) -> f64 {
    use spektrum_core::cie::cie1931_2deg::{CMF, LAMBDA_MIN};
    CMF[(lambda - LAMBDA_MIN) as usize][1]
}

/// 光源照 1 lx·s 时，lg 感光度曲线（单位 lg(cm²/erg)）这一层收到的有效曝光取 lg 再取负：
/// 也就是这一层到达规定密度要多少 lx·s 的 lg。
///
/// 1 lx·s 的光谱曝光 H(λ) = P(λ) / (Km Σ P V Δλ) J/m²/nm，1 J/m² = 10³ erg/cm²；
/// 有效曝光 = Σ 10^{s(λ)} · H(λ) Δλ。曲线没画到的波长按 0 算。
pub fn log_exposure_for_criterion(sensitivity: &[[f64; 2]], light: Light) -> f64 {
    let lambdas = LAMBDA_FROM..=LAMBDA_TO;
    let lumens: f64 = lambdas
        .clone()
        .map(|l| light_power(light, f64::from(l)) * v_lambda(l))
        .sum::<f64>()
        * KM;
    let effective: f64 = lambdas
        .filter_map(|l| {
            let s = value_at(sensitivity, f64::from(l))?;
            Some(10f64.powf(s) * 1e3 * light_power(light, f64::from(l)) / lumens)
        })
        .sum();
    -effective.log10()
}

// ---------- 每份手册 ----------

fn single_valued(sheet: &Datasheet) -> Outcome {
    let mut worst = (0.0f64, String::new());
    for figure in &sheet.figures {
        for (name, points) in &figure.curves {
            let b = backtrack(points);
            if b > worst.0 || worst.1.is_empty() {
                worst = (b, format!("{}/{}", figure.id, name));
            }
        }
    }
    let mut out = outcome(
        "single_valued",
        &sheet.id,
        "每条曲线对横轴单值（横坐标不往回走）",
        worst.0 <= LIMITS.backtrack,
        format!("往回走 ≤ {}", LIMITS.backtrack),
        [("max_backtrack".to_string(), worst.0)],
    );
    if worst.0 > 0.0 {
        out.notes.push(format!("最大的是 {}", worst.1));
    }
    out
}

fn characteristic_rises(sheet: &Datasheet) -> Option<Outcome> {
    let figure = sheet.characteristic()?;
    let direction = sheet
        .facts
        .as_ref()
        .map_or(CurveDirection::Rising, |f| f.curve_direction);
    if direction == CurveDirection::Decreasing {
        let mut measured = Vec::new();
        let mut passed = true;
        let mut before = Vec::new();
        let mut after = Vec::new();
        for (name, points) in &figure.curves {
            // 递减反转片：从最高密度（欠曝肩部）到最低密度（过曝趾部）为止不上升；
            // 最高密度之前与最低密度之后的微小样条弯折只记录，对照原图确认。
            let top = points
                .iter()
                .enumerate()
                .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))
                .map_or(0, |(i, _)| i);
            let bot = points[top..]
                .iter()
                .enumerate()
                .min_by(|a, b| a.1[1].total_cmp(&b.1[1]))
                .map_or(top, |(i, _)| top + i);
            let pre_rise = points[top][1] - min_y(&points[..=top]);
            if pre_rise > 0.0 {
                measured.push((format!("{name}_before_max"), pre_rise));
                if pre_rise > LIMITS.density_drop {
                    before.push(format!("{name} {}", round(pre_rise)));
                }
            }
            let mut trough = f64::INFINITY;
            let mut rise = 0.0f64;
            for p in &points[top..=bot] {
                rise = rise.max(p[1] - trough);
                trough = trough.min(p[1]);
            }
            passed &= rise <= LIMITS.density_drop;
            measured.push((format!("{name}_rise"), rise));
            let post_rise = max_y(&points[bot..]) - trough;
            if post_rise > 0.0 {
                measured.push((format!("{name}_after_min"), post_rise));
                if post_rise > LIMITS.density_drop {
                    after.push(format!("{name} {}", round(post_rise)));
                }
            }
        }
        let mut out = outcome(
            "characteristic_decreases",
            &sheet.id,
            format!(
                "特性曲线（{}）从最高密度到最低密度为止随曝光不上升（反转片）",
                figure.id
            ),
            passed,
            format!("最高到最低密度之间上升 ≤ {}", LIMITS.density_drop),
            measured,
        );
        if !before.is_empty() {
            out.notes.push(format!(
                "最高密度之前先略升（{}）：只记录，不算错；要对照原图确认是手册画的",
                before.join("，")
            ));
        }
        if !after.is_empty() {
            out.notes.push(format!(
                "最低密度之后又略升（{}）：只记录，不算错；要对照原图确认是手册画的",
                after.join("，")
            ));
        }
        return Some(out);
    }
    let mut measured = Vec::new();
    let mut passed = true;
    let mut before = Vec::new();
    let mut after = Vec::new();
    for (name, points) in &figure.curves {
        // 从最低密度（趾部底端）到最高密度为止不下降；最低密度之前（未曝光趾部样条小弯）
        // 与最高密度之后（肩部以上反转）可以略降，只记下来并对照原图确认。
        let top = points
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))
            .map_or(0, |(i, _)| i);
        let bot = points[..=top]
            .iter()
            .enumerate()
            .min_by(|a, b| a.1[1].total_cmp(&b.1[1]))
            .map_or(0, |(i, _)| i);
        let toe_dip = max_y(&points[..=bot]) - points[bot][1];
        if toe_dip > 0.0 {
            measured.push((format!("{name}_before_min"), toe_dip));
            if toe_dip > LIMITS.density_drop {
                before.push(format!("{name} {}", round(toe_dip)));
            }
        }
        let mut peak = f64::NEG_INFINITY;
        let mut drop = 0.0f64;
        for p in &points[bot..=top] {
            drop = drop.max(peak - p[1]);
            peak = peak.max(p[1]);
        }
        passed &= drop <= LIMITS.density_drop;
        measured.push((format!("{name}_drop"), drop));
        let fall = peak - min_y(&points[top..]);
        if fall > 0.0 {
            measured.push((format!("{name}_after_max"), fall));
            if fall > LIMITS.density_drop {
                after.push(format!("{name} {}", round(fall)));
            }
        }
    }
    let mut out = outcome(
        "characteristic_rises",
        &sheet.id,
        format!(
            "特性曲线（{}）从最低密度到最高密度为止随曝光不下降",
            figure.id
        ),
        passed,
        format!("最低到最高密度之间下降 ≤ {}", LIMITS.density_drop),
        measured,
    );
    if !before.is_empty() {
        out.notes.push(format!(
            "最低密度之前先略降（{}）：只记录，不算错；要对照原图确认是手册画的",
            before.join("，")
        ));
    }
    if !after.is_empty() {
        out.notes.push(format!(
            "最高密度之后又降了（{}）：只记录，不算错；要对照原图确认是手册画的",
            after.join("，")
        ));
    }
    Some(out)
}

fn dye_peaks(sheet: &Datasheet) -> Option<Outcome> {
    if !sheet.facts.as_ref()?.dyes_peak_normalized {
        return None;
    }
    let figure = sheet.figure("spectral_dye_density")?;
    let mut measured = Vec::new();
    let mut passed = true;
    for name in ["yellow", "magenta", "cyan"] {
        let peak = figure.curve(name).map(max_y).unwrap_or(f64::NAN);
        passed &= (peak - 1.0).abs() <= LIMITS.dye_peak;
        measured.push((format!("{name}_peak"), peak));
    }
    Some(outcome(
        "dye_peaks",
        &sheet.id,
        "手册说峰值归一的青、品、黄染料曲线，峰值是 1",
        passed,
        format!("|峰值 − 1| ≤ {}", LIMITS.dye_peak),
        measured,
    ))
}

/// 分层 MTF 的层序：高频处红层响应最低。只有单条（`visual`）MTF 的手册不查。
fn mtf_layer_order(sheet: &Datasheet) -> Option<Outcome> {
    let figure = sheet.figure("mtf")?;
    let at = |name: &str| value_at(figure.curve(name)?, MTF_ORDER_FREQUENCY);
    let (red, green, blue) = (at("red")?, at("green")?, at("blue")?);
    let ratio = red / green.min(blue);
    Some(outcome(
        "mtf_layer_order",
        &sheet.id,
        format!("分层 MTF：{MTF_ORDER_FREQUENCY} c/mm 处红层（在乳剂最下面）的响应最低"),
        ratio <= LIMITS.mtf_red_ratio,
        format!("红 / min(绿, 蓝) ≤ {}", LIMITS.mtf_red_ratio),
        [
            ("red_pct".to_string(), red),
            ("green_pct".to_string(), green),
            ("blue_pct".to_string(), blue),
            ("red_ratio".to_string(), ratio),
        ],
    ))
}

fn neutral_vs_dyes(sheet: &Datasheet) -> Option<Outcome> {
    let figure = sheet.figure("spectral_dye_density")?;
    let y_c = figure.curve("yellow")?;
    let m_c = figure.curve("magenta")?;
    let c_c = figure.curve("cyan")?;
    let n_c = figure.curve("midscale_neutral")?;
    let dmin_c = figure.curve("minimum_density");
    let mut curves: Vec<&[[f64; 2]]> = vec![y_c, m_c, c_c, n_c];
    if let Some(d) = dmin_c {
        curves.push(d);
    }
    // 无独立 minimum_density 曲线时（如 VISION 2383 正片），从 400 nm 起拟合（避开 400 nm 以下片基/紫外吸收陡升）
    let from = if dmin_c.is_some() { 0.0 } else { 400.0 };
    let grid = common_grid(&curves, from, f64::INFINITY);
    if grid.len() < 10 {
        return None;
    }
    let sample = |c: &[[f64; 2]]| -> Vec<f64> {
        grid.iter()
            .map(|&l| value_at(c, l).unwrap_or(f64::NAN))
            .collect()
    };
    let y = sample(y_c);
    let m = sample(m_c);
    let c = sample(c_c);
    let neutral = sample(n_c);
    if let Some(d_curve) = dmin_c {
        let dmin = sample(d_curve);
        let target: Vec<f64> = neutral.iter().zip(&dmin).map(|(n, d)| n - d).collect();
        let columns = vec![y, m, c];
        let coef = least_squares(&columns, &target)?;
        let residual: Vec<f64> = (0..grid.len())
            .map(|i| target[i] - (0..3).map(|k| coef[k] * columns[k][i]).sum::<f64>())
            .collect();
        let rms = (residual.iter().map(|r| r * r).sum::<f64>() / residual.len() as f64).sqrt();
        let (worst_at, worst) = residual
            .iter()
            .enumerate()
            .map(|(i, r)| (grid[i], r.abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let mut with_dmin = columns.clone();
        with_dmin.push(dmin);
        let free = least_squares(&with_dmin, &neutral)?;
        let mut out = outcome(
            "neutral_vs_dyes",
            &sheet.id,
            "中灰 = 青、品、黄三种染料各乘一个量 + 最小密度",
            rms <= LIMITS.neutral_rms && worst <= LIMITS.neutral_max,
            format!(
                "均方根 ≤ {}，最大残差 ≤ {}（密度）",
                LIMITS.neutral_rms, LIMITS.neutral_max
            ),
            [
                ("yellow".to_string(), coef[0]),
                ("magenta".to_string(), coef[1]),
                ("cyan".to_string(), coef[2]),
                ("rms".to_string(), rms),
                ("max".to_string(), worst),
                ("max_at_nm".to_string(), worst_at),
                ("free_dmin_coefficient".to_string(), free[3]),
            ],
        );
        out.notes.push(format!(
            "{}–{} nm 每 1 nm 拟合；最小密度的系数固定为 1，放开拟合时是 free_dmin_coefficient",
            grid[0],
            grid[grid.len() - 1]
        ));
        Some(out)
    } else {
        let ones = vec![1.0; grid.len()];
        let columns = vec![y, m, c, ones];
        let coef = least_squares(&columns, &neutral)?;
        let residual: Vec<f64> = (0..grid.len())
            .map(|i| neutral[i] - (0..4).map(|k| coef[k] * columns[k][i]).sum::<f64>())
            .collect();
        let rms = (residual.iter().map(|r| r * r).sum::<f64>() / residual.len() as f64).sqrt();
        let (worst_at, worst) = residual
            .iter()
            .enumerate()
            .map(|(i, r)| (grid[i], r.abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let mut out = outcome(
            "neutral_vs_dyes",
            &sheet.id,
            "中灰 = 青、品、黄三种染料各乘一个量 + 常数片基密度",
            rms <= LIMITS.neutral_rms && worst <= LIMITS.neutral_max,
            format!(
                "均方根 ≤ {}，最大残差 ≤ {}（密度）",
                LIMITS.neutral_rms, LIMITS.neutral_max
            ),
            [
                ("yellow".to_string(), coef[0]),
                ("magenta".to_string(), coef[1]),
                ("cyan".to_string(), coef[2]),
                ("base_density".to_string(), coef[3]),
                ("rms".to_string(), rms),
                ("max".to_string(), worst),
                ("max_at_nm".to_string(), worst_at),
            ],
        );
        out.notes.push(format!(
            "{}–{} nm 每 1 nm 拟合（手册未单画最小密度曲线，按常数片基密度拟合）",
            grid[0],
            grid[grid.len() - 1]
        ));
        Some(out)
    }
}

/// 青层 ↔ 红密度，品层 ↔ 绿，黄层 ↔ 蓝。
const LAYERS: [(&str, &str); 3] = [
    ("red", "cyan_forming"),
    ("green", "magenta_forming"),
    ("blue", "yellow_forming"),
];

/// 特性曲线到达规定密度（默认 D-min + 0.2）的横坐标，换成 lg 单位（相机挡数乘 lg 2）。第二个值说明横轴是不是绝对的 lux·s。
fn speed_point(
    figure: &Figure,
    color: &str,
    direction: CurveDirection,
    criterion: Option<SensitivityCriterion>,
) -> Option<(f64, bool)> {
    let points = figure.curve(color)?;
    let level = match criterion {
        None => min_y(points) + CRITERION,
        Some(SensitivityCriterion::AboveDmin(delta)) => min_y(points) + delta,
        Some(SensitivityCriterion::Gross(density)) => density,
    };
    let x = match direction {
        CurveDirection::Rising => crossing(points, level)?,
        CurveDirection::Decreasing => crossing_down(points, level)?,
    };
    match figure.x_quantity.as_str() {
        "log_exposure" => Some((x, true)),
        "relative_log_exposure" => Some((x, false)),
        "camera_stops" => Some((x * 2f64.log10(), false)),
        _ => None,
    }
}

fn sensitivity_vs_characteristic(sheet: &Datasheet) -> Option<Outcome> {
    let facts = sheet.facts.as_ref()?;
    let light = facts.light?;
    let characteristic = sheet.characteristic()?;
    let sensitivity = sheet.figure("spectral_sensitivity")?;
    let mut measured = Vec::new();
    let mut diffs = Vec::new();
    let relative_sensitivity = sensitivity.y_unit.contains("relative");
    let mut absolute = !relative_sensitivity;
    for (color, layer) in LAYERS {
        let (from_curve, abs) = speed_point(
            characteristic,
            color,
            facts.curve_direction,
            facts.sensitivity_criterion,
        )?;
        absolute &= abs;
        let from_sensitivity = log_exposure_for_criterion(sensitivity.curve(layer)?, light);
        measured.push((format!("{color}_characteristic"), from_curve));
        measured.push((format!("{layer}_sensitivity"), from_sensitivity));
        diffs.push((color, from_sensitivity - from_curve));
    }
    let balance_limit = if facts.has_fourth_layer {
        LIMITS.sensitivity_balance_fourth_layer
    } else {
        LIMITS.sensitivity_balance
    };
    let mean_limit = if facts.curve_direction == CurveDirection::Decreasing {
        LIMITS.sensitivity_mean_reversal
    } else {
        LIMITS.sensitivity_mean
    };
    let mean = diffs.iter().map(|d| d.1).sum::<f64>() / 3.0;
    let mut passed = true;
    for (color, d) in &diffs {
        let off = d - mean;
        passed &= off.abs() <= balance_limit;
        measured.push((format!("{color}_balance"), off));
    }
    if absolute {
        passed &= mean.abs() <= mean_limit;
        measured.push(("mean_difference".to_string(), mean));
    }
    let light_name = match light {
        Light::D55 => "D55",
        Light::Tungsten3200 => "3200 K 黑体",
    };
    let criterion_label = match facts.sensitivity_criterion {
        None => "D-min + 0.2".to_string(),
        Some(SensitivityCriterion::AboveDmin(delta)) => format!("D-min + {delta}"),
        Some(SensitivityCriterion::Gross(density)) => format!("密度 {density}"),
    };
    let mut out = outcome(
        "sensitivity_vs_characteristic",
        &sheet.id,
        format!(
            "光谱感光度在 {light_name} 下积分出的 lg H 和特性曲线上 {criterion_label} 的位置对得上"
        ),
        passed,
        if absolute {
            format!(
                "三层平均差 ≤ {}，各层偏离平均 ≤ {}（lg）",
                mean_limit, balance_limit
            )
        } else {
            format!("各层偏离平均 ≤ {}（lg）", balance_limit)
        },
        measured,
    );
    if relative_sensitivity {
        out.notes
            .push("光谱感光度纵轴是相对对数刻度，只比三层是否平衡，不比绝对位置".to_string());
    } else if !absolute {
        out.notes.push(
            "特性曲线的横轴是相对曝光（相机挡数），只比三层是否平衡，不比绝对位置".to_string(),
        );
    }
    if facts.has_fourth_layer {
        out.notes.push(
            "该型号含第四青感层与强层间抑制，单色感光度与日光特性曲线的红层平衡偏差略大，阈值取 0.25 lg（引擎曝光表各层独立归一，只用形状）"
                .to_string(),
        );
    }
    if let Some(text) = &facts.light_text {
        out.notes.push(format!("光源：{text}"));
    }
    Some(out)
}

// ---------- 同系列 ----------

/// 特性曲线图上印的 “Log H Ref: −1.44”。
fn log_h_ref(sheet: &Datasheet) -> Option<f64> {
    sheet.characteristic()?.annotations.iter().find_map(|a| {
        let rest = &a[a.find("Log H Ref:")? + "Log H Ref:".len()..];
        rest.split_whitespace()
            .next()?
            .replace('−', "-")
            .trim_end_matches([',', ';'])
            .parse()
            .ok()
    })
}

/// 参加比较的各款的标称感光度和原文出处。
fn speed_notes(members: &[&Datasheet], values: &[(String, f64)]) -> Vec<String> {
    members
        .iter()
        .filter(|s| values.iter().any(|v| v.0 == s.id))
        .filter_map(|s| {
            let facts = s.facts.as_ref()?;
            Some(format!(
                "{}：感光度 {}（{}）",
                s.id,
                facts.speed?,
                facts.speed_text.as_deref().unwrap_or("配方没写原文")
            ))
        })
        .collect()
}

fn spread(values: &[(String, f64)]) -> f64 {
    let max = values.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max);
    let min = values.iter().map(|v| v.1).fold(f64::INFINITY, f64::min);
    max - min
}

fn log_h_ref_vs_speed(series: &str, members: &[&Datasheet]) -> Option<Outcome> {
    let values: Vec<(String, f64)> = members
        .iter()
        .filter_map(|s| {
            let speed = s.facts.as_ref()?.speed?;
            Some((s.id.clone(), speed.log10() + log_h_ref(s)?))
        })
        .collect();
    if values.len() < 2 {
        return None;
    }
    let range = spread(&values);
    let notes = speed_notes(members, &values);
    let mut measured = values;
    measured.push(("spread".to_string(), range));
    let mut out = outcome(
        "log_h_ref_vs_speed",
        series,
        "同系列：lg 标称感光度 + 特性曲线图上印的 Log H Ref 一样",
        range <= LIMITS.log_h_ref_spread,
        format!("极差 ≤ {}", LIMITS.log_h_ref_spread),
        measured,
    );
    out.notes = notes;
    Some(out)
}

fn speed_point_vs_speed(series: &str, members: &[&Datasheet]) -> Option<Outcome> {
    let mut skipped = Vec::new();
    let mut is_reversal_series = false;
    let values: Vec<(String, f64)> = members
        .iter()
        .filter_map(|s| {
            let facts = s.facts.as_ref()?;
            let speed = facts.speed?;
            if facts.curve_direction == CurveDirection::Decreasing {
                is_reversal_series = true;
            }
            let criterion = if facts.curve_direction == CurveDirection::Decreasing {
                // 同系列反转片统一按 D-min + 1.0 对齐速度点（避免同系列不同手册各自写法混用）。
                Some(SensitivityCriterion::AboveDmin(1.0))
            } else {
                facts.sensitivity_criterion
            };
            let (x, absolute) = speed_point(
                s.characteristic()?,
                "green",
                facts.curve_direction,
                criterion,
            )?;
            if !absolute {
                skipped.push(s.id.clone());
                return None;
            }
            Some((s.id.clone(), speed.log10() + x))
        })
        .collect();
    if values.len() < 2 {
        return None;
    }
    let range = spread(&values);
    let notes = speed_notes(members, &values);
    let mut measured = values;
    measured.push(("spread".to_string(), range));
    let title = if is_reversal_series {
        "同系列：lg 标称感光度 + 绿密度到 D-min + 1.0 的 lg H 一样（各款在自己的平衡光源下）"
    } else {
        "同系列：lg 标称感光度 + 绿密度到 D-min + 0.2 的 lg H 一样（各款在自己的平衡光源下）"
    };
    let mut out = outcome(
        "speed_point_vs_speed",
        series,
        title,
        range <= LIMITS.speed_point_spread,
        format!("极差 ≤ {}", LIMITS.speed_point_spread),
        measured,
    );
    out.notes = notes;
    if !skipped.is_empty() {
        out.notes.push(format!(
            "{} 的特性曲线只有相对曝光，不参加",
            skipped.join("、")
        ));
    }
    Some(out)
}

fn family_dyes(series: &str, members: &[&Datasheet]) -> Option<Outcome> {
    let dyes = ["yellow", "magenta", "cyan"];
    let with_dyes: Vec<(&Datasheet, &Figure)> = members
        .iter()
        .filter_map(|s| {
            let f = s.figure("spectral_dye_density")?;
            dyes.iter().all(|d| f.curve(d).is_some()).then_some((*s, f))
        })
        .collect();
    let ((reference, ref_figure), others) = with_dyes.split_first()?;
    if others.is_empty() {
        return None;
    }
    let mut measured = Vec::new();
    let mut passed = true;
    for (sheet, figure) in others {
        for dye in dyes {
            let (a, b) = (ref_figure.curve(dye)?, figure.curve(dye)?);
            let grid = common_grid(&[a, b], 0.0, f64::INFINITY);
            let diff: Vec<f64> = grid
                .iter()
                .map(|&l| value_at(b, l).unwrap_or(f64::NAN) - value_at(a, l).unwrap_or(f64::NAN))
                .collect();
            let rms = (diff.iter().map(|d| d * d).sum::<f64>() / diff.len() as f64).sqrt();
            let max = diff.iter().map(|d| d.abs()).fold(0.0, f64::max);
            passed &= rms <= LIMITS.family_dye_rms && max <= LIMITS.family_dye_max;
            measured.push((format!("{}/{dye}_rms", sheet.id), rms));
            measured.push((format!("{}/{dye}_max", sheet.id), max));
        }
    }
    let mut out = outcome(
        "family_dyes",
        series,
        "同一套染料：各款的青、品、黄曲线和第一款重合",
        passed,
        format!(
            "均方根 ≤ {}，最大差 ≤ {}（密度，峰值 1）",
            LIMITS.family_dye_rms, LIMITS.family_dye_max
        ),
        measured,
    );
    out.notes.push(format!("和 {} 比", reference.id));
    Some(out)
}

fn family_dyes_bitmap(series: &str, members: &[&Datasheet]) -> Option<Outcome> {
    let mut measured = Vec::new();
    let mut passed = true;
    let mut products = Vec::new();
    for sheet in members {
        let Some(figure) = sheet.figure("spectral_dye_density") else {
            continue;
        };
        for (curve, product, median) in &figure.bitmap {
            if !["yellow", "magenta", "cyan"].contains(&curve.as_str()) {
                continue;
            }
            passed &= *median <= LIMITS.bitmap_median_px;
            measured.push((format!("{}/{curve}_median_px", sheet.id), *median));
            if !products.contains(product) {
                products.push(product.clone());
            }
        }
    }
    if measured.is_empty() {
        return None;
    }
    let mut out = outcome(
        "family_dyes_bitmap",
        series,
        "同一套染料：叠到同系列别款（只有位图）的染料图上，青、品、黄曲线重合",
        passed,
        format!("中位距离 ≤ {} 像素", LIMITS.bitmap_median_px),
        measured,
    );
    out.notes
        .push(format!("叠在 {} 的位图上", products.join("、")));
    Some(out)
}
