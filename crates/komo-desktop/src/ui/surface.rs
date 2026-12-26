//! 细线风格的公用表面（`docs/design/design-system.md`）。
//!
//! 面板全部贴着同一层底色，靠 1 px 细线分区；这里只有六种表面，视图代码不要自己拼底色、边框和投影：
//! - [`SurfaceTier`] 列出全部表面；
//! - [`Surface`] 是容器组件，[`SurfaceStyleExt::surface`] 给已有元素套上同一套样式；
//! - [`Line`] 是 1 px 分隔线；[`thumb_ring`] 是图片卡片的选中描边；
//! - [`SurfaceStyleExt::tabular_nums`] 让数字等宽，拖动时不跳动。

use std::sync::Arc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, FontFeatures, Hsla, IntoElement, ParentElement, Pixels, RenderOnce,
    StyleRefinement, Styled, Window, div, px,
};

use crate::theme::StudioTokens;

/// 界面上允许出现的表面。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceTier {
    /// 面板底色：直角、无边框，分区靠 [`Line`]。
    Base,
    /// 弹窗里的分组：只有细线外框。
    Card,
    /// 浮在照片或界面上的卡片：略亮的底、细线外框和一层柔和投影。
    Popover,
    /// 分段选择器的浅灰底。
    Fill,
    /// 分段选择器里的选中块。
    Selected,
    /// 细线外框按钮、直方图和曲线的画框。
    Outline,
    /// 处于按下 / 已启用状态的外框按钮。
    OutlineActive,
}

impl SurfaceTier {
    #[cfg(test)]
    pub const ALL: [Self; 7] = [
        Self::Base,
        Self::Card,
        Self::Popover,
        Self::Fill,
        Self::Selected,
        Self::Outline,
        Self::OutlineActive,
    ];
}

/// 给任意元素套上公用表面或等宽数字。
pub trait SurfaceStyleExt: Styled + Sized {
    fn surface(self, tier: SurfaceTier, cx: &App) -> Self {
        let style = StudioTokens::of(cx).surface(tier);
        let mut el = self.bg(style.background).rounded(style.radius);
        if let Some(border) = style.border {
            el = el.border_1().border_color(border);
        }
        if !style.shadows.is_empty() {
            el = el.shadow(style.shadows);
        }
        el
    }

    /// 数字等宽（系统无衬线字体的 `tnum` 特性）。
    fn tabular_nums(self) -> Self {
        self.font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
    }
}

impl<T: Styled + Sized> SurfaceStyleExt for T {}

/// 公用表面容器。
#[derive(IntoElement)]
pub struct Surface {
    tier: SurfaceTier,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl Surface {
    pub fn new(tier: SurfaceTier) -> Self {
        Self {
            tier,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    pub fn base() -> Self {
        Self::new(SurfaceTier::Base)
    }

    pub fn card() -> Self {
        Self::new(SurfaceTier::Card)
    }

    pub fn popover() -> Self {
        Self::new(SurfaceTier::Popover)
    }

    pub fn fill() -> Self {
        Self::new(SurfaceTier::Fill)
    }
}

impl Styled for Surface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Surface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Surface {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .surface(self.tier, cx)
            .refine_style(&self.style)
            .children(self.children)
    }
}

/// 图片卡片（胶片、相纸、照片条、边框样式）的选中描边：图片外 2 px 的一圈，和图片隔 1.5 px。
/// 描边占的位置用负外边距抵掉，选不选中图片都对齐原来的边线。
pub fn thumb_ring(selected: bool, color: Hsla) -> Div {
    div()
        .m(px(-3.5))
        .p(px(1.5))
        .border_2()
        .rounded(px(7.5))
        .border_color(if selected { color } else { color.opacity(0.0) })
}

/// 1 px 分隔线。
#[derive(IntoElement)]
pub struct Line {
    vertical: bool,
    length: Option<Pixels>,
}

impl Line {
    /// 水平分隔线，占满容器宽度。
    pub fn horizontal() -> Self {
        Self {
            vertical: false,
            length: None,
        }
    }

    /// 垂直分隔线，默认占满容器高度。
    pub fn vertical() -> Self {
        Self {
            vertical: true,
            length: None,
        }
    }

    /// 设定垂直分隔线的高度。
    pub fn height(mut self, h: Pixels) -> Self {
        self.length = Some(h);
        self
    }
}

impl RenderOnce for Line {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = div().flex_none().bg(StudioTokens::of(cx).line);
        if self.vertical {
            line.w(px(1.0)).map(|el| match self.length {
                Some(h) => el.h(h),
                None => el.h_full(),
            })
        } else {
            line.h(px(1.0)).w_full()
        }
    }
}
