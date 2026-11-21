//! 合成测试图：胶片引擎的替身。
//!
//! 引擎将来也是这个形状：用调用方给的设备，把一帧画进自己持有的 wgpu 纹理并交出来。
//! 输出纹理是 `Rgba16Float`，内容是已按 sRGB 曲线编码的显示值，范围 `[0, 1]`。

/// 输出纹理格式。桌面侧的抖动输出读它，iOS 将来直接交给 MTKView。
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const WORKGROUP: u32 = 16;

/// 输出纹理。`generation` 在纹理重建时加一，下游据此判断要不要重建绑定组。
pub struct PatternOutput {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub generation: u64,
}

pub struct TestPattern {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    target: Option<Target>,
    generation: u64,
}

struct Target {
    size: (u32, u32),
    output: PatternOutput,
    bind_group: wgpu::BindGroup,
}

impl TestPattern {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("test_pattern.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("test-pattern"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: OUTPUT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("test-pattern"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("test-pattern"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-pattern-params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            params,
            target: None,
            generation: 0,
        }
    }

    /// 把参数为 `t` 的一帧画进 `size` 大小的输出纹理，返回这张纹理。
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        t: f32,
    ) -> &PatternOutput {
        if self.target.as_ref().map(|target| target.size) != Some(size) {
            self.generation += 1;
            self.target = Some(self.create_target(device, size));
        }
        let target = self.target.as_ref().expect("target was just created");

        let mut params = [0u8; 16];
        params[0..4].copy_from_slice(&size.0.to_le_bytes());
        params[4..8].copy_from_slice(&size.1.to_le_bytes());
        params[8..12].copy_from_slice(&t.to_le_bytes());
        queue.write_buffer(&self.params, 0, &params);

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("test-pattern"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &target.bind_group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(WORKGROUP), size.1.div_ceil(WORKGROUP), 1);
        drop(pass);

        &target.output
    }

    fn create_target(&self, device: &wgpu::Device, size: (u32, u32)) -> Target {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-pattern-output"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test-pattern"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Target {
            size,
            output: PatternOutput {
                texture,
                view,
                generation: self.generation,
            },
            bind_group,
        }
    }
}
