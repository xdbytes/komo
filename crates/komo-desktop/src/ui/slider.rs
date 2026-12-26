//! 滑块视觉层（`StudioSlider`）：
//!
//! 视觉遵循 `docs/design/desktop-ui.md`：
//! - 3 px 细轨 + 14 px 圆钮，没有刻线、内阴影和高光；
//! - 从基准到当前值画一段中性灰，参数改过时这一段变红，复位后消失；
//! - 指针拖拽（含 `Alt / Option` 1/5 慢速精调、抓帽无跳变、双击复位零闪跳）与键盘步进由 `ParamControl`
//!   接管，同时实时同步 `SliderState` 以完整保留 `--bench` 基准测试兼容性。

use gpui_kit::base::slider::SliderState;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::StudioTokens;

/// 水平滑块。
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

    /// 指定该参数的当前基准值（偏移段的起点）。
    pub fn baseline(mut self, baseline: f32) -> Self {
        self.baseline = Some(baseline);
        self
    }

    /// 是否偏离基准值（为 true 时偏移段变红）。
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let state = self.state.read(cx);
        let percentage = state.percentage();
        let value_pos = percentage.end.clamp(0.0, 1.0);
        let min_v = state.min_value();
        let max_v = state.max_value();
        let span = (max_v - min_v).max(1e-6);

        let anchor = if let Some(base) = self.baseline {
            ((base - min_v) / span).clamp(0.0, 1.0)
        } else if self.bipolar && min_v < 0.0 && max_v > 0.0 {
            (-min_v / span).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let fill_start = value_pos.min(anchor);
        let fill_end = 1.0 - value_pos.max(anchor);
        let fill_color = if self.modified && !self.disabled {
            tokens.accent_red
        } else {
            tokens.slider_fill
        };
        let _ = self.accessibility_label;

        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .w_full()
            .h(px(22.0))
            .opacity(if self.disabled { 0.45 } else { 1.0 })
            .bg(cx.theme().transparent)
            .when(!self.disabled, |el| el.cursor_pointer())
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(3.0))
                    .rounded_full()
                    .bg(tokens.slider_track)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(relative(fill_start))
                            .right(relative(fill_end))
                            .rounded_full()
                            .bg(fill_color),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(value_pos))
                            .top(px(-5.5))
                            .ml(px(-7.0))
                            .size(px(14.0))
                            .rounded_full()
                            .bg(tokens.slider_knob)
                            .border_1()
                            .border_color(tokens.slider_knob_border),
                    ),
            )
    }
}
