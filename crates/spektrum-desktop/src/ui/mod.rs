//! Spektrum 桌面端基础 UI 组件库。
//!
//! 后续所有新面板、浮层、卡片与交互条均优先复用本模块提供的基础原语，保持视觉材质与空间语法高度一致。

mod glass;
mod histogram;
mod pane_header;
mod pill_switch;
mod section;
mod slider;

pub use glass::{GlassStyleExt, GlassSurface, GlassTier, PaneShadowLayer};
pub use histogram::{HistogramData, HistogramPanel};
pub use pane_header::PaneHeader;
pub use pill_switch::PillSwitch;
pub use section::PanelSection;
pub use slider::StudioSlider;
