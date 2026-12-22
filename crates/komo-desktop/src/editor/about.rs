//! 「关于」页（SIM-06）：展示应用品牌徽标、版本、开源许可、商标声明、引擎所用公开数据与标准的
//! 出处（CIE、ANSI IT2.18；D-25、D-26），以及胶片库中全部胶片与印放介质依据的厂商数据手册出处与
//! 版本日期（条目按胶片包动态列出，不写死款数）。

use std::sync::Arc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;
use komo_core::film::{FilmLibrary, FilmStock, Source, StockKind};
use rust_i18n::t;

use super::stock::natural_cmp;
use crate::assets::brand_icon_large;
use crate::ui::InstrumentSurface;

/// 按类别整理后的胶片库清单（彩色负片、彩色正片、彩色相纸、电影正片、黑白负片、黑白相纸）。
pub struct GroupedStocks {
    pub negatives: Vec<Arc<FilmStock>>,
    pub reversals: Vec<Arc<FilmStock>>,
    pub papers: Vec<Arc<FilmStock>>,
    pub print_films: Vec<Arc<FilmStock>>,
    pub bw_negatives: Vec<Arc<FilmStock>>,
    pub bw_papers: Vec<Arc<FilmStock>>,
}

/// 按类别（负片、正片、彩色相纸、电影正片）整理胶片库并按商品名排序。
pub fn grouped_stocks(library: &FilmLibrary) -> GroupedStocks {
    let sort_kind = |kind: StockKind| {
        let mut items: Vec<Arc<FilmStock>> = library
            .stocks()
            .filter(|stock| stock.kind == kind)
            .collect();
        items.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        items
    };
    GroupedStocks {
        negatives: sort_kind(StockKind::Negative),
        reversals: sort_kind(StockKind::Reversal),
        papers: sort_kind(StockKind::Paper),
        print_films: sort_kind(StockKind::PrintFilm),
        bw_negatives: sort_kind(StockKind::BwNegative),
        bw_papers: sort_kind(StockKind::BwPaper),
    }
}

/// 将单条手册出处格式化为清晰的一行文本。
pub fn format_source_line(source: &Source) -> String {
    let mut parts = Vec::new();
    if !source.publication.is_empty() {
        parts.push(source.publication.as_str());
    }
    if !source.title.is_empty() {
        parts.push(source.title.as_str());
    }
    if !source.edition.is_empty() {
        parts.push(source.edition.as_str());
    }
    if !source.publisher.is_empty() {
        parts.push(source.publisher.as_str());
    }
    let is_template_only = !source.used_for.is_empty()
        && source
            .used_for
            .iter()
            .all(|usage| usage.ends_with("_template"));
    let base = parts.join(" · ");
    // 黑白负片胶片包里的 Kodak WRATTEN 2 滤镜曲线（第 22.2 节）。
    if !source.used_for.is_empty() && source.used_for.iter().all(|usage| usage == "lens_filter") {
        return t!("about.source_lens_filter_line", source = base).into_owned();
    }
    if !is_template_only {
        return base;
    }
    // 借来当模板的手册：拆分染料、颗粒形状（dye_template、granularity_template）和借 MTF（mtf_template）分开写。
    let mtf = source.used_for.iter().any(|usage| usage == "mtf_template");
    let other = source.used_for.iter().any(|usage| usage != "mtf_template");
    match (mtf, other) {
        (true, false) => t!("about.source_mtf_template_line", source = base).into_owned(),
        (true, true) => t!("about.source_dye_mtf_template_line", source = base).into_owned(),
        _ => t!("about.source_template_line", source = base).into_owned(),
    }
}

/// 打开「关于 Komo」对话框（SIM-06）。
pub fn open_about_dialog(library: Arc<FilmLibrary>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let mono_font = theme.mono_font_family.clone();
        let grouped = grouped_stocks(&library);
        let total = grouped.negatives.len()
            + grouped.reversals.len()
            + grouped.papers.len()
            + grouped.print_films.len()
            + grouped.bw_negatives.len()
            + grouped.bw_papers.len();

        let render_group = |heading: SharedString, stocks: &[Arc<FilmStock>]| {
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(heading),
                )
                .children(stocks.iter().map(|stock| {
                    InstrumentSurface::section()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2p5()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(theme.foreground)
                                        .child(stock.name.clone()),
                                )
                                .child(
                                    InstrumentSurface::badge()
                                        .px_1p5()
                                        .py_0p5()
                                        .font_family(mono_font.clone())
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{} · {}", stock.id, stock.data_version)),
                                ),
                        )
                        .children(stock.sources.iter().map(|source| {
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format_source_line(source)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .opacity(0.8)
                                        .child(source.copyright.clone()),
                                )
                        }))
                }))
        };

        // 引擎所用公开数据与标准的出处：名称、引用（可多条）、用途。与 Web 端 `AboutContent.tsx` 一一对应。
        let data_sources: [(SharedString, Vec<SharedString>, SharedString); 3] = [
            (
                t!("about.data_cie_name").into(),
                vec![
                    t!("about.data_cie_cmf").into(),
                    t!("about.data_cie_d65").into(),
                    t!("about.data_cie_d55").into(),
                ],
                t!("about.data_cie_usage").into(),
            ),
            (
                t!("about.data_ansi_name").into(),
                Vec::new(),
                t!("about.data_ansi_usage").into(),
            ),
            (
                t!("about.data_interlayer_name").into(),
                vec![
                    t!("about.data_interlayer_patents").into(),
                    t!("about.data_interlayer_adx").into(),
                ],
                t!("about.data_interlayer_usage").into(),
            ),
        ];
        let data_section = v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(t!("about.data_title")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t!("about.data_intro")),
                    ),
            )
            .children(data_sources.into_iter().map(|(name, cites, usage)| {
                InstrumentSurface::section()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2p5()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .children(cites.into_iter().map(|cite| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(cite)
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .opacity(0.8)
                            .child(usage),
                    )
            }));

        let hero = InstrumentSurface::section()
            .flex()
            .flex_row()
            .items_start()
            .gap_3p5()
            .p_3p5()
            .child(
                brand_icon_large()
                    .flex_none()
                    .size(px(48.0))
                    .rounded(px(6.0)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("Komo"),
                            )
                            .child(
                                InstrumentSurface::badge()
                                    .px_1p5()
                                    .py_0p5()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(t!(
                                        "about.version",
                                        version = env!("CARGO_PKG_VERSION")
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(t!("about.subtitle")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t!("about.license")),
                    )
                    .child(
                        h_flex().pt_1().child(
                            Button::new("about-website")
                                .outline()
                                .xsmall()
                                .icon(IconName::Globe)
                                .label(t!("command.visit_website"))
                                .tooltip(t!("command.website_tooltip"))
                                .on_click(|_, _, cx| {
                                    cx.open_url(crate::locale::website_url());
                                }),
                        ),
                    ),
            );

        let body = v_flex()
            .id("about-scroll-body")
            .max_h(px(480.0))
            .pr_2()
            .gap_4()
            .overflow_y_scrollbar()
            .child(hero)
            .child(
                InstrumentSurface::section()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_3p5()
                    .py_3()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(t!("about.trademarks_title")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t!("about.trademarks_body")),
                    ),
            )
            .child(data_section)
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(t!("about.sources_title", count = total)),
                    )
                    .child(render_group(
                        t!("about.group_negatives", count = grouped.negatives.len()).into(),
                        &grouped.negatives,
                    ))
                    .child(render_group(
                        t!("about.group_reversals", count = grouped.reversals.len()).into(),
                        &grouped.reversals,
                    ))
                    .child(render_group(
                        t!("about.group_papers", count = grouped.papers.len()).into(),
                        &grouped.papers,
                    ))
                    .child(render_group(
                        t!("about.group_print_films", count = grouped.print_films.len()).into(),
                        &grouped.print_films,
                    ))
                    .child(render_group(
                        t!(
                            "about.group_bw_negatives",
                            count = grouped.bw_negatives.len()
                        )
                        .into(),
                        &grouped.bw_negatives,
                    ))
                    .child(render_group(
                        t!("about.group_bw_papers", count = grouped.bw_papers.len()).into(),
                        &grouped.bw_papers,
                    )),
            );

        dialog
            .title(t!("about.title"))
            .width(px(640.0))
            .child(body)
            .footer(DialogFooter::new().child(
                DialogClose::new().trigger(|button| button.small().label(t!("command.close"))),
            ))
    });
}

#[cfg(test)]
mod tests {
    use super::{format_source_line, grouped_stocks};

    #[test]
    fn about_lists_all_stocks_with_datasheet_sources() {
        let library = crate::films::load().unwrap();
        let grouped = grouped_stocks(&library);
        assert_eq!(grouped.negatives.len(), 12);
        assert_eq!(grouped.reversals.len(), 6);
        assert_eq!(grouped.papers.len(), 5);
        assert_eq!(grouped.print_films.len(), 1);
        assert_eq!(grouped.bw_negatives.len(), 3);
        assert_eq!(grouped.bw_papers.len(), 2);
        for stock in grouped
            .negatives
            .into_iter()
            .chain(grouped.reversals)
            .chain(grouped.papers)
            .chain(grouped.print_films)
            .chain(grouped.bw_negatives)
            .chain(grouped.bw_papers)
        {
            assert!(!stock.sources.is_empty(), "{} 缺少手册出处", stock.id);
            for source in &stock.sources {
                let line = format_source_line(source);
                assert!(!line.is_empty(), "{} 出处为空", stock.id);
                assert!(!source.publication.is_empty(), "{} 缺手册编号", stock.id);
            }
        }
        // 黑白负片列出 Kodak WRATTEN 2 的四份滤镜曲线，标成镜头滤镜。
        let tri_x = library.get("kodak-tri-x-400").unwrap();
        let filters = tri_x
            .sources
            .iter()
            .filter(|s| s.used_for == ["lens_filter"])
            .count();
        assert_eq!(filters, 4);
        // 借 MTF 的手册标成 MTF 模板（Pro Image 100 借 Portra 160），不写成拆分 / 颗粒模板。
        let pro_image = library.get("kodak-pro-image-100").unwrap();
        let lines: Vec<String> = pro_image.sources.iter().map(format_source_line).collect();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("E-4051") && l.contains("MTF")),
            "{lines:?}"
        );
    }
}
