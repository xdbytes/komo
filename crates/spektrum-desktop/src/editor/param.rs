//! 数值参数的控件：精密滑块与等宽数值框（SIM-03，D-29、D-35）。
//!
//! 视觉遵循 `docs/design/desktop-ui.md`：
//! - 数值框采用等宽字体、无冗余步进图标（键盘上下键仍可精确步进），拖动滑块时数字绝不左右跳动；
//! - 参数值偏离默认值时，标签旁浮现微小指示圆点；双击标签一键复位至默认值并记一步撤销；
//! - 印放青/品/黄滤色支持低饱和光学滤片圆点，负片曝光支持标签旁「自动测光」微按钮。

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
use spektrum_core::film::{BW_GRADE_MAX, BW_GRADE_MIN, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT};

use crate::assets::studio_icon;
use crate::theme::StudioTokens;
use crate::ui::StudioSlider;

/// 印放三色滤片的低饱和光学色点标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterAccent {
    Cyan,
    Magenta,
    Yellow,
}

/// 滑块轨道方向淡渐变角色（用于暗房反向的印放曝光与 CMY 滤色）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackGradient {
    PrintExposure,
    Cyan,
    Magenta,
    Yellow,
}

/// 一个数值参数在界面上怎么调。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamSpec {
    /// 滑块和数值框的下限和上限。
    min: f64,
    max: f64,
    /// 没有照片时控件显示的默认值，也是双击标签复位到的值。
    default: f64,
    /// 是否带正负号显示（曝光/滤色带 `+`/`-`，强度倍率不带）。
    signed: bool,
    /// 最小单位：滑块按这个步长走，参数也按它取整再记下来，免得附属文件里出现
    /// 0.4999999701976776 这样的数（滑块内部是 f32）。1 / step 必须是整数。
    step: f64,
    /// 数值框上下键一次改多少。
    input_step: f64,
    /// 数值框里显示几位小数。
    decimals: usize,
    /// 数值的写法：普通的数，或黑白相纸的反差号数（−1 写作 `00`，只取 Ilford 的 12 片滤镜）。
    style: ValueStyle,
}

/// 数值框里的数怎么写、怎么取整。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueStyle {
    Number,
    /// 反差号数（胶片模型规格第 22.7 节）：00、0、½、1 … 5 共 12 档（Ilford MULTIGRADE 的 12 片滤镜），
    /// −1 写作 `00`，00 和 0 之间没有半号。
    Grade,
}

/// 负片曝光：±5 档，0.01 档（2026-11-22 项目所有者定），步进 0.1 档。
pub const NEGATIVE_EXPOSURE: ParamSpec = ParamSpec {
    min: -5.0,
    max: 5.0,
    default: 0.0,
    signed: true,
    step: 0.01,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 空间效果与物理颗粒强度倍率：0.00–2.00，默认 1.00，步长 0.05，步进 0.10（D-35）。
pub const EFFECT: ParamSpec = ParamSpec {
    min: 0.0,
    max: 2.0,
    default: 1.0,
    signed: false,
    step: 0.05,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 印放曝光：±3 档，0.01 档，步进 0.1 档。负片曝光 ±5 档时，把中灰印回 18% 灰要的印放曝光
/// 在这个范围以内（胶片模型规格第 13.2 节）。
pub const PRINT_EXPOSURE: ParamSpec = ParamSpec {
    min: -3.0,
    max: 3.0,
    default: 0.0,
    signed: true,
    step: 0.01,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 印放滤色：±50 CC，1 CC，步进 5 CC（暗房的滤色片按 5 CC 一档）。
pub const FILTER: ParamSpec = ParamSpec {
    min: -50.0,
    max: 50.0,
    default: 0.0,
    signed: true,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 黑白相纸的反差号数：00（−1）到 5，半号一档，默认 2（胶片模型规格第 22.7 节）。
pub const GRADE: ParamSpec = ParamSpec {
    min: -1.0,
    max: 5.0,
    default: 2.0,
    signed: false,
    step: 0.5,
    input_step: 0.5,
    decimals: 1,
    style: ValueStyle::Grade,
};

const _: () = assert!(NEGATIVE_EXPOSURE.max <= EXPOSURE_LIMIT);
const _: () = assert!(PRINT_EXPOSURE.max <= EXPOSURE_LIMIT);
const _: () = assert!(FILTER.max <= FILTER_LIMIT);
const _: () = assert!(EFFECT.min >= 0.0 && EFFECT.max <= EFFECT_LIMIT);
const _: () = assert!(GRADE.min >= BW_GRADE_MIN && GRADE.max <= BW_GRADE_MAX);

impl ParamSpec {
    /// 限在 `[min, max]` 内，按 step 取整。
    pub fn snap(&self, value: f64) -> f64 {
        if self.style == ValueStyle::Grade {
            // 00 和 0 之间没有半号：(−1, 0) 里的值归到近的一头。
            let v = value.clamp(self.min, self.max);
            if v < 0.0 {
                return if v < -0.5 { -1.0 } else { 0.0 };
            }
        }
        let steps = (value.clamp(self.min, self.max) / self.step).round();
        // 除以 1 / step，得到离 n × step 最近的 f64（乘 step 会多一次舍入，例如 29 × 0.01 = 0.29000000000000004）。
        let snapped = steps / (1.0 / self.step).round();
        if snapped == 0.0 { 0.0 } else { snapped }
    }

    /// 数值框里的字：带符号（例如 `+0.50`、`-1.25`、`0.00`）或不带符号（例如 `1.00`、`0.00`）。
    pub fn format(&self, value: f64) -> String {
        if self.style == ValueStyle::Grade {
            return if value <= -1.0 {
                "00".to_string()
            } else if value.fract() == 0.0 {
                format!("{value:.0}")
            } else {
                format!("{value:.1}")
            };
        }
        let decimals = self.decimals;
        if !self.signed || value == 0.0 {
            format!("{:.decimals$}", if value == 0.0 { 0.0 } else { value })
        } else {
            format!("{value:+.decimals$}")
        }
    }

    /// 读数值框里的字，限在范围内、取整；不是数时返回 `None`。也认全角减号 `−`。
    pub fn parse(&self, text: &str) -> Option<f64> {
        if self.style == ValueStyle::Grade && text.trim() == "00" {
            return Some(-1.0);
        }
        let value: f64 = text.trim().replace('−', "-").parse().ok()?;
        value.is_finite().then(|| self.snap(value))
    }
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
    /// 标签悬停解释（例如对 DIR 效应的一句话暗房说明）。
    tooltip: Option<SharedString>,
    /// 标签前的低饱和光学滤片圆点（仅青/品/黄滤色使用）。
    accent: Option<FilterAccent>,
    /// 滑块轨道方向淡渐变（印放曝光与 CMY 滤色）。
    gradient: Option<TrackGradient>,
    /// 滑块左右两端极简方向提示（如 `亮` / `暗`、`偏黄` / `偏蓝`）。
    hints: Option<(SharedString, SharedString)>,
    /// 标签旁可选的小动作按钮（例如手动「自动测光」，SIM-03 / D-36）。
    action: Option<ParamAction>,
    slider: Entity<SliderState>,
    input: Entity<InputState>,
    /// 当前照片下该参数的基准值（普通参数恒为 `spec.default`；负片曝光在自动测光后以测光值为基准，
    /// 用于判定「已修改」指示点与双击复位目标）。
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
            gradient: None,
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

    /// 为标签附带悬停说明（如对暗房术语的简明解释）。
    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// 为印放滤色参数附带低饱和光学滤片圆点。
    pub fn with_accent(mut self, accent: FilterAccent) -> Self {
        self.accent = Some(accent);
        self
    }

    /// 为滑块轨道附带低饱和方向渐变。
    pub fn with_gradient(mut self, gradient: TrackGradient) -> Self {
        self.gradient = Some(gradient);
        self
    }

    /// 在滑块轨道下方左右两端附带极简方向提示（如 `亮` / `暗`）。
    pub fn with_hints(
        mut self,
        left: impl Into<SharedString>,
        right: impl Into<SharedString>,
    ) -> Self {
        self.hints = Some((left.into(), right.into()));
        self
    }

    /// 更新当前照片下该参数的基准值（例如入片自动测光结果），同步刷新已修改指示点与双击复位目标。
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
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let accent_color = self.accent.map(|accent| match accent {
            FilterAccent::Cyan => tokens.filter_cyan,
            FilterAccent::Magenta => tokens.filter_magenta,
            FilterAccent::Yellow => tokens.filter_yellow,
        });
        let track_gradient = self.gradient.map(|gradient| match gradient {
            TrackGradient::PrintExposure => (tokens.slider_print_light, tokens.slider_print_dark),
            TrackGradient::Cyan => (tokens.slider_cyan_left, tokens.slider_cyan_right),
            TrackGradient::Magenta => (tokens.slider_magenta_left, tokens.slider_magenta_right),
            TrackGradient::Yellow => (tokens.slider_yellow_left, tokens.slider_yellow_right),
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
                                                .size(px(6.0))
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
                                                .bg(tokens.modified_dot),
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
                            .bg(tokens.control_bg)
                            .font_family(mono_font)
                            .text_xs()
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
                            .track_gradient(track_gradient)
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
                        .text_color(theme.muted_foreground)
                        .opacity(if disabled { 0.45 } else { 0.78 })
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

#[cfg(test)]
mod tests {
    use super::{EFFECT, FILTER, GRADE, NEGATIVE_EXPOSURE, PRINT_EXPOSURE, ParamSpec};

    /// 反差号数：Ilford 的 12 档（00、0、½ … 5），00 和 0 之间没有半号；−1 写作 00（第 22.7 节）。
    #[test]
    fn grade_snaps_to_ilford_filters() {
        assert_eq!(GRADE.snap(-0.8), -1.0);
        assert_eq!(GRADE.snap(-0.3), 0.0);
        assert_eq!(GRADE.snap(2.3), 2.5);
        assert_eq!(GRADE.snap(9.0), 5.0);
        assert_eq!(GRADE.format(-1.0), "00");
        assert_eq!(GRADE.format(0.0), "0");
        assert_eq!(GRADE.format(3.5), "3.5");
        assert_eq!(GRADE.parse("00"), Some(-1.0));
        assert_eq!(GRADE.parse("4.4"), Some(4.5));
        let mut positions: Vec<f64> = (0..=12)
            .map(|i| GRADE.snap(-1.0 + 0.5 * f64::from(i)))
            .collect();
        positions.dedup();
        assert_eq!(positions.len(), 12);
    }

    #[test]
    fn steps_divide_one() {
        for spec in [NEGATIVE_EXPOSURE, EFFECT, PRINT_EXPOSURE, FILTER, GRADE] {
            let per_unit = 1.0 / spec.step;
            assert!((per_unit - per_unit.round()).abs() < 1e-9, "{spec:?}");
            assert!(spec.input_step >= spec.step, "{spec:?}");
        }
    }

    #[test]
    fn snaps_to_steps_within_range() {
        let ev = NEGATIVE_EXPOSURE;
        assert_eq!(ev.snap(0.499_999_970_197_677_6), 0.5);
        assert_eq!(ev.snap(0.29), 0.29);
        assert_eq!(ev.snap(f64::from(0.29f32)), 0.29);
        assert_eq!(ev.snap(-7.0), -5.0);
        assert_eq!(ev.snap(12.0), 5.0);
        assert_eq!(ev.snap(-0.001), 0.0);
        assert!(ev.snap(-0.001).is_sign_positive());
        assert_eq!(PRINT_EXPOSURE.snap(-4.0), -3.0);
        assert_eq!(FILTER.snap(12.4), 12.0);
        assert_eq!(FILTER.snap(f64::from(-7.000_000_5f32)), -7.0);
        assert_eq!(FILTER.snap(90.0), 50.0);
        assert_eq!(EFFECT.snap(-0.5), 0.0);
        assert_eq!(EFFECT.snap(1.03), 1.05);
        assert_eq!(EFFECT.snap(3.0), 2.0);
        assert_eq!(EFFECT.format(1.0), "1.00");
        assert_eq!(EFFECT.format(0.0), "0.00");
        assert_eq!(EFFECT.parse("1.25"), Some(1.25));
        // 每个格点都是 n × step 最近的 f64，写进 TOML 是短的十进制数。
        let on_grid = |spec: ParamSpec, per_unit: i32, steps: i32| {
            for n in -steps..=steps {
                let value = f64::from(n) / f64::from(per_unit);
                assert_eq!(spec.snap(value), value, "{spec:?} {n}");
            }
        };
        on_grid(NEGATIVE_EXPOSURE, 100, 500);
        on_grid(PRINT_EXPOSURE, 100, 300);
        on_grid(FILTER, 1, 50);
    }

    #[test]
    fn formats_and_parses() {
        let ev = NEGATIVE_EXPOSURE;
        assert_eq!(ev.format(0.5), "+0.50");
        assert_eq!(ev.format(-1.25), "-1.25");
        assert_eq!(ev.format(0.0), "0.00");
        assert_eq!(ev.parse(" +0.5 "), Some(0.5));
        assert_eq!(ev.parse("−1.234"), Some(-1.23));
        assert_eq!(ev.parse("9"), Some(5.0));
        assert_eq!(ev.parse("abc"), None);
        assert_eq!(ev.parse(""), None);
        assert_eq!(FILTER.format(10.0), "+10");
        assert_eq!(FILTER.format(-5.0), "-5");
        assert_eq!(FILTER.format(0.0), "0");
        assert_eq!(FILTER.parse("7.6"), Some(8.0));
        assert_eq!(FILTER.parse("-80"), Some(-50.0));
    }
}
