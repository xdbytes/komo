//! 渲染调度对象：渲染线程持有，按请求选尺寸、缓存输入转换、一步一步提交。

use super::request::{Phase, RequestClock, Seq};
use super::resolution::{
    INTERACTIVE_PIXEL_BUDGET, NEGATIVE_INTERACTIVE_PIXEL_BUDGET, RenderBudget, fit,
};
use crate::edit::EditState;
use crate::film::spatial;
use crate::input_transform::{self, InputTransform, SourceColorSpace};
use crate::pipeline::{
    ChainError, GlobalContext, Gpu, Pipeline, RenderGeometry, RenderParams, Size,
};

/// 输入转换的输出最多缓存几份：拖动中的尺寸和松手后的尺寸各一份。
const INPUT_CACHE_CAPACITY: usize = 2;

/// 光晕低分辨率输入最多缓存几份（按光晕网格尺寸；拖动中和松手后的网格几乎总是同一个，偶尔差一格）。
const HALATION_INPUT_CAPACITY: usize = 2;

/// 100% 视口的读取窗口长大时，每个方向按这个粒度取整（像素）。
const REGION_WINDOW_QUANTUM: u32 = 64;

/// 100% 视口的读取窗口比这次最少要的长出多少以内（每个方向，像素），就沿用上次的尺寸，不重建纹理。
/// 可见区域会抖 1 px（视口和照片的相对位置不是整数像素时，左右边各取整一次），照片拖出视口一部分时
/// 还会每帧缩小；有这段余量才不会每帧重建（每帧缩 8 px 时约 16 帧重建一次）。多算的像素最多是这么宽
/// 一条，2560×1600 视口最多多算约 12%。
const REGION_WINDOW_SLACK: u32 = 128;

/// 一个方向上最少要读多长：核心两侧各 `halo`，超出整幅的部分不要（贴边时整幅边缘就是边界，D-15）。
pub(super) fn min_window(core_len: u32, halo: u32, full: u32) -> u32 {
    (core_len + 2 * halo).min(full)
}

/// 一个方向上长 `window` 的读取窗口放在哪：尽量从 `core - halo` 起；贴边时整体往里移，不裁短。
///
/// 要求 `min_window(核心长, halo, full) <= window <= full`，这样窗口一定盖住核心两侧各 `halo`
/// （或者到整幅边缘）。多出来的边距只让核心离窗口边缘更远：各环节的结果只由整图坐标和 `halo` 以内的
/// 邻域决定（颗粒、光晕低频图、DIR 格子都按整图坐标对齐），所以核心像素和窗口怎么放无关，逐位相同；
/// 而窗口尺寸固定，流水线各环节的中间纹理就能一直复用。
pub(super) fn window_start(core: u32, halo: u32, full: u32, window: u32) -> u32 {
    debug_assert!(window <= full);
    core.saturating_sub(halo).min(full - window)
}

/// 100% 视口这一个方向的窗口长度：上次的 `previous` 够用、又没长出 [`REGION_WINDOW_SLACK`] 以上就沿用，
/// 否则按 [`REGION_WINDOW_QUANTUM`] 取整重选（不超过整幅）。
pub(super) fn region_window(core_len: u32, halo: u32, full: u32, previous: Option<u32>) -> u32 {
    let need = min_window(core_len, halo, full);
    match previous {
        Some(prev) if (need..=full).contains(&prev) && prev - need <= REGION_WINDOW_SLACK => prev,
        _ => need.next_multiple_of(REGION_WINDOW_QUANTUM).min(full),
    }
}

/// 100% 视口拖动中降分辨率的比例取 `1 / REGION_SCALE_STEPS` 的整数倍（往下取）：可见区域每帧抖 1 px、
/// 照片拖出视口一部分时，比例不跟着每帧变，中间纹理不用每帧重建，颗粒核也不用每帧重算。
const REGION_SCALE_STEPS: f64 = 20.0;

/// 100% 视口负片缓存不命中（平移、拖负片参数）时的预算是负片交互预算的几分之几：25/36，边长 5/6，默认
/// 1280×800。同样的像素，100% 视口每帧还要从满分辨率原图重做区域的输入转换、多算一圈 halo，比整幅拖负片
/// 贵约 1/4；按这个比例缩，每帧开销和整幅拖负片相当（M1 Pro 桌面上整幅拖负片稳 60 帧，100% 视口按 1536×960
/// 时约 50 帧，D-40 补充一）。
const REGION_NEGATIVE_BUDGET: (u64, u64) = (25, 36);

/// 100% 视口的交互预算按像素数留 1% 的余量：视口和照片的相对位置不是整数像素时，可见区域比视口多 1 px
/// （2561×1601 比 2560×1600 多 0.1%），不该因此多缩一档。
const REGION_BUDGET_TOLERANCE: f64 = 1.01;

/// `region` 缩到 `scale` 以后在不在预算 `budget` 以内（按 [`REGION_BUDGET_TOLERANCE`] 留余量）。
fn fits_budget(region: Size, scale: f64, budget: u64) -> bool {
    region.pixels() as f64 * scale * scale <= budget as f64 * REGION_BUDGET_TOLERANCE
}

/// 100% 视口拖动中的缩小比例：`region` 在 `budget` 以内是 1；否则取不超过 `√(budget / 像素数)` 的
/// 1/20 整数倍（2560×1600、2561×1601 对 1536×960 都是 0.6，对 1280×800 都是 0.5），最小 1/20。
pub(super) fn region_scale(region: Size, budget: u64) -> f64 {
    if fits_budget(region, 1.0, budget) {
        return 1.0;
    }
    let exact = (budget as f64 * REGION_BUDGET_TOLERANCE / region.pixels() as f64).sqrt();
    ((exact * REGION_SCALE_STEPS + 1e-9).floor() / REGION_SCALE_STEPS).max(1.0 / REGION_SCALE_STEPS)
}

/// 拖动中这一帧的缩小比例，`previous` 是这次拖动上一帧（或上一次拖动）降分辨率时用的比例。
///
/// 可见区域还超预算、上次的比例缩出来又还在预算以内，就沿用上次的：照片拖出视口一部分时可见区域每帧
/// 都在缩，比例不跟着变，整幅尺寸、颗粒的像素尺度和中间纹理就都不用变。可见区域缩到预算以内才回到满分辨率，
/// 长大到上次的比例装不下才重选。
pub(super) fn sticky_region_scale(region: Size, budget: u64, previous: Option<f64>) -> f64 {
    let target = region_scale(region, budget);
    match previous {
        Some(prev) if target < 1.0 && prev < 1.0 && fits_budget(region, prev, budget) => prev,
        _ => target,
    }
}

/// 整幅 `full` 按 `scale` 缩小后的尺寸：每边乘 `scale` 四舍五入。
///
/// 全图光晕低频图的尺寸只看宽高比（[`spatial::halation_size`]），取整让它和满分辨率的差一格时，宽或高
/// 挪 1 px 对齐：拖动中和松手后用同一张低频图，来回切换时不用重算（重算要把整幅原图缩一遍）。
pub(super) fn scaled_full_size(full: Size, scale: f64) -> Size {
    let w = ((f64::from(full.width) * scale).round() as u32).clamp(1, full.width);
    let h = ((f64::from(full.height) * scale).round() as u32).clamp(1, full.height);
    let target = spatial::halation_size(full);
    [(0, 0), (0, 1), (0, -1), (1, 0), (-1, 0)]
        .into_iter()
        .map(|(dw, dh): (i64, i64)| {
            Size::new(
                (i64::from(w) + dw).clamp(1, i64::from(full.width)) as u32,
                (i64::from(h) + dh).clamp(1, i64::from(full.height)) as u32,
            )
        })
        .find(|size| spatial::halation_size(*size) == target)
        .unwrap_or(Size::new(w, h))
}

/// 整幅 `full` 里的 `region` 换到缩小后的整幅 `scaled` 上：盖住它的整数像素区域。
///
/// 输入转换按面积平均缩小，缩小后的像素 `x` 盖住原来的 `[x·F/S, (x+1)·F/S)`（输入转换规格第 3.2 节），
/// 所以起点向下取整、尺寸取 `⌈长 · S / F⌉ + 1`：尺寸只由 `region` 的尺寸定，平移时不跟着起点的小数部分
/// 抖动；贴边时整体往里移。外壳按 [`RenderGeometry::source_rect`] 落位，多出来的那一点画在视口外。
pub(super) fn scaled_region(region: RenderRegion, full: Size, scaled: Size) -> RenderRegion {
    let axis = |origin: u32, len: u32, full: u32, scaled: u32| {
        let size =
            ((u64::from(len) * u64::from(scaled)).div_ceil(u64::from(full)) as u32 + 1).min(scaled);
        let start = (u64::from(origin) * u64::from(scaled) / u64::from(full)) as u32;
        (start.min(scaled - size), size)
    };
    let (x, w) = axis(
        region.origin[0],
        region.size.width,
        full.width,
        scaled.width,
    );
    let (y, h) = axis(
        region.origin[1],
        region.size.height,
        full.height,
        scaled.height,
    );
    RenderRegion {
        origin: [x, y],
        size: Size::new(w, h),
    }
}

/// 取一张 `size` 大的纹理：`current` 尺寸对就用它；不对就看备用的那张，换下来的 `current` 留作备用，
/// 两张都不对才新建。拖动中降分辨率和松手补全两种尺寸来回换时不用重建（D-40 补充一）。
fn sized_texture(
    current: Option<wgpu::Texture>,
    spare: &mut Option<wgpu::Texture>,
    size: Size,
    create: impl FnOnce() -> wgpu::Texture,
) -> wgpu::Texture {
    let fits = |t: &wgpu::Texture| (t.width(), t.height()) == (size.width, size.height);
    match current {
        Some(texture) if fits(&texture) => texture,
        current => {
            let reused = spare.take().filter(fits);
            if current.is_some() {
                *spare = current;
            }
            reused.unwrap_or_else(create)
        }
    }
}

/// 局部渲染区域（100% 视口预览或分块导出）：在整幅目标尺寸 `full_size` 内的有效区域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderRegion {
    /// 左上角在整幅图中的全局像素坐标。
    pub origin: [u32; 2],
    /// 有效区域尺寸（宽高均 ≥ 1）。
    pub size: Size,
}

/// 分块渲染产出的单个有效图块（D-15）。
#[derive(Clone, Debug)]
pub struct TiledTile {
    /// 该图块有效核心在整幅图中的左上角坐标。
    pub origin: [u32; 2],
    /// 该图块有效核心的尺寸（右边缘、底边缘块可小于标称块尺寸）。
    pub core_size: Size,
    /// 有效核心在 `texture` 中的起点偏移（剔除单侧 halo 边界）。
    pub core_offset: [u32; 2],
    /// 流水线输出纹理：读取窗口那么大（每块相同：标称块大小两侧各加 `halo`，不超过整幅；边上的块
    /// 窗口整体往里移），在下次渲染前有效。
    pub texture: wgpu::Texture,
    /// 写这张纹理的 GPU 提交序号。
    pub submission: wgpu::SubmissionIndex,
}

/// 一次渲染请求。
#[derive(Clone, Debug)]
pub struct RenderRequest {
    /// 这一路的 [`RequestClock`] 发的序号。
    pub seq: Seq,
    pub phase: Phase,
    /// 这次渲染用的编辑状态（拖动中是还没 `commit` 的临时值）。
    pub state: EditState,
    /// 照片在屏幕上占的物理像素，由外壳按版面算（见 [`super::render_size`]）。每边至少 1。
    pub display: Size,
}

/// 一次请求拆成的工作：由 [`Scheduler::start`] 建，交给 [`Scheduler::step`] 一步一步提交。
///
/// 现在最多两步：① 输入转换（缓存里没有这个尺寸时才有这一步）② 后面的流水线。以后按图块渲染
/// （M4 的 100% 图块、M5 的全分辨率出图）时，每块是一步，接口不变（`docs/architecture.md` 第 3 节）。
#[derive(Debug)]
pub struct Job {
    seq: Seq,
    phase: Phase,
    state: EditState,
    geometry: RenderGeometry,
    /// 建这个 Job 时照片的代号；照片换了，Job 就作废。
    photo: u64,
    next: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Input,
    Pipeline,
    Finished,
}

impl Job {
    pub fn seq(&self) -> Seq {
        self.seq
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 这次渲染的几何：`source` 是原图尺寸，`size` 是选好的渲染尺寸。
    pub fn geometry(&self) -> RenderGeometry {
        self.geometry
    }

    /// 已经做完或放弃了。
    pub fn is_finished(&self) -> bool {
        self.next == Step::Finished
    }
}

/// [`Scheduler::step`] 做了什么。
#[derive(Debug)]
pub enum Progress {
    /// 提交了一步，后面还有。
    Submitted,
    /// 最后一步提交了。
    Done(Rendered),
    /// 什么也没提交，剩下的步也不做了：这是松手补全的请求，这一路又发过更新的请求；
    /// 或者照片已经换了。之前提交的步照常在 GPU 上跑完（wgpu 打断不了），结果不用。
    Abandoned,
}

/// 一次渲染的结果。
#[derive(Clone, Debug)]
pub struct Rendered {
    pub seq: Seq,
    pub phase: Phase,
    pub geometry: RenderGeometry,
    /// 流水线最后一个环节的输出，`geometry.output_size()` 那么大（整幅渲染是 `geometry.size`，
    /// [`Scheduler::render_region`] 是 `geometry.tile_size`）。
    ///
    /// 尺寸不变时流水线每次写的是同一张纹理，所以内容只保证到下一次 [`Scheduler::step`] 之前：
    /// 外壳要在那之前把读回或上屏的命令提交上去（同一个队列按提交顺序执行，后面的渲染不会抢先覆盖）。
    pub texture: wgpu::Texture,
    /// 写这张纹理的那次提交，外壳可以等它。
    pub submission: wgpu::SubmissionIndex,
}

/// 渲染调度（UX-01、UX-02），渲染线程持有，用外壳的 wgpu 设备。
///
/// - 换照片：[`Scheduler::set_photo`]。
/// - 渲染：[`Scheduler::start`] 把请求拆成 [`Job`]，[`Scheduler::step`] 一次提交一步，每步之前
///   检查这一路有没有更新的请求；或者用 [`Scheduler::render`] 一口气做完。
/// - 输入转换不读编辑状态，它的输出按渲染尺寸缓存（最多两份：拖动中的和松手后的），拖动参数时
///   不重跑，只在换照片、渲染尺寸变了时重跑（输入转换规格第 2 节）。
/// - 显示前用 [`super::DisplayGate`] 判断结果还要不要显示。
pub struct Scheduler {
    /// 输入转换后面的环节（曝光、显示编码……）。
    pipeline: Pipeline,
    /// 输入转换，第一次 `set_photo` 时创建。
    input: Option<InputTransform>,
    photo: Option<wgpu::Texture>,
    /// 照片代号：每次 `set_photo` 加一。
    photo_generation: u64,
    cache: InputCache,
    /// 局部/分块渲染的输入转换单槽缓存：`(full_size, ext_origin, ext_size, tex)`，
    /// 100% 视口下拖曝光/印放参数时不重跑输入转换。
    region_input: Option<(Size, [u32; 2], Size, wgpu::Texture)>,
    /// 上一次 100% 视口的读取窗口：`(full_size, 窗口尺寸)`。只由 `render_region` 记，分块出图的窗口不算。
    region_window: Option<(Size, Size)>,
    /// 100% 视口拖动中上一次降分辨率用的比例：`(full_size, 比例)`（见 [`sticky_region_scale`]）。
    region_scale: Option<(Size, f64)>,
    /// 换尺寸时换下来的输入纹理，留着备用（拖动中降分辨率和松手补全两种尺寸来回换，D-40 补充一）。
    region_input_spare: Option<wgpu::Texture>,
    /// 100% 视口裁剪后的干净输出纹理（按 `region.size` 复用）。
    region_output: Option<wgpu::Texture>,
    /// 换尺寸时换下来的裁剪输出纹理，留着备用。
    region_output_spare: Option<wgpu::Texture>,
    /// 光晕低分辨率输入（复用 `InputTransform::transform` 面积平均到 ≤ 512 px）：每张照片按光晕网格尺寸算一次，
    /// 整幅、100% 视口、降分辨率拖动与分块出图共用，随换照片与 `release_caches` 清空（D-43）。
    hal_inputs: Vec<HalationInputEntry>,
    /// 光晕低分辨率输入的代号，每建一份加一（交给负片环节作光晕图的缓存键）。
    hal_input_counter: u64,
    /// 拖动中的常规像素门槛，正常就是 [`INTERACTIVE_PIXEL_BUDGET`]；测试或移动端按需调整。
    pub(super) budget: u64,
    /// 拖动中未命中负片缓存时的像素门槛，默认 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`]。
    negative_budget: u64,
    #[cfg(test)]
    hal_input_builds: usize,
}

impl Scheduler {
    /// `pipeline` 是输入转换后面的环节，第一个环节要接受输入转换的输出格式（`rgba32float`），
    /// 接不上时报错。
    pub fn new(pipeline: Pipeline) -> Result<Self, ChainError> {
        pipeline.check_follows("input-transform", input_transform::OUTPUT_FORMAT)?;
        Ok(Self {
            pipeline,
            input: None,
            photo: None,
            photo_generation: 0,
            cache: InputCache::default(),
            region_input: None,
            region_window: None,
            region_scale: None,
            region_input_spare: None,
            region_output: None,
            region_output_spare: None,
            hal_inputs: Vec::new(),
            hal_input_counter: 0,
            budget: INTERACTIVE_PIXEL_BUDGET,
            negative_budget: NEGATIVE_INTERACTIVE_PIXEL_BUDGET,
            #[cfg(test)]
            hal_input_builds: 0,
        })
    }

    /// 当前的交互拖动像素预算。
    pub fn budget(&self) -> RenderBudget {
        RenderBudget {
            interactive: self.budget,
            negative_interactive: self.negative_budget,
        }
    }

    /// 设置交互拖动像素预算（供移动端按设备 GPU 档位或发热状态动态分档）。
    pub fn set_budget(&mut self, budget: RenderBudget) {
        assert!(budget.interactive > 0, "常规交互像素预算不能为 0");
        assert!(budget.negative_interactive > 0, "负片交互像素预算不能为 0");
        self.budget = budget.interactive;
        self.negative_budget = budget.negative_interactive;
    }

    /// 主动释放中间缓存与流水线输出纹理（保留当前原图纹理与照片代号，供移动端退后台或内存告警调用）。
    ///
    /// 下次渲染会自动按需重建输入转换、光晕输入、负片缓存与光晕图，渲染结果不变。
    pub fn release_caches(&mut self) {
        self.cache.clear();
        self.region_input = None;
        self.region_window = None;
        self.region_scale = None;
        self.region_input_spare = None;
        self.region_output = None;
        self.region_output_spare = None;
        self.hal_inputs.clear();
        self.pipeline.release_resources();
    }

    /// 换照片。`texture` 是外壳上传好的原图，格式是 [`input_transform::INPUT_FORMAT`]，
    /// 用途要有 `TEXTURE_BINDING`；`color_space` 是它的色彩空间说明。
    ///
    /// 清空输入转换的缓存；之前 `start` 的 Job 都作废（`step` 返回 [`Progress::Abandoned`]）。
    pub fn set_photo(
        &mut self,
        gpu: Gpu<'_>,
        texture: wgpu::Texture,
        color_space: &SourceColorSpace,
    ) {
        assert!(
            input_transform::INPUT_FORMATS.contains(&texture.format()),
            "原图要用 {:?}，实际是 {:?}",
            input_transform::INPUT_FORMATS,
            texture.format()
        );
        assert!(
            texture
                .usage()
                .contains(wgpu::TextureUsages::TEXTURE_BINDING),
            "原图纹理要有 TEXTURE_BINDING 用途"
        );
        match &mut self.input {
            Some(input) => input.set_color_space(gpu.queue, color_space),
            None => self.input = Some(InputTransform::new(gpu.device, color_space)),
        }
        self.photo = Some(texture);
        self.photo_generation += 1;
        self.cache.clear();
        self.region_input = None;
        self.region_window = None;
        self.region_scale = None;
        self.region_input_spare = None;
        self.region_output = None;
        self.region_output_spare = None;
        self.hal_inputs.clear();
        self.pipeline.clear_caches();
    }

    /// 现在这张照片的尺寸；还没有照片时是 `None`。
    pub fn photo_size(&self) -> Option<Size> {
        self.photo
            .as_ref()
            .map(|texture| Size::new(texture.width(), texture.height()))
    }

    /// 开始一个请求：选渲染尺寸，拆成几步。还没有照片时返回 `None`。
    ///
    /// D-35 / D-40（60 Hz 硬底线，兼顾高端机 120 Hz 加分体验）：若流水线含负片前缀缓存且本次拖动未命中负片缓存，
    /// 拖动中按 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`]（1536×960）渲染，松手立即补全至全分辨率；
    /// 拖动印放参数命中负片缓存时保持全分辨率 [`INTERACTIVE_PIXEL_BUDGET`]（2560×1600）。
    pub fn start(&self, request: RenderRequest) -> Option<Job> {
        let source = self.photo_size()?;
        let mut size = fit(source, request.display, request.phase, self.budget);
        if request.phase == Phase::Interactive
            && self.pipeline.has_cached_stage()
            && !self.pipeline.would_hit_cache(size, &request.state)
        {
            let neg_budget = self.budget.min(self.negative_budget);
            size = fit(source, request.display, Phase::Interactive, neg_budget);
        }
        Some(Job {
            seq: request.seq,
            phase: request.phase,
            state: request.state,
            geometry: RenderGeometry::full(source, size),
            photo: self.photo_generation,
            next: if self.cache.contains(size) {
                Step::Pipeline
            } else {
                Step::Input
            },
        })
    }

    /// 提交 `job` 的下一步。提交之前先检查：照片换了，或者这是松手补全的请求而 `clock` 这一路
    /// 又发过更新的请求，就什么也不提交，返回 [`Progress::Abandoned`]。拖动中的请求不放弃，
    /// 理由见 [`Phase::Interactive`]。
    ///
    /// `job` 已经做完或放弃了还调用会 panic。
    pub fn step(&mut self, gpu: Gpu<'_>, job: &mut Job, clock: &RequestClock) -> Progress {
        assert!(!job.is_finished(), "这个 Job 已经做完或放弃了");
        let stale = job.photo != self.photo_generation
            || (job.phase == Phase::Settled && clock.is_superseded(job.seq));
        if stale {
            job.next = Step::Finished;
            return Progress::Abandoned;
        }

        let photo = self.photo.as_ref().expect("照片代号对得上，照片一定在");
        let input = self.input.as_ref().expect("有照片就有输入转换");
        let size = job.geometry.size;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule"),
            });

        // 缓存可能在 start 之后被别的 Job 填上或挤掉了，以现在为准。
        let cached = match self.cache.get(size) {
            Some(cached) => cached.clone(),
            None => {
                input.reset_region(gpu.queue);
                let output = self.cache.insert(gpu.device, size).clone();
                input.transform(gpu.device, &mut encoder, photo, &output);
                // 光晕低分辨率输入和第一次输入转换一起算（复用同一套面积平均，D-43）。
                self.ensure_halation_input(gpu, &mut encoder, size);
                if job.next == Step::Input {
                    // 输入转换单独一步：它可能要读几百 MB 的原图，提交后先看看有没有新请求。
                    gpu.queue.submit([encoder.finish()]);
                    job.next = Step::Pipeline;
                    return Progress::Submitted;
                }
                output
            }
        };

        // 整幅、100% 视口、分块都经 prepare_global 拿同一份光晕输入和光晕图（D-43）。
        self.prepare_global_context(gpu, &mut encoder, &job.state, size);
        let params = RenderParams {
            state: &job.state,
            geometry: job.geometry,
        };
        let texture = self
            .pipeline
            .record(gpu, &params, &mut encoder, &cached)
            .clone();
        let submission = gpu.queue.submit([encoder.finish()]);
        job.next = Step::Finished;
        Progress::Done(Rendered {
            seq: job.seq,
            phase: job.phase,
            geometry: job.geometry,
            texture,
            submission,
        })
    }

    /// 整幅 `full_size` 的光晕网格上的面积平均线性 Rec.2020 输入：缓存里有就用，没有就复用
    /// [`InputTransform::transform`] 记进 `encoder` 新建一份。返回它在缓存里的位置。
    fn ensure_halation_input(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        full_size: Size,
    ) -> usize {
        let grid = spatial::halation_size(full_size);
        if let Some(index) = self.hal_inputs.iter().position(|e| e.size == grid) {
            return index;
        }
        let photo = self.photo.as_ref().expect("已检查照片存在");
        let input = self.input.as_ref().expect("有照片就有输入转换");
        let texture = InputTransform::create_output(gpu.device, grid);
        input.reset_region(gpu.queue);
        input.transform(gpu.device, encoder, photo, &texture);
        if self.hal_inputs.len() == HALATION_INPUT_CAPACITY {
            self.hal_inputs.remove(0);
        }
        self.hal_input_counter += 1;
        self.hal_inputs.push(HalationInputEntry {
            size: grid,
            texture,
            id: self.hal_input_counter,
        });
        #[cfg(test)]
        {
            self.hal_input_builds += 1;
        }
        self.hal_inputs.len() - 1
    }

    /// 把全图上下文（光晕低分辨率输入）交给流水线预计算（[`Pipeline::prepare_global`]），命令记进 `encoder`。
    fn prepare_global_context(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        full_size: Size,
    ) {
        let index = self.ensure_halation_input(gpu, encoder, full_size);
        let entry = &self.hal_inputs[index];
        let context = GlobalContext {
            halation_input: &entry.texture,
            halation_id: entry.id,
        };
        self.pipeline.prepare_global(gpu, encoder, state, &context);
    }

    /// 同 [`Self::prepare_global_context`]，单独提交一次（100% 视口与分块出图在各自的循环之前调用）。
    fn ensure_global_context(&mut self, gpu: Gpu<'_>, state: &EditState, full_size: Size) {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-global"),
            });
        self.prepare_global_context(gpu, &mut encoder, state, full_size);
        gpu.queue.submit([encoder.finish()]);
    }

    /// 渲染整幅尺寸 `full_size` 内的局部区域 `region`（供桌面 100% 缩放视口预览使用，UX-06）。
    ///
    /// 自动按流水线所需 `halo` 扩展读取区、复用全图光晕低频图、并在 GPU 端裁剪回有效区域返回。
    /// 读取窗口的尺寸不随贴边变（贴边时整体往里移），上次的够用就沿用，流水线的中间纹理不用每帧重建。
    ///
    /// 拖动中（[`Phase::Interactive`]：平移、缩放、拖滑块）`region` 超过交互像素预算时降分辨率（D-40
    /// 补充一）：负片缓存命中（只拖印放参数）时预算是 [`INTERACTIVE_PIXEL_BUDGET`]，和整幅拖动一样；不命中
    /// （平移每帧都不命中）时是 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`] 的 25/36（默认 1280×800，见
    /// `REGION_NEGATIVE_BUDGET`）；按比例把整幅缩小（比例取 1/20 的整数倍），渲染盖住 `region` 的那一块，
    /// 外壳放大显示。降分辨率的结果和同样缩小的整幅分块渲染逐位相同。松手补全
    /// （[`Phase::Settled`]）照旧满分辨率。
    ///
    /// 返回的 [`Rendered::geometry`] 说明实际画的是什么：`size` 是这次的整幅尺寸（降分辨率时比 `full_size`
    /// 小），`tile_origin`、`tile_size` 是输出纹理在其中的位置；[`RenderGeometry::source_rect`] 换算成原图像素，
    /// 外壳按它落位。
    #[allow(clippy::too_many_arguments)]
    pub fn render_region(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        full_size: Size,
        region: RenderRegion,
        clock: &RequestClock,
    ) -> Option<Rendered> {
        let source = self.photo_size()?;
        if phase == Phase::Settled && clock.is_superseded(seq) {
            return None;
        }
        assert!(
            region.size.pixels() > 0
                && region.origin[0] + region.size.width <= full_size.width
                && region.origin[1] + region.size.height <= full_size.height,
            "局部区域 {region:?} 超出整幅尺寸 {full_size:?}"
        );
        let (full_size, region) = match phase {
            Phase::Interactive => self.interactive_region(source, state, full_size, region),
            Phase::Settled => (full_size, region),
        };
        self.ensure_global_context(gpu, state, full_size);

        let halo = self.region_halo(source, state, full_size);
        let (ext_origin, ext_size) = self.read_window(full_size, region, halo);
        let core_offset = [
            region.origin[0] - ext_origin[0],
            region.origin[1] - ext_origin[1],
        ];
        self.region_window = Some((full_size, ext_size));

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-region"),
            });
        let hit_region_input = self.region_input.as_ref().is_some_and(|(fs, org, sz, _)| {
            *fs == full_size && *org == ext_origin && *sz == ext_size
        });
        if !hit_region_input {
            let photo = self.photo.as_ref().expect("已检查照片存在");
            let input = self.input.as_ref().expect("有照片就有输入转换");
            let tex = sized_texture(
                self.region_input.take().map(|(_, _, _, t)| t),
                &mut self.region_input_spare,
                ext_size,
                || InputTransform::create_output(gpu.device, ext_size),
            );
            input.transform_region(gpu, &mut encoder, photo, &tex, full_size, ext_origin);
            self.region_input = Some((full_size, ext_origin, ext_size, tex));
        }
        let tile_in = &self.region_input.as_ref().expect("刚刚建好").3;
        let tile_geom = RenderGeometry {
            source,
            size: full_size,
            tile_origin: ext_origin,
            tile_size: Some(ext_size),
        };
        let params = RenderParams {
            state,
            geometry: tile_geom,
        };
        let raw_out = self
            .pipeline
            .record(gpu, &params, &mut encoder, tile_in)
            .clone();

        // 裁剪出有效核心到 `region.size` 纹理，便于外壳统一按整帧尺寸读回与显示。
        let out_format = self.pipeline.output_format();
        let cropped = sized_texture(
            self.region_output.take(),
            &mut self.region_output_spare,
            region.size,
            || {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("schedule-region-output"),
                    size: wgpu::Extent3d {
                        width: region.size.width,
                        height: region.size.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: out_format,
                    usage: wgpu::TextureUsages::COPY_DST
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            },
        );
        self.region_output = Some(cropped.clone());
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &raw_out,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: core_offset[0],
                    y: core_offset[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &cropped,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: region.size.width,
                height: region.size.height,
                depth_or_array_layers: 1,
            },
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: RenderGeometry {
                source,
                size: full_size,
                tile_origin: region.origin,
                tile_size: Some(region.size),
            },
            texture: cropped,
            submission,
        })
    }

    /// 整幅按 `full_size` 渲染时流水线要的单侧边距。
    fn region_halo(&self, source: Size, state: &EditState, full_size: Size) -> u32 {
        self.pipeline.total_halo(&RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
        })
    }

    /// 100% 视口的读取窗口 `(起点, 尺寸)`：每个方向沿用上次的尺寸（够用时，见 [`region_window`]），贴边时
    /// 整体往里移（见 [`window_start`]）。
    fn read_window(&self, full_size: Size, region: RenderRegion, halo: u32) -> ([u32; 2], Size) {
        let previous = self
            .region_window
            .filter(|(fs, _)| *fs == full_size)
            .map(|(_, window)| window);
        let size = Size::new(
            region_window(
                region.size.width,
                halo,
                full_size.width,
                previous.map(|s| s.width),
            ),
            region_window(
                region.size.height,
                halo,
                full_size.height,
                previous.map(|s| s.height),
            ),
        );
        let origin = [
            window_start(region.origin[0], halo, full_size.width, size.width),
            window_start(region.origin[1], halo, full_size.height, size.height),
        ];
        (origin, size)
    }

    /// 拖动中的 100% 视口这一帧按多大的整幅渲染（D-40 补充一）：负片缓存命中用常规预算，不命中用负片预算的
    /// 25/36；`region` 在预算以内就照旧，否则缩小整幅，返回 `(缩小后的整幅, 盖住 region 的区域)`。
    fn interactive_region(
        &mut self,
        source: Size,
        state: &EditState,
        full_size: Size,
        region: RenderRegion,
    ) -> (Size, RenderRegion) {
        let mut budget = self.budget;
        if self.pipeline.has_cached_stage() {
            let halo = self.region_halo(source, state, full_size);
            let (origin, size) = self.read_window(full_size, region, halo);
            if !self
                .pipeline
                .would_hit_cache_at(size, full_size, origin, state)
            {
                let (num, den) = REGION_NEGATIVE_BUDGET;
                budget = budget.min(self.negative_budget * num / den);
            }
        }
        let previous = self
            .region_scale
            .filter(|(fs, _)| *fs == full_size)
            .map(|(_, scale)| scale);
        let scale = sticky_region_scale(region.size, budget, previous);
        if scale >= 1.0 {
            return (full_size, region);
        }
        self.region_scale = Some((full_size, scale));
        let scaled = scaled_full_size(full_size, scale);
        (scaled, scaled_region(region, full_size, scaled))
    }

    /// 全管线按图块渲染整幅图（D-15，供 4500 万像素出图与 PERF-03 验证）。
    ///
    /// 循环前经 prepare_global 准备一次全图光晕图（和整幅预览、100% 视口共用同一份光晕低分辨率输入）；逐块按 `halo` 扩展后跑完输入转换与整条流水线，每块交由
    /// `on_tile` 读回/拼接，块间检查 `clock.is_superseded(seq)` 支持取消。返回是否全部完成。
    #[allow(clippy::too_many_arguments)]
    pub fn render_tiled(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        state: &EditState,
        full_size: Size,
        tile_size: u32,
        clock: &RequestClock,
        mut on_tile: impl FnMut(&TiledTile),
    ) -> bool {
        let Some(source) = self.photo_size() else {
            return false;
        };
        assert!(tile_size >= 16, "图块边长太小：{tile_size}");
        if clock.is_superseded(seq) {
            return false;
        }
        self.ensure_global_context(gpu, state, full_size);

        let full_params = RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
        };
        let halo = self.pipeline.total_halo(&full_params);
        // 每块的读取窗口一样大（按标称块大小算）：边上的块整体往里移，不裁短，流水线的中间纹理块块复用。
        let ext_size = Size::new(
            min_window(tile_size, halo, full_size.width),
            min_window(tile_size, halo, full_size.height),
        );

        let mut y = 0u32;
        while y < full_size.height {
            let core_h = tile_size.min(full_size.height - y);
            let mut x = 0u32;
            while x < full_size.width {
                if clock.is_superseded(seq) {
                    return false;
                }
                let core_w = tile_size.min(full_size.width - x);
                let ext_origin = [
                    window_start(x, halo, full_size.width, ext_size.width),
                    window_start(y, halo, full_size.height, ext_size.height),
                ];
                let core_offset = [x - ext_origin[0], y - ext_origin[1]];

                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("schedule-tile"),
                        });
                let tex = sized_texture(
                    self.region_input.take().map(|(_, _, _, t)| t),
                    &mut self.region_input_spare,
                    ext_size,
                    || InputTransform::create_output(gpu.device, ext_size),
                );
                {
                    let photo = self.photo.as_ref().expect("已检查照片存在");
                    let input = self.input.as_ref().expect("有照片就有输入转换");
                    input.transform_region(gpu, &mut encoder, photo, &tex, full_size, ext_origin);
                }
                let tile_geom = RenderGeometry {
                    source,
                    size: full_size,
                    tile_origin: ext_origin,
                    tile_size: Some(ext_size),
                };
                let params = RenderParams {
                    state,
                    geometry: tile_geom,
                };
                let raw_out = self
                    .pipeline
                    .record(gpu, &params, &mut encoder, &tex)
                    .clone();
                self.region_input = Some((full_size, ext_origin, ext_size, tex));
                let submission = gpu.queue.submit([encoder.finish()]);

                let tile = TiledTile {
                    origin: [x, y],
                    core_size: Size::new(core_w, core_h),
                    core_offset,
                    texture: raw_out,
                    submission,
                };
                on_tile(&tile);
                x += core_w;
            }
            y += core_h;
        }
        true
    }

    /// 一口气做完一个请求：[`Scheduler::start`]，再一步一步 [`Scheduler::step`]，步与步之间照常检查。
    /// 还没有照片或者中途放弃时返回 `None`。
    pub fn render(
        &mut self,
        gpu: Gpu<'_>,
        request: RenderRequest,
        clock: &RequestClock,
    ) -> Option<Rendered> {
        let mut job = self.start(request)?;
        loop {
            match self.step(gpu, &mut job, clock) {
                Progress::Submitted => {}
                Progress::Done(rendered) => return Some(rendered),
                Progress::Abandoned => return None,
            }
        }
    }

    /// 缓存里有哪些尺寸，最近用过的在后面。
    #[cfg(test)]
    pub(super) fn cached_sizes(&self) -> Vec<Size> {
        self.cache.entries.iter().map(|(size, _)| *size).collect()
    }

    /// 上一次 100% 视口的读取窗口（扩展后的输入纹理）尺寸。
    #[cfg(test)]
    pub(crate) fn region_window_size(&self) -> Option<Size> {
        self.region_window.map(|(_, window)| window)
    }

    /// 流水线内部前缀缓存（如负片缓存）累计命中次数。
    #[cfg(test)]
    pub(crate) fn pipeline_cache_hits(&self) -> usize {
        self.pipeline.cache_hits()
    }

    /// 建过几次光晕低分辨率输入（读整张原图面积平均到 ≤ 512 px）。
    #[cfg(test)]
    pub(crate) fn halation_input_builds(&self) -> usize {
        self.hal_input_builds
    }
}

/// 一份光晕低分辨率输入（面积平均到光晕网格的线性 Rec.2020 纹理）。
struct HalationInputEntry {
    /// 光晕网格的尺寸。
    size: Size,
    texture: wgpu::Texture,
    /// 代号（[`GlobalContext::halation_id`]）。
    id: u64,
}

/// 输入转换的输出，按渲染尺寸存，最多 [`INPUT_CACHE_CAPACITY`] 份，最近用过的在后面。
#[derive(Default)]
struct InputCache {
    entries: Vec<(Size, wgpu::Texture)>,
}

impl InputCache {
    fn contains(&self, size: Size) -> bool {
        self.entries.iter().any(|(cached, _)| *cached == size)
    }

    /// 取 `size` 的那一份，并记为最近用过。
    fn get(&mut self, size: Size) -> Option<&wgpu::Texture> {
        let index = self
            .entries
            .iter()
            .position(|(cached, _)| *cached == size)?;
        let entry = self.entries.remove(index);
        self.entries.push(entry);
        self.entries.last().map(|(_, texture)| texture)
    }

    /// 新建 `size` 的一份（内容由调用方写），满了就挤掉最久没用的。
    fn insert(&mut self, device: &wgpu::Device, size: Size) -> &wgpu::Texture {
        debug_assert!(!self.contains(size));
        if self.entries.len() == INPUT_CACHE_CAPACITY {
            self.entries.remove(0);
        }
        self.entries
            .push((size, InputTransform::create_output(device, size)));
        &self.entries.last().expect("刚放进去").1
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}
