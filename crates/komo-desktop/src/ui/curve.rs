//! 工业仪器四通道色调曲线编辑面板（`ToneCurvePanel`）：
//!
//! 视觉与交互遵循 `docs/design/design-system.md`、`docs/design/desktop-ui.md` 与引擎规格
//! `docs/specs/film-model.md` 第 27.4 节：
//! - 顶部为 CNC 凹槽通道切换器（`RGB / R / G / B`；黑白负片仅显示 `RGB` 主曲线提示），
//!   每通道带低饱和光学圆点与已修改红点指示，右侧带单通道复位按钮；
//! - 主体为 `InstrumentTier::RecessedDeep` 深 CNC 示波窗（4×4 网格、对角参考线、当前通道
//!   实时直方图背景、其余非恒等通道浅色虚影与当前通道 Fritsch–Carlson 单调三次样条）；
//! - 交互：单击加点并可一气拖动、拖动控制点实时 120 Hz 预览（命中负片缓存）、松手记一步撤销；
//!   内点双击、右键或拖出画布 28 px 外可删除，端点双击或右键归位 `(0, 0)` / `(1, 1)`。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use komo_core::edit::{CURVE_MAX_POINTS, CurveChannel, ToneCurve};
use komo_core::film::curve::sample_channel;
use komo_core::histogram::{HISTOGRAM_BINS, HistogramData};
use rust_i18n::t;

use crate::assets::studio_icon;
use crate::theme::StudioTokens;
use crate::ui::{InstrumentStyleExt as _, InstrumentSurface, InstrumentTier};

/// 画布四周内边距（逻辑像素），保证端点 `(0, 0)` / `(1, 1)` 的控制圆点完整露出且易于抓取。
const PLOT_PAD_PX: f32 = 10.0;
/// 命中已有控制点的像素半径。
const HIT_RADIUS_PX: f32 = 11.0;
/// 拖动内点超出画布外沿多少像素时视为拖出删除。
const DRAG_DELETE_MARGIN_PX: f32 = 28.0;
/// 相邻控制点在 UI 交互中的最小横向间距（防止重叠挤压）。
const UI_MIN_X_GAP: f64 = 0.012;
/// 曲线重采样点数（与引擎同源 `MonotoneSpline`）。
const ACTIVE_CURVE_SAMPLES: usize = 129;
const GHOST_CURVE_SAMPLES: usize = 97;

/// 曲线组件发给编辑器的事件。
#[derive(Clone, Debug, PartialEq)]
pub enum CurveEvent {
    /// 拖动中的临时曲线：直接更新预览，不写撤销历史。
    Preview(ToneCurve),
    /// 确认后的曲线：提交一步撤销历史并落盘附属文件。
    Commit(ToneCurve),
}

#[derive(Clone)]
struct DragCurve(EntityId);

impl Render for DragCurve {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.0))
    }
}

#[derive(Clone, Debug)]
struct DragState {
    channel: CurveChannel,
    /// 当前拖动的控制点在 `working_points` 中的下标。
    index: usize,
    /// 起拖前的完整曲线（用于判断松手时是否有实质改动，以及拖出删除时回退计算）。
    before: ToneCurve,
    /// 起拖后的工作控制点（含新增点），拖动期间持续更新。
    working_points: Vec<[f64; 2]>,
    /// 内点已被拖出画布删除区：预览中暂时移除该点，松手后真正删除。
    pending_delete: bool,
}

/// 独立可观测的四通道曲线实体：新帧直方图到达时仅重绘自身，不触发整个编辑器重排。
pub struct ToneCurvePanel {
    curve: ToneCurve,
    channel: CurveChannel,
    is_bw: bool,
    disabled: bool,
    histogram: Option<HistogramData>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    hovered_point: Option<usize>,
    selected_point: Option<usize>,
    drag: Option<DragState>,
}

impl EventEmitter<CurveEvent> for ToneCurvePanel {}

impl Default for ToneCurvePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ToneCurvePanel {
    pub fn new() -> Self {
        Self {
            curve: ToneCurve::default(),
            channel: CurveChannel::Rgb,
            is_bw: false,
            disabled: true,
            histogram: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            hovered_point: None,
            selected_point: None,
            drag: None,
        }
    }

    /// 同步编辑状态中的曲线与胶片黑白标记（打开照片、撤销重做、切卷、粘贴、重置时调用）。
    pub fn set_state(&mut self, curve: ToneCurve, is_bw: bool, cx: &mut Context<Self>) {
        let next_channel = if is_bw {
            CurveChannel::Rgb
        } else {
            self.channel
        };
        if self.curve == curve
            && self.is_bw == is_bw
            && self.channel == next_channel
            && self.drag.is_none()
        {
            return;
        }
        self.curve = curve;
        self.is_bw = is_bw;
        self.channel = next_channel;
        self.drag = None;
        self.hovered_point = None;
        self.selected_point = None;
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.disabled = disabled;
        if disabled {
            self.drag = None;
            self.hovered_point = None;
            self.selected_point = None;
        }
        cx.notify();
    }

    /// 预览新帧直方图到达时单独刷新曲线背景直方图，不触动编辑器其余部分。
    pub fn set_histogram(&mut self, histogram: Option<HistogramData>, cx: &mut Context<Self>) {
        self.histogram = histogram;
        cx.notify();
    }

    /// 当前是否正在拖动曲线控制点（供编辑器拦截方向键，避免调曲线期间误切照片）。
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn effective_channel(&self) -> CurveChannel {
        if self.is_bw {
            CurveChannel::Rgb
        } else {
            self.channel
        }
    }

    fn select_channel(&mut self, channel: CurveChannel, cx: &mut Context<Self>) {
        if self.is_bw && channel != CurveChannel::Rgb {
            return;
        }
        if self.channel != channel {
            self.channel = channel;
            self.drag = None;
            self.hovered_point = None;
            self.selected_point = None;
            cx.notify();
        }
    }

    fn reset_active_channel(&mut self, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let ch = self.effective_channel();
        if self.curve.channel_is_identity(ch) {
            return;
        }
        self.drag = None;
        self.hovered_point = None;
        self.selected_point = None;
        self.curve.reset_channel(ch);
        cx.emit(CurveEvent::Commit(self.curve.clone()));
        cx.notify();
    }

    fn plot_rect(bounds: Bounds<Pixels>) -> (f32, f32, f32, f32) {
        let left = f32::from(bounds.origin.x) + PLOT_PAD_PX;
        let top = f32::from(bounds.origin.y) + PLOT_PAD_PX;
        let width = (f32::from(bounds.size.width) - PLOT_PAD_PX * 2.0).max(1.0);
        let height = (f32::from(bounds.size.height) - PLOT_PAD_PX * 2.0).max(1.0);
        (left, top, width, height)
    }

    fn data_to_px(bounds: Bounds<Pixels>, pt: [f64; 2]) -> (f32, f32) {
        let (left, top, w, h) = Self::plot_rect(bounds);
        (left + pt[0] as f32 * w, top + (1.0 - pt[1] as f32) * h)
    }

    fn px_to_data(bounds: Bounds<Pixels>, pos: Point<Pixels>) -> [f64; 2] {
        let (left, top, w, h) = Self::plot_rect(bounds);
        let x = f64::from(((f32::from(pos.x) - left) / w).clamp(0.0, 1.0));
        let y = f64::from((1.0 - (f32::from(pos.y) - top) / h).clamp(0.0, 1.0));
        [round4(x), round4(y)]
    }

    fn is_outside_delete_zone(bounds: Bounds<Pixels>, pos: Point<Pixels>) -> bool {
        let x = f32::from(pos.x);
        let y = f32::from(pos.y);
        let left = f32::from(bounds.origin.x);
        let top = f32::from(bounds.origin.y);
        let right = left + f32::from(bounds.size.width);
        let bottom = top + f32::from(bounds.size.height);
        x < left - DRAG_DELETE_MARGIN_PX
            || x > right + DRAG_DELETE_MARGIN_PX
            || y < top - DRAG_DELETE_MARGIN_PX
            || y > bottom + DRAG_DELETE_MARGIN_PX
    }

    fn hit_point(bounds: Bounds<Pixels>, pts: &[[f64; 2]], pos: Point<Pixels>) -> Option<usize> {
        let px_x = f32::from(pos.x);
        let px_y = f32::from(pos.y);
        let mut best: Option<(usize, f32)> = None;
        for (idx, &pt) in pts.iter().enumerate() {
            let (cx, cy) = Self::data_to_px(bounds, pt);
            let dist = (px_x - cx).hypot(px_y - cy);
            if dist <= HIT_RADIUS_PX && best.is_none_or(|(_, best_d)| dist < best_d) {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }

    fn apply_drag_curve(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else {
            return;
        };
        let mut next_pts = drag.working_points.clone();
        if drag.pending_delete && drag.index > 0 && drag.index + 1 < next_pts.len() {
            next_pts.remove(drag.index);
        }
        let mut next = drag.before.clone();
        *next.channel_mut(drag.channel) = next_pts;
        if self.curve != next {
            self.curve = next.clone();
            cx.emit(CurveEvent::Preview(next));
        }
        cx.notify();
    }

    fn update_drag_position(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let Some(drag) = &mut self.drag else {
            return;
        };
        let len = drag.working_points.len();
        let is_interior = drag.index > 0 && drag.index + 1 < len;
        if is_interior && Self::is_outside_delete_zone(bounds, pos) {
            if !drag.pending_delete {
                drag.pending_delete = true;
                self.apply_drag_curve(cx);
            }
            return;
        }
        drag.pending_delete = false;
        let [raw_x, raw_y] = Self::px_to_data(bounds, pos);
        let min_x = if drag.index == 0 {
            0.0
        } else {
            (drag.working_points[drag.index - 1][0] + UI_MIN_X_GAP).min(1.0)
        };
        let max_x = if drag.index + 1 >= len {
            1.0
        } else {
            (drag.working_points[drag.index + 1][0] - UI_MIN_X_GAP).max(0.0)
        };
        let x = round4(raw_x.clamp(min_x, max_x.max(min_x)));
        let y = round4(raw_y.clamp(0.0, 1.0));
        drag.working_points[drag.index] = [x, y];
        self.apply_drag_curve(cx);
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let mut final_pts = drag.working_points;
        if drag.pending_delete && drag.index > 0 && drag.index + 1 < final_pts.len() {
            final_pts.remove(drag.index);
            self.selected_point = None;
        } else {
            self.selected_point = Some(drag.index);
        }
        let mut next = drag.before.clone();
        *next.channel_mut(drag.channel) = final_pts;
        self.curve = next.clone();
        if next != drag.before {
            cx.emit(CurveEvent::Commit(next));
        }
        cx.notify();
    }

    fn on_left_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let ch = self.effective_channel();
        let pts = self.curve.channel(ch);

        // 双击已有控制点：内点直接删除，端点归位 (0,0) / (1,1)；双击空白处不加点。
        if event.click_count >= 2 {
            self.drag = None;
            if let Some(idx) = Self::hit_point(bounds, pts, event.position) {
                self.remove_or_reset_point(ch, idx, cx);
            }
            return;
        }

        if let Some(idx) = Self::hit_point(bounds, pts, event.position) {
            self.selected_point = Some(idx);
            self.hovered_point = Some(idx);
            self.drag = Some(DragState {
                channel: ch,
                index: idx,
                before: self.curve.clone(),
                working_points: pts.to_vec(),
                pending_delete: false,
            });
            cx.notify();
            return;
        }

        // 单击空白处：点数未满且与邻点横向间隔足够时插入新控制点，并直接进入拖动状态。
        if pts.len() >= CURVE_MAX_POINTS {
            return;
        }
        let [x, y] = Self::px_to_data(bounds, event.position);
        let insert_idx = pts.partition_point(|p| p[0] < x);
        let left_ok = insert_idx == 0 || x - pts[insert_idx - 1][0] >= UI_MIN_X_GAP;
        let right_ok = insert_idx >= pts.len() || pts[insert_idx][0] - x >= UI_MIN_X_GAP;
        if !left_ok || !right_ok {
            return;
        }

        let before = self.curve.clone();
        let mut working = pts.to_vec();
        working.insert(insert_idx, [x, y]);
        self.selected_point = Some(insert_idx);
        self.hovered_point = Some(insert_idx);
        self.drag = Some(DragState {
            channel: ch,
            index: insert_idx,
            before,
            working_points: working,
            pending_delete: false,
        });
        self.apply_drag_curve(cx);
    }

    fn on_right_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let ch = self.effective_channel();
        if let Some(idx) = Self::hit_point(bounds, self.curve.channel(ch), event.position) {
            self.drag = None;
            self.remove_or_reset_point(ch, idx, cx);
        }
    }

    fn remove_or_reset_point(&mut self, ch: CurveChannel, idx: usize, cx: &mut Context<Self>) {
        let mut next = self.curve.clone();
        let pts = next.channel_mut(ch);
        let len = pts.len();
        if idx >= len {
            return;
        }
        if idx == 0 {
            pts[0] = [0.0, 0.0];
        } else if idx + 1 == len {
            pts[idx] = [1.0, 1.0];
        } else {
            pts.remove(idx);
        }
        if next != self.curve {
            self.curve = next.clone();
            self.selected_point = None;
            self.hovered_point = None;
            cx.emit(CurveEvent::Commit(next));
            cx.notify();
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        if self.drag.is_some() {
            if !event.dragging() {
                self.finish_drag(cx);
                return;
            }
            self.update_drag_position(event.position, cx);
            return;
        }
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let ch = self.effective_channel();
        let hit = Self::hit_point(bounds, self.curve.channel(ch), event.position);
        if self.hovered_point != hit {
            self.hovered_point = hit;
            cx.notify();
        }
    }

    fn on_drag_move(
        &mut self,
        event: &DragMoveEvent<DragCurve>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.drag.is_none() || event.drag(cx).0 != cx.entity_id() {
            return;
        }
        self.update_drag_position(event.event.position, cx);
    }

    /// 供底部读数栏展示的当前点坐标（拖动中优先显示拖动点，其次悬停点，再其次已选中点）。
    fn active_readout(&self) -> Option<[f64; 2]> {
        if let Some(drag) = &self.drag {
            if drag.pending_delete {
                return None;
            }
            return drag.working_points.get(drag.index).copied();
        }
        let idx = self.hovered_point.or(self.selected_point)?;
        self.curve
            .channel(self.effective_channel())
            .get(idx)
            .copied()
    }
}

fn round4(v: f64) -> f64 {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn channel_label(ch: CurveChannel) -> SharedString {
    match ch {
        CurveChannel::Rgb => t!("curve.channel_rgb").into(),
        CurveChannel::R => t!("curve.channel_r").into(),
        CurveChannel::G => t!("curve.channel_g").into(),
        CurveChannel::B => t!("curve.channel_b").into(),
    }
}

fn channel_tooltip(ch: CurveChannel) -> SharedString {
    match ch {
        CurveChannel::Rgb => t!("curve.channel_rgb_tooltip").into(),
        CurveChannel::R => t!("curve.channel_r_tooltip").into(),
        CurveChannel::G => t!("curve.channel_g_tooltip").into(),
        CurveChannel::B => t!("curve.channel_b_tooltip").into(),
    }
}

fn channel_stroke_color(ch: CurveChannel, tokens: &StudioTokens) -> Hsla {
    match ch {
        CurveChannel::Rgb => tokens.text_primary,
        CurveChannel::R => tokens.hist_red.opacity(1.0),
        CurveChannel::G => tokens.hist_green.opacity(1.0),
        CurveChannel::B => tokens.hist_blue.opacity(1.0),
    }
}

fn channel_dot_color(ch: CurveChannel, tokens: &StudioTokens) -> Hsla {
    match ch {
        CurveChannel::Rgb => tokens.text_secondary,
        CurveChannel::R => tokens.hist_red.opacity(0.95),
        CurveChannel::G => tokens.hist_green.opacity(0.95),
        CurveChannel::B => tokens.hist_blue.opacity(0.95),
    }
}

fn paint_histogram_backdrop(
    hist: &HistogramData,
    channel: CurveChannel,
    bounds: Bounds<Pixels>,
    tokens: &StudioTokens,
    window: &mut Window,
) {
    let (left, top, w, h) = ToneCurvePanel::plot_rect(bounds);
    let bins: &[f32; HISTOGRAM_BINS] = match channel {
        CurveChannel::Rgb => &hist.luma,
        CurveChannel::R => &hist.r,
        CurveChannel::G => &hist.g,
        CurveChannel::B => &hist.b,
    };
    let fill_color = match channel {
        CurveChannel::Rgb => tokens.hist_luma_fill,
        CurveChannel::R => tokens.hist_red.opacity(0.16),
        CurveChannel::G => tokens.hist_green.opacity(0.16),
        CurveChannel::B => tokens.hist_blue.opacity(0.16),
    };
    let y_bot = top + h;
    let step = w / (HISTOGRAM_BINS - 1) as f32;
    let usable_h = h * 0.88;
    let mut builder = PathBuilder::fill();
    builder.move_to(point(px(left), px(y_bot)));
    for (i, &v) in bins.iter().enumerate() {
        let x = left + i as f32 * step;
        let y = y_bot - v.clamp(0.0, 1.0) * usable_h;
        builder.line_to(point(px(x), px(y)));
    }
    builder.line_to(point(px(left + w), px(y_bot)));
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, fill_color);
    }
}

fn paint_curve_stroke(
    points: &[[f64; 2]],
    samples: usize,
    bounds: Bounds<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let (left, top, w, h) = ToneCurvePanel::plot_rect(bounds);
    let ys = sample_channel(points, samples);
    let denom = (samples.saturating_sub(1)).max(1) as f32;
    let mut builder = PathBuilder::stroke(px(width));
    for (i, &yv) in ys.iter().enumerate() {
        let x = left + (i as f32 / denom) * w;
        let y = top + (1.0 - yv as f32) * h;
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

impl Render for ToneCurvePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let active_channel = self.effective_channel();
        let active_modified = !self.disabled && !self.curve.channel_is_identity(active_channel);
        let disabled = self.disabled;

        // 顶部栏：通道分段选择器（彩胶片 RGB/R/G/B，黑白胶片仅显示 RGB + 提示）+ 单通道重置。
        let channel_bar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(if self.is_bw {
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        InstrumentSurface::badge()
                            .px_1p5()
                            .py(px(1.5))
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .size(px(5.0))
                                    .rounded_full()
                                    .bg(channel_dot_color(CurveChannel::Rgb, &tokens)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .text_color(tokens.text_primary)
                                    .child(channel_label(CurveChannel::Rgb)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(tokens.text_tertiary)
                            .child(t!("curve.bw_only_rgb")),
                    )
                    .into_any_element()
            } else {
                let mut bar = InstrumentSurface::recessed()
                    .flex()
                    .flex_1()
                    .items_center()
                    .p(px(2.0))
                    .gap(px(2.0));
                for (idx, ch) in CurveChannel::ALL.into_iter().enumerate() {
                    let selected = ch == active_channel;
                    let modified = !disabled && !self.curve.channel_is_identity(ch);
                    let dot = channel_dot_color(ch, &tokens);
                    let tip = channel_tooltip(ch);
                    let btn = div()
                        .id(("curve-ch", idx))
                        .flex()
                        .flex_1()
                        .h(px(20.0))
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .rounded(tokens.segment_radius)
                        .when(selected, |el| {
                            el.instrument_surface(InstrumentTier::KeycapActive, cx)
                        })
                        .when(!selected && !disabled, |el| {
                            el.hover(|s| s.bg(tokens.surface_key.opacity(0.45)))
                        })
                        .cursor(if disabled {
                            CursorStyle::Arrow
                        } else {
                            CursorStyle::PointingHand
                        })
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.select_channel(ch, cx)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .size(px(5.5))
                                .rounded_full()
                                .bg(dot)
                                .when(disabled, |d| d.opacity(0.4)),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(if selected {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .when(disabled, |d| d.opacity(0.45))
                                .child(channel_label(ch)),
                        )
                        .when(modified, |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .size(px(3.5))
                                    .rounded_full()
                                    .bg(tokens.accent_red),
                            )
                        });
                    bar = bar.child(btn);
                }
                bar.into_any_element()
            })
            .when(active_modified, |row| {
                row.child(
                    Button::new("reset-active-curve-channel")
                        .ghost()
                        .xsmall()
                        .compact()
                        .icon(studio_icon(LucideIcon::RotateCcw).size(px(11.0)))
                        .accessibility_label(t!("curve.reset_channel"))
                        .tooltip(t!("curve.reset_channel"))
                        .on_click(cx.listener(|this, _, _, cx| this.reset_active_channel(cx))),
                )
            });

        // 画布快照：渲染期间捕获当前曲线、背景直方图、悬停/拖动状态与令牌，零分配逃逸。
        let bounds_cell = self.canvas_bounds.clone();
        let curve_snapshot = self.curve.clone();
        let hist_snapshot = self.histogram.clone();
        let is_bw = self.is_bw;
        let hovered = self.hovered_point;
        let selected = self.selected_point;
        let dragging_index = self.drag.as_ref().map(|d| (d.index, d.pending_delete));

        let plot = div()
            .id(("curve-plot", cx.entity_id()))
            .relative()
            .w_full()
            .h(px(252.0))
            .overflow_hidden()
            .instrument_surface(InstrumentTier::RecessedDeep, cx)
            .when(disabled, |el| el.opacity(0.5))
            .cursor(if disabled {
                CursorStyle::Arrow
            } else if dragging_index.is_some() {
                CursorStyle::ClosedHand
            } else if hovered.is_some() {
                CursorStyle::OpenHand
            } else {
                CursorStyle::Crosshair
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_left_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_down))
            .when(!disabled, |el| {
                let entity_id = cx.entity_id();
                el.on_drag(DragCurve(entity_id), |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                })
                .on_drag_move(cx.listener(Self::on_drag_move))
            })
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_drag(cx)),
            )
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        let (left, top, w, h) = Self::plot_rect(bounds);

                        // 1. 4×4 精密网格线 + 绘图外框微线。
                        for frac in [0.0f32, 0.25, 0.50, 0.75, 1.0] {
                            let gx = (left + w * frac).round();
                            let gy = (top + h * frac).round();
                            let grid_col = if frac == 0.0 || frac == 1.0 {
                                tokens.hist_grid.opacity(0.65)
                            } else {
                                tokens.hist_grid
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(px(gx), px(top)), size(px(1.0), px(h))),
                                grid_col,
                            ));
                            window.paint_quad(fill(
                                Bounds::new(point(px(left), px(gy)), size(px(w), px(1.0))),
                                grid_col,
                            ));
                        }

                        // 2. 当前通道的实时直方图底图（横轴与 sRGB 感知曲线 1:1 对齐）。
                        if let Some(hist) = &hist_snapshot {
                            paint_histogram_backdrop(hist, active_channel, bounds, &tokens, window);
                        }

                        // 3. 对角恒等参考线 y = x。
                        let mut diag = PathBuilder::stroke(px(1.0));
                        diag.move_to(point(px(left), px(top + h)));
                        diag.line_to(point(px(left + w), px(top)));
                        if let Ok(path) = diag.build() {
                            window.paint_path(path, tokens.hist_grid);
                        }

                        // 4. 彩色胶片下叠加其余非恒等通道的浅色参考曲线，便于全局把握偏色。
                        if !is_bw {
                            for ch in CurveChannel::ALL {
                                if ch == active_channel || curve_snapshot.channel_is_identity(ch) {
                                    continue;
                                }
                                let ghost_color = channel_stroke_color(ch, &tokens).opacity(0.36);
                                paint_curve_stroke(
                                    curve_snapshot.channel(ch),
                                    GHOST_CURVE_SAMPLES,
                                    bounds,
                                    1.0,
                                    ghost_color,
                                    window,
                                );
                            }
                        }

                        // 5. 当前激活通道的主曲线（与引擎同源 Fritsch–Carlson 单调三次样条）。
                        let active_pts = curve_snapshot.channel(active_channel);
                        let stroke_color = channel_stroke_color(active_channel, &tokens);
                        paint_curve_stroke(
                            active_pts,
                            ACTIVE_CURVE_SAMPLES,
                            bounds,
                            1.75,
                            stroke_color,
                            window,
                        );

                        // 6. 控制点句柄圆环（悬停或拖动时放大并实心高亮）。
                        for (idx, &pt) in active_pts.iter().enumerate() {
                            let is_dragging =
                                matches!(dragging_index, Some((di, false)) if di == idx);
                            let is_hot =
                                is_dragging || hovered == Some(idx) || selected == Some(idx);
                            let radius = if is_hot { 5.0 } else { 4.0 };
                            let (cx_px, cy_px) = Self::data_to_px(bounds, pt);
                            let handle_bounds = Bounds::new(
                                point(px(cx_px - radius), px(cy_px - radius)),
                                size(px(radius * 2.0), px(radius * 2.0)),
                            );
                            let (bg, border_col, border_w) = if is_dragging {
                                (stroke_color, tokens.surface_recessed_deep, 1.5)
                            } else if is_hot {
                                (tokens.surface_recessed_deep, stroke_color, 2.0)
                            } else {
                                (tokens.surface_recessed_deep, stroke_color, 1.5)
                            };
                            window.paint_quad(PaintQuad {
                                bounds: handle_bounds,
                                corner_radii: Corners::all(px(radius)),
                                background: bg.into(),
                                border_widths: Edges::all(px(border_w)),
                                border_color: border_col,
                                border_style: BorderStyle::Solid,
                            });
                        }
                    },
                )
                .size_full(),
            );

        // 底部精密坐标读数条：拖动、悬停或选中控制点时展示精确 0–255 进出坐标，空闲时显示简洁交互提示。
        let active_dot = channel_dot_color(active_channel, &tokens);
        let footer = InstrumentSurface::recessed()
            .w_full()
            .h(px(22.0))
            .px_2()
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(if let Some([ix, oy]) = self.active_readout() {
                let in_val = (ix * 255.0).round() as u32;
                let out_val = (oy * 255.0).round() as u32;
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(5.0))
                                    .rounded_full()
                                    .bg(active_dot),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_medium()
                                    .text_color(tokens.text_secondary)
                                    .child(channel_label(active_channel)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(mono_font)
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(tokens.text_primary)
                            .child(t!("curve.readout", in_val = in_val, out_val = out_val)),
                    )
                    .into_any_element()
            } else {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(9.5))
                    .text_color(tokens.text_tertiary)
                    .when(disabled, |d| d.opacity(0.45))
                    .child(t!("curve.hint"))
                    .into_any_element()
            });

        v_flex()
            .w_full()
            .gap_2()
            .child(channel_bar)
            .child(plot)
            .child(footer)
    }
}
