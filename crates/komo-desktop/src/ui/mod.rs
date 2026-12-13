//! Komo 桌面端工业机械仪器基础 UI 组件库。
//!
//! 所有面板、CNC 凹槽、刻槽分隔线、实体按键、推子滑块与示波直方图均经由本模块构建。

mod border_preview;
mod curve;
mod histogram;
mod instrument;
mod pane_header;
mod pill_switch;
mod section;
mod slider;

pub use border_preview::BorderStyleThumbnail;
pub use curve::{CurveEvent, ToneCurvePanel};
pub use histogram::{HistogramData, HistogramPanel};
pub use instrument::{InstrumentDivider, InstrumentStyleExt, InstrumentSurface, InstrumentTier};
pub use pane_header::PaneHeader;
pub use pill_switch::PillSwitch;
pub use section::PanelSection;
pub use slider::StudioSlider;
