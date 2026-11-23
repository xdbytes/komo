//! 曝光控件：一个滑块加一个数值框（M2 的参数面板）。
//!
//! 控件自己只管显示和输入，参数归编辑器：拖动中发 [`ExposureEvent::Preview`]（编辑器拿临时值去渲染），
//! 松手、在数值框里回车或离开、点步进按钮时发 [`ExposureEvent::Commit`]（编辑器记一步撤销历史）。
//! 编辑器撤销、重做、换照片时用 [`ExposureControl::set_value`] 改显示，这时不发事件。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::{
    InputEvent, InputState, NumberInput, NumberInputEvent, StepAction,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::film::EXPOSURE_LIMIT as EV_LIMIT;

/// 曝光滑块的范围：±5 档（2026-11-22 项目所有者定）。数值框里输入的也限在这个范围里。
/// 引擎能处理 ±[`EV_LIMIT`]（负片曝光，胶片模型规格第 1.5 节），界面取小一些，滑块才调得细。
pub const EV_RANGE: f64 = 5.0;
const _: () = assert!(EV_RANGE <= EV_LIMIT);

/// 曝光的最小单位：0.01 档（2026-11-22 定）。滑块按这个步长走，参数也按它取整再记下来，
/// 免得附属文件里出现 0.4999999701976776 这样的数（滑块内部是 f32）。
pub const EV_STEP: f64 = 0.01;

/// 数值框的步进按钮和上下键一次改多少。
const INPUT_STEP: f64 = 0.1;

/// 控件发给编辑器的事件。值已经限在 ±[`EV_RANGE`] 内、按 [`EV_STEP`] 取整。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExposureEvent {
    /// 拖动中的临时值：拿去渲染，不进撤销历史。
    Preview(f64),
    /// 定下来的值：记一步撤销历史。
    Commit(f64),
}

pub struct ExposureControl {
    slider: Entity<SliderState>,
    input: Entity<InputState>,
    /// 控件现在显示的值。
    value: f64,
    disabled: bool,
    /// 滑块所在区域在窗口里的位置，基准测试模拟拖动时用。
    slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ExposureEvent> for ExposureControl {}

impl ExposureControl {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(-EV_RANGE as f32)
                .max(EV_RANGE as f32)
                .step(EV_STEP as f32)
                .default_value(0.0)
        });
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| {
                    text.chars()
                        .all(|c| c.is_ascii_digit() || "+-.−".contains(c))
                })
                .default_value(format_ev(0.0))
        });
        let subscriptions = vec![
            cx.subscribe_in(&slider, window, Self::on_slider),
            cx.subscribe_in(&input, window, Self::on_input),
            cx.subscribe_in(&input, window, Self::on_input_step),
        ];
        Self {
            slider,
            input,
            value: 0.0,
            disabled: true,
            slider_bounds: Rc::new(Cell::new(None)),
            _subscriptions: subscriptions,
        }
    }

    /// 编辑器改显示（撤销、重做、换照片），不发事件。
    pub fn set_value(&mut self, ev: f64, window: &mut Window, cx: &mut Context<Self>) {
        let ev = snap(ev);
        self.value = ev;
        self.slider
            .update(cx, |slider, cx| slider.set_value(ev as f32, window, cx));
        self.show_value(window, cx);
        cx.notify();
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

    fn on_slider(
        &mut self,
        _: &Entity<SliderState>,
        event: &SliderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
        let ev = snap(f64::from(slider_scalar(value)));
        let changed = ev != self.value;
        self.value = ev;
        if changed {
            self.show_value(window, cx);
        }
        match event {
            SliderEvent::Change(_) if changed => cx.emit(ExposureEvent::Preview(ev)),
            SliderEvent::Change(_) => {}
            SliderEvent::Release(_) => cx.emit(ExposureEvent::Commit(ev)),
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
        match parse_ev(&text) {
            Some(ev) if ev != self.value => self.commit(ev, window, cx),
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
            StepAction::Increment => INPUT_STEP,
            StepAction::Decrement => -INPUT_STEP,
        };
        let ev = snap(self.value + delta);
        if ev != self.value {
            self.commit(ev, window, cx);
        }
    }

    fn commit(&mut self, ev: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.set_value(ev, window, cx);
        cx.emit(ExposureEvent::Commit(ev));
    }

    /// 数值框显示现在的值（`set_value` 不发输入事件，不会绕回来）。
    fn show_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = format_ev(self.value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }
}

impl Render for ExposureControl {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let slider_bounds = self.slider_bounds.clone();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .child(Label::new(t!("exposure.label")))
                    .child(
                        NumberInput::new(&self.input)
                            .small()
                            .w_24()
                            .accessibility_label(t!("exposure.label"))
                            .disabled(self.disabled),
                    ),
            )
            .child(
                div()
                    .relative()
                    .child(
                        Slider::new(&self.slider)
                            .accessibility_label(t!("exposure.label"))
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
    }
}

pub fn slider_scalar(value: SliderValue) -> f32 {
    match value {
        SliderValue::Single(value) => value,
        SliderValue::Range(_, end) => end,
    }
}

/// 限在 ±[`EV_RANGE`] 内，按 [`EV_STEP`] 取整。
pub fn snap(ev: f64) -> f64 {
    let steps = (ev.clamp(-EV_RANGE, EV_RANGE) / EV_STEP).round();
    // 再除一次，得到离 n × 0.01 最近的 f64（乘法会多一次舍入，例如 29 × 0.01 = 0.29000000000000004）。
    let snapped = steps / (1.0 / EV_STEP).round();
    if snapped == 0.0 { 0.0 } else { snapped }
}

/// 数值框里的字：带符号、两位小数，例如 `+0.50`、`-1.25`、`0.00`。
pub fn format_ev(ev: f64) -> String {
    if ev == 0.0 {
        "0.00".to_string()
    } else {
        format!("{ev:+.2}")
    }
}

/// 读数值框里的字，限在范围内、取整；不是数时返回 `None`。也认全角减号 `−`。
pub fn parse_ev(text: &str) -> Option<f64> {
    let ev: f64 = text.trim().replace('−', "-").parse().ok()?;
    ev.is_finite().then(|| snap(ev))
}

#[cfg(test)]
mod tests {
    use super::{format_ev, parse_ev, snap};

    #[test]
    fn snaps_to_hundredths_within_range() {
        assert_eq!(snap(0.499_999_970_197_677_6), 0.5);
        assert_eq!(snap(0.29), 0.29);
        assert_eq!(snap(f64::from(0.29f32)), 0.29);
        assert_eq!(snap(-7.0), -5.0);
        assert_eq!(snap(12.0), 5.0);
        assert_eq!(snap(-0.001), 0.0);
        assert!(snap(-0.001).is_sign_positive());
        // 每个 0.01 的格点都是 n / 100 最近的 f64，写进 TOML 是短的十进制数。
        for n in -500..=500 {
            assert_eq!(snap(f64::from(n) / 100.0), f64::from(n) / 100.0);
        }
    }

    #[test]
    fn formats_and_parses() {
        assert_eq!(format_ev(0.5), "+0.50");
        assert_eq!(format_ev(-1.25), "-1.25");
        assert_eq!(format_ev(0.0), "0.00");
        assert_eq!(parse_ev(" +0.5 "), Some(0.5));
        assert_eq!(parse_ev("−1.234"), Some(-1.23));
        assert_eq!(parse_ev("9"), Some(5.0));
        assert_eq!(parse_ev("abc"), None);
        assert_eq!(parse_ev(""), None);
    }
}
