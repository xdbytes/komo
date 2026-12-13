//! 面板内的平铺分组（`PanelSection`）：CNC 刻槽双线分隔 + 可折叠克制分组标题 + 统一 12 px 左脊线。

use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rems,
};

use crate::theme::StudioTokens;
use crate::ui::InstrumentDivider;

/// 分组标题行高度（rem）：和超小按钮等高，有没有右侧按钮都不影响标题到内容的距离。
const TITLE_ROW_REMS: f32 = 1.25;

type ToggleHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

struct CollapseSpec {
    id: ElementId,
    open: bool,
    on_toggle: ToggleHandler,
}

/// 面板内的一组内容：可选上方 CNC 刻槽双线分隔 + 可折叠标题行 + 内容。
#[derive(IntoElement)]
pub struct PanelSection {
    title: SharedString,
    divided: bool,
    compact: bool,
    modified_dot: bool,
    summary: Option<SharedString>,
    collapse: Option<CollapseSpec>,
    trailing: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl PanelSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            divided: false,
            compact: false,
            modified_dot: false,
            summary: None,
            collapse: None,
            trailing: None,
            children: Vec::new(),
        }
    }

    /// 在这一组上方画 CNC 刻槽双线分隔（面板第一组不画）。
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }

    /// 紧凑纵间距（用于参数工坊调整页，保证 1366×768 首屏完整容纳基础参数）。
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// 标题旁是否点亮 4 px 正红修改状态点（例如收起态的胶片质感分组）。
    pub fn modified_dot(mut self, show: bool) -> Self {
        self.modified_dot = show;
        self
    }

    /// 标题行中部/右侧的等宽参数摘要（例如收起态显示 `135 · 光晕 25 · 颗粒 1.00`）。
    pub fn summary(mut self, summary: impl Into<SharedString>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// 使分组可折叠：点击标题行左侧切换展开/收起，收起时隐藏子项节省纵向空间。
    pub fn collapsible(
        mut self,
        id: impl Into<ElementId>,
        open: bool,
        on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.collapse = Some(CollapseSpec {
            id: id.into(),
            open,
            on_toggle: Rc::new(on_toggle),
        });
        self
    }

    /// 标题行右侧的操作按钮或工艺铭牌。
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl ParentElement for PanelSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for PanelSection {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let is_open = self.collapse.as_ref().is_none_or(|c| c.open);
        let fg = tokens.text_primary;
        let show_dot = self.modified_dot;

        let title_el: AnyElement = match self.collapse {
            Some(spec) => {
                let chevron = if spec.open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                let handler = spec.on_toggle;
                h_flex()
                    .id(spec.id)
                    .flex_none()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_color(tokens.text_secondary)
                    .hover(move |s| s.text_color(fg))
                    .on_click(move |ev, window, cx| handler(ev, window, cx))
                    .child(
                        Icon::new(chevron)
                            .size(px(11.0))
                            .text_color(tokens.text_tertiary),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .child(self.title),
                    )
                    .when(show_dot, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(4.0))
                                .rounded_full()
                                .bg(tokens.accent_red),
                        )
                    })
                    .into_any_element()
            }
            None => h_flex()
                .flex_none()
                .min_w_0()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_semibold()
                        .text_color(tokens.text_secondary)
                        .child(self.title),
                )
                .when(show_dot, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .size(px(4.0))
                            .rounded_full()
                            .bg(tokens.accent_red),
                    )
                })
                .into_any_element(),
        };

        let header_right = h_flex()
            .min_w_0()
            .flex_1()
            .items_center()
            .justify_end()
            .gap_1()
            .when_some(self.summary, |row, summary| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font)
                        .text_size(px(10.0))
                        .text_color(tokens.text_tertiary)
                        .child(summary),
                )
            })
            .children(self.trailing);

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .when(self.compact, |el| el.gap_1p5())
            .when(!self.compact, |el| el.gap_2())
            .when(self.divided, |el| {
                el.child(InstrumentDivider::horizontal())
                    .when(!self.compact, |d| d.pt_0p5())
            })
            .child(
                h_flex()
                    .flex_none()
                    .min_h(rems(TITLE_ROW_REMS))
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .when(self.divided && !self.compact, |el| el.mt_1())
                    .when(self.divided && self.compact, |el| el.mt_0p5())
                    .child(title_el)
                    .child(header_right),
            )
            .when(is_open, |el| el.children(self.children))
    }
}
