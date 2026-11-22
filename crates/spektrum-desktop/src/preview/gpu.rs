//! 桌面侧创建的 wgpu 设备。
//!
//! 引擎用同一个设备渲染，只交出一张纹理；读回 CPU 只发生在桌面侧。

use std::sync::Arc;

use anyhow::{Context as _, Result};

/// 预览和引擎共用的 GPU 设备与队列。
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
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
            label: Some("spektrum-preview"),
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
        })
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
