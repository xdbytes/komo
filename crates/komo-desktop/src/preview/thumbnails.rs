//! 批量缩略图渲染与自动测光（UX-05、SIM-03，D-36）：
//! - **自动测光**：复用引擎 `InputTransform` 将已上传原图缩放到长边 ≤ 512 px 的工作空间线性 Rec.2020
//!   `rgba32float` 纹理，读回后调用 `komo_core::film::auto_exposure_rgba32f`。
//! - **试条与胶片对比缩略图**：独立后台线程 + 独立 `RequestClock` + 独立 `Scheduler`（与主预览隔离，
//!   退出视图或变更选项时立即取消剩余格）；同一批次复用 `Scheduler` 内的输入转换缓存，印放类试条
//!   同时复用负片缓存。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result};
use gpui_kit::RenderImage;
use komo_core::chain;
use komo_core::display_encode::ChannelOrder;
use komo_core::edit::EditState;
use komo_core::film::{self, FilmLibrary};
use komo_core::input_transform::InputTransform;
use komo_core::pipeline::{Gpu, Size};
use komo_core::schedule::{Phase, RenderRequest, RequestClock, Scheduler};

use super::gpu::GpuContext;
use super::readback::StagingRing;
use super::renderer::UploadedPhoto;

/// 自动测光使用的最大长边（像素）：面积平均降采样兼顾精度与速度（< 2 ms）。
const AUTO_EXPOSURE_MAX_SIDE: u32 = 512;

/// 按长边上限等比缩放尺寸（不放大，宽高均 ≥ 1）。
pub fn fit_max_side(source: Size, max_side: u32) -> Size {
    let longest = source.width.max(source.height).max(1);
    if longest <= max_side {
        return source;
    }
    let scale = f64::from(max_side) / f64::from(longest);
    Size::new(
        ((f64::from(source.width) * scale).round() as u32).clamp(1, max_side),
        ((f64::from(source.height) * scale).round() as u32).clamp(1, max_side),
    )
}

/// 手动「自动测光」（SIM-03，D-36）：
/// 经引擎 `InputTransform` 得到工作空间线性 Rec.2020 缩略图并调用 `film::auto_exposure_rgba32f`。
pub fn compute_auto_exposure(gpu: &GpuContext, uploaded: &UploadedPhoto) -> Result<f64> {
    let target = fit_max_side(uploaded.size, AUTO_EXPOSURE_MAX_SIDE);
    let input = InputTransform::new(&gpu.device, &uploaded.color_space);
    let output = InputTransform::create_output(&gpu.device, target);

    let tight_row = (target.width * 16) as usize;
    let padded_row = (target.width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("auto-exposure-readback"),
        size: u64::from(padded_row) * u64::from(target.height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("auto-exposure"),
        });
    input.transform(&gpu.device, &mut encoder, &uploaded.texture, &output);
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &output,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(target.height),
            },
        },
        wgpu::Extent3d {
            width: target.width,
            height: target.height,
            depth_or_array_layers: 1,
        },
    );
    let sub = gpu.queue.submit([encoder.finish()]);
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(sub),
        timeout: None,
    });

    let (tx, rx) = mpsc::channel();
    staging.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = tx.send(result);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .context("自动测光读回回调未触发")?
        .context("自动测光读回缓冲映射失败")?;

    let mut floats = Vec::with_capacity((target.width * target.height * 4) as usize);
    {
        let mapped = staging
            .slice(..)
            .get_mapped_range()
            .context("读取自动测光映射内存失败")?;
        for row in mapped
            .chunks_exact(padded_row as usize)
            .take(target.height as usize)
        {
            for bytes in row[..tight_row].as_chunks::<4>().0 {
                floats.push(f32::from_le_bytes(*bytes));
            }
        }
    }
    staging.unmap();

    Ok(film::auto_exposure_rgba32f(target, &floats))
}

/// 一批缩略图渲染请求（试条或胶片对比）。
pub struct ThumbnailBatch {
    pub batch_id: u64,
    pub uploaded: UploadedPhoto,
    pub max_side: u32,
    pub items: Vec<EditState>,
}

/// 单格缩略图完成通知。
pub struct ThumbnailReady {
    pub batch_id: u64,
    pub index: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub size: Size,
    pub image: Arc<RenderImage>,
}

struct QueuedBatch {
    seq: komo_core::schedule::Seq,
    batch: ThumbnailBatch,
}

struct ThumbShared {
    pending: Mutex<Option<QueuedBatch>>,
    ready: Condvar,
    shutdown: AtomicBool,
}

/// 批量缩略图渲染句柄（独立 `RequestClock` 与独立线程，不干扰主预览）。
pub struct ThumbnailRenderer {
    shared: Arc<ThumbShared>,
    clock: RequestClock,
    thread: Option<JoinHandle<()>>,
}

/// 界面线程异步接收逐格缩略图结果。
pub struct ThumbnailReceiver {
    rx: async_channel::Receiver<ThumbnailReady>,
}

impl ThumbnailRenderer {
    pub fn spawn(
        gpu: Arc<GpuContext>,
        library: Arc<FilmLibrary>,
    ) -> Result<(Self, ThumbnailReceiver)> {
        let shared = Arc::new(ThumbShared {
            pending: Mutex::new(None),
            ready: Condvar::new(),
            shutdown: AtomicBool::new(false),
        });
        let clock = RequestClock::new();
        let (tx, rx) = async_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("thumb-render".into())
            .spawn({
                let shared = shared.clone();
                let clock = clock.clone();
                move || thumb_thread(gpu, library, shared, clock, tx)
            })
            .context("启动缩略图渲染线程失败")?;
        Ok((
            Self {
                shared,
                clock,
                thread: Some(thread),
            },
            ThumbnailReceiver { rx },
        ))
    }

    /// 提交新一批缩略图渲染；立即作废之前的批次。
    pub fn submit(&self, batch: ThumbnailBatch) {
        let seq = self.clock.issue();
        let mut pending = self.shared.pending.lock().expect("缩略图请求锁中毒");
        *pending = Some(QueuedBatch { seq, batch });
        drop(pending);
        self.shared.ready.notify_one();
    }

    /// 取消当前正在进行或排队的缩略图批次（退出试条/对比视图或切换照片时调用）。
    pub fn cancel(&self) {
        let _ = self.clock.issue();
        let mut pending = self.shared.pending.lock().expect("缩略图请求锁中毒");
        *pending = None;
    }
}

impl Drop for ThumbnailRenderer {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        let _ = self.clock.issue();
        self.shared.ready.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl ThumbnailReceiver {
    pub async fn next(&self) -> Option<ThumbnailReady> {
        self.rx.recv().await.ok()
    }
}

fn thumb_thread(
    gpu: Arc<GpuContext>,
    library: Arc<FilmLibrary>,
    shared: Arc<ThumbShared>,
    clock: RequestClock,
    tx: async_channel::Sender<ThumbnailReady>,
) {
    let resolved = super::display_icc::detect_display_target();
    let mut scheduler: Scheduler =
        chain::scheduler_with_target(&gpu.device, library, &resolved.target, ChannelOrder::Bgra);
    let mut staging = StagingRing::new();
    let mut current_photo_id: Option<u64> = None;

    loop {
        let queued = {
            let mut pending = shared.pending.lock().expect("缩略图请求锁中毒");
            while pending.is_none() && !shared.shutdown.load(Ordering::Acquire) {
                pending = shared.ready.wait(pending).expect("缩略图请求锁中毒");
            }
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            pending.take()
        };
        let Some(QueuedBatch { seq, batch }) = queued else {
            continue;
        };
        if clock.is_superseded(seq) {
            continue;
        }

        let handles = Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        };
        if current_photo_id != Some(batch.uploaded.id) {
            scheduler.set_photo(
                handles,
                batch.uploaded.texture.clone(),
                &batch.uploaded.color_space,
            );
            current_photo_id = Some(batch.uploaded.id);
        }

        let thumb_size = fit_max_side(batch.uploaded.size, batch.max_side);

        for (index, state) in batch.items.into_iter().enumerate() {
            if clock.is_superseded(seq) || shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            let request = RenderRequest {
                seq,
                phase: Phase::Settled,
                state,
                display: thumb_size,
            };
            let Some(rendered) = scheduler.render(handles, request, &clock) else {
                break;
            };
            let size = rendered.geometry.size;
            let slot = staging.acquire(&gpu.device, (size.width, size.height));
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("thumb-readback"),
                });
            staging.encode_copy(slot, &mut encoder, &rendered.texture);
            let readback_index = gpu.queue.submit([encoder.finish()]);
            let map_result = staging.map(slot);

            let wait_render = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(rendered.submission),
                timeout: None,
            });
            let wait_readback = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(readback_index),
                timeout: None,
            });
            let waited = wait_render.and(wait_readback);

            if clock.is_superseded(seq) || shared.shutdown.load(Ordering::Acquire) {
                staging.release(&gpu.device, slot, map_result);
                break;
            }
            let pixels = staging.take_pixels(&gpu.device, slot, map_result);
            if let Err(error) = waited {
                log::error!("缩略图渲染等待失败：{error:#}");
                continue;
            }
            let pixels = match pixels {
                Ok(pixels) => pixels,
                Err(error) => {
                    log::error!("缩略图读回失败：{error:#}");
                    continue;
                }
            };
            let Some(buffer) = image::RgbaImage::from_raw(size.width, size.height, pixels) else {
                log::error!("缩略图像素尺寸对不上");
                continue;
            };
            let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
            if tx
                .send_blocking(ThumbnailReady {
                    batch_id: batch.batch_id,
                    index,
                    size,
                    image,
                })
                .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use komo_core::edit::EditState;
    use komo_core::input_transform::SourceColorSpace;
    use komo_core::pipeline::{Gpu, Size};
    use komo_core::raw_denoise::{CfaKind, RawNoise};

    use super::{ThumbnailBatch, ThumbnailRenderer, compute_auto_exposure, fit_max_side};
    use crate::photo::{ColorSource, ExifData, Photo, PixelFormat};
    use crate::preview::gpu::GpuContext;
    use crate::preview::renderer::UploadedPhoto;

    #[test]
    fn fit_max_side_preserves_aspect_without_upscaling() {
        assert_eq!(
            fit_max_side(Size::new(6000, 4000), 600),
            Size::new(600, 400)
        );
        assert_eq!(
            fit_max_side(Size::new(4000, 6000), 600),
            Size::new(400, 600)
        );
        assert_eq!(fit_max_side(Size::new(300, 200), 600), Size::new(300, 200));
    }

    fn test_gpu_context() -> Option<Arc<GpuContext>> {
        match GpuContext::new() {
            Ok(gpu) => Some(Arc::new(gpu)),
            Err(error) if std::env::var_os("KOMO_REQUIRE_GPU").is_some_and(|v| v == "1") => {
                panic!("KOMO_REQUIRE_GPU=1，但拿不到 GPU：{error:#}");
            }
            Err(error) => {
                eprintln!("跳过 GPU 缩略图/自动测光测试：{error:#}");
                None
            }
        }
    }

    #[test]
    fn auto_exposure_and_thumbnail_batch_work_on_gpu() {
        let Some(gpu) = test_gpu_context() else {
            return;
        };
        let library = Arc::new(crate::films::load().unwrap());

        // sRGB 约 18% 线性灰（0.18^(1/2.2) ≈ 0.46 → 8 位 117）和暗 1 档（0.09 → 8 位 86）
        let make_solid = |code: u8| {
            let size = Size::new(64, 48);
            let mut pixels = Vec::with_capacity((size.width * size.height * 4) as usize);
            for _ in 0..(size.width * size.height) {
                pixels.extend_from_slice(&[code, code, code, 255]);
            }
            let photo = Photo {
                path: "solid.png".into(),
                size,
                pixels,
                pixel_format: PixelFormat::Rgba8,
                is_8bit: true,
                color_space: SourceColorSpace::srgb(),
                color_source: ColorSource::AssumedSrgb,
                exif: ExifData::default(),
                fingerprint: 0,
                noise: None,
            };
            let texture = crate::photo::upload(&gpu.device, &gpu.queue, &photo);
            UploadedPhoto {
                id: 1,
                size,
                texture,
                color_space: photo.color_space,
                fingerprint: photo.fingerprint,
            }
        };

        let mid_gray = make_solid(118);
        let ev_mid = compute_auto_exposure(&gpu, &mid_gray).unwrap();
        assert!(ev_mid.abs() <= 0.05, "18% 灰应接近 0 EV，实测 {ev_mid}");

        let dark_gray = make_solid(85);
        let ev_dark = compute_auto_exposure(&gpu, &dark_gray).unwrap();
        assert!(
            (ev_dark - 1.0).abs() <= 0.15,
            "暗 1 档应接近 +1.0 EV，实测 {ev_dark}"
        );

        // 批量渲染 3 张缩略图变体
        let (renderer, rx) = ThumbnailRenderer::spawn(gpu, library).unwrap();
        let mut s1 = EditState::default();
        s1.film.exposure = -1.0;
        let s2 = EditState::default();
        let mut s3 = EditState::default();
        s3.print.paper = "kodak-vision-2383".into();
        renderer.submit(ThumbnailBatch {
            batch_id: 42,
            uploaded: mid_gray,
            max_side: 32,
            items: vec![s1, s2, s3],
        });

        let mut received = Vec::new();
        for _ in 0..3 {
            let item = pollster::block_on(rx.next()).expect("应收到缩略图");
            assert_eq!(item.batch_id, 42);
            assert_eq!(item.size, Size::new(32, 24));
            received.push(item.index);
        }
        assert_eq!(received, vec![0, 1, 2]);
    }

    /// 把 16 位原图纹理读回来（宽 256，行长正好对齐）。
    fn read_codes(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<u8> {
        let bytes_per_row = texture.width() * 8;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(bytes_per_row * texture.height()),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        buffer.slice(..).get_mapped_range().unwrap().to_vec()
    }

    /// 带噪声参数的照片，别处拿到的原图纹理已经是降过噪的；没有噪声参数的（JPEG、TIFF、LinearRaw）逐位不变
    /// （D-55）。
    #[test]
    fn raw_is_denoised_before_it_is_shared() {
        let Some(gpu) = test_gpu_context() else {
            return;
        };
        let library = Arc::new(crate::films::load().unwrap());
        let (mut preview, _frames) =
            crate::preview::renderer::PreviewRenderer::spawn(gpu.clone(), library).unwrap();
        let size = Size::new(256, 192);
        let pixels: Vec<u8> = (0..size.width * size.height)
            .flat_map(|i| {
                let hash = i.wrapping_mul(2_654_435_761) >> 20;
                let code = |k: u32| (12_000 + (hash.wrapping_mul(k) % 1500)) as u16;
                [code(1), code(3), code(7), u16::MAX]
            })
            .flat_map(u16::to_ne_bytes)
            .collect();
        let photo = |noise| Photo {
            path: "noisy.dng".into(),
            size,
            pixels: pixels.clone(),
            pixel_format: PixelFormat::Rgba16,
            is_8bit: false,
            color_space: SourceColorSpace::srgb(),
            color_source: ColorSource::Camera,
            exif: ExifData::default(),
            fingerprint: 0,
            noise,
        };
        let waiter = preview.uploaded_waiter();
        let mut open = |id, noise| {
            preview.open(photo(noise), id, None);
            read_codes(&gpu, &waiter.wait(id).expect("照片应上传成功").texture)
        };
        assert!(open(1, None) == pixels, "没有噪声参数的照片被改动了");

        let noise = RawNoise {
            a: 1e-3,
            b: 3e-6,
            camera_white: [0.5, 1.0, 0.7],
            cfa: CfaKind::Bayer,
        };
        let expected = crate::photo::upload(&gpu.device, &gpu.queue, &photo(None));
        let handles = Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        };
        gpu.raw_denoiser().denoise(handles, &expected, &noise);
        let expected = read_codes(&gpu, &expected);
        assert!(expected != pixels);
        assert!(open(2, Some(noise)) == expected, "共用的原图没有降噪");
    }

    /// 回归测试：小照片适应大窗口时倍率超过 95%，整张都看得见，也要有直方图；放大到只看得见一部分时
    /// 不统计，界面保留整张照片的直方图。
    #[test]
    fn small_photo_enlarged_to_fit_still_has_histogram() {
        use crate::preview::pane::{fit_scale_for, one_to_one_view};
        use crate::preview::renderer::{PreviewRenderer, PreviewRequest};
        use komo_core::schedule::Phase;

        let Some(gpu) = test_gpu_context() else {
            return;
        };
        let library = Arc::new(crate::films::load().unwrap());
        let (mut preview, frames) = PreviewRenderer::spawn(gpu, library).unwrap();
        let size = Size::new(200, 133);
        let viewport = Size::new(260, 180);
        let photo = Photo {
            path: "small.png".into(),
            size,
            pixels: [118, 118, 118, 255].repeat((size.width * size.height) as usize),
            pixel_format: PixelFormat::Rgba8,
            is_8bit: true,
            color_space: SourceColorSpace::srgb(),
            color_source: ColorSource::AssumedSrgb,
            exif: ExifData::default(),
            fingerprint: 0,
            noise: None,
        };
        preview.open(photo, 1, None);

        let fit = fit_scale_for(size, viewport);
        assert!(fit > 0.95, "{fit}");
        for (scale, whole) in [(fit, true), (3.0, false)] {
            let (display, region) = one_to_one_view(size, viewport, scale, (0.0, 0.0));
            preview.request(PreviewRequest {
                phase: Phase::Settled,
                state: EditState::default(),
                display,
                region,
                photo: 1,
                original: false,
                crop_mode: false,
                crop_backdrop_linear: [0.0; 3],
            });
            let frame = pollster::block_on(frames.next()).expect("预览线程不应退出");
            assert_eq!(frame.region.is_none(), whole);
            assert_eq!(frame.size == (size.width, size.height), whole);
            assert_eq!(frame.histogram.is_some(), whole);
        }
    }

    /// 回归测试：主预览渲染线程、批量缩略图线程与自动测光共享同一 `wgpu::Device` 并发提交与读回时，
    /// 不得出现 `map_async` 回调被并发线程抽走后跳过 `unmap()` 导致槽位永久卡死（黑屏或退回适应视口
    /// 失败停在 100% 局部帧）。
    #[test]
    fn concurrent_preview_and_thumbnail_readback_never_bricks_slots() {
        let Some(gpu) = test_gpu_context() else {
            return;
        };
        let library = Arc::new(crate::films::load().unwrap());
        let (mut preview, preview_rx) =
            crate::preview::renderer::PreviewRenderer::spawn(gpu.clone(), library.clone()).unwrap();
        let (thumbs, thumb_rx) = ThumbnailRenderer::spawn(gpu.clone(), library).unwrap();

        let size = Size::new(256, 192);
        let mut pixels = Vec::with_capacity((size.width * size.height * 4) as usize);
        for y in 0..size.height {
            for x in 0..size.width {
                let r = ((x * 255) / size.width) as u8;
                let g = ((y * 255) / size.height) as u8;
                pixels.extend_from_slice(&[r, g, 128, 255]);
            }
        }
        let photo = Photo {
            path: "stress.png".into(),
            size,
            pixels,
            pixel_format: PixelFormat::Rgba8,
            is_8bit: true,
            color_space: SourceColorSpace::srgb(),
            color_source: ColorSource::AssumedSrgb,
            exif: ExifData::default(),
            fingerprint: 7,
            noise: None,
        };
        let waiter = preview.uploaded_waiter();
        preview.open(photo, 1, None);
        let uploaded = waiter.wait(1).expect("照片应上传成功");

        // 后台持续轰炸缩略图线程与自动测光，模拟切图/打开胶片对比时的跨线程 Device::poll / Queue::submit 竞争。
        let thumb_drain =
            std::thread::spawn(
                move || {
                    while pollster::block_on(thumb_rx.next()).is_some() {}
                },
            );
        let auto_gpu = gpu.clone();
        let auto_uploaded = uploaded.clone();
        let auto_thread = std::thread::spawn(move || {
            for _ in 0..8 {
                let ev = compute_auto_exposure(&auto_gpu, &auto_uploaded).unwrap();
                assert!(ev.is_finite());
            }
        });

        let batch_items: Vec<EditState> = (0..24)
            .map(|i| {
                let mut s = EditState::default();
                s.film.exposure = -1.5 + (i as f64) * 0.12;
                s
            })
            .collect();
        thumbs.submit(ThumbnailBatch {
            batch_id: 1,
            uploaded: uploaded.clone(),
            max_side: 64,
            items: batch_items.clone(),
        });

        // 同步在主预览上快速交替发送整幅（带直方图）、100% 局部区域（不带直方图）与原图请求。
        for step in 0..40 {
            if step == 20 {
                thumbs.submit(ThumbnailBatch {
                    batch_id: 2,
                    uploaded: uploaded.clone(),
                    max_side: 64,
                    items: batch_items.clone(),
                });
            }
            let mut state = EditState::default();
            state.film.exposure = -1.0 + (step as f64) * 0.05;
            let region = (step % 3 == 1).then_some(komo_core::schedule::RenderRegion {
                origin: [64, 48],
                size: Size::new(128, 96),
            });
            preview.request(crate::preview::renderer::PreviewRequest {
                phase: if step % 4 == 0 {
                    komo_core::schedule::Phase::Settled
                } else {
                    komo_core::schedule::Phase::Interactive
                },
                state,
                display: region.map_or(Size::new(200, 150), |r| r.size),
                region,
                photo: 1,
                original: step % 5 == 0,
                crop_mode: false,
                crop_backdrop_linear: [0.0, 0.0, 0.0],
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        auto_thread.join().unwrap();
        drop(thumbs);
        let _ = thumb_drain.join();

        // 清空积压的过渡帧后，连续发送 6 帧整幅 Settled 请求（轮流覆盖 0/1 两个读回槽位与直方图槽位），
        // 必须全部成功返回且带有效直方图——若任一槽位被卡死，此处必然超时或缺失直方图。
        for i in 0..6 {
            let mut state = EditState::default();
            state.film.exposure = 0.25 * f64::from(i);
            preview.request(crate::preview::renderer::PreviewRequest {
                phase: komo_core::schedule::Phase::Settled,
                state,
                display: Size::new(200, 150),
                region: None,
                photo: 1,
                original: false,
                crop_mode: false,
                crop_backdrop_linear: [0.0, 0.0, 0.0],
            });
            let expected_size = (200, 150);
            let frame = loop {
                let frame = pollster::block_on(preview_rx.next()).expect("预览线程不应退出");
                if frame.photo == 1 && frame.region.is_none() && frame.size == expected_size {
                    break frame;
                }
            };
            assert!(
                frame.histogram.is_some(),
                "第 {i} 帧整幅预览必须带有效直方图（槽位不可卡死）"
            );
        }
    }
}
