//! 数值参数的控件：精密机械推子滑块与等宽数值框（SIM-03，D-29、D-35、D-43）。
//!
//! 视觉遵循 `docs/design/desktop-ui.md`（工业机械仪器风）：
//! - 轨道为纯中性 CNC 深凹槽 + 基准刻线 + 单色偏移段，彻底移除彩色渐变滑轨；
//! - 推子帽为立式小圆角矩形机械推子，正中一道垂直准星刻线（偏离基准变正红）；
//! - 数值框采用等宽字体右对齐，嵌入 CNC 浅凹槽，偏离基准时变为正红并伴随标题旁 4 px 红点；
//! - 双击参数标签或双击滑块一键复位至当前基准值并记一步撤销；
//! - 印放青/品/黄滤色在标签前保留 5.5 px 低饱和光学滤片小圆点提示。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    InputEvent, InputState, NumberInput, NumberInputEvent, StepAction,
};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
pub use spektrum_core::edit::{
    COLOR_DEPTH, FILTER, GRADE, GRAIN, HALATION, NEGATIVE_EXPOSURE, PRINT_EXPOSURE, ParamSpec,
    TONE, WB,
};

use crate::assets::studio_icon;
use crate::theme::StudioTokens;
use crate::ui::StudioSlider;

/// 印放三色滤片的低饱和光学色点标识（5.5 px 圆点，仅在标签前提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterAccent {
    Cyan,
    Magenta,
    Yellow,
}

/// 控件发给编辑器的事件。值已经限在范围内、按步长取整。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamEvent {
    /// 拖动中的临时值：拿去渲染，不进撤销历史。
    Preview(f64),
    /// 定下来的值：记一步撤销历史。
    Commit(f64),
    /// 标签旁的附属按钮被点击（例如负片曝光旁的「自动测光」）。
    Action,
}

struct ParamAction {
    id: &'static str,
    label: SharedString,
    tooltip: SharedString,
    loading: bool,
}

pub struct ParamControl {
    spec: ParamSpec,
    label: SharedString,
    /// 读屏软件念的名字：同一面板里有两个“曝光”，这里写全（“负片曝光”）。
    accessibility_label: SharedString,
    /// 标签悬停解释（例如对光晕、色彩深度的一句话说明）。
    tooltip: Option<SharedString>,
    /// 标签前的低饱和光学滤片圆点（仅青/品/黄滤色使用）。
    accent: Option<FilterAccent>,
    /// 滑块左右两端极简方向提示（如 `亮` / `暗`、`偏黄` / `偏蓝`）。
    hints: Option<(SharedString, SharedString)>,
    /// 标签旁可选的小动作按钮（例如手动「自动测光」，SIM-03 / D-36）。
    action: Option<ParamAction>,
    slider: Entity<SliderState>,
    input: Entity<InputState>,
    /// 当前照片下该参数的基准值（普通参数恒为 `spec.default`；负片曝光在自动测光后以测光值为基准，
    /// 用于判定「已修改」正红指示点、推子红准星与双击复位目标）。
    baseline: f64,
    /// 控件现在显示的值。
    value: f64,
    disabled: bool,
    /// 滑块所在区域在窗口里的位置，基准测试模拟拖动时用。
    slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ParamEvent> for ParamControl {}

impl ParamControl {
    pub fn new(
        spec: ParamSpec,
        label: SharedString,
        accessibility_label: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(spec.min as f32)
                .max(spec.max as f32)
                .step(spec.step as f32)
                .default_value(spec.default as f32)
        });
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| {
                    text.chars()
                        .all(|c| c.is_ascii_digit() || "+-.−".contains(c))
                })
                .default_value(spec.format(spec.default))
        });
        let subscriptions = vec![
            cx.subscribe_in(&slider, window, Self::on_slider),
            cx.subscribe_in(&input, window, Self::on_input),
            cx.subscribe_in(&input, window, Self::on_input_step),
        ];
        Self {
            spec,
            label,
            accessibility_label,
            tooltip: None,
            accent: None,
            hints: None,
            action: None,
            slider,
            input,
            baseline: spec.default,
            value: spec.default,
            disabled: true,
            slider_bounds: Rc::new(Cell::new(None)),
            _subscriptions: subscriptions,
        }
    }

    /// 为印放滤色参数附带低饱和光学滤片圆点。
    pub fn with_accent(mut self, accent: FilterAccent) -> Self {
        self.accent = Some(accent);
        self
    }

    /// 更新当前照片下该参数的基准值（例如入片自动测光结果），同步刷新已修改正红指示点与双击复位目标。
    pub fn set_baseline(&mut self, baseline: f64, cx: &mut Context<Self>) {
        self.baseline = self.spec.snap(baseline);
        cx.notify();
    }

    /// 在标签旁挂一个小动作按钮（点击发 [`ParamEvent::Action`]）。
    pub fn with_action(
        mut self,
        id: &'static str,
        label: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
    ) -> Self {
        self.action = Some(ParamAction {
            id,
            label: label.into(),
            tooltip: tooltip.into(),
            loading: false,
        });
        self
    }

    /// 设置标签旁动作按钮的加载状态（计算自动测光期间防重复触发）。
    pub fn set_action_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        if let Some(action) = &mut self.action {
            action.loading = loading;
            cx.notify();
        }
    }

    /// 编辑器改显示（撤销、重做、换照片），不发事件。
    pub fn set_value(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.spec.snap(value);
        self.value = value;
        self.slider
            .update(cx, |slider, cx| slider.set_value(value as f32, window, cx));
        self.show_value(window, cx);
        cx.notify();
    }

    /// 随胶片类别动态切换标签文字（例如彩色负片「负片曝光」↔ 彩色正片「正片曝光」）。
    pub fn set_label(
        &mut self,
        label: impl Into<SharedString>,
        accessibility_label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let label = label.into();
        let accessibility_label = accessibility_label.into();
        if self.label != label || self.accessibility_label != accessibility_label {
            self.label = label;
            self.accessibility_label = accessibility_label;
            cx.notify();
        }
    }

    /// 一次换掉随界面语言变的全部文字（建控件时和切换语言时用；调用方负责 `notify`）。
    /// `action` 只改已挂上的动作按钮的文字，不新增按钮。
    pub fn set_texts(
        &mut self,
        label: SharedString,
        accessibility_label: SharedString,
        tooltip: SharedString,
        hints: Option<(SharedString, SharedString)>,
        action: Option<(SharedString, SharedString)>,
    ) {
        self.label = label;
        self.accessibility_label = accessibility_label;
        self.tooltip = Some(tooltip);
        self.hints = hints;
        if let (Some(current), Some((label, tooltip))) = (&mut self.action, action) {
            current.label = label;
            current.tooltip = tooltip;
        }
    }

    /// 没有照片时不能调。
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn slider(&self) -> &Entity<SliderState> {
        &self.slider
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn slider_bounds(&self) -> Option<Bounds<Pixels>> {
        self.slider_bounds.get()
    }

    fn is_modified(&self) -> bool {
        !self.disabled && (self.value - self.baseline).abs() > 1e-9
    }

    fn reset_to_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || !self.is_modified() {
            return;
        }
        self.commit(self.baseline, window, cx);
    }

    fn on_slider(
        &mut self,
        _: &Entity<SliderState>,
        event: &SliderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
        let value = self.spec.snap(f64::from(slider_scalar(value)));
        let changed = value != self.value;
        self.value = value;
        if changed {
            self.show_value(window, cx);
        }
        match event {
            SliderEvent::Change(_) if changed => cx.emit(ParamEvent::Preview(value)),
            SliderEvent::Change(_) => {}
            SliderEvent::Release(_) => cx.emit(ParamEvent::Commit(value)),
        }
    }

    /// 数值框：回车或离开时按输入的值定下来；输入不是数时恢复原来的值。
    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            return;
        }
        let text = self.input.read(cx).value();
        match self.spec.parse(&text) {
            Some(value) if value != self.value => self.commit(value, window, cx),
            _ => self.show_value(window, cx),
        }
    }

    fn on_input_step(
        &mut self,
        _: &Entity<InputState>,
        event: &NumberInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let NumberInputEvent::Step(action) = event;
        let delta = match action {
            StepAction::Increment => self.spec.input_step,
            StepAction::Decrement => -self.spec.input_step,
        };
        let value = self.spec.snap(self.value + delta);
        if value != self.value {
            self.commit(value, window, cx);
        }
    }

    fn commit(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.set_value(value, window, cx);
        cx.emit(ParamEvent::Commit(value));
    }

    /// 数值框显示现在的值（`set_value` 不发输入事件，不会绕回来）。
    fn show_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.spec.format(self.value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }
}

impl Render for ParamControl {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let slider_bounds = self.slider_bounds.clone();
        let disabled = self.disabled;
        let modified = self.is_modified();
        let label_color = if disabled {
            tokens.text_tertiary
        } else {
            tokens.text_primary
        };
        let value_color = if disabled {
            tokens.text_tertiary
        } else if modified {
            tokens.accent_red
        } else {
            tokens.text_primary
        };
        let accent_color = self.accent.map(|accent| match accent {
            FilterAccent::Cyan => tokens.filter_cyan,
            FilterAccent::Magenta => tokens.filter_magenta,
            FilterAccent::Yellow => tokens.filter_yellow,
        });
        let label_tooltip = self.tooltip.clone();
        let mono_font = theme.mono_font_family.clone();

        let action_button = self.action.as_ref().map(|action| {
            Button::new(action.id)
                .ghost()
                .xsmall()
                .compact()
                .icon(studio_icon(LucideIcon::Sparkles).xsmall())
                .label(action.label.clone())
                .tooltip(action.tooltip.clone())
                .loading(action.loading)
                .disabled(disabled || action.loading)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ParamEvent::Action)))
        });

        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .id(("param-label", cx.entity_id()))
                                    .items_center()
                                    .gap_1p5()
                                    .when_some(label_tooltip, |row, tip| {
                                        row.tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                            if event.click_count >= 2 {
                                                this.reset_to_default(window, cx);
                                            }
                                        }),
                                    )
                                    .when_some(accent_color, |row, color| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .size(px(5.5))
                                                .rounded_full()
                                                .bg(color)
                                                .when(disabled, |dot| dot.opacity(0.4)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(label_color)
                                            .child(self.label.clone()),
                                    )
                                    .when(modified, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .size(px(4.0))
                                                .rounded_full()
                                                .bg(tokens.accent_red),
                                        )
                                    }),
                            )
                            .when_some(action_button, |row, button| row.child(button)),
                    )
                    .child(
                        NumberInput::new(&self.input)
                            .xsmall()
                            .stepper(false)
                            .flex_none()
                            .w(px(62.0))
                            .rounded(tokens.badge_radius)
                            .bg(tokens.surface_recessed)
                            .border_color(tokens.hairline_border)
                            .font_family(mono_font)
                            .text_xs()
                            .text_right()
                            .text_color(value_color)
                            .accessibility_label(self.accessibility_label.clone())
                            .disabled(disabled),
                    ),
            )
            .child(
                div()
                    .relative()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if event.click_count >= 2 {
                                this.reset_to_default(window, cx);
                            }
                        }),
                    )
                    .child(
                        StudioSlider::new(&self.slider)
                            .bipolar(self.spec.signed)
                            .baseline(self.baseline as f32)
                            .modified(modified)
                            .accessibility_label(self.accessibility_label.clone())
                            .disabled(self.disabled),
                    )
                    .child(
                        // 不占布局、不接收事件的透明层，只用来记下滑块区域的位置（基准测试用）。
                        // 绝对定位要写明 top/left，否则会排在滑块下方。
                        canvas(
                            move |bounds, _, _| slider_bounds.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            )
            .when_some(self.hints.as_ref(), |col, (left, right)| {
                col.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .mt(px(-2.0))
                        .text_size(px(9.5))
                        .text_color(tokens.text_tertiary)
                        .opacity(if disabled { 0.45 } else { 1.0 })
                        .child(left.clone())
                        .child(right.clone()),
                )
            })
    }
}

pub fn slider_scalar(value: SliderValue) -> f32 {
    match value {
        SliderValue::Single(value) => value,
        SliderValue::Range(_, end) => end,
    }
}
