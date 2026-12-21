//! 胶片日期印记 GPU 合成器（`docs/specs/date-stamp.md` v1）。
//!
//! 零常驻位图/字形图集纹理：仅持有编译好的计算管线与 384 字节 uniform 缓冲，
//! 支持整幅预览、100% 局部视口与 `1024×1024` 分块导出零接缝合成。

use crate::pipeline::{Gpu, Size};

use super::reference::{core_color_rec2020, inner_color_rec2020, outer_color_rec2020};
use super::{DateStampPlan, MAX_STAMP_GLYPHS};

const WORKGROUP_SIZE: u32 = 16;
// 8 * 16 + 16 * 16 = 384 字节
const UNIFORM_SIZE: usize = 384;

/// GPU 端胶片日期印记合成器（由 [`crate::schedule::Scheduler`] 惰性创建并复用）。
pub struct DateStampComposer {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
}

impl DateStampComposer {
    /// 创建日期印记合成器（编译 WGSL 计算管线）。
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("date-stamp-wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("date_stamp.wgsl").into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("date-stamp-bgl"),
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
            label: Some("date-stamp-pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("date-stamp-pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("date-stamp-uniform"),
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

    /// 创建可作为日期印记合成输出的 `rgba32float` 纹理。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("date-stamp-output"),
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

    /// 将日期印记合成命令记入 `encoder`。
    ///
    /// - `plan`：整幅有效照片的日期印记布局计划；
    /// - `src`：输入线性 Rec.2020 纹理及其左上角在有效照片坐标系中的偏移 `src_origin`；
    /// - `dst_origin`：输出纹理左上角在有效照片坐标系中的偏移（须满足 `dst_origin >= src_origin` 且目标区完全落在 `src` 范围内）；
    /// - `dst`：输出线性 Rec.2020 纹理（尺寸即本次输出的 `dst_size`）。
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        plan: &DateStampPlan,
        src: &wgpu::Texture,
        src_origin: [u32; 2],
        dst_origin: [u32; 2],
        dst: &wgpu::Texture,
    ) {
        self.record_finish(
            gpu,
            encoder,
            plan.image_size,
            crate::edit::Vignette::Off,
            Some(plan),
            src,
            src_origin,
            dst_origin,
            dst,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_finish(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        size: Size,
        vignette: crate::edit::Vignette,
        stamp: Option<&DateStampPlan>,
        src: &wgpu::Texture,
        src_origin: [u32; 2],
        dst_origin: [u32; 2],
        dst: &wgpu::Texture,
    ) {
        let dst_size = Size::new(dst.width(), dst.height());
        debug_assert!(
            dst_origin[0] >= src_origin[0]
                && dst_origin[1] >= src_origin[1]
                && (dst_origin[0] - src_origin[0]) + dst_size.width <= src.width()
                && (dst_origin[1] - src_origin[1]) + dst_size.height <= src.height(),
            "日期印记输出区 {:?}+{:?} 超出源纹理范围 {:?}+{}x{}",
            dst_origin,
            dst_size,
            src_origin,
            src.width(),
            src.height()
        );

        let bytes = pack_uniforms(size, vignette, stamp, src_origin, dst_origin, dst_size);
        gpu.queue.write_buffer(&self.uniform_buffer, 0, &bytes);

        let src_view = src.create_view(&wgpu::TextureViewDescriptor::default());
        let dst_view = dst.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("date-stamp-bg"),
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
            label: Some("date-stamp-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            dst_size.width.div_ceil(WORKGROUP_SIZE),
            dst_size.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
}

struct UniformWriter {
    buf: [u8; UNIFORM_SIZE],
    pos: usize,
}

impl UniformWriter {
    fn new() -> Self {
        Self {
            buf: [0u8; UNIFORM_SIZE],
            pos: 0,
        }
    }

    fn u32(&mut self, v: u32) {
        self.buf[self.pos..self.pos + 4].copy_from_slice(&v.to_le_bytes());
        self.pos += 4;
    }

    fn f32(&mut self, v: f64) {
        self.buf[self.pos..self.pos + 4].copy_from_slice(&(v as f32).to_le_bytes());
        self.pos += 4;
    }
}

fn pack_uniforms(
    size: Size,
    vignette: crate::edit::Vignette,
    stamp: Option<&DateStampPlan>,
    src_origin: [u32; 2],
    dst_origin: [u32; 2],
    dst_size: Size,
) -> [u8; UNIFORM_SIZE] {
    let mut w = UniformWriter::new();
    w.f32(f64::from(size.width));
    w.f32(f64::from(size.height));
    w.f32(vignette.corner_ev());
    w.f32(f64::from(vignette == crate::edit::Vignette::Strong));

    // dst_rect
    w.u32(dst_origin[0]);
    w.u32(dst_origin[1]);
    w.u32(dst_size.width);
    w.u32(dst_size.height);

    // src_info
    w.u32(src_origin[0]);
    w.u32(src_origin[1]);
    // 无印记时保留全零包围盒，着色器在暗角后直接输出。
    let Some(plan) = stamp else { return w.buf };
    let count = plan.glyphs.len().min(MAX_STAMP_GLYPHS);
    w.u32(count as u32);
    w.u32(0);

    // bbox
    w.u32(plan.bbox[0]);
    w.u32(plan.bbox[1]);
    w.u32(plan.bbox[2]);
    w.u32(plan.bbox[3]);

    // metrics
    let h = plan.digit_height.max(1.0);
    w.f32(plan.text_origin[0]);
    w.f32(plan.text_origin[1]);
    w.f32(h);
    w.f32(1.0 / h);

    // 线性 Rec.2020 光学三层配色
    let c_core = core_color_rec2020();
    let c_inner = inner_color_rec2020();
    let c_outer = outer_color_rec2020();
    for c in [c_core, c_inner, c_outer] {
        w.f32(c[0]);
        w.f32(c[1]);
        w.f32(c[2]);
        w.f32(0.0);
    }

    // glyphs (16 * 16B = 256B)
    for g in plan.glyphs.iter().take(MAX_STAMP_GLYPHS) {
        w.f32(g.x_norm);
        w.f32(g.width_norm);
        w.f32(f64::from(g.kind as u32));
        w.f32(0.0);
    }
    for _ in count..MAX_STAMP_GLYPHS {
        w.f32(0.0);
        w.f32(0.0);
        w.f32(0.0);
        w.f32(0.0);
    }

    debug_assert_eq!(w.pos, UNIFORM_SIZE);
    w.buf
}
