//! 选渲染尺寸：拖动中超过门槛先出低分辨率，松手补全（UX-01）。

use super::request::Phase;
use crate::pipeline::Size;

/// 拖动中一次最多渲染多少像素：2560 × 1600，就是预览基准测试用的视口，满足 60 Hz 硬底线，
/// 在 M1 Pro 上拖动印放参数命中负片缓存时可兼顾 120 Hz 高刷加分体验（D-16、D-35、D-40）。
pub const INTERACTIVE_PIXEL_BUDGET: u64 = 2560 * 1600;

/// 拖动负片参数（未命中负片缓存，需重跑乳剂散射 + 光晕 + DIR + 颗粒全链）时的交互像素门槛
/// （1536 × 960 ≈ 1.47 MP，0.6× 边长，松手立即补全至全分辨率，保障中低端显卡 60 Hz 流畅与
/// 高端高刷机型 120 Hz 加分体验，D-35、D-40、UX-01）。
pub const NEGATIVE_INTERACTIVE_PIXEL_BUDGET: u64 = 1536 * 960;

/// 交互拖动时的渲染像素预算（D-16、D-35、D-40）。
///
/// 桌面默认在满足 60 Hz 硬底线的基础上兼顾高端高刷机型的 120 Hz 加分体验；移动端（iOS / 鸿蒙 / 安卓）
/// 可按设备 GPU 档位或发热状态经 [`super::Scheduler::set_budget`] 动态调整。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderBudget {
    /// 常规交互拖动（如命中负片缓存的印放参数拖动）的像素上限。
    pub interactive: u64,
    /// 未命中负片缓存（需重算空间效果与颗粒）的交互拖动像素上限。
    pub negative_interactive: u64,
}

impl Default for RenderBudget {
    fn default() -> Self {
        Self {
            interactive: INTERACTIVE_PIXEL_BUDGET,
            negative_interactive: NEGATIVE_INTERACTIVE_PIXEL_BUDGET,
        }
    }
}

impl RenderBudget {
    /// 构造自定义像素预算。两个上限均不能为 0。
    pub const fn new(interactive: u64, negative_interactive: u64) -> Self {
        assert!(interactive > 0, "常规交互像素预算不能为 0");
        assert!(negative_interactive > 0, "负片交互像素预算不能为 0");
        Self {
            interactive,
            negative_interactive,
        }
    }
}

/// 这次渲染多大。
///
/// - `source`：原图尺寸。
/// - `display`：照片在屏幕上占的物理像素，由外壳按版面算，照片周围的空白不算。每边至少 1。
///
/// 先取 `display`，每个方向都不超过原图：输入转换只缩小不放大，照片显示得比原图大时由外壳放大。
/// 拖动中（[`Phase::Interactive`]）超过 [`INTERACTIVE_PIXEL_BUDGET`] 时，两个方向按同一比例缩小到
/// 门槛以内；松手补全（[`Phase::Settled`]）不缩小。
pub fn render_size(source: Size, display: Size, phase: Phase) -> Size {
    fit(source, display, phase, INTERACTIVE_PIXEL_BUDGET)
}

/// [`render_size`]，门槛由参数给出（测试用小门槛，免得在 GPU 上跑大图）。
pub(crate) fn fit(source: Size, display: Size, phase: Phase, budget: u64) -> Size {
    assert!(source.pixels() > 0, "原图尺寸不能为 0：{source:?}");
    assert!(display.pixels() > 0, "显示尺寸不能为 0：{display:?}");
    assert!(budget > 0, "像素门槛不能为 0");

    let full = Size::new(
        display.width.min(source.width),
        display.height.min(source.height),
    );
    if phase == Phase::Settled || full.pixels() <= budget {
        return full;
    }

    let scale = (budget as f64 / full.pixels() as f64).sqrt();
    // scale < 1，乘出来不会超过 u32；截断取整，每边至少 1。
    let mut width = ((f64::from(full.width) * scale) as u32).max(1);
    let mut height = ((f64::from(full.height) * scale) as u32).max(1);
    // 截断后一般已经在门槛以内；浮点舍入或者“每边至少 1”让它超出时，从长的一边减。
    while u64::from(width) * u64::from(height) > budget {
        if width >= height {
            width -= 1;
        } else {
            height -= 1;
        }
    }
    Size::new(width, height)
}
