//! 打开的照片：它是什么（路径、尺寸、色彩空间从哪来），和它的编辑历史。

use std::path::{Path, PathBuf};

use gpui_kit::SharedString;
use spektrum_core::edit::{EditState, History};
use spektrum_core::pipeline::Size;

use crate::photo::{ColorSource, Photo};

/// 一张打开的照片和它的撤销历史（UX-03）。
///
/// 当前值是撤销历史的当前值，也就是“记下来的”参数；拖动滑块时的临时值不在这里，松手才
/// [`Document::commit`]，一次拖动算一步。
pub struct Document {
    path: PathBuf,
    name: SharedString,
    size: Size,
    color_source: ColorSource,
    history: History,
}

impl Document {
    /// 刚打开的照片，从 `state` 开始，没有可撤销的步骤。
    pub fn new(photo: &Photo, state: EditState) -> Self {
        let name = photo
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| photo.path.display().to_string());
        Self {
            path: photo.path.clone(),
            name: name.into(),
            size: photo.size,
            color_source: photo.color_source,
            history: History::new(state),
        }
    }

    #[allow(dead_code)] // 第 3 步（参数附属文件）用
    pub fn path(&self) -> &Path {
        &self.path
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
