//! 渲染调度对象：渲染线程持有，按请求选尺寸、缓存输入转换、一步一步提交。

use std::sync::Arc;

use super::request::{Phase, RequestClock, Seq};
use super::resolution::{
    INTERACTIVE_PIXEL_BUDGET, NEGATIVE_INTERACTIVE_PIXEL_BUDGET, RenderBudget, fit,
};
use crate::border::{
    self, BorderComposer, BorderLayout, BorderRenderPlan, BorderStyle, photo_fingerprint_size,
    stock_markings,
};
use crate::composition::{
    Composition, CompositionComposer, CompositionDispatch, CompositionLayout, CropStageLayout,
};
use crate::date_stamp::{CaptureDateTime, DateStampComposer, DateStampPlan, FinishPlan};
use crate::edit::{EditState, Film, Grain, Print, Tone, ToneCurve};
use crate::film::{FilmLibrary, StockKind, spatial};
use crate::input_transform::{
    self, InputTransform, SourceColorSpace, VideoInputSpec, YuvInputTransform,
};
use crate::pipeline::{
    ChainError, GlobalContext, Gpu, Pipeline, RenderGeometry, RenderParams, Size, Stage,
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
    /// 照片有效区在本次输出纹理里的像素矩形 `[x, y, width, height]`（整幅渲染用于 `GpuHistogram` 裁剪，
    /// 避免边框污染直方图；无边框或局部视口渲染时等于整张输出纹理）。
    pub image_rect: [u32; 4],
    /// 胶片日期印记在本次输出纹理里的包围盒 `[x, y, width, height]`（供 `GpuHistogram::record_in_rect_excluding`
    /// 排除高亮琥珀橙数字对原图曝光直方图的干扰；关闭、无拍摄时间、原图对比或裁剪模式时为 `None`）。
    pub date_stamp_rect: Option<[u32; 4]>,
    /// 流水线最后一个环节的输出，`geometry.output_size()` 那么大（整幅渲染是 `geometry.size`，
    /// [`Scheduler::render_region`] 是 `geometry.tile_size`）。
    ///
    /// 尺寸不变时流水线每次写的是同一张纹理，所以内容只保证到下一次 [`Scheduler::step`] 之前：
    /// 外壳要在那之前把读回或上屏的命令提交上去（同一个队列按提交顺序执行，后面的渲染不会抢先覆盖）。
    pub texture: wgpu::Texture,
    /// 写这张纹理的那次提交，外壳可以等它。
    pub submission: wgpu::SubmissionIndex,
}

/// 按比例把 `content` 放进 `bounds` 内（不放大，每边至少 1 px）。
fn fit_aspect_inside(content: Size, bounds: Size) -> Size {
    let cw = f64::from(content.width.max(1));
    let ch = f64::from(content.height.max(1));
    let bw = f64::from(bounds.width.max(1));
    let bh = f64::from(bounds.height.max(1));
    let scale = (bw / cw).min(bh / ch).min(1.0);
    Size::new(
        ((cw * scale).round() as u32).clamp(1, content.width.max(1)),
        ((ch * scale).round() as u32).clamp(1, content.height.max(1)),
    )
}

/// 整幅有效照片线性结果单槽缓存：拖边框参数时跳过整条胶片与构图流水线。
struct FilmedFrameCache {
    image_size: Size,
    film: Film,
    print: Print,
    tone: Tone,
    curve: ToneCurve,
    grain: Grain,
    composition: Composition,
    texture: wgpu::Texture,
}

/// 裁剪模式专用完整未裁线性成片缓存：拖动水平校正 / 旋转 / 镜像时跳过整条胶片管线。
struct UncroppedFilmedCache {
    source_size: Size,
    film: Film,
    print: Print,
    tone: Tone,
    curve: ToneCurve,
    grain: Grain,
    texture: wgpu::Texture,
}

/// 可选的后置边框合成与终端编码（`DisplayEncoder` / `ExportEncoder`）。
///
/// 通过 [`Scheduler::with_border_and_encoder`] 挂接：`BorderStyle::None` 时零开销直通编码器，
/// 开启边框时在工作空间线性 Rec.2020 域合成外扩边框，再走同一套显示/导出色彩管理。
struct BorderTail {
    library: Arc<FilmLibrary>,
    encoder_stage: Box<dyn Stage>,
    composer: Option<BorderComposer>,
    border_tex: Option<wgpu::Texture>,
    border_tex_spare: Option<wgpu::Texture>,
    /// 惰性创建的线性 Rec.2020 日期印记合成器（关闭或无拍摄时间时零分配）。
    date_composer: Option<DateStampComposer>,
    date_tex: Option<wgpu::Texture>,
    date_tex_spare: Option<wgpu::Texture>,
    encoded_tex: Option<wgpu::Texture>,
    encoded_tex_spare: Option<wgpu::Texture>,
    /// 原图对比（按住 `\`）专用的输入转换与临时线性缓冲，不干扰主照片 `self.input`。
    orig_input: Option<InputTransform>,
    orig_linear: Option<wgpu::Texture>,
    orig_linear_spare: Option<wgpu::Texture>,
    photo_seed: u32,
    /// 时域随机帧种子（静态照片为 0；视频帧传递增帧号使终端抖动与负片颗粒一致）。
    frame_seed: u32,
    /// 当前照片经校验的真实拍摄当地墙钟时间（照片级输入，换图自动清零，绝不读系统时钟）。
    capture_time: Option<CaptureDateTime>,
    filmed_cache: Option<FilmedFrameCache>,
}

impl BorderTail {
    fn new(library: Arc<FilmLibrary>, encoder_stage: Box<dyn Stage>) -> Self {
        Self {
            library,
            encoder_stage,
            composer: None,
            border_tex: None,
            border_tex_spare: None,
            date_composer: None,
            date_tex: None,
            date_tex_spare: None,
            encoded_tex: None,
            encoded_tex_spare: None,
            orig_input: None,
            orig_linear: None,
            orig_linear_spare: None,
            photo_seed: 0,
            frame_seed: 0,
            capture_time: None,
            filmed_cache: None,
        }
    }

    fn clear_caches(&mut self) {
        self.border_tex = None;
        self.border_tex_spare = None;
        self.date_tex = None;
        self.date_tex_spare = None;
        self.encoded_tex = None;
        self.encoded_tex_spare = None;
        self.orig_linear = None;
        self.orig_linear_spare = None;
        self.filmed_cache = None;
        self.encoder_stage.release_caches();
    }

    fn finish_plan(&self, image_size: Size, state: &EditState) -> Option<FinishPlan> {
        let stamp = self
            .capture_time
            .and_then(|dt| DateStampPlan::build(image_size, state.date_stamp.mode, dt));
        let vignette = state.vignette;
        (stamp.is_some() || vignette != crate::edit::Vignette::Off).then_some(FinishPlan {
            size: image_size,
            vignette,
            stamp,
        })
    }

    fn ensure_date_composer(&mut self, device: &wgpu::Device) -> &DateStampComposer {
        self.date_composer
            .get_or_insert_with(|| DateStampComposer::new(device))
    }

    fn take_date_tex(&mut self, device: &wgpu::Device, size: Size) -> wgpu::Texture {
        let tex = sized_texture(self.date_tex.take(), &mut self.date_tex_spare, size, || {
            DateStampComposer::create_output(device, size)
        });
        self.date_tex = Some(tex.clone());
        tex
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_finish(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        plan: &FinishPlan,
        src: &wgpu::Texture,
        src_origin: [u32; 2],
        dst_origin: [u32; 2],
        dst_size: Size,
    ) -> wgpu::Texture {
        let dst = self.take_date_tex(gpu.device, dst_size);
        self.ensure_date_composer(gpu.device).record_finish(
            gpu,
            encoder,
            plan.size,
            plan.vignette,
            plan.stamp.as_ref(),
            src,
            src_origin,
            dst_origin,
            &dst,
        );
        dst
    }

    fn plan(&self, image_size: Size, state: &EditState) -> BorderRenderPlan {
        let markings = match self.library.get(&state.film.stock) {
            Some(stock) => stock_markings(&stock.id, &stock.name, stock.kind),
            None => stock_markings(&state.film.stock, &state.film.stock, StockKind::Negative),
        };
        BorderRenderPlan::build(image_size, &state.border, &markings, self.photo_seed)
    }

    fn ensure_composer(&mut self, gpu: Gpu<'_>) -> &BorderComposer {
        self.composer
            .get_or_insert_with(|| BorderComposer::new(gpu.device, gpu.queue))
    }

    fn take_border_tex(&mut self, device: &wgpu::Device, size: Size) -> wgpu::Texture {
        let tex = sized_texture(
            self.border_tex.take(),
            &mut self.border_tex_spare,
            size,
            || BorderComposer::create_output(device, size),
        );
        self.border_tex = Some(tex.clone());
        tex
    }

    fn take_encoded_tex(&mut self, device: &wgpu::Device, size: Size) -> wgpu::Texture {
        let format = self.encoder_stage.output_format();
        let tex = sized_texture(
            self.encoded_tex.take(),
            &mut self.encoded_tex_spare,
            size,
            || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("schedule-encoded-output"),
                    size: wgpu::Extent3d {
                        width: size.width,
                        height: size.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            },
        );
        self.encoded_tex = Some(tex.clone());
        tex
    }

    /// 编码一张线性 Rec.2020 纹理（尺寸为 `tile_size`，在整幅 `full_canvas` 中偏移 `tile_origin`）。
    #[allow(clippy::too_many_arguments)]
    fn encode_linear(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        full_canvas: Size,
        tile_origin: [u32; 2],
        tile_size: Size,
        linear_tex: &wgpu::Texture,
    ) -> wgpu::Texture {
        let out = self.take_encoded_tex(gpu.device, tile_size);
        let geom = if tile_origin == [0, 0] && tile_size == full_canvas {
            RenderGeometry::unscaled(full_canvas)
        } else {
            RenderGeometry {
                source: full_canvas,
                size: full_canvas,
                tile_origin,
                tile_size: Some(tile_size),
            }
        };
        let params = RenderParams {
            state,
            geometry: geom,
            frame_seed: self.frame_seed,
        };
        self.encoder_stage
            .record(gpu, &params, encoder, linear_tex, &out);
        out
    }
}

/// 调度器当前持有的源图像：常规单平面 RGBA 照片，或双平面 YUV 视频帧（10-bit / 8-bit）。
#[derive(Clone)]
enum SourceFrame {
    Single {
        texture: wgpu::Texture,
        color_space: Box<SourceColorSpace>,
    },
    BiPlanarYuv {
        y: wgpu::Texture,
        uv: wgpu::Texture,
        spec: VideoInputSpec,
    },
}

impl SourceFrame {
    fn size(&self) -> Size {
        match self {
            Self::Single { texture, .. } => Size::new(texture.width(), texture.height()),
            Self::BiPlanarYuv { y, .. } => Size::new(y.width(), y.height()),
        }
    }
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
    /// 输入转换后面的环节（曝光、胶片……）。挂接 `tail` 时输出 `rgba32float` 线性 Rec.2020。
    pipeline: Pipeline,
    /// 可选的后置边框合成与终端编码器（`chain::scheduler*` / `chain::export_scheduler` 自动挂接）。
    tail: Option<BorderTail>,
    /// 惰性创建的线性 Rec.2020 无损构图合成器（默认构图恒等时完全绕过，零分配）。
    composer: Option<CompositionComposer>,
    /// 构图输出线性 Rec.2020 复用纹理（双槽应对拖动中/松手补全尺寸切换）。
    composed_tex: Option<wgpu::Texture>,
    composed_tex_spare: Option<wgpu::Texture>,
    /// 裁剪模式未裁原片线性成片缓存（拖水平校正/旋转/镜像时 0 ms 跳过胶片流水线）。
    uncropped_filmed_cache: Option<UncroppedFilmedCache>,
    /// 单平面输入转换，第一次 `set_photo` 时惰性创建。
    input: Option<InputTransform>,
    /// 双平面 YUV 视频输入转换，第一次 `set_yuv_frame` 时惰性创建（纯照片路径零分配）。
    yuv_input: Option<YuvInputTransform>,
    photo: Option<SourceFrame>,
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
    /// 视频逐帧渲染的时域随机种子（静态照片恒为 0）。
    frame_seed: u32,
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
            tail: None,
            composer: None,
            composed_tex: None,
            composed_tex_spare: None,
            uncropped_filmed_cache: None,
            input: None,
            yuv_input: None,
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
            frame_seed: 0,
            #[cfg(test)]
            hal_input_builds: 0,
        })
    }

    /// 建带后置胶片边框合成与终端编码器（`DisplayEncoder` / `ExportEncoder`）的渲染调度：
    /// `film_pipeline` 负责输出 `rgba32float` 线性 Rec.2020 有效照片，`encoder_stage` 负责将
    /// 照片或含边框画布编成最终显示/导出纹理（`docs/specs/border.md`）。
    pub fn with_border_and_encoder(
        film_pipeline: Pipeline,
        library: Arc<FilmLibrary>,
        encoder_stage: Box<dyn Stage>,
    ) -> Result<Self, ChainError> {
        film_pipeline.check_follows("input-transform", input_transform::OUTPUT_FORMAT)?;
        let mut sched = Self::new(film_pipeline)?;
        sched.tail = Some(BorderTail::new(library, encoder_stage));
        Ok(sched)
    }

    /// 设置当前照片的确定性 32 位指纹（由外壳在 `set_photo` 后传入，用于全自动生成边框帧号、DX 码与毛边）。
    pub fn set_photo_seed(&mut self, seed: u32) {
        if let Some(tail) = &mut self.tail {
            tail.photo_seed = seed;
        }
    }

    /// 设置视频逐帧渲染的时域随机种子（默认 `0`，静态照片无需调用）。
    ///
    /// 帧种子变化时自动失效整幅线性成片缓存，确保新帧重新生成独立的物理颗粒与抖动。
    pub fn set_frame_seed(&mut self, seed: u32) {
        if self.frame_seed != seed {
            self.frame_seed = seed;
            self.uncropped_filmed_cache = None;
            if let Some(tail) = &mut self.tail {
                tail.frame_seed = seed;
                tail.filmed_cache = None;
            }
        }
    }

    /// 设置当前照片经校验的真实拍摄当地墙钟时间（由外壳在 `set_photo` 后传入，用于胶片日期印记）。
    ///
    /// 传入 `None` 表示照片缺少可信拍摄时间，即使 `state.date_stamp.mode` 开启也不会生成印记。
    /// 换照片调用 [`Self::set_photo`] 时会自动清零，防止残留上一张照片的时间。
    pub fn set_capture_time(&mut self, time: Option<CaptureDateTime>) {
        if let Some(tail) = &mut self.tail {
            tail.capture_time = time;
        }
    }

    /// 查询当前照片已注入的真实拍摄当地墙钟时间。
    pub fn capture_time(&self) -> Option<CaptureDateTime> {
        self.tail.as_ref().and_then(|t| t.capture_time)
    }

    /// 查询给定编辑状态下当前照片构图后的满分辨率有效尺寸（不含外扩边框）；无照片时返回 `None`。
    pub fn effective_size(&self, state: &EditState) -> Option<Size> {
        let source = self.photo_size()?;
        Some(state.composition.effective_size(source))
    }

    /// 查询给定编辑状态下当前照片构图并套外扩边框后的满分辨率画布布局；无照片时返回 `None`。
    pub fn canvas_layout(&self, state: &EditState) -> Option<BorderLayout> {
        let source = self.photo_size()?;
        let effective = state.composition.effective_size(source);
        Some(border::compute_layout(effective, &state.border))
    }

    /// 查询裁剪模式下的完整旋转舞台布局；无照片时返回 `None`。
    pub fn crop_stage_layout(&self, state: &EditState) -> Option<CropStageLayout> {
        let source = self.photo_size()?;
        Some(state.composition.crop_stage_layout(source))
    }

    fn ensure_composer(&mut self, device: &wgpu::Device) -> &CompositionComposer {
        self.composer
            .get_or_insert_with(|| CompositionComposer::new(device))
    }

    fn take_composed_tex(&mut self, device: &wgpu::Device, size: Size) -> wgpu::Texture {
        let tex = sized_texture(
            self.composed_tex.take(),
            &mut self.composed_tex_spare,
            size,
            || CompositionComposer::create_output(device, size),
        );
        self.composed_tex = Some(tex.clone());
        tex
    }

    /// 调度器最终输出纹理的像素格式。
    fn output_format(&self) -> wgpu::TextureFormat {
        match &self.tail {
            Some(tail) => tail.encoder_stage.output_format(),
            None => self.pipeline.output_format(),
        }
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
        self.composed_tex = None;
        self.composed_tex_spare = None;
        self.uncropped_filmed_cache = None;
        self.hal_inputs.clear();
        self.pipeline.release_resources();
        if let Some(tail) = &mut self.tail {
            tail.clear_caches();
        }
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
        let source = Size::new(texture.width(), texture.height());
        self.photo = Some(SourceFrame::Single {
            texture,
            color_space: Box::new(color_space.clone()),
        });
        self.reset_for_new_source(Some(source));
    }

    /// 载入双平面 YUV 视频帧（10-bit `R16Uint`+`Rg16Uint` 或 8-bit `R8Uint`+`Rg8Uint`），
    /// 复用与静态照片同一套光晕、构图、边框、日期印记、预览缓存与分块导出调度。
    ///
    /// 播放换帧时调用；暂停在当前帧调参时无需重复调用，可自动命中输入、光晕、负片前缀与边框前成片缓存。
    pub fn set_yuv_frame(
        &mut self,
        gpu: Gpu<'_>,
        y: wgpu::Texture,
        uv: wgpu::Texture,
        spec: VideoInputSpec,
    ) {
        let (exp_y, exp_uv) = spec.yuv.expected_formats();
        assert_eq!(y.format(), exp_y, "YUV 亮度平面格式须为 {exp_y:?}");
        assert_eq!(uv.format(), exp_uv, "YUV 色度平面格式须为 {exp_uv:?}");
        assert!(
            y.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING)
                && uv.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING),
            "YUV 双平面纹理要有 TEXTURE_BINDING 用途"
        );
        assert!(
            y.width() > 0 && y.height() > 0 && uv.width() > 0 && uv.height() > 0,
            "YUV 双平面纹理尺寸不能为 0"
        );
        if self.yuv_input.is_none() {
            self.yuv_input = Some(YuvInputTransform::new(gpu.device));
        }
        let source = Size::new(y.width(), y.height());
        self.photo = Some(SourceFrame::BiPlanarYuv { y, uv, spec });
        self.reset_for_new_source(Some(source));
    }

    /// 卸载当前源帧纹理（立即释放外部 IOSurface / 大源图引用），保留已编译管线与可复用备用中间纹理。
    pub fn clear_photo(&mut self) {
        self.photo = None;
        self.reset_for_new_source(None);
    }

    fn reset_for_new_source(&mut self, source: Option<Size>) {
        self.photo_generation += 1;
        self.cache.clear();
        // 将已分配的区域输入纹理转入 spare 槽复用（跨视频帧分块避免每帧反复重建大纹理）。
        if let Some((_, _, _, tex)) = self.region_input.take() {
            self.region_input_spare = Some(tex);
        }
        self.region_window = None;
        self.region_scale = None;
        self.uncropped_filmed_cache = None;
        self.hal_inputs.clear();
        self.pipeline.clear_caches();
        if let Some(tail) = &mut self.tail {
            tail.filmed_cache = None;
            if let Some(size) = source {
                tail.photo_seed = photo_fingerprint_size(size);
            } else {
                tail.photo_seed = 0;
            }
            tail.capture_time = None;
        }
    }

    /// 现在这张照片的尺寸；还没有照片时是 `None`。
    pub fn photo_size(&self) -> Option<Size> {
        self.photo.as_ref().map(SourceFrame::size)
    }

    /// 将当前源帧（单平面照片或双平面 YUV 视频帧）整幅面积平均转换到 `output`（线性 Rec.2020）。
    fn record_source_full(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::Texture,
    ) {
        let photo = self.photo.as_ref().expect("已检查照片存在");
        match photo {
            SourceFrame::Single { texture, .. } => {
                let input = self.input.as_ref().expect("有单平面照片就有输入转换");
                input.reset_region(gpu.queue);
                input.transform(gpu.device, encoder, texture, output);
            }
            SourceFrame::BiPlanarYuv { y, uv, spec } => {
                let yuv = self.yuv_input.as_ref().expect("有 YUV 帧就有 YUV 输入转换");
                yuv.transform(gpu, encoder, y, uv, output, *spec, 0.0);
            }
        }
    }

    /// 将当前源帧的局部区域 `(full_size, origin)` 面积平均转换到 `output`（线性 Rec.2020）。
    fn record_source_region(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::Texture,
        full_size: Size,
        origin: [u32; 2],
    ) {
        let photo = self.photo.as_ref().expect("已检查照片存在");
        match photo {
            SourceFrame::Single { texture, .. } => {
                let input = self.input.as_ref().expect("有单平面照片就有输入转换");
                input.transform_region(gpu, encoder, texture, output, full_size, origin);
            }
            SourceFrame::BiPlanarYuv { y, uv, spec } => {
                let yuv = self.yuv_input.as_ref().expect("有 YUV 帧就有 YUV 输入转换");
                yuv.transform_region(gpu, encoder, y, uv, output, *spec, 0.0, full_size, origin);
            }
        }
    }

    /// 开始一个请求：选渲染尺寸，拆成几步。还没有照片时返回 `None`。
    ///
    /// D-35 / D-40（60 Hz 硬底线，兼顾高端机 120 Hz 加分体验）：若流水线含负片前缀缓存且本次拖动未命中负片缓存，
    /// 拖动中按 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`]（1536×960）渲染，松手立即补全至全分辨率；
    /// 拖动印放参数命中负片缓存时保持全分辨率 [`INTERACTIVE_PIXEL_BUDGET`]（2560×1600）。
    pub fn start(&self, request: RenderRequest) -> Option<Job> {
        let source = self.photo_size()?;
        let comp_layout = request.state.composition.layout_or_full(source);
        let eff_full = comp_layout.image_size;
        let is_identity = comp_layout.is_identity(source);
        let image_display =
            if self.tail.is_some() && request.state.border.style != BorderStyle::None {
                border::fit_image_for_canvas(eff_full, request.display, &request.state.border)
            } else {
                request.display
            };
        let mut size = fit(eff_full, image_display, request.phase, self.budget);
        if request.phase == Phase::Interactive && self.pipeline.has_cached_stage() {
            let hit = if is_identity {
                self.pipeline.would_hit_cache_with_seed(
                    size,
                    size,
                    [0, 0],
                    self.frame_seed,
                    &request.state,
                )
            } else {
                let (v_src, ext_origin, ext_size) =
                    self.composed_full_patch(source, comp_layout, size, &request.state);
                self.pipeline.would_hit_cache_with_seed(
                    ext_size,
                    v_src,
                    ext_origin,
                    self.frame_seed,
                    &request.state,
                )
            };
            if !hit {
                let neg_budget = self.budget.min(self.negative_budget);
                size = fit(eff_full, image_display, Phase::Interactive, neg_budget);
            }
        }
        let next = if is_identity {
            if self.cache.contains(size) {
                Step::Pipeline
            } else {
                Step::Input
            }
        } else {
            let (v_src, ext_origin, ext_size) =
                self.composed_full_patch(source, comp_layout, size, &request.state);
            let hit_in = self.region_input.as_ref().is_some_and(|(fs, org, sz, _)| {
                *fs == v_src && *org == ext_origin && *sz == ext_size
            });
            if hit_in { Step::Pipeline } else { Step::Input }
        };
        Some(Job {
            seq: request.seq,
            phase: request.phase,
            state: request.state,
            geometry: RenderGeometry::full(eff_full, size),
            photo: self.photo_generation,
            next,
        })
    }

    /// 整幅构图渲染（有效输出尺寸 `eff_size`）所需的虚拟原片尺寸与源图补丁 `(v_src, ext_origin, ext_size)`。
    fn composed_full_patch(
        &self,
        source: Size,
        comp_layout: CompositionLayout,
        eff_size: Size,
        state: &EditState,
    ) -> (Size, [u32; 2], Size) {
        let v_src = comp_layout.virtual_source_size(source, eff_size);
        let plan = comp_layout.sample_plan(source, v_src, eff_size, [0, 0], eff_size);
        let halo = self.region_halo(source, state, v_src);
        let ext_size = Size::new(
            min_window(plan.src_core.size.width, halo, v_src.width),
            min_window(plan.src_core.size.height, halo, v_src.height),
        );
        let ext_origin = [
            window_start(plan.src_core.origin[0], halo, v_src.width, ext_size.width),
            window_start(plan.src_core.origin[1], halo, v_src.height, ext_size.height),
        ];
        (v_src, ext_origin, ext_size)
    }

    /// 按全局构图布局 `comp_layout` 渲染有效图（全尺寸 `cur_eff_size`）中的局部区域 `(tile_origin, tile_size)`
    /// 为工作空间线性 Rec.2020 纹理（尺寸严格等于 `tile_size`）。调用前须已准备 `v_src` 的光晕上下文。
    #[allow(clippy::too_many_arguments)]
    fn render_composed_linear_tile(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        source: Size,
        comp_layout: CompositionLayout,
        cur_eff_size: Size,
        tile_origin: [u32; 2],
        tile_size: Size,
        fixed_ext_size: Option<Size>,
    ) -> wgpu::Texture {
        let v_src = comp_layout.virtual_source_size(source, cur_eff_size);
        let sample_plan =
            comp_layout.sample_plan(source, v_src, cur_eff_size, tile_origin, tile_size);
        let halo = self.region_halo(source, state, v_src);
        let (ext_origin, ext_size) = if let Some(fixed) = fixed_ext_size {
            let ext_w = fixed
                .width
                .max(min_window(
                    sample_plan.src_core.size.width,
                    halo,
                    v_src.width,
                ))
                .min(v_src.width);
            let ext_h = fixed
                .height
                .max(min_window(
                    sample_plan.src_core.size.height,
                    halo,
                    v_src.height,
                ))
                .min(v_src.height);
            let origin = [
                window_start(sample_plan.src_core.origin[0], halo, v_src.width, ext_w),
                window_start(sample_plan.src_core.origin[1], halo, v_src.height, ext_h),
            ];
            (origin, Size::new(ext_w, ext_h))
        } else {
            let win = self.read_window(v_src, sample_plan.src_core, halo);
            self.region_window = Some((v_src, win.1));
            win
        };

        let hit_input = self
            .region_input
            .as_ref()
            .is_some_and(|(fs, org, sz, _)| *fs == v_src && *org == ext_origin && *sz == ext_size);
        if !hit_input {
            let tex = sized_texture(
                self.region_input.take().map(|(_, _, _, t)| t),
                &mut self.region_input_spare,
                ext_size,
                || InputTransform::create_output(gpu.device, ext_size),
            );
            self.record_source_region(gpu, encoder, &tex, v_src, ext_origin);
            self.region_input = Some((v_src, ext_origin, ext_size, tex));
        }
        let tile_in = &self.region_input.as_ref().expect("刚刚建好").3;
        let params = RenderParams {
            state,
            geometry: RenderGeometry {
                source,
                size: v_src,
                tile_origin: ext_origin,
                tile_size: Some(ext_size),
            },
            frame_seed: self.frame_seed,
        };
        let raw_out = self.pipeline.record(gpu, &params, encoder, tile_in).clone();
        let composed_out = self.take_composed_tex(gpu.device, tile_size);
        let dispatch = CompositionDispatch::from_sample_plan(&sample_plan, ext_origin);
        self.ensure_composer(gpu.device)
            .record(gpu, encoder, &dispatch, &raw_out, &composed_out);
        composed_out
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

        let source = self.photo_size().expect("照片代号对得上，照片一定在");
        let comp_layout = job.state.composition.layout_or_full(source);
        let is_identity = comp_layout.is_identity(source);
        let size = job.geometry.size;

        // 拖边框参数命中整幅有效照片缓存时跳过输入转换、胶片与构图流水线（0 ms 胶片计算）。
        let hit_filmed_cache = self.tail.as_ref().and_then(|tail| {
            let entry = tail.filmed_cache.as_ref()?;
            (entry.image_size == size
                && entry.film == job.state.film
                && entry.print == job.state.print
                && entry.tone == job.state.tone
                && entry.curve == job.state.curve
                && entry.grain == job.state.grain
                && entry.composition == job.state.composition)
                .then(|| entry.texture.clone())
        });

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule"),
            });

        let filmed_tex = if let Some(cached_filmed) = hit_filmed_cache {
            cached_filmed
        } else if is_identity {
            // 缓存可能在 start 之后被别的 Job 填上或挤掉了，以现在为准。
            let cached = match self.cache.get(size) {
                Some(cached) => cached.clone(),
                None => {
                    let output = self.cache.insert(gpu.device, size).clone();
                    self.record_source_full(gpu, &mut encoder, &output);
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
                frame_seed: self.frame_seed,
            };
            let tex = self
                .pipeline
                .record(gpu, &params, &mut encoder, &cached)
                .clone();
            if let Some(tail) = &mut self.tail
                && job.phase == Phase::Settled
                && (job.state.border.style != BorderStyle::None
                    || job.state.vignette != crate::edit::Vignette::Off
                    || job.state.date_stamp.mode.is_enabled())
            {
                let cache_tex = match tail.filmed_cache.take() {
                    Some(prev) if prev.image_size == size => prev.texture,
                    _ => BorderComposer::create_output(gpu.device, size),
                };
                encoder.copy_texture_to_texture(
                    tex.as_image_copy(),
                    cache_tex.as_image_copy(),
                    tex.size(),
                );
                tail.filmed_cache = Some(FilmedFrameCache {
                    image_size: size,
                    film: job.state.film.clone(),
                    print: job.state.print.clone(),
                    tone: job.state.tone.clone(),
                    curve: job.state.curve.clone(),
                    grain: job.state.grain,
                    composition: job.state.composition,
                    texture: cache_tex,
                });
            }
            tex
        } else {
            // 非恒等构图：先独立提交光晕输入（若尚未缓存，避免与 transform_region 覆写同一 uniform），
            // 再按虚拟原片补丁跑输入转换 → 胶片流水线 → 线性 Rec.2020 构图重采样。
            let (v_src, ext_origin, ext_size) =
                self.composed_full_patch(source, comp_layout, size, &job.state);
            let hal_grid = spatial::halation_size(v_src);
            if !self.hal_inputs.iter().any(|e| e.size == hal_grid) {
                self.ensure_global_context(gpu, &job.state, v_src);
            }
            let hit_input = self.region_input.as_ref().is_some_and(|(fs, org, sz, _)| {
                *fs == v_src && *org == ext_origin && *sz == ext_size
            });
            if !hit_input {
                let tex = sized_texture(
                    self.region_input.take().map(|(_, _, _, t)| t),
                    &mut self.region_input_spare,
                    ext_size,
                    || InputTransform::create_output(gpu.device, ext_size),
                );
                self.record_source_region(gpu, &mut encoder, &tex, v_src, ext_origin);
                self.region_input = Some((v_src, ext_origin, ext_size, tex));
                if job.next == Step::Input {
                    gpu.queue.submit([encoder.finish()]);
                    job.next = Step::Pipeline;
                    return Progress::Submitted;
                }
            }
            self.prepare_global_context(gpu, &mut encoder, &job.state, v_src);
            let tile_in = &self.region_input.as_ref().expect("刚刚建好").3;
            let params = RenderParams {
                state: &job.state,
                geometry: RenderGeometry {
                    source,
                    size: v_src,
                    tile_origin: ext_origin,
                    tile_size: Some(ext_size),
                },
                frame_seed: self.frame_seed,
            };
            let raw_out = self
                .pipeline
                .record(gpu, &params, &mut encoder, tile_in)
                .clone();
            let sample_plan = comp_layout.sample_plan(source, v_src, size, [0, 0], size);
            let composed_out = self.take_composed_tex(gpu.device, size);
            let dispatch = CompositionDispatch::from_sample_plan(&sample_plan, ext_origin);
            self.ensure_composer(gpu.device).record(
                gpu,
                &mut encoder,
                &dispatch,
                &raw_out,
                &composed_out,
            );
            if let Some(tail) = &mut self.tail
                && job.phase == Phase::Settled
                && (job.state.border.style != BorderStyle::None
                    || job.state.vignette != crate::edit::Vignette::Off
                    || job.state.date_stamp.mode.is_enabled())
            {
                let cache_tex = match tail.filmed_cache.take() {
                    Some(prev) if prev.image_size == size => prev.texture,
                    _ => BorderComposer::create_output(gpu.device, size),
                };
                encoder.copy_texture_to_texture(
                    composed_out.as_image_copy(),
                    cache_tex.as_image_copy(),
                    composed_out.size(),
                );
                tail.filmed_cache = Some(FilmedFrameCache {
                    image_size: size,
                    film: job.state.film.clone(),
                    print: job.state.print.clone(),
                    tone: job.state.tone.clone(),
                    curve: job.state.curve.clone(),
                    grain: job.state.grain,
                    composition: job.state.composition,
                    texture: cache_tex,
                });
            }
            composed_out
        };

        let (texture, out_geometry, image_rect, date_stamp_rect) =
            if let Some(tail) = &mut self.tail {
                let ds_plan = tail.finish_plan(size, &job.state);
                let stamped_tex = ds_plan.as_ref().map(|plan| {
                    tail.apply_finish(gpu, &mut encoder, plan, &filmed_tex, [0, 0], [0, 0], size)
                });
                let effective_tex = stamped_tex.as_ref().unwrap_or(&filmed_tex);

                if job.state.border.style == BorderStyle::None {
                    let encoded = tail.encode_linear(
                        gpu,
                        &mut encoder,
                        &job.state,
                        size,
                        [0, 0],
                        size,
                        effective_tex,
                    );
                    (
                        encoded,
                        job.geometry,
                        [0, 0, size.width, size.height],
                        ds_plan.and_then(|p| p.stamp).map(|p| p.bbox),
                    )
                } else {
                    let plan = tail.plan(size, &job.state);
                    let canvas = plan.layout.canvas_size;
                    let border_out = tail.take_border_tex(gpu.device, canvas);
                    tail.ensure_composer(gpu).record(
                        gpu,
                        &mut encoder,
                        &plan,
                        Some((effective_tex, [0, 0])),
                        [0, 0],
                        &border_out,
                    );
                    let encoded = tail.encode_linear(
                        gpu,
                        &mut encoder,
                        &job.state,
                        canvas,
                        [0, 0],
                        canvas,
                        &border_out,
                    );
                    let full_canvas =
                        border::compute_layout(job.geometry.source, &job.state.border).canvas_size;
                    let ds_canvas_rect = ds_plan
                        .and_then(|p| p.stamp)
                        .map(|p| p.bbox_in_canvas(plan.layout.image_offset));
                    (
                        encoded,
                        RenderGeometry::full(full_canvas, canvas),
                        plan.layout.image_rect(),
                        ds_canvas_rect,
                    )
                }
            } else {
                (
                    filmed_tex,
                    job.geometry,
                    [0, 0, size.width, size.height],
                    None,
                )
            };

        let submission = gpu.queue.submit([encoder.finish()]);
        job.next = Step::Finished;
        Progress::Done(Rendered {
            seq: job.seq,
            phase: job.phase,
            geometry: out_geometry,
            image_rect,
            date_stamp_rect,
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
        let texture = InputTransform::create_output(gpu.device, grid);
        self.record_source_full(gpu, encoder, &texture);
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

    /// 渲染整幅尺寸 `full_size` 内的局部区域 `region`（供放大后的视口预览使用，UX-06）。
    ///
    /// `full_size` 取最终画布尺寸就是 100%；取等比缩小的画布就是介于适应和 100% 之间的倍率，结果和按这个尺寸
    /// 渲染整幅再截取相同。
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

        let comp_layout = state.composition.layout_or_full(source);
        let is_identity = comp_layout.is_identity(source);

        // 启用边框且挂载了边框尾时：在含边框画布坐标系下求解与照片有效区的交集，
        // 纯边框区域直接跳过胶片管线，跨照片区域仅对交集区加 halo 跑胶片后合成。
        if self.tail.is_some() && state.border.style != BorderStyle::None {
            return self.render_region_with_border(
                gpu,
                seq,
                phase,
                state,
                source,
                comp_layout,
                full_size,
                region,
            );
        }

        if !is_identity {
            let (cur_eff, cur_region) = match phase {
                Phase::Interactive => {
                    let (num, den) = REGION_NEGATIVE_BUDGET;
                    let budget = self.budget.min(self.negative_budget * num / den);
                    let previous = self
                        .region_scale
                        .filter(|(fs, _)| *fs == full_size)
                        .map(|(_, s)| s);
                    let scale = sticky_region_scale(region.size, budget, previous);
                    if scale >= 1.0 {
                        (full_size, region)
                    } else {
                        self.region_scale = Some((full_size, scale));
                        let scaled = scaled_full_size(full_size, scale);
                        (scaled, scaled_region(region, full_size, scaled))
                    }
                }
                Phase::Settled => (full_size, region),
            };
            let v_src = comp_layout.virtual_source_size(source, cur_eff);
            self.ensure_global_context(gpu, state, v_src);

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("schedule-region-composed"),
                });
            let composed = self.render_composed_linear_tile(
                gpu,
                &mut encoder,
                state,
                source,
                comp_layout,
                cur_eff,
                cur_region.origin,
                cur_region.size,
                None,
            );
            let out_tex = if let Some(tail) = &mut self.tail {
                let stamped = tail
                    .finish_plan(cur_eff, state)
                    .filter(|p| p.intersects_region(cur_region.origin, cur_region.size))
                    .map(|p| {
                        tail.apply_finish(
                            gpu,
                            &mut encoder,
                            &p,
                            &composed,
                            cur_region.origin,
                            cur_region.origin,
                            cur_region.size,
                        )
                    });
                let eff_linear = stamped.as_ref().unwrap_or(&composed);
                tail.encode_linear(
                    gpu,
                    &mut encoder,
                    state,
                    cur_eff,
                    cur_region.origin,
                    cur_region.size,
                    eff_linear,
                )
            } else {
                composed
            };
            let submission = gpu.queue.submit([encoder.finish()]);
            return Some(Rendered {
                seq,
                phase,
                geometry: RenderGeometry {
                    source: full_size,
                    size: cur_eff,
                    tile_origin: cur_region.origin,
                    tile_size: Some(cur_region.size),
                },
                image_rect: [0, 0, cur_region.size.width, cur_region.size.height],
                date_stamp_rect: None,
                texture: out_tex,
                submission,
            });
        }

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
            let tex = sized_texture(
                self.region_input.take().map(|(_, _, _, t)| t),
                &mut self.region_input_spare,
                ext_size,
                || InputTransform::create_output(gpu.device, ext_size),
            );
            self.record_source_region(gpu, &mut encoder, &tex, full_size, ext_origin);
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
            frame_seed: self.frame_seed,
        };
        let raw_out = self
            .pipeline
            .record(gpu, &params, &mut encoder, tile_in)
            .clone();

        let out_tex = if let Some(tail) = &mut self.tail {
            // 若该局部视口与日期印记相交，由 DateStampComposer 一步完成裁剪与印记叠加（省去单独拷纹理）；
            // 否则先拷进紧凑线性纹理再按精确 tile_origin 编码。
            let core_linear = if let Some(ds_plan) = tail
                .finish_plan(full_size, state)
                .filter(|p| p.intersects_region(region.origin, region.size))
            {
                tail.apply_finish(
                    gpu,
                    &mut encoder,
                    &ds_plan,
                    &raw_out,
                    ext_origin,
                    region.origin,
                    region.size,
                )
            } else {
                let core = tail.take_border_tex(gpu.device, region.size);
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
                        texture: &core,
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
                core
            };
            tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                full_size,
                region.origin,
                region.size,
                &core_linear,
            )
        } else {
            // 裁剪出有效核心到 `region.size` 纹理，便于外壳统一按整帧尺寸读回与显示。
            let out_format = self.output_format();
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
            cropped
        };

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
            image_rect: [0, 0, region.size.width, region.size.height],
            date_stamp_rect: None,
            texture: out_tex,
            submission,
        })
    }

    /// 启用胶片边框时的 100% 局部视口渲染：坐标系为含边框画布 `full_canvas`。
    #[allow(clippy::too_many_arguments)]
    fn render_region_with_border(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        source: Size,
        comp_layout: CompositionLayout,
        full_canvas: Size,
        region: RenderRegion,
    ) -> Option<Rendered> {
        let eff_full = comp_layout.image_size;
        let is_identity = comp_layout.is_identity(source);
        let (cur_img_size, cur_canvas, cur_region) = match phase {
            Phase::Interactive => {
                let (num, den) = REGION_NEGATIVE_BUDGET;
                let budget = self.budget.min(self.negative_budget * num / den);
                let previous = self
                    .region_scale
                    .filter(|(fs, _)| *fs == full_canvas)
                    .map(|(_, s)| s);
                let scale = sticky_region_scale(region.size, budget, previous);
                if scale >= 1.0 {
                    (eff_full, full_canvas, region)
                } else {
                    self.region_scale = Some((full_canvas, scale));
                    let scaled_img = scaled_full_size(eff_full, scale);
                    let scaled_canvas =
                        border::compute_layout(scaled_img, &state.border).canvas_size;
                    let reg = scaled_region(region, full_canvas, scaled_canvas);
                    (scaled_img, scaled_canvas, reg)
                }
            }
            // 100% 时照片就是原尺寸；介于适应和 100% 之间时，照片按画布反推。
            Phase::Settled => {
                let img = border::fit_image_for_canvas(eff_full, full_canvas, &state.border);
                let canvas = border::compute_layout(img, &state.border).canvas_size;
                let reg = if canvas == full_canvas {
                    region
                } else {
                    // 取整差 1 px：换到实际画布上，外壳按返回的几何落位。
                    scaled_region(region, full_canvas, canvas)
                };
                (img, canvas, reg)
            }
        };

        let plan = self
            .tail
            .as_ref()
            .expect("调用前已检查 tail 存在")
            .plan(cur_img_size, state);

        let intersection = plan
            .layout
            .intersect_photo(cur_region.origin, cur_region.size);

        let mut photo_sub: Option<(wgpu::Texture, [u32; 2])> = None;
        if let Some((p_org, p_sz)) = intersection {
            if !is_identity {
                let v_src = comp_layout.virtual_source_size(source, cur_img_size);
                self.ensure_global_context(gpu, state, v_src);
                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("schedule-region-border-composed"),
                        });
                let composed_sub = self.render_composed_linear_tile(
                    gpu,
                    &mut encoder,
                    state,
                    source,
                    comp_layout,
                    cur_img_size,
                    p_org,
                    p_sz,
                    None,
                );
                let tail = self.tail.as_mut().expect("tail 存在");
                let stamped_sub = tail
                    .finish_plan(cur_img_size, state)
                    .filter(|p| p.intersects_region(p_org, p_sz))
                    .map(|p| {
                        tail.apply_finish(gpu, &mut encoder, &p, &composed_sub, p_org, p_org, p_sz)
                    });
                let eff_sub = stamped_sub.as_ref().unwrap_or(&composed_sub);
                let border_out = tail.take_border_tex(gpu.device, cur_region.size);
                tail.ensure_composer(gpu).record(
                    gpu,
                    &mut encoder,
                    &plan,
                    Some((eff_sub, p_org)),
                    cur_region.origin,
                    &border_out,
                );
                let encoded = tail.encode_linear(
                    gpu,
                    &mut encoder,
                    state,
                    cur_canvas,
                    cur_region.origin,
                    cur_region.size,
                    &border_out,
                );
                let submission = gpu.queue.submit([encoder.finish()]);
                return Some(Rendered {
                    seq,
                    phase,
                    geometry: RenderGeometry {
                        source: full_canvas,
                        size: cur_canvas,
                        tile_origin: cur_region.origin,
                        tile_size: Some(cur_region.size),
                    },
                    image_rect: [0, 0, cur_region.size.width, cur_region.size.height],
                    date_stamp_rect: None,
                    texture: encoded,
                    submission,
                });
            }
            self.ensure_global_context(gpu, state, cur_img_size);
            let halo = self.region_halo(source, state, cur_img_size);
            let (ext_origin, ext_size) = self.read_window(
                cur_img_size,
                RenderRegion {
                    origin: p_org,
                    size: p_sz,
                },
                halo,
            );
            self.region_window = Some((cur_img_size, ext_size));

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("schedule-region-border"),
                });
            let hit_input = self.region_input.as_ref().is_some_and(|(fs, org, sz, _)| {
                *fs == cur_img_size && *org == ext_origin && *sz == ext_size
            });
            if !hit_input {
                let tex = sized_texture(
                    self.region_input.take().map(|(_, _, _, t)| t),
                    &mut self.region_input_spare,
                    ext_size,
                    || InputTransform::create_output(gpu.device, ext_size),
                );
                self.record_source_region(gpu, &mut encoder, &tex, cur_img_size, ext_origin);
                self.region_input = Some((cur_img_size, ext_origin, ext_size, tex));
            }
            let tile_in = &self.region_input.as_ref().expect("刚刚建好").3;
            let params = RenderParams {
                state,
                geometry: RenderGeometry {
                    source,
                    size: cur_img_size,
                    tile_origin: ext_origin,
                    tile_size: Some(ext_size),
                },
                frame_seed: self.frame_seed,
            };
            let raw_out = self
                .pipeline
                .record(gpu, &params, &mut encoder, tile_in)
                .clone();

            let tail = self.tail.as_mut().expect("tail 存在");
            let stamped_sub = tail
                .finish_plan(cur_img_size, state)
                .filter(|p| p.intersects_region(p_org, p_sz))
                .map(|p| {
                    tail.apply_finish(gpu, &mut encoder, &p, &raw_out, ext_origin, p_org, p_sz)
                });
            let (photo_for_border, photo_border_origin) = match &stamped_sub {
                Some(tex) => (tex, p_org),
                None => (&raw_out, ext_origin),
            };
            let border_out = tail.take_border_tex(gpu.device, cur_region.size);
            tail.ensure_composer(gpu).record(
                gpu,
                &mut encoder,
                &plan,
                Some((photo_for_border, photo_border_origin)),
                cur_region.origin,
                &border_out,
            );
            let encoded = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                cur_canvas,
                cur_region.origin,
                cur_region.size,
                &border_out,
            );
            let submission = gpu.queue.submit([encoder.finish()]);
            return Some(Rendered {
                seq,
                phase,
                geometry: RenderGeometry {
                    source: full_canvas,
                    size: cur_canvas,
                    tile_origin: cur_region.origin,
                    tile_size: Some(cur_region.size),
                },
                image_rect: [0, 0, cur_region.size.width, cur_region.size.height],
                date_stamp_rect: None,
                texture: encoded,
                submission,
            });
        }

        // 纯边框局部视口：零胶片计算，直接合成边框并编码。
        let _ = &mut photo_sub;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-region-border-only"),
            });
        let tail = self.tail.as_mut().expect("tail 存在");
        let border_out = tail.take_border_tex(gpu.device, cur_region.size);
        tail.ensure_composer(gpu).record(
            gpu,
            &mut encoder,
            &plan,
            None,
            cur_region.origin,
            &border_out,
        );
        let encoded = tail.encode_linear(
            gpu,
            &mut encoder,
            state,
            cur_canvas,
            cur_region.origin,
            cur_region.size,
            &border_out,
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: RenderGeometry {
                source: full_canvas,
                size: cur_canvas,
                tile_origin: cur_region.origin,
                tile_size: Some(cur_region.size),
            },
            image_rect: [0, 0, cur_region.size.width, cur_region.size.height],
            date_stamp_rect: None,
            texture: encoded,
            submission,
        })
    }

    /// 原图对比渲染（按住 `\` 键）：跳过胶片模拟链路，用匹配负片曝光的输入转换直接生成原图，
    /// 并同步套用当前构图与外扩胶片边框，保证照片在原位纹丝不动、只把有效画面切回原图。
    #[allow(clippy::too_many_arguments)]
    pub fn render_original(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        source_color_space: &SourceColorSpace,
        display: Size,
        region: Option<RenderRegion>,
    ) -> Option<Rendered> {
        self.render_original_inner(
            gpu,
            seq,
            phase,
            state,
            Some(source_color_space),
            display,
            region,
        )
    }

    /// 使用当前源帧自带色彩配置（单平面照片或双平面 YUV 视频帧）执行原图对比渲染，
    /// 行为与 [`Self::render_original`] 完全一致，且原生支持 [`Self::set_yuv_frame`] 载入的视频帧。
    #[allow(clippy::too_many_arguments)]
    pub fn render_original_current(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        display: Size,
        region: Option<RenderRegion>,
    ) -> Option<Rendered> {
        self.render_original_inner(gpu, seq, phase, state, None, display, region)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_original_inner(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        override_cs: Option<&SourceColorSpace>,
        display: Size,
        region: Option<RenderRegion>,
    ) -> Option<Rendered> {
        let source = self.photo_size()?;
        let comp_layout = state.composition.layout_or_full(source);
        if !comp_layout.is_identity(source) {
            return self.render_original_composed(
                gpu,
                seq,
                phase,
                state,
                source,
                comp_layout,
                override_cs,
                display,
                region,
            );
        }
        let has_border = self.tail.is_some() && state.border.style != BorderStyle::None;
        let exposure_ev = state.film.effective_exposure();

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-original"),
            });

        let photo = self.photo.as_ref()?.clone();
        let yuv_input = self.yuv_input.as_ref();
        let tail = self.tail.as_mut()?;

        if let Some(region) = region {
            let full_layout = border::compute_layout(source, &state.border);
            let full_canvas = full_layout.canvas_size;
            if has_border {
                let plan = tail.plan(source, state);
                let border_out = tail.take_border_tex(gpu.device, region.size);
                if let Some((p_org, p_sz)) = plan.layout.intersect_photo(region.origin, region.size)
                {
                    let linear_sub = sized_texture(
                        tail.orig_linear.take(),
                        &mut tail.orig_linear_spare,
                        p_sz,
                        || InputTransform::create_output(gpu.device, p_sz),
                    );
                    record_original_input(
                        gpu,
                        &mut encoder,
                        &photo,
                        override_cs,
                        exposure_ev,
                        tail,
                        yuv_input,
                        &linear_sub,
                        Some((source, p_org)),
                    );
                    tail.ensure_composer(gpu).record(
                        gpu,
                        &mut encoder,
                        &plan,
                        Some((&linear_sub, p_org)),
                        region.origin,
                        &border_out,
                    );
                    tail.orig_linear = Some(linear_sub);
                } else {
                    tail.ensure_composer(gpu).record(
                        gpu,
                        &mut encoder,
                        &plan,
                        None,
                        region.origin,
                        &border_out,
                    );
                }
                let encoded = tail.encode_linear(
                    gpu,
                    &mut encoder,
                    state,
                    full_canvas,
                    region.origin,
                    region.size,
                    &border_out,
                );
                let submission = gpu.queue.submit([encoder.finish()]);
                return Some(Rendered {
                    seq,
                    phase,
                    geometry: RenderGeometry {
                        source: full_canvas,
                        size: full_canvas,
                        tile_origin: region.origin,
                        tile_size: Some(region.size),
                    },
                    image_rect: [0, 0, region.size.width, region.size.height],
                    date_stamp_rect: None,
                    texture: encoded,
                    submission,
                });
            }

            // 无边框局部原图
            let linear_sub = sized_texture(
                tail.orig_linear.take(),
                &mut tail.orig_linear_spare,
                region.size,
                || InputTransform::create_output(gpu.device, region.size),
            );
            record_original_input(
                gpu,
                &mut encoder,
                &photo,
                override_cs,
                exposure_ev,
                tail,
                yuv_input,
                &linear_sub,
                Some((source, region.origin)),
            );
            let encoded = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                source,
                region.origin,
                region.size,
                &linear_sub,
            );
            tail.orig_linear = Some(linear_sub);
            let submission = gpu.queue.submit([encoder.finish()]);
            return Some(Rendered {
                seq,
                phase,
                geometry: RenderGeometry {
                    source,
                    size: source,
                    tile_origin: region.origin,
                    tile_size: Some(region.size),
                },
                image_rect: [0, 0, region.size.width, region.size.height],
                date_stamp_rect: None,
                texture: encoded,
                submission,
            });
        }

        // 整幅原图
        let img_display = if has_border {
            border::fit_image_for_canvas(source, display, &state.border)
        } else {
            display
        };
        let img_size = fit(source, img_display, phase, self.budget);
        let linear_full = sized_texture(
            tail.orig_linear.take(),
            &mut tail.orig_linear_spare,
            img_size,
            || InputTransform::create_output(gpu.device, img_size),
        );
        record_original_input(
            gpu,
            &mut encoder,
            &photo,
            override_cs,
            exposure_ev,
            tail,
            yuv_input,
            &linear_full,
            None,
        );

        let (encoded, out_geom, image_rect) = if has_border {
            let plan = tail.plan(img_size, state);
            let canvas = plan.layout.canvas_size;
            let border_out = tail.take_border_tex(gpu.device, canvas);
            tail.ensure_composer(gpu).record(
                gpu,
                &mut encoder,
                &plan,
                Some((&linear_full, [0, 0])),
                [0, 0],
                &border_out,
            );
            let enc = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                canvas,
                [0, 0],
                canvas,
                &border_out,
            );
            let full_canvas = border::compute_layout(source, &state.border).canvas_size;
            (
                enc,
                RenderGeometry::full(full_canvas, canvas),
                plan.layout.image_rect(),
            )
        } else {
            let enc = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                img_size,
                [0, 0],
                img_size,
                &linear_full,
            );
            (
                enc,
                RenderGeometry::full(source, img_size),
                [0, 0, img_size.width, img_size.height],
            )
        };
        tail.orig_linear = Some(linear_full);
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: out_geom,
            image_rect,
            date_stamp_rect: None,
            texture: encoded,
            submission,
        })
    }

    /// 带非恒等构图的原图对比渲染（整幅与 100% 视口共用，严格对齐构图与边框）。
    #[allow(clippy::too_many_arguments)]
    fn render_original_composed(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        source: Size,
        comp_layout: CompositionLayout,
        override_cs: Option<&SourceColorSpace>,
        display: Size,
        region: Option<RenderRegion>,
    ) -> Option<Rendered> {
        let eff_full = comp_layout.image_size;
        let has_border = self.tail.is_some() && state.border.style != BorderStyle::None;
        let exposure_ev = state.film.effective_exposure();
        let photo = self.photo.as_ref()?.clone();
        self.tail.as_ref()?;

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-original-composed"),
            });

        if let Some(region) = region {
            let full_layout = border::compute_layout(eff_full, &state.border);
            let full_canvas = full_layout.canvas_size;
            if has_border {
                let plan = self.tail.as_ref().expect("已检查").plan(eff_full, state);
                let photo_sub = if let Some((p_org, p_sz)) =
                    plan.layout.intersect_photo(region.origin, region.size)
                {
                    let composed = self.render_original_composed_linear(
                        gpu,
                        &mut encoder,
                        &photo,
                        override_cs,
                        exposure_ev,
                        source,
                        comp_layout,
                        eff_full,
                        p_org,
                        p_sz,
                    );
                    Some((composed, p_org))
                } else {
                    None
                };
                let tail = self.tail.as_mut().expect("已检查");
                let border_out = tail.take_border_tex(gpu.device, region.size);
                tail.ensure_composer(gpu).record(
                    gpu,
                    &mut encoder,
                    &plan,
                    photo_sub.as_ref().map(|(t, o)| (t, *o)),
                    region.origin,
                    &border_out,
                );
                let encoded = tail.encode_linear(
                    gpu,
                    &mut encoder,
                    state,
                    full_canvas,
                    region.origin,
                    region.size,
                    &border_out,
                );
                let submission = gpu.queue.submit([encoder.finish()]);
                return Some(Rendered {
                    seq,
                    phase,
                    geometry: RenderGeometry {
                        source: full_canvas,
                        size: full_canvas,
                        tile_origin: region.origin,
                        tile_size: Some(region.size),
                    },
                    image_rect: [0, 0, region.size.width, region.size.height],
                    date_stamp_rect: None,
                    texture: encoded,
                    submission,
                });
            }

            let composed = self.render_original_composed_linear(
                gpu,
                &mut encoder,
                &photo,
                override_cs,
                exposure_ev,
                source,
                comp_layout,
                eff_full,
                region.origin,
                region.size,
            );
            let tail = self.tail.as_mut().expect("已检查");
            let encoded = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                eff_full,
                region.origin,
                region.size,
                &composed,
            );
            let submission = gpu.queue.submit([encoder.finish()]);
            return Some(Rendered {
                seq,
                phase,
                geometry: RenderGeometry {
                    source: eff_full,
                    size: eff_full,
                    tile_origin: region.origin,
                    tile_size: Some(region.size),
                },
                image_rect: [0, 0, region.size.width, region.size.height],
                date_stamp_rect: None,
                texture: encoded,
                submission,
            });
        }

        // 整幅构图原图
        let img_display = if has_border {
            border::fit_image_for_canvas(eff_full, display, &state.border)
        } else {
            display
        };
        let img_size = fit(eff_full, img_display, phase, self.budget);
        let composed = self.render_original_composed_linear(
            gpu,
            &mut encoder,
            &photo,
            override_cs,
            exposure_ev,
            source,
            comp_layout,
            img_size,
            [0, 0],
            img_size,
        );
        let tail = self.tail.as_mut().expect("已检查");
        let (encoded, out_geom, image_rect) = if has_border {
            let plan = tail.plan(img_size, state);
            let canvas = plan.layout.canvas_size;
            let border_out = tail.take_border_tex(gpu.device, canvas);
            tail.ensure_composer(gpu).record(
                gpu,
                &mut encoder,
                &plan,
                Some((&composed, [0, 0])),
                [0, 0],
                &border_out,
            );
            let enc = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                canvas,
                [0, 0],
                canvas,
                &border_out,
            );
            let full_canvas = border::compute_layout(eff_full, &state.border).canvas_size;
            (
                enc,
                RenderGeometry::full(full_canvas, canvas),
                plan.layout.image_rect(),
            )
        } else {
            let enc = tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                img_size,
                [0, 0],
                img_size,
                &composed,
            );
            (
                enc,
                RenderGeometry::full(eff_full, img_size),
                [0, 0, img_size.width, img_size.height],
            )
        };
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: out_geom,
            image_rect,
            date_stamp_rect: None,
            texture: encoded,
            submission,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_original_composed_linear(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        photo: &SourceFrame,
        override_cs: Option<&SourceColorSpace>,
        exposure_ev: f64,
        source: Size,
        comp_layout: CompositionLayout,
        cur_eff_size: Size,
        tile_origin: [u32; 2],
        tile_size: Size,
    ) -> wgpu::Texture {
        let v_src = comp_layout.virtual_source_size(source, cur_eff_size);
        let sample_plan =
            comp_layout.sample_plan(source, v_src, cur_eff_size, tile_origin, tile_size);
        let src_sz = sample_plan.src_core.size;
        let orig_sub = {
            let yuv_input = self.yuv_input.as_ref();
            let tail = self.tail.as_mut().expect("已检查 tail 存在");
            let tex = sized_texture(
                tail.orig_linear.take(),
                &mut tail.orig_linear_spare,
                src_sz,
                || InputTransform::create_output(gpu.device, src_sz),
            );
            record_original_input(
                gpu,
                encoder,
                photo,
                override_cs,
                exposure_ev,
                tail,
                yuv_input,
                &tex,
                Some((v_src, sample_plan.src_core.origin)),
            );
            tail.orig_linear = Some(tex.clone());
            tex
        };
        let composed_out = self.take_composed_tex(gpu.device, tile_size);
        let dispatch =
            CompositionDispatch::from_sample_plan(&sample_plan, sample_plan.src_core.origin);
        self.ensure_composer(gpu.device)
            .record(gpu, encoder, &dispatch, &orig_sub, &composed_out);
        composed_out
    }

    /// 裁剪模式全图旋转预览（EDIT-01 / D-46）：
    ///
    /// 渲染完整未裁原片经当前 `mirror_x + quarter_turns + straighten_degrees` 旋转后的外接画布
    /// （忽略裁剪遮罩与边框，外缘空白填充 `backdrop_linear`）。复用整幅未裁线性成片缓存，
    /// 拖动水平校正 / 旋转 / 镜像时跳过胶片流水线，仅执行单遍构图着色器与显示编码。
    #[allow(clippy::too_many_arguments)]
    pub fn render_crop_preview(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        display: Size,
        backdrop_linear: [f32; 3],
        clock: &RequestClock,
    ) -> Option<Rendered> {
        let source = self.photo_size()?;
        if phase == Phase::Settled && clock.is_superseded(seq) {
            return None;
        }
        let stage = state.composition.crop_stage_layout(source);
        let fitted_stage = fit_aspect_inside(stage.canvas_size, display);
        // 拖动水平校正时按交互预算（1536×960，D-35 / D-40）保 60–120 Hz 跟手，松手 Settled 立即补全至全视口分辨率。
        let out_budget = if phase == Phase::Interactive {
            self.budget.min(self.negative_budget)
        } else {
            self.budget
        };
        let out_size = fit(stage.canvas_size, fitted_stage, phase, out_budget);

        // 锁定与旋转角无关的未裁原片渲染尺寸：拖水平校正 -45°..+45° 或旋转 90° 时 100% 命中成片缓存。
        let max_side = display.width.max(display.height).max(1);
        let fitted_src = fit_aspect_inside(source, Size::new(max_side, max_side));
        let src_render_size = fit(source, fitted_src, Phase::Interactive, self.budget);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-crop-preview"),
            });

        let hit_uncropped = self.uncropped_filmed_cache.as_ref().and_then(|c| {
            (c.source_size == src_render_size
                && c.film == state.film
                && c.print == state.print
                && c.tone == state.tone
                && c.curve == state.curve
                && c.grain == state.grain)
                .then(|| c.texture.clone())
        });

        let filmed_uncropped = if let Some(tex) = hit_uncropped {
            tex
        } else {
            let cached_in = match self.cache.get(src_render_size) {
                Some(cached) => cached.clone(),
                None => {
                    let output = self.cache.insert(gpu.device, src_render_size).clone();
                    self.record_source_full(gpu, &mut encoder, &output);
                    self.ensure_halation_input(gpu, &mut encoder, src_render_size);
                    output
                }
            };
            self.prepare_global_context(gpu, &mut encoder, state, src_render_size);
            let params = RenderParams {
                state,
                geometry: RenderGeometry::full(source, src_render_size),
                frame_seed: self.frame_seed,
            };
            let tex = self
                .pipeline
                .record(gpu, &params, &mut encoder, &cached_in)
                .clone();
            let cache_tex = match self.uncropped_filmed_cache.take() {
                Some(prev) if prev.source_size == src_render_size => prev.texture,
                _ => CompositionComposer::create_output(gpu.device, src_render_size),
            };
            encoder.copy_texture_to_texture(
                tex.as_image_copy(),
                cache_tex.as_image_copy(),
                tex.size(),
            );
            self.uncropped_filmed_cache = Some(UncroppedFilmedCache {
                source_size: src_render_size,
                film: state.film.clone(),
                print: state.print.clone(),
                tone: state.tone.clone(),
                curve: state.curve.clone(),
                grain: state.grain,
                texture: cache_tex.clone(),
            });
            cache_tex
        };

        let scale_u = f64::from(stage.canvas_size.width) / f64::from(out_size.width.max(1));
        let scale_v = f64::from(stage.canvas_size.height) / f64::from(out_size.height.max(1));
        let scale_sx = f64::from(src_render_size.width) / f64::from(source.width.max(1));
        let scale_sy = f64::from(src_render_size.height) / f64::from(source.height.max(1));
        let [sx0, sy0] = stage.stage_to_source([0.5 * scale_u, 0.5 * scale_v]);
        let origin_00 = [sx0 * scale_sx, sy0 * scale_sy];
        let v_dx = [
            stage.dx[0] * scale_u * scale_sx,
            stage.dx[1] * scale_u * scale_sy,
        ];
        let v_dy = [
            stage.dy[0] * scale_v * scale_sx,
            stage.dy[1] * scale_v * scale_sy,
        ];

        let composed = self.take_composed_tex(gpu.device, out_size);
        let dispatch = CompositionDispatch::stage_preview(
            src_render_size,
            origin_00,
            v_dx,
            v_dy,
            backdrop_linear,
        );
        self.ensure_composer(gpu.device).record(
            gpu,
            &mut encoder,
            &dispatch,
            &filmed_uncropped,
            &composed,
        );

        let out_tex = if let Some(tail) = &mut self.tail {
            tail.encode_linear(
                gpu,
                &mut encoder,
                state,
                out_size,
                [0, 0],
                out_size,
                &composed,
            )
        } else {
            composed
        };
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: RenderGeometry::full(stage.canvas_size, out_size),
            image_rect: [0, 0, out_size.width, out_size.height],
            date_stamp_rect: None,
            texture: out_tex,
            submission,
        })
    }

    /// 整幅按 `full_size` 渲染时流水线要的单侧边距。
    fn region_halo(&self, source: Size, state: &EditState, full_size: Size) -> u32 {
        self.pipeline.total_halo(&RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
            frame_seed: self.frame_seed,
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
            if !self.pipeline.would_hit_cache_with_seed(
                size,
                full_size,
                origin,
                self.frame_seed,
                state,
            ) {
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

        let comp_layout = state.composition.layout_or_full(source);
        let is_identity = comp_layout.is_identity(source);

        // 启用边框且挂载了边框尾时：按含边框最终画布分块，纯边框图块跳过胶片管线。
        if self.tail.is_some() && state.border.style != BorderStyle::None {
            return self.render_tiled_with_border(
                gpu,
                seq,
                state,
                source,
                comp_layout,
                full_size,
                tile_size,
                clock,
                on_tile,
            );
        }

        if !is_identity {
            let v_src = comp_layout.virtual_source_size(source, full_size);
            self.ensure_global_context(gpu, state, v_src);
            let halo = self.region_halo(source, state, v_src);
            let max_core = comp_layout.max_tiled_source_core(v_src, tile_size);
            let fixed_ext = Size::new(
                min_window(max_core.width, halo, v_src.width),
                min_window(max_core.height, halo, v_src.height),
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
                    let core_size = Size::new(core_w, core_h);
                    let mut encoder =
                        gpu.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("schedule-tile-composed"),
                            });
                    let composed_tile = self.render_composed_linear_tile(
                        gpu,
                        &mut encoder,
                        state,
                        source,
                        comp_layout,
                        full_size,
                        [x, y],
                        core_size,
                        Some(fixed_ext),
                    );
                    let tile_tex = if let Some(tail) = &mut self.tail {
                        let stamped = tail
                            .finish_plan(full_size, state)
                            .filter(|p| p.intersects_region([x, y], core_size))
                            .map(|p| {
                                tail.apply_finish(
                                    gpu,
                                    &mut encoder,
                                    &p,
                                    &composed_tile,
                                    [x, y],
                                    [x, y],
                                    core_size,
                                )
                            });
                        let eff_tile = stamped.as_ref().unwrap_or(&composed_tile);
                        tail.encode_linear(
                            gpu,
                            &mut encoder,
                            state,
                            full_size,
                            [x, y],
                            core_size,
                            eff_tile,
                        )
                    } else {
                        composed_tile
                    };
                    let submission = gpu.queue.submit([encoder.finish()]);
                    let tile = TiledTile {
                        origin: [x, y],
                        core_size,
                        core_offset: [0, 0],
                        texture: tile_tex,
                        submission,
                    };
                    on_tile(&tile);
                    x += core_w;
                }
                y += core_h;
            }
            return true;
        }

        self.ensure_global_context(gpu, state, full_size);

        let full_params = RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
            frame_seed: self.frame_seed,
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
                let core_size = Size::new(core_w, core_h);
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
                self.record_source_region(gpu, &mut encoder, &tex, full_size, ext_origin);
                let tile_geom = RenderGeometry {
                    source,
                    size: full_size,
                    tile_origin: ext_origin,
                    tile_size: Some(ext_size),
                };
                let params = RenderParams {
                    state,
                    geometry: tile_geom,
                    frame_seed: self.frame_seed,
                };
                let raw_out = self
                    .pipeline
                    .record(gpu, &params, &mut encoder, &tex)
                    .clone();
                self.region_input = Some((full_size, ext_origin, ext_size, tex));

                let (tile_tex, out_offset) = if let Some(tail) = &mut self.tail {
                    // 仅当启用暗角或该块与日期印记包围盒相交（通常仅右下角 1–3 块）才运行 DateStampComposer；
                    // 其余绝大多数块完全零开销直通编码器，保持读取窗口恒为 ext_size 块块复用。
                    if let Some(ds_plan) = tail
                        .finish_plan(full_size, state)
                        .filter(|p| p.intersects_region([x, y], core_size))
                    {
                        let stamped = tail.apply_finish(
                            gpu,
                            &mut encoder,
                            &ds_plan,
                            &raw_out,
                            ext_origin,
                            [x, y],
                            core_size,
                        );
                        let encoded = tail.encode_linear(
                            gpu,
                            &mut encoder,
                            state,
                            full_size,
                            [x, y],
                            core_size,
                            &stamped,
                        );
                        (encoded, [0, 0])
                    } else {
                        let encoded = tail.encode_linear(
                            gpu,
                            &mut encoder,
                            state,
                            full_size,
                            ext_origin,
                            ext_size,
                            &raw_out,
                        );
                        (encoded, core_offset)
                    }
                } else {
                    (raw_out, core_offset)
                };

                let submission = gpu.queue.submit([encoder.finish()]);

                let tile = TiledTile {
                    origin: [x, y],
                    core_size,
                    core_offset: out_offset,
                    texture: tile_tex,
                    submission,
                };
                on_tile(&tile);
                x += core_w;
            }
            y += core_h;
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tiled_with_border(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        state: &EditState,
        source: Size,
        comp_layout: CompositionLayout,
        full_canvas: Size,
        tile_size: u32,
        clock: &RequestClock,
        mut on_tile: impl FnMut(&TiledTile),
    ) -> bool {
        let eff_full = comp_layout.image_size;
        let is_identity = comp_layout.is_identity(source);
        let full_border_canvas = border::compute_layout(eff_full, &state.border).canvas_size;
        let cur_eff = if full_canvas == full_border_canvas {
            eff_full
        } else {
            let guess = border::fit_image_for_canvas(eff_full, full_canvas, &state.border);
            let mut best = guess;
            let mut best_dist = i64::MAX;
            for dh in -2i64..=2 {
                for dw in -2i64..=2 {
                    let w =
                        (i64::from(guess.width) + dw).clamp(1, i64::from(eff_full.width)) as u32;
                    let h =
                        (i64::from(guess.height) + dh).clamp(1, i64::from(eff_full.height)) as u32;
                    let cand = Size::new(w, h);
                    if border::compute_layout(cand, &state.border).canvas_size == full_canvas {
                        let dist = dw * dw + dh * dh;
                        if dist < best_dist {
                            best_dist = dist;
                            best = cand;
                        }
                    }
                }
            }
            best
        };
        let plan = self
            .tail
            .as_ref()
            .expect("已检查 tail 存在")
            .plan(cur_eff, state);
        debug_assert_eq!(
            plan.layout.canvas_size, full_canvas,
            "带边框分块导出的 full_size 必须等于 BorderLayout::canvas_size"
        );
        let v_src = if is_identity {
            cur_eff
        } else {
            comp_layout.virtual_source_size(source, cur_eff)
        };
        self.ensure_global_context(gpu, state, v_src);
        let halo = self.region_halo(source, state, v_src);
        // 统一照片读取窗口尺寸（跨照片图块复用同一套中间纹理）
        let ext_size = if is_identity {
            Size::new(
                min_window(tile_size, halo, v_src.width),
                min_window(tile_size, halo, v_src.height),
            )
        } else {
            let max_core = comp_layout.max_tiled_source_core(v_src, tile_size);
            Size::new(
                min_window(max_core.width, halo, v_src.width),
                min_window(max_core.height, halo, v_src.height),
            )
        };

        let mut y = 0u32;
        while y < full_canvas.height {
            let core_h = tile_size.min(full_canvas.height - y);
            let mut x = 0u32;
            while x < full_canvas.width {
                if clock.is_superseded(seq) {
                    return false;
                }
                let core_w = tile_size.min(full_canvas.width - x);
                let core_size = Size::new(core_w, core_h);
                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("schedule-tile-border"),
                        });

                let encoded =
                    if let Some((p_org, p_sz)) = plan.layout.intersect_photo([x, y], core_size) {
                        let (photo_tex, photo_origin) = if is_identity {
                            let ext_origin = [
                                window_start(p_org[0], halo, v_src.width, ext_size.width),
                                window_start(p_org[1], halo, v_src.height, ext_size.height),
                            ];
                            let tex = sized_texture(
                                self.region_input.take().map(|(_, _, _, t)| t),
                                &mut self.region_input_spare,
                                ext_size,
                                || InputTransform::create_output(gpu.device, ext_size),
                            );
                            self.record_source_region(gpu, &mut encoder, &tex, v_src, ext_origin);
                            let params = RenderParams {
                                state,
                                geometry: RenderGeometry {
                                    source,
                                    size: v_src,
                                    tile_origin: ext_origin,
                                    tile_size: Some(ext_size),
                                },
                                frame_seed: self.frame_seed,
                            };
                            let raw_out = self
                                .pipeline
                                .record(gpu, &params, &mut encoder, &tex)
                                .clone();
                            self.region_input = Some((v_src, ext_origin, ext_size, tex));
                            (raw_out, ext_origin)
                        } else {
                            let composed_sub = self.render_composed_linear_tile(
                                gpu,
                                &mut encoder,
                                state,
                                source,
                                comp_layout,
                                cur_eff,
                                p_org,
                                p_sz,
                                Some(ext_size),
                            );
                            (composed_sub, p_org)
                        };

                        let tail = self.tail.as_mut().expect("tail 存在");
                        let stamped = tail
                            .finish_plan(cur_eff, state)
                            .filter(|p| p.intersects_region(p_org, p_sz))
                            .map(|p| {
                                tail.apply_finish(
                                    gpu,
                                    &mut encoder,
                                    &p,
                                    &photo_tex,
                                    photo_origin,
                                    p_org,
                                    p_sz,
                                )
                            });
                        let (border_in, border_in_origin) = match &stamped {
                            Some(tex) => (tex, p_org),
                            None => (&photo_tex, photo_origin),
                        };
                        let border_out = tail.take_border_tex(gpu.device, core_size);
                        tail.ensure_composer(gpu).record(
                            gpu,
                            &mut encoder,
                            &plan,
                            Some((border_in, border_in_origin)),
                            [x, y],
                            &border_out,
                        );
                        tail.encode_linear(
                            gpu,
                            &mut encoder,
                            state,
                            full_canvas,
                            [x, y],
                            core_size,
                            &border_out,
                        )
                    } else {
                        let tail = self.tail.as_mut().expect("tail 存在");
                        let border_out = tail.take_border_tex(gpu.device, core_size);
                        tail.ensure_composer(gpu).record(
                            gpu,
                            &mut encoder,
                            &plan,
                            None,
                            [x, y],
                            &border_out,
                        );
                        tail.encode_linear(
                            gpu,
                            &mut encoder,
                            state,
                            full_canvas,
                            [x, y],
                            core_size,
                            &border_out,
                        )
                    };

                let submission = gpu.queue.submit([encoder.finish()]);
                let tile = TiledTile {
                    origin: [x, y],
                    core_size,
                    core_offset: [0, 0],
                    texture: encoded,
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

/// 原图对比统一输入转换：单平面源走 `tail.orig_input` + 曝光偏移矩阵，双平面 YUV 源直接走 `YuvInputTransform`。
#[allow(clippy::too_many_arguments)]
fn record_original_input(
    gpu: Gpu<'_>,
    encoder: &mut wgpu::CommandEncoder,
    photo: &SourceFrame,
    override_cs: Option<&SourceColorSpace>,
    exposure_ev: f64,
    tail: &mut BorderTail,
    yuv_input: Option<&YuvInputTransform>,
    output: &wgpu::Texture,
    region: Option<(Size, [u32; 2])>,
) {
    match photo {
        SourceFrame::Single {
            texture,
            color_space,
        } => {
            let exposed_cs = override_cs
                .unwrap_or(color_space.as_ref())
                .with_exposure_ev(exposure_ev);
            let orig_input = match &mut tail.orig_input {
                Some(inp) => {
                    inp.set_color_space(gpu.queue, &exposed_cs);
                    inp
                }
                None => tail
                    .orig_input
                    .insert(InputTransform::new(gpu.device, &exposed_cs)),
            };
            match region {
                Some((full_size, origin)) => {
                    orig_input.transform_region(gpu, encoder, texture, output, full_size, origin);
                }
                None => {
                    orig_input.reset_region(gpu.queue);
                    orig_input.transform(gpu.device, encoder, texture, output);
                }
            }
        }
        SourceFrame::BiPlanarYuv { y, uv, spec } => {
            let yuv = yuv_input.expect("有 YUV 帧就有 YUV 输入转换");
            match region {
                Some((full_size, origin)) => {
                    yuv.transform_region(
                        gpu,
                        encoder,
                        y,
                        uv,
                        output,
                        *spec,
                        exposure_ev,
                        full_size,
                        origin,
                    );
                }
                None => {
                    yuv.transform(gpu, encoder, y, uv, output, *spec, exposure_ev);
                }
            }
        }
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
