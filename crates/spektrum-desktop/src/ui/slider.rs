//! 精密暗房滑块（`StudioSlider`）：基于 `gpui_kit::base::slider` 无头原语定制。
//!
//! 视觉遵循 `docs/design/desktop-ui.md`：
//! - 3 px 纤细半透明轨道 + 12 px 精密圆形微影手柄，摒弃粗重网页风默认滑块；
//! - 双向参数（负片曝光、印放曝光、青/品/黄滤色）自动以中点 `0` 为基准双向展开，并附 1 px 零点刻度；
//! - 完整保留 `SliderState` 键盘步进、拖拽事件、无障碍标签与 `--bench` 基准测试兼容性。

use gpui_kit::base::slider::{
    Slider as BaseSlider, SliderIndicator, SliderState, SliderThumb, SliderTrack,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::StudioTokens;

/// 精密暗房水平滑块。
#[derive(IntoElement)]
pub struct StudioSlider {
    state: Entity<SliderState>,
    disabled: bool,
    bipolar: bool,
    track_gradient: Option<(Hsla, Hsla)>,
    accessibility_label: Option<SharedString>,
}

impl StudioSlider {
    pub fn new(state: &Entity<SliderState>) -> Self {
        Self {
            state: state.clone(),
            disabled: false,
            bipolar: false,
            track_gradient: None,
            accessibility_label: None,
        }
    }

    /// 启用中点零位双向模式（曝光、滤色等含正负号的参数）。
    pub fn bipolar(mut self, bipolar: bool) -> Self {
        self.bipolar = bipolar;
        self
    }

    /// 为滑块轨道设置从左到右的极淡方向提示渐变（用于印放曝光与 CMY 滤色）。
    pub fn track_gradient(mut self, gradient: Option<(Hsla, Hsla)>) -> Self {
        self.track_gradient = gradient;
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
        let zero_pos = if self.bipolar && min_v < 0.0 && max_v > 0.0 {
            Some((-min_v / (max_v - min_v)).clamp(0.0, 1.0))
        } else {
            None
        };

        let (fill_start, fill_end) = match zero_pos {
            Some(zero) => (value_pos.min(zero), 1.0 - value_pos.max(zero)),
            None => (0.0, 1.0 - value_pos),
        };

        let entity_id = self.state.entity_id();
        let focus_handle = window
            .use_keyed_state(("studio-slider-focus", entity_id), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let is_focused = focus_handle.is_focused(window);
        let opacity = if self.disabled { 0.45 } else { 1.0 };

        let thumb_shadows = if tokens.is_dark {
            vec![BoxShadow::new(px(0.0), px(1.0), hsla(0.0, 0.0, 0.0, 0.45)).blur_radius(px(2.5))]
        } else {
            vec![BoxShadow::new(px(0.0), px(1.0), hsla(0.0, 0.0, 0.0, 0.16)).blur_radius(px(2.5))]
        };

        let track_bg: Background = match self.track_gradient {
            Some((left, right)) => linear_gradient(
                90.0,
                linear_color_stop(left, 0.0),
                linear_color_stop(right, 1.0),
            ),
            None => tokens.slider_track.into(),
        };

        let thumb = SliderThumb::new(&self.state)
            .start(false)
            .disabled(self.disabled)
            .absolute()
            .left(relative(value_pos))
            .top(px(-4.5))
            .ml(px(-6.0))
            .size(px(12.0))
            .rounded_full()
            .bg(tokens.slider_thumb)
            .border_1()
            .border_color(tokens.slider_thumb_border)
            .shadow(thumb_shadows)
            .when(!self.disabled, |el| el.cursor_pointer());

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
                    .h_5()
                    .w_full()
                    .flex_shrink_0()
                    .when(!self.disabled, |el| el.cursor_pointer())
                    .child(
                        SliderIndicator::new(&self.state)
                            .relative()
                            .w_full()
                            .h(px(3.5))
                            .rounded_full()
                            .bg(track_bg)
                            .when_some(zero_pos, |track, zero| {
                                track.child(
                                    div()
                                        .absolute()
                                        .left(relative(zero))
                                        .top(px(-2.0))
                                        .w(px(1.0))
                                        .h(px(7.0))
                                        .rounded_full()
                                        .bg(tokens.slider_track),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .h_full()
                                    .left(relative(fill_start))
                                    .right(relative(fill_end))
                                    .rounded_full()
                                    .bg(tokens.slider_fill),
                            )
                            .child(thumb),
                    ),
            )
    }
}
