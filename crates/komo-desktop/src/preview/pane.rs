//! 预览面板：支持适应视口、100% 物理 1:1 以及任意倍率自由缩放与自由拖动；把显示尺寸和编辑状态
//! 发给渲染线程，将返回的 `RenderImage` 精确映射到画布坐标并管理图集生命周期。
//!
//! - 初始打开处于「适应视口」（`ZoomMode::Fit`）：照片按比例缩放到正好放进视口（可以放大），
//!   居中，起点对齐物理像素。发给引擎的显示尺寸（`RenderRequest::display`）就是照片占的这块物理像素
//!   （架构第 3 节“渲染尺寸”，同时保证 `--bench` 固定物理视口精确对齐）。
//! - 自由缩放与拖动：支持鼠标滚轮、触控板双指捏合（以光标/捏合中心为锚点）和任意倍率下左键自由拖动；
//!   倍率 `< 0.95` 时复用已有的满分辨率整幅帧由 GPU 零延迟实时变换（缩放不重渲、颗粒不闪烁）；
//!   倍率 `>= 0.95` 时按当前视口覆盖的源图矩形向引擎请求 1:1 物理像素局部渲染（保留真实胶片颗粒与细节），
//!   当已有同参数的 `Settled` 1:1 局部帧完全覆盖新可见区域（如 100% 继续放大至 200%~800% 或在其内缩回/微移）时
//!   直接复用该帧零重渲；纯平移拖拽与连续滚轮/捏合缩放期间不再触发 `Interactive` 降分辨率重渲（保持已有 1:1 帧
//!   与整幅底图高刷跟手、颗粒不重洗，D-40 补充二），松手或停手 [`VIEWPORT_SETTLE`] 后直接发一次 `Settled` 1:1 补全。
//!   每帧按自身 `region` 精确落位，绝不跳动或拉伸错位。
//! - 拖窗口大小仍发 `Phase::Interactive`、停手 [`VIEWPORT_SETTLE`] 后发 `Phase::Settled` 补全。
//! - 每个新的 `RenderImage` 都有新的 `ImageId`，换帧后必须 `drop_image` 释放上一帧，防止图集泄漏。

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use komo_core::border;
use komo_core::composition::{Composition, CropHandle};
use komo_core::edit::EditState;
use komo_core::pipeline::Size;
use komo_core::schedule::{Phase, RenderRegion};

use super::renderer::{
    FrameReceiver, FrameTimes, PreviewRenderer, PreviewRequest, RenderedFrame, UploadedPhotoWaiter,
};
use crate::photo::Photo;
use crate::preview::GpuContext;
use crate::theme::StudioTokens;
use crate::ui::HistogramData;

/// 缩放倍率或缩放模式变化事件（供编辑器页头同步实时百分比显示，避免每帧画面到达都重排编辑器）。
#[derive(Clone, Copy, Debug)]
pub struct ZoomChanged;

/// 整幅预览帧更新直方图事件（仅通知独立轻量的直方图组件重绘，不触发整个编辑器重排）。
#[derive(Clone, Debug)]
pub struct HistogramUpdated(pub Option<HistogramData>);

/// 裁剪覆盖层拖动事件：实时将最新构图草稿回传给编辑器（不触发底图重渲，不记入撤销历史）。
#[derive(Clone, Copy, Debug)]
pub struct CropOverlayChanged(pub Composition);

/// 预览缩放模式：适应视口、100% 物理 1:1（UX-06）或自由缩放/平移状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    Fit,
    OneToOne,
    Custom,
}

/// 视口尺寸变化、滚轮缩放或拖动停止多久后发补全请求。
pub const VIEWPORT_SETTLE: Duration = Duration::from_millis(150);
/// 裁剪模式拖动角/边手柄松手后，取景窗平滑回中放大的动画时长。
const CROP_VIEW_ANIM: Duration = Duration::from_millis(200);

/// 最大放大倍率（800%，即 1 个源图像素占 8×8 屏幕物理像素）。
const MAX_ZOOM_SCALE: f64 = 8.0;
/// 切换到 1:1 源图渲染的倍率门槛（`>= 0.95` 时直接由引擎 1:1 渲染可见区域以保留真实颗粒）。
const REGION_RENDER_THRESHOLD: f64 = 0.95;

/// 新帧第一次画进图集时的记录，供测量使用。
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(feature = "bench"), allow(dead_code))]
pub struct PaintedFrame {
    pub seq: u64,
    pub size: (u32, u32),
    pub times: FrameTimes,
    /// 界面线程收到这一帧的时刻。
    pub received: Instant,
    /// 调用 `paint_image` 的时刻。
    pub upload_start: Instant,
    /// `paint_image` 的耗时：图集分配纹理并上传像素（Metal 上是 `replaceRegion`）。
    pub upload: Duration,
    /// `drop_image` 释放上一帧的耗时。
    pub release: Duration,
}

pub type PaintObserver = Box<dyn FnMut(&PaintedFrame)>;

/// 照片在视口里占的那块物理像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhotoRect {
    /// 左上角相对视口左上角的偏移（物理像素）。
    pub offset: (u32, u32),
    pub size: Size,
}

/// 照片适应视口时的物理缩放倍率（屏幕物理像素 / 源图物理像素）。
pub fn fit_scale_for(photo: Size, viewport: Size) -> f64 {
    (f64::from(viewport.width.max(1)) / f64::from(photo.width.max(1)))
        .min(f64::from(viewport.height.max(1)) / f64::from(photo.height.max(1)))
}

/// 照片按比例缩放到正好放进视口（可以放大），居中。宽高都至少 1 个像素。
pub fn fit_photo(photo: Size, viewport: Size) -> PhotoRect {
    let scale = fit_scale_for(photo, viewport);
    let fitted = |length: u32, limit: u32| {
        ((f64::from(length) * scale).round() as u32).clamp(1, limit.max(1))
    };
    let size = Size::new(
        fitted(photo.width, viewport.width),
        fitted(photo.height, viewport.height),
    );
    PhotoRect {
        offset: (
            viewport.width.saturating_sub(size.width) / 2,
            viewport.height.saturating_sub(size.height) / 2,
        ),
        size,
    }
}

/// 在给定缩放倍率与平移偏移（照片中心相对视口中心的屏幕物理像素偏移）下，
/// 计算视口覆盖到的源图可见子区域（用于 1:1 局部高精度渲染）。
pub fn visible_source_region(
    photo: Size,
    viewport: Size,
    scale: f64,
    pan_offset: (f64, f64),
) -> RenderRegion {
    let sw = f64::from(photo.width.max(1));
    let sh = f64::from(photo.height.max(1));
    let vw = f64::from(viewport.width.max(1));
    let vh = f64::from(viewport.height.max(1));
    let s = scale.max(1e-4);

    let photo_left = vw * 0.5 + pan_offset.0 - sw * s * 0.5;
    let photo_top = vh * 0.5 + pan_offset.1 - sh * s * 0.5;

    let x0 = ((0.0 - photo_left) / s).floor().clamp(0.0, sw - 1.0) as u32;
    let y0 = ((0.0 - photo_top) / s).floor().clamp(0.0, sh - 1.0) as u32;
    let x1 = ((vw - photo_left) / s)
        .ceil()
        .clamp(f64::from(x0) + 1.0, sw) as u32;
    let y1 = ((vh - photo_top) / s).ceil().clamp(f64::from(y0) + 1.0, sh) as u32;

    RenderRegion {
        origin: [x0, y0],
        size: Size::new((x1 - x0).max(1), (y1 - y0).max(1)),
    }
}

/// 倍率 `>= REGION_RENDER_THRESHOLD` 时按原图 1:1 渲染哪里：`(display, region)`。
///
/// 整张照片都看得见时渲染整幅（`region` 为 `None`）：小照片适应大窗口时倍率就已经超过门槛，
/// 只有整幅帧才统计直方图。
pub(super) fn one_to_one_view(
    source: Size,
    viewport: Size,
    scale: f64,
    pan_offset: (f64, f64),
) -> (Size, Option<RenderRegion>) {
    let region = visible_source_region(source, viewport, scale, pan_offset);
    (region.size, (region.size != source).then_some(region))
}

/// 判断 1:1 满分辨率源图区域 `outer` 是否完全覆盖 `inner`（用于放大或小幅平移时复用已有局部帧）。
fn region_contains(outer: RenderRegion, inner: RenderRegion) -> bool {
    let ox0 = outer.origin[0];
    let oy0 = outer.origin[1];
    let ox1 = ox0.saturating_add(outer.size.width);
    let oy1 = oy0.saturating_add(outer.size.height);
    let ix0 = inner.origin[0];
    let iy0 = inner.origin[1];
    let ix1 = ix0.saturating_add(inner.size.width);
    let iy1 = iy0.saturating_add(inner.size.height);
    ix0 >= ox0 && iy0 >= oy0 && ix1 <= ox1 && iy1 <= oy1
}

/// 判断新的预览请求 `next` 是否已完全被上一次发出的请求 `prev` 覆盖，无需重复渲染：
/// - 完全相同的请求直接去重；
/// - 上一次已是同照片、同参数、同对比模式的 `Settled` 满分辨率非裁剪请求时：
///   - 整幅预览：`display` 相同则覆盖后续任意 `Interactive` / `Settled` 缩放请求；
///   - 1:1 局部预览：`prev.region` 完全包含 `next.region` 时覆盖放大/回缩/微移请求。
fn request_covered_by(prev: &PreviewRequest, next: &PreviewRequest) -> bool {
    if prev == next {
        return true;
    }
    if prev.phase != Phase::Settled
        || prev.photo != next.photo
        || prev.state != next.state
        || prev.original != next.original
        || prev.crop_mode
        || next.crop_mode
    {
        return false;
    }
    match (prev.region, next.region) {
        (None, None) => prev.display == next.display,
        (Some(outer), Some(inner)) => region_contains(outer, inner),
        _ => false,
    }
}

/// 以视口内屏幕物理坐标 `anchor` 为缩放锚点，从 `old_scale` 缩放到 `new_scale` 时的新平移偏移。
pub fn zoom_pan_around_anchor(
    viewport: Size,
    anchor: (f64, f64),
    old_scale: f64,
    new_scale: f64,
    old_pan: (f64, f64),
) -> (f64, f64) {
    let ratio = new_scale / old_scale.max(1e-6);
    let dx = anchor.0 - f64::from(viewport.width) * 0.5;
    let dy = anchor.1 - f64::from(viewport.height) * 0.5;
    (dx - (dx - old_pan.0) * ratio, dy - (dy - old_pan.1) * ratio)
}

/// 严格贴合照片边界的防丢失约束：
/// - 某轴向照片尺寸小于等于视口时锁定居中（`0.0`），杜绝 Fit 态或单轴未超视口时拖偏；
/// - 超过视口时允许正好拖到画面边缘像素，不把大片空白拖进视野。
fn clamp_pan_offset(photo: Size, viewport: Size, scale: f64, pan: (f64, f64)) -> (f64, f64) {
    let pw = f64::from(photo.width) * scale;
    let ph = f64::from(photo.height) * scale;
    let vw = f64::from(viewport.width);
    let vh = f64::from(viewport.height);
    let max_x = ((pw - vw) * 0.5).max(0.0);
    let max_y = ((ph - vh) * 0.5).max(0.0);
    (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y))
}

pub struct PreviewPane {
    renderer: PreviewRenderer,
    /// 现在显示的照片：代号和原图尺寸。
    photo: Option<(u64, Size)>,
    next_photo: u64,
    /// 要显示的编辑状态（拖动中是临时值）。
    state: EditState,
    /// 是否正在按住对比原图（跳过胶片模拟链路）。
    show_original: bool,
    /// 当前缩放模式。
    zoom: ZoomMode,
    /// 当前物理缩放倍率（屏幕物理像素 / 源图物理像素）；`ZoomMode::Fit` 下由视口实时推导。
    scale: f64,
    /// 照片中心相对视口中心的屏幕物理像素偏移；`ZoomMode::Fit` 下恒为 `(0.0, 0.0)`。
    pan_offset: (f64, f64),
    /// 鼠标左键拖动平移状态：(按下时的逻辑坐标, 按下时的 pan_offset)。
    drag_pan: Option<(Point<Pixels>, (f64, f64))>,
    /// 是否处于裁剪交互模式（显示旋转/镜像后的完整原片与可交互裁剪框）。
    crop_mode: bool,
    /// 裁剪模式下画面外缘填充的线性工作空间背景色（与观片舱中性衬底匹配）。
    crop_backdrop_linear: [f32; 3],
    /// 水平校正滑块拖动中显示高密度对齐网格。
    crop_fine_grid: bool,
    /// 裁剪框/手柄正在进行中的拖动状态。
    crop_drag: Option<CropDragState>,
    /// 裁剪模式下鼠标当前悬停命中的手柄（用于切换精准光标样式）。
    crop_hover: Option<CropHandle>,
    /// 裁剪模式取景窗当前冻结的归一化舞台参考框（拖角/边手柄时锁死底图不动）。
    crop_view_rect: Option<[f64; 4]>,
    /// 裁剪模式拖角/边松手后取景窗平滑回中动画：(起点参考框, 起始时刻)。
    crop_view_anim: Option<([f64; 4], Instant)>,
    /// 最近一次布局得到的视口物理像素尺寸、缩放因子与逻辑边界。
    viewport: Option<Size>,
    dpr: f64,
    /// `ZoomMode::Fit` 适应视口时的四周装裱呼吸留白（逻辑像素；基准测试固定物理视口模式下为 `0.0`）。
    fit_padding_px: f32,
    bounds: Option<Bounds<Pixels>>,
    /// 上一次发出的请求，完全一样的不重发。
    requested: Option<PreviewRequest>,
    /// 视口变化、滚轮或拖动后等停手再发补全请求。
    settle: Option<Task<()>>,
    /// 最新收到、要显示的一帧。
    current: Option<Received>,
    /// 局部 1:1 渲染期间保留的上一张整幅帧：用于快速平移与退回适应视口时的无缝衬底，
    /// 避免在整幅新帧尚未到达前只显示中间局部区域或边缘露黑。
    backdrop_full: Option<RenderedFrame>,
    /// `backdrop_full` 是否已上传进图集（决定释放时是否需要 `drop_image`）。
    backdrop_in_atlas: bool,
    /// 已经画进图集的那一帧；换帧后送入延迟释放队列。
    in_atlas: Option<Arc<RenderImage>>,
    /// 单调递增的绘制帧计数，用于延迟 2 帧再调用 `window.drop_image`，避免 Metal 三重缓冲
    /// 在途命令仍引用共享图集页（≤ 1024×1024）时被 `replaceRegion` 提前覆写。
    paint_tick: u64,
    retire_queue: VecDeque<(u64, Arc<RenderImage>)>,
    observer: Option<PaintObserver>,
    _receive: Task<()>,
}

#[derive(Clone, Copy)]
struct CropDragState {
    handle: CropHandle,
    start_pos: Point<Pixels>,
    start_comp: Composition,
    stage_size: gpui_kit::Size<Pixels>,
}

struct Received {
    frame: RenderedFrame,
    received: Instant,
}

impl EventEmitter<ZoomChanged> for PreviewPane {}
impl EventEmitter<HistogramUpdated> for PreviewPane {}
impl EventEmitter<CropOverlayChanged> for PreviewPane {}

impl PreviewPane {
    pub fn new(renderer: PreviewRenderer, frames: FrameReceiver, cx: &mut Context<Self>) -> Self {
        let receive = cx.spawn(async move |this, cx| {
            while let Some(frame) = frames.next().await {
                let received = Instant::now();
                let accepted = this.update(cx, |pane, cx| {
                    // 换照片或切换裁剪模式以后，旧照片或旧模式的异步滞后帧不再画，杜绝错位闪烁。
                    if pane.photo.map(|(id, _)| id) == Some(frame.photo)
                        && frame.crop_mode == pane.crop_mode
                    {
                        if let Some(hist) = frame.histogram.clone() {
                            cx.emit(HistogramUpdated(Some(hist)));
                        }
                        if frame.region.is_none() || frame.crop_mode {
                            pane.clear_backdrop();
                        } else if pane.backdrop_full.is_none()
                            && let Some(prev) = pane.current.take()
                            && prev.frame.region.is_none()
                            && !prev.frame.crop_mode
                        {
                            if pane.in_atlas.as_ref().map(|img| img.id) == Some(prev.frame.image.id)
                            {
                                pane.in_atlas = None;
                                pane.backdrop_in_atlas = true;
                            }
                            pane.backdrop_full = Some(prev.frame);
                        }
                        pane.current = Some(Received { frame, received });
                        cx.notify();
                    }
                });
                if accepted.is_err() {
                    break;
                }
            }
        });
        Self {
            renderer,
            photo: None,
            next_photo: 0,
            state: EditState::default(),
            show_original: false,
            zoom: ZoomMode::Fit,
            scale: 1.0,
            pan_offset: (0.0, 0.0),
            drag_pan: None,
            crop_mode: false,
            crop_backdrop_linear: [0.02, 0.02, 0.02],
            crop_fine_grid: false,
            crop_drag: None,
            crop_hover: None,
            crop_view_rect: None,
            crop_view_anim: None,
            viewport: None,
            dpr: 1.0,
            fit_padding_px: 0.0,
            bounds: None,
            requested: None,
            settle: None,
            current: None,
            backdrop_full: None,
            backdrop_in_atlas: false,
            in_atlas: None,
            paint_tick: 0,
            retire_queue: VecDeque::new(),
            observer: None,
            _receive: receive,
        }
    }

    /// 设置适应视口时的四周装裱呼吸边距（逻辑像素；基准测试时保持 `0.0`）。
    pub fn set_fit_padding(&mut self, padding_px: f32) {
        self.fit_padding_px = padding_px.max(0.0);
    }

    /// 当前构图并含边框后的画布满分辨率尺寸（默认构图且无边框时即原图尺寸）。
    fn canvas_size(&self) -> Option<Size> {
        let (_, photo_size) = self.photo?;
        let effective = self.state.composition.effective_size(photo_size);
        Some(border::compute_layout(effective, &self.state.border).canvas_size)
    }

    /// 换照片，按 `state` 显示，回到适应视口模式并居中。
    pub fn open(&mut self, photo: Photo, state: EditState, cx: &mut Context<Self>) {
        self.next_photo += 1;
        self.show_original = false;
        self.crop_mode = false;
        self.crop_fine_grid = false;
        self.crop_drag = None;
        self.crop_hover = None;
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        self.zoom = ZoomMode::Fit;
        self.pan_offset = (0.0, 0.0);
        self.drag_pan = None;
        let effective = state.composition.effective_size(photo.size);
        let canvas = border::compute_layout(effective, &state.border).canvas_size;
        self.scale = self
            .viewport
            .map(|vp| self.fit_scale_in(canvas, vp))
            .unwrap_or(1.0);
        self.photo = Some((self.next_photo, photo.size));
        self.state = state;
        self.settle = None;
        self.clear_backdrop();
        if let Some(prev) = self.in_atlas.take() {
            self.retire_image(prev);
        }
        self.current = None;
        let request = self.make_request(Phase::Settled);
        self.requested = request.clone();
        self.renderer.open(photo, self.next_photo, request);
        cx.emit(HistogramUpdated(None));
        cx.emit(ZoomChanged);
        cx.notify();
    }

    /// 当前打开照片的内部代号。
    pub fn photo_id(&self) -> Option<u64> {
        self.photo.map(|(id, _)| id)
    }

    /// 共享 GPU 上下文。
    pub fn gpu(&self) -> Arc<GpuContext> {
        self.renderer.gpu()
    }

    /// 跨线程等待已上传原图纹理的句柄。
    pub fn uploaded_waiter(&self) -> UploadedPhotoWaiter {
        self.renderer.uploaded_waiter()
    }

    /// 当前缩放模式。
    pub fn zoom(&self) -> ZoomMode {
        self.zoom
    }

    /// 当前是否正在按住查看原图。
    pub fn showing_original(&self) -> bool {
        self.show_original
    }

    /// 切换按住查看原图状态：按下立即切到原图，松开立即恢复当前胶片效果（裁剪模式下忽略）。
    pub fn set_show_original(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.photo.is_none() || self.crop_mode || self.show_original == show {
            return;
        }
        self.show_original = show;
        self.clear_backdrop();
        self.request(Phase::Settled);
        cx.notify();
    }

    /// 进入或退出裁剪交互模式（EDIT-01）：
    /// - 进入时关闭原图对比，切换为 `render_crop_preview` 展示完整原片与可交互裁剪框；
    /// - 退出时自动复位至适应视口并居中展示构图后的最终有效画面。
    pub fn set_crop_mode(
        &mut self,
        active: bool,
        state: EditState,
        backdrop: Hsla,
        cx: &mut Context<Self>,
    ) {
        self.crop_backdrop_linear = hsla_to_linear_rgb(backdrop);
        let mode_changed = self.crop_mode != active;
        self.crop_mode = active;
        self.crop_fine_grid = false;
        self.crop_drag = None;
        self.crop_hover = None;
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        self.drag_pan = None;
        self.settle = None;
        if active {
            self.show_original = false;
        }
        self.state = state;
        if mode_changed {
            self.clear_backdrop();
            if let Some(prev) = self.in_atlas.take() {
                self.retire_image(prev);
            }
            self.current = None;
            self.requested = None;
        }
        if !active {
            self.zoom = ZoomMode::Fit;
            self.pan_offset = (0.0, 0.0);
            if let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) {
                self.scale = self.fit_scale_in(source, viewport);
            }
            cx.emit(ZoomChanged);
        }
        self.request(Phase::Settled);
        cx.notify();
    }

    /// 裁剪模式下更新草稿状态与水平校正辅助网格显示状态。
    /// 纯拖动裁剪框或切换比例时仅重绘矢量覆盖层，底层纹理完全复用（零 GPU 重渲）。
    pub fn update_crop_draft(
        &mut self,
        state: EditState,
        phase: Phase,
        fine_grid: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.crop_mode {
            return;
        }
        self.crop_fine_grid = fine_grid;
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        self.state = state;
        self.request(phase);
        cx.notify();
    }

    /// 裁剪模式下以裁剪框中心为锚点按倍率阶梯缩放框下底图（供 `⌘+` / `⌘-` 使用）。
    pub fn crop_zoom_step(&mut self, factor: f64, cx: &mut Context<Self>) {
        if !self.crop_mode {
            return;
        }
        let Some((_, photo_size)) = self.photo else {
            return;
        };
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        let next = self
            .state
            .composition
            .apply_stage_zoom(photo_size, factor, [0.5, 0.5]);
        if next != self.state.composition {
            self.state.composition = next;
            cx.emit(CropOverlayChanged(next));
            cx.notify();
        }
    }

    /// 裁剪模式下将框下底图缩回当前比例与角度下的最大完整画幅（供 `⌘0` 使用）。
    pub fn crop_zoom_fit(&mut self, cx: &mut Context<Self>) {
        self.crop_zoom_step(1e-4, cx);
    }

    /// 同步观片舱中性衬底色（切换主题或衬底档位时更新裁剪旋转底色）。
    pub fn set_crop_backdrop(&mut self, backdrop: Hsla, cx: &mut Context<Self>) {
        let linear = hsla_to_linear_rgb(backdrop);
        if self.crop_backdrop_linear == linear {
            return;
        }
        self.crop_backdrop_linear = linear;
        if self.crop_mode {
            self.request(Phase::Settled);
            cx.notify();
        }
    }

    /// 当前实际显示倍率百分比（如 `100` 表示 100% 物理 1:1）；无照片时为 `None`。
    pub fn zoom_percent(&self) -> Option<u32> {
        let source = self.canvas_size()?;
        let s = self.effective_scale(source);
        Some((s * 100.0).round().max(1.0) as u32)
    }

    /// 复位到「适应视口」并居中。
    pub fn set_zoom_fit(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.canvas_size() else {
            return;
        };
        self.zoom = ZoomMode::Fit;
        self.pan_offset = (0.0, 0.0);
        self.drag_pan = None;
        if let Some(vp) = self.viewport {
            self.scale = self.fit_scale_in(source, vp);
        }
        self.settle = None;
        self.request(Phase::Settled);
        cx.emit(ZoomChanged);
        cx.notify();
    }

    /// 切换到「100% 物理 1:1 像素」并居中。
    pub fn set_zoom_one_to_one(&mut self, cx: &mut Context<Self>) {
        if self.photo.is_none() {
            return;
        }
        self.zoom = ZoomMode::OneToOne;
        self.scale = 1.0;
        self.pan_offset = (0.0, 0.0);
        self.drag_pan = None;
        self.settle = None;
        self.request(Phase::Settled);
        cx.emit(ZoomChanged);
        cx.notify();
    }

    /// 切换适应视口 ↔ 100% 物理 1:1 视图（UX-06）。
    pub fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if self.photo.is_none() {
            return;
        }
        if self.zoom == ZoomMode::Fit {
            self.set_zoom_one_to_one(cx);
        } else {
            self.set_zoom_fit(cx);
        }
    }

    /// 以视口中心为锚点按倍率阶梯缩放（供 `⌘+` / `⌘-` 使用）。
    pub fn zoom_step(&mut self, factor: f64, cx: &mut Context<Self>) {
        let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) else {
            return;
        };
        if !factor.is_finite() || (factor - 1.0).abs() < 1e-5 {
            return;
        }
        let old_scale = self.effective_scale(source);
        let new_scale = (old_scale * factor).clamp(self.min_scale(source), MAX_ZOOM_SCALE);
        if (new_scale - old_scale).abs() < 1e-6 {
            return;
        }
        let center = (
            f64::from(viewport.width) * 0.5,
            f64::from(viewport.height) * 0.5,
        );
        let new_pan =
            zoom_pan_around_anchor(viewport, center, old_scale, new_scale, self.pan_offset);
        self.scale = new_scale;
        self.pan_offset = clamp_pan_offset(source, viewport, new_scale, new_pan);
        self.sync_zoom_mode(source);
        self.settle = None;
        self.request(Phase::Settled);
        cx.emit(ZoomChanged);
        cx.notify();
    }

    /// 当前是否允许平移画布：仅在非裁剪模式、非 Fit 状态且画面宽高至少有一侧超出视口时可平移。
    pub fn can_pan(&self) -> bool {
        if self.crop_mode {
            return false;
        }
        let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) else {
            return false;
        };
        if self.zoom == ZoomMode::Fit {
            return false;
        }
        let scale = self.effective_scale(source);
        let pw = f64::from(source.width) * scale;
        let ph = f64::from(source.height) * scale;
        pw > f64::from(viewport.width) + 1.0 || ph > f64::from(viewport.height) + 1.0
    }

    /// 按 `state` 显示：拖动中发 [`Phase::Interactive`]，松手、撤销、重做发 [`Phase::Settled`]。
    pub fn show(&mut self, state: EditState, phase: Phase) {
        if self.state != state {
            self.clear_backdrop();
        }
        self.state = state;
        if let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) {
            if self.zoom == ZoomMode::Fit {
                self.scale = self.fit_scale_in(source, viewport);
                self.pan_offset = (0.0, 0.0);
            } else {
                self.pan_offset = clamp_pan_offset(source, viewport, self.scale, self.pan_offset);
            }
        }
        self.request(phase);
    }

    /// 测量用：每当一帧第一次画进图集时回调。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn set_observer(&mut self, observer: Option<PaintObserver>) {
        self.observer = observer;
    }

    /// 照片在视口里占的物理像素尺寸；还没有照片或还没布局时为 `None`。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn display_size(&self) -> Option<Size> {
        let photo = self.canvas_size()?;
        Some(self.fit_rect_in(photo, self.viewport?).size)
    }

    fn fit_inner_viewport(&self, viewport: Size) -> (Size, u32) {
        if self.fit_padding_px <= 0.0 {
            return (viewport, 0);
        }
        let pad = (f64::from(self.fit_padding_px) * self.dpr).round().max(0.0) as u32;
        let max_pad = viewport.width.min(viewport.height) / 4;
        let pad = pad.min(max_pad);
        let inner = Size::new(
            viewport.width.saturating_sub(pad * 2).max(1),
            viewport.height.saturating_sub(pad * 2).max(1),
        );
        (inner, pad)
    }

    fn fit_scale_in(&self, photo: Size, viewport: Size) -> f64 {
        let (inner, _) = self.fit_inner_viewport(viewport);
        fit_scale_for(photo, inner)
    }

    fn fit_rect_in(&self, photo: Size, viewport: Size) -> PhotoRect {
        let (inner, pad) = self.fit_inner_viewport(viewport);
        let rect = fit_photo(photo, inner);
        PhotoRect {
            offset: (rect.offset.0 + pad, rect.offset.1 + pad),
            size: rect.size,
        }
    }

    /// 已经显示过至少一帧。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn has_displayed_frame(&self) -> bool {
        self.in_atlas.is_some() || self.backdrop_in_atlas
    }

    fn retire_image(&mut self, image: Arc<RenderImage>) {
        self.retire_queue.push_back((self.paint_tick, image));
    }

    fn clear_backdrop(&mut self) {
        if let Some(backdrop) = self.backdrop_full.take()
            && self.backdrop_in_atlas
        {
            self.retire_image(backdrop.image);
        }
        self.backdrop_in_atlas = false;
    }

    fn drain_retired(&mut self, window: &mut Window) {
        while let Some(&(retired_at, _)) = self.retire_queue.front() {
            if self.paint_tick.wrapping_sub(retired_at) < 2 {
                break;
            }
            if let Some((_, old)) = self.retire_queue.pop_front()
                && let Err(error) = window.drop_image(old)
            {
                log::error!("从图集释放旧预览帧失败: {error:#}");
            }
        }
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn superseded_frames(&self) -> u64 {
        self.renderer.superseded_frames()
    }

    /// 预览区在窗口里的位置（逻辑像素），基准测试拖动照片用。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn rendered_frames(&self) -> u64 {
        self.renderer.rendered_frames()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn discarded_frames(&self) -> u64 {
        self.renderer.discarded_frames()
    }

    fn effective_scale(&self, source: Size) -> f64 {
        if self.zoom == ZoomMode::Fit {
            self.viewport
                .map(|vp| self.fit_scale_in(source, vp))
                .unwrap_or(self.scale)
        } else {
            self.scale
        }
    }

    fn min_scale(&self, source: Size) -> f64 {
        let fit = self
            .viewport
            .map(|vp| self.fit_scale_in(source, vp))
            .unwrap_or(0.25);
        (fit * 0.25).clamp(0.02, 0.1)
    }

    fn sync_zoom_mode(&mut self, source: Size) {
        let fit = self
            .viewport
            .map(|vp| self.fit_scale_in(source, vp))
            .unwrap_or(1.0);
        let centered = self.pan_offset.0.abs() < 0.5 && self.pan_offset.1.abs() < 0.5;
        if centered && (self.scale - fit).abs() / fit.max(1e-6) < 0.005 {
            self.zoom = ZoomMode::Fit;
            self.scale = fit;
            self.pan_offset = (0.0, 0.0);
        } else if (self.scale - 1.0).abs() < 0.005 {
            self.zoom = ZoomMode::OneToOne;
            self.scale = 1.0;
        } else {
            self.zoom = ZoomMode::Custom;
        }
    }

    fn schedule_settle(&mut self, cx: &mut Context<Self>) {
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VIEWPORT_SETTLE).await;
            let _ = this.update(cx, |pane, _| pane.request(Phase::Settled));
        }));
    }

    fn set_viewport(&mut self, viewport: Size, dpr: f64, cx: &mut Context<Self>) {
        if self.viewport == Some(viewport) && (self.dpr - dpr).abs() < 1e-6 {
            return;
        }
        let first = self.viewport.is_none();
        self.viewport = Some(viewport);
        self.dpr = dpr.max(0.5);
        if let Some(source) = self.canvas_size() {
            if self.zoom == ZoomMode::Fit {
                self.scale = self.fit_scale_in(source, viewport);
                self.pan_offset = (0.0, 0.0);
                cx.emit(ZoomChanged);
            } else {
                self.pan_offset = clamp_pan_offset(source, viewport, self.scale, self.pan_offset);
            }
        }
        if first {
            self.request(Phase::Settled);
            return;
        }
        // 拖窗口大小算拖动中；停下来以后补全。
        self.request_interactive_with_settle(cx);
    }

    fn make_request(&self, phase: Phase) -> Option<PreviewRequest> {
        let (photo, _) = self.photo?;
        let viewport = self.viewport?;
        if viewport.width == 0 || viewport.height == 0 {
            return None;
        }
        if self.crop_mode {
            let (inner, _) = self.fit_inner_viewport(viewport);
            // 裁剪模式底图只取决于角度、90° 旋转、镜像与调色，不含裁剪框与边框：
            // 剥离 crop / aspect / border 后，`PreviewPane::request` 自动去重，拖动裁剪框零 GPU 重渲。
            let mut req_state = self.state.clone();
            req_state.composition.crop = [0.0, 0.0, 1.0, 1.0];
            req_state.composition.aspect = None;
            req_state.border.style = komo_core::edit::BorderStyle::None;
            return Some(PreviewRequest {
                phase,
                state: req_state,
                display: inner,
                region: None,
                photo,
                original: false,
                crop_mode: true,
                crop_backdrop_linear: self.crop_backdrop_linear,
            });
        }
        let source = self.canvas_size()?;
        let scale = self.effective_scale(source);
        let (display, region) = if scale >= REGION_RENDER_THRESHOLD {
            one_to_one_view(source, viewport, scale, self.pan_offset)
        } else {
            (self.fit_rect_in(source, viewport).size, None)
        };
        Some(PreviewRequest {
            phase,
            state: self.state.clone(),
            display,
            region,
            photo,
            original: self.show_original,
            crop_mode: false,
            crop_backdrop_linear: [0.0, 0.0, 0.0],
        })
    }

    /// 发送渲染请求；若与上一次请求等价或已被已有的 `Settled` 满分辨率帧完全覆盖，则跳过并返回 `false`。
    fn request(&mut self, phase: Phase) -> bool {
        let Some(request) = self.make_request(phase) else {
            return false;
        };
        if self
            .requested
            .as_ref()
            .is_some_and(|prev| request_covered_by(prev, &request))
        {
            return false;
        }
        self.requested = Some(request.clone());
        self.renderer.request(request);
        true
    }

    /// 交互调窗时请求低延迟帧并在停手后补全；若已命中 `Settled` 帧复用则零请求且不起定时器。
    fn request_interactive_with_settle(&mut self, cx: &mut Context<Self>) {
        if self.request(Phase::Interactive)
            || self
                .requested
                .as_ref()
                .is_some_and(|prev| prev.phase == Phase::Interactive)
        {
            self.schedule_settle(cx);
        }
    }

    /// 连续缩放或触控板平移期间（D-40 补充二）：不发降分辨率 `Interactive` 重渲，保持已有画面高刷变换、
    /// 颗粒不重洗；仅在目标 `Settled` 帧尚未被已有满分辨率请求覆盖时安排停手补全定时器。
    fn schedule_settle_if_needed(&mut self, cx: &mut Context<Self>) {
        let Some(settled) = self.make_request(Phase::Settled) else {
            return;
        };
        if self
            .requested
            .as_ref()
            .is_some_and(|prev| request_covered_by(prev, &settled))
        {
            self.settle = None;
            return;
        }
        self.schedule_settle(cx);
    }

    fn apply_zoom_factor(
        &mut self,
        factor: f64,
        anchor_window_pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(source), Some(viewport), Some(bounds)) =
            (self.canvas_size(), self.viewport, self.bounds)
        else {
            return;
        };
        if !factor.is_finite() || (factor - 1.0).abs() < 1e-5 {
            return;
        }
        let old_scale = self.effective_scale(source);
        let new_scale = (old_scale * factor).clamp(self.min_scale(source), MAX_ZOOM_SCALE);
        if (new_scale - old_scale).abs() < 1e-6 {
            return;
        }

        let dpr = f64::from(window.scale_factor());
        let anchor = (
            f64::from((anchor_window_pos.x - bounds.origin.x).as_f32()) * dpr,
            f64::from((anchor_window_pos.y - bounds.origin.y).as_f32()) * dpr,
        );
        let new_pan =
            zoom_pan_around_anchor(viewport, anchor, old_scale, new_scale, self.pan_offset);
        self.scale = new_scale;
        self.pan_offset = clamp_pan_offset(source, viewport, new_scale, new_pan);
        self.sync_zoom_mode(source);

        self.schedule_settle_if_needed(cx);
        cx.emit(ZoomChanged);
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.crop_mode {
            match event.delta {
                // 鼠标滚轮（离散行滚动）：以光标为锚点缩放框下底图，裁剪框稳稳居中不动。
                ScrollDelta::Lines(delta) => {
                    let factor = (f64::from(delta.y) * 0.14).exp();
                    self.apply_crop_zoom(factor, event.position, window, cx);
                }
                // 触控板双指精密滑动：按住 ⌘/Ctrl 时缩放底图；否则直接平移框下底图。
                ScrollDelta::Pixels(delta) => {
                    if event.modifiers.platform || event.modifiers.control {
                        let factor = (f64::from(delta.y.as_f32()) * 0.0045).exp();
                        self.apply_crop_zoom(factor, event.position, window, cx);
                    } else {
                        self.apply_crop_pan_logical(
                            f64::from(delta.x.as_f32()),
                            f64::from(delta.y.as_f32()),
                            window,
                            cx,
                        );
                    }
                }
            }
            return;
        }
        let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) else {
            return;
        };
        match event.delta {
            // 鼠标滚轮（离散行滚动）：保持以光标为锚点缩放。
            ScrollDelta::Lines(delta) => {
                let factor = (f64::from(delta.y) * 0.14).exp();
                self.apply_zoom_factor(factor, event.position, window, cx);
            }
            // 触控板双指精密滑动（像素滚动）：按住 ⌘/Ctrl 时缩放；否则仅在放大超出视口时平滑平移画布。
            ScrollDelta::Pixels(delta) => {
                if event.modifiers.platform || event.modifiers.control {
                    let factor = (f64::from(delta.y.as_f32()) * 0.0045).exp();
                    self.apply_zoom_factor(factor, event.position, window, cx);
                } else if self.can_pan() {
                    let dpr = f64::from(window.scale_factor());
                    let dx = f64::from(delta.x.as_f32()) * dpr;
                    let dy = f64::from(delta.y.as_f32()) * dpr;
                    let scale = self.effective_scale(source);
                    self.scale = scale;
                    self.pan_offset = clamp_pan_offset(
                        source,
                        viewport,
                        scale,
                        (self.pan_offset.0 + dx, self.pan_offset.1 + dy),
                    );
                    self.sync_zoom_mode(source);
                    if scale >= REGION_RENDER_THRESHOLD {
                        self.schedule_settle_if_needed(cx);
                    }
                    cx.notify();
                }
            }
        }
    }

    fn on_pinch(&mut self, event: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.photo.is_none() {
            return;
        }
        let factor = (1.0 + f64::from(event.delta)).clamp(0.5, 2.0);
        if self.crop_mode {
            self.apply_crop_zoom(factor, event.position, window, cx);
            return;
        }
        self.apply_zoom_factor(factor, event.position, window, cx);
    }

    /// 裁剪模式下当前取景窗使用的参考归一化舞台矩形（拖角/边时冻结、松手后平滑回中）。
    /// 返回 `(view_rect, animating)`；`animating == true` 时需继续请求下一动画帧。
    fn active_crop_view_rect(&self, target: [f64; 4]) -> ([f64; 4], bool) {
        if self.crop_drag.is_some_and(|d| d.handle != CropHandle::Move)
            && let Some(frozen) = self.crop_view_rect
        {
            return (frozen, false);
        }
        if let Some((from, started)) = self.crop_view_anim {
            let t =
                (started.elapsed().as_secs_f64() / CROP_VIEW_ANIM.as_secs_f64()).clamp(0.0, 1.0);
            if t < 1.0 {
                let ease = 1.0 - (1.0 - t).powi(3);
                let rect = std::array::from_fn(|i| from[i] + (target[i] - from[i]) * ease);
                return (rect, true);
            }
        }
        (target, false)
    }

    /// 结束角/边手柄拖动并触发取景窗平滑回中动画。
    fn finish_crop_handle_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.crop_drag.take() else {
            return;
        };
        if drag.handle != CropHandle::Move
            && let Some(from) = self.crop_view_rect.take()
            && let Some((_, photo_size)) = self.photo
        {
            let target = self
                .state
                .composition
                .crop_stage_layout(photo_size)
                .crop_rect;
            let diff = from
                .iter()
                .zip(target.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f64, f64::max);
            if diff > 1e-4 {
                self.crop_view_anim = Some((from, Instant::now()));
            }
        } else {
            self.crop_view_rect = None;
        }
        cx.notify();
    }

    /// 裁剪模式下以窗口光标为锚点缩放框下底图（零 GPU 胶片重算）。
    fn apply_crop_zoom(
        &mut self,
        factor: f64,
        anchor_window_pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || (factor - 1.0).abs() < 1e-5 {
            return;
        }
        let dpr = f64::from(window.scale_factor());
        let Some(bounds) = self.bounds else {
            return;
        };
        let Some((_, crop_bounds, photo_size, _)) = self.crop_stage_screen_rect(bounds, dpr) else {
            return;
        };
        let cw = f64::from(crop_bounds.size.width.as_f32().max(1.0));
        let ch = f64::from(crop_bounds.size.height.as_f32().max(1.0));
        let fx = f64::from((anchor_window_pos.x - crop_bounds.origin.x).as_f32()) / cw;
        let fy = f64::from((anchor_window_pos.y - crop_bounds.origin.y).as_f32()) / ch;
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        let next = self
            .state
            .composition
            .apply_stage_zoom(photo_size, factor, [fx, fy]);
        if next != self.state.composition {
            self.state.composition = next;
            cx.emit(CropOverlayChanged(next));
            cx.notify();
        }
    }

    /// 裁剪模式下按屏幕逻辑像素增量平移框下底图（如触控板双指滑移）。
    fn apply_crop_pan_logical(
        &mut self,
        dx_logical: f64,
        dy_logical: f64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if dx_logical.abs() < 1e-4 && dy_logical.abs() < 1e-4 {
            return;
        }
        let dpr = f64::from(window.scale_factor());
        let Some(bounds) = self.bounds else {
            return;
        };
        let Some((stage_bounds, _, photo_size, _)) = self.crop_stage_screen_rect(bounds, dpr)
        else {
            return;
        };
        let sw = f64::from(stage_bounds.size.width.as_f32().max(1.0));
        let sh = f64::from(stage_bounds.size.height.as_f32().max(1.0));
        self.crop_view_rect = None;
        self.crop_view_anim = None;
        let next = self.state.composition.apply_stage_drag(
            photo_size,
            CropHandle::Move,
            [-dx_logical / sw, -dy_logical / sh],
        );
        if next != self.state.composition {
            self.state.composition = next;
            cx.emit(CropOverlayChanged(next));
            cx.notify();
        }
    }

    /// 计算取景窗裁剪模式下完整旋转底图与裁剪框在窗口中的逻辑像素边界：
    /// `(stage_bounds, crop_bounds, photo_size, animating)`。
    fn crop_stage_screen_rect(
        &self,
        bounds: Bounds<Pixels>,
        dpr: f64,
    ) -> Option<(Bounds<Pixels>, Bounds<Pixels>, Size, bool)> {
        let (_, photo_size) = self.photo?;
        let viewport = self.viewport?;
        let (inner, pad) = self.fit_inner_viewport(viewport);
        let stage = self.state.composition.crop_stage_layout(photo_size);
        let (view_rect, animating) = self.active_crop_view_rect(stage.crop_rect);
        let sw_px = f64::from(stage.canvas_size.width.max(1));
        let sh_px = f64::from(stage.canvas_size.height.max(1));
        let rw = ((view_rect[2] - view_rect[0]) * sw_px).max(1.0);
        let rh = ((view_rect[3] - view_rect[1]) * sh_px).max(1.0);
        let k = (f64::from(inner.width.max(1)) / rw).min(f64::from(inner.height.max(1)) / rh);
        let img_w_px = sw_px * k;
        let img_h_px = sh_px * k;
        let vc_x = f64::from(pad) + f64::from(inner.width) * 0.5;
        let vc_y = f64::from(pad) + f64::from(inner.height) * 0.5;
        let view_cx = (view_rect[0] + view_rect[2]) * 0.5;
        let view_cy = (view_rect[1] + view_rect[3]) * 0.5;
        let img_left_px = vc_x - view_cx * img_w_px;
        let img_top_px = vc_y - view_cy * img_h_px;
        let stage_bounds = Bounds::new(
            point(
                bounds.origin.x + px((img_left_px / dpr) as f32),
                bounds.origin.y + px((img_top_px / dpr) as f32),
            ),
            size(px((img_w_px / dpr) as f32), px((img_h_px / dpr) as f32)),
        );
        let [u0, v0, u1, v1] = stage.crop_rect;
        let x0 = stage_bounds.origin.x + px(((u0 * img_w_px) / dpr) as f32);
        let y0 = stage_bounds.origin.y + px(((v0 * img_h_px) / dpr) as f32);
        let x1 = stage_bounds.origin.x + px(((u1 * img_w_px) / dpr) as f32);
        let y1 = stage_bounds.origin.y + px(((v1 * img_h_px) / dpr) as f32);
        let crop_bounds = Bounds::new(
            point(x0, y0),
            size((x1 - x0).max(px(1.0)), (y1 - y0).max(px(1.0))),
        );
        Some((stage_bounds, crop_bounds, photo_size, animating))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        if self.crop_mode {
            let dpr = f64::from(window.scale_factor());
            if let Some(bounds) = self.bounds
                && let Some((stage_bounds, crop_bounds, photo_size, _)) =
                    self.crop_stage_screen_rect(bounds, dpr)
            {
                let handle =
                    hit_test_crop_handle(event.position, crop_bounds).unwrap_or(CropHandle::Move);
                if handle != CropHandle::Move {
                    let stage = self.state.composition.crop_stage_layout(photo_size);
                    let (frozen, _) = self.active_crop_view_rect(stage.crop_rect);
                    self.crop_view_rect = Some(frozen);
                    self.crop_view_anim = None;
                } else {
                    self.crop_view_rect = None;
                    self.crop_view_anim = None;
                }
                self.crop_drag = Some(CropDragState {
                    handle,
                    start_pos: event.position,
                    start_comp: self.state.composition,
                    stage_size: stage_bounds.size,
                });
                self.crop_hover = Some(handle);
                cx.notify();
            }
            return;
        }
        let Some(source) = self.canvas_size() else {
            return;
        };
        if event.click_count >= 2 {
            let current_scale = self.effective_scale(source);
            if self.zoom == ZoomMode::Fit || current_scale < 0.98 {
                // 双击适应或缩小状态时，以点击位置为锚点切到 100% 物理 1:1。
                if let (Some(viewport), Some(bounds)) = (self.viewport, self.bounds) {
                    let dpr = f64::from(window.scale_factor());
                    let anchor = (
                        f64::from((event.position.x - bounds.origin.x).as_f32()) * dpr,
                        f64::from((event.position.y - bounds.origin.y).as_f32()) * dpr,
                    );
                    let new_pan = zoom_pan_around_anchor(
                        viewport,
                        anchor,
                        current_scale,
                        1.0,
                        self.pan_offset,
                    );
                    self.scale = 1.0;
                    self.pan_offset = clamp_pan_offset(source, viewport, 1.0, new_pan);
                    self.zoom = ZoomMode::OneToOne;
                } else {
                    self.set_zoom_one_to_one(cx);
                    return;
                }
                self.drag_pan = None;
                self.settle = None;
                self.request(Phase::Settled);
                cx.emit(ZoomChanged);
                cx.notify();
            } else {
                // 已在 100% 或放大状态时，双击复位适应视口并居中。
                self.set_zoom_fit(cx);
            }
            return;
        }

        // 适应视口模式下照片锁定居中，仅在放大超出视口时允许左键抓手平移。
        if !self.can_pan() {
            return;
        }
        self.settle = None;
        self.drag_pan = Some((event.position, self.pan_offset));
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.crop_mode {
            if let Some(drag) = self.crop_drag.as_ref().copied() {
                if !event.dragging() {
                    self.finish_crop_handle_drag(cx);
                    return;
                }
                let Some((_, photo_size)) = self.photo else {
                    return;
                };
                let sw = f64::from(drag.stage_size.width.as_f32().max(1.0));
                let sh = f64::from(drag.stage_size.height.as_f32().max(1.0));
                let du = f64::from((event.position.x - drag.start_pos.x).as_f32()) / sw;
                let dv = f64::from((event.position.y - drag.start_pos.y).as_f32()) / sh;
                // 取景窗模型：Move 为拖动框下底图（裁剪框不动，相对底图位移取反）；角/边为直接调节裁剪框。
                let delta = if drag.handle == CropHandle::Move {
                    [-du, -dv]
                } else {
                    [du, dv]
                };
                let next = drag
                    .start_comp
                    .apply_stage_drag(photo_size, drag.handle, delta);
                if next != self.state.composition {
                    self.state.composition = next;
                    cx.emit(CropOverlayChanged(next));
                    cx.notify();
                }
                return;
            }
            let dpr = f64::from(window.scale_factor());
            let hover = self
                .bounds
                .and_then(|bounds| self.crop_stage_screen_rect(bounds, dpr))
                .map(|(_, crop_bounds, _, _)| {
                    hit_test_crop_handle(event.position, crop_bounds).unwrap_or(CropHandle::Move)
                });
            if hover != self.crop_hover {
                self.crop_hover = hover;
                cx.notify();
            }
            return;
        }
        let Some((start_pos, start_pan)) = self.drag_pan else {
            return;
        };
        if !event.dragging() {
            self.drag_pan = None;
            self.request(Phase::Settled);
            cx.notify();
            return;
        }
        let (Some(source), Some(viewport)) = (self.canvas_size(), self.viewport) else {
            return;
        };
        let dpr = f64::from(window.scale_factor());
        let dx = f64::from((event.position.x - start_pos.x).as_f32()) * dpr;
        let dy = f64::from((event.position.y - start_pos.y).as_f32()) * dpr;
        let scale = self.effective_scale(source);
        self.scale = scale;
        self.pan_offset = clamp_pan_offset(
            source,
            viewport,
            scale,
            (start_pan.0 + dx, start_pan.1 + dy),
        );
        self.sync_zoom_mode(source);

        // 平移拖动期间不发 `Interactive` 降分辨率重渲（D-40 补充二）：已有 1:1 帧与整幅底图高刷跟手，
        // 颗粒纹丝不动；松手后由 `on_mouse_up` 立即发一次 `Settled` 1:1 补全。
        cx.notify();
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_mode {
            self.finish_crop_handle_drag(cx);
            return;
        }
        if self.drag_pan.take().is_some() {
            self.request(Phase::Settled);
            cx.notify();
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, accent_red: Hsla, window: &mut Window) {
        self.paint_tick = self.paint_tick.wrapping_add(1);
        let dpr = f64::from(window.scale_factor());

        if self.crop_mode {
            if self.viewport.is_none() {
                self.drain_retired(window);
                return;
            }
            let Some((stage_bounds, crop_bounds, _, animating)) =
                self.crop_stage_screen_rect(bounds, dpr)
            else {
                self.drain_retired(window);
                return;
            };
            if animating {
                window.request_animation_frame();
            } else if self.crop_view_anim.is_some() {
                self.crop_view_anim = None;
            }
            if let Some(current) = &self.current
                && current.frame.crop_mode
            {
                let frame = &current.frame;
                let frame_image = frame.image.clone();
                let is_new = self.in_atlas.as_ref().map(|img| img.id) != Some(frame_image.id);
                // 保持帧自身宽高比对齐 `stage_bounds`，水平校正拖动 1~2 像素过渡帧也不拉伸闪烁。
                let fw = f64::from(frame.size.0.max(1));
                let fh = f64::from(frame.size.1.max(1));
                let sw = f64::from(stage_bounds.size.width.as_f32().max(1.0));
                let sh = f64::from(stage_bounds.size.height.as_f32().max(1.0));
                let frame_aspect = fw / fh;
                let stage_aspect = sw / sh;
                let img_bounds =
                    if (frame_aspect - stage_aspect).abs() / stage_aspect.max(1e-6) < 0.01 {
                        stage_bounds
                    } else {
                        let s = (sw / fw).min(sh / fh);
                        let dw = fw * s;
                        let dh = fh * s;
                        Bounds::new(
                            point(
                                stage_bounds.origin.x + px(((sw - dw) * 0.5) as f32),
                                stage_bounds.origin.y + px(((sh - dh) * 0.5) as f32),
                            ),
                            size(px(dw as f32), px(dh as f32)),
                        )
                    };
                if let Err(error) = window.paint_image(
                    bounds,
                    img_bounds,
                    Corners::default(),
                    frame_image.clone(),
                    0,
                    false,
                ) {
                    log::error!("裁剪预览帧画进图集失败: {error:#}");
                } else if is_new && let Some(previous) = self.in_atlas.replace(frame_image) {
                    self.retire_image(previous);
                }
            }
            self.paint_crop_overlay(bounds, crop_bounds, accent_red, window);
            self.drain_retired(window);
            return;
        }

        let (Some(current), Some(source), Some(viewport)) =
            (&self.current, self.canvas_size(), self.viewport)
        else {
            self.drain_retired(window);
            return;
        };
        let frame = &current.frame;
        if frame.crop_mode {
            self.drain_retired(window);
            return;
        }

        // 若当前为局部 1:1 帧且存在同参数的整幅底图，先画底图兜底，避免平移越界或退回适应视口时
        // 出现“只显示中间部分”的闪屏或黑边。
        if frame.region.is_some()
            && let Some(backdrop) = &self.backdrop_full
        {
            let backdrop_bounds = if self.zoom == ZoomMode::Fit {
                let aspect = Size::new(backdrop.size.0.max(1), backdrop.size.1.max(1));
                let rect = self.fit_rect_in(aspect, viewport);
                Bounds::new(
                    point(
                        bounds.origin.x + px((f64::from(rect.offset.0) / dpr) as f32),
                        bounds.origin.y + px((f64::from(rect.offset.1) / dpr) as f32),
                    ),
                    size(
                        px((f64::from(rect.size.width) / dpr) as f32),
                        px((f64::from(rect.size.height) / dpr) as f32),
                    ),
                )
            } else {
                let scale = self.effective_scale(source);
                let vw = f64::from(viewport.width);
                let vh = f64::from(viewport.height);
                let sw = f64::from(source.width);
                let sh = f64::from(source.height);
                let photo_left = vw * 0.5 + self.pan_offset.0 - sw * scale * 0.5;
                let photo_top = vh * 0.5 + self.pan_offset.1 - sh * scale * 0.5;
                Bounds::new(
                    point(
                        bounds.origin.x + px((photo_left / dpr) as f32),
                        bounds.origin.y + px((photo_top / dpr) as f32),
                    ),
                    size(
                        px(((sw * scale) / dpr) as f32),
                        px(((sh * scale) / dpr) as f32),
                    ),
                )
            };
            if window
                .paint_image(
                    bounds,
                    backdrop_bounds,
                    Corners::default(),
                    backdrop.image.clone(),
                    0,
                    false,
                )
                .is_ok()
            {
                self.backdrop_in_atlas = true;
            }
        }

        // 按当前相机位姿与该帧对应的源图区域精确落位：
        // - `ZoomMode::Fit` 且整幅帧时，按该帧自身像素宽高比适应视口（切换边框时 1 帧过渡期也不拉伸）；
        // - 其余状态按浮点相机精确映射，旧帧在拖拽/缩放未完成时依然严丝合缝，绝不跳动。
        let image_bounds = if self.zoom == ZoomMode::Fit && frame.region.is_none() {
            let frame_aspect_size = Size::new(frame.size.0.max(1), frame.size.1.max(1));
            let rect = self.fit_rect_in(frame_aspect_size, viewport);
            Bounds::new(
                point(
                    bounds.origin.x + px((f64::from(rect.offset.0) / dpr) as f32),
                    bounds.origin.y + px((f64::from(rect.offset.1) / dpr) as f32),
                ),
                size(
                    px((f64::from(rect.size.width) / dpr) as f32),
                    px((f64::from(rect.size.height) / dpr) as f32),
                ),
            )
        } else {
            let scale = self.effective_scale(source);
            let vw = f64::from(viewport.width);
            let vh = f64::from(viewport.height);
            let sw = f64::from(source.width);
            let sh = f64::from(source.height);
            let photo_left = vw * 0.5 + self.pan_offset.0 - sw * scale * 0.5;
            let photo_top = vh * 0.5 + self.pan_offset.1 - sh * scale * 0.5;

            // 局部帧按它实际盖住的原图矩形落位：拖动中降分辨率的图比区域小，在这里放大（D-40 补充一）。
            let (left_px, top_px, w_px, h_px) = match frame.source_rect {
                Some([x, y, w, h]) => (
                    photo_left + x * scale,
                    photo_top + y * scale,
                    w * scale,
                    h * scale,
                ),
                None => (photo_left, photo_top, sw * scale, sh * scale),
            };
            Bounds::new(
                point(
                    bounds.origin.x + px((left_px / dpr) as f32),
                    bounds.origin.y + px((top_px / dpr) as f32),
                ),
                size(px((w_px / dpr) as f32), px((h_px / dpr) as f32)),
            )
        };

        let is_new = self.in_atlas.as_ref().map(|image| image.id) != Some(frame.image.id);
        let frame_seq = frame.seq;
        let frame_size = frame.size;
        let frame_times = frame.times;
        let frame_received = current.received;
        let frame_image = frame.image.clone();

        let upload_start = Instant::now();
        if let Err(error) = window.paint_image(
            bounds,
            image_bounds,
            Corners::default(),
            frame_image.clone(),
            0,
            false,
        ) {
            log::error!("预览帧画进图集失败: {error:#}");
            self.drain_retired(window);
            return;
        }
        let upload_end = Instant::now();
        if !is_new {
            self.drain_retired(window);
            return;
        }

        if let Some(previous) = self.in_atlas.replace(frame_image) {
            self.retire_image(previous);
        }
        self.drain_retired(window);
        let release_end = Instant::now();

        if let Some(observer) = &mut self.observer {
            observer(&PaintedFrame {
                seq: frame_seq,
                size: frame_size,
                times: frame_times,
                received: frame_received,
                upload_start,
                upload: upload_end - upload_start,
                release: release_end - upload_end,
            });
        }
    }

    /// 绘制精密光学裁剪覆盖层：四片外围暗化遮罩、九宫格 / 水平校正对齐网格、双线锐利框线与四角/四边控制柄。
    fn paint_crop_overlay(
        &self,
        bounds: Bounds<Pixels>,
        crop: Bounds<Pixels>,
        accent_red: Hsla,
        window: &mut Window,
    ) {
        let b_left = bounds.origin.x.as_f32();
        let b_top = bounds.origin.y.as_f32();
        let b_right = b_left + bounds.size.width.as_f32();
        let b_bottom = b_top + bounds.size.height.as_f32();

        let c_left = crop.origin.x.as_f32().clamp(b_left, b_right);
        let c_top = crop.origin.y.as_f32().clamp(b_top, b_bottom);
        let c_right = (crop.origin.x.as_f32() + crop.size.width.as_f32()).clamp(c_left, b_right);
        let c_bottom = (crop.origin.y.as_f32() + crop.size.height.as_f32()).clamp(c_top, b_bottom);
        let c_w = (c_right - c_left).max(1.0);
        let c_h = (c_bottom - c_top).max(1.0);

        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(point(px(x), px(y)), size(px(w.max(0.0)), px(h.max(0.0))))
        };

        // 1. 裁剪框外四片中性暗化遮罩（无缝拼接、不叠加重影）
        let scrim = hsla(0.0, 0.0, 0.0, 0.58);
        if c_top > b_top {
            window.paint_quad(fill(
                rect(b_left, b_top, b_right - b_left, c_top - b_top),
                scrim,
            ));
        }
        if b_bottom > c_bottom {
            window.paint_quad(fill(
                rect(b_left, c_bottom, b_right - b_left, b_bottom - c_bottom),
                scrim,
            ));
        }
        if c_left > b_left {
            window.paint_quad(fill(rect(b_left, c_top, c_left - b_left, c_h), scrim));
        }
        if b_right > c_right {
            window.paint_quad(fill(rect(c_right, c_top, b_right - c_right, c_h), scrim));
        }

        // 2. 辅助网格：水平校正拖动时显示 9×9 对齐细格（中轴略亮），其余显示 3×3 九宫格
        let active_drag = self.crop_drag.is_some();
        let divisions: usize = if self.crop_fine_grid { 9 } else { 3 };
        let grid_shadow = hsla(0.0, 0.0, 0.0, 0.22);
        for i in 1..divisions {
            let frac = i as f32 / divisions as f32;
            let is_center = self.crop_fine_grid && (i == 4 || i == 5);
            let alpha = if self.crop_fine_grid {
                if is_center { 0.44 } else { 0.26 }
            } else if active_drag {
                0.56
            } else {
                0.38
            };
            let line_color = hsla(0.0, 0.0, 1.0, alpha);
            let gx = (c_left + c_w * frac).round();
            let gy = (c_top + c_h * frac).round();
            // 竖线
            window.paint_quad(fill(rect(gx + 1.0, c_top, 1.0, c_h), grid_shadow));
            window.paint_quad(fill(rect(gx, c_top, 1.0, c_h), line_color));
            // 横线
            window.paint_quad(fill(rect(c_left, gy + 1.0, c_w, 1.0), grid_shadow));
            window.paint_quad(fill(rect(c_left, gy, c_w, 1.0), line_color));
        }

        // 3. 裁剪框锐利双线边框（1 px 暗影外沿 + 1 px 亮白内线，明暗画面通杀）
        let border_shadow = hsla(0.0, 0.0, 0.0, 0.52);
        let border_white = hsla(0.0, 0.0, 1.0, 0.92);
        // 外暗沿
        window.paint_quad(fill(
            rect(c_left - 1.0, c_top - 1.0, c_w + 2.0, 1.0),
            border_shadow,
        ));
        window.paint_quad(fill(
            rect(c_left - 1.0, c_bottom, c_w + 2.0, 1.0),
            border_shadow,
        ));
        window.paint_quad(fill(rect(c_left - 1.0, c_top, 1.0, c_h), border_shadow));
        window.paint_quad(fill(rect(c_right, c_top, 1.0, c_h), border_shadow));
        // 内亮线
        window.paint_quad(fill(rect(c_left, c_top, c_w, 1.0), border_white));
        window.paint_quad(fill(rect(c_left, c_bottom - 1.0, c_w, 1.0), border_white));
        window.paint_quad(fill(rect(c_left, c_top, 1.0, c_h), border_white));
        window.paint_quad(fill(rect(c_right - 1.0, c_top, 1.0, c_h), border_white));

        // 4. 四角 L 型精加工控制柄 + 四边中段控制柄
        let active_handle = self
            .crop_drag
            .as_ref()
            .map(|d| d.handle)
            .or(self.crop_hover);
        let handle_color = |h: CropHandle| {
            if active_handle == Some(h) {
                accent_red
            } else {
                hsla(0.0, 0.0, 1.0, 0.98)
            }
        };
        let arm = 18.0_f32.min(c_w * 0.28).min(c_h * 0.28).max(6.0);
        let t = 2.5_f32;
        let pad_shadow = hsla(0.0, 0.0, 0.0, 0.6);

        let paint_bar = |x: f32, y: f32, w: f32, h: f32, color: Hsla, window: &mut Window| {
            window.paint_quad(fill(rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0), pad_shadow));
            window.paint_quad(fill(rect(x, y, w, h), color));
        };

        // TopLeft
        let c_tl = handle_color(CropHandle::TopLeft);
        paint_bar(c_left - 1.0, c_top - 1.0, arm, t, c_tl, window);
        paint_bar(c_left - 1.0, c_top - 1.0, t, arm, c_tl, window);
        // TopRight
        let c_tr = handle_color(CropHandle::TopRight);
        paint_bar(c_right + 1.0 - arm, c_top - 1.0, arm, t, c_tr, window);
        paint_bar(c_right + 1.0 - t, c_top - 1.0, t, arm, c_tr, window);
        // BottomLeft
        let c_bl = handle_color(CropHandle::BottomLeft);
        paint_bar(c_left - 1.0, c_bottom + 1.0 - t, arm, t, c_bl, window);
        paint_bar(c_left - 1.0, c_bottom + 1.0 - arm, t, arm, c_bl, window);
        // BottomRight
        let c_br = handle_color(CropHandle::BottomRight);
        paint_bar(
            c_right + 1.0 - arm,
            c_bottom + 1.0 - t,
            arm,
            t,
            c_br,
            window,
        );
        paint_bar(
            c_right + 1.0 - t,
            c_bottom + 1.0 - arm,
            t,
            arm,
            c_br,
            window,
        );

        // 四边中段控制柄（框足够宽/高时显示，避免极小框角柄与边柄重叠）
        let mid_bar = 22.0_f32;
        if c_w >= 56.0 {
            let mx = c_left + (c_w - mid_bar) * 0.5;
            paint_bar(
                mx,
                c_top - 1.0,
                mid_bar,
                t,
                handle_color(CropHandle::Top),
                window,
            );
            paint_bar(
                mx,
                c_bottom + 1.0 - t,
                mid_bar,
                t,
                handle_color(CropHandle::Bottom),
                window,
            );
        }
        if c_h >= 56.0 {
            let my = c_top + (c_h - mid_bar) * 0.5;
            paint_bar(
                c_left - 1.0,
                my,
                t,
                mid_bar,
                handle_color(CropHandle::Left),
                window,
            );
            paint_bar(
                c_right + 1.0 - t,
                my,
                t,
                mid_bar,
                handle_color(CropHandle::Right),
                window,
            );
        }
    }
}

/// 裁剪框控制柄命中测试：按「四角 → 四边 → 框内移动」优先级判定。
pub fn hit_test_crop_handle(pos: Point<Pixels>, crop: Bounds<Pixels>) -> Option<CropHandle> {
    let x = pos.x.as_f32();
    let y = pos.y.as_f32();
    let left = crop.origin.x.as_f32();
    let top = crop.origin.y.as_f32();
    let w = crop.size.width.as_f32().max(1.0);
    let h = crop.size.height.as_f32().max(1.0);
    let right = left + w;
    let bottom = top + h;

    let corner_r = 14.0_f32.min(w * 0.35).min(h * 0.35).max(6.0);
    let edge_r = 10.0_f32.min(w * 0.25).min(h * 0.25).max(5.0);

    let near = |ax: f32, ay: f32| (x - ax).abs() <= corner_r && (y - ay).abs() <= corner_r;
    if near(left, top) {
        return Some(CropHandle::TopLeft);
    }
    if near(right, top) {
        return Some(CropHandle::TopRight);
    }
    if near(left, bottom) {
        return Some(CropHandle::BottomLeft);
    }
    if near(right, bottom) {
        return Some(CropHandle::BottomRight);
    }

    if x >= left - edge_r && x <= right + edge_r {
        if (y - top).abs() <= edge_r {
            return Some(CropHandle::Top);
        }
        if (y - bottom).abs() <= edge_r {
            return Some(CropHandle::Bottom);
        }
    }
    if y >= top - edge_r && y <= bottom + edge_r {
        if (x - left).abs() <= edge_r {
            return Some(CropHandle::Left);
        }
        if (x - right).abs() <= edge_r {
            return Some(CropHandle::Right);
        }
    }
    if x >= left && x <= right && y >= top && y <= bottom {
        return Some(CropHandle::Move);
    }
    None
}

/// 将观片舱中性 `Hsla` 衬底色按 sRGB EOTF 转为线性工作空间三元组（零饱和中性灰在 sRGB 与 Rec.2020 下恒等）。
fn hsla_to_linear_rgb(color: Hsla) -> [f32; 3] {
    let rgba: Rgba = color.into();
    let srgb_to_linear = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [
        srgb_to_linear(rgba.r),
        srgb_to_linear(rgba.g),
        srgb_to_linear(rgba.b),
    ]
}

impl Render for PreviewPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout_pane = cx.entity();
        let paint_pane = cx.entity();
        let accent_red = StudioTokens::of(cx).accent_red;
        let cursor = if self.crop_mode {
            match self
                .crop_drag
                .as_ref()
                .map(|d| d.handle)
                .or(self.crop_hover)
            {
                Some(CropHandle::TopLeft | CropHandle::BottomRight) => {
                    CursorStyle::ResizeUpLeftDownRight
                }
                Some(CropHandle::TopRight | CropHandle::BottomLeft) => {
                    CursorStyle::ResizeUpRightDownLeft
                }
                Some(CropHandle::Left | CropHandle::Right) => CursorStyle::ResizeLeftRight,
                Some(CropHandle::Top | CropHandle::Bottom) => CursorStyle::ResizeUpDown,
                Some(CropHandle::Move) if self.crop_drag.is_some() => CursorStyle::ClosedHand,
                Some(CropHandle::Move) => CursorStyle::OpenHand,
                None => CursorStyle::Arrow,
            }
        } else {
            match (self.can_pan(), self.drag_pan.is_some()) {
                (true, true) => CursorStyle::ClosedHand,
                (true, false) => CursorStyle::OpenHand,
                (false, _) => CursorStyle::Arrow,
            }
        };
        div()
            .size_full()
            .cursor(cursor)
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .on_pinch(cx.listener(Self::on_pinch))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        let viewport = Size::new(
                            (bounds.size.width.as_f32() * scale).round() as u32,
                            (bounds.size.height.as_f32() * scale).round() as u32,
                        );
                        if viewport.width > 0 && viewport.height > 0 {
                            layout_pane.update(cx, |pane, cx| {
                                pane.bounds = Some(bounds);
                                pane.set_viewport(viewport, f64::from(scale), cx);
                            });
                        }
                    },
                    move |bounds, (), window, cx| {
                        paint_pane.update(cx, |pane, _| pane.paint(bounds, accent_red, window));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{PhotoRect, fit_photo, visible_source_region, zoom_pan_around_anchor};
    use komo_core::pipeline::Size;
    use komo_core::schedule::RenderRegion;

    #[test]
    fn visible_region_matches_viewport_at_one_to_one_and_zoomed() {
        // 居中 1:1 查看 6000×4000 照片在 1000×800 视口中：可见 [2500, 1600] 起的 1000×800。
        let reg =
            visible_source_region(Size::new(6000, 4000), Size::new(1000, 800), 1.0, (0.0, 0.0));
        assert_eq!(
            reg,
            RenderRegion {
                origin: [2500, 1600],
                size: Size::new(1000, 800),
            }
        );

        // 200% 放大居中时，仅需渲染 500×400 的源图区域即可铺满 1000×800 视口。
        let reg_2x =
            visible_source_region(Size::new(6000, 4000), Size::new(1000, 800), 2.0, (0.0, 0.0));
        assert_eq!(
            reg_2x,
            RenderRegion {
                origin: [2750, 1800],
                size: Size::new(500, 400),
            }
        );

        // 拖到左上角极限外时自动夹紧到源图边界。
        let reg_clamped = visible_source_region(
            Size::new(6000, 4000),
            Size::new(1000, 800),
            1.0,
            (9999.0, 9999.0),
        );
        assert_eq!(reg_clamped.origin, [0, 0]);
    }

    #[test]
    fn zoom_anchor_keeps_cursor_pixel_stationary() {
        let viewport = Size::new(1000, 800);
        let anchor = (750.0, 200.0);
        let old_scale = 0.5;
        let new_scale = 2.0;
        let old_pan = (40.0, -30.0);
        let new_pan = zoom_pan_around_anchor(viewport, anchor, old_scale, new_scale, old_pan);

        // 验证锚点在缩放前后对应的源图相对偏移完全一致。
        let rel_before_x = (anchor.0 - 500.0 - old_pan.0) / old_scale;
        let rel_after_x = (anchor.0 - 500.0 - new_pan.0) / new_scale;
        let rel_before_y = (anchor.1 - 400.0 - old_pan.1) / old_scale;
        let rel_after_y = (anchor.1 - 400.0 - new_pan.1) / new_scale;
        assert!((rel_before_x - rel_after_x).abs() < 1e-9);
        assert!((rel_before_y - rel_after_y).abs() < 1e-9);
    }

    #[test]
    fn fits_by_the_limiting_side_and_centers() {
        // 3:2 的照片放进 16:10 的视口：高度先顶到。
        assert_eq!(
            fit_photo(Size::new(6000, 4000), Size::new(2560, 1600)),
            PhotoRect {
                offset: (80, 0),
                size: Size::new(2400, 1600),
            }
        );
        // 竖拍：宽度留白更多。
        assert_eq!(
            fit_photo(Size::new(4000, 6000), Size::new(2560, 1600)),
            PhotoRect {
                offset: (746, 0),
                size: Size::new(1067, 1600),
            }
        );
        // 宽高比正好相同：占满视口（基准测试靠这一点）。
        assert_eq!(
            fit_photo(Size::new(3840, 2400), Size::new(2560, 1600)),
            PhotoRect {
                offset: (0, 0),
                size: Size::new(2560, 1600),
            }
        );
    }

    #[test]
    fn small_photos_are_enlarged_and_tiny_viewports_keep_one_pixel() {
        assert_eq!(
            fit_photo(Size::new(100, 50), Size::new(1000, 1000)).size,
            Size::new(1000, 500)
        );
        assert_eq!(
            fit_photo(Size::new(10000, 10), Size::new(100, 100)).size,
            Size::new(100, 1)
        );
    }

    #[test]
    fn crop_handle_hit_test_prioritizes_corners_edges_and_interior() {
        use super::hit_test_crop_handle;
        use gpui_kit::{Bounds, point, px, size};
        use komo_core::composition::CropHandle;

        let crop = Bounds::new(point(px(100.0), px(80.0)), size(px(300.0), px(200.0)));
        assert_eq!(
            hit_test_crop_handle(point(px(102.0), px(82.0)), crop),
            Some(CropHandle::TopLeft)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(398.0), px(81.0)), crop),
            Some(CropHandle::TopRight)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(101.0), px(279.0)), crop),
            Some(CropHandle::BottomLeft)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(400.0), px(280.0)), crop),
            Some(CropHandle::BottomRight)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(250.0), px(81.0)), crop),
            Some(CropHandle::Top)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(250.0), px(279.0)), crop),
            Some(CropHandle::Bottom)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(101.0), px(180.0)), crop),
            Some(CropHandle::Left)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(399.0), px(180.0)), crop),
            Some(CropHandle::Right)
        );
        assert_eq!(
            hit_test_crop_handle(point(px(250.0), px(180.0)), crop),
            Some(CropHandle::Move)
        );
        assert_eq!(hit_test_crop_handle(point(px(30.0), px(30.0)), crop), None);
    }

    #[test]
    fn settled_full_and_region_requests_cover_zoom_without_rerender() {
        use super::{PreviewRequest, region_contains, request_covered_by};
        use komo_core::edit::EditState;
        use komo_core::schedule::Phase;

        let make_req = |phase, display, region| PreviewRequest {
            phase,
            state: EditState::default(),
            display,
            region,
            photo: 1,
            original: false,
            crop_mode: false,
            crop_backdrop_linear: [0.0, 0.0, 0.0],
        };

        // `< 95%` 整幅预览：Settled 整幅帧应覆盖同 display 的 Interactive 与 Settled 请求。
        let full_settled = make_req(Phase::Settled, Size::new(1800, 1200), None);
        let full_interactive = make_req(Phase::Interactive, Size::new(1800, 1200), None);
        let full_resized = make_req(Phase::Interactive, Size::new(1600, 1067), None);
        assert!(request_covered_by(&full_settled, &full_interactive));
        assert!(request_covered_by(&full_settled, &full_settled));
        assert!(!request_covered_by(&full_settled, &full_resized));
        // Interactive 整幅帧不能覆盖 Settled（停手仍需补全）。
        assert!(!request_covered_by(&full_interactive, &full_settled));

        // `>= 95%` 1:1 局部预览：Settled 1:1 区域应覆盖完全落于其内的放大子区域。
        let outer = RenderRegion {
            origin: [2000, 1200],
            size: Size::new(1000, 800),
        };
        let inner = RenderRegion {
            origin: [2250, 1400],
            size: Size::new(500, 400),
        };
        let outside = RenderRegion {
            origin: [1999, 1400],
            size: Size::new(500, 400),
        };
        assert!(region_contains(outer, outer));
        assert!(region_contains(outer, inner));
        assert!(!region_contains(outer, outside));

        let reg_settled = make_req(Phase::Settled, outer.size, Some(outer));
        let reg_zoomed_in_i = make_req(Phase::Interactive, inner.size, Some(inner));
        let reg_zoomed_in_s = make_req(Phase::Settled, inner.size, Some(inner));
        let reg_outside = make_req(Phase::Interactive, outside.size, Some(outside));
        assert!(request_covered_by(&reg_settled, &reg_zoomed_in_i));
        assert!(request_covered_by(&reg_settled, &reg_zoomed_in_s));
        assert!(!request_covered_by(&reg_settled, &reg_outside));

        // Interactive 局部帧可能是降分辨率帧，不可复用给子区域或 Settled。
        let reg_interactive = make_req(Phase::Interactive, outer.size, Some(outer));
        assert!(!request_covered_by(&reg_interactive, &reg_zoomed_in_i));
        assert!(!request_covered_by(&reg_interactive, &reg_settled));

        // 参数、对比原图或整幅/局部模式切换均不可复用。
        let mut edited = reg_zoomed_in_s.clone();
        edited.state.film.exposure = 0.5;
        assert!(!request_covered_by(&reg_settled, &edited));
        let mut orig = reg_zoomed_in_s.clone();
        orig.original = true;
        assert!(!request_covered_by(&reg_settled, &orig));
        assert!(!request_covered_by(&reg_settled, &full_settled));
        assert!(!request_covered_by(&full_settled, &reg_settled));
    }
}
