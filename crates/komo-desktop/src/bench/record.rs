//! 逐帧记录。所有时间都存成相对测试开始的纳秒数。
//!
//! 存储在测试开始时一次性分配并写满一遍（让页面常驻），测试期间不再分配，
//! 这样 phys_footprint 曲线反映的是预览链路本身。

use std::time::Instant;

use gpui_kit::{FrameTiming, PresentTiming};

use crate::preview::PaintedFrame;

/// 一帧新图第一次画进图集时的记录。
#[derive(Clone, Copy, Debug)]
pub struct PaintedRecord {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub requested: u64,
    pub submitted: u64,
    pub render_done: u64,
    pub mapped: u64,
    pub copied: u64,
    pub received: u64,
    pub upload_start: u64,
    pub upload_ns: u64,
    pub release_ns: u64,
}

/// GPUI 的一次 `Window::draw`。
#[derive(Clone, Copy, Debug)]
pub struct DrawRecord {
    pub draw_start: u64,
    pub draw_end: u64,
    pub request_layout_ns: u64,
    pub prepaint_ns: u64,
    pub paint_ns: u64,
}

/// GPUI 把一帧交给平台（Metal 编码、提交、present）。
#[derive(Clone, Copy, Debug)]
pub struct PresentRecord {
    pub start: u64,
    pub end: u64,
}

const FILL: u64 = u64::MAX;

impl PaintedRecord {
    const FILL: Self = Self {
        seq: FILL,
        width: u32::MAX,
        height: u32::MAX,
        requested: FILL,
        submitted: FILL,
        render_done: FILL,
        mapped: FILL,
        copied: FILL,
        received: FILL,
        upload_start: FILL,
        upload_ns: FILL,
        release_ns: FILL,
    };
}

impl DrawRecord {
    const FILL: Self = Self {
        draw_start: FILL,
        draw_end: FILL,
        request_layout_ns: FILL,
        prepaint_ns: FILL,
        paint_ns: FILL,
    };
}

impl PresentRecord {
    const FILL: Self = Self {
        start: FILL,
        end: FILL,
    };
}

pub struct Recorder {
    base: Instant,
    pub painted: Vec<PaintedRecord>,
    pub draws: Vec<DrawRecord>,
    pub presents: Vec<PresentRecord>,
    /// 存储满了以后丢掉的记录数。
    pub overflow: u64,
    /// 开始拖动的时刻（相对纳秒）。
    pub drag_start: Option<u64>,
}

/// 预先分配 `capacity` 条并写满一遍，再清空长度（容量和常驻页面都保留）。
fn prefilled<T: Copy>(capacity: usize, fill: T) -> Vec<T> {
    let mut values = vec![fill; capacity];
    values.clear();
    values
}

impl Recorder {
    pub fn with_capacity(base: Instant, capacity: usize) -> Self {
        Self {
            base,
            painted: prefilled(capacity, PaintedRecord::FILL),
            draws: prefilled(capacity, DrawRecord::FILL),
            presents: prefilled(capacity, PresentRecord::FILL),
            overflow: 0,
            drag_start: None,
        }
    }

    pub fn ns(&self, instant: Instant) -> u64 {
        instant.saturating_duration_since(self.base).as_nanos() as u64
    }

    pub fn mark_drag_start(&mut self, at: Instant) {
        self.drag_start = Some(self.ns(at));
    }

    fn push<T>(values: &mut Vec<T>, overflow: &mut u64, value: T) {
        if values.len() < values.capacity() {
            values.push(value);
        } else {
            *overflow += 1;
        }
    }

    pub fn push_painted(&mut self, frame: &PaintedFrame) {
        let record = PaintedRecord {
            seq: frame.seq,
            width: frame.size.0,
            height: frame.size.1,
            requested: self.ns(frame.times.requested),
            submitted: self.ns(frame.times.submitted),
            render_done: self.ns(frame.times.render_done),
            mapped: self.ns(frame.times.mapped),
            copied: self.ns(frame.times.copied),
            received: self.ns(frame.received),
            upload_start: self.ns(frame.upload_start),
            upload_ns: frame.upload.as_nanos() as u64,
            release_ns: frame.release.as_nanos() as u64,
        };
        Self::push(&mut self.painted, &mut self.overflow, record);
    }

    pub fn push_draw(&mut self, timing: &FrameTiming) {
        let record = DrawRecord {
            draw_start: self.ns(timing.draw_start),
            draw_end: self.ns(timing.draw_end),
            request_layout_ns: timing.phases.request_layout.as_nanos() as u64,
            prepaint_ns: timing.phases.prepaint.as_nanos() as u64,
            paint_ns: timing.phases.paint.as_nanos() as u64,
        };
        Self::push(&mut self.draws, &mut self.overflow, record);
    }

    pub fn push_present(&mut self, timing: &PresentTiming) {
        let record = PresentRecord {
            start: self.ns(timing.present_start),
            end: self.ns(timing.present_end),
        };
        Self::push(&mut self.presents, &mut self.overflow, record);
    }
}
