//! 渲染调度：每个请求带序号，过时的结果不显示（UX-02）；拖动中超过门槛先出低分辨率、
//! 松手补全（UX-01）；输入转换的输出按渲染尺寸缓存，拖动参数时不重跑；一次请求拆成几步提交，
//! 步与步之间检查有没有更新的请求。
//!
//! - [`RequestClock`]：一路请求的序号，外壳的界面线程发号、渲染线程查。预览、导出各一路。
//! - [`Phase`]：请求是拖动中发的，还是松手后补全的。两者的尺寸和“过时”规则不同。
//! - [`render_size`]：选渲染尺寸，门槛 [`INTERACTIVE_PIXEL_BUDGET`]。
//! - [`Scheduler`]：渲染线程持有。[`Scheduler::start`] 把请求拆成 [`Job`]，
//!   [`Scheduler::step`] 一次提交一步。
//! - [`DisplayGate`]：外壳显示前问它，这个结果还要不要显示。
//!
//! 引擎不开线程：线程归外壳管（桌面有渲染线程，iOS 以后自己安排），引擎只提供上面这些。
//! 做法和以后按图块渲染的打算见 `docs/architecture.md` 第 3 节。

mod request;
mod resolution;
mod scheduler;

pub use request::{DisplayGate, Phase, RequestClock, Seq};
pub use resolution::{
    INTERACTIVE_PIXEL_BUDGET, NEGATIVE_INTERACTIVE_PIXEL_BUDGET, RenderBudget, render_size,
};
pub use scheduler::{Job, Progress, RenderRegion, RenderRequest, Rendered, Scheduler, TiledTile};

#[cfg(test)]
mod tests;
