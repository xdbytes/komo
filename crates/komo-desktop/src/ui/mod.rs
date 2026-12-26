//! Komo 桌面端公用 UI 组件库（细线风格）。
//!
//! 所有面板、分隔线、按钮外框、滑块与直方图都从本模块取。

mod border_preview;
mod curve;
mod dialog;
mod histogram;
mod pane_header;
mod pill_switch;
mod section;
mod slider;
mod surface;

pub use border_preview::BorderStyleThumbnail;
pub use curve::{CurveEvent, ToneCurvePanel};
pub use dialog::{LabeledButtonExt, dialog_content, studio_dialog, studio_dialog_footer};
pub use histogram::{HistogramData, HistogramPanel};
pub use pane_header::PaneHeader;
pub use pill_switch::PillSwitch;
pub use section::PanelSection;
pub use slider::StudioSlider;
pub use surface::{Line, Surface, SurfaceStyleExt, SurfaceTier, thumb_ring};
