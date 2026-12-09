//! 工业机械分段选择器（`PillSwitch`）：CNC 浅凹槽底座 + 内部凸起实体选中块。
//!
//! 行为仍基于 `gpui_kit::base` 的单选组：Tab 焦点导航、空格/回车选中、读屏软件播报位置与总数。

use std::rc::Rc;

use gpui_kit::base::{Radio, RadioGroup, StyledExt as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{InstrumentStyleExt as _, InstrumentSurface, InstrumentTier};
use crate::theme::StudioTokens;

/// 单个分段选项（文字、悬停说明，以及可选的 5.5 px 低饱和光学滤片圆点）。
struct PillOption {
    label: SharedString,
    description: SharedString,
    dot: Option<Hsla>,
}

type ChangeHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// 工业机械分段选择器。
#[derive(IntoElement)]
pub struct PillSwitch {
    id: &'static str,
    options: Vec<PillOption>,
    selected: usize,
    disabled: bool,
    stretch: bool,
    /// 可选分两行显示：首行包含前 `n` 项，其余项排在第二行（同一 CNC 凹槽内）。
    row_split: Option<usize>,
    accessibility_label: SharedString,
    on_change: Option<ChangeHandler>,
}

impl PillSwitch {
    /// `selected` 是选中的第几个；`accessibility_label` 是整组的名字。
    pub fn new(
        id: &'static str,
        selected: usize,
        accessibility_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id,
            options: Vec::new(),
            selected,
            disabled: false,
            stretch: false,
            row_split: None,
            accessibility_label: accessibility_label.into(),
            on_change: None,
        }
    }

    pub fn option(
        mut self,
        label: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        self.options.push(PillOption {
            label: label.into(),
            description: description.into(),
            dot: None,
        });
        self
    }

    /// 带色点的选项：字前面一个 5.5 px 的低饱和滤片圆点（色值取自 `theme.rs`）。
    pub fn option_with_dot(
        mut self,
        label: impl Into<SharedString>,
        description: impl Into<SharedString>,
        dot: Hsla,
    ) -> Self {
        self.options.push(PillOption {
            label: label.into(),
            description: description.into(),
            dot: Some(dot),
        });
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// 占满一行，各项等分宽度。
    pub fn stretch(mut self) -> Self {
        self.stretch = true;
        self
    }

    /// 拆分为两行网格（首行 `first_row` 项，其余项在第二行，同属一个单选组与 CNC 凹槽）。
    pub fn row_split(mut self, first_row: usize) -> Self {
        self.row_split = Some(first_row);
        self
    }

    /// 选中另一项时回调索引。
    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PillSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let transparent = theme.transparent;
        let mono_font = theme.mono_font_family.clone();
        let count = self.options.len();
        let (disabled, stretch, row_split) = (self.disabled, self.stretch, self.row_split);

        let pills: Vec<_> = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, option)| {
                let active = index == self.selected;
                let id = ElementId::from((self.id, index));
                let focus_handle = window
                    .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let is_focused = focus_handle.is_focused(window);
                let tooltip = option.description.clone();
                Radio::new(id)
                    .checked(active)
                    .disabled(disabled)
                    .track_focus(&focus_handle)
                    .set_position(index + 1, count)
                    .accessibility_label(option.description)
                    .px(px(if stretch { 4.0 } else { 8.0 }))
                    .py(px(1.5))
                    .when(stretch, |el| el.flex_1().flex().justify_center())
                    .rounded(tokens.segment_radius)
                    .border_1()
                    .font_family(mono_font.clone())
                    .text_size(px(11.0))
                    .when(active, |el| el.font_semibold())
                    .text_color(if active { fg } else { muted_fg })
                    .map(|el| {
                        if active {
                            el.instrument_surface(InstrumentTier::KeycapActive, cx)
                        } else {
                            el.border_color(transparent)
                        }
                    })
                    .when(!active && !disabled, |el| {
                        el.hover(move |s| s.text_color(fg))
                    })
                    .when(is_focused, |el| el.focus_ring_style(window, cx))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .when_some(self.on_change.clone(), |el, on_change| {
                        el.on_change(move |_, _, window, cx| on_change(index, window, cx))
                    })
                    .when_some(option.dot, |el, dot| {
                        el.flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(div().flex_none().size(px(5.5)).rounded_full().bg(dot))
                    })
                    .child(option.label)
            })
            .collect();

        let container = if let Some(split) = row_split.filter(|&n| n > 0 && n < pills.len()) {
            let mut row1 = pills;
            let row2 = row1.split_off(split);
            InstrumentSurface::recessed()
                .flex()
                .flex_col()
                .when(stretch, |el| el.w_full())
                .p(px(2.0))
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .w_full()
                        .gap(px(2.0))
                        .children(row1),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .w_full()
                        .gap(px(2.0))
                        .children(row2),
                )
        } else {
            InstrumentSurface::recessed()
                .flex()
                .flex_row()
                .items_center()
                .when(stretch, |el| el.w_full())
                .p(px(2.0))
                .gap(px(2.0))
                .children(pills)
        };

        RadioGroup::new(self.id)
            .axis(Axis::Horizontal)
            .aria_label(self.accessibility_label)
            .flex_none()
            .when(stretch, |el| el.w_full())
            .when(disabled, |el| el.opacity(0.45))
            .child(container)
    }
}
