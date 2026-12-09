//! 面板内的平铺分组（`PanelSection`）：CNC 刻槽双线分隔 + 可折叠克制分组标题 + 统一 12 px 左脊线。

use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{Icon, IconName, h_flex};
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
    collapse: Option<CollapseSpec>,
    trailing: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl PanelSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            divided: false,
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
        let is_open = self.collapse.as_ref().is_none_or(|c| c.open);
        let fg = tokens.text_primary;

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
                    .into_any_element()
            }
            None => div()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_semibold()
                .text_color(tokens.text_secondary)
                .child(self.title)
                .into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .gap_2()
            .when(self.divided, |el| {
                el.child(InstrumentDivider::horizontal()).pt_0p5()
            })
            .child(
                h_flex()
                    .flex_none()
                    .min_h(rems(TITLE_ROW_REMS))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(self.divided, |el| el.mt_1())
                    .child(title_el)
                    .children(self.trailing),
            )
            .when(is_open, |el| el.children(self.children))
    }
}
