//! 输出：数据（每张图一个 CSV）、清单（`digitized.toml`：出处、定标、每条曲线的概况、核对结果），
//! 都放在配方旁边进仓库；核对用的 SVG 叠图写到另外指定的目录，不进仓库（里面有手册原图的线条）。

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::Word;
use crate::compare::Comparison;
use crate::figure::{AxisFit, FigureResult};
use crate::geom::{Pt, Rect};
use crate::pdf::content::{PageContent, Paint};
use crate::recipe::{Scale, Side, Source};

/// 清单最上面的说明。
const HEADER: &str = "# 由 spektrum-digitize 按 recipe.toml 生成，不要手改。数据在同目录的 CSV 里，\n\
# 每张图一个文件，列是 curve、x、y，单位见下面各轴。\n";

#[derive(Serialize)]
struct Manifest<'a> {
    generated_by: String,
    source: &'a Source,
    figure: Vec<FigureManifest>,
}

#[derive(Serialize)]
struct FigureManifest {
    id: String,
    title: String,
    page: usize,
    data_file: String,
    /// 坐标框，页面坐标（点）。
    plot_box: [f64; 4],
    x: AxisManifest,
    y: AxisManifest,
    #[serde(skip_serializing_if = "Option::is_none")]
    y2: Option<AxisManifest>,
    /// 框里的文字（测试条件等），原样。
    annotations: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    curve: Vec<CurveManifest>,
}

#[derive(Serialize)]
struct AxisManifest {
    quantity: String,
    unit: String,
    scale: Scale,
    side: Side,
    /// 刻度：[数, 刻度线位置（点）]。
    ticks: Vec<[f64; 2]>,
    /// 刻度线对拟合的最大偏差（点）。
    max_residual_pt: f64,
    /// 1 点合多少数据单位（对数轴是 lg 单位）。
    per_point: f64,
    /// 手册印错、按配方更正了的刻度数字：[印的, 应是]。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    misprints: Vec<[f64; 2]>,
    /// 手册画偏了、按配方不参与定标的刻度。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<f64>,
}

#[derive(Serialize)]
struct CurveManifest {
    name: String,
    axis: &'static str,
    points: usize,
    x_range: [f64; 2],
    y_range: [f64; 2],
    dashed: bool,
    matched_by: String,
    match_distance_pt: f64,
    /// 数据坐标换回页面坐标，和原线条的最大偏差（点）。
    roundtrip_max_pt: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    comparison: Vec<ComparisonManifest>,
}

/// 和别的手册位图的对照（逐点量到最近的深色像素）：同一款的另一版，或同系列的另一款（`product`）。
#[derive(Serialize)]
struct ComparisonManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    product: Option<String>,
    edition: String,
    sha256: String,
    /// 量了多少个点；多少个点在搜索半径内找不到深色像素。
    samples: usize,
    missing: usize,
    median_px: f64,
    p95_px: f64,
    max_px: f64,
    /// 1 个像素合多少点（本版的页面坐标）。
    pt_per_px: f64,
}

fn round(value: f64, digits: i32) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let scale = 10f64.powi(digits - 1 - value.abs().log10().floor() as i32);
    (value * scale).round() / scale
}

fn axis_manifest(axis: &AxisFit) -> AxisManifest {
    AxisManifest {
        quantity: axis.recipe.quantity.clone(),
        unit: axis.recipe.unit.clone(),
        scale: axis.recipe.scale,
        side: axis.side,
        ticks: axis
            .ticks
            .iter()
            .map(|t| [t.value, round(t.position, 7)])
            .collect(),
        max_residual_pt: round(axis.max_residual, 3),
        per_point: round(axis.b.abs(), 4),
        misprints: axis.recipe.misprints.clone(),
        excluded: axis.recipe.exclude.clone(),
    }
}

/// 写数据和清单。
pub fn write_data(
    dir: &Path,
    source: &Source,
    figures: &[FigureResult],
    comparisons: &[Comparison],
) -> Result<()> {
    let mut manifest = Manifest {
        generated_by: format!("spektrum-digitize {}", env!("CARGO_PKG_VERSION")),
        source,
        figure: Vec::new(),
    };
    for figure in figures {
        let data_file = format!("{}.csv", figure.recipe.id);
        let mut csv = String::from("curve,x,y\n");
        for curve in &figure.curves {
            for [x, y] in &curve.data {
                writeln!(csv, "{},{:.6},{:.6}", curve.name, x, y).expect("写字符串");
            }
        }
        std::fs::write(dir.join(&data_file), csv).with_context(|| format!("写 {data_file}"))?;
        let curve = figure
            .curves
            .iter()
            .map(|c| {
                let range = |i: usize| {
                    let values = c.data.iter().map(|d| d[i]);
                    [
                        round(values.clone().fold(f64::INFINITY, f64::min), 6),
                        round(values.fold(f64::NEG_INFINITY, f64::max), 6),
                    ]
                };
                let comparison = comparisons
                    .iter()
                    .filter(|cmp| cmp.figure == figure.recipe.id && cmp.curve == c.name)
                    .map(|cmp| ComparisonManifest {
                        product: cmp.product.clone(),
                        edition: cmp.edition.clone(),
                        sha256: cmp.sha256.clone(),
                        samples: cmp.samples,
                        missing: cmp.missing,
                        median_px: round(cmp.median_px, 3),
                        p95_px: round(cmp.p95_px, 3),
                        max_px: round(cmp.max_px, 3),
                        pt_per_px: round(cmp.pt_per_px, 4),
                    })
                    .collect();
                CurveManifest {
                    name: c.name.clone(),
                    axis: if c.uses_y2 { "y2" } else { "y" },
                    points: c.data.len(),
                    x_range: range(0),
                    y_range: range(1),
                    dashed: c.dashed,
                    matched_by: c.matched_by.clone(),
                    match_distance_pt: round(c.match_distance, 3),
                    roundtrip_max_pt: if c.roundtrip_max < 1e-9 {
                        0.0
                    } else {
                        round(c.roundtrip_max, 2)
                    },
                    comparison,
                }
            })
            .collect();
        let b = figure.plot_box;
        manifest.figure.push(FigureManifest {
            id: figure.recipe.id.clone(),
            title: figure.recipe.title.clone(),
            page: figure.recipe.page,
            data_file,
            plot_box: [b.x0, b.y0, b.x1, b.y1].map(|v| round(v, 7)),
            x: axis_manifest(&figure.x),
            y: axis_manifest(&figure.y),
            y2: figure.y2.as_ref().map(axis_manifest),
            annotations: figure.annotations.clone(),
            notes: figure.recipe.notes.clone(),
            warnings: figure.warnings.clone(),
            curve,
        });
    }
    let text = format!("{HEADER}\n{}", toml::to_string(&manifest)?);
    std::fs::write(dir.join("digitized.toml"), text).context("写 digitized.toml")?;
    Ok(())
}

/// 曲线的颜色（核对图上分得开就行）。
pub const PALETTE: [&str; 8] = [
    "#d62728", "#2ca02c", "#1f77b4", "#ff7f0e", "#9467bd", "#8c564b", "#e377c2", "#17becf",
];

/// 叠图：手册原图的线条和文字画成灰色，读出的曲线（数据换回页面坐标）用彩色画在上面，
/// 刻度线标红圈。
pub fn write_overlay(
    path: &Path,
    content: &PageContent,
    words: &[Word],
    figure: &FigureResult,
) -> Result<()> {
    let [x0, y0, x1, y1] = figure.recipe.region;
    let region = Rect::new(x0 - 10.0, y0 - 10.0, x1 + 10.0, y1 + 10.0);
    let scale = 4.0;
    let to_svg = |p: Pt| ((p.x - region.x0) * scale, (region.y1 - p.y) * scale);
    let mut svg = String::new();
    writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.1} {h:.1}">"#,
        w = region.width() * scale,
        h = region.height() * scale
    )?;
    writeln!(svg, r##"<rect width="100%" height="100%" fill="#fff"/>"##)?;
    for item in &content.paths {
        let Some(bounds) = item.bounds() else {
            continue;
        };
        if !region.contains_rect(&bounds, 0.0) {
            continue;
        }
        let mut d = String::new();
        for subpath in &item.subpaths {
            for (i, p) in subpath.flatten(0.05).into_iter().enumerate() {
                let (x, y) = to_svg(p);
                write!(d, "{}{x:.2} {y:.2} ", if i == 0 { "M" } else { "L" })?;
            }
        }
        match item.paint {
            Paint::Fill => {
                // 原来的颜色淡一半：白底还是白的，黑字、黑条是灰的。
                let [r, g, b] = item
                    .fill
                    .approx_rgb()
                    .map(|c| (255.0 * (0.5 + 0.5 * c.clamp(0.0, 1.0))).round() as u8);
                writeln!(svg, r##"<path d="{d}" fill="#{r:02x}{g:02x}{b:02x}"/>"##)?
            }
            _ => writeln!(
                svg,
                r##"<path d="{d}" fill="none" stroke="#bbb" stroke-width="{:.2}"/>"##,
                (item.line_width * scale).max(1.0) * 1.5
            )?,
        }
    }
    for word in words
        .iter()
        .filter(|w| w.up.y > 0.99 && region.contains(w.origin, 0.0))
    {
        let (x, y) = to_svg(word.origin);
        writeln!(
            svg,
            r##"<text x="{x:.1}" y="{y:.1}" font-family="Helvetica, Arial, sans-serif" font-size="{:.1}" fill="#999">{}</text>"##,
            word.size * scale,
            escape(&word.text)
        )?;
    }
    let plot = figure.plot_box;
    let (bx, by) = to_svg(Pt::new(plot.x0, plot.y1));
    writeln!(
        svg,
        r##"<rect x="{bx:.2}" y="{by:.2}" width="{:.2}" height="{:.2}" fill="none" stroke="#4a90d9" stroke-dasharray="6 4"/>"##,
        plot.width() * scale,
        plot.height() * scale
    )?;
    let axes = [Some(&figure.x), Some(&figure.y), figure.y2.as_ref()];
    for axis in axes.into_iter().flatten() {
        for tick in &axis.ticks {
            let p = match axis.side {
                Side::Bottom => Pt::new(tick.position, plot.y0),
                Side::Top => Pt::new(tick.position, plot.y1),
                Side::Left => Pt::new(plot.x0, tick.position),
                Side::Right => Pt::new(plot.x1, tick.position),
            };
            let (x, y) = to_svg(p);
            writeln!(
                svg,
                r##"<circle cx="{x:.2}" cy="{y:.2}" r="6" fill="none" stroke="#d62728" stroke-width="1.5"/>"##
            )?;
        }
    }
    for line in &figure.unused {
        let points: String = line
            .iter()
            .map(|&p| to_svg(p))
            .map(|(x, y)| format!("{x:.2},{y:.2} "))
            .collect();
        writeln!(
            svg,
            r##"<polyline points="{points}" fill="none" stroke="#f5a623" stroke-width="1.5"/>"##
        )?;
    }
    for (i, curve) in figure.curves.iter().enumerate() {
        let color = PALETTE[i % PALETTE.len()];
        let y_axis = if curve.uses_y2 {
            figure.y2.as_ref().expect("用 y2 的曲线有 y2")
        } else {
            &figure.y
        };
        let back: Vec<Pt> = curve
            .data
            .iter()
            .map(|d| Pt::new(figure.x.to_page(d[0]), y_axis.to_page(d[1])))
            .collect();
        let points: String = back
            .iter()
            .map(|&p| to_svg(p))
            .map(|(x, y)| format!("{x:.2},{y:.2} "))
            .collect();
        writeln!(
            svg,
            r#"<polyline points="{points}" fill="none" stroke="{color}" stroke-width="1.2"/>"#
        )?;
        if let Some(&end) = back.last() {
            let (x, y) = to_svg(end);
            writeln!(
                svg,
                r#"<text x="{:.1}" y="{:.1}" font-family="Helvetica, Arial, sans-serif" font-size="22" fill="{color}">{}</text>"#,
                x + 6.0,
                y,
                escape(&curve.name)
            )?;
        }
    }
    svg.push_str("</svg>\n");
    std::fs::write(path, svg).with_context(|| format!("写 {}", path.display()))
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
