//! 打开的照片：它是什么（文件名、尺寸、色彩空间从哪来）、它的编辑历史和参数附属文件。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::SharedString;
use spektrum_core::edit::{EditState, History};
use spektrum_core::pipeline::Size;

use crate::photo::exif::format_shooting_summary;
use crate::photo::{ColorSource, ExifData, Photo};
use crate::sidecar::{SaveError, Sidecar, Target};

/// 一张打开的照片和它的撤销历史（UX-03）。
///
/// 当前值是撤销历史的当前值，也就是“记下来的”参数；拖动滑块时的临时值不在这里，松手才
/// [`Document::commit`]，一次拖动算一步。
pub struct Document {
    path: PathBuf,
    name: SharedString,
    size: Size,
    is_8bit: bool,
    color_source: ColorSource,
    exif: Arc<ExifData>,
    /// 缓存的精炼拍摄参数摘要（如 `26mm · f/1.6 · 1/1200s · ISO 32`）。
    exif_summary: Option<SharedString>,
    /// 当前照片的负片曝光基准值（入片自动测光后即为测光值；用于已修改圆点与双击/全部复位基准）。
    baseline_exposure: f64,
    /// 用户是否已手动锁定彩色负片的印放介质（修订 D-34）：为 `false` 时切换彩色负片自动匹配推荐介质，
    /// 一旦手动点击任意相纸、电影正片或底片直扫则锁定，直至点击「全部复位」。
    paper_locked: bool,
    history: History,
    /// 参数附属文件（UX-07）；基准测试的合成照片没有。
    sidecar: Option<Sidecar>,
    /// 存不下来的提示已经给过了。
    save_failure_reported: bool,
}

impl Document {
    /// 刚打开的照片，从 `state` 开始，没有可撤销的步骤。`sidecar` 是已经读过的附属文件。
    pub fn new(
        photo: &Photo,
        state: EditState,
        sidecar: Option<Sidecar>,
        paper_locked: bool,
    ) -> Self {
        let name = photo
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| photo.path.display().to_string());
        let exif_summary = format_shooting_summary(&photo.exif).map(SharedString::from);
        Self {
            path: photo.path.clone(),
            name: name.into(),
            size: photo.size,
            is_8bit: photo.is_8bit,
            color_source: photo.color_source,
            exif: Arc::new(photo.exif.clone()),
            exif_summary,
            baseline_exposure: 0.0,
            paper_locked,
            history: History::new(state),
            sidecar,
            save_failure_reported: false,
        }
    }

    pub fn paper_locked(&self) -> bool {
        self.paper_locked
    }

    pub fn set_paper_locked(&mut self, locked: bool) {
        self.paper_locked = locked;
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_8bit(&self) -> bool {
        self.is_8bit
    }

    pub fn exif(&self) -> &Arc<ExifData> {
        &self.exif
    }

    pub fn exif_summary(&self) -> Option<&SharedString> {
        self.exif_summary.as_ref()
    }

    pub fn baseline_exposure(&self) -> f64 {
        self.baseline_exposure
    }

    pub fn set_baseline_exposure(&mut self, ev: f64) {
        self.baseline_exposure = ev;
    }

    /// 附属文件下次往哪写；没有附属文件时为 `None`。
    pub fn sidecar_target(&self) -> Option<Target> {
        self.sidecar.as_ref().map(Sidecar::target)
    }

    /// 把记下来的参数存进附属文件（没有附属文件、或者它读不了不能覆盖时什么也不做）。
    pub fn save(&mut self) -> Result<(), SaveError> {
        let state = self.history.current().clone();
        match &mut self.sidecar {
            Some(sidecar) => sidecar.save(&state).map(|_| ()),
            None => Ok(()),
        }
    }

    /// 记下“存不下来”已经提示过；第一次调用返回 `true`。
    pub fn mark_save_failure_reported(&mut self) -> bool {
        !std::mem::replace(&mut self.save_failure_reported, true)
    }

    /// 文件名，显示在窗口标题和工具栏上。
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn color_source(&self) -> ColorSource {
        self.color_source
    }

    /// 记下来的参数（撤销历史的当前值）。
    pub fn state(&self) -> &EditState {
        self.history.current()
    }

    /// 记一步；值没变时什么也不做，返回 `false`。
    pub fn commit(&mut self, state: EditState) -> bool {
        self.history.commit(state)
    }

    /// 替换刚打开照片时的初始状态（仅在尚未产生任何撤销步骤时生效，例如入片自动测光完成时）。
    pub fn replace_initial_state(&mut self, state: EditState) -> bool {
        if self.has_undo() {
            return false;
        }
        self.history = History::new(state);
        true
    }

    pub fn undo(&mut self) -> Option<&EditState> {
        self.history.undo()
    }

    pub fn redo(&mut self) -> Option<&EditState> {
        self.history.redo()
    }

    pub fn has_undo(&self) -> bool {
        self.history.undo_steps() > 0
    }

    pub fn has_redo(&self) -> bool {
        self.history.redo_steps() > 0
    }
}
