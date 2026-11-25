//! 半透明毛玻璃基础组件（Frosted Glass Primitives）。
//!
//! 将「分层毛玻璃」确立为 Spektrum 桌面端的一等 UI 基础构件：
//! - 窗口底层借助平台硬件模糊（macOS `Blurred` / Windows 11 `MicaBackdrop`），零额外逐帧软件模糊开销；
//! - 上层通过 [`GlassTier`] 统一管理 8 个光学深度层级，每个层级从 [`StudioTokens::glass`] 解析：
//!   半透明中性填充、1 px 顶部 `inset` 镜面高光边、外投影；卡片不描灰边，只有深色浮卡留 0.5 px 亮边；
//! - 提供两种组合方式：
//!   1. 容器组件 [`GlassSurface`]（适用于静态或布局容器，如壳层、浮卡、页头、对话框分组卡、微徽标）；
//!   2. 样式扩展 [`GlassStyleExt::glass_surface`]（适用于带 `.id()`、`.on_click()`、`.hover()` 的可交互 `Div` / `Stateful<Div>`，
//!      如悬浮胶囊切换项、试条/胶片对比卡片）。
//! - 主浮卡的外投影由 [`PaneShadowLayer`] 统一画在所有浮卡下面，不会落到相邻浮卡或照片上。

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Corners, IntoElement, ParentElement, Pixels, RenderOnce,
    StyleRefinement, Styled, Window, canvas, div,
};

use crate::theme::StudioTokens;

/// 毛玻璃表面的语义光学层级。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlassTier {
    /// 窗口最外层磨砂壳层（透出桌面柔和光影并中和色偏）。
    Shell,
    /// 主工作区悬浮圆角浮卡（舞台浮卡、参数工坊浮卡）。
    Pane,
    /// 舞台浮卡 36 px 页头和导出条的玻璃条（左右两栏用没有底色的 `PaneHeader`）。
    Header,
    /// 设置、导出等对话框里的分组卡（轻量磨砂 + 细微顶部高光，无厚重外影）。
    /// 主窗口浮卡内不用它，改用平铺的 `PanelSection`，避免卡片套卡片。
    Section,
    /// 独立精致浮起卡片（空状态欢迎卡、试条与胶片对比印样卡、品牌徽章盒）。
    Card,
    /// 悬浮分段胶囊切换器的凹槽玻璃轨道。
    PillTrack,
    /// 分段胶囊切换器的当前激活浮起玻璃胶囊。
    PillActive,
    /// 像素尺寸、胶片编号、格式微标签等轻盈毛玻璃微徽标。
    Badge,
}

impl GlassTier {
    #[cfg(test)]
    pub const ALL: [Self; 8] = [
        Self::Shell,
        Self::Pane,
        Self::Header,
        Self::Section,
        Self::Card,
        Self::PillTrack,
        Self::PillActive,
        Self::Badge,
    ];
}

/// 为任意实现了 [`Styled`] 的元素（含 `Div` 与 `Stateful<Div>`）一键注入指定层级的毛玻璃光学材质。
///
/// 在需要 `.id()`、`.on_click()`、`.hover()` 或 `.tooltip()` 的可交互毛玻璃控件上使用此扩展，
/// 避免业务视图手写半透明底色、高光边或阴影。
pub trait GlassStyleExt: Styled + Sized {
    /// 应用指定 [`GlassTier`] 的背景、外沿细边、同心圆角与高光/托举阴影。
    fn glass_surface(self, tier: GlassTier, cx: &App) -> Self {
        let material = StudioTokens::of(cx).glass(tier);
        let mut el = self.bg(material.background);
        if let Some(edge) = material.edge {
            el = el.border(edge.width).border_color(edge.color);
        }
        if material.radius > gpui_kit::px(0.0) {
            el = el.rounded(material.radius);
        }
        if !material.shadows.is_empty() {
            el = el.shadow(material.shadows);
        }
        el
    }
}

impl<T: Styled + Sized> GlassStyleExt for T {}

/// 毛玻璃容器基础组件：默认采用垂直弹性布局或由调用方通过 `Styled` 自由覆写布局、圆角与间距。
#[derive(IntoElement)]
pub struct GlassSurface {
    tier: GlassTier,
    style: StyleRefinement,
    radius_override: Option<Pixels>,
    children: Vec<AnyElement>,
}

impl GlassSurface {
    pub fn new(tier: GlassTier) -> Self {
        Self {
            tier,
            style: StyleRefinement::default(),
            radius_override: None,
            children: Vec::new(),
        }
    }

    /// 窗口最外层磨砂壳层容器。
    pub fn shell() -> Self {
        Self::new(GlassTier::Shell)
    }

    /// 主工作区悬浮圆角浮卡容器。
    pub fn pane() -> Self {
        Self::new(GlassTier::Pane)
    }

    /// 浮卡顶部页头毛玻璃条。
    pub fn header() -> Self {
        Self::new(GlassTier::Header)
    }

    /// 对话框里的分组磨砂卡片。
    pub fn section() -> Self {
        Self::new(GlassTier::Section)
    }

    /// 独立浮起毛玻璃卡片（空状态、对话框英雄区等）。
    pub fn card() -> Self {
        Self::new(GlassTier::Card)
    }

    /// 胶囊切换器凹槽轨道（用于非交互纯包装场景）。
    pub fn pill_track() -> Self {
        Self::new(GlassTier::PillTrack)
    }

    /// 轻盈毛玻璃微徽标（尺寸、格式标签等）。
    pub fn badge() -> Self {
        Self::new(GlassTier::Badge)
    }

    /// 显式指定圆角，覆盖层级默认同心圆角。
    #[allow(dead_code)]
    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius_override = Some(radius);
        self
    }
}

impl Styled for GlassSurface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for GlassSurface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GlassSurface {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let material = StudioTokens::of(cx).glass(self.tier);
        let radius = self.radius_override.unwrap_or(material.radius);

        div()
            .bg(material.background)
            .when_some(material.edge, |el, edge| {
                el.border(edge.width).border_color(edge.color)
            })
            .when(radius > gpui_kit::px(0.0), |el| el.rounded(radius))
            .when(!material.shadows.is_empty(), |el| {
                el.shadow(material.shadows)
            })
            .refine_style(&self.style)
            .children(self.children)
    }
}

/// 主浮卡外投影的底层：先于所有浮卡画完它们的外投影。
///
/// 如果阴影写在各张浮卡上，后画的浮卡会把影子投到先画的浮卡和照片上。这里改成：浮卡的父容器用
/// [`Self::track`] 在 prepaint 阶段记下各张浮卡的位置，[`Self::element`] 放在浮卡之前，
/// 在 paint 阶段统一画。全窗口的 prepaint 都先于 paint，所以用的是当前帧的位置。
#[derive(Clone, Default)]
pub struct PaneShadowLayer(Rc<RefCell<Vec<Bounds<Pixels>>>>);

impl PaneShadowLayer {
    /// 给 `Div::on_children_prepainted`：把这个容器的每个子元素都当作一张主浮卡。
    pub fn track(&self) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let panes = self.0.clone();
        move |children, _, _| panes.borrow_mut().extend(children)
    }

    /// 铺满父容器（父容器要 `relative`）的阴影层，放在所有浮卡之前。
    pub fn element(&self, cx: &App) -> impl IntoElement + use<> {
        let tokens = StudioTokens::of(cx);
        let radii = Corners::all(tokens.pane_radius);
        let shadows = tokens.pane_shadows();
        let panes = self.0.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                for bounds in panes.take() {
                    window.paint_drop_shadows(bounds, radii, &shadows);
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
