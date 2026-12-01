//! 工业仪器直方图示波窗（`HistogramData` + `HistogramPanel`）：
//! - 在渲染线程读回 8 位 BGRA 预览帧时做固定预算均匀抽样（~16K 采样，耗时 < 0.05 ms），
//!   零额外 GPU 开销，不拖慢 60 Hz 实时拖动及高端机型 120 Hz 加分体验（D-40）；
//! - 嵌入 `surfaceRecessedDeep` 深 CNC 凹槽内，带 `1/4, 1/2, 3/4` 细网格线；
//! - 中性亮度主导包络 + 极克制低饱和 RGB 细线轮廓；左右顶角暗部/高光溢出点统一用正红信号色提示。

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

use crate::theme::StudioTokens;
use crate::ui::{InstrumentStyleExt as _, InstrumentTier};

/// 直方图分箱数量（64 档在 ~260 px 宽面板下每档约 4 px，细腻平滑且绘制开销极低）。
pub const HISTOGRAM_BINS: usize = 64;

/// 触发暗部（0）或高光（255）溢出微提示的像素占比门槛（0.1%）。
const CLIP_RATIO_THRESHOLD: f32 = 0.001;

/// 一帧预览画面统计出的 RGB 与亮度分布。
#[derive(Clone, Debug, PartialEq)]
pub struct HistogramData {
    pub r: [f32; HISTOGRAM_BINS],
    pub g: [f32; HISTOGRAM_BINS],
    pub b: [f32; HISTOGRAM_BINS],
    pub luma: [f32; HISTOGRAM_BINS],
    /// 任意通道在 0 处溢出（占比 ≥ 0.1%）。
    pub shadow_clip: bool,
    /// 任意通道在 255 处溢出（占比 ≥ 0.1%）。
    pub highlight_clip: bool,
}

impl HistogramData {
    /// 从 8 位 BGRA 预览帧缓冲区极速抽样统计直方图。
    pub fn from_bgra(pixels: &[u8], width: u32, height: u32) -> Self {
        let total_pixels = (width as usize).saturating_mul(height as usize);
        if total_pixels == 0 || pixels.len() < total_pixels.saturating_mul(4) {
            return Self::empty();
        }

        // 目标抽样约 16,384 点，使 400 万像素视口下每帧统计耗时控制在 ~0.04 ms 内。
        let stride = (total_pixels / 16_384).max(1);
        let mut r_bins = [0u32; HISTOGRAM_BINS];
        let mut g_bins = [0u32; HISTOGRAM_BINS];
        let mut b_bins = [0u32; HISTOGRAM_BINS];
        let mut l_bins = [0u32; HISTOGRAM_BINS];

        let mut samples = 0u32;
        let mut shadow_hits = 0u32;
        let mut highlight_hits = 0u32;

        let mut idx = 0usize;
        while idx < total_pixels {
            let off = idx * 4;
            let b = pixels[off];
            let g = pixels[off + 1];
            let r = pixels[off + 2];
            // Rec.709 整数亮度近似（54 + 183 + 19 = 256）。
            let luma =
                ((54u32 * u32::from(r) + 183u32 * u32::from(g) + 19u32 * u32::from(b)) >> 8) as u8;

            r_bins[(r >> 2) as usize] += 1;
            g_bins[(g >> 2) as usize] += 1;
            b_bins[(b >> 2) as usize] += 1;
            l_bins[(luma >> 2) as usize] += 1;

            if r == 0 || g == 0 || b == 0 {
                shadow_hits += 1;
            }
            if r == 255 || g == 255 || b == 255 {
                highlight_hits += 1;
            }
            samples += 1;
            idx += stride;
        }

        if samples == 0 {
            return Self::empty();
        }

        let inner_max = (1..HISTOGRAM_BINS - 1)
            .map(|i| r_bins[i].max(g_bins[i]).max(b_bins[i]).max(l_bins[i]))
            .max()
            .unwrap_or(0);
        let full_max = (0..HISTOGRAM_BINS)
            .map(|i| r_bins[i].max(g_bins[i]).max(b_bins[i]).max(l_bins[i]))
            .max()
            .unwrap_or(1)
            .max(1);
        let peak = if inner_max > 0 {
            inner_max as f32
        } else {
            full_max as f32
        };

        let normalize = |counts: &[u32; HISTOGRAM_BINS]| -> [f32; HISTOGRAM_BINS] {
            let mut out = [0.0f32; HISTOGRAM_BINS];
            for i in 0..HISTOGRAM_BINS {
                out[i] = (counts[i] as f32 / peak).clamp(0.0, 1.0);
            }
            out
        };

        let samples_f = samples as f32;
        Self {
            r: normalize(&r_bins),
            g: normalize(&g_bins),
            b: normalize(&b_bins),
            luma: normalize(&l_bins),
            shadow_clip: (shadow_hits as f32 / samples_f) >= CLIP_RATIO_THRESHOLD,
            highlight_clip: (highlight_hits as f32 / samples_f) >= CLIP_RATIO_THRESHOLD,
        }
    }

    pub fn empty() -> Self {
        Self {
            r: [0.0; HISTOGRAM_BINS],
            g: [0.0; HISTOGRAM_BINS],
            b: [0.0; HISTOGRAM_BINS],
            luma: [0.0; HISTOGRAM_BINS],
            shadow_clip: false,
            highlight_clip: false,
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::{HISTOGRAM_BINS, HistogramData};

    #[test]
    fn computes_bins_and_clipping_indicators_from_bgra() {
        let mid_gray = [128u8, 128, 128, 255].repeat(4);
        let hist = HistogramData::from_bgra(&mid_gray, 2, 2);
        assert!(!hist.shadow_clip);
        assert!(!hist.highlight_clip);
        assert_eq!(hist.luma[128 >> 2], 1.0);

        let mut clipped = Vec::with_capacity(40);
        for _ in 0..5 {
            clipped.extend_from_slice(&[0, 0, 0, 255]);
        }
        for _ in 0..5 {
            clipped.extend_from_slice(&[255, 255, 255, 255]);
        }
        let hist_clip = HistogramData::from_bgra(&clipped, 5, 2);
        assert!(hist_clip.shadow_clip);
        assert!(hist_clip.highlight_clip);
        assert_eq!(hist_clip.r[0], 1.0);
        assert_eq!(hist_clip.r[HISTOGRAM_BINS - 1], 1.0);
    }
}
