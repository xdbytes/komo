//! 工业机械仪器基础组件（Industrial Mechanical Instrument Primitives）。
//!
//! 摒弃浮夸毛玻璃与厚重软投影，以实体机加工金属质感组织全部界面容器与分隔接缝：
//! - 通过 [`InstrumentTier`] 统一管理机身、面板、CNC 浅/深凹槽、实体按键、微铭牌与深炭观片框；
//! - 提供容器组件 [`InstrumentSurface`] 与链式样式扩展 [`InstrumentStyleExt::instrument_surface`]；
//! - 提供 [`InstrumentDivider`] 实现 CNC 刻槽双线分隔（`1 px` 暗刻缝 + `1 px` 亮底唇）。

use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, StyleRefinement, Styled,
    Window, div, px,
};

use crate::theme::StudioTokens;

/// 工业机械仪器表面的语义材质层级。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstrumentTier {
    /// 应用主机身底板（`chassisBg`）。
    Chassis,
    /// 工作区面板（胶片栏、观片舱外框、参数栏、底部照片条，`surfacePanel` + 极细外框 + 顶边微高光）。
    Panel,
    /// 面板顶部 36 px 页头与进度条。
    Header,
    /// 对话框内的实体机加工分组模块（`surfaceKey` + 顶边高光 + `1 px` 短影）。
    Section,
    /// 独立实体卡片（空状态欢迎卡、加载卡）。
    Card,
    /// CNC 浅凹槽（分段选择器底座、输入框底、缩略图槽，`surfaceRecessed` + 上暗下亮内倒角）。
    Recessed,
    /// CNC 深凹槽（直方图示波窗、滑块轨道，`surfaceRecessedDeep` + 上暗下亮内倒角）。
    RecessedDeep,
    /// 实体凸起机械按键 / 胶片卡片（`surfaceKey` + 顶边高光 + `1 px` 短影）。
    Keycap,
    /// 分段选择器选中态实体键块（`surfaceActive` + 加强边框 + 顶边高光 + `1 px` 短影）。
    KeycapActive,
    /// 凹槽等宽微型工艺铭牌（`C-41` / `E-6` / `B&W` / `CINE` / `SCAN` / 尺寸与版本号）。
    Badge,
    /// 深炭黑阳极氧化光学观片舱外框（`bezelBg`）。
    ViewingBezel,
}

impl InstrumentTier {
    #[cfg(test)]
    pub const ALL: [Self; 11] = [
        Self::Chassis,
        Self::Panel,
        Self::Header,
        Self::Section,
        Self::Card,
        Self::Recessed,
        Self::RecessedDeep,
        Self::Keycap,
        Self::KeycapActive,
        Self::Badge,
        Self::ViewingBezel,
    ];
}

/// 为任意实现了 [`Styled`] 的元素一键注入指定工业机械表面材质。
pub trait InstrumentStyleExt: Styled + Sized {
    /// 应用指定 [`InstrumentTier`] 的纯色哑光金属填充、极细外框、精密小圆角及顶边高光/短底影。
    fn instrument_surface(self, tier: InstrumentTier, cx: &App) -> Self {
        let material = StudioTokens::of(cx).instrument(tier);
        let mut el = self.bg(material.background);
        if let Some(edge) = material.edge {
            el = el.border(edge.width).border_color(edge.color);
        }
        if material.radius > px(0.0) {
            el = el.rounded(material.radius);
        }
        if !material.shadows.is_empty() {
            el = el.shadow(material.shadows);
        }
        el
    }
}

impl<T: Styled + Sized> InstrumentStyleExt for T {}

/// 工业机械表面容器基础组件。
#[derive(IntoElement)]
pub struct InstrumentSurface {
    tier: InstrumentTier,
    style: StyleRefinement,
    radius_override: Option<Pixels>,
    children: Vec<AnyElement>,
}

impl InstrumentSurface {
    pub fn new(tier: InstrumentTier) -> Self {
        Self {
            tier,
            style: StyleRefinement::default(),
            radius_override: None,
            children: Vec::new(),
        }
    }

    pub fn chassis() -> Self {
        Self::new(InstrumentTier::Chassis)
    }

    pub fn panel() -> Self {
        Self::new(InstrumentTier::Panel)
    }

    pub fn header() -> Self {
        Self::new(InstrumentTier::Header)
    }

    pub fn section() -> Self {
        Self::new(InstrumentTier::Section)
    }

    pub fn card() -> Self {
        Self::new(InstrumentTier::Card)
    }

    pub fn recessed() -> Self {
        Self::new(InstrumentTier::Recessed)
    }

    #[allow(dead_code)]
    pub fn recessed_deep() -> Self {
        Self::new(InstrumentTier::RecessedDeep)
    }

    #[allow(dead_code)]
    pub fn keycap() -> Self {
        Self::new(InstrumentTier::Keycap)
    }

    pub fn badge() -> Self {
        Self::new(InstrumentTier::Badge)
    }

    #[allow(dead_code)]
    pub fn viewing_bezel() -> Self {
        Self::new(InstrumentTier::ViewingBezel)
    }

    #[allow(dead_code)]
    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius_override = Some(radius);
        self
    }
}

impl Styled for InstrumentSurface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for InstrumentSurface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for InstrumentSurface {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let material = StudioTokens::of(cx).instrument(self.tier);
        let radius = self.radius_override.unwrap_or(material.radius);

        div()
            .bg(material.background)
            .when_some(material.edge, |el, edge| {
                el.border(edge.width).border_color(edge.color)
            })
            .when(radius > px(0.0), |el| el.rounded(radius))
            .when(!material.shadows.is_empty(), |el| {
                el.shadow(material.shadows)
            })
            .refine_style(&self.style)
            .children(self.children)
    }
}

/// CNC 刻槽双线分隔（`1 px` 暗刻缝紧贴 `1 px` 亮底唇，呈现金属面板铣削接缝）。
#[derive(IntoElement)]
pub struct InstrumentDivider {
    vertical: bool,
    length: Option<Pixels>,
}

impl InstrumentDivider {
    /// 水平 CNC 刻槽分隔线（占满容器宽度）。
    pub fn horizontal() -> Self {
        Self {
            vertical: false,
            length: None,
        }
    }

    /// 垂直 CNC 刻槽分隔线（可用于顶栏工具簇或横向面板接缝）。
    pub fn vertical() -> Self {
        Self {
            vertical: true,
            length: None,
        }
    }

    /// 显式设定垂直分隔线高度。
    pub fn height(mut self, h: Pixels) -> Self {
        self.length = Some(h);
        self
    }
}

impl RenderOnce for InstrumentDivider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        if self.vertical {
            div()
                .flex()
                .flex_row()
                .flex_none()
                .when_some(self.length, |el, h| el.h(h))
                .when(self.length.is_none(), |el| el.h_full())
                .w(px(2.0))
                .child(div().w(px(1.0)).h_full().bg(tokens.hairline_divider))
                .child(
                    div()
                        .w(px(1.0))
                        .h_full()
                        .bg(tokens.hairline_divider_highlight),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .h(px(2.0))
                .child(div().w_full().h(px(1.0)).bg(tokens.hairline_divider))
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .bg(tokens.hairline_divider_highlight),
                )
        }
    }
}
