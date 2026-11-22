//! 曝光的 GPU 版本：WGSL 计算着色器，用调用方的 `wgpu::Device`，结果写进一张 f32 纹理。

use std::borrow::Cow;

use super::reference::{self, EV_LIMIT};
use crate::pipeline::{Gpu, RenderParams, Size, Stage};

/// 输入和输出纹理的格式：工作空间里的线性 RGB；输入的 A 不读，输出的 A 恒为 1（规格第 2 节）。
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 着色器源码。
const SHADER_SOURCE: &str = include_str!("exposure.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
const WORKGROUP_SIZE: u32 = 8;

/// 曝光环节。创建一次，每次渲染从编辑状态取 ev。
pub struct ExposureStage {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    /// 规格 3.1 的增益，一个 vec4（后三个分量不用）。每次记录时用 `queue.write_buffer` 写。
    params: wgpu::Buffer,
}

impl ExposureStage {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("exposure"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        // rgba32float 不可过滤；着色器只用 textureLoad。
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: compute,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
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
            label: Some("exposure"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("exposure"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("exposure"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("exposure-params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            params,
        }
    }

    /// 新建一张可以作为 [`ExposureStage::apply`] 输出的纹理（也能拷贝出去和采样）。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("exposure-output"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    /// 把命令记进 `encoder`：读 `input`，乘 2^`ev`，写进 `output`。两张纹理尺寸必须相同。
    ///
    /// 增益用 `queue.write_buffer` 写，在调用方提交时才生效，所以同一个实例在一次提交里只能记录一次。
    /// `ev` 超出 [−[`EV_LIMIT`], [`EV_LIMIT`]] 时 panic（规格第 2 节）。
    pub fn apply(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        ev: f64,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let gain = gain_bytes(ev);
        assert_eq!(input.format(), FORMAT, "曝光只接受 {FORMAT:?} 输入");
        assert_eq!(output.format(), FORMAT, "输出纹理格式不对");
        assert!(
            output
                .usage()
                .contains(wgpu::TextureUsages::STORAGE_BINDING),
            "输出纹理要有 STORAGE_BINDING 用途"
        );
        assert_eq!(
            (input.width(), input.height()),
            (output.width(), output.height()),
            "输入和输出尺寸不同"
        );

        gpu.queue.write_buffer(&self.params, 0, &gain);
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("exposure"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&output_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("exposure"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            output.width().div_ceil(WORKGROUP_SIZE),
            output.height().div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
}

/// 规格 3.1：增益四舍五入成 f32，补三个 0 凑成 vec4，小端字节。`ev` 超出范围时 panic（规格第 2 节）。
pub(super) fn gain_bytes(ev: f64) -> Vec<u8> {
    assert!(
        (-EV_LIMIT..=EV_LIMIT).contains(&ev),
        "曝光 {ev} 档超出范围 ±{EV_LIMIT}"
    );
    [reference::gain(ev) as f32, 0.0, 0.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}

/// 曝光作为流水线的环节：从编辑状态的 `[exposure] ev` 取参数。
impl Stage for ExposureStage {
    fn name(&self) -> &'static str {
        "exposure"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &[FORMAT]
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        FORMAT
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        self.apply(gpu, encoder, params.state.exposure.ev, input, output);
    }
}
