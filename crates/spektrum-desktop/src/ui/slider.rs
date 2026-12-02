//! 精密机械推子滑块（`StudioSlider`）：基于 `gpui_kit::base::slider` 无头原语定制。
//!
//! 视觉遵循 `docs/design/desktop-ui.md`（工业机械仪器风）：
//! - 纯中性 CNC 深凹槽直轨（`4.5 px` 高、`2 px` 圆角 + 上暗下亮内倒角），彻底移除彩色渐变滑轨；
//! - 垂直基准刻线 + 从基准到当前值的单色中性偏移段（银白 `#3D3D3D` / 暗钛 `#A3A3A3`）；
//! - 立式小圆角矩形机械推子帽（`13 × 19 px`，圆角 `3 px`，顶边高光 + 细框 + `1 px` 短底影），
//!   正中一道垂直精密准星刻线（基准位中性灰，偏离基准位变正红 `#C83322` / `#D83A28`）；
//! - 完整保留 `SliderState` 键盘步进、拖拽事件、无障碍标签与 `--bench` 基准测试兼容性。

use gpui_kit::base::slider::{
    Slider as BaseSlider, SliderIndicator, SliderState, SliderThumb, SliderTrack,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::StudioTokens;

/// 精密机械水平推子滑块。
#[derive(IntoElement)]
pub struct StudioSlider {
    state: Entity<SliderState>,
    disabled: bool,
    bipolar: bool,
    baseline: Option<f32>,
    modified: bool,
    accessibility_label: Option<SharedString>,
}

impl StudioSlider {
    pub fn new(state: &Entity<SliderState>) -> Self {
        Self {
            state: state.clone(),
            disabled: false,
            bipolar: false,
            baseline: None,
            modified: false,
            accessibility_label: None,
        }
    }

    /// 启用双向模式（含正负号的参数默认以零点或指定基准为起点向两侧展开）。
    pub fn bipolar(mut self, bipolar: bool) -> Self {
        self.bipolar = bipolar;
        self
    }

    /// 指定该参数的当前基准值（用于在凹槽上绘制基准刻线，并作为单色偏移段起点）。
    pub fn baseline(mut self, baseline: f32) -> Self {
        self.baseline = Some(baseline);
        self
    }

    /// 是否偏离基准值（为 true 时推子帽正中准星刻线变为正红信号色）。
    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }
}

impl RenderOnce for StudioSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let state = self.state.read(cx);
        let percentage = state.percentage();
        let value_pos = percentage.end.clamp(0.0, 1.0);
        let min_v = state.min_value();
        let max_v = state.max_value();
        let span = (max_v - min_v).max(1e-6);

        // 基准刻线位置：显式提供 baseline 时按其归一化位置，否则双向参数落在 0 位。
        let tick_pos = if let Some(base) = self.baseline {
            let norm = ((base - min_v) / span).clamp(0.0, 1.0);
            if norm > 0.01 && norm < 0.99 {
                Some(norm)
            } else {
                None
            }
        } else if self.bipolar && min_v < 0.0 && max_v > 0.0 {
            Some((-min_v / span).clamp(0.0, 1.0))
        } else {
            None
        };

        let anchor = if let Some(base) = self.baseline {
            ((base - min_v) / span).clamp(0.0, 1.0)
        } else if self.bipolar && min_v < 0.0 && max_v > 0.0 {
            (-min_v / span).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let fill_start = value_pos.min(anchor);
        let fill_end = 1.0 - value_pos.max(anchor);

        let entity_id = self.state.entity_id();
        let focus_handle = window
            .use_keyed_state(("studio-slider-focus", entity_id), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let is_focused = focus_handle.is_focused(window);
        let opacity = if self.disabled { 0.45 } else { 1.0 };

        let track_shadows = vec![
            BoxShadow::new(px(0.0), px(1.5), tokens.recessed_shadow)
                .blur_radius(px(1.5))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), tokens.recessed_lip).blur_radius(px(0.0)),
        ];

        let thumb_shadows = vec![
            BoxShadow::new(px(0.0), px(1.0), tokens.top_highlight)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.5), tokens.key_drop_shadow).blur_radius(px(2.0)),
        ];

        let is_deviated = self.modified && !self.disabled;
        let fill_color = if is_deviated {
            tokens.accent_red
        } else {
            tokens.slider_fill
        };
        let crosshair_color = if is_deviated {
            tokens.accent_red
        } else {
            tokens.text_tertiary
        };

        // 13 × 19 px 立式小圆角矩形机械推子帽 + 居中垂直精密准星刻线。
        let thumb = SliderThumb::new(&self.state)
            .start(false)
            .disabled(self.disabled)
            .absolute()
            .left(relative(value_pos))
            .top(px(-7.25))
            .ml(px(-6.5))
            .w(px(13.0))
            .h(px(19.0))
            .rounded(px(3.0))
            .bg(tokens.fader_cap_fill)
            .border_1()
            .border_color(tokens.slider_thumb_border)
            .shadow(thumb_shadows)
            .flex()
            .items_center()
            .justify_center()
            .when(!self.disabled, |el| el.cursor_pointer())
            .child(
                div()
                    .w(px(1.5))
                    .h(px(9.0))
                    .rounded(px(0.75))
                    .bg(crosshair_color),
            );

        BaseSlider::new(&self.state)
            .disabled(self.disabled)
            .when(!self.disabled || is_focused, |this| {
                this.track_focus(&focus_handle.tab_stop(!self.disabled))
            })
            .when_some(self.accessibility_label, |this, label| {
                this.accessibility_label(label)
            })
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .w_full()
            .opacity(opacity)
            .bg(cx.theme().transparent)
            .child(
                SliderTrack::new(&self.state)
                    .disabled(self.disabled)
                    .flex()
                    .items_center()
                    .h(px(22.0))
                    .w_full()
                    .flex_shrink_0()
                    .when(!self.disabled, |el| el.cursor_pointer())
                    .child(
                        SliderIndicator::new(&self.state)
                            .relative()
                            .w_full()
                            .h(px(5.0))
                            .rounded(px(2.5))
                            .bg(tokens.slider_track)
                            .border_1()
                            .border_color(tokens.hairline_border)
                            .shadow(track_shadows)
                            .when_some(tick_pos, |track, tick| {
                                track.child(
                                    div()
                                        .absolute()
                                        .left(relative(tick))
                                        .top(px(-3.0))
                                        .ml(px(-0.5))
                                        .w(px(1.0))
                                        .h(px(9.5))
                                        .bg(tokens.slider_tick),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .bottom(px(0.0))
                                    .left(relative(fill_start))
                                    .right(relative(fill_end))
                                    .rounded(px(2.0))
                                    .bg(fill_color),
                            )
                            .child(thumb),
                    ),
            )
    }
}
