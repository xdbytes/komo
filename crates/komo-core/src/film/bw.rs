//! 黑白负片与黑白可变反差相纸（`docs/specs/film-model.md` 第 22 节，D-39）。
//!
//! - [`BwFilter`]：镜头色滤镜（无 / 黄 No. 8 / 橙 No. 21 / 红 No. 25 / 绿 No. 58，Kodak WRATTEN 2）；
//! - [`bw_exposure_tables`]：一种场景光源下五种滤镜各一张曝光表，首尾相接（第 22.2、4.5 节）；
//! - [`bw_density_curve`]：净银密度曲线（第 22.4 节）；
//! - [`GradeTable`]：按中灰对齐、重采样到同一个 u 轴的号数表，和号数插值（第 22.7 节）。
//!
//! 黑白在引擎里是“三层相同”的特例：表的三个分量写同样的数（第 22.1 节）。

use serde::{Deserialize, Serialize};

use super::model::{DYE_CURVE_POINTS, DyeCurve, MIDDLE_GRAY, ModelError, curve_at, curve_x};
use super::reconstruct;
use super::spectral::{COUNT, Spectrum};
use super::stock::{FilmStock, Illuminant};
use super::surface::PrintSurface;

/// 默认的黑白相纸（film-data.md 第 5.3 节）。
pub const DEFAULT_BW_PAPER: &str = "ilford-multigrade-v-rc";
/// 反差号数的有效范围：−1 是 00 号（第 22.7 节）。
pub const BW_GRADE_MIN: f64 = -1.0;
pub const BW_GRADE_MAX: f64 = 5.0;
/// 默认的反差号数。
pub const DEFAULT_BW_GRADE: f64 = 2.0;
/// 号数表每条的点数（第 22.7 节）：亮部 1 个密度合约 900 个码值，位图描出的折线有细小折角，4096 点
/// 重采样差到 0.3 个码值；32768 点按步长缩小到第 22.9 节的 0.05 以内。GPU 上每个 vec4 存 4 个点。
pub const GRADE_TABLE_POINTS: usize = 32768;
/// 滤镜的种数（含“无”）。
pub const BW_FILTER_COUNT: usize = 5;

/// 中灰在理想相纸（无黑点补偿）上的密度（纸基以上）：`−lg 0.18`（第 22.7 节）。
pub fn middle_gray_density() -> f64 {
    -MIDDLE_GRAY.log10()
}

/// 经 `PrintSurface::Clean` 黑点补偿后，中灰（0.18）对应的相纸净密度 `−lg(0.18 + 0.82 · ρ_min)`
/// （第 22.7、25.2 节）：使 `(10^(−D_mid) − ρ_min) / (1 − ρ_min) ≡ 0.18` 精确成立。
pub fn clean_middle_gray_density(min_reflectance: f64) -> f64 {
    -(MIDDLE_GRAY + (1.0 - MIDDLE_GRAY) * min_reflectance).log10()
}

/// 镜头色滤镜（第 22.2 节）。文件里写 [`BwFilter::id`]，定了不改、不重用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BwFilter {
    /// 不加滤镜。
    #[default]
    None,
    /// 黄：Kodak WRATTEN 2 No. 8。
    Yellow,
    /// 橙：No. 21。
    Orange,
    /// 红：No. 25。
    Red,
    /// 绿：No. 58（绿三原色，D-39 补充：No. 11 没有公开的光谱数据）。
    Green,
}

impl BwFilter {
    /// 全部滤镜，按曝光表首尾相接的顺序（界面也按这个顺序列）。
    pub const ALL: [Self; BW_FILTER_COUNT] = [
        Self::None,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Green,
    ];

    /// 在 [`Self::ALL`] 里的位置，也是曝光表的序号。
    pub const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Yellow => 1,
            Self::Orange => 2,
            Self::Red => 3,
            Self::Green => 4,
        }
    }

    /// 编辑状态文件里的编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Yellow => "yellow",
            Self::Orange => "orange",
            Self::Red => "red",
            Self::Green => "green",
        }
    }

    /// Kodak WRATTEN 2 的编号；“无”是 `None`。
    pub const fn wratten(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Yellow => Some("8"),
            Self::Orange => Some("21"),
            Self::Red => Some("25"),
            Self::Green => Some("58"),
        }
    }
}

/// 滤镜的光谱透过率 τ = 10^(−D)（第 22.2 节）。`stock` 是黑白负片，带 `[filters]`。
pub fn filter_transmittance(stock: &FilmStock, filter: BwFilter) -> Spectrum {
    match filter.index() {
        0 => [1.0; COUNT],
        i => {
            let density = stock
                .filters
                .as_ref()
                .expect("黑白负片的胶片包校验过 [filters]")[i - 1];
            density.map(|d| 10f64.powf(-d))
        }
    }
}

/// 第 22.2 节：五种滤镜的曝光表，按 [`BwFilter::ALL`] 的顺序首尾相接，每张 3 × 65²（下标同
/// [`reconstruct::node_index`]），节点存 `[T, T, T]`：`T_f(i, u, v) = Σ f W τ_f S / Σ W τ_f S`。
///
/// `illuminant` 是胶片的标定光源 W，`sensitivity` 是 lg 光谱感光度，`transmittance` 是五种滤镜的
/// τ_f（[`filter_transmittance`]）。
pub fn bw_exposure_tables(
    illuminant: Illuminant,
    sensitivity: &Spectrum,
    transmittance: &[Spectrum; BW_FILTER_COUNT],
) -> Vec<[f64; 4]> {
    let film = illuminant.spectrum();
    let spectra = reconstruct::spectra();
    let mut tables = Vec::with_capacity(BW_FILTER_COUNT * spectra.len());
    for tau in transmittance {
        let raw: Spectrum = std::array::from_fn(|i| film[i] * tau[i] * 10f64.powf(sensitivity[i]));
        let total: f64 = raw.iter().sum();
        let weights = raw.map(|w| w / total);
        tables.extend(spectra.iter().map(|f| {
            let mut t = 0.0;
            for i in 0..COUNT {
                t += weights[i] * f[i];
            }
            [t, t, t, 0.0]
        }));
    }
    tables
}

/// 第 22.2 节：滤镜因数 `FF_f = Σ W S / Σ W τ_f S`（第二层校验拿它和手册的滤镜因数比）。
pub fn filter_factor(stock: &FilmStock, filter: BwFilter) -> f64 {
    let light = stock
        .exposure
        .expect("黑白负片的胶片包校验过 [exposure]")
        .illuminant
        .spectrum();
    let tau = filter_transmittance(stock, filter);
    let (mut open, mut filtered) = (0.0, 0.0);
    for i in 0..COUNT {
        let w = light[i] * 10f64.powf(stock.sensitivity[0][i]);
        open += w;
        filtered += w * tau[i];
    }
    open / filtered
}

/// 第 22.4 节：净银密度曲线 `d(x) = D(x) − min D`，特性曲线画出的范围上等间隔 4096 点，三个分量相同。
pub fn bw_density_curve(stock: &FilmStock) -> DyeCurve {
    let points = &stock.characteristic[0];
    let range = [points[0][0], points[points.len() - 1][0]];
    let minimum = points.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
    let values = (0..DYE_CURVE_POINTS)
        .map(|n| {
            let d = curve_at(points, curve_x(range, n)) - minimum;
            [d, d, d]
        })
        .collect();
    DyeCurve { range, values }
}

/// 号数表（第 22.7 节）：各号数的特性曲线减去纸基、按中灰对齐（`u = x − x*`）以后，重采样到同一个
/// `u` 轴上的 [`GRADE_TABLE_POINTS`] 点；`u = 0` 正好是第 [`GradeTable::mid_index`] 个节点。
#[derive(Clone, Debug, PartialEq)]
pub struct GradeTable {
    /// `u` 轴的范围。
    pub range: [f64; 2],
    /// 号数，严格递增（−1 是 00 号）。
    pub grades: Vec<f64>,
    /// `grades.len() × GRADE_TABLE_POINTS` 个相纸密度（纸基以上），按号数一条接一条。
    pub values: Vec<f64>,
    /// `u = 0` 的节点下标。
    pub mid_index: usize,
    /// 相纸最大净密度对应的物理最小反射率 `ρ_min = 10^(−D_max)`（供 `PrintSurface::Clean` 黑点补偿，
    /// 将纸白映射至 1.0、最大黑度映射至 0.0，第 22.7、25.2 节）。
    pub min_reflectance: f64,
}

/// 第 22.7、25.2 节：由黑白相纸的胶片包建号数表，并以全号数最大净密度 `D_max` 计算物理最小反射率
/// `ρ_min = 10^(−D_max)` 及 `Clean` 黑点补偿下的中灰对齐密度 `D_mid = −lg(0.18 + 0.82 · ρ_min)`。
pub fn grade_table(paper: &FilmStock) -> Result<GradeTable, ModelError> {
    let mut shifted_curves = Vec::with_capacity(paper.grades.len());
    let mut d_max = 0.0_f64;
    for grade in &paper.grades {
        let base = grade.curve.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let shifted: Vec<[f64; 2]> = grade.curve.iter().map(|p| [p[0], p[1] - base]).collect();
        for p in &shifted {
            d_max = d_max.max(p[1]);
        }
        shifted_curves.push(shifted);
    }
    let min_reflectance = 10f64.powf(-d_max);
    let mid = clean_middle_gray_density(min_reflectance);
    let mut aligned = Vec::with_capacity(shifted_curves.len());
    for shifted in shifted_curves {
        let crossing = shifted
            .windows(2)
            .find(|w| w[0][1] <= mid && mid <= w[1][1] && w[1][1] > w[0][1])
            .map(|w| w[0][0] + (mid - w[0][1]) / (w[1][1] - w[0][1]) * (w[1][0] - w[0][0]))
            .ok_or_else(|| ModelError::Range {
                id: paper.id.clone(),
            })?;
        aligned.push((shifted, crossing));
    }
    let u_lo = aligned
        .iter()
        .map(|(c, x)| c[0][0] - x)
        .fold(f64::MAX, f64::min);
    let u_hi = aligned
        .iter()
        .map(|(c, x)| c[c.len() - 1][0] - x)
        .fold(f64::MIN, f64::max);
    if !(u_lo < 0.0 && u_hi > 0.0) {
        return Err(ModelError::Range {
            id: paper.id.clone(),
        });
    }
    let step = (u_hi - u_lo) / (GRADE_TABLE_POINTS - 2) as f64;
    let mid_index = (-u_lo / step).ceil() as usize;
    let lo = -(mid_index as f64) * step;
    let hi = lo + (GRADE_TABLE_POINTS - 1) as f64 * step;
    let mut values = Vec::with_capacity(aligned.len() * GRADE_TABLE_POINTS);
    for (curve, crossing) in &aligned {
        values.extend((0..GRADE_TABLE_POINTS).map(|n| {
            let u = lo + n as f64 * step;
            if n == mid_index {
                mid
            } else {
                curve_at(curve, u + crossing)
            }
        }));
    }
    Ok(GradeTable {
        range: [lo, hi],
        grades: paper.grades.iter().map(|g| g.grade).collect(),
        values,
        mid_index,
        min_reflectance,
    })
}

/// 第 22.7 节：号数 `g` 夹到表的范围里，落在第 `k`、`k + 1` 条之间，权重 `t`。
pub fn grade_taps(grades: &[f64], g: f64) -> (usize, f64) {
    let last = grades.len() - 1;
    let g = g.clamp(grades[0], grades[last]);
    let k = grades
        .partition_point(|&v| v <= g)
        .saturating_sub(1)
        .min(last - 1);
    let t = ((g - grades[k]) / (grades[k + 1] - grades[k])).clamp(0.0, 1.0);
    (k, t)
}

impl GradeTable {
    /// 第 `k` 条在 `u` 上的值（线性插值，范围外取端点值）。
    fn lookup(&self, k: usize, u: f64) -> f64 {
        let last = (GRADE_TABLE_POINTS - 1) as f64;
        let [lo, hi] = self.range;
        let g = ((u - lo) / (hi - lo) * last).clamp(0.0, last);
        let i = (g.floor() as usize).min(GRADE_TABLE_POINTS - 2);
        let f = g - i as f64;
        let row = &self.values[k * GRADE_TABLE_POINTS..(k + 1) * GRADE_TABLE_POINTS];
        row[i] * (1.0 - f) + row[i + 1] * f
    }

    /// 第 22.7 节：`D_g(u) = (1 − t) D_k(u) + t D_(k+1)(u)`。
    pub fn density(&self, k: usize, t: f64, u: f64) -> f64 {
        (1.0 - t) * self.lookup(k, u) + t * self.lookup(k + 1, u)
    }

    /// 第 22.7、25.2 节：按表面质感返回有效反射率仿射参数 `(scale, offset)`，满足
    /// `ρ_eff = max(scale · 10^(−D_g) + offset, 0)`：
    /// - `PrintSurface::Clean`：精确黑点补偿 `(1 / (1 − ρ_min), −ρ_min / (1 − ρ_min))`，
    ///   将纸白映射至 1.0、最大净密度黑位映射至 0.0、中灰精确锁定在 0.18；
    /// - `Glossy / Lustre / Matte`：保留物理纸面最大黑度与第一表面眩光 `((1 − r_flare) · ρ_base, r_flare)`。
    pub fn reflectance_affine(&self, surface: PrintSurface) -> (f64, f64) {
        if surface == PrintSurface::Clean {
            let inv = 1.0 / (1.0 - self.min_reflectance);
            (inv, -self.min_reflectance * inv)
        } else {
            surface.scale_and_flare()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_ids_match_serialized_names() {
        for (n, filter) in BwFilter::ALL.into_iter().enumerate() {
            assert_eq!(filter.index(), n);
            let value = toml::Value::try_from(filter).unwrap();
            assert_eq!(value.as_str(), Some(filter.id()));
            assert_eq!(value.try_into::<BwFilter>().unwrap(), filter);
        }
        assert_eq!(BwFilter::default(), BwFilter::None);
        assert_eq!(BwFilter::None.wratten(), None);
        assert_eq!(BwFilter::Green.wratten(), Some("58"));
    }

    #[test]
    fn grade_taps_clamp_and_interpolate() {
        let grades = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(grade_taps(&grades, -3.0), (0, 0.0));
        assert_eq!(grade_taps(&grades, -1.0), (0, 0.0));
        assert_eq!(grade_taps(&grades, -0.5), (0, 0.5));
        assert_eq!(grade_taps(&grades, 2.0), (3, 0.0));
        assert_eq!(grade_taps(&grades, 2.5), (3, 0.5));
        assert_eq!(grade_taps(&grades, 5.0), (5, 1.0));
        assert_eq!(grade_taps(&grades, 9.0), (5, 1.0));
    }
}
