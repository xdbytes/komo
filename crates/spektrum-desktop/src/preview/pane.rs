//! 预览面板：照片适应视口显示；把显示尺寸和编辑状态发给渲染线程，把它交来的 RenderImage
//! 画进 GPUI，并管理它们在图集里的生命周期。
//!
//! - 照片按比例缩放到正好放进视口（可以放大），居中，起点对齐物理像素。发给引擎的显示尺寸
//!   （`RenderRequest::display`）就是照片占的这块物理像素，不是整个视口（架构第 3 节“渲染尺寸”）。
//! - 拖窗口大小算拖动中（`Phase::Interactive`）：尺寸停下来一小会儿（[`VIEWPORT_SETTLE`]）以后
//!   再发一个补全请求（`Phase::Settled`）。拖参数的拖动和松手由编辑器发（[`PreviewPane::show`]）。
//! - 渲染出来的尺寸比显示尺寸小时（拖动中超过门槛先出低分辨率），GPUI 把它放大画满这块区域。
//!
//! GPUI 按 `ImageId` 缓存图集里的图块，而每个新的 `RenderImage` 都有新的 `ImageId`，
//! 所以换帧时必须用 `drop_image` 把上一帧从图集释放，否则图集会一直涨。
//! 释放放在新帧画进图集之后：Metal 的命令缓冲会持有它用到的纹理，
//! 上一帧如果还在 GPU 上合成，纹理要等那一帧完成才真正释放。

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use spektrum_core::edit::EditState;
use spektrum_core::pipeline::Size;
use spektrum_core::schedule::{Phase, RenderRegion};

use super::renderer::{
    FrameReceiver, FrameTimes, PreviewRenderer, PreviewRequest, RenderedFrame, UploadedPhotoWaiter,
};
use crate::photo::Photo;
use crate::preview::GpuContext;

/// 预览缩放模式：适应视口，或 100% 物理 1:1 像素查看真实颗粒与细节（UX-06）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    Fit,
    OneToOne,
}

/// 视口尺寸停止变化多久以后算“松手”，发补全请求。
pub const VIEWPORT_SETTLE: Duration = Duration::from_millis(150);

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

/// 照片按比例缩放到正好放进视口（可以放大），居中。宽高都至少 1 个像素。
pub fn fit_photo(photo: Size, viewport: Size) -> PhotoRect {
    let scale = (f64::from(viewport.width) / f64::from(photo.width))
        .min(f64::from(viewport.height) / f64::from(photo.height));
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

/// 100% 模式下计算源图可见子区域与视口内的绘制位置（照片小于视口时居中，否则按中心点裁出视口大小）。
pub fn region_for_one_to_one(
    photo: Size,
    viewport: Size,
    center: (f64, f64),
) -> (RenderRegion, PhotoRect) {
    let vis_w = photo.width.min(viewport.width).max(1);
    let vis_h = photo.height.min(viewport.height).max(1);
    let max_x = photo.width.saturating_sub(vis_w) as f64;
    let max_y = photo.height.saturating_sub(vis_h) as f64;
    let ox = (center.0 - f64::from(vis_w) * 0.5)
        .clamp(0.0, max_x)
        .round() as u32;
    let oy = (center.1 - f64::from(vis_h) * 0.5)
        .clamp(0.0, max_y)
        .round() as u32;
    let size = Size::new(vis_w, vis_h);
    let region = RenderRegion {
        origin: [ox, oy],
        size,
    };
    let rect = PhotoRect {
        offset: (
            viewport.width.saturating_sub(vis_w) / 2,
            viewport.height.saturating_sub(vis_h) / 2,
        ),
        size,
    };
    (region, rect)
}

pub struct PreviewPane {
    renderer: PreviewRenderer,
    /// 现在显示的照片：代号和原图尺寸。
    photo: Option<(u64, Size)>,
    next_photo: u64,
    /// 要显示的编辑状态（拖动中是临时值）。
    state: EditState,
    /// 缩放模式与 100% 模式下的视口中心（源图物理像素坐标）。
    zoom: ZoomMode,
    pan_center: (f64, f64),
    /// 100% 拖动平移状态：(按下时的逻辑坐标, 按下时的 pan_center)。
    drag_pan: Option<(Point<Pixels>, (f64, f64))>,
    /// 最近一次布局得到的视口物理像素尺寸与逻辑边界。
    viewport: Option<Size>,
    bounds: Option<Bounds<Pixels>>,
    /// 上一次发出的请求，完全一样的不重发。
    requested: Option<PreviewRequest>,
    /// 视口变了以后，等它停下来再发补全请求。
    settle: Option<Task<()>>,
    /// 最新收到、要显示的一帧。
    current: Option<Received>,
    /// 已经画进图集的那一帧；换帧后用它调用 `drop_image`。
    in_atlas: Option<Arc<RenderImage>>,
    observer: Option<PaintObserver>,
    _receive: Task<()>,
}

struct Received {
    frame: RenderedFrame,
    received: Instant,
}

impl PreviewPane {
    pub fn new(renderer: PreviewRenderer, frames: FrameReceiver, cx: &mut Context<Self>) -> Self {
        let receive = cx.spawn(async move |this, cx| {
            while let Some(frame) = frames.next().await {
                let received = Instant::now();
                let accepted = this.update(cx, |pane, cx| {
                    // 换照片以后，旧照片的帧不再画（它的宽高比可能和新照片的区域对不上）。
                    if pane.photo.map(|(id, _)| id) == Some(frame.photo) {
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
            zoom: ZoomMode::Fit,
            pan_center: (0.0, 0.0),
            drag_pan: None,
            viewport: None,
            bounds: None,
            requested: None,
            settle: None,
            current: None,
            in_atlas: None,
            observer: None,
            _receive: receive,
        }
    }

    /// 换照片，按 `state` 显示，回到适应视口模式。
    pub fn open(&mut self, photo: Photo, state: EditState, cx: &mut Context<Self>) {
        self.next_photo += 1;
        self.pan_center = (
            f64::from(photo.size.width) * 0.5,
            f64::from(photo.size.height) * 0.5,
        );
        self.zoom = ZoomMode::Fit;
        self.drag_pan = None;
        self.photo = Some((self.next_photo, photo.size));
        self.state = state;
        self.settle = None;
        self.current = None;
        let request = self.make_request(Phase::Settled);
        self.requested = request.clone();
        self.renderer.open(photo, self.next_photo, request);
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

    /// 切换适应视口 ↔ 100% 物理 1:1 视图（UX-06）。
    pub fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        let Some((_, source)) = self.photo else {
            return;
        };
        match self.zoom {
            ZoomMode::Fit => {
                self.zoom = ZoomMode::OneToOne;
                self.pan_center = (
                    f64::from(source.width) * 0.5,
                    f64::from(source.height) * 0.5,
                );
            }
            ZoomMode::OneToOne => {
                self.zoom = ZoomMode::Fit;
                self.drag_pan = None;
            }
        }
        self.request(Phase::Settled);
        cx.notify();
    }

    /// 按 `state` 显示：拖动中发 [`Phase::Interactive`]，松手、撤销、重做发 [`Phase::Settled`]。
    pub fn show(&mut self, state: EditState, phase: Phase) {
        self.state = state;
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
        let (_, photo) = self.photo?;
        Some(fit_photo(photo, self.viewport?).size)
    }

    /// 已经显示过至少一帧。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn has_displayed_frame(&self) -> bool {
        self.in_atlas.is_some()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn superseded_frames(&self) -> u64 {
        self.renderer.superseded_frames()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn rendered_frames(&self) -> u64 {
        self.renderer.rendered_frames()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn discarded_frames(&self) -> u64 {
        self.renderer.discarded_frames()
    }

    fn set_viewport(&mut self, viewport: Size, cx: &mut Context<Self>) {
        if self.viewport == Some(viewport) {
            return;
        }
        let first = self.viewport.is_none();
        self.viewport = Some(viewport);
        if first {
            self.request(Phase::Settled);
            return;
        }
        // 拖窗口大小算拖动中；停下来以后补全。
        self.request(Phase::Interactive);
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VIEWPORT_SETTLE).await;
            let _ = this.update(cx, |pane, _| pane.request(Phase::Settled));
        }));
    }

    fn make_request(&self, phase: Phase) -> Option<PreviewRequest> {
        let (photo, source) = self.photo?;
        let viewport = self.viewport?;
        if viewport.width == 0 || viewport.height == 0 {
            return None;
        }
        let (display, region) = match self.zoom {
            ZoomMode::Fit => (fit_photo(source, viewport).size, None),
            ZoomMode::OneToOne => {
                let (region, rect) = region_for_one_to_one(source, viewport, self.pan_center);
                (rect.size, Some(region))
            }
        };
        Some(PreviewRequest {
            phase,
            state: self.state.clone(),
            display,
            region,
            photo,
        })
    }

    fn request(&mut self, phase: Phase) {
        let Some(request) = self.make_request(phase) else {
            return;
        };
        if self.requested.as_ref() == Some(&request) {
            return;
        }
        self.requested = Some(request.clone());
        self.renderer.request(request);
    }

    fn clamp_pan(&mut self) {
        let (Some((_, source)), Some(viewport)) = (self.photo, self.viewport) else {
            return;
        };
        let half_w = f64::from(source.width.min(viewport.width)) * 0.5;
        let half_h = f64::from(source.height.min(viewport.height)) * 0.5;
        self.pan_center.0 = self
            .pan_center
            .0
            .clamp(half_w, (f64::from(source.width) - half_w).max(half_w));
        self.pan_center.1 = self
            .pan_center
            .1
            .clamp(half_h, (f64::from(source.height) - half_h).max(half_h));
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
        let Some((_, source)) = self.photo else {
            return;
        };
        if event.click_count >= 2 {
            if self.zoom == ZoomMode::Fit {
                // 双击适应模式时，以点击位置为中心切到 100%。
                if let (Some(viewport), Some(bounds)) = (self.viewport, self.bounds) {
                    let scale = f64::from(window.scale_factor());
                    let rect = fit_photo(source, viewport);
                    let lx = f64::from((event.position.x - bounds.origin.x).as_f32()) * scale;
                    let ly = f64::from((event.position.y - bounds.origin.y).as_f32()) * scale;
                    let u = ((lx - f64::from(rect.offset.0)) / f64::from(rect.size.width))
                        .clamp(0.0, 1.0);
                    let v = ((ly - f64::from(rect.offset.1)) / f64::from(rect.size.height))
                        .clamp(0.0, 1.0);
                    self.pan_center = (u * f64::from(source.width), v * f64::from(source.height));
                }
                self.zoom = ZoomMode::OneToOne;
                self.clamp_pan();
            } else {
                self.zoom = ZoomMode::Fit;
                self.drag_pan = None;
            }
            self.request(Phase::Settled);
            cx.notify();
            return;
        }
        if self.zoom == ZoomMode::OneToOne {
            self.drag_pan = Some((event.position, self.pan_center));
            cx.notify();
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let Some((start_pos, start_center)) = self.drag_pan else {
            return;
        };
        if !event.dragging() {
            self.drag_pan = None;
            self.request(Phase::Settled);
            return;
        }
        let scale = f64::from(window.scale_factor());
        let dx = f64::from((event.position.x - start_pos.x).as_f32()) * scale;
        let dy = f64::from((event.position.y - start_pos.y).as_f32()) * scale;
        self.pan_center = (start_center.0 - dx, start_center.1 - dy);
        self.clamp_pan();
        self.request(Phase::Interactive);
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.drag_pan.take().is_some() {
            self.request(Phase::Settled);
            cx.notify();
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let (Some(current), Some((_, source)), Some(viewport)) =
            (&self.current, self.photo, self.viewport)
        else {
            return;
        };
        let frame = &current.frame;
        let scale = window.scale_factor();
        let rect = match self.zoom {
            ZoomMode::Fit => fit_photo(source, viewport),
            ZoomMode::OneToOne => region_for_one_to_one(source, viewport, self.pan_center).1,
        };
        let image_bounds = Bounds::new(
            point(
                bounds.origin.x + px(rect.offset.0 as f32 / scale),
                bounds.origin.y + px(rect.offset.1 as f32 / scale),
            ),
            size(
                px(rect.size.width as f32 / scale),
                px(rect.size.height as f32 / scale),
            ),
        );
        let is_new = self.in_atlas.as_ref().map(|image| image.id) != Some(frame.image.id);

        let upload_start = Instant::now();
        if let Err(error) = window.paint_image(
            bounds,
            image_bounds,
            Corners::default(),
            frame.image.clone(),
            0,
            false,
        ) {
            log::error!("预览帧画进图集失败: {error:#}");
            return;
        }
        let upload_end = Instant::now();
        if !is_new {
            return;
        }

        if let Some(previous) = self.in_atlas.replace(frame.image.clone())
            && let Err(error) = window.drop_image(previous)
        {
            log::error!("从图集释放上一帧失败: {error:#}");
        }
        let release_end = Instant::now();

        if let Some(observer) = &mut self.observer {
            observer(&PaintedFrame {
                seq: frame.seq,
                size: frame.size,
                times: frame.times,
                received: current.received,
                upload_start,
                upload: upload_end - upload_start,
                release: release_end - upload_end,
            });
        }
    }
}

impl Render for PreviewPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout_pane = cx.entity();
        let paint_pane = cx.entity();
        let cursor = match (self.zoom, self.drag_pan.is_some()) {
            (ZoomMode::OneToOne, true) => CursorStyle::ClosedHand,
            (ZoomMode::OneToOne, false) => CursorStyle::OpenHand,
            (ZoomMode::Fit, _) => CursorStyle::Arrow,
        };
        div()
            .size_full()
            .cursor(cursor)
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
                        layout_pane.update(cx, |pane, cx| {
                            pane.bounds = Some(bounds);
                            pane.set_viewport(viewport, cx);
                        });
                    },
                    move |bounds, (), window, cx| {
                        paint_pane.update(cx, |pane, _| pane.paint(bounds, window));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{PhotoRect, fit_photo, region_for_one_to_one};
    use spektrum_core::pipeline::Size;
    use spektrum_core::schedule::RenderRegion;

    #[test]
    fn one_to_one_region_clamps_and_centers() {
        // 大照片在视口内按中心裁出 1:1 区域并夹紧边界。
        let (reg, rect) =
            region_for_one_to_one(Size::new(6000, 4000), Size::new(1000, 800), (0.0, 0.0));
        assert_eq!(
            reg,
            RenderRegion {
                origin: [0, 0],
                size: Size::new(1000, 800),
            }
        );
        assert_eq!(rect.offset, (0, 0));

        let (reg2, _) = region_for_one_to_one(
            Size::new(6000, 4000),
            Size::new(1000, 800),
            (9999.0, 9999.0),
        );
        assert_eq!(reg2.origin, [5000, 3200]);

        // 小于视口的照片整幅 1:1 居中显示。
        let (small, small_rect) =
            region_for_one_to_one(Size::new(400, 300), Size::new(1000, 800), (200.0, 150.0));
        assert_eq!(small.origin, [0, 0]);
        assert_eq!(small.size, Size::new(400, 300));
        assert_eq!(small_rect.offset, (300, 250));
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
}
