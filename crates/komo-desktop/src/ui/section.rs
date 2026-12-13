//! 面板内的平铺分组（`PanelSection`）：CNC 刻槽双线分隔 + 克制分组标题 + 统一 12 px 左脊线。

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    rems,
};

use crate::theme::StudioTokens;
use crate::ui::InstrumentDivider;

/// 分组标题行高度（rem）：和超小按钮等高，有没有右侧按钮都不影响标题到内容的距离。
const TITLE_ROW_REMS: f32 = 1.25;

/// 面板内的一组内容：可选上方 CNC 刻槽双线分隔 + 标题行 + 内容。
#[derive(IntoElement)]
pub struct PanelSection {
    title: SharedString,
    divided: bool,
    compact: bool,
    trailing: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl PanelSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            divided: false,
            compact: false,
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
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .text_color(tokens.text_secondary)
                            .child(self.title),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .children(self.trailing),
                    ),
            )
            .children(self.children)
    }
}
