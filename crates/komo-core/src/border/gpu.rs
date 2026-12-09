//! 胶片边框 GPU 合成器（`docs/specs/border.md` v1）。
//!
//! 持有编译好的计算管线、200 KiB 单通道 `r8unorm` 含出血 SDF 字形图集纹理与 1×1 占位纹理，
//! 支持整幅预览、100% 局部视口与 `1024×1024` 分块导出零接缝渲染。

use crate::edit::PaperBorderTone;
use crate::pipeline::{Gpu, Size};

use super::glyphs::{ATLAS_H, ATLAS_W, atlas_bytes};
use super::markings::{BorderRenderPlan, MAX_DX_BARS, MAX_GLYPH_CHARS, MAX_TEXT_RUNS};

const WORKGROUP_SIZE: u32 = 16;
const UNIFORM_SIZE: usize = 1408;

/// GPU 端边框合成器（由 [`crate::schedule::Scheduler`] 或调用方持有，复用字形图集与管线）。
pub struct BorderComposer {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    glyph_atlas_view: wgpu::TextureView,
    dummy_photo_view: wgpu::TextureView,
}

impl BorderComposer {
    /// 创建边框合成器并上传 60 KiB 原创 SDF 字形图集。
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("border-wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("border.wgsl").into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("border-bgl"),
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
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
            label: Some("border-pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("border-pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("border-uniform"),
            size: UNIFORM_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // 上传 2560×80 r8unorm 含出血 SDF 字形图集（行宽 2560 恰好是 256 的整数倍，零行填充）
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("border-glyph-atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            atlas_tex.as_image_copy(),
            atlas_bytes(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_W),
                rows_per_image: Some(ATLAS_H),
            },
            wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
        );
        let glyph_atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // 1×1 占位纹理：纯边框图块（与照片有效区无交集）绑定它，着色器按 has_photo=0 跳过采样
        let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("border-dummy-photo"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_photo_view = dummy_tex.create_view(&wgpu::TextureViewDescriptor::default());

        Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
            glyph_atlas_view,
            dummy_photo_view,
        }
    }

    /// 创建可作为边框合成输出的 `rgba32float` 纹理。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("border-output"),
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

    /// 将边框合成命令记入 `encoder`。
    ///
    /// - `plan`：整幅边框渲染计划；
    /// - `photo`：照片有效区纹理及其在整幅照片坐标系中的左上角偏移 `(tex, photo_tile_origin)`；
    ///   纯边框图块可传 `None`；
    /// - `tile_origin`：本次输出的 `output` 纹理左上角在整幅含边框画布中的像素坐标；
    /// - `output`：目标 `rgba32float` 纹理（尺寸即本次输出的 `tile_size`）。
    pub fn record(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        plan: &BorderRenderPlan,
        photo: Option<(&wgpu::Texture, [u32; 2])>,
        tile_origin: [u32; 2],
        output: &wgpu::Texture,
    ) {
        let tile_size = Size::new(output.width(), output.height());
        let (photo_tile_origin, photo_tile_size, has_photo) = match photo {
            Some((tex, org)) => (org, Size::new(tex.width(), tex.height()), true),
            None => ([0, 0], Size::new(1, 1), false),
        };
        let bytes = pack_uniforms(
            plan,
            tile_origin,
            tile_size,
            photo_tile_origin,
            photo_tile_size,
            has_photo,
        );
        gpu.queue.write_buffer(&self.uniform_buffer, 0, &bytes);

        let photo_view_owned;
        let photo_view = match photo {
            Some((tex, _)) => {
                photo_view_owned = tex.create_view(&wgpu::TextureViewDescriptor::default());
                &photo_view_owned
            }
            None => &self.dummy_photo_view,
        };
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("border-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(photo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.glyph_atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&output_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("border-pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            tile_size.width.div_ceil(WORKGROUP_SIZE),
            tile_size.height.div_ceil(WORKGROUP_SIZE),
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
    plan: &BorderRenderPlan,
    tile_origin: [u32; 2],
    tile_size: Size,
    photo_tile_origin: [u32; 2],
    photo_tile_size: Size,
    has_photo: bool,
) -> [u8; UNIFORM_SIZE] {
    let mut w = UniformWriter::new();

    // tile_rect
    w.u32(tile_origin[0]);
    w.u32(tile_origin[1]);
    w.u32(tile_size.width);
    w.u32(tile_size.height);

    // canvas_image_off
    w.u32(plan.layout.canvas_size.width);
    w.u32(plan.layout.canvas_size.height);
    w.u32(plan.layout.image_offset[0]);
    w.u32(plan.layout.image_offset[1]);

    // image_photo_off
    w.u32(plan.layout.image_size.width);
    w.u32(plan.layout.image_size.height);
    w.u32(photo_tile_origin[0]);
    w.u32(photo_tile_origin[1]);

    // photo_flags
    w.u32(photo_tile_size.width);
    w.u32(photo_tile_size.height);
    w.u32(u32::from(has_photo));
    w.u32(plan.variant as u32);

    // style_flags
    let paper_tone_u32 = match plan.paper_tone {
        PaperBorderTone::WarmWhite => 0u32,
        PaperBorderTone::White => 1u32,
        PaperBorderTone::Black => 2u32,
    };
    w.u32(plan.seed);
    w.u32(u32::from(plan.portrait));
    w.u32(u32::from(plan.warm_base));
    w.u32(paper_tone_u32);

    // counts
    w.u32(u32::from(plan.inner_black));
    w.u32(plan.text_run_count as u32);
    w.u32(plan.dx_bar_count as u32);
    w.u32(u32::from(plan.dots_enabled));

    // dots_a
    w.f32(plan.inner_black_px);
    w.f32(plan.dots_center_x);
    w.f32(plan.dots_center_y);
    w.f32(plan.dots_dir_x);

    // dots_b
    w.f32(plan.dots_dir_y);
    w.f32(plan.dots_spacing);
    w.f32(plan.dots_radius);
    w.f32(0.0);

    // mark_core_rgba
    w.f32(plan.mark_core_rgb[0]);
    w.f32(plan.mark_core_rgb[1]);
    w.f32(plan.mark_core_rgb[2]);
    w.f32(plan.mark_core_alpha);

    // mark_halo_rgba
    w.f32(plan.mark_halo_rgb[0]);
    w.f32(plan.mark_halo_rgb[1]);
    w.f32(plan.mark_halo_rgb[2]);
    w.f32(plan.mark_halo_alpha);

    // text_runs (8 × 64B = 512B)
    for run in &plan.text_runs[..MAX_TEXT_RUNS] {
        w.f32(run.center_x);
        w.f32(run.center_y);
        w.f32(run.dir_x);
        w.f32(run.dir_y);

        w.f32(run.char_w);
        w.f32(run.step);
        w.f32(f64::from(run.start));
        w.f32(f64::from(run.len));

        w.f32(run.core_rgb[0]);
        w.f32(run.core_rgb[1]);
        w.f32(run.core_rgb[2]);
        w.f32(run.core_alpha);

        w.f32(run.halo_rgb[0]);
        w.f32(run.halo_rgb[1]);
        w.f32(run.halo_rgb[2]);
        w.f32(run.halo_alpha);
    }

    // dx_bars (2 × 48B = 96B)
    for bar in &plan.dx_bars[..MAX_DX_BARS] {
        w.f32(bar.center_x);
        w.f32(bar.center_y);
        w.f32(bar.dir_x);
        w.f32(bar.dir_y);

        w.f32(bar.length);
        w.f32(bar.thickness);
        w.f32(0.0);
        w.f32(f64::from(bar.cols));

        w.u32(bar.bits);
        w.u32(bar.cols);
        w.u32(0);
        w.u32(0);
    }

    // glyph_chars (160 × 4B = 640B)
    for &ch in &plan.glyph_chars[..MAX_GLYPH_CHARS] {
        w.u32(ch);
    }

    debug_assert_eq!(w.pos, UNIFORM_SIZE);
    w.buf
}
