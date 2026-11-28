//! 全屏三角形零拷贝 Blit Render Pass（D-42）：把 `DisplayEncoder` 输出的 `Rgba8Unorm` 纹理直接
//! 采样绘制到 WebGPU `Surface` 上，无需整帧 CPU 读回。
//!
//! 支持：
//! - 整幅居中装裱（任意画幅比例在画布中保持中性灰暗房衬底）；
//! - 100% 局部视口（`Scheduler::render_region` + `RenderGeometry::source_rect` 硬件裁切与等比例缩放，
//!   完整承接 D-40 补充一的 100% 拖动降分辨率与松手补全零抖动对齐）。

/// 全屏三角形 Blit WGSL（零顶点缓冲，支持 `src_uv` 源纹理子矩形与 `dst_rect` 画布目标矩形）。
pub const BLIT_WGSL: &str = r#"
struct BlitParams {
    // 源纹理采样窗口：[u0, v0, u_span, v_span]
    src_uv: vec4<f32>,
    // 画布目标窗口（归一化 0..1）：[x0, y0, x_span, y_span]
    dst_rect: vec4<f32>,
    // 画面外暗房衬底色（默认 18% 中性灰）
    clear_color: vec4<f32>,
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = 1.0 - f32((idx & 2u) << 1u);
    return VsOut(vec4<f32>(x, y, 0.0, 1.0), vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5));
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<uniform> params: BlitParams;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let local = (in.uv - params.dst_rect.xy) / max(params.dst_rect.zw, vec2<f32>(1e-6, 1e-6));
    let sample_uv = params.src_uv.xy + clamp(local, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0)) * params.src_uv.zw;
    let color = textureSample(src_tex, src_samp, sample_uv);
    let inside = local.x >= 0.0 && local.x <= 1.0 && local.y >= 0.0 && local.y <= 1.0;
    return select(params.clear_color, color, inside);
}
"#;

/// Blit 绘制参数（源纹理 UV 窗口、画布归一化目标窗口与背景色）。
#[derive(Clone, Copy, Debug)]
pub struct BlitRect {
    pub src_uv: [f32; 4],
    pub dst_rect: [f32; 4],
    pub clear_color: [f32; 4],
}

impl BlitRect {
    /// 默认暗房 18% 中性灰衬底（sRGB 0.18 视觉中灰，无色偏）。
    pub const STAGE_GRAY: [f32; 4] = [0.18, 0.18, 0.18, 1.0];

    pub fn full_canvas() -> Self {
        Self {
            src_uv: [0.0, 0.0, 1.0, 1.0],
            dst_rect: [0.0, 0.0, 1.0, 1.0],
            clear_color: Self::STAGE_GRAY,
        }
    }

    /// 按画幅比例居中装裱进画布。
    pub fn fit_centered(photo_w: u32, photo_h: u32, canvas_w: u32, canvas_h: u32) -> Self {
        let pw = (photo_w.max(1)) as f64;
        let ph = (photo_h.max(1)) as f64;
        let cw = (canvas_w.max(1)) as f64;
        let ch = (canvas_h.max(1)) as f64;
        let scale = (cw / pw).min(ch / ph);
        let dw = (pw * scale / cw) as f32;
        let dh = (ph * scale / ch) as f32;
        Self {
            src_uv: [0.0, 0.0, 1.0, 1.0],
            dst_rect: [(1.0 - dw) * 0.5, (1.0 - dh) * 0.5, dw, dh],
            clear_color: Self::STAGE_GRAY,
        }
    }

    fn to_bytes(self) -> [u8; 48] {
        let mut out = [0u8; 48];
        let vals = [
            self.src_uv[0],
            self.src_uv[1],
            self.src_uv[2],
            self.src_uv[3],
            self.dst_rect[0],
            self.dst_rect[1],
            self.dst_rect[2],
            self.dst_rect[3],
            self.clear_color[0],
            self.clear_color[1],
            self.clear_color[2],
            self.clear_color[3],
        ];
        for (i, v) in vals.into_iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// 零拷贝全屏 Blit 管线，按当前 `Surface` 格式创建。
pub struct BlitPass {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params_buffer: wgpu::Buffer,
    format: wgpu::TextureFormat,
}

impl BlitPass {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spektrum-web-blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spektrum-web-blit-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
            label: Some("spektrum-web-blit-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spektrum-web-blit-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("spektrum-web-blit-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spektrum-web-blit-params"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bind_group_layout,
            sampler,
            params_buffer,
            format: target_format,
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// 把 `source`（`DisplayEncoder` 输出纹理）按 `rect` 绘制到 `target`（`Surface` 当前帧视图）。
    pub fn record_rect(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::TextureView,
        rect: BlitRect,
    ) {
        queue.write_buffer(&self.params_buffer, 0, &rect.to_bytes());
        let src_view = source.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spektrum-web-blit-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params_buffer.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("spektrum-web-blit-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(rect.clear_color[0]),
                        g: f64::from(rect.clear_color[1]),
                        b: f64::from(rect.clear_color[2]),
                        a: f64::from(rect.clear_color[3]),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// 便捷入口：将 `source` 满铺绘制到 `target`。
    pub fn record(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::TextureView,
    ) {
        self.record_rect(
            device,
            queue,
            encoder,
            source,
            target,
            BlitRect::full_canvas(),
        );
    }
}
