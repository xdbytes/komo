//! 请求序号，以及一个结果还要不要显示（UX-02）。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// 请求序号：同一路请求里，后发的比先发的大。只能由 [`RequestClock::issue`] 发出。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seq(u64);

impl Seq {
    /// 序号的数值，给日志和基准测试用。
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// 一路请求的序号：外壳的界面线程发号，渲染线程查“有没有更新的请求”。克隆出来的共用同一个计数。
///
/// 每一路各用一个：预览一路，导出（M5）一路，这样拖动预览不会作废正在进行的导出。
#[derive(Clone, Debug, Default)]
pub struct RequestClock {
    latest: Arc<AtomicU64>,
}

impl RequestClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// 发一个新序号，比这一路之前发过的都大。
    pub fn issue(&self) -> Seq {
        Seq(self.latest.fetch_add(1, Ordering::AcqRel) + 1)
    }

    /// 这一路最近发出的序号；还没发过时是 `None`。
    pub fn latest(&self) -> Option<Seq> {
        match self.latest.load(Ordering::Acquire) {
            0 => None,
            n => Some(Seq(n)),
        }
    }

    /// 发出 `seq` 之后，这一路又发过新序号了吗。
    pub fn is_superseded(&self, seq: Seq) -> bool {
        self.latest.load(Ordering::Acquire) > seq.0
    }
}

/// 请求是拖动中发的，还是松手后补全的。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// 拖动中：拖滑块、拖窗口大小这类连续操作。渲染尺寸超过门槛时先出低分辨率（UX-01）。
    /// 结果只要比已显示的新就显示，哪怕已经有了更新的请求：渲染线程是先提交下一帧再取回上一帧，
    /// 要是“有更新的请求就丢”，连续拖动时一帧也显示不出来。
    Interactive,
    /// 松手后补全：按完整尺寸渲染。一有更新的请求，剩下的步不再提交，结果也不显示（UX-02）。
    Settled,
}

/// 外壳显示一个结果之前问它：这个结果还要不要显示（UX-02）。每一路一个，和那一路的
/// [`RequestClock`] 配对。
///
/// 规则（2026-11-22 定，见 `docs/architecture.md` 第 3 节）：
///
/// - 不比已显示的新（序号不大于已显示的）：不显示；
/// - 松手补全的结果，这一路又发过更新的请求：不显示；
/// - 其余都显示。拖动中的结果即使已经有了更新的请求也显示，保证拖动时每次刷新都有新图（UX-01）。
///
/// 越晚问越准：外壳应该在真正交给界面显示之前问（桌面是读回之后、交给界面线程之前）。
#[derive(Clone, Debug, Default)]
pub struct DisplayGate {
    shown: Option<Seq>,
}

impl DisplayGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// 序号为 `seq`、按 `phase` 发出的请求的结果要不要显示；要显示时记为已显示。
    pub fn admit(&mut self, seq: Seq, phase: Phase, clock: &RequestClock) -> bool {
        if self.shown.is_some_and(|shown| seq <= shown) {
            return false;
        }
        if phase == Phase::Settled && clock.is_superseded(seq) {
            return false;
        }
        self.shown = Some(seq);
        true
    }

    /// 已显示的最新序号。
    pub fn shown(&self) -> Option<Seq> {
        self.shown
    }
}
