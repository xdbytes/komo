//! 左右面板等高 36 px 页头（`PaneHeader`）：标题 + 右侧操作 + 底部 CNC 刻槽双线分隔。

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, rems,
};

use crate::theme::{PANE_HEADER_HEIGHT_REMS, StudioTokens};
use crate::ui::InstrumentDivider;

/// 仪器面板页头：标题 + 右侧操作 + 底部 CNC 刻槽接缝。
#[derive(IntoElement)]
pub struct PaneHeader {
    title: SharedString,
    trailing: Option<AnyElement>,
}

impl PaneHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            trailing: None,
        }
    }

    /// 页头右侧的操作按钮或徽标。
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for PaneHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        v_flex()
            .flex_none()
            .w_full()
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .h(rems(PANE_HEADER_HEIGHT_REMS))
                    .px_3()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .text_color(tokens.text_primary)
                            .child(self.title),
                    )
                    .children(self.trailing),
            )
            .child(InstrumentDivider::horizontal())
    }
}
