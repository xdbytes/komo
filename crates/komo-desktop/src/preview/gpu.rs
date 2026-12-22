//! 桌面侧创建的 wgpu 设备。
//!
//! 引擎用同一个设备渲染，只交出一张纹理；读回 CPU 只发生在桌面侧。

use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};
use komo_core::raw_denoise::RawDenoiser;

/// 预览和引擎共用的 GPU 设备与队列。
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
    raw_denoiser: OnceLock<RawDenoiser>,
}

impl GpuContext {
    /// 选高性能适配器并创建设备。只在启动时调用一次，会阻塞到设备就绪。
    pub fn new() -> Result<Self> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .context("没有可用的 GPU 适配器")?;
        let adapter_info = adapter.get_info();

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("komo-preview"),
            required_features: wgpu::Features::empty(),
            // 纹理尺寸上限跟随适配器，大屏全屏预览也放得下。
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .context("创建 wgpu 设备失败")?;

        device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
            log::error!("wgpu 未捕获的错误: {error}");
        }));

        Ok(Self {
            device,
            queue,
            adapter_info,
            raw_denoiser: OnceLock::new(),
        })
    }

    /// RAW 降噪管线（D-55）。第一次用时建；正在别的线程建就等它。
    pub fn raw_denoiser(&self) -> &RawDenoiser {
        self.raw_denoiser
            .get_or_init(|| RawDenoiser::new(&self.device))
    }

    /// 开始解码 RAW 时调用：另起线程把降噪管线建好。系统没有缓存时编译着色器要约 1.2 秒，和解码并行就不用多等。
    pub fn warm_raw_denoiser(self: &Arc<Self>) {
        if self.raw_denoiser.get().is_some() {
            return;
        }
        let gpu = self.clone();
        std::thread::spawn(move || {
            gpu.raw_denoiser();
        });
    }

    /// 原图宽高的上限：引擎把原图放进一张 2D 纹理（输入转换规格第 2 节），超过就打不开。
    pub fn max_photo_dimension(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    /// 一行描述，用于日志和测量报告，例如 `Apple M1 Pro (Metal)`。
    pub fn describe(&self) -> String {
        format!(
            "{} ({:?})",
            self.adapter_info.name, self.adapter_info.backend
        )
    }
}
