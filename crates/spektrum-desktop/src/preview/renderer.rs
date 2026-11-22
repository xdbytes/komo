//! 预览渲染线程。
//!
//! 界面线程只做两件事：发请求（新的视口尺寸或参数），收结果（一张 `RenderImage`）。
//! GPU 提交、等待、读回和拷贝都在这个线程里，不占界面线程的帧时间。
//!
//! 请求会合并：渲染线程忙的时候来的多个请求只保留最新的一个。
//! 结果也会合并：界面还没取走上一帧时，新帧直接替换它（被替换的帧从没进过图集，直接丢弃）。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context as _, Result};
use gpui_kit::RenderImage;
use spektrum_core::display_encode::{ChannelOrder, DisplayEncoder};
use spektrum_core::edit::EditState;
use spektrum_core::pipeline::{Gpu, Pipeline, RenderGeometry, RenderParams, Size};

use super::gpu::GpuContext;
use super::readback::{MapResult, StagingRing};
use super::test_pattern::TestPattern;

/// 一次渲染请求。
#[derive(Clone, Copy, Debug)]
pub struct RenderRequest {
    pub seq: u64,
    /// 视口的物理像素尺寸。
    pub size: (u32, u32),
    /// 测试图参数（滑块值）。
    pub param: f32,
    /// 界面发出请求的时刻。
    pub requested: Instant,
}

/// 一帧经过的各个时间点（渲染线程这一侧）。基准测试读它们；正常运行时只是几次 `Instant::now()`。
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(feature = "bench"), allow(dead_code))]
pub struct FrameTimes {
    pub requested: Instant,
    /// 提交渲染命令的时刻（渲染和读回分两次提交，这是第一次）。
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
    pub size: (u32, u32),
    pub image: Arc<RenderImage>,
    pub times: FrameTimes,
}

struct Shared {
    request: Mutex<Option<RenderRequest>>,
    request_ready: Condvar,
    latest: Mutex<Option<RenderedFrame>>,
    shutdown: AtomicBool,
    superseded: AtomicU64,
    rendered: AtomicU64,
}

/// 界面线程持有的句柄。drop 时通知渲染线程退出并等它结束。
pub struct PreviewRenderer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    next_seq: u64,
}

/// 界面线程用来异步接收新帧。
pub struct FrameReceiver {
    shared: Arc<Shared>,
    wake: async_channel::Receiver<()>,
}

impl PreviewRenderer {
    pub fn spawn(gpu: GpuContext) -> Result<(Self, FrameReceiver)> {
        let shared = Arc::new(Shared {
            request: Mutex::new(None),
            request_ready: Condvar::new(),
            latest: Mutex::new(None),
            shutdown: AtomicBool::new(false),
            superseded: AtomicU64::new(0),
            rendered: AtomicU64::new(0),
        });
        // 容量 1：唤醒信号只需要“有新帧”这一位，满了说明界面已经会醒。
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("preview-render".into())
            .spawn({
                let shared = shared.clone();
                move || render_thread(gpu, shared, wake_tx)
            })
            .context("启动预览渲染线程失败")?;
        Ok((
            Self {
                shared: shared.clone(),
                thread: Some(thread),
                next_seq: 0,
            },
            FrameReceiver {
                shared,
                wake: wake_rx,
            },
        ))
    }

    /// 请求渲染一帧。渲染线程还没开始处理的旧请求会被这个替换掉。
    pub fn request(&mut self, size: (u32, u32), param: f32) {
        self.next_seq += 1;
        let request = RenderRequest {
            seq: self.next_seq,
            size,
            param,
            requested: Instant::now(),
        };
        *self.shared.request.lock().expect("请求锁中毒") = Some(request);
        self.shared.request_ready.notify_one();
    }

    /// 渲染完、但在界面取走前就被更新的帧替换掉的帧数。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn superseded_frames(&self) -> u64 {
        self.shared.superseded.load(Ordering::Relaxed)
    }

    /// 渲染线程完成的帧数。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn rendered_frames(&self) -> u64 {
        self.shared.rendered.load(Ordering::Relaxed)
    }
}

impl Drop for PreviewRenderer {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.shared.request_ready.notify_all();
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
    request: RenderRequest,
    slot: usize,
    render_index: wgpu::SubmissionIndex,
    readback_index: wgpu::SubmissionIndex,
    map_result: MapResult,
    submitted: Instant,
}

/// 渲染线程持有的一整条链：引擎替身（测试图）→ 引擎流水线 → 读回缓冲。
struct PreviewChain {
    pattern: TestPattern,
    /// 引擎流水线。目前只有显示编码一个环节（线性 RGB → sRGB → TPDF 抖动 → 8 位），
    /// 按 BGRA 字节顺序写出；输入转换、曝光在 M2 后面几步加进来。输出纹理由流水线持有，
    /// 视口尺寸变了才重建。
    engine: Pipeline,
    /// 交给引擎的编辑状态。参数面板在 M2 的桌面那一步接上，现在一直是默认值。
    state: EditState,
    staging: StagingRing,
}

impl PreviewChain {
    fn new(device: &wgpu::Device) -> Self {
        // RenderImage 要 BGRA 字节顺序；按这个顺序写出，读回后不用再换通道。
        let engine = Pipeline::new(vec![Box::new(DisplayEncoder::new(
            device,
            ChannelOrder::Bgra,
        ))])
        .expect("只有一个环节，总能串起来");
        Self {
            pattern: TestPattern::new(device),
            engine,
            state: EditState::default(),
            staging: StagingRing::new(),
        }
    }

    /// 录制并提交一帧：渲染（引擎替身 + 引擎流水线）一次提交，读回拷贝另一次提交，
    /// 这样能分别看到渲染完成和读回完成的时刻。
    fn submit(&mut self, gpu: &GpuContext, request: RenderRequest) -> InFlight {
        let slot = self.staging.acquire(&gpu.device, request.size);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview-render"),
            });
        let linear = self.pattern.encode(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            request.size,
            request.param,
        );
        let (width, height) = request.size;
        let params = RenderParams {
            state: &self.state,
            // 测试图直接按视口尺寸画，没有缩放。
            geometry: RenderGeometry::unscaled(Size::new(width, height)),
        };
        let handles = Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        };
        let bgra = self.engine.record(handles, &params, &mut encoder, linear);
        let submitted = Instant::now();
        let render_index = gpu.queue.submit([encoder.finish()]);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview-readback"),
            });
        self.staging.encode_copy(slot, &mut encoder, bgra);
        let readback_index = gpu.queue.submit([encoder.finish()]);
        let map_result = self.staging.map(slot);

        InFlight {
            request,
            slot,
            render_index,
            readback_index,
            map_result,
            submitted,
        }
    }

    /// 等这一帧的 GPU 工作完成，读回像素，包成 RenderImage。
    fn finish(&mut self, gpu: &GpuContext, frame: InFlight) -> Result<RenderedFrame> {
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
        // 先归还缓冲再处理错误，保证流水线不会卡住。
        let pixels = self.staging.take_pixels(frame.slot, &frame.map_result);
        waited?;
        let pixels = pixels?;

        let (width, height) = frame.request.size;
        let buffer =
            image::RgbaImage::from_raw(width, height, pixels).context("像素字节数和尺寸对不上")?;
        // RenderImage 的字节顺序是 BGRA；显示编码已经按 ChannelOrder::Bgra 写出。
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        let copied = Instant::now();

        Ok(RenderedFrame {
            seq: frame.request.seq,
            size: frame.request.size,
            image,
            times: FrameTimes {
                requested: frame.request.requested,
                submitted: frame.submitted,
                render_done,
                mapped,
                copied,
            },
        })
    }
}

fn render_thread(gpu: GpuContext, shared: Arc<Shared>, wake: async_channel::Sender<()>) {
    let mut chain = PreviewChain::new(&gpu.device);
    let mut in_flight: Option<InFlight> = None;

    loop {
        // 没有在途帧时阻塞等请求；有在途帧时只看一眼，有新请求就先提交，让 GPU 和下面的
        // CPU 拷贝重叠（两块读回缓冲轮换）。
        let request = {
            let mut pending = shared.request.lock().expect("请求锁中毒");
            if in_flight.is_none() {
                while pending.is_none() && !shared.shutdown.load(Ordering::Acquire) {
                    pending = shared.request_ready.wait(pending).expect("请求锁中毒");
                }
            }
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            pending.take()
        };
        let request = request.filter(|request| request.size.0 > 0 && request.size.1 > 0);

        let next = request.map(|request| chain.submit(&gpu, request));

        if let Some(previous) = in_flight.take() {
            match chain.finish(&gpu, previous) {
                Ok(frame) => {
                    shared.rendered.fetch_add(1, Ordering::Relaxed);
                    let replaced = shared.latest.lock().expect("帧锁中毒").replace(frame);
                    if replaced.is_some() {
                        shared.superseded.fetch_add(1, Ordering::Relaxed);
                    }
                    // 被替换的旧帧在这里释放，不占界面线程。
                    drop(replaced);
                    let _ = wake.try_send(());
                }
                Err(error) => log::error!("预览帧读回失败: {error:#}"),
            }
        }
        in_flight = next;
    }

    // 退出前等 GPU 把在途工作做完，再释放资源。
    if let Some(previous) = in_flight.take() {
        let _ = chain.finish(&gpu, previous);
    }
}
