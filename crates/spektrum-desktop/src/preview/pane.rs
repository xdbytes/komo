//! 预览面板：把渲染线程交来的 RenderImage 画进 GPUI，并管理它们在图集里的生命周期。
//!
//! GPUI 按 `ImageId` 缓存图集里的图块，而每个新的 `RenderImage` 都有新的 `ImageId`，
//! 所以换帧时必须用 `drop_image` 把上一帧从图集释放，否则图集会一直涨。
//! 释放放在新帧画进图集之后：Metal 的命令缓冲会持有它用到的纹理，
//! 上一帧如果还在 GPU 上合成，纹理要等那一帧完成才真正释放。

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::renderer::{FrameReceiver, FrameTimes, PreviewRenderer, RenderedFrame};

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

pub struct PreviewPane {
    renderer: PreviewRenderer,
    param: f32,
    /// 最近一次布局得到的视口物理像素尺寸。
    viewport: Option<(u32, u32)>,
    requested: Option<((u32, u32), f32)>,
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
    pub fn new(
        renderer: PreviewRenderer,
        frames: FrameReceiver,
        param: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let receive = cx.spawn(async move |this, cx| {
            while let Some(frame) = frames.next().await {
                let received = Instant::now();
                let accepted = this.update(cx, |pane, cx| {
                    pane.current = Some(Received { frame, received });
                    cx.notify();
                });
                if accepted.is_err() {
                    break;
                }
            }
        });
        Self {
            renderer,
            param,
            viewport: None,
            requested: None,
            current: None,
            in_atlas: None,
            observer: None,
            _receive: receive,
        }
    }

    pub fn set_param(&mut self, param: f32) {
        self.param = param;
        self.request_if_needed();
    }

    /// 测量用：每当一帧第一次画进图集时回调。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn set_observer(&mut self, observer: Option<PaintObserver>) {
        self.observer = observer;
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn viewport(&self) -> Option<(u32, u32)> {
        self.viewport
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

    fn set_viewport(&mut self, viewport: (u32, u32)) {
        if self.viewport != Some(viewport) {
            self.viewport = Some(viewport);
            self.request_if_needed();
        }
    }

    fn request_if_needed(&mut self) {
        let Some(size) = self.viewport else {
            return;
        };
        if size.0 == 0 || size.1 == 0 || self.requested == Some((size, self.param)) {
            return;
        }
        self.requested = Some((size, self.param));
        self.renderer.request(size, self.param);
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let Some(current) = &self.current else {
            return;
        };
        let frame = &current.frame;
        let scale = window.scale_factor();
        // 按 1:1 物理像素摆放。视口刚改尺寸、新帧还没到时，旧帧不缩放，超出部分裁掉。
        let image_bounds = Bounds::new(
            bounds.origin,
            size(
                px(frame.size.0 as f32 / scale),
                px(frame.size.1 as f32 / scale),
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
        canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                let viewport = (
                    (bounds.size.width.as_f32() * scale).round() as u32,
                    (bounds.size.height.as_f32() * scale).round() as u32,
                );
                layout_pane.update(cx, |pane, _| pane.set_viewport(viewport));
            },
            move |bounds, (), window, cx| {
                paint_pane.update(cx, |pane, _| pane.paint(bounds, window));
            },
        )
        .size_full()
    }
}
