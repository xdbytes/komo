//! 导出编码的 GPU 版本（WGSL 计算着色器），支持 8 位（`rgba8unorm`）与 16 位（`rgba16uint`）。

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::reference::{self, ExportBitDepth, ExportSpace};
use crate::pipeline::{Gpu, RenderParams, Stage};

/// 支持的输入纹理格式：工作空间线性 RGB。
pub const INPUT_FORMATS: [wgpu::TextureFormat; 2] = [
    wgpu::TextureFormat::Rgba16Float,
    wgpu::TextureFormat::Rgba32Float,
];

/// 8 位导出输出纹理格式（RGBA，A = 255）。
pub const OUTPUT_FORMAT_8: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// 10 位视频导出输出纹理格式（RGBA，每通道存 `0..=1023`，A = 1023）。
pub const OUTPUT_FORMAT_10: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

/// 16 位导出输出纹理格式（RGBA，A = 65535）。
pub const OUTPUT_FORMAT_16: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

/// 共享核心着色器源码（测试接 `probe.wgsl` 用）。
pub(crate) const SHADER_CORE: &str = include_str!("export_encode.wgsl");

const ENTRY_8: &str = r#"
@group(0) @binding(1) var output_image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(output_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let rgb = to_export_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    let encoded = transfer_encode(clip(gamut_compress(rgb)));
    let gxy = gid.xy + params.tile_origin.xy;
    let t = CODE_MAX_8 * encoded + 0.5 + dither_noise(gxy.x, gxy.y);
    let code = clamp(floor(t), vec3<f32>(0.0), vec3<f32>(CODE_MAX_8));
    textureStore(output_image, gid.xy, vec4<f32>(code / CODE_MAX_8, 1.0));
}
"#;

const ENTRY_10: &str = r#"
@group(0) @binding(1) var output_image: texture_storage_2d<rgba16uint, write>;

@compute @workgroup_size(8, 8)
fn encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(output_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let rgb = to_export_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    let encoded = transfer_encode(clip(gamut_compress(rgb)));
    let gxy = gid.xy + params.tile_origin.xy;
    let t = CODE_MAX_10 * encoded + 0.5 + dither_noise(gxy.x, gxy.y);
    let code = vec3<u32>(clamp(floor(t), vec3<f32>(0.0), vec3<f32>(CODE_MAX_10)));
    textureStore(output_image, gid.xy, vec4<u32>(code, 1023u));
}
"#;

const ENTRY_16: &str = r#"
@group(0) @binding(1) var output_image: texture_storage_2d<rgba16uint, write>;

@compute @workgroup_size(8, 8)
fn encode(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(output_image);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let rgb = to_export_primaries(textureLoad(input_image, gid.xy, 0).rgb);
    let encoded = transfer_encode(clip(gamut_compress(rgb)));
    let t = CODE_MAX_16 * encoded + 0.5;
    let code = vec3<u32>(clamp(floor(t), vec3<f32>(0.0), vec3<f32>(CODE_MAX_16)));
    textureStore(output_image, gid.xy, vec4<u32>(code, 65535u));
}
"#;

pub(crate) const WORKGROUP_SIZE: u32 = 8;

/// 导出编码环节。实现 [`Stage`]，可接在胶片流水线末端并经 [`crate::schedule::Scheduler::render_tiled`] 分块导出。
pub struct ExportEncoder {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    pub(crate) params: wgpu::Buffer,
    space: ExportSpace,
    depth: ExportBitDepth,
}

impl ExportEncoder {
    pub fn new(device: &wgpu::Device, space: ExportSpace, depth: ExportBitDepth) -> Self {
        let (entry_src, out_format, label) = match depth {
            ExportBitDepth::Bit8 => (ENTRY_8, OUTPUT_FORMAT_8, "export-encode-8"),
            ExportBitDepth::Bit10 => (ENTRY_10, OUTPUT_FORMAT_10, "export-encode-10"),
            ExportBitDepth::Bit16 => (ENTRY_16, OUTPUT_FORMAT_16, "export-encode-16"),
        };
        let source = format!("{SHADER_CORE}\n{entry_src}");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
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
                        format: out_format,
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
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let mode_adobe = match space {
            ExportSpace::AdobeRgb => 1.0,
            ExportSpace::Srgb | ExportSpace::DisplayP3 => 0.0,
        };
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("encode"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("MODE_ADOBE_RGB", mode_adobe)],
                ..Default::default()
            },
            cache: None,
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("export-encode-params"),
            contents: &params_bytes(space, [0, 0]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            pipeline,
            layout,
            params,
            space,
            depth,
        }
    }

    pub fn space(&self) -> ExportSpace {
        self.space
    }

    pub fn bit_depth(&self) -> ExportBitDepth {
        self.depth
    }

    pub fn output_texture_format(&self) -> wgpu::TextureFormat {
        match self.depth {
            ExportBitDepth::Bit8 => OUTPUT_FORMAT_8,
            ExportBitDepth::Bit10 => OUTPUT_FORMAT_10,
            ExportBitDepth::Bit16 => OUTPUT_FORMAT_16,
        }
    }

    pub fn create_output(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        depth: ExportBitDepth,
    ) -> wgpu::Texture {
        let format = match depth {
            ExportBitDepth::Bit8 => OUTPUT_FORMAT_8,
            ExportBitDepth::Bit10 => OUTPUT_FORMAT_10,
            ExportBitDepth::Bit16 => OUTPUT_FORMAT_16,
        };
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("export-encode-output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        assert!(
            INPUT_FORMATS.contains(&input.format()),
            "导出编码不支持输入格式 {:?}",
            input.format()
        );
        assert_eq!(
            output.format(),
            self.output_texture_format(),
            "导出编码输出纹理格式不对"
        );
        assert_eq!(
            (input.width(), input.height()),
            (output.width(), output.height()),
            "输入和输出尺寸不同"
        );
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("export-encode"),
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
            label: Some("export-encode"),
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

    /// 带图块全局坐标偏移 `tile_origin` 的导出编码（保证 8/10 位分块抖动与整幅逐位一致；静态照片 `frame_seed = 0`）。
    pub fn encode_at(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        tile_origin: [u32; 2],
    ) {
        self.encode_at_frame(gpu, encoder, input, output, tile_origin, 0);
    }

    /// 带图块偏移与时域帧种子 `frame_seed` 的导出编码。
    pub fn encode_at_frame(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        tile_origin: [u32; 2],
        frame_seed: u32,
    ) {
        let origin = [tile_origin[0], tile_origin[1], frame_seed, 0u32];
        let bytes: Vec<u8> = origin.iter().flat_map(|u| u.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 64, &bytes);
        self.encode(gpu.device, encoder, input, output);
    }
}

fn params_bytes(space: ExportSpace, tile_origin: [u32; 2]) -> Vec<u8> {
    let mut bytes: Vec<u8> = reference::export_matrix(space)
        .iter()
        .flat_map(|row| [row[0] as f32, row[1] as f32, row[2] as f32, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    let luma = reference::export_luma(space);
    for v in [luma[0] as f32, luma[1] as f32, luma[2] as f32, 0.0] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for u in [tile_origin[0], tile_origin[1], 0u32, 0u32] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

impl Stage for ExportEncoder {
    fn name(&self) -> &'static str {
        match self.depth {
            ExportBitDepth::Bit8 => "export-encode-8",
            ExportBitDepth::Bit10 => "export-encode-10",
            ExportBitDepth::Bit16 => "export-encode-16",
        }
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &INPUT_FORMATS
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        self.output_texture_format()
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        self.encode_at_frame(
            gpu,
            encoder,
            input,
            output,
            params.geometry.tile_origin,
            params.frame_seed,
        );
    }
}
