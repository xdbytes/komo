//! 预览渲染线程：用引擎的渲染调度跑胶片流水线（`spektrum_core::chain::scheduler_with_target`）。
//!
//! 界面线程只做两件事：发请求（换照片、新的参数或显示尺寸），收结果（一张 `RenderImage`）。
//! 上传照片、GPU 提交、等待、读回和拷贝都在这个线程里，不占界面线程的帧时间。
//!
//! 请求序号、拖动中先出低分辨率、松手补全、过时结果不显示，都是引擎的渲染调度定的
//! （`docs/architecture.md` 第 3 节“渲染调度”）。这里只负责：
//!
//! - 序号由界面线程用 [`RequestClock`] 发（[`PreviewRenderer::request`]）；渲染线程还没开始的请求
//!   只留最新的一个。
//! - 渲染线程按 `Scheduler::start` / `step` 一步一步提交，最后一步一出来就提交读回（下一次 `step`
//!   之前，因为流水线每次写同一张输出纹理）。
//! - 读回之后、交给界面线程之前，问 [`DisplayGate::admit`] 这一帧还要不要显示。
//! - 界面还没取走上一帧时，新帧直接替换它（被替换的帧从没进过图集，直接丢弃）。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context as _, Result};
use gpui_kit::RenderImage;
use spektrum_core::chain;
use spektrum_core::display_encode::{ChannelOrder, DisplayEncoder};
use spektrum_core::edit::EditState;
use spektrum_core::film::FilmLibrary;
use spektrum_core::histogram::{GpuHistogram, HISTOGRAM_BUFFER_SIZE, HistogramData, HistogramRaw};
use spektrum_core::input_transform::{InputTransform, SourceColorSpace};
use spektrum_core::pipeline::{Gpu, Size};
use spektrum_core::schedule::{
    DisplayGate, Phase, Progress, RenderRegion, RenderRequest, Rendered, RequestClock, Scheduler,
    Seq,
};

use super::gpu::GpuContext;
use super::readback::{MapResult, StagingRing};
use crate::photo::{self, Photo};

/// 已上传到 GPU 的当前照片句柄（供缩略图渲染、自动测光与分块导出共用，避免重复占显存）。
#[derive(Clone)]
pub struct UploadedPhoto {
    pub id: u64,
    pub size: Size,
    pub texture: wgpu::Texture,
    pub color_space: SourceColorSpace,
}

/// 跨线程等待某张照片上传完成的轻量句柄。
#[derive(Clone)]
pub struct UploadedPhotoWaiter {
    shared: Arc<Shared>,
}

impl UploadedPhotoWaiter {
    /// 等待 `photo_id` 上传完成；若期间已切换到更新的照片或渲染线程退出则返回 `None`。
    pub fn wait(&self, photo_id: u64) -> Option<UploadedPhoto> {
        let mut guard = self.shared.uploaded.lock().expect("上传锁中毒");
        loop {
            if let Some(uploaded) = guard.as_ref()
                && uploaded.id == photo_id
            {
                return Some(uploaded.clone());
            }
            if self.shared.shutdown.load(Ordering::Acquire)
                || self.shared.latest_photo.load(Ordering::Acquire) != photo_id
            {
                return None;
            }
            guard = self.shared.uploaded_ready.wait(guard).expect("上传锁中毒");
        }
    }
}

/// 界面发给渲染线程的一次渲染。
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewRequest {
    pub phase: Phase,
    /// 这次渲染用的编辑状态（拖动中是还没记进撤销历史的临时值）。
    pub state: EditState,
    /// 照片在屏幕上占的物理像素（适应视口以后），不是整个视口。
    pub display: Size,
    /// 100% 缩放模式下仅渲染的源图 1:1 视口子区域；`None` 表示整幅适应视口（UX-06）。
    pub region: Option<RenderRegion>,
    /// 这是第几张打开的照片（[`PreviewRenderer::open`] 给的代号）。
    pub photo: u64,
    /// 为 `true` 时跳过胶片模拟链路，直接经引擎 `InputTransform → DisplayEncoder` 显示原图（按住对比原图）。
    pub original: bool,
}

/// 一帧经过的各个时间点（渲染线程这一侧）。基准测试读它们；正常运行时只是几次 `Instant::now()`。
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(feature = "bench"), allow(dead_code))]
pub struct FrameTimes {
    pub requested: Instant,
    /// 最后一步（流水线）提交的时刻。读回另外提交一次，这样能分别看到渲染完成和读回完成的时刻。
    pub submitted: Instant,
    /// 观察到渲染那次提交执行完的时刻。
    pub render_done: Instant,
    /// 读回缓冲映射完成的时刻：`copy_texture_to_buffer` 已执行完，`map_async` 已回调。
    pub mapped: Instant,
    /// 像素已拷进 RenderImage 自有内存的时刻。
    pub copied: Instant,
}

/// 渲染线程交给界面的一帧。
pub struct RenderedFrame {
    pub seq: u64,
    /// 哪一张照片的（[`PreviewRequest::photo`]）。
    pub photo: u64,
    /// 渲染尺寸。拖动中超过门槛时比显示尺寸小，界面放大显示。
    pub size: (u32, u32),
    /// 若本次为局部 1:1 区域渲染，记录请求的源图区域；`None` 表示整幅照片。
    pub region: Option<RenderRegion>,
    /// 局部区域渲染时这张图实际盖住的原图矩形 `[x, y, 宽, 高]`（原图像素，可以是小数）：拖动中降分辨率时
    /// 图比区域小、按这块矩形放大显示（D-40 补充一）。整幅照片时为 `None`。
    pub source_rect: Option<[f64; 4]>,
    pub image: Arc<RenderImage>,
    /// 整幅预览帧统计出的极简 RGB/亮度直方图（局部 1:1 区域渲染时为 `None`，保持整幅统计稳定）。
    pub histogram: Option<HistogramData>,
    pub times: FrameTimes,
}

/// 发给渲染线程、它还没取走的东西。
#[derive(Default)]
struct Pending {
    /// 新打开的照片和它的代号。
    photo: Option<(Photo, u64)>,
    request: Option<Queued>,
}

struct Queued {
    engine: RenderRequest,
    region: Option<RenderRegion>,
    photo: u64,
    original: bool,
    requested: Instant,
}

struct Shared {
    pending: Mutex<Pending>,
    pending_ready: Condvar,
    latest: Mutex<Option<RenderedFrame>>,
    uploaded: Mutex<Option<UploadedPhoto>>,
    uploaded_ready: Condvar,
    latest_photo: AtomicU64,
    shutdown: AtomicBool,
    superseded: AtomicU64,
    rendered: AtomicU64,
    discarded: AtomicU64,
}

/// 界面线程持有的句柄。drop 时通知渲染线程退出并等它结束。
pub struct PreviewRenderer {
    gpu: Arc<GpuContext>,
    shared: Arc<Shared>,
    clock: RequestClock,
    thread: Option<JoinHandle<()>>,
}

/// 界面线程用来异步接收新帧。
pub struct FrameReceiver {
    shared: Arc<Shared>,
    wake: async_channel::Receiver<()>,
}

impl PreviewRenderer {
    pub fn spawn(gpu: Arc<GpuContext>, library: Arc<FilmLibrary>) -> Result<(Self, FrameReceiver)> {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            pending_ready: Condvar::new(),
            latest: Mutex::new(None),
            uploaded: Mutex::new(None),
            uploaded_ready: Condvar::new(),
            latest_photo: AtomicU64::new(0),
            shutdown: AtomicBool::new(false),
            superseded: AtomicU64::new(0),
            rendered: AtomicU64::new(0),
            discarded: AtomicU64::new(0),
        });
        let clock = RequestClock::new();
        // 容量 1：唤醒信号只需要“有新帧”这一位，满了说明界面已经会醒。
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("preview-render".into())
            .spawn({
                let gpu = gpu.clone();
                let shared = shared.clone();
                let clock = clock.clone();
                move || render_thread(gpu, library, shared, clock, wake_tx)
            })
            .context("启动预览渲染线程失败")?;
        Ok((
            Self {
                gpu,
                shared: shared.clone(),
                clock,
                thread: Some(thread),
            },
            FrameReceiver {
                shared,
                wake: wake_rx,
            },
        ))
    }

    /// 供自动测光、缩略图渲染与分块导出复用的 GPU 设备与队列。
    pub fn gpu(&self) -> Arc<GpuContext> {
        self.gpu.clone()
    }

    /// 跨线程等待已上传原图纹理的句柄。
    pub fn uploaded_waiter(&self) -> UploadedPhotoWaiter {
        UploadedPhotoWaiter {
            shared: self.shared.clone(),
        }
    }

    /// 换照片，代号是 `photo`。渲染线程上传它、交给渲染调度；还没取走的旧照片和旧请求一起作废。
    /// `request` 是这张照片的第一个请求（还不知道显示尺寸时为 `None`）。
    pub fn open(&mut self, photo: Photo, photo_id: u64, request: Option<PreviewRequest>) {
        self.shared.latest_photo.store(photo_id, Ordering::Release);
        self.shared.uploaded_ready.notify_all();
        let queued = request.map(|request| self.queue(request));
        let mut pending = self.shared.pending.lock().expect("请求锁中毒");
        pending.photo = Some((photo, photo_id));
        pending.request = queued;
        drop(pending);
        self.shared.pending_ready.notify_one();
    }

    /// 请求渲染一帧。渲染线程还没开始处理的旧请求会被这个替换掉。
    pub fn request(&mut self, request: PreviewRequest) {
        let queued = self.queue(request);
        self.shared.pending.lock().expect("请求锁中毒").request = Some(queued);
        self.shared.pending_ready.notify_one();
    }

    /// 发序号：比之前发过的都大（`RequestClock`，D-16）。
    fn queue(&self, request: PreviewRequest) -> Queued {
        Queued {
            engine: RenderRequest {
                seq: self.clock.issue(),
                phase: request.phase,
                state: request.state,
                display: request.display,
            },
            region: request.region,
            photo: request.photo,
            original: request.original,
            requested: Instant::now(),
        }
    }

    /// 渲染完、但在界面取走前就被更新的帧替换掉的帧数。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn superseded_frames(&self) -> u64 {
        self.shared.superseded.load(Ordering::Relaxed)
    }

    /// 渲染线程交给界面的帧数（`DisplayGate` 放行的）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn rendered_frames(&self) -> u64 {
        self.shared.rendered.load(Ordering::Relaxed)
    }

    /// 读回了、但 `DisplayGate` 判定过时而没交给界面的帧数。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn discarded_frames(&self) -> u64 {
        self.shared.discarded.load(Ordering::Relaxed)
    }
}

impl Drop for PreviewRenderer {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.shared.pending_ready.notify_all();
        self.shared.uploaded_ready.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl FrameReceiver {
    /// 等下一帧；渲染线程退出后返回 `None`。
    pub async fn next(&self) -> Option<RenderedFrame> {
        loop {
            self.wake.recv().await.ok()?;
            if let Some(frame) = self.shared.latest.lock().expect("帧锁中毒").take() {
                return Some(frame);
            }
        }
    }
}

/// 已提交、还没读回的一帧。
struct InFlight {
    seq: Seq,
    phase: Phase,
    photo: u64,
    size: Size,
    region: Option<RenderRegion>,
    source_rect: Option<[f64; 4]>,
    requested: Instant,
    slot: usize,
    render_index: wgpu::SubmissionIndex,
    readback_index: wgpu::SubmissionIndex,
    map_result: MapResult,
    /// 整幅帧才统计直方图（局部 1:1 渲染不算）：直方图读回缓冲的映射结果。
    histogram_map: Option<MapResult>,
    submitted: Instant,
}

/// 渲染线程持有的一整条链：渲染调度（输入转换 → 胶片 → 显示编码）→ 读回缓冲。
struct PreviewChain {
    /// 显示编码按 BGRA 字节顺序写出：RenderImage 要这个顺序，读回后不用再换通道。
    scheduler: Scheduler,
    /// 按住对比原图时复用的引擎显示编码管线（跳过胶片模拟，直接 `InputTransform → DisplayEncoder`）。
    display_encoder: DisplayEncoder,
    /// 当前照片的原图纹理与输入转换管线（用于原图对比）。
    source_uploaded: Option<UploadedPhoto>,
    source_input: Option<InputTransform>,
    gate: DisplayGate,
    staging: StagingRing,
    histogram: HistogramReadback,
    /// 渲染调度里现在是哪张照片。
    photo: Option<u64>,
}

impl PreviewChain {
    fn new(device: &wgpu::Device, library: Arc<FilmLibrary>) -> Self {
        let resolved = super::display_icc::detect_display_target();
        if let Some(reason) = &resolved.fallback_notice {
            log::warn!("显示器 ICC 暂不支持，已退回 sRGB 预览：{reason}");
        }
        Self {
            scheduler: chain::scheduler_with_target(
                device,
                library,
                &resolved.target,
                ChannelOrder::Bgra,
            ),
            display_encoder: DisplayEncoder::from_target(
                device,
                &resolved.target,
                ChannelOrder::Bgra,
            ),
            source_uploaded: None,
            source_input: None,
            gate: DisplayGate::new(),
            staging: StagingRing::new(),
            histogram: HistogramReadback::new(device),
            photo: None,
        }
    }

    fn set_photo(&mut self, gpu: &GpuContext, shared: &Shared, photo: Photo, photo_id: u64) {
        let started = Instant::now();
        let texture = photo::upload(&gpu.device, &gpu.queue, &photo);
        let uploaded = UploadedPhoto {
            id: photo_id,
            size: photo.size,
            texture: texture.clone(),
            color_space: photo.color_space.clone(),
        };
        {
            let mut slot = shared.uploaded.lock().expect("上传锁中毒");
            *slot = Some(uploaded.clone());
        }
        shared.uploaded_ready.notify_all();
        self.source_input = Some(InputTransform::new(&gpu.device, &photo.color_space));
        self.source_uploaded = Some(uploaded);
        self.scheduler
            .set_photo(handles(gpu), texture, &photo.color_space);
        self.photo = Some(photo_id);
        log::info!(
            "照片 {} 已上传：{}×{}，用时 {:.0} ms",
            photo.path.display(),
            photo.size.width,
            photo.size.height,
            started.elapsed().as_secs_f64() * 1e3
        );
        // 原图的 CPU 副本到这里释放，只留 GPU 上的那份。
    }

    /// 按渲染调度一步一步提交，最后一步一出来就提交读回。中途放弃（松手补全的请求又有了更新的
    /// 请求）或者还没有照片时返回 `None`。
    fn submit(
        &mut self,
        gpu: &GpuContext,
        clock: &RequestClock,
        queued: Queued,
    ) -> Option<InFlight> {
        if self.photo != Some(queued.photo) {
            // 发请求时的照片还没到渲染线程，或者已经换掉了。
            return None;
        }
        if queued.original {
            return self.submit_original(gpu, queued);
        }
        let rendered: Rendered = if let Some(region) = queued.region {
            let source = self.scheduler.photo_size()?;
            self.scheduler.render_region(
                handles(gpu),
                queued.engine.seq,
                queued.engine.phase,
                &queued.engine.state,
                source,
                region,
                clock,
            )?
        } else {
            let mut job = self.scheduler.start(queued.engine)?;
            loop {
                match self.scheduler.step(handles(gpu), &mut job, clock) {
                    Progress::Submitted => {}
                    Progress::Done(rendered) => break rendered,
                    Progress::Abandoned => return None,
                }
            }
        };
        let submitted = Instant::now();

        // 流水线每次写同一张输出纹理：读回要在下一次 step 之前提交（同一个队列按提交顺序执行）。
        let size = rendered.geometry.output_size();
        let source_rect = queued.region.map(|_| rendered.geometry.source_rect());
        let slot = self.staging.acquire(&gpu.device, (size.width, size.height));
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview-readback"),
            });
        self.staging
            .encode_copy(slot, &mut encoder, &rendered.texture);
        let with_histogram = queued.region.is_none();
        if with_histogram {
            self.histogram
                .encode(gpu, &mut encoder, &rendered.texture, slot);
        }
        let readback_index = gpu.queue.submit([encoder.finish()]);
        let map_result = self.staging.map(slot);
        let histogram_map = with_histogram.then(|| self.histogram.map(slot));

        Some(InFlight {
            seq: rendered.seq,
            phase: rendered.phase,
            photo: queued.photo,
            size,
            region: queued.region,
            source_rect,
            requested: queued.requested,
            slot,
            render_index: rendered.submission,
            readback_index,
            map_result,
            histogram_map,
            submitted,
        })
    }

    /// 跳过胶片模拟链路，直接经引擎 `InputTransform(匹配负片曝光) → DisplayEncoder` 渲染当前视口原图。
    fn submit_original(&mut self, gpu: &GpuContext, queued: Queued) -> Option<InFlight> {
        let uploaded = self.source_uploaded.as_ref()?;
        let input = self.source_input.as_mut()?;
        let matched = uploaded
            .color_space
            .with_exposure_ev(queued.engine.state.film.exposure);
        input.set_color_space(&gpu.queue, &matched);
        let size = if let Some(region) = queued.region {
            Size::new(
                region.size.width.min(uploaded.size.width).max(1),
                region.size.height.min(uploaded.size.height).max(1),
            )
        } else {
            Size::new(
                queued.engine.display.width.min(uploaded.size.width).max(1),
                queued
                    .engine
                    .display
                    .height
                    .min(uploaded.size.height)
                    .max(1),
            )
        };

        let linear = InputTransform::create_output(&gpu.device, size);
        let display_tex = DisplayEncoder::create_output(&gpu.device, size.width, size.height);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview-original"),
            });
        if let Some(region) = queued.region {
            input.transform_region(
                handles(gpu),
                &mut encoder,
                &uploaded.texture,
                &linear,
                uploaded.size,
                region.origin,
            );
        } else {
            input.transform(&gpu.device, &mut encoder, &uploaded.texture, &linear);
        }
        self.display_encoder
            .encode(&gpu.device, &mut encoder, &linear, &display_tex);
        let render_index = gpu.queue.submit([encoder.finish()]);
        let submitted = Instant::now();

        let slot = self.staging.acquire(&gpu.device, (size.width, size.height));
        let mut readback = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview-original-readback"),
            });
        self.staging.encode_copy(slot, &mut readback, &display_tex);
        let with_histogram = queued.region.is_none();
        if with_histogram {
            self.histogram
                .encode(gpu, &mut readback, &display_tex, slot);
        }
        let readback_index = gpu.queue.submit([readback.finish()]);
        let map_result = self.staging.map(slot);
        let histogram_map = with_histogram.then(|| self.histogram.map(slot));

        Some(InFlight {
            seq: queued.engine.seq,
            phase: queued.engine.phase,
            photo: queued.photo,
            size,
            region: queued.region,
            source_rect: queued.region.map(|region| {
                [
                    f64::from(region.origin[0]),
                    f64::from(region.origin[1]),
                    f64::from(size.width),
                    f64::from(size.height),
                ]
            }),
            requested: queued.requested,
            slot,
            render_index,
            readback_index,
            map_result,
            histogram_map,
            submitted,
        })
    }

    /// 等这一帧的 GPU 工作完成，读回像素。过时的（`DisplayGate` 不放行）返回 `Ok(None)`，
    /// 不再拷进 RenderImage。
    fn finish(
        &mut self,
        gpu: &GpuContext,
        clock: &RequestClock,
        frame: InFlight,
    ) -> Result<Option<RenderedFrame>> {
        let waited = gpu
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(frame.render_index),
                timeout: None,
            })
            .context("等待渲染完成");
        let render_done = Instant::now();
        let waited = waited.and_then(|_| {
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(frame.readback_index),
                    timeout: None,
                })
                .context("等待读回完成")
        });
        let mapped = Instant::now();

        // 读回以后、交给界面之前问：越晚问越准（架构第 3 节）。
        if !self.gate.admit(frame.seq, frame.phase, clock) {
            self.staging.release(frame.slot, &frame.map_result);
            if let Some(map) = &frame.histogram_map {
                self.histogram.release(frame.slot, map);
            }
            waited?;
            return Ok(None);
        }

        // 先归还缓冲再处理错误，保证流水线不会卡住。
        let pixels = self.staging.take_pixels(frame.slot, &frame.map_result);
        let histogram = frame
            .histogram_map
            .as_ref()
            .and_then(|map| self.histogram.take(frame.slot, map));
        waited?;
        let pixels = pixels?;

        let (width, height) = (frame.size.width, frame.size.height);
        let buffer =
            image::RgbaImage::from_raw(width, height, pixels).context("像素字节数和尺寸对不上")?;
        // RenderImage 的字节顺序是 BGRA；显示编码已经按 ChannelOrder::Bgra 写出。
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        let copied = Instant::now();

        Ok(Some(RenderedFrame {
            seq: frame.seq.get(),
            photo: frame.photo,
            size: (width, height),
            region: frame.region,
            source_rect: frame.source_rect,
            image,
            histogram,
            times: FrameTimes {
                requested: frame.requested,
                submitted: frame.submitted,
                render_done,
                mapped,
                copied,
            },
        }))
    }
}

/// 实时直方图：引擎的 [`GpuHistogram`] 在读回预览帧的同一次提交里统计显示编码输出，
/// 结果（1,040 字节）拷进和预览读回缓冲一一对应的两块小缓冲轮换读回（和 Web 端同一份实现）。
struct HistogramReadback {
    histogram: GpuHistogram,
    buffers: [wgpu::Buffer; 2],
}

impl HistogramReadback {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("histogram-readback"),
                size: HISTOGRAM_BUFFER_SIZE,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            histogram: GpuHistogram::new(device),
            buffers: [buffer(), buffer()],
        }
    }

    /// 录制统计 `texture` 并拷进第 `slot` 块读回缓冲的命令（`slot` 和预览读回缓冲同号）。
    fn encode(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        slot: usize,
    ) {
        self.histogram
            .record(handles(gpu), encoder, texture, ChannelOrder::Bgra);
        encoder.copy_buffer_to_buffer(
            self.histogram.output_buffer(),
            0,
            &self.buffers[slot],
            0,
            HISTOGRAM_BUFFER_SIZE,
        );
    }

    /// 在提交之后调用：请求映射，结果在下一次 `Device::poll` 时写进返回值。
    fn map(&self, slot: usize) -> MapResult {
        let result: MapResult = Arc::new(Mutex::new(None));
        let sink = result.clone();
        self.buffers[slot].map_async(wgpu::MapMode::Read, .., move |status| {
            *sink.lock().expect("map 结果锁中毒") = Some(status);
        });
        result
    }

    /// 这一帧不要了：映射成功的话解除映射。
    fn release(&self, slot: usize, map: &MapResult) {
        if matches!(map.lock().expect("map 结果锁中毒").take(), Some(Ok(()))) {
            self.buffers[slot].unmap();
        }
    }

    /// 读出归一化后的直方图并解除映射；映射失败时记日志、返回 `None`（这一帧不更新直方图）。
    fn take(&self, slot: usize, map: &MapResult) -> Option<HistogramData> {
        match map.lock().expect("map 结果锁中毒").take() {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                log::warn!("直方图读回映射失败: {error}");
                return None;
            }
            None => return None,
        }
        let buffer = &self.buffers[slot];
        let raw = match buffer.slice(..).get_mapped_range() {
            Ok(mapped) => Some(HistogramRaw::from_bytes(&mapped)),
            Err(error) => {
                log::warn!("读取直方图映射内存失败: {error}");
                None
            }
        };
        buffer.unmap();
        raw.map(|raw| raw.normalize())
    }
}

fn handles(gpu: &GpuContext) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

fn render_thread(
    gpu: Arc<GpuContext>,
    library: Arc<FilmLibrary>,
    shared: Arc<Shared>,
    clock: RequestClock,
    wake: async_channel::Sender<()>,
) {
    let mut chain = PreviewChain::new(&gpu.device, library);
    let mut in_flight: Option<InFlight> = None;

    loop {
        // 没有在途帧时阻塞等请求；有在途帧时只看一眼，有新请求就先提交，让 GPU 和下面的
        // CPU 拷贝重叠（两块读回缓冲轮换）。
        let Pending { photo, request } = {
            let mut pending = shared.pending.lock().expect("请求锁中毒");
            if in_flight.is_none() {
                while pending.photo.is_none()
                    && pending.request.is_none()
                    && !shared.shutdown.load(Ordering::Acquire)
                {
                    pending = shared.pending_ready.wait(pending).expect("请求锁中毒");
                }
            }
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            std::mem::take(&mut *pending)
        };

        if let Some((photo, photo_id)) = photo {
            chain.set_photo(&gpu, &shared, photo, photo_id);
        }
        let next = request.and_then(|queued| chain.submit(&gpu, &clock, queued));

        if let Some(previous) = in_flight.take() {
            match chain.finish(&gpu, &clock, previous) {
                Ok(Some(frame)) => {
                    shared.rendered.fetch_add(1, Ordering::Relaxed);
                    let replaced = shared.latest.lock().expect("帧锁中毒").replace(frame);
                    if replaced.is_some() {
                        shared.superseded.fetch_add(1, Ordering::Relaxed);
                    }
                    // 被替换的旧帧在这里释放，不占界面线程。
                    drop(replaced);
                    let _ = wake.try_send(());
                }
                Ok(None) => {
                    shared.discarded.fetch_add(1, Ordering::Relaxed);
                }
                Err(error) => log::error!("预览帧读回失败: {error:#}"),
            }
        }
        in_flight = next;
    }

    // 退出前等 GPU 把在途工作做完，再释放资源。
    if let Some(previous) = in_flight.take() {
        let _ = chain.finish(&gpu, &clock, previous);
    }
}
