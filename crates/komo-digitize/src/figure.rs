//! 读一张图：找坐标框，按刻度数字自动定标，认出曲线，换成数据坐标。
//!
//! - 坐标框：区域里横线、竖线（描边的线段，或很细的填充矩形）中长的那些，外接矩形就是框。
//! - 定标：刻度数字（横排的数）在框的某一边排成一行或一列；刻度线是碰到这条边的竖线（或横线），
//!   框的两条边也算。先用数字的中心粗拟合一条直线（数字相对刻度线的固定偏移被截距吸收），
//!   预测每个数字的刻度线位置，挑离预测最近的刻度线；再用刻度线的位置重新拟合。
//!   对数轴拟合 lg(数)。残差超过 [`MAX_RESIDUAL`] 就报错：多半是数字配错了刻度。
//! - 曲线：框里描边的、不全是横竖线的子路径；同样式、首尾相接的接成一条。按配方的标注或数据点
//!   认是哪条。贝塞尔曲线按 [`FLATTEN_TOLERANCE`] 展平。

use anyhow::{Context, Result, bail};

use crate::Word;
use crate::geom::{Pt, Rect, distance_to_polyline};
use crate::pdf::content::{Color, PageContent, Paint};
use crate::recipe::{AxisRecipe, FigureRecipe, Scale, Side};

/// 定标的残差上限（点）。厂商手册的刻度是软件画的，实际残差在 0.01 点以下。
pub const MAX_RESIDUAL: f64 = 0.3;
/// 贝塞尔曲线展平的容差（点）。1 点 ≈ 0.35 mm，手册的图里 1 点约合 0.02–0.03 个密度单位。
pub const FLATTEN_TOLERANCE: f64 = 0.005;

/// 一条横线或竖线。
#[derive(Clone, Copy, Debug)]
struct Rule {
    vertical: bool,
    /// 竖线的 x，横线的 y。
    at: f64,
    lo: f64,
    hi: f64,
}

/// 一个刻度：数字和刻度线的位置（点）。
#[derive(Clone, Debug)]
pub struct Tick {
    pub value: f64,
    pub position: f64,
}

/// 一根轴的定标：t = a + b·位置，t 是数（线性轴）或 lg(数)（对数轴）。
#[derive(Clone, Debug)]
pub struct AxisFit {
    pub recipe: AxisRecipe,
    pub side: Side,
    pub ticks: Vec<Tick>,
    pub a: f64,
    pub b: f64,
    /// 刻度线位置对拟合的最大偏差（点）。
    pub max_residual: f64,
}

impl AxisFit {
    pub fn to_data(&self, position: f64) -> f64 {
        let t = self.a + self.b * position;
        match self.recipe.scale {
            Scale::Linear => t,
            Scale::Log10 => 10f64.powf(t),
        }
    }

    pub fn to_page(&self, value: f64) -> f64 {
        let t = match self.recipe.scale {
            Scale::Linear => value,
            Scale::Log10 => value.log10(),
        };
        (t - self.a) / self.b
    }

    fn horizontal(&self) -> bool {
        matches!(self.side, Side::Bottom | Side::Top)
    }
}

/// 认出来的一条曲线。
#[derive(Clone, Debug)]
pub struct Curve {
    pub name: String,
    /// 用第二纵轴。
    pub uses_y2: bool,
    /// 页面坐标的折线（按横坐标从小到大）。
    pub page_points: Vec<Pt>,
    /// 数据坐标。
    pub data: Vec<[f64; 2]>,
    pub dashed: bool,
    /// 怎么认的：标注文字或数据点，和它到曲线的距离（点）。
    pub matched_by: String,
    pub match_distance: f64,
    /// 数据坐标换回页面坐标，和原折线的最大偏差（点）：检查换算本身。
    pub roundtrip_max: f64,
}

/// 一张图读出的全部结果。
#[derive(Clone, Debug)]
pub struct FigureResult {
    pub recipe: FigureRecipe,
    pub plot_box: Rect,
    pub x: AxisFit,
    pub y: AxisFit,
    pub y2: Option<AxisFit>,
    pub curves: Vec<Curve>,
    /// 框里的文字（按行），记下测试条件之类。
    pub annotations: Vec<String>,
    /// 框里没认领的线（页面坐标的折线）。
    pub unused: Vec<Vec<Pt>>,
    pub warnings: Vec<String>,
}

/// 框里的一段候选曲线。
#[derive(Clone, Debug)]
struct Piece {
    points: Vec<Pt>,
    line_width: f64,
    dash: Vec<f64>,
    color: Color,
    /// 全是横线、竖线（`join_by_draw_order` 时才收：接在曲线上的才留，见那个函数）。
    axis_aligned: bool,
}

/// 线宽相差多少以内算同一样式（点）的缺省值。
const LINE_WIDTH_TOLERANCE: f64 = 0.01;

impl Piece {
    fn same_style(&self, other: &Piece, width_tolerance: f64) -> bool {
        (self.line_width - other.line_width).abs() < width_tolerance
            && self.dash.len() == other.dash.len()
            && self
                .dash
                .iter()
                .zip(&other.dash)
                .all(|(a, b)| (a - b).abs() < 0.01)
            && self.color == other.color
    }

    fn length(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].distance(w[1])).sum()
    }
}

pub fn extract(
    content: &PageContent,
    words: &[Word],
    recipe: &FigureRecipe,
) -> Result<FigureResult> {
    let [x0, y0, x1, y1] = recipe.region;
    let region = Rect::new(x0, y0, x1, y1);
    let mut warnings = Vec::new();

    let rules = collect_rules(content, &region);
    let plot_box =
        plot_box(&rules, &region).with_context(|| format!("图 {}：找不到坐标框", recipe.id))?;

    let numbers: Vec<(f64, &Word)> = words
        .iter()
        .filter(|w| w.up.y > 0.99 && region.contains(w.origin, 0.0))
        .filter_map(|w| parse_number(&w.text).map(|v| (v, w)))
        .collect();
    let fit = |axis: &AxisRecipe, default: Side| {
        let side = axis.side.unwrap_or(default);
        fit_axis(axis, side, &plot_box, &rules, &numbers).with_context(|| {
            format!(
                "图 {} 的{}轴（{}）定标",
                recipe.id,
                side_name(side),
                axis.quantity
            )
        })
    };
    let x = fit(&recipe.x, Side::Bottom)?;
    let y = fit(&recipe.y, Side::Left)?;
    let y2 = recipe
        .y2
        .as_ref()
        .map(|axis| fit(axis, Side::Right))
        .transpose()?;
    if !x.horizontal() || y.horizontal() || y2.as_ref().is_some_and(AxisFit::horizontal) {
        bail!("图 {}：横轴的刻度要在上下两边，纵轴的在左右两边", recipe.id);
    }

    let mut pieces = collect_pieces(content, &plot_box, recipe.join_by_draw_order);
    let width_tolerance = recipe.line_width_tolerance.unwrap_or(LINE_WIDTH_TOLERANCE);
    if recipe.join_by_draw_order {
        join_pieces_by_draw_order(&mut pieces, width_tolerance);
    } else {
        join_pieces(&mut pieces, width_tolerance);
    }
    // 太短的、外接框小于 3 点的（画成小圆圈的度数符号之类）不算曲线。
    pieces.retain(|p| {
        p.length() > 5.0
            && Rect::bounding(p.points.iter().copied())
                .is_some_and(|b| b.width().max(b.height()) >= 3.0)
    });

    let horizontal_words: Vec<&Word> = words
        .iter()
        .filter(|w| w.up.y > 0.99 && region.contains(w.origin, 0.0))
        .collect();
    let mut assigned = vec![false; pieces.len()];
    let mut curves: Vec<Curve> = Vec::new();
    for curve in &recipe.curves {
        let uses_y2 = match curve.axis.as_deref() {
            None | Some("y") => false,
            Some("y2") if y2.is_some() => true,
            Some(other) => bail!(
                "曲线 {} 的纵轴 {other} 不对（y 或 y2，y2 要在配方里定义）",
                curve.name
            ),
        };
        let y_axis = if uses_y2 {
            y2.as_ref().expect("上面查过")
        } else {
            &y
        };
        let (anchor, matched_by) = match (&curve.near, &curve.label) {
            (Some([dx, dy]), _) => (
                Pt::new(x.to_page(*dx), y_axis.to_page(*dy)),
                format!("数据点 [{dx}, {dy}]"),
            ),
            (None, Some(label)) => (
                label_anchor(&horizontal_words, label)
                    .with_context(|| format!("图 {} 的曲线 {}", recipe.id, curve.name))?,
                format!("标注 “{label}”"),
            ),
            (None, None) => bail!("曲线 {} 要写 label 或 near", curve.name),
        };
        let best = pieces
            .iter()
            .enumerate()
            .filter(|(i, p)| !assigned[*i] && curve.dashed.is_none_or(|d| d == !p.dash.is_empty()))
            .map(|(i, p)| (i, distance_to_polyline(anchor, &p.points)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((index, distance)) = best else {
            bail!("图 {}：曲线 {} 没有可选的线了", recipe.id, curve.name);
        };
        if distance > 25.0 {
            warnings.push(format!(
                "曲线 {} 离{}有 {distance:.1} 点，可能认错了",
                curve.name, matched_by
            ));
        }
        assigned[index] = true;
        let piece = &pieces[index];
        let mut page_points = piece.points.clone();
        if page_points.first().map(|p| p.x) > page_points.last().map(|p| p.x) {
            page_points.reverse();
        }
        page_points.dedup_by(|a, b| a.distance(*b) < 1e-9);
        // 陡峭矢量贝塞尔曲线在底框/顶框起笔或收笔时，首尾单个采样点可能因切线略微向内倾斜而出现
        // 亚线宽级回折（如 H-1-2393t 青层感光度在 580 nm 底框起笔回勾 0.058 点）；仅裁剪 ≤ 0.2 点
        // 的首/尾单点微回勾以保证下游插值严格单调，并记入 warnings，更大回折仍交由第二层校验拦截。
        const ENDPOINT_HOOK_PT: f64 = 0.2;
        if page_points.len() >= 3 {
            let hook = page_points[0].x - page_points[1].x;
            if hook > 0.0 && hook <= ENDPOINT_HOOK_PT {
                page_points.remove(0);
                warnings.push(format!(
                    "曲线 {} 起点存在 {hook:.3} 点亚线宽起笔回勾，已裁剪首点",
                    curve.name
                ));
            }
        }
        if page_points.len() >= 3 {
            let n = page_points.len();
            let hook = page_points[n - 2].x - page_points[n - 1].x;
            if hook > 0.0 && hook <= ENDPOINT_HOOK_PT {
                page_points.pop();
                warnings.push(format!(
                    "曲线 {} 终点存在 {hook:.3} 点亚线宽收笔回勾，已裁剪末点",
                    curve.name
                ));
            }
        }
        let mut matched_by = matched_by;
        if let Some(base_name) = &curve.base {
            let base = curves
                .iter()
                .find(|c| &c.name == base_name && c.uses_y2 == uses_y2)
                .with_context(|| {
                    format!(
                        "图 {} 的曲线 {}：base 写的 {base_name} 要在前面、用同一个纵轴",
                        recipe.id, curve.name
                    )
                })?;
            // 只在画出的这段和共用线接上的一端（分岔处，相距不到 BRANCH 点）接：另一端是本条自己的
            // 终点（Ever-Beauty 的 B 在肩部比 R 低，终点不能接回 R）。
            const BRANCH: f64 = 1.5;
            let (first, last) = (page_points[0], page_points[page_points.len() - 1]);
            let joins = |p: Pt| distance_to_polyline(p, &base.page_points) < BRANCH;
            let (join_first, join_last) = (joins(first), joins(last));
            if !join_first && !join_last {
                bail!(
                    "图 {} 的曲线 {}：两端都没接上 base {base_name}（相距 {BRANCH} 点以上）",
                    recipe.id,
                    curve.name
                );
            }
            let before: Vec<Pt> = base
                .page_points
                .iter()
                .filter(|p| join_first && p.x < first.x - 0.05)
                .copied()
                .collect();
            let after: Vec<Pt> = base
                .page_points
                .iter()
                .filter(|p| join_last && p.x > last.x + 0.05)
                .copied()
                .collect();
            let sides = match (before.is_empty(), after.is_empty()) {
                (false, false) => "两头",
                (false, true) => "左边",
                (true, false) => "右边",
                (true, true) => "（没有可接的）",
            };
            matched_by.push_str(&format!("，{sides}接 {base_name} 的线"));
            page_points = before.into_iter().chain(page_points).chain(after).collect();
        }
        let data: Vec<[f64; 2]> = page_points
            .iter()
            .map(|p| [x.to_data(p.x), y_axis.to_data(p.y)])
            .collect();
        let roundtrip_max = page_points
            .iter()
            .zip(&data)
            .map(|(p, d)| p.distance(Pt::new(x.to_page(d[0]), y_axis.to_page(d[1]))))
            .fold(0.0, f64::max);
        curves.push(Curve {
            name: curve.name.clone(),
            uses_y2,
            page_points,
            data,
            dashed: !piece.dash.is_empty(),
            matched_by,
            match_distance: distance,
            roundtrip_max,
        });
    }
    let unused: Vec<Vec<Pt>> = pieces
        .iter()
        .zip(&assigned)
        .filter(|(_, used)| !**used)
        .map(|(p, _)| p.points.clone())
        .collect();
    if !unused.is_empty() {
        warnings.push(format!(
            "框里还有 {} 条线没认领（叠图里是灰的）",
            unused.len()
        ));
    }
    let annotations = text_lines(&horizontal_words, &plot_box);
    Ok(FigureResult {
        recipe: recipe.clone(),
        plot_box,
        x,
        y,
        y2,
        curves,
        annotations,
        unused,
        warnings,
    })
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Bottom => "下",
        Side::Top => "上",
        Side::Left => "左",
        Side::Right => "右",
    }
}

/// 刻度数字：可以带正负号、小数点；减号可以是 U+2212 或短横。
pub fn parse_number(text: &str) -> Option<f64> {
    let normalized: String = text
        .chars()
        .map(|c| match c {
            '\u{2212}' | '\u{2013}' | '\u{2012}' => '-',
            c => c,
        })
        .collect();
    let body = normalized.strip_prefix(['-', '+']).unwrap_or(&normalized);
    if body.is_empty()
        || !body.chars().all(|c| c.is_ascii_digit() || c == '.')
        || body.matches('.').count() > 1
        || body == "."
    {
        return None;
    }
    normalized.parse().ok()
}

fn collect_rules(content: &PageContent, region: &Rect) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut push = |a: Pt, b: Pt| {
        if !(region.contains(a, 1.0) && region.contains(b, 1.0)) {
            return;
        }
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        if dx <= 0.05 && dy > 0.05 {
            rules.push(Rule {
                vertical: true,
                at: (a.x + b.x) / 2.0,
                lo: a.y.min(b.y),
                hi: a.y.max(b.y),
            });
        } else if dy <= 0.05 && dx > 0.05 {
            rules.push(Rule {
                vertical: false,
                at: (a.y + b.y) / 2.0,
                lo: a.x.min(b.x),
                hi: a.x.max(b.x),
            });
        }
    };
    for item in &content.paths {
        for subpath in &item.subpaths {
            if !subpath.is_axis_aligned(0.05) {
                continue;
            }
            let thin = Rect::bounding(subpath.points()).filter(|b| {
                let (short, long) = (b.width().min(b.height()), b.width().max(b.height()));
                short < 1.5 && long > short
            });
            let closed = subpath.closed
                || subpath
                    .segments
                    .last()
                    .is_some_and(|s| s.end().distance(subpath.start) < 0.05);
            if let Some(bounds) = thin.filter(|_| closed || item.paint == Paint::Fill) {
                // 画成细长矩形（描边或填充）的线和刻度：取中线。
                if bounds.width() < bounds.height() {
                    let x = (bounds.x0 + bounds.x1) / 2.0;
                    push(Pt::new(x, bounds.y0), Pt::new(x, bounds.y1));
                } else {
                    let y = (bounds.y0 + bounds.y1) / 2.0;
                    push(Pt::new(bounds.x0, y), Pt::new(bounds.x1, y));
                }
            } else if item.strokes() {
                let mut from = subpath.start;
                for segment in &subpath.segments {
                    let to = segment.end();
                    push(from, to);
                    from = to;
                }
                if subpath.closed {
                    push(from, subpath.start);
                }
            }
        }
    }
    rules
}

/// 坐标框：长的横线、竖线的外接矩形。“长”是至少区域宽（高）的 30%。
fn plot_box(rules: &[Rule], region: &Rect) -> Option<Rect> {
    let long: Vec<&Rule> = rules
        .iter()
        .filter(|r| {
            let extent = if r.vertical {
                region.height()
            } else {
                region.width()
            };
            r.hi - r.lo >= 0.3 * extent
        })
        .collect();
    let has_both = long.iter().any(|r| r.vertical) && long.iter().any(|r| !r.vertical);
    if !has_both {
        return None;
    }
    Rect::bounding(long.iter().flat_map(|r| {
        if r.vertical {
            [Pt::new(r.at, r.lo), Pt::new(r.at, r.hi)]
        } else {
            [Pt::new(r.lo, r.at), Pt::new(r.hi, r.at)]
        }
    }))
}

fn fit_axis(
    axis: &AxisRecipe,
    side: Side,
    plot: &Rect,
    rules: &[Rule],
    numbers: &[(f64, &Word)],
) -> Result<AxisFit> {
    const TOUCH: f64 = 0.75;
    // 碰到这条边的刻度线（含框的两条边）。
    let (edge, lo, hi) = match side {
        Side::Bottom => (plot.y0, plot.x0, plot.x1),
        Side::Top => (plot.y1, plot.x0, plot.x1),
        Side::Left => (plot.x0, plot.y0, plot.y1),
        Side::Right => (plot.x1, plot.y0, plot.y1),
    };
    if let Some([v0, v1]) = axis.bounds {
        let to_t = |v: f64| -> Result<f64> {
            match axis.scale {
                Scale::Linear => Ok(v),
                Scale::Log10 if v > 0.0 => Ok(v.log10()),
                Scale::Log10 => bail!("对数轴的边界 {v} 必须 > 0"),
            }
        };
        let (t0, t1) = (to_t(v0)?, to_t(v1)?);
        let b = (t1 - t0) / (hi - lo);
        let a = t0 - b * lo;
        return Ok(AxisFit {
            recipe: axis.clone(),
            side,
            ticks: vec![
                Tick {
                    value: v0,
                    position: lo,
                },
                Tick {
                    value: v1,
                    position: hi,
                },
            ],
            a,
            b,
            max_residual: 0.0,
        });
    }
    let horizontal = matches!(side, Side::Bottom | Side::Top);
    let mut positions: Vec<f64> = rules
        .iter()
        .filter(|r| r.vertical == horizontal)
        .filter(|r| r.lo <= edge + TOUCH && r.hi >= edge - TOUCH)
        .filter(|r| r.at >= lo - TOUCH && r.at <= hi + TOUCH)
        .map(|r| r.at)
        .chain([lo, hi])
        .collect();
    positions.sort_by(f64::total_cmp);
    positions.dedup_by(|a, b| (*a - *b).abs() < 0.05);

    // 这条边外侧的数字。
    let mut labels: Vec<(f64, f64)> = match side {
        Side::Bottom | Side::Top => {
            let near: Vec<&(f64, &Word)> = numbers
                .iter()
                .filter(|(_, w)| {
                    let center = (w.origin.x + w.end.x) / 2.0;
                    let inside_span = center >= lo - 2.0 * w.size && center <= hi + 2.0 * w.size;
                    let outside = match side {
                        Side::Bottom => {
                            w.origin.y + 0.7 * w.size < edge + 0.5
                                && w.origin.y > edge - 4.0 * w.size
                        }
                        _ => w.origin.y > edge - 0.5 && w.origin.y < edge + 3.0 * w.size,
                    };
                    inside_span && outside
                })
                .collect();
            // 离边最近的一行。
            let row = match side {
                Side::Bottom => near
                    .iter()
                    .map(|(_, w)| w.origin.y)
                    .fold(f64::NEG_INFINITY, f64::max),
                _ => near
                    .iter()
                    .map(|(_, w)| w.origin.y)
                    .fold(f64::INFINITY, f64::min),
            };
            near.iter()
                .filter(|(_, w)| (w.origin.y - row).abs() < 0.3 * w.size)
                .map(|(v, w)| (*v, (w.origin.x + w.end.x) / 2.0))
                .collect()
        }
        Side::Left | Side::Right => numbers
            .iter()
            .filter(|(_, w)| {
                let center = w.origin.y + 0.36 * w.size;
                let inside_span = center >= lo - w.size && center <= hi + w.size;
                let outside = match side {
                    Side::Left => w.end.x < edge + 0.5 && w.end.x > edge - 8.0 * w.size,
                    _ => w.origin.x > edge - 0.5 && w.origin.x < edge + 8.0 * w.size,
                };
                inside_span && outside
            })
            .map(|(v, w)| (*v, w.origin.y + 0.36 * w.size))
            .collect(),
    };
    labels.sort_by(|a, b| a.1.total_cmp(&b.1));
    if labels.len() < 2 {
        bail!("{}边只找到 {} 个刻度数字", side_name(side), labels.len());
    }
    // 手册印错的数字，先换成应是的。按印的数查表，各条同时换，对调的两个数也能写。
    let mut used = vec![false; axis.misprints.len()];
    for label in labels.iter_mut() {
        if let Some(index) = axis.misprints.iter().position(|m| m[0] == label.0) {
            label.0 = axis.misprints[index][1];
            used[index] = true;
        }
    }
    if let Some(index) = used.iter().position(|u| !u) {
        let [printed, actual] = axis.misprints[index];
        bail!(
            "配方说{}边把 {actual} 印成了 {printed}，但这一边没有数字 {printed}",
            side_name(side)
        );
    }
    // 画偏了的刻度不参与定标。
    for value in &axis.exclude {
        let before = labels.len();
        labels.retain(|l| l.0 != *value);
        if labels.len() == before {
            bail!(
                "配方说{}边的刻度 {value} 不参与定标，但这一边没有这个数字",
                side_name(side)
            );
        }
    }
    if labels.len() < 2 {
        bail!("{}边去掉不参与定标的刻度后不到 2 个", side_name(side));
    }
    let (ticks, a, b, max_residual) = match fit_labels(axis.scale, &labels, &positions) {
        Ok(fit) => fit,
        // 两个数字怎么都对得上，至少要 4 个才能看出是哪个错。
        Err(error) if labels.len() < 4 => return Err(error),
        Err(error) => {
            // 去掉一个（数字够多时两个）其余就对得上的，多半是那几个数字印错了（第二层校验）。
            let fits_without = |skip: &[usize]| {
                let rest: Vec<(f64, f64)> = labels
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !skip.contains(i))
                    .map(|(_, &l)| l)
                    .collect();
                fit_labels(axis.scale, &rest, &positions).is_ok()
            };
            let n = labels.len();
            let mut suspects: Vec<String> = (0..n)
                .filter(|&i| fits_without(&[i]))
                .map(|i| format!("{}", labels[i].0))
                .collect();
            if suspects.is_empty() && n >= 5 {
                suspects = (0..n)
                    .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
                    .filter(|&(i, j)| fits_without(&[i, j]))
                    .map(|(i, j)| format!("{} 和 {}", labels[i].0, labels[j].0))
                    .collect();
            }
            if suspects.is_empty() {
                return Err(error);
            }
            bail!(
                "{error}；去掉数字 {} 其余就对得上：可能是手册印错了数字或画偏了刻度，核对后在配方里用 misprints 更正或用 exclude 去掉",
                suspects.join("，或 ")
            );
        }
    };
    Ok(AxisFit {
        recipe: axis.clone(),
        side,
        ticks,
        a,
        b,
        max_residual,
    })
}

/// 按数字（数, 中心位置）和刻度线的位置定标，返回配上的刻度、t = a + b·位置、最大残差。
fn fit_labels(
    scale: Scale,
    labels: &[(f64, f64)],
    positions: &[f64],
) -> Result<(Vec<Tick>, f64, f64, f64)> {
    let transform = |v: f64| match scale {
        Scale::Linear => Ok(v),
        Scale::Log10 if v > 0.0 => Ok(v.log10()),
        Scale::Log10 => bail!("对数轴上有数字 {v}"),
    };
    // 粗拟合：数字的中心。
    let rough: Vec<(f64, f64)> = labels
        .iter()
        .map(|&(v, c)| Ok((c, transform(v)?)))
        .collect::<Result<_>>()?;
    let (a0, b0) = least_squares(&rough).context("刻度数字的位置都一样")?;
    let predicted: Vec<f64> = rough.iter().map(|&(_, t)| (t - a0) / b0).collect();
    let spacing = predicted
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(f64::INFINITY, f64::min);
    let tolerance = (0.4 * spacing).min(4.0);
    let mut ticks = Vec::new();
    for ((value, _), guess) in labels.iter().zip(&predicted) {
        let nearest = positions
            .iter()
            .copied()
            .min_by(|a, b| (a - guess).abs().total_cmp(&(b - guess).abs()));
        match nearest {
            Some(p) if (p - guess).abs() <= tolerance => ticks.push(Tick {
                value: *value,
                position: p,
            }),
            _ => bail!("数字 {value} 附近（{guess:.2} 点）{tolerance:.2} 点以内没有刻度线"),
        }
    }
    if ticks
        .windows(2)
        .any(|w| (w[0].position - w[1].position).abs() < 0.05)
    {
        bail!("两个数字配到了同一条刻度线");
    }
    let points: Vec<(f64, f64)> = ticks
        .iter()
        .map(|t| Ok((t.position, transform(t.value)?)))
        .collect::<Result<_>>()?;
    let (a, b) = least_squares(&points).context("刻度线位置都一样")?;
    let max_residual = points
        .iter()
        .map(|&(p, t)| ((t - a) / b - p).abs())
        .fold(0.0, f64::max);
    if max_residual > MAX_RESIDUAL {
        bail!("刻度线对拟合的偏差 {max_residual:.3} 点，超过 {MAX_RESIDUAL}：数字可能配错了刻度");
    }
    Ok((ticks, a, b, max_residual))
}

/// 最小二乘直线 t = a + b·p。
fn least_squares(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = points.len() as f64;
    let mean_p = points.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_t = points.iter().map(|p| p.1).sum::<f64>() / n;
    let spp: f64 = points.iter().map(|p| (p.0 - mean_p).powi(2)).sum();
    let spt: f64 = points.iter().map(|p| (p.0 - mean_p) * (p.1 - mean_t)).sum();
    if spp < 1e-12 {
        return None;
    }
    let b = spt / spp;
    Some((mean_t - b * mean_p, b))
}

/// 框里描边的、不全是横竖线的子路径。
/// 框里的描边子路径。横线、竖线是网格和刻度，不收；`keep_axis_aligned` 时也收下来、做上记号
/// （按绘图顺序拼接的曲线里，平的那几段短线也是横线）。
fn collect_pieces(content: &PageContent, plot: &Rect, keep_axis_aligned: bool) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for item in content.paths.iter().filter(|p| p.strokes()) {
        for subpath in &item.subpaths {
            let axis_aligned = subpath.is_axis_aligned(0.05);
            if axis_aligned && !keep_axis_aligned || subpath.segments.is_empty() {
                continue;
            }
            let Some(bounds) = Rect::bounding(subpath.points()) else {
                continue;
            };
            if !plot.contains_rect(&bounds, 1.5) {
                continue;
            }
            pieces.push(Piece {
                points: subpath.flatten(FLATTEN_TOLERANCE),
                line_width: item.line_width,
                dash: item.dash.clone(),
                color: item.stroke.clone(),
                axis_aligned,
            });
        }
    }
    pieces
}

/// 折线从一端起，走出约 2 点后的方向（单位向量）。`from_end` 为真时从尾巴往回走。
fn direction(points: &[Pt], from_end: bool) -> Pt {
    let ordered: Vec<Pt> = if from_end {
        points.iter().rev().copied().collect()
    } else {
        points.to_vec()
    };
    let origin = ordered[0];
    let far = ordered
        .iter()
        .copied()
        .find(|p| p.distance(origin) >= 2.0)
        .unwrap_or(*ordered.last().expect("非空"));
    let d = origin.distance(far).max(1e-12);
    Pt::new((far.x - origin.x) / d, (far.y - origin.y) / d)
}

/// 同样式、首尾重合（相距不到 0.05 点）、接点两侧走向连贯（夹角小于 60°）的接起来：一条线被
/// 画图软件拆成了几段。接点 1 点以内还有别的端点时不接：几条线从差不多同一点出发（MTF 的三条
/// 曲线左端相距不到 1 点）；从同一点出发的两条线接起来会在接点掉头，走向那一条也拦得住
/// （Endura 的特性曲线）。
fn join_pieces(pieces: &mut Vec<Piece>, width_tolerance: f64) {
    const GAP: f64 = 0.05;
    const CROWD: f64 = 1.0;
    loop {
        let ends: Vec<Pt> = pieces
            .iter()
            .flat_map(|p| [p.points[0], *p.points.last().expect("非空")])
            .collect();
        let lonely = |p: Pt| ends.iter().filter(|e| e.distance(p) < CROWD).count() == 2;
        let mut joined = false;
        'outer: for i in 0..pieces.len() {
            for j in 0..pieces.len() {
                if i == j || !pieces[i].same_style(&pieces[j], width_tolerance) {
                    continue;
                }
                let (a_first, a_last) = (pieces[i].points[0], *pieces[i].points.last().unwrap());
                let (b_first, b_last) = (pieces[j].points[0], *pieces[j].points.last().unwrap());
                let mut b = pieces[j].points.clone();
                let mut a = pieces[i].points.clone();
                if a_last.distance(b_first) < GAP && lonely(a_last) {
                } else if a_last.distance(b_last) < GAP && lonely(a_last) {
                    b.reverse();
                } else if a_first.distance(b_last) < GAP && lonely(a_first) {
                    std::mem::swap(&mut a, &mut b);
                } else if a_first.distance(b_first) < GAP && lonely(a_first) {
                    a.reverse();
                } else {
                    continue;
                }
                // a 的尾巴往外的走向，和 b 的开头往里的走向。
                let out = direction(&a, true);
                let into = direction(&b, false);
                if -(out.x * into.x + out.y * into.y) < 0.5 {
                    continue;
                }
                a.extend(b.into_iter().skip(1));
                pieces[i].points = a;
                pieces.remove(j);
                joined = true;
                break 'outer;
            }
        }
        if !joined {
            return;
        }
    }
}

/// 按 PDF 绘图指令顺序把连续的短线段拼成完整曲线（供 `join_by_draw_order = true` 用，如 E-4021）。
/// 每段先按横坐标从小到大整理；当下一段起点的 x 比当前曲线末点往回跳超过 1 点，或样式不同时，
/// 认为开始了下一条曲线。
///
/// 横线、竖线（`axis_aligned`）只在首尾正好接上（相距不到 0.05 点）时并进去：曲线平的那几段
/// （Supra Endura 特性曲线趾部的头四段是水平线）。最后只由横线、竖线组成的那些（网格、刻度）去掉。
fn join_pieces_by_draw_order(pieces: &mut Vec<Piece>, width_tolerance: f64) {
    let input = std::mem::take(pieces);
    let mut joined: Vec<Piece> = Vec::new();
    for mut seg in input {
        if seg.points.first().map(|p| p.x) > seg.points.last().map(|p| p.x) {
            seg.points.reverse();
        }
        let Some(first) = seg.points.first().copied() else {
            continue;
        };
        match joined.last_mut() {
            Some(cur)
                if cur.same_style(&seg, width_tolerance)
                    && cur.points.last().is_some_and(|last| {
                        first.x >= last.x - 1.0
                            && (!(seg.axis_aligned || cur.axis_aligned)
                                || first.distance(*last) < 0.05)
                    }) =>
            {
                let last = *cur.points.last().expect("非空");
                if first.distance(last) < 0.05 {
                    cur.points.extend(seg.points.into_iter().skip(1));
                } else {
                    cur.points.extend(seg.points);
                }
                cur.axis_aligned &= seg.axis_aligned;
            }
            _ => joined.push(seg),
        }
    }
    joined.retain(|p| !p.axis_aligned);
    *pieces = joined;
}

/// 标注的中心：一个词，或者同一行上连着的几个词。
fn label_anchor(words: &[&Word], label: &str) -> Result<Pt> {
    let tokens: Vec<&str> = label.split_whitespace().collect();
    let mut found = Vec::new();
    for first in words {
        if first.text != tokens[0] {
            continue;
        }
        let mut last = *first;
        let mut ok = true;
        for token in &tokens[1..] {
            let next = words.iter().find(|w| {
                w.text == *token
                    && (w.origin.y - last.origin.y).abs() < 0.3 * w.size
                    && w.origin.x > last.end.x - 0.1
                    && w.origin.x - last.end.x < 1.5 * w.size
            });
            match next {
                Some(next) => last = next,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            found.push(Pt::new(
                (first.origin.x + last.end.x) / 2.0,
                first.origin.y + 0.36 * first.size,
            ));
        }
    }
    match found.as_slice() {
        [one] => Ok(*one),
        [] => bail!("图里找不到标注 “{label}”"),
        many => bail!(
            "标注 “{label}” 在图里出现了 {} 次，用 near 指定",
            many.len()
        ),
    }
}

/// 框里的文字按行拼起来。
fn text_lines(words: &[&Word], plot: &Rect) -> Vec<String> {
    let mut inside: Vec<&&Word> = words
        .iter()
        .filter(|w| plot.contains(w.origin, 0.0))
        .collect();
    inside.sort_by(|a, b| {
        b.origin
            .y
            .total_cmp(&a.origin.y)
            .then(a.origin.x.total_cmp(&b.origin.x))
    });
    let mut lines: Vec<(f64, f64, Vec<&Word>)> = Vec::new();
    for word in inside {
        match lines
            .iter_mut()
            .find(|(y, size, _)| (word.origin.y - *y).abs() < 0.3 * size)
        {
            Some(line) => line.2.push(word),
            None => lines.push((word.origin.y, word.size, vec![word])),
        }
    }
    lines
        .into_iter()
        .map(|(_, _, mut ws)| {
            ws.sort_by(|a, b| a.origin.x.total_cmp(&b.origin.x));
            ws.iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}
