//! 显示编码：引擎交出的浮点纹理 → 抖动 → 8 位 BGRA 纹理，供读回后交给 GPUI。
//!
//! 这一步和读回都只属于桌面侧；iOS 直接把引擎纹理交给 MTKView，不经过这里。

use super::test_pattern::{OUTPUT_FORMAT as SOURCE_FORMAT, PatternOutput};

/// 输出纹理的声明格式。字节顺序其实是 BGRA，见 `display_encode.wgsl` 开头的说明。
pub const BGRA_STORAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const WORKGROUP: u32 = 16;

pub struct DisplayEncoder {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    target: Option<Target>,
}

struct Target {
    size: (u32, u32),
    source_generation: u64,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl DisplayEncoder {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("display_encode.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("display-encode"),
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
                        format: BGRA_STORAGE_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("display-encode"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("display-encode"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        debug_assert_eq!(SOURCE_FORMAT, wgpu::TextureFormat::Rgba16Float);
        Self {
            pipeline,
            layout,
            target: None,
        }
    }

    /// 编码 `source` 并返回 8 位 BGRA 纹理（尺寸与 `source` 相同）。
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &PatternOutput,
    ) -> &wgpu::Texture {
        let size = (source.texture.width(), source.texture.height());
        let stale = self.target.as_ref().is_none_or(|target| {
            target.size != size || target.source_generation != source.generation
        });
        if stale {
            self.target = Some(self.create_target(device, source, size));
        }
        let target = self.target.as_ref().expect("target was just created");

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("display-encode"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(WORKGROUP), size.1.div_ceil(WORKGROUP), 1);
        drop(pass);

        &target.texture
    }

    fn create_target(
        &self,
        device: &wgpu::Device,
        source: &PatternOutput,
        size: (u32, u32),
    ) -> Target {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("display-bgra8"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: BGRA_STORAGE_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("display-encode"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Target {
            size,
            source_generation: source.generation,
            texture,
            bind_group,
        }
    }
}
