//! 工业仪器直方图示波窗（`HistogramPanel`）：
//! - 数据来自引擎的 `spektrum_core::histogram::GpuHistogram`（规格 `docs/specs/histogram.md`）：
//!   渲染线程在读回预览帧的同一次提交里统计，只多读回 1,040 字节，和 Web 端同一份实现；
//! - 嵌入 `surfaceRecessedDeep` 深 CNC 凹槽内，带 `1/4, 1/2, 3/4` 细网格线；
//! - 中性亮度主导包络 + 极克制低饱和 RGB 细线轮廓；左右顶角暗部/高光溢出点统一用正红信号色提示。

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

use crate::theme::StudioTokens;
use crate::ui::{InstrumentStyleExt as _, InstrumentTier};

pub use spektrum_core::histogram::{HISTOGRAM_BINS, HistogramData};

/// 工业示波窗直方图视图组件（嵌入右侧参数面板顶部）。
#[derive(IntoElement)]
pub struct HistogramView {
    data: Option<HistogramData>,
}

impl HistogramView {
    pub fn new(data: Option<HistogramData>) -> Self {
        Self { data }
    }
}

/// 独立可观测直方图实体：只在新帧直方图到达时单独重绘自身，不触发整个编辑器的重排。
#[derive(Default)]
pub struct HistogramPanel {
    data: Option<HistogramData>,
}

impl HistogramPanel {
    pub fn new() -> Self {
        Self { data: None }
    }

    pub fn set_data(&mut self, data: Option<HistogramData>, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }
}

impl Render for HistogramPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        HistogramView::new(self.data.clone())
    }
}

fn paint_area(
    bins: &[f32; HISTOGRAM_BINS],
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let pad_top = 5.0;
    let usable_h = (h - pad_top).max(1.0);
    let x0 = f32::from(bounds.origin.x);
    let y_bot = f32::from(bounds.origin.y) + h;
    let step = w / (HISTOGRAM_BINS - 1) as f32;

    let mut builder = PathBuilder::fill();
    builder.move_to(point(px(x0), px(y_bot)));
    for (i, &v) in bins.iter().enumerate() {
        let x = x0 + i as f32 * step;
        let y = y_bot - v.clamp(0.0, 1.0) * usable_h;
        builder.line_to(point(px(x), px(y)));
    }
    builder.line_to(point(px(x0 + w), px(y_bot)));
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_stroke(
    bins: &[f32; HISTOGRAM_BINS],
    bounds: Bounds<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let pad_top = 5.0;
    let usable_h = (h - pad_top).max(1.0);
    let x0 = f32::from(bounds.origin.x);
    let y_bot = f32::from(bounds.origin.y) + h;
    let step = w / (HISTOGRAM_BINS - 1) as f32;

    let mut builder = PathBuilder::stroke(px(width));
    for (i, &v) in bins.iter().enumerate() {
        let x = x0 + i as f32 * step;
        let y = y_bot - v.clamp(0.0, 1.0) * usable_h;
        if i == 0 {
            builder.move_to(point(px(x), px(y)));
        } else {
            builder.line_to(point(px(x), px(y)));
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

impl RenderOnce for HistogramView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let shadow_clip = self.data.as_ref().is_some_and(|d| d.shadow_clip);
        let highlight_clip = self.data.as_ref().is_some_and(|d| d.highlight_clip);
        let has_data = self.data.is_some();

        let shadow_dot = if shadow_clip {
            tokens.hist_clip_active
        } else {
            tokens.hist_clip_idle
        };
        let highlight_dot = if highlight_clip {
            tokens.hist_clip_active
        } else {
            tokens.hist_clip_idle
        };

        let hist_luma_fill = tokens.hist_luma_fill;
        let hist_luma_stroke = tokens.hist_luma_stroke;
        let hist_red = tokens.hist_red;
        let hist_green = tokens.hist_green;
        let hist_blue = tokens.hist_blue;
        let hist_grid = tokens.hist_grid;
        let data = self.data;

        div()
            .relative()
            .w_full()
            .h(px(66.0))
            .overflow_hidden()
            .instrument_surface(InstrumentTier::RecessedDeep, cx)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        // 1/4, 1/2, 3/4 精密垂直网格线 + 1/2 水平参考线。
                        for frac in [0.25f32, 0.50, 0.75] {
                            let x = bounds.origin.x + px((w * frac).round());
                            window.paint_quad(fill(
                                Bounds::new(point(x, bounds.origin.y), size(px(1.0), px(h))),
                                hist_grid,
                            ));
                        }
                        let mid_y = bounds.origin.y + px((h * 0.5).round());
                        window.paint_quad(fill(
                            Bounds::new(point(bounds.origin.x, mid_y), size(px(w), px(1.0))),
                            hist_grid,
                        ));
                        if let Some(hist) = &data {
                            // 中性亮度主导包络 + 极克制低饱和 RGB 细线轮廓。
                            paint_area(&hist.luma, bounds, hist_luma_fill, window);
                            paint_stroke(&hist.r, bounds, 0.9, hist_red, window);
                            paint_stroke(&hist.g, bounds, 0.9, hist_green, window);
                            paint_stroke(&hist.b, bounds, 0.9, hist_blue, window);
                            paint_stroke(&hist.luma, bounds, 1.2, hist_luma_stroke, window);
                        }
                    },
                )
                .size_full(),
            )
            .when(has_data, |el| {
                let shadow_tip: SharedString = if shadow_clip {
                    t!("histogram.shadow_clip_active").into()
                } else {
                    t!("histogram.shadow_clip_idle").into()
                };
                let highlight_tip: SharedString = if highlight_clip {
                    t!("histogram.highlight_clip_active").into()
                } else {
                    t!("histogram.highlight_clip_idle").into()
                };
                el.child(
                    h_flex()
                        .absolute()
                        .top_1()
                        .left_1p5()
                        .right_1p5()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .id("hist-shadow-clip")
                                .p_0p5()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(shadow_tip.clone()).build(window, cx)
                                })
                                .child(div().size(px(5.0)).rounded_full().bg(shadow_dot)),
                        )
                        .child(
                            div()
                                .id("hist-highlight-clip")
                                .p_0p5()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(highlight_tip.clone()).build(window, cx)
                                })
                                .child(div().size(px(5.0)).rounded_full().bg(highlight_dot)),
                        ),
                )
            })
            .when(!has_data, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.0))
                        .text_color(tokens.text_tertiary)
                        .child(t!("histogram.empty")),
                )
            })
    }
}
