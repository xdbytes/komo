//! 浮卡内的平铺分组（`PanelSection`）。
//!
//! 浮卡里的内容不再套内卡：分组只靠标题、间距和一条细线，所有内容对齐到页头同一条左脊线。
//! 左侧胶片栏和右侧参数栏共用这一份，不各自手拼。

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    rems,
};

use crate::theme::StudioTokens;

/// 分组标题行高度（rem）：和超小按钮等高，有没有右侧按钮都不影响标题到内容的距离。
const TITLE_ROW_REMS: f32 = 1.25;

/// 浮卡内的一组内容：标题行 + 内容，可在上方加分隔细线。
#[derive(IntoElement)]
pub struct PanelSection {
    title: SharedString,
    divided: bool,
    trailing: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl PanelSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            divided: false,
            trailing: None,
            children: Vec::new(),
        }
    }

    /// 在这一组上方画分隔细线（栏里的第一组不画）。
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }

    /// 标题行右侧的操作按钮。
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
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .gap_2()
            .when(self.divided, |el| {
                el.border_t_1()
                    .border_color(StudioTokens::of(cx).pane_divider)
                    .pt_3()
            })
            .child(
                h_flex()
                    .flex_none()
                    .min_h(rems(TITLE_ROW_REMS))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.title),
                    )
                    .children(self.trailing),
            )
            .children(self.children)
    }
}
