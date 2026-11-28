//! `wasm32` WebGPU 渲染引擎与 W0 真机验证入口（D-42）。
//!
//! 运行在 Dedicated Web Worker（`OffscreenCanvas`）或主线程回退（`HtmlCanvasElement`）中，
//! 严格使用 WebGPU 1.0 Core（`Features::empty()`），不引入 WebGL2/GLSL 副本。

use std::sync::Arc;

use spektrum_core::chain;
use spektrum_core::display_encode::{ChannelOrder, DisplaySpace};
use spektrum_core::edit::EditState;
use spektrum_core::film::{
    DIRECT_SCAN_STANDARD_ID, FilmLibrary, FilmStock, NegativeStage, PrintStage,
};
use spektrum_core::input_transform::{self, InputTransform, SourceColorSpace};
use spektrum_core::pipeline::{Gpu, Size};
use spektrum_core::schedule::{Phase, RenderRequest, RequestClock, Scheduler};
use wasm_bindgen::prelude::*;

use crate::blit::BlitPass;
use crate::golden::{
    DecodedImage, QA02_ALLOCATED_CODES, QA02_HARD_LIMIT_CODES, codes_to_rgba16_le, compare_rgb8,
    decode_golden_png, decode_photo_bytes, encode_rgb8_png, fill_synthetic_16bit_strip,
    golden_cases, golden_input_codes, max_qa02_diff,
};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
}

/// 统计百分位数与均值（输入为耗时毫秒数组）。
struct TimingStats {
    count: usize,
    p50: f64,
    p95: f64,
    p99: f64,
    max: f64,
    mean: f64,
}

impl TimingStats {
    fn from_samples(mut samples: Vec<f64>) -> Self {
        samples.sort_by(f64::total_cmp);
        let count = samples.len();
        if count == 0 {
            return Self {
                count: 0,
                p50: 0.0,
                p95: 0.0,
                p99: 0.0,
                max: 0.0,
                mean: 0.0,
            };
        }
        let pct = |p: f64| -> f64 {
            let idx = ((count as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(count - 1);
            samples[idx]
        };
        let mean = samples.iter().sum::<f64>() / count as f64;
        Self {
            count,
            p50: pct(0.50),
            p95: pct(0.95),
            p99: pct(0.99),
            max: *samples.last().unwrap(),
            mean,
        }
    }

    fn to_json(&self) -> String {
        let fps_p50 = if self.p50 > 0.0 {
            1000.0 / self.p50
        } else {
            0.0
        };
        let fps_mean = if self.mean > 0.0 {
            1000.0 / self.mean
        } else {
            0.0
        };
        format!(
            concat!(
                "{{\"count\":{},\"p50Ms\":{:.3},\"p95Ms\":{:.3},\"p99Ms\":{:.3},",
                "\"maxMs\":{:.3},\"meanMs\":{:.3},\"fpsP50\":{:.1},\"fpsMean\":{:.1}}}"
            ),
            self.count, self.p50, self.p95, self.p99, self.max, self.mean, fps_p50, fps_mean
        )
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

async fn wait_gpu_done(queue: &wgpu::Queue) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    queue.on_submitted_work_done(move || {
        let _ = tx.try_send(());
    });
    let _ = rx.recv().await;
}

async fn map_read_buffer(buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(0..size);
    let (tx, rx) = async_channel::bounded(1);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.try_send(res);
    });
    rx.recv()
        .await
        .map_err(|e| format!("map_async 通道异常：{e}"))?
        .map_err(|e| format!("map_async 失败：{e:?}"))?;
    let view = slice
        .get_mapped_range()
        .map_err(|e| format!("读取映射缓冲失败：{e:?}"))?;
    let bytes = view.to_vec();
    drop(view);
    buffer.unmap();
    Ok(bytes)
}

async fn read_texture_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Result<Vec<[u8; 4]>, String> {
    let width = texture.width();
    let height = texture.height();
    let tight = (width * 4) as usize;
    let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let byte_len = u64::from(padded) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w0-read-rgba8"),
        size: byte_len,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w0-copy-rgba8"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let raw = map_read_buffer(&staging, byte_len).await?;
    let mut out = Vec::with_capacity((width as usize) * (height as usize));
    for row in 0..height as usize {
        let line = &raw[row * padded as usize..row * padded as usize + tight];
        for &px in line.as_chunks::<4>().0 {
            out.push(px);
        }
    }
    Ok(out)
}

async fn read_texture_rgba32f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Result<Vec<[f32; 4]>, String> {
    let width = texture.width();
    let height = texture.height();
    let tight = (width * 16) as usize;
    let padded = (width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let byte_len = u64::from(padded) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w0-read-rgba32f"),
        size: byte_len,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w0-copy-rgba32f"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let raw = map_read_buffer(&staging, byte_len).await?;
    let mut out = Vec::with_capacity((width as usize) * (height as usize));
    for row in 0..height as usize {
        let line = &raw[row * padded as usize..row * padded as usize + tight];
        for px in line.as_chunks::<16>().0 {
            let f = |i: usize| f32::from_le_bytes([px[i], px[i + 1], px[i + 2], px[i + 3]]);
            out.push([f(0), f(4), f(8), f(12)]);
        }
    }
    Ok(out)
}

/// W0 验证引擎实例：常驻在 Dedicated Web Worker 中，直接驱动 `OffscreenCanvas` WebGPU `Surface`。
#[wasm_bindgen]
pub struct W0Engine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    blit: BlitPass,
    library: Arc<FilmLibrary>,
    scheduler: Scheduler,
    clock: RequestClock,
    state: EditState,
    display_space: DisplaySpace,
    surface_color_space_name: &'static str,
    adapter_name: String,
    adapter_backend: String,
    max_texture_2d: u32,
    max_buffer_size: u64,
    last_golden_png_256: Option<Vec<u8>>,
    last_golden_png_151: Option<Vec<u8>>,
}

#[wasm_bindgen]
impl W0Engine {
    /// 用 `OffscreenCanvas`（Worker 首选）初始化 WebGPU 设备、Surface、Blit 管线与 `spektrum-core` 调度器。
    pub async fn create_offscreen(
        canvas: web_sys::OffscreenCanvas,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<W0Engine, JsValue> {
        Self::create_inner(
            wgpu::SurfaceTarget::OffscreenCanvas(canvas),
            width,
            height,
            prefer_display_p3,
            film_tomls,
        )
        .await
    }

    /// 主线程回退入口：当浏览器不支持 Worker 内 `OffscreenCanvas` WebGPU 时改用 `HtmlCanvasElement`。
    pub async fn create_canvas(
        canvas: web_sys::HtmlCanvasElement,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<W0Engine, JsValue> {
        Self::create_inner(
            wgpu::SurfaceTarget::Canvas(canvas),
            width,
            height,
            prefer_display_p3,
            film_tomls,
        )
        .await
    }

    async fn create_inner(
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<W0Engine, JsValue> {
        let stocks = parse_stocks_from_js(&film_tomls)?;
        let library = Arc::new(
            FilmLibrary::new(stocks)
                .map_err(|e| JsValue::from_str(&format!("初始化 FilmLibrary 失败：{e}")))?,
        );

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(target)
            .map_err(|e| JsValue::from_str(&format!("创建 WebGPU Surface 失败：{e}")))?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("未找到可用的 WebGPU 适配器：{e}")))?;

        let info = adapter.get_info();
        let adapter_limits = adapter.limits();
        // 按 D-42 仅开启 WebGPU 1.0 Core（零可选扩展），并按硬件上限抬高 max_texture_dimension_2d 与
        // max_buffer_size（Dawn 上传/初始化 45 MP Rgba16Uint = 358 MiB 纹理时内部暂存需 > 256 MiB）。
        let limits = wgpu::Limits {
            max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d,
            max_buffer_size: adapter_limits
                .max_buffer_size
                .min(1024 * 1024 * 1024)
                .max(wgpu::Limits::default().max_buffer_size),
            ..wgpu::Limits::default()
        };

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("spektrum-web-w0"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("创建 WebGPU 设备失败：{e}")))?;

        device.on_uncaptured_error(Arc::new(|err| {
            web_sys::console::error_1(&JsValue::from_str(&format!(
                "[Spektrum WebGPU Uncaptured Error] {err}"
            )));
        }));

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| JsValue::from_str("WebGPU Surface 没有可用格式"))?;

        let supports_p3 = caps
            .format_capabilities
            .iter()
            .find(|fc| fc.format == surface_format)
            .is_some_and(|fc| {
                fc.color_spaces
                    .contains(wgpu::SurfaceColorSpaces::DISPLAY_P3)
            });

        let (surface_color_space, display_space, surface_color_space_name) =
            if prefer_display_p3 && supports_p3 {
                (
                    wgpu::SurfaceColorSpace::DisplayP3,
                    DisplaySpace::DisplayP3,
                    "display-p3",
                )
            } else {
                (wgpu::SurfaceColorSpace::Srgb, DisplaySpace::Srgb, "srgb")
            };

        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
            .or_else(|| caps.alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            color_space: surface_color_space,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &surface_config);

        let blit = BlitPass::new(&device, surface_format);
        let scheduler =
            chain::scheduler(&device, library.clone(), display_space, ChannelOrder::Rgba);

        let dev_limits = device.limits();
        Ok(W0Engine {
            device,
            queue,
            surface,
            surface_config,
            blit,
            library,
            scheduler,
            clock: RequestClock::new(),
            state: EditState::default(),
            display_space,
            surface_color_space_name,
            adapter_name: info.name,
            adapter_backend: format!("{:?}", info.backend),
            max_texture_2d: dev_limits.max_texture_dimension_2d,
            max_buffer_size: dev_limits.max_buffer_size,
            last_golden_png_256: None,
            last_golden_png_151: None,
        })
    }

    /// 返回当前 WebGPU 适配器、纹理上限、色彩空间等环境信息（JSON）。
    pub fn info_json(&self) -> String {
        format!(
            concat!(
                "{{\"adapterName\":{},\"backend\":{},\"surfaceFormat\":\"{:?}\",",
                "\"surfaceColorSpace\":{},\"displaySpace\":\"{:?}\",",
                "\"maxTextureDimension2d\":{},\"maxBufferSize\":{},",
                "\"canvasWidth\":{},\"canvasHeight\":{},\"defaultNegative\":{},\"defaultPaper\":{}}}"
            ),
            json_escape(&self.adapter_name),
            json_escape(&self.adapter_backend),
            self.surface_config.format,
            json_escape(self.surface_color_space_name),
            self.display_space,
            self.max_texture_2d,
            self.max_buffer_size,
            self.surface_config.width,
            self.surface_config.height,
            json_escape(&self.state.film.stock),
            json_escape(&self.state.print.paper),
        )
    }

    /// 重新配置 `Surface` 尺寸（像素）。
    pub fn resize_surface(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.surface_config.width != w || self.surface_config.height != h {
            self.surface_config.width = w;
            self.surface_config.height = h;
            self.surface.configure(&self.device, &self.surface_config);
        }
    }

    /// 解码并上传一张 JPEG/PNG 测试图。
    pub fn load_photo_bytes(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        let t0 = performance_now();
        let decoded = decode_photo_bytes(bytes).map_err(|e| JsValue::from_str(&e))?;
        let (width, height, format, raw, bits) = match decoded {
            DecodedImage::Rgba8 {
                width,
                height,
                bytes,
            } => (width, height, input_transform::INPUT_FORMAT_8, bytes, 8u32),
            DecodedImage::Rgba16 {
                width,
                height,
                bytes,
            } => (width, height, input_transform::INPUT_FORMAT, bytes, 16u32),
        };
        if width > self.max_texture_2d || height > self.max_texture_2d {
            return Err(JsValue::from_str(&format!(
                "图片尺寸 {width}×{height} 超过设备纹理上限 {}",
                self.max_texture_2d
            )));
        }
        let bpp = if bits == 16 { 8 } else { 4 };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w0-photo"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * bpp),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.scheduler.set_photo(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            tex,
            &SourceColorSpace::srgb(),
        );
        let ms = performance_now() - t0;
        Ok(format!(
            "{{\"width\":{width},\"height\":{height},\"bits\":{bits},\"loadMs\":{ms:.2}}}"
        ))
    }

    /// 分条带生成并上传合成 16 位测试图（例如 `3840×2400` 或 `8192×5464`），WASM 堆常驻仅 ~16 MiB。
    pub fn load_synthetic_photo(&mut self, width: u32, height: u32) -> Result<String, JsValue> {
        if width > self.max_texture_2d || height > self.max_texture_2d {
            return Err(JsValue::from_str(&format!(
                "合成图尺寸 {width}×{height} 超过设备纹理上限 {}",
                self.max_texture_2d
            )));
        }
        let t0 = performance_now();
        let full = Size::new(width, height);
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w0-synthetic-16bit"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: input_transform::INPUT_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let strip_rows = 256u32.min(height);
        let mut strip = vec![0u8; (width as usize) * (strip_rows as usize) * 8];
        let mut y = 0u32;
        while y < height {
            let rows = strip_rows.min(height - y);
            let slice_len = (width as usize) * (rows as usize) * 8;
            fill_synthetic_16bit_strip(&mut strip[..slice_len], full, y, rows);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &strip[..slice_len],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 8),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            y += rows;
        }
        drop(strip);
        self.scheduler.set_photo(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            tex,
            &SourceColorSpace::srgb(),
        );
        let ms = performance_now() - t0;
        Ok(format!(
            "{{\"width\":{width},\"height\":{height},\"bits\":16,\"loadMs\":{ms:.2}}}"
        ))
    }

    /// 单帧渲染并零拷贝 Blit 上屏，返回提交耗时与 GPU 完成耗时（JSON）。
    pub async fn render_frame(
        &mut self,
        neg_ev: f64,
        print_ev: f64,
        interactive: bool,
        wait_gpu: bool,
    ) -> Result<String, JsValue> {
        self.state.film.exposure = neg_ev;
        self.state.print.exposure = print_ev;
        let phase = if interactive {
            Phase::Interactive
        } else {
            Phase::Settled
        };
        let display = Size::new(self.surface_config.width, self.surface_config.height);
        let t0 = performance_now();
        let (out_size, submit_ms) = self.render_and_present_sync(phase, display)?;
        let gpu_ms = if wait_gpu {
            wait_gpu_done(&self.queue).await;
            performance_now() - t0
        } else {
            submit_ms
        };
        Ok(format!(
            "{{\"renderWidth\":{},\"renderHeight\":{},\"submitMs\":{submit_ms:.3},\"gpuMs\":{gpu_ms:.3}}}",
            out_size.width, out_size.height
        ))
    }

    fn render_and_present_sync(
        &mut self,
        phase: Phase,
        display: Size,
    ) -> Result<(Size, f64), JsValue> {
        let t0 = performance_now();
        let req = RenderRequest {
            seq: self.clock.issue(),
            phase,
            state: self.state.clone(),
            display,
        };
        let rendered = self
            .scheduler
            .render(
                Gpu {
                    device: &self.device,
                    queue: &self.queue,
                },
                req,
                &self.clock,
            )
            .ok_or_else(|| JsValue::from_str("尚未加载照片或渲染被取消"))?;

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.surface_config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(tex)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
                    other => {
                        return Err(JsValue::from_str(&format!(
                            "重建 Surface 后仍无法获取帧纹理：{other:?}"
                        )));
                    }
                }
            }
            other => {
                return Err(JsValue::from_str(&format!(
                    "获取 Surface 当前帧失败：{other:?}"
                )));
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("w0-blit-encoder"),
            });
        self.blit
            .record(&self.device, &mut encoder, &rendered.texture, &view);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        let submit_ms = performance_now() - t0;
        Ok((rendered.geometry.output_size(), submit_ms))
    }

    /// 单帧零拷贝渲染并立即 `present()`，不等待 `onSubmittedWorkDone`（供真实 `rAF` 连续拖动测量使用）。
    pub fn render_frame_nowait(
        &mut self,
        neg_ev: f64,
        print_ev: f64,
        interactive: bool,
    ) -> Result<f64, JsValue> {
        self.state.film.exposure = neg_ev;
        self.state.print.exposure = print_ev;
        let phase = if interactive {
            Phase::Interactive
        } else {
            Phase::Settled
        };
        let display = Size::new(self.surface_config.width, self.surface_config.height);
        let (_, submit_ms) = self.render_and_present_sync(phase, display)?;
        Ok(submit_ms)
    }

    /// 等待当前队列中所有已提交 GPU 命令执行完成（用于 `rAF` 批测末尾排空管线，避免积压失真）。
    pub async fn wait_gpu_idle(&self) {
        wait_gpu_done(&self.queue).await;
    }

    /// 方案 A：纯 GPU 批处理吞吐基准（含 Blit 到离屏 `Bgra8Unorm` 目标，不含交换链与逐帧 IPC 往返）。
    /// 连续提交 `batch` 帧仅末尾等一次 `onSubmittedWorkDone`，把单次 IPC 轮询底噪（如 Firefox 100 ms、
    /// Safari 5–7 ms）摊薄 60 倍，测量三浏览器真实单帧 GPU 渲染耗时。
    pub async fn run_gpu_throughput_benchmark(&mut self, batch: u32) -> Result<String, JsValue> {
        let batch = batch.max(10) as usize;
        let settled_batch = (batch / 3).max(10);
        let vp = Size::new(2560, 1600);
        self.resize_surface(vp.width, vp.height);

        let need_photo = self
            .scheduler
            .photo_size()
            .is_none_or(|s| s.width < vp.width || s.height < vp.height);
        if need_photo {
            self.load_synthetic_photo(3840, 2400)?;
        }

        let offscreen_target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w0-throughput-target"),
            size: wgpu::Extent3d {
                width: vp.width,
                height: vp.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.blit.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let target_view = offscreen_target.create_view(&wgpu::TextureViewDescriptor::default());

        let mut render_offscreen = |phase: Phase, st: &EditState| -> Result<Size, JsValue> {
            let req = RenderRequest {
                seq: self.clock.issue(),
                phase,
                state: st.clone(),
                display: vp,
            };
            let rendered = self
                .scheduler
                .render(
                    Gpu {
                        device: &self.device,
                        queue: &self.queue,
                    },
                    req,
                    &self.clock,
                )
                .ok_or_else(|| JsValue::from_str("批测渲染失败"))?;
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("w0-throughput-blit"),
                });
            self.blit
                .record(&self.device, &mut encoder, &rendered.texture, &target_view);
            self.queue.submit([encoder.finish()]);
            Ok(rendered.geometry.output_size())
        };

        // 预热全分辨率 Settled（填充 2560×1600 输入缓存、负片缓存与颗粒瓦片）
        let mut st = EditState::default();
        let _ = render_offscreen(Phase::Settled, &st)?;
        wait_gpu_done(&self.queue).await;

        // 1) 拖印放曝光批测（2560×1600，命中负片缓存）
        let t_print0 = performance_now();
        for i in 0..batch {
            st.print.exposure = -1.0 + 2.0 * (i as f64 / batch as f64);
            let _ = render_offscreen(Phase::Interactive, &st)?;
        }
        let print_submit_ms = performance_now() - t_print0;
        wait_gpu_done(&self.queue).await;
        let print_total_ms = performance_now() - t_print0;
        let print_avg_ms = print_total_ms / batch as f64;

        // 2) 拖负片曝光批测（2560×1600 → D-35 1536×960）
        st = EditState::default();
        st.film.exposure = -1.0;
        let neg_size = render_offscreen(Phase::Interactive, &st)?;
        wait_gpu_done(&self.queue).await;

        let t_neg0 = performance_now();
        for i in 0..batch {
            st.film.exposure = -1.0 + 2.0 * (i as f64 / batch as f64);
            let _ = render_offscreen(Phase::Interactive, &st)?;
        }
        let neg_submit_ms = performance_now() - t_neg0;
        wait_gpu_done(&self.queue).await;
        let neg_total_ms = performance_now() - t_neg0;
        let neg_avg_ms = neg_total_ms / batch as f64;

        // 3) 松手全分辨率补全批测（2560×1600）
        let t_set0 = performance_now();
        for i in 0..settled_batch {
            st.film.exposure = -1.0 + 2.0 * (i as f64 / settled_batch as f64);
            let _ = render_offscreen(Phase::Settled, &st)?;
        }
        let settled_submit_ms = performance_now() - t_set0;
        wait_gpu_done(&self.queue).await;
        let settled_total_ms = performance_now() - t_set0;
        let settled_avg_ms = settled_total_ms / settled_batch as f64;

        Ok(format!(
            concat!(
                "{{\"batch\":{},\"settledBatch\":{},\"negativeInteractiveSize\":[{},{}],",
                "\"printDrag\":{{\"totalMs\":{:.2},\"submitMs\":{:.2},\"avgMs\":{:.3},\"fps\":{:.1}}},",
                "\"negativeDrag\":{{\"totalMs\":{:.2},\"submitMs\":{:.2},\"avgMs\":{:.3},\"fps\":{:.1}}},",
                "\"settledFull\":{{\"totalMs\":{:.2},\"submitMs\":{:.2},\"avgMs\":{:.3},\"fps\":{:.1}}}}}"
            ),
            batch,
            settled_batch,
            neg_size.width,
            neg_size.height,
            print_total_ms,
            print_submit_ms,
            print_avg_ms,
            1000.0 / print_avg_ms.max(0.001),
            neg_total_ms,
            neg_submit_ms,
            neg_avg_ms,
            1000.0 / neg_avg_ms.max(0.001),
            settled_total_ms,
            settled_submit_ms,
            settled_avg_ms,
            1000.0 / settled_avg_ms.max(0.001),
        ))
    }

    /// W0 项 2：自动连续拖动基准（`2560×1600` 视口，分别测拖印放曝光、拖负片曝光与松手补全，
    /// 逐帧通过 `onSubmittedWorkDone` 量测真实引擎 + Blit 上屏端到端 GPU 完成耗时）。
    pub async fn run_drag_benchmark(&mut self, iters: u32) -> Result<String, JsValue> {
        let iters = iters.max(10) as usize;
        let vp = Size::new(2560, 1600);
        self.resize_surface(vp.width, vp.height);

        // 若未加载照片或照片比 2560×1600 小，自动生成 3840×2400 16 位测试图（对齐桌面 --bench）。
        let need_photo = self
            .scheduler
            .photo_size()
            .is_none_or(|s| s.width < vp.width || s.height < vp.height);
        if need_photo {
            self.load_synthetic_photo(3840, 2400)?;
        }

        self.state = EditState::default();
        // 预热：全分辨率 Settled 填充输入转换缓存、负片缓存与 GPU 颗粒瓦片。
        let _ = self.render_and_present_sync(Phase::Settled, vp)?;
        wait_gpu_done(&self.queue).await;

        // 1) 拖印放曝光（2560×1600，命中全分辨率负片缓存）。
        let mut print_samples = Vec::with_capacity(iters);
        for i in 0..iters {
            self.state.print.exposure = -1.0 + 2.0 * (i as f64 / iters as f64);
            let t0 = performance_now();
            let _ = self.render_and_present_sync(Phase::Interactive, vp)?;
            wait_gpu_done(&self.queue).await;
            print_samples.push(performance_now() - t0);
        }
        let print_stats = TimingStats::from_samples(print_samples);

        // 2) 拖负片曝光（2560×1600 → 触发 D-35 1536×960 交互预算）。
        self.state = EditState::default();
        // 预热一次 Interactive 填充 1536×960 输入缓存与预烘焙纹理，避免首帧建缓存干扰稳态拖动。
        self.state.film.exposure = -1.0;
        let (neg_render_size, _) = self.render_and_present_sync(Phase::Interactive, vp)?;
        wait_gpu_done(&self.queue).await;

        let mut neg_samples = Vec::with_capacity(iters);
        for i in 0..iters {
            self.state.film.exposure = -1.0 + 2.0 * (i as f64 / iters as f64);
            let t0 = performance_now();
            let _ = self.render_and_present_sync(Phase::Interactive, vp)?;
            wait_gpu_done(&self.queue).await;
            neg_samples.push(performance_now() - t0);
        }
        let neg_stats = TimingStats::from_samples(neg_samples);

        // 3) 松手补全（2560×1600 全分辨率 4.1 MP，20 帧）。
        let settled_iters = 20usize.min(iters);
        let mut settled_samples = Vec::with_capacity(settled_iters);
        for i in 0..settled_iters {
            self.state.film.exposure = -1.0 + 2.0 * (i as f64 / settled_iters as f64);
            let t0 = performance_now();
            let _ = self.render_and_present_sync(Phase::Settled, vp)?;
            wait_gpu_done(&self.queue).await;
            settled_samples.push(performance_now() - t0);
        }
        let settled_stats = TimingStats::from_samples(settled_samples);

        self.state = EditState::default();
        Ok(format!(
            concat!(
                "{{\"viewport\":[{},{}],\"negativeInteractiveSize\":[{},{}],",
                "\"printDrag\":{},\"negativeDrag\":{},\"settledFull\":{}}}"
            ),
            vp.width,
            vp.height,
            neg_render_size.width,
            neg_render_size.height,
            print_stats.to_json(),
            neg_stats.to_json(),
            settled_stats.to_json(),
        ))
    }

    /// W0 项 3：45 MP（`8192×5464`）全分辨率分块出图计时（含 GPU 分块计算 + `copy_texture_to_buffer` + `map_async` 读回与像素校验）。
    pub async fn run_45mp_export_benchmark(&mut self, tile_size: u32) -> Result<String, JsValue> {
        let full = Size::new(8192, 5464);
        if full.width > self.max_texture_2d || full.height > self.max_texture_2d {
            return Err(JsValue::from_str(&format!(
                "设备纹理上限 {} 小于 8192，无法运行 45 MP 基准",
                self.max_texture_2d
            )));
        }
        let tile_size = tile_size.max(256);

        // 先释放已有预览缓存降低显存峰值，再分条带上传 45 MP 16 位测试图。
        self.scheduler.release_caches();
        let upload_t0 = performance_now();
        self.load_synthetic_photo(full.width, full.height)?;
        wait_gpu_done(&self.queue).await;
        let upload_ms = performance_now() - upload_t0;

        // 预热模型与颗粒瓦片（按 PERF-03 口径，建表与上传不计入出图耗时）。
        let mut st = EditState::default();
        let warm_req = RenderRequest {
            seq: self.clock.issue(),
            phase: Phase::Settled,
            state: st.clone(),
            display: Size::new(2560, 1600),
        };
        let _ = self.scheduler.render(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            warm_req,
            &self.clock,
        );
        wait_gpu_done(&self.queue).await;

        // 预计算各分块在单一 MAP_READ 缓冲中的紧凑偏移（每行按 256 字节对齐）。
        let mut total_staging_bytes = 0u64;
        let mut y = 0u32;
        while y < full.height {
            let ch = tile_size.min(full.height - y);
            let mut x = 0u32;
            while x < full.width {
                let cw = tile_size.min(full.width - x);
                let padded = (cw * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                total_staging_bytes += u64::from(padded) * u64::from(ch);
                x += cw;
            }
            y += ch;
        }
        if total_staging_bytes > self.max_buffer_size {
            return Err(JsValue::from_str(&format!(
                "45 MP 读回缓冲 {total_staging_bytes} 字节超过设备上限 {}",
                self.max_buffer_size
            )));
        }

        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w0-45mp-staging"),
            size: total_staging_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // 稍微改变曝光避免复用预热时的全局光晕缓存。
        st.film.exposure = 0.03;
        let t0 = performance_now();
        let seq = self.clock.issue();
        let mut tiles = 0u32;
        let mut write_offset = 0u64;
        let mut tile_layouts: Vec<(u32, u32, u32, u32, u64, u32)> = Vec::new();
        let device = &self.device;
        let queue = &self.queue;

        let ok = self.scheduler.render_tiled(
            Gpu { device, queue },
            seq,
            &st,
            full,
            tile_size,
            &self.clock,
            |tile| {
                tiles += 1;
                let cw = tile.core_size.width;
                let ch = tile.core_size.height;
                let padded = (cw * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("w0-45mp-copy"),
                });
                enc.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tile.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: tile.core_offset[0],
                            y: tile.core_offset[1],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: write_offset,
                            bytes_per_row: Some(padded),
                            rows_per_image: Some(ch),
                        },
                    },
                    wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit([enc.finish()]);
                tile_layouts.push((tile.origin[0], tile.origin[1], cw, ch, write_offset, padded));
                write_offset += u64::from(padded) * u64::from(ch);
            },
        );
        let submit_ms = performance_now() - t0;
        if !ok {
            return Err(JsValue::from_str("45 MP 分块渲染未完成"));
        }

        // 等待全部 24/48 块 GPU 计算与拷贝完成并映射读回 CPU。
        let slice = staging.slice(0..total_staging_bytes);
        let (tx, rx) = async_channel::bounded(1);
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.try_send(res);
        });
        rx.recv()
            .await
            .map_err(|e| JsValue::from_str(&format!("45 MP map_async 通道关闭：{e}")))?
            .map_err(|e| JsValue::from_str(&format!("45 MP map_async 失败：{e:?}")))?;
        let gpu_and_map_ms = performance_now() - t0;

        // 校验映射到 CPU 内存的数据可读并做全图字节校验和（模拟读回拼接访问全部像素）。
        let view = slice
            .get_mapped_range()
            .map_err(|e| JsValue::from_str(&format!("45 MP 读取映射视图失败：{e:?}")))?;
        let mut checksum = 0u64;
        for &(_ox, _oy, cw, ch, off, padded) in &tile_layouts {
            let base = off as usize;
            let row_bytes = (cw * 4) as usize;
            for r in 0..ch as usize {
                let row = &view[base + r * padded as usize..base + r * padded as usize + row_bytes];
                // 每行按 64 字节步进累加，强制触碰每一个内存页并校验输出非零。
                for b in row.iter().step_by(64) {
                    checksum = checksum.wrapping_add(u64::from(*b));
                }
            }
        }
        drop(view);
        staging.unmap();
        drop(staging);
        let total_ms = performance_now() - t0;

        if checksum == 0 {
            return Err(JsValue::from_str(
                "45 MP 分块出图读回全零（疑似发生 WebGPU 验证错误，请检查控制台）",
            ));
        }

        // 释放 45 MP 缓存，恢复轻内存水位。
        self.scheduler.release_caches();

        Ok(format!(
            concat!(
                "{{\"width\":{},\"height\":{},\"tileSize\":{},\"tiles\":{},",
                "\"stagingBytes\":{},\"uploadMs\":{:.2},\"submitMs\":{:.2},",
                "\"gpuAndMapMs\":{:.2},\"totalMs\":{:.2},\"checksum\":{}}}"
            ),
            full.width,
            full.height,
            tile_size,
            tiles,
            total_staging_bytes,
            upload_ms,
            submit_ms,
            gpu_and_map_ms,
            total_ms,
            checksum
        ))
    }

    /// W0 项 4：单线程 WASM 首次切胶片/相纸的冷建表耗时测量（新建空 `FilmLibrary` 逐项计时）。
    pub async fn run_lut_build_benchmark(
        &mut self,
        film_tomls: js_sys::Array,
    ) -> Result<String, JsValue> {
        let t_parse0 = performance_now();
        let stocks = parse_stocks_from_js(&film_tomls)?;
        let parse_ms = performance_now() - t_parse0;
        let fresh_lib = Arc::new(
            FilmLibrary::new(stocks)
                .map_err(|e| JsValue::from_str(&format!("建表测试初始化库失败：{e}")))?,
        );

        let measure_pair = |neg: &str, paper: &str| -> Result<f64, JsValue> {
            let resolved = fresh_lib.resolve(neg, paper);
            let t0 = performance_now();
            let _ = fresh_lib
                .model(&resolved)
                .map_err(|e| JsValue::from_str(&format!("建表 {neg}→{paper} 失败：{e}")))?;
            Ok(performance_now() - t0)
        };

        let cold_portra_supra = measure_pair("kodak-portra-400", "kodak-supra-endura")?;
        let switch_neg_vision3 = measure_pair("kodak-vision3-250d", "kodak-supra-endura")?;
        let switch_paper_endura_premier = measure_pair("kodak-portra-400", "kodak-endura-premier")?;
        let direct_scan_std = measure_pair("kodak-portra-400", DIRECT_SCAN_STANDARD_ID)?;
        let reversal_velvia50 = if fresh_lib.get("fujichrome-velvia-50").is_some() {
            measure_pair("fujichrome-velvia-50", "kodak-supra-endura")?
        } else {
            -1.0
        };
        let bw_trix_mgv = if fresh_lib.get("kodak-tri-x-400").is_some()
            && fresh_lib.get("ilford-multigrade-v-rc").is_some()
        {
            measure_pair("kodak-tri-x-400", "ilford-multigrade-v-rc")?
        } else {
            -1.0
        };

        // 另外测一次冷 GPU 颗粒瓦片生成 + 首帧（独立 Scheduler，不污染主预览）。
        let mut temp_sched = chain::scheduler(
            &self.device,
            fresh_lib.clone(),
            DisplaySpace::Srgb,
            ChannelOrder::Rgba,
        );
        let (gsize, gcodes) = golden_input_codes();
        let tex = upload_rgba16(
            &self.device,
            &self.queue,
            gsize,
            &codes_to_rgba16_le(&gcodes),
        );
        temp_sched.set_photo(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            tex,
            &SourceColorSpace::srgb(),
        );
        let t_gpu0 = performance_now();
        let req = RenderRequest {
            seq: self.clock.issue(),
            phase: Phase::Settled,
            state: EditState::default(),
            display: gsize,
        };
        let _ = temp_sched.render(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            req,
            &self.clock,
        );
        wait_gpu_done(&self.queue).await;
        let gpu_grain_cold_ms = performance_now() - t_gpu0;

        Ok(format!(
            concat!(
                "{{\"parseTomlMs\":{:.2},\"coldPortraSupraMs\":{:.2},",
                "\"switchNegativeVision3Ms\":{:.2},\"switchPaperEnduraPremierMs\":{:.2},",
                "\"directScanStandardMs\":{:.2},\"reversalVelvia50Ms\":{:.2},",
                "\"bwTriXMgvMs\":{:.2},\"gpuGrainColdFirstFrameMs\":{:.2}}}"
            ),
            parse_ms,
            cold_portra_supra,
            switch_neg_vision3,
            switch_paper_endura_premier,
            direct_scan_std,
            reversal_velvia50,
            bw_trix_mgv,
            gpu_grain_cold_ms
        ))
    }

    /// W0 项 5：与桌面金样图（`film_256x128.png`、`film_151x75.png`）同输入同参数渲染并逐像素比对，
    /// 同时直接读回显示编码前的 `Rgba32Float` 与 f64 参考比对 QA-02（10 位工作空间码值）。
    pub async fn run_golden_qa02_check(
        &mut self,
        golden_256_png: &[u8],
        golden_151_png: &[u8],
    ) -> Result<String, JsValue> {
        let (exp_size_0, exp_rgb_0) =
            decode_golden_png(golden_256_png).map_err(|e| JsValue::from_str(&e))?;
        let (exp_size_1, exp_rgb_1) =
            decode_golden_png(golden_151_png).map_err(|e| JsValue::from_str(&e))?;
        let expected_list = [(exp_size_0, exp_rgb_0), (exp_size_1, exp_rgb_1)];

        let (src_size, src_codes) = golden_input_codes();
        let src_bytes = codes_to_rgba16_le(&src_codes);
        let src_color_space = SourceColorSpace::srgb();

        let cases = golden_cases();
        let resolved = self
            .library
            .resolve(&cases[0].state.film.stock, &cases[0].state.print.paper);
        let model = self
            .library
            .model(&resolved)
            .map_err(|e| JsValue::from_str(&format!("金样图建表失败：{e}")))?;

        let mut sched = chain::scheduler(
            &self.device,
            self.library.clone(),
            DisplaySpace::Srgb,
            ChannelOrder::Rgba,
        );
        let src_tex_sched = upload_rgba16(&self.device, &self.queue, src_size, &src_bytes);
        sched.set_photo(
            Gpu {
                device: &self.device,
                queue: &self.queue,
            },
            src_tex_sched,
            &src_color_space,
        );

        let input_stage = InputTransform::new(&self.device, &src_color_space);
        let mut neg_stage = NegativeStage::new(&self.device, self.library.clone());
        let mut print_stage = PrintStage::new(&self.device, self.library.clone());
        let src_tex_qa02 = upload_rgba16(&self.device, &self.queue, src_size, &src_bytes);

        let mut results_json = Vec::with_capacity(2);
        let mut all_pass = true;

        for (idx, case) in cases.iter().enumerate() {
            let (exp_size, exp_rgb) = &expected_list[idx];
            if *exp_size != case.size {
                return Err(JsValue::from_str(&format!(
                    "金样图 {} 尺寸不匹配：期望 {:?} 实际 {:?}",
                    case.name, case.size, exp_size
                )));
            }

            // A) 8 位显示编码输出 vs 桌面金样图 PNG。
            let req = RenderRequest {
                seq: self.clock.issue(),
                phase: Phase::Settled,
                state: case.state.clone(),
                display: case.size,
            };
            let rendered = sched
                .render(
                    Gpu {
                        device: &self.device,
                        queue: &self.queue,
                    },
                    req,
                    &self.clock,
                )
                .ok_or_else(|| JsValue::from_str("金样图 8 位渲染失败"))?;
            let rgba8 = read_texture_rgba8(&self.device, &self.queue, &rendered.texture)
                .await
                .map_err(|e| JsValue::from_str(&e))?;
            let mut actual_rgb = Vec::with_capacity(rgba8.len() * 3);
            for [r, g, b, _] in rgba8 {
                actual_rgb.push(r);
                actual_rgb.push(g);
                actual_rgb.push(b);
            }
            let diff8 = compare_rgb8(exp_rgb, &actual_rgb);
            let png_bytes =
                encode_rgb8_png(case.size, &actual_rgb).map_err(|e| JsValue::from_str(&e))?;
            if idx == 0 {
                self.last_golden_png_256 = Some(png_bytes);
            } else {
                self.last_golden_png_151 = Some(png_bytes);
            }

            // B) QA-02：显示编码前的 Rgba32Float 输出 vs f64 参考（10 位工作空间码值）。
            let linear_tex = InputTransform::create_output(&self.device, case.size);
            let c_tex = NegativeStage::create_output(&self.device, case.size);
            let print_tex = PrintStage::create_output(&self.device, case.size);
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("w0-qa02-linear"),
                });
            input_stage.transform(&self.device, &mut enc, &src_tex_qa02, &linear_tex);
            neg_stage.apply(
                Gpu {
                    device: &self.device,
                    queue: &self.queue,
                },
                &mut enc,
                &case.state,
                &linear_tex,
                &c_tex,
            );
            print_stage.apply(
                Gpu {
                    device: &self.device,
                    queue: &self.queue,
                },
                &mut enc,
                &case.state,
                &c_tex,
                &print_tex,
            );
            self.queue.submit([enc.finish()]);
            let actual_f32 = read_texture_rgba32f(&self.device, &self.queue, &print_tex)
                .await
                .map_err(|e| JsValue::from_str(&e))?;
            let ref_lin = chain::reference_linear(
                &src_color_space,
                &src_codes,
                src_size,
                case.size,
                &model,
                &case.params,
            );
            let qa02_max = max_qa02_diff(&actual_f32, &ref_lin);

            let pass_8bit = diff8.within_tolerance();
            let pass_qa02 = qa02_max <= QA02_ALLOCATED_CODES;
            let pass_qa02_hard = qa02_max <= QA02_HARD_LIMIT_CODES;
            if !pass_8bit || !pass_qa02_hard {
                all_pass = false;
            }

            results_json.push(format!(
                concat!(
                    "{{\"name\":{},\"width\":{},\"height\":{},",
                    "\"maxAbsDiff8Bit\":{},\"mismatchedSamples\":{},\"totalSamples\":{},",
                    "\"mismatchPercent\":{:.5},\"pass8Bit\":{},",
                    "\"qa02MaxCodes\":{:.6},\"qa02AllocatedLimit\":{:.2},\"qa02HardLimit\":{:.1},",
                    "\"passQa02Allocated\":{},\"passQa02Hard\":{}}}"
                ),
                json_escape(case.name),
                case.size.width,
                case.size.height,
                diff8.max_abs_diff,
                diff8.mismatched,
                diff8.total,
                diff8.mismatch_fraction() * 100.0,
                pass_8bit,
                qa02_max,
                QA02_ALLOCATED_CODES,
                QA02_HARD_LIMIT_CODES,
                pass_qa02,
                pass_qa02_hard,
            ));
        }

        Ok(format!(
            "{{\"allPass\":{all_pass},\"cases\":[{}]}}",
            results_json.join(",")
        ))
    }

    /// 取回最近一次验证生成的浏览器金样图 PNG（index: 0 = `film_256x128`, 1 = `film_151x75`）。
    pub fn take_golden_png(&self, index: u32) -> Option<js_sys::Uint8Array> {
        let bytes = match index {
            0 => self.last_golden_png_256.as_deref(),
            1 => self.last_golden_png_151.as_deref(),
            _ => None,
        }?;
        Some(js_sys::Uint8Array::from(bytes))
    }

    /// 主动释放中间显存缓存。
    pub fn release_caches(&mut self) {
        self.scheduler.release_caches();
    }
}

fn parse_stocks_from_js(film_tomls: &js_sys::Array) -> Result<Vec<FilmStock>, JsValue> {
    let mut stocks = Vec::with_capacity(film_tomls.length() as usize);
    for item in film_tomls.iter() {
        let text = item
            .as_string()
            .ok_or_else(|| JsValue::from_str("film_tomls 数组元素必须是字符串"))?;
        let stock = FilmStock::from_toml(&text)
            .map_err(|e| JsValue::from_str(&format!("解析胶片包失败：{e}")))?;
        stocks.push(stock);
    }
    Ok(stocks)
}

fn upload_rgba16(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: Size,
    bytes: &[u8],
) -> wgpu::Texture {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w0-rgba16-upload"),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: input_transform::INPUT_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 8),
            rows_per_image: Some(size.height),
        },
        wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
    );
    tex
}
