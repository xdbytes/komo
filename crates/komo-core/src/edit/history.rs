//! 撤销和重做（UX-03）：编辑状态是一个值，撤销只是换回旧值，不限步数。

use super::EditState;

/// 一张照片的编辑历史：当前值，加上撤销栈和重做栈。
///
/// 什么时候算一步由外壳决定：拖动滑块时拿临时的值去渲染，松手时才 [`commit`](History::commit)，
/// 一次拖动只算一步。
///
/// 每一步存一份完整的 [`EditState`]。编辑状态只是几十个数和几个编号，不限步数也占不了多少内存。
#[derive(Clone, Debug)]
pub struct History {
    undo: Vec<EditState>,
    current: EditState,
    redo: Vec<EditState>,
}

impl History {
    /// 从 `initial` 开始，没有可撤销的步骤。打开照片时用读到的值（或默认值）新建一个。
    pub fn new(initial: EditState) -> Self {
        Self {
            undo: Vec::new(),
            current: initial,
            redo: Vec::new(),
        }
    }

    /// 当前的编辑状态。
    pub fn current(&self) -> &EditState {
        &self.current
    }

    /// 记一步：`state` 成为当前值，原来的值进撤销栈，重做栈清空。
    /// `state` 和当前值相同时什么也不做，返回 `false`。
    pub fn commit(&mut self, state: EditState) -> bool {
        if state == self.current {
            return false;
        }
        let previous = std::mem::replace(&mut self.current, state);
        self.undo.push(previous);
        self.redo.clear();
        true
    }

    /// 撤销一步，返回撤销后的当前值；没有可撤销的步骤时返回 `None`。
    pub fn undo(&mut self) -> Option<&EditState> {
        let previous = self.undo.pop()?;
        let undone = std::mem::replace(&mut self.current, previous);
        self.redo.push(undone);
        Some(&self.current)
    }

    /// 重做一步，返回重做后的当前值；没有可重做的步骤时返回 `None`。
    pub fn redo(&mut self) -> Option<&EditState> {
        let next = self.redo.pop()?;
        let undone = std::mem::replace(&mut self.current, next);
        self.undo.push(undone);
        Some(&self.current)
    }

    /// 能撤销几步。
    pub fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    /// 能重做几步。
    pub fn redo_steps(&self) -> usize {
        self.redo.len()
    }
}
