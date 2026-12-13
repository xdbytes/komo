//! 无损构图的 GPU 重采样合成器（`docs/specs/composition.md` v1）。
//!
//! 位于 `PrintStage` 与 `BorderComposer` / 编码器之间的线性 Rec.2020 工作空间（`rgba32float`）。
//! 默认完整构图由调度器完全绕过，不分配本模块资源与中间纹理。

use std::borrow::Cow;

use crate::pipeline::{Gpu, Size};

use super::SourceSamplePlan;

const WORKGROUP_SIZE: u32 = 8;
/// 5 × vec4 = 80 字节。
const UNIFORM_SIZE: usize = 80;

/// GPU 构图调度参数（由 CPU f64 算出局部偏移，保证 60 MP+ 大图分块 f32 坐标精度 < 2e-4 px）。
#[derive(Clone, Copy, Debug)]
pub struct CompositionDispatch {
    pub mode: i32,
    pub origin_00: [f64; 2],
    pub dx: [f64; 2],
    pub dy: [f64; 2],
    pub valid_bounds: [f64; 2],
    pub backdrop_linear: [f32; 3],
    pub exact_origin: [i32; 2],
    pub exact_step: [i32; 4],
}

impl CompositionDispatch {
    /// 由 [`SourceSamplePlan`] 与实际源图块原点 `ext_origin` 构造正式渲染参数（`ExactGrid` 或 `Lanczos3`）。
    pub fn from_sample_plan(plan: &SourceSamplePlan, ext_origin: [u32; 2]) -> Self {
        let local_origin = [
            plan.v_origin_00[0] - f64::from(ext_origin[0]),
            plan.v_origin_00[1] - f64::from(ext_origin[1]),
        ];
        if plan.exact_grid {
            Self {
                mode: 1,
                origin_00: local_origin,
                dx: plan.v_dx,
                dy: plan.v_dy,
                valid_bounds: [0.0, 0.0],
                backdrop_linear: [0.0; 3],
                exact_origin: [
                    (local_origin[0] - 0.5).round() as i32,
                    (local_origin[1] - 0.5).round() as i32,
                ],
                exact_step: [
                    plan.v_dx[0].round() as i32,
                    plan.v_dx[1].round() as i32,
                    plan.v_dy[0].round() as i32,
                    plan.v_dy[1].round() as i32,
                ],
            }
        } else {
            Self {
                mode: 0,
                origin_00: local_origin,
                dx: plan.v_dx,
                dy: plan.v_dy,
                valid_bounds: [0.0, 0.0],
                backdrop_linear: [0.0; 3],
                exact_origin: [0, 0],
                exact_step: [0; 4],
            }
        }
    }

    /// 构造裁剪舞台旋转全图预览参数（`StagePreview`）。
    pub fn stage_preview(
        src_size: Size,
        origin_00: [f64; 2],
        dx: [f64; 2],
        dy: [f64; 2],
        backdrop_linear: [f32; 3],
    ) -> Self {
        Self {
            mode: 2,
            origin_00,
            dx,
            dy,
            valid_bounds: [f64::from(src_size.width), f64::from(src_size.height)],
            backdrop_linear,
            exact_origin: [0, 0],
            exact_step: [0; 4],
        }
    }
}

/// GPU 无损构图合成器（支持单次提交复用，由调度器惰性初始化）。
pub struct CompositionComposer {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
}

impl CompositionComposer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composition-wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("composition.wgsl"))),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composition-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(UNIFORM_SIZE as u64),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("composition-pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("composition-pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("composition-uniform"),
            size: UNIFORM_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
        }
    }

    /// 创建构图输出的 `rgba32float` 线性 Rec.2020 纹理。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("composition-output"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    /// 把构图重采样命令记入 `encoder`：读线性 Rec.2020 源补丁 `src`，写出构图后线性 Rec.2020 `dst`。
    pub fn record(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        dispatch: &CompositionDispatch,
        src: &wgpu::Texture,
        dst: &wgpu::Texture,
    ) {
        assert_eq!(src.format(), wgpu::TextureFormat::Rgba32Float);
        assert_eq!(dst.format(), wgpu::TextureFormat::Rgba32Float);
        let bytes = pack_uniforms(dispatch);
        gpu.queue.write_buffer(&self.uniform_buffer, 0, &bytes);

        let src_view = src.create_view(&wgpu::TextureViewDescriptor::default());
        let dst_view = dst.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composition-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&dst_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("composition-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            dst.width().div_ceil(WORKGROUP_SIZE),
            dst.height().div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
}

fn pack_uniforms(d: &CompositionDispatch) -> [u8; UNIFORM_SIZE] {
    let mut buf = [0u8; UNIFORM_SIZE];
    let mut pos = 0usize;
    let mut write4 = |bytes: [u8; 4]| {
        buf[pos..pos + 4].copy_from_slice(&bytes);
        pos += 4;
    };
    write4((d.origin_00[0] as f32).to_le_bytes());
    write4((d.origin_00[1] as f32).to_le_bytes());
    write4((d.dx[0] as f32).to_le_bytes());
    write4((d.dx[1] as f32).to_le_bytes());

    write4((d.dy[0] as f32).to_le_bytes());
    write4((d.dy[1] as f32).to_le_bytes());
    write4((d.valid_bounds[0] as f32).to_le_bytes());
    write4((d.valid_bounds[1] as f32).to_le_bytes());

    write4(d.backdrop_linear[0].to_le_bytes());
    write4(d.backdrop_linear[1].to_le_bytes());
    write4(d.backdrop_linear[2].to_le_bytes());
    write4(0.0f32.to_le_bytes());

    write4(d.exact_origin[0].to_le_bytes());
    write4(d.exact_origin[1].to_le_bytes());
    write4(d.mode.to_le_bytes());
    write4(0i32.to_le_bytes());

    write4(d.exact_step[0].to_le_bytes());
    write4(d.exact_step[1].to_le_bytes());
    write4(d.exact_step[2].to_le_bytes());
    write4(d.exact_step[3].to_le_bytes());

    debug_assert_eq!(pos, UNIFORM_SIZE);
    buf
}
