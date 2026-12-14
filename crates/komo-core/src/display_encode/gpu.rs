//! 显示编码的 GPU 版本：WGSL 计算着色器，用调用方的 `wgpu::Device`，结果写进一张 8 位纹理。

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::reference::{DisplaySpace, DisplayTarget, INV_TRC_LUT_LEN};
use crate::pipeline::{Gpu, RenderParams, Stage};

/// 输出纹理的格式。通道顺序由 [`ChannelOrder`] 决定，A 恒为 255。
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// 支持的输入纹理格式：读 R、G、B（工作空间里的线性值），忽略 A。
pub const INPUT_FORMATS: [wgpu::TextureFormat; 2] = [
    wgpu::TextureFormat::Rgba16Float,
    wgpu::TextureFormat::Rgba32Float,
];

/// 着色器源码。测试会在后面接上 `probe.wgsl` 编译逐级对比用的入口。
pub(crate) const SHADER_SOURCE: &str = include_str!("display_encode.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(crate) const WORKGROUP_SIZE: u32 = 8;

/// 输出纹理里每个像素的字节顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelOrder {
    /// (R, G, B, 255)：导出、和其他程序交换数据。
    Rgba,
    /// (B, G, R, 255)：桌面预览读回后直接交给 GPUI 的 `RenderImage`。
    Bgra,
}

/// 显示编码管线。创建一次，每帧调用 [`DisplayEncoder::encode`]。
pub struct DisplayEncoder {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    /// 规格 3.0 矩阵 M_d + 3.0.1 亮度权重 + 图块偏移与编码模式。
    pub(crate) params: wgpu::Buffer,
    /// 规格 3.2（v5）自定义显示器 ICC 反 TRC 查找表（3 × 4096 f32）。
    pub(crate) inv_trc: wgpu::Buffer,
    target: DisplayTarget,
}

impl DisplayEncoder {
    /// 输出到预设显示色彩空间 `space`（规格第 2 节），按 `order` 的字节顺序写。
    pub fn new(device: &wgpu::Device, space: DisplaySpace, order: ChannelOrder) -> Self {
        Self::from_target(device, &DisplayTarget::Preset(space), order)
    }

    /// 输出到 `target`（预设显示空间或自定义显示器 Matrix-TRC ICC，v5），按 `order` 的字节顺序写。
    pub fn from_target(device: &wgpu::Device, target: &DisplayTarget, order: ChannelOrder) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("display-encode"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("display-encode"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        // rgba32float 不可过滤；着色器只用 textureLoad，两种输入格式都行。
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
                        format: OUTPUT_FORMAT,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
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
        let bgra = match order {
            ChannelOrder::Rgba => 0.0,
            ChannelOrder::Bgra => 1.0,
        };
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("display-encode"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("encode"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("BGRA", bgra)],
                ..Default::default()
            },
            cache: None,
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("display-encode-params"),
            contents: &params_bytes(target, [0, 0]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let inv_trc = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("display-encode-inv-trc"),
            contents: &inv_trc_bytes(target),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            pipeline,
            layout,
            params,
            inv_trc,
            target: target.clone(),
        }
    }

    /// 切换显示目标（如窗口移至另一台显示器，v5）。和当前相同时什么也不做。
    pub fn set_target(&mut self, queue: &wgpu::Queue, target: &DisplayTarget) {
        if *target == self.target {
            return;
        }
        queue.write_buffer(&self.params, 0, &params_bytes(target, [0, 0]));
        queue.write_buffer(&self.inv_trc, 0, &inv_trc_bytes(target));
        self.target = target.clone();
    }

    /// 创建时选的显示色彩空间（预设空间返回 `Some`，自定义 ICC 返回 `None`）。
    pub fn space(&self) -> Option<DisplaySpace> {
        match self.target {
            DisplayTarget::Preset(space) => Some(space),
            DisplayTarget::Icc(_) => None,
        }
    }

    /// 当前显示目标。
    pub fn target(&self) -> &DisplayTarget {
        &self.target
    }

    /// 新建一张可以作为 [`DisplayEncoder::encode`] 输出的纹理（也能拷贝出去和采样）。
    pub fn create_output(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("display-encode-output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    /// 把编码命令记进 `encoder`：读 `input`，写 `output`。两张纹理尺寸必须相同。
    ///
    /// 抖动噪声按输出纹理里的像素坐标取，所以 `output` 必须是整幅图（本版不支持图块偏移）。
    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        assert!(
            INPUT_FORMATS.contains(&input.format()),
            "显示编码不支持输入格式 {:?}",
            input.format()
        );
        assert_eq!(output.format(), OUTPUT_FORMAT, "输出纹理格式不对");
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

        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("display-encode"),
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
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.inv_trc.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("display-encode"),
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

    /// 带图块全局坐标偏移 `tile_origin` 的显示编码，使分块抖动噪声与整幅渲染逐位一致（静态照片 `frame_seed = 0`）。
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

    /// 带图块偏移与时域帧种子 `frame_seed` 的显示编码。
    pub fn encode_at_frame(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        tile_origin: [u32; 2],
        frame_seed: u32,
    ) {
        let mode = match self.target {
            DisplayTarget::Preset(_) => 0u32,
            DisplayTarget::Icc(_) => 1u32,
        };
        let origin = [tile_origin[0], tile_origin[1], mode, frame_seed];
        let bytes: Vec<u8> = origin.iter().flat_map(|u| u.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 64, &bytes);
        self.encode(gpu.device, encoder, input, output);
    }
}

/// 规格 3.0 矩阵 M_d + 3.0.1 亮度权重 + `tile_and_mode`（共 80 字节）。
fn params_bytes(target: &DisplayTarget, tile_origin: [u32; 2]) -> Vec<u8> {
    let mut bytes: Vec<u8> = target
        .matrix()
        .iter()
        .flat_map(|row| [row[0] as f32, row[1] as f32, row[2] as f32, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    let luma = target.luma();
    for v in [luma[0] as f32, luma[1] as f32, luma[2] as f32, 0.0] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let mode = match target {
        DisplayTarget::Preset(_) => 0u32,
        DisplayTarget::Icc(_) => 1u32,
    };
    for u in [tile_origin[0], tile_origin[1], mode, 0u32] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

/// 规格 3.2（v5）：反 TRC 查找表字节（3 × 4096 f32 = 48 KiB）。预设空间填零占位以支持动态切换目标。
fn inv_trc_bytes(target: &DisplayTarget) -> Vec<u8> {
    match target {
        DisplayTarget::Preset(_) => vec![0u8; 3 * INV_TRC_LUT_LEN * 4],
        DisplayTarget::Icc(profile) => profile
            .inv_trc()
            .iter()
            .flat_map(|ch| ch.iter().map(|&v| v as f32))
            .flat_map(f32::to_le_bytes)
            .collect(),
    }
}

/// 显示编码作为流水线的最后一个环节。
///
/// 它没有可调参数，不读编辑状态；显示色彩空间和字节顺序在创建时定（[`DisplaySpace`]、[`ChannelOrder`]）。
/// 抖动噪声按 `params.geometry.tile_origin + 局部像素坐标` 取，整幅与分块渲染逐位一致。
impl Stage for DisplayEncoder {
    fn name(&self) -> &'static str {
        "display-encode"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &INPUT_FORMATS
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        OUTPUT_FORMAT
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
