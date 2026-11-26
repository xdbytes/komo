//! 分段胶囊切换器（`PillSwitch`）：几个互斥的选项里选一个，选中的那个浮起。
//!
//! 外观用毛玻璃原语（[`GlassTier::PillTrack`] 凹槽、[`GlassTier::PillActive`] 胶囊），行为用
//! `gpui_kit::base` 的单选组：Tab 走到、空格或回车选中，读屏软件念“第几个，共几个”。

use std::rc::Rc;

use gpui_kit::base::{Radio, RadioGroup};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{GlassStyleExt as _, GlassSurface, GlassTier};

/// 一个选项：胶囊上的字和悬停说明（也是读屏软件念的名字），可带一个低饱和的色点（黑白负片的镜头滤镜）。
struct PillOption {
    label: SharedString,
    description: SharedString,
    dot: Option<Hsla>,
}

type ChangeHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// 分段胶囊切换器。
#[derive(IntoElement)]
pub struct PillSwitch {
    id: &'static str,
    options: Vec<PillOption>,
    selected: usize,
    disabled: bool,
    stretch: bool,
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

    /// 带色点的选项：字前面一个 6 px 的低饱和圆点（色值取自 `theme.rs` 的令牌）。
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

    /// 占满一行，各项等分宽度（选项多、标签放在上一行的时候用）。
    pub fn stretch(mut self) -> Self {
        self.stretch = true;
        self
    }

    /// 选了另一个：参数是第几个。
    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PillSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted_fg) = (theme.foreground, theme.muted_foreground);
        let transparent = theme.transparent;
        let mono_font = theme.mono_font_family.clone();
        let count = self.options.len();
        let (disabled, stretch) = (self.disabled, self.stretch);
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
                    .py(px(1.0))
                    .when(stretch, |el| el.flex_1().flex().justify_center())
                    .rounded_full()
                    .border_1()
                    .font_family(mono_font.clone())
                    .text_size(px(11.0))
                    .text_color(if active { fg } else { muted_fg })
                    .map(|el| {
                        if active {
                            el.glass_surface(GlassTier::PillActive, cx)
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
                            .child(div().flex_none().size(px(6.0)).rounded_full().bg(dot))
                    })
                    .child(option.label)
            })
            .collect();
        RadioGroup::new(self.id)
            .axis(Axis::Horizontal)
            .aria_label(self.accessibility_label)
            .flex_none()
            .when(stretch, |el| el.w_full())
            .when(disabled, |el| el.opacity(0.45))
            .child(
                GlassSurface::pill_track()
                    .flex()
                    .flex_row()
                    .items_center()
                    .when(stretch, |el| el.w_full())
                    .p(px(2.0))
                    .gap_0p5()
                    .children(pills),
            )
    }
}
