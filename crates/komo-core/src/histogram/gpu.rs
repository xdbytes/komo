//! 实时直方图的 GPU 实现（规格 `docs/specs/histogram.md` v1）。

use std::borrow::Cow;

use super::reference::{HISTOGRAM_BUFFER_SIZE, grid_size};
use crate::display_encode::ChannelOrder;
use crate::pipeline::Gpu;

const SHADER_SOURCE: &str = include_str!("histogram.wgsl");
const WORKGROUP_SIZE: u32 = 16;

/// GPU 实时直方图计算器。
///
/// 内部持有一块 1,040 字节的只写统计缓冲；调用 [`Self::record`] 将清零与计算命令写入调用方的
/// `CommandEncoder`，外壳随后只需在同一次提交里把 1,040 字节拷贝到自有读回缓冲即可，
/// 零整帧读回开销。
pub struct GpuHistogram {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    output: wgpu::Buffer,
    params: wgpu::Buffer,
}

impl GpuHistogram {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("histogram"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("histogram"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("histogram"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("histogram"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("compute_histogram"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("histogram-output"),
            size: HISTOGRAM_BUFFER_SIZE,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("histogram-params"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            output,
            params,
        }
    }

    /// 统计结果存储缓冲（大小恒为 [`HISTOGRAM_BUFFER_SIZE`] = 1,040 字节，含 `COPY_SRC` 用途）。
    pub fn output_buffer(&self) -> &wgpu::Buffer {
        &self.output
    }

    /// 将直方图清零与计算命令记入 `encoder`（统计整张纹理）。
    ///
    /// `texture` 必须为 `rgba8unorm` 且具备 `TEXTURE_BINDING` 用途（即 `DisplayEncoder` 的输出纹理）。
    pub fn record(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        order: ChannelOrder,
    ) {
        self.record_in_rect(gpu, encoder, texture, order, None);
    }

    /// 将直方图清零与计算命令记入 `encoder`，可限定只统计 `rect = Some([x, y, w, h])` 区域
    /// （启用胶片边框时仅统计照片有效区，避免白边或黑边污染直方图与溢出告警）。
    pub fn record_in_rect(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        order: ChannelOrder,
        rect: Option<[u32; 4]>,
    ) {
        self.record_in_rect_excluding(gpu, encoder, texture, order, rect, None);
    }

    /// 同 [`Self::record_in_rect`]，并额外支持排除指定矩形 `exclude = Some([x, y, w, h])`
    /// （启用胶片日期印记时跳过右下角印记包围盒，避免高亮琥珀橙数字影响原图曝光直方图与高光溢出告警）。
    pub fn record_in_rect_excluding(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        order: ChannelOrder,
        rect: Option<[u32; 4]>,
        exclude: Option<[u32; 4]>,
    ) {
        assert_eq!(
            texture.format(),
            wgpu::TextureFormat::Rgba8Unorm,
            "直方图输入纹理必须为 Rgba8Unorm，实际是 {:?}",
            texture.format()
        );
        assert!(
            texture
                .usage()
                .contains(wgpu::TextureUsages::TEXTURE_BINDING),
            "直方图输入纹理要有 TEXTURE_BINDING 用途"
        );
        let (rx, ry, rw, rh) = match rect {
            Some([x, y, w, h]) if w > 0 && h > 0 => (
                x.min(texture.width().saturating_sub(1)),
                y.min(texture.height().saturating_sub(1)),
                w.min(texture.width().saturating_sub(x)),
                h.min(texture.height().saturating_sub(y)),
            ),
            _ => (0, 0, texture.width(), texture.height()),
        };
        let (ex, ey, ew, eh) = match exclude {
            Some([x, y, w, h]) if w > 0 && h > 0 => (x, y, w, h),
            _ => (0, 0, 0, 0),
        };
        let (grid_w, grid_h) = grid_size(rw, rh);
        if grid_w == 0 || grid_h == 0 {
            encoder.clear_buffer(&self.output, 0, None);
            return;
        }
        let swap_rb: u32 = match order {
            ChannelOrder::Rgba => 0,
            ChannelOrder::Bgra => 1,
        };
        let mut param_bytes = [0u8; 48];
        param_bytes[0..4].copy_from_slice(&grid_w.to_le_bytes());
        param_bytes[4..8].copy_from_slice(&grid_h.to_le_bytes());
        param_bytes[8..12].copy_from_slice(&swap_rb.to_le_bytes());
        param_bytes[16..20].copy_from_slice(&rx.to_le_bytes());
        param_bytes[20..24].copy_from_slice(&ry.to_le_bytes());
        param_bytes[24..28].copy_from_slice(&rw.to_le_bytes());
        param_bytes[28..32].copy_from_slice(&rh.to_le_bytes());
        param_bytes[32..36].copy_from_slice(&ex.to_le_bytes());
        param_bytes[36..40].copy_from_slice(&ey.to_le_bytes());
        param_bytes[40..44].copy_from_slice(&ew.to_le_bytes());
        param_bytes[44..48].copy_from_slice(&eh.to_le_bytes());
        gpu.queue.write_buffer(&self.params, 0, &param_bytes);

        encoder.clear_buffer(&self.output, 0, None);

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("histogram"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("histogram"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            grid_w.div_ceil(WORKGROUP_SIZE),
            grid_h.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
}
