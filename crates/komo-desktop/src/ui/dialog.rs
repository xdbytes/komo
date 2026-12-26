//! 弹窗与带文字按钮的统一画法：和 Web 端的弹窗、`StudioButton` 同一套尺寸。

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::v_flex;
use gpui_kit::{App, Div, IntoElement, ParentElement as _, Styled as _, div, px};

use super::Line;
use crate::theme::StudioTokens;

/// 弹窗外壳：浮层底色、细线外框、圆角；内边距交给页头、正文和页脚各自留。
pub fn studio_dialog(
    dialog: Dialog,
    title: impl IntoElement,
    body: impl IntoElement,
    cx: &App,
) -> Dialog {
    let tokens = StudioTokens::of(cx);
    dialog
        .bg(tokens.surface_raised)
        .border_color(tokens.line_strong)
        .rounded(tokens.dialog_radius)
        .p_0()
        .gap_0()
        // 页头 40 px：组件库在标题和正文之间固定留 8 px，这里只占 32 px，细线正好落在 40 px 处。
        .title(
            div()
                .flex()
                .items_center()
                .h(px(32.0))
                .pt_2()
                .px_4()
                .text_size(px(13.0))
                .child(title),
        )
        .child(v_flex().child(Line::horizontal()).child(body))
}

/// 弹窗页脚：上沿细线，按钮靠右。
pub fn studio_dialog_footer(cx: &App) -> DialogFooter {
    DialogFooter::new()
        .border_t_1()
        .border_color(StudioTokens::of(cx).line)
        .px_4()
        .py_2p5()
}

/// 弹窗正文的内边距容器。
pub fn dialog_content() -> Div {
    div().p_4()
}

/// 带文字的按钮统一 26 px 高、12 px 字。
pub trait LabeledButtonExt: Sized {
    fn labeled(self) -> Self;
}

impl LabeledButtonExt for Button {
    fn labeled(self) -> Self {
        // 12 px 字号来自 `xsmall`：组件库按尺寸档定字号，另设 `text_xs` 不起作用
        self.xsmall().h(px(26.0)).px(px(10.0))
    }
}
