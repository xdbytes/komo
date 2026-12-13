//! 数值参数的控件：精密机械推子滑块与等宽数值框（SIM-03，D-29、D-35、D-43）。
//!
//! 视觉与交互遵循 `docs/design/desktop-ui.md`（工业机械仪器风）：
//! - 轨道为纯中性 CNC 深凹槽 + 基准刻线 + 单色偏移段，彻底移除彩色渐变滑轨；
//! - 推子帽为立式小圆角矩形机械推子，正中一道垂直准星刻线（偏离基准变正红）；
//! - 按住 `Option / Alt` 拖动滑块进入 1/5 慢速精调；按在推子帽上起拖不跳变，双击复位零闪跳；
//! - 滑块聚焦时方向键不冒泡至主工作台（防误切图）；
//! - 数值框采用等宽字体右对齐，嵌入 CNC 浅凹槽，偏离基准时变为正红并伴随标题旁 4 px 红点；
//! - 印放青/品/黄滤色在标签前保留 5.5 px 低饱和光学滤片小圆点提示。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::input::{
    InputEvent, InputState, NumberInput, NumberInputEvent, StepAction,
};
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
pub use komo_core::edit::{
    BORDER_WIDTH, COLOR_DEPTH, FILTER, GRADE, GRAIN, HALATION, NEGATIVE_EXPOSURE, PRINT_EXPOSURE,
    ParamSpec, STRAIGHTEN, TONE, WB,
};

use crate::theme::StudioTokens;
use crate::ui::StudioSlider;

/// 按住 `Option / Alt` 拖动滑块时的慢速精调倍率（1/5 速，±5 EV 可精准拉出 0.01 EV）。
const FINE_DRAG_SCALE: f64 = 0.2;
/// 命中推子帽中心左右多少逻辑像素以内视为“直接抓帽”，不发生点击跳变（消除双击复位闪跳）。
const THUMB_GRAB_RADIUS_PX: f32 = 12.0;

/// 印放三色滤片的低饱和光学色点标识（5.5 px 圆点，仅在标签前提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterAccent {
    Cyan,
    Magenta,
    Yellow,
}

/// 参数控件的排布方式：
/// - `FullWidth`：顶行标签与数值框、下方全宽精密推子（用于曝光、印放曝光、水平校正）；
/// - `Inline`：单行标签、推子与数值框横向对齐，方向提示紧贴滑轨下方（用于白平衡、影调、色彩、质感、滤色等常规参数）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParamLayout {
    #[default]
    FullWidth,
    Inline,
}

/// 横向对齐模式下的固定列宽，确保整列标签起点、轨道端点与数值框右脊线像素级对齐（兼顾德/俄/西长标签）。
const INLINE_LABEL_WIDTH_PX: f32 = 80.0;
const INLINE_COL_GAP_PX: f32 = 6.0;
const INLINE_VALUE_WIDTH_PX: f32 = 56.0;

/// 控件发给编辑器的事件。值已经限在范围内、按步长取整。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamEvent {
    /// 拖动中的临时值：拿去渲染，不进撤销历史。
    Preview(f64),
    /// 定下来的值：记一步撤销历史。
    Commit(f64),
}

/// 跨全窗跟踪滑块拖动的空载体（鼠标上下滑出 22 px 轨道仍持续跟手，与 gpui-base 同机制）。
#[derive(Clone)]
struct DragParam(EntityId);

impl Render for DragParam {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// 滑块拖动中跟踪上一帧指针 X 与未取整连续值（支持中途随时按住/松开 `Alt` 无缝切 1/5 精调）。
#[derive(Clone, Copy, Debug)]
struct DragSession {
    last_x: f32,
    raw_value: f64,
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
    /// 控件排布形态（全宽推子或单行横向对齐）。
    layout: ParamLayout,
    /// 滑块左右两端极简方向提示（如 `亮` / `暗`、`偏黄` / `偏蓝`）。
    hints: Option<(SharedString, SharedString)>,
    slider: Entity<SliderState>,
    slider_focus: FocusHandle,
    input: Entity<InputState>,
    /// 控件现在显示的值。
    value: f64,
    disabled: bool,
    drag: Option<DragSession>,
    /// 滑块所在区域在窗口里的位置，供自定义拖动计算和基准测试使用。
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
        let slider_focus = cx.focus_handle();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|text, _| {
                    text.chars()
                        .all(|c| c.is_ascii_digit() || "+-.−".contains(c))
                })
                .default_value(spec.format(spec.default))
        });
        let subscriptions = vec![
            cx.subscribe_in(&input, window, Self::on_input),
            cx.subscribe_in(&input, window, Self::on_input_step),
        ];
        Self {
            spec,
            label,
            accessibility_label,
            tooltip: None,
            accent: None,
            layout: ParamLayout::FullWidth,
            hints: None,
            slider,
            slider_focus,
            input,
            value: spec.default,
            disabled: true,
            drag: None,
            slider_bounds: Rc::new(Cell::new(None)),
            _subscriptions: subscriptions,
        }
    }

    /// 为印放滤色参数附带低饱和光学滤片圆点。
    pub fn with_accent(mut self, accent: FilterAccent) -> Self {
        self.accent = Some(accent);
        self
    }

    /// 设定控件排布形态（全宽推子或单行横向对齐）。
    pub fn with_layout(mut self, layout: ParamLayout) -> Self {
        self.layout = layout;
        self
    }

    /// 数值输入框当前是否拥有键盘焦点（用于防止 `Enter` / `Esc` / 单键快捷键误触发）。
    pub fn is_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// 编辑器改显示（撤销、重做、换照片），不发事件。
    pub fn set_value(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.spec.snap(value);
        self.value = value;
        self.drag = None;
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
    pub fn set_texts(
        &mut self,
        label: SharedString,
        accessibility_label: SharedString,
        tooltip: SharedString,
        hints: Option<(SharedString, SharedString)>,
    ) {
        self.label = label;
        self.accessibility_label = accessibility_label;
        self.tooltip = Some(tooltip);
        self.hints = hints;
    }

    /// 没有照片时不能调。
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        if disabled {
            self.drag = None;
        }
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
        !self.disabled && (self.value - self.spec.default).abs() > 1e-9
    }

    fn reset_to_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        if self.disabled || !self.is_modified() {
            return;
        }
        self.commit(self.spec.default, window, cx);
    }

    fn value_from_x(&self, x: f32, bounds: Bounds<Pixels>) -> f64 {
        let left = bounds.origin.x.as_f32();
        let width = bounds.size.width.as_f32().max(1.0);
        let ratio = f64::from(((x - left) / width).clamp(0.0, 1.0));
        self.spec.min + ratio * (self.spec.max - self.spec.min)
    }

    fn thumb_x(&self, bounds: Bounds<Pixels>) -> f32 {
        let span = (self.spec.max - self.spec.min).max(1e-9);
        let ratio = ((self.value - self.spec.min) / span).clamp(0.0, 1.0) as f32;
        bounds.origin.x.as_f32() + bounds.size.width.as_f32() * ratio
    }

    fn apply_preview(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        let snapped = self.spec.snap(value);
        if (snapped - self.value).abs() <= 1e-12 {
            return;
        }
        self.value = snapped;
        self.slider.update(cx, |slider, cx| {
            slider.set_value(snapped as f32, window, cx)
        });
        self.show_value(window, cx);
        cx.emit(ParamEvent::Preview(snapped));
        cx.notify();
    }

    fn on_slider_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        if event.click_count >= 2 {
            self.reset_to_default(window, cx);
            return;
        }
        let Some(bounds) = self.slider_bounds.get() else {
            return;
        };
        let x = event.position.x.as_f32();
        let near_thumb = (x - self.thumb_x(bounds)).abs() <= THUMB_GRAB_RADIUS_PX;
        if near_thumb || event.modifiers.alt {
            // 按在推子帽附近或按住 Alt 起拖：原地无跳变相对拖动，也彻底避免双击推子帽时闪跳。
            self.drag = Some(DragSession {
                last_x: x,
                raw_value: self.value,
            });
        } else {
            let raw = self.value_from_x(x, bounds);
            self.drag = Some(DragSession {
                last_x: x,
                raw_value: raw,
            });
            self.apply_preview(raw, window, cx);
        }
        self.slider_focus.focus(window, cx);
    }

    fn on_slider_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_drag(
            event.position,
            event.modifiers.alt,
            event.dragging(),
            window,
            cx,
        );
    }

    fn on_slider_drag_move(
        &mut self,
        event: &DragMoveEvent<DragParam>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let DragParam(id) = event.drag(cx);
        if *id != cx.entity_id() {
            return;
        }
        self.step_drag(
            event.event.position,
            event.event.modifiers.alt,
            true,
            window,
            cx,
        );
    }

    fn step_drag(
        &mut self,
        position: Point<Pixels>,
        alt_fine: bool,
        dragging: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut session) = self.drag else {
            return;
        };
        if self.disabled {
            self.drag = None;
            return;
        }
        if !dragging {
            self.finish_drag(window, cx);
            return;
        }
        let Some(bounds) = self.slider_bounds.get() else {
            return;
        };
        let x = position.x.as_f32();
        let dx = f64::from(x - session.last_x);
        if dx.abs() < 1e-6 {
            return;
        }
        let width = f64::from(bounds.size.width.as_f32().max(1.0));
        let span = self.spec.max - self.spec.min;
        let speed = if alt_fine { FINE_DRAG_SCALE } else { 1.0 };
        session.last_x = x;
        session.raw_value =
            (session.raw_value + (dx / width) * span * speed).clamp(self.spec.min, self.spec.max);
        self.drag = Some(session);
        self.apply_preview(session.raw_value, window, cx);
    }

    fn finish_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.commit(self.value, window, cx);
        }
    }

    fn on_slider_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let mods = &event.keystroke.modifiers;
        if mods.platform || mods.control || mods.alt {
            return;
        }
        let step = if mods.shift {
            self.spec.step * 10.0
        } else {
            self.spec.step
        };
        let next = match event.keystroke.key.as_str() {
            "right" | "up" => Some(self.spec.snap(self.value + step)),
            "left" | "down" => Some(self.spec.snap(self.value - step)),
            "home" => Some(self.spec.min),
            "end" => Some(self.spec.max),
            _ => None,
        };
        if let Some(target) = next {
            // 阻止事件冒泡至编辑器根视图，杜绝滑块聚焦时按 ←/→ 误切照片。
            cx.stop_propagation();
            if (target - self.value).abs() > 1e-12 {
                self.commit(target, window, cx);
            }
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

        let slider_el = div()
            .id(("param-slider", cx.entity_id()))
            .relative()
            .flex_1()
            .min_w_0()
            .track_focus(&self.slider_focus.clone().tab_stop(!disabled))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_slider_mouse_down))
            .when(!disabled, |el| {
                let entity_id = cx.entity_id();
                el.on_drag(DragParam(entity_id), |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                })
                .on_drag_move(cx.listener(Self::on_slider_drag_move))
            })
            .on_mouse_move(cx.listener(Self::on_slider_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_drag(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_drag(window, cx)),
            )
            .on_key_down(cx.listener(Self::on_slider_key_down))
            .child(
                StudioSlider::new(&self.slider)
                    .bipolar(self.spec.signed)
                    .baseline(self.spec.default as f32)
                    .modified(modified)
                    .accessibility_label(self.accessibility_label.clone())
                    .disabled(self.disabled),
            )
            .child(
                // 透明测量层：记录滑轨精确位置，供自定义拖动计算与 `--bench` 基准测试共用。
                canvas(
                    move |bounds, _, _| slider_bounds.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        if self.layout == ParamLayout::Inline {
            let full_tip: Option<SharedString> = match (&label_tooltip, self.label.as_ref()) {
                (Some(tip), lbl) => Some(format!("{lbl} — {tip}").into()),
                (None, lbl) => Some(lbl.to_string().into()),
            };
            let label_cell = h_flex()
                .id(("param-label", cx.entity_id()))
                .flex_none()
                .w(px(INLINE_LABEL_WIDTH_PX))
                .min_w_0()
                .items_center()
                .gap_1()
                .when_some(full_tip, |row, tip| {
                    row.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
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
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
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
                });

            let value_cell = NumberInput::new(&self.input)
                .xsmall()
                .stepper(false)
                .flex_none()
                .w(px(INLINE_VALUE_WIDTH_PX))
                .rounded(tokens.badge_radius)
                .bg(tokens.surface_recessed)
                .border_color(tokens.hairline_border)
                .font_family(mono_font)
                .text_size(px(11.0))
                .text_right()
                .text_color(value_color)
                .accessibility_label(self.accessibility_label.clone())
                .disabled(disabled);

            return v_flex()
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(INLINE_COL_GAP_PX))
                        .child(label_cell)
                        .child(slider_el)
                        .child(value_cell),
                )
                .when_some(self.hints.as_ref(), |col, (left, right)| {
                    col.child(
                        h_flex()
                            .w_full()
                            .pl(px(INLINE_LABEL_WIDTH_PX + INLINE_COL_GAP_PX))
                            .pr(px(INLINE_VALUE_WIDTH_PX + INLINE_COL_GAP_PX))
                            .justify_between()
                            .mt(px(-2.5))
                            .text_size(px(9.0))
                            .line_height(relative(1.15))
                            .text_color(tokens.text_tertiary)
                            .opacity(if disabled { 0.45 } else { 1.0 })
                            .child(left.clone())
                            .child(right.clone()),
                    )
                })
                .into_any_element();
        }

        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex().items_center().gap_1p5().min_w_0().child(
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
                        ),
                    )
                    .child(
                        NumberInput::new(&self.input)
                            .xsmall()
                            .stepper(false)
                            .flex_none()
                            .w(px(INLINE_VALUE_WIDTH_PX))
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
            .child(slider_el)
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
            .into_any_element()
    }
}

/// 基准测试读推子当前值用。
#[cfg(feature = "bench")]
pub fn slider_scalar(value: gpui_kit::component::slider::SliderValue) -> f32 {
    match value {
        gpui_kit::component::slider::SliderValue::Single(value) => value,
        gpui_kit::component::slider::SliderValue::Range(_, end) => end,
    }
}
