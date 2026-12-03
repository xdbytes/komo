//! 输入转换的 GPU 版本：WGSL 计算着色器，用调用方的 `wgpu::Device`，结果写进一张 f32 纹理。

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::color_space::SourceColorSpace;
use super::reference;
use crate::pipeline::{Gpu, RenderParams, Size, Stage};

/// 16 位输入纹理的格式：R、G、B 是 16 位码值，A 不读（规格第 2 节）。
pub const INPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

/// 8 位输入纹理的格式（v4，IN-03）：R、G、B 是 8 位码值，A 不读（规格第 2 节）。
pub const INPUT_FORMAT_8: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Uint;

/// 16 位半精度线性浮点输入纹理的格式（v5，D-24，适配 iOS Core Image `RGBAh` 输出）。
pub const INPUT_FORMAT_F16: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// 32 位单精度线性浮点输入纹理的格式（v5，D-24）。
pub const INPUT_FORMAT_F32: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 输入转换接受的全部输入纹理格式。
pub const INPUT_FORMATS: [wgpu::TextureFormat; 4] = [
    INPUT_FORMAT,
    INPUT_FORMAT_8,
    INPUT_FORMAT_F16,
    INPUT_FORMAT_F32,
];

/// 输出纹理的格式：工作空间里的线性 RGB，A 恒为 1（规格第 2 节）。
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 整数输入着色器源码。测试会在后面接上 `probe.wgsl` 编译逐级对比用的入口。
pub(crate) const SHADER_SOURCE: &str = include_str!("input_transform.wgsl");

/// 线性浮点输入着色器源码（v5）。
pub(crate) const FLOAT_SHADER_SOURCE: &str = include_str!("input_transform_float.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(crate) const WORKGROUP_SIZE: u32 = 8;

/// 规格 3.1 的 16 位表：每个通道 65536 项。
const TABLE_LEN_16: usize = 1 << 16;
/// 规格 3.1（v4）的 8 位表：每个通道 256 项。
const TABLE_LEN_8: usize = 1 << 8;

/// 输入转换。创建时给出原图的色彩空间说明，换照片时用 [`InputTransform::set_color_space`]。
///
/// 它不读编辑状态：输出只取决于原图、色彩空间说明和渲染尺寸，所以渲染调度
/// （[`crate::schedule::Scheduler`]）单独调用它，按渲染尺寸缓存输出（规格第 2 节）。
pub struct InputTransform {
    pipeline_16: wgpu::ComputePipeline,
    pipeline_8: wgpu::ComputePipeline,
    pipeline_float: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    layout_float: wgpu::BindGroupLayout,
    /// 光晕源统计（规格 3.4，v7）：16 位、8 位、浮点各一条，绑定比 `transform` 多一张低组输出（4）。
    stats_16: wgpu::ComputePipeline,
    stats_8: wgpu::ComputePipeline,
    stats_float: wgpu::ComputePipeline,
    stats_layout: wgpu::BindGroupLayout,
    stats_layout_float: wgpu::BindGroupLayout,
    /// 规格 3.1 的表：前 3 × 65536 个 f32 为 16 位表，后 3 × 256 个 f32 为 8 位表。
    pub(crate) table: wgpu::Buffer,
    /// 规格 3.3 的矩阵，3 个 vec4（第一行第 4 个分量是“A 通道是分母”），后跟图块区域。
    pub(crate) params: wgpu::Buffer,
    color_space: SourceColorSpace,
}

impl InputTransform {
    pub fn new(device: &wgpu::Device, color_space: &SourceColorSpace) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("input-transform"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let module_float = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("input-transform-float"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(FLOAT_SHADER_SOURCE)),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("input-transform"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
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
                        format: OUTPUT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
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
        let layout_float = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("input-transform-float"),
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
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: OUTPUT_FORMAT,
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
            label: Some("input-transform"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline_layout_float =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("input-transform-float"),
                bind_group_layouts: &[Some(&layout_float)],
                immediate_size: 0,
            });
        let pipeline_16 = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("input-transform-16"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("transform"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("IS_8BIT", 0.0)],
                ..Default::default()
            },
            cache: None,
        });
        let pipeline_8 = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("input-transform-8"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("transform"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("IS_8BIT", 1.0)],
                ..Default::default()
            },
            cache: None,
        });
        let pipeline_float = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("input-transform-float"),
            layout: Some(&pipeline_layout_float),
            module: &module_float,
            entry_point: Some("transform"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        // 光晕源统计（规格 3.4）：同样的绑定，再加一张低组的输出（4）。
        let lo_entry = wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: compute,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: OUTPUT_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let stats_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("input-transform-halation-stats"),
            entries: &[
                integer_source_entry(compute),
                output_entry(compute, 1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                uniform_entry(compute, 3),
                lo_entry,
            ],
        });
        let stats_layout_float =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("input-transform-float-halation-stats"),
                entries: &[
                    float_source_entry(compute),
                    output_entry(compute, 1),
                    uniform_entry(compute, 2),
                    lo_entry,
                ],
            });
        let stats_pipeline =
            |label, module, layout: &wgpu::BindGroupLayout, constants: &[(&str, f64)]| {
                let pipeline_layout =
                    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some(label),
                        bind_group_layouts: &[Some(layout)],
                        immediate_size: 0,
                    });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    module,
                    entry_point: Some("halation_stats"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        // 核对过：64 个线程在每个屏障前先写满 4 个共享数组的第 lane 项再读
                        // （不变量写在两个 WGSL 的共享数组声明处）。原生端关掉 naga 的单线程清零；
                        // 浏览器强制清零，Web 端不受影响（2026-12-03 引擎性能审计第 3 条）。
                        zero_initialize_workgroup_memory: false,
                    },
                    cache: None,
                })
            };
        let stats_16 = stats_pipeline(
            "input-transform-halation-stats-16",
            &module,
            &stats_layout,
            &[("IS_8BIT", 0.0)],
        );
        let stats_8 = stats_pipeline(
            "input-transform-halation-stats-8",
            &module,
            &stats_layout,
            &[("IS_8BIT", 1.0)],
        );
        let stats_float = stats_pipeline(
            "input-transform-float-halation-stats",
            &module_float,
            &stats_layout_float,
            &[],
        );
        let table = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("input-transform-table"),
            contents: &f32_bytes(&linear_table(color_space)),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("input-transform-params"),
            contents: &params_bytes(color_space, [0, 0], Size::new(0, 0)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            pipeline_16,
            pipeline_8,
            pipeline_float,
            layout,
            layout_float,
            stats_16,
            stats_8,
            stats_float,
            stats_layout,
            stats_layout_float,
            table,
            params,
            color_space: color_space.clone(),
        }
    }

    /// 换成另一张照片的色彩空间说明。和现在的相同时什么也不做。
    ///
    /// 新的表和矩阵用 `queue.write_buffer` 写，在调用方下一次提交时生效；
    /// 仅矩阵变化（例如原图对比调整曝光倍率）时跳过线性化查表的重复上传。
    pub fn set_color_space(&mut self, queue: &wgpu::Queue, color_space: &SourceColorSpace) {
        if *color_space == self.color_space {
            return;
        }
        if color_space.curves() != self.color_space.curves() {
            queue.write_buffer(&self.table, 0, &f32_bytes(&linear_table(color_space)));
        }
        queue.write_buffer(
            &self.params,
            0,
            &params_bytes(color_space, [0, 0], Size::new(0, 0)),
        );
        self.color_space = color_space.clone();
    }

    /// 现在用的色彩空间说明。
    pub fn color_space(&self) -> &SourceColorSpace {
        &self.color_space
    }

    /// 新建一张可以作为 [`InputTransform::transform`] 输出的纹理（也能拷贝出去和采样）。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("input-transform-output"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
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

    /// 把命令记进 `encoder`：读原图 `input`，按 `output` 的尺寸缩小，写进 `output`。
    /// `output` 每个方向都不能比 `input` 大（规格第 2 节）。
    pub fn transform(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let (pipeline, is_float) = match input.format() {
            INPUT_FORMAT => (&self.pipeline_16, false),
            INPUT_FORMAT_8 => (&self.pipeline_8, false),
            INPUT_FORMAT_F16 | INPUT_FORMAT_F32 => {
                assert!(
                    self.color_space.is_linear(),
                    "线性浮点输入（{:?}）要求色彩空间三条传递曲线均为 Curve::Identity",
                    input.format()
                );
                (&self.pipeline_float, true)
            }
            other => panic!("输入转换只接受 {INPUT_FORMATS:?}，实际是 {other:?}"),
        };
        assert_eq!(output.format(), OUTPUT_FORMAT, "输出纹理格式不对");
        assert!(
            output
                .usage()
                .contains(wgpu::TextureUsages::STORAGE_BINDING),
            "输出纹理要有 STORAGE_BINDING 用途"
        );
        assert!(
            output.width() <= input.width() && output.height() <= input.height(),
            "输出 {}×{} 不能比原图 {}×{} 大",
            output.width(),
            output.height(),
            input.width(),
            input.height()
        );

        let bind_group = if is_float {
            self.bind_group_float(device, input, output)
        } else {
            self.bind_group(device, input, output)
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("input-transform"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            output.width().div_ceil(WORKGROUP_SIZE),
            output.height().div_ceil(WORKGROUP_SIZE),
            1,
        );
    }

    /// 把命令记进 `encoder`：在整幅目标尺寸 `full_size` 中只渲染左上角为 `tile_origin`、尺寸为 `output`
    /// 的局部区域（面积平均坐标与整幅渲染逐位一致，供分块渲染与 100% 视口预览使用）。
    pub fn transform_region(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        full_size: Size,
        tile_origin: [u32; 2],
    ) {
        assert!(
            INPUT_FORMATS.contains(&input.format()),
            "输入转换只接受 {INPUT_FORMATS:?}，实际是 {:?}",
            input.format()
        );
        assert_eq!(output.format(), OUTPUT_FORMAT, "输出纹理格式不对");
        assert!(
            full_size.width <= input.width() && full_size.height <= input.height(),
            "目标尺寸 {}×{} 不能比原图 {}×{} 大",
            full_size.width,
            full_size.height,
            input.width(),
            input.height()
        );
        assert!(
            tile_origin[0] + output.width() <= full_size.width
                && tile_origin[1] + output.height() <= full_size.height,
            "图块 ({}, {})+{}×{} 超出整幅尺寸 {}×{}",
            tile_origin[0],
            tile_origin[1],
            output.width(),
            output.height(),
            full_size.width,
            full_size.height
        );
        let region = [
            tile_origin[0],
            tile_origin[1],
            full_size.width,
            full_size.height,
        ];
        let region_bytes: Vec<u8> = region.iter().flat_map(|u| u.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 48, &region_bytes);
        self.transform(gpu.device, encoder, input, output);
    }

    /// 新建一张光晕源统计的输出纹理（规格 3.4，`rgba32float`，光晕网格那么大）。
    pub fn create_stats_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("input-transform-halation-stats"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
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

    /// 规格 3.4（v7）：把光晕源统计的命令记进 `encoder`：读整张原图 `input`，按 `hi` 的尺寸（光晕网格）分格，
    /// 高组 (x̄_hi, f_hi) 写进 `hi`，低组 (x̄_lo, 0) 写进 `lo`。两张都由 [`Self::create_stats_output`] 建，
    /// 尺寸相同，每个方向都不比原图大。不读图块区域参数。
    pub fn halation_stats(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        hi: &wgpu::Texture,
        lo: &wgpu::Texture,
    ) {
        let (pipeline, is_float) = match input.format() {
            INPUT_FORMAT => (&self.stats_16, false),
            INPUT_FORMAT_8 => (&self.stats_8, false),
            INPUT_FORMAT_F16 | INPUT_FORMAT_F32 => {
                assert!(
                    self.color_space.is_linear(),
                    "线性浮点输入（{:?}）要求色彩空间三条传递曲线均为 Curve::Identity",
                    input.format()
                );
                (&self.stats_float, true)
            }
            other => panic!("输入转换只接受 {INPUT_FORMATS:?}，实际是 {other:?}"),
        };
        for out in [hi, lo] {
            assert_eq!(out.format(), OUTPUT_FORMAT, "光晕源统计的输出纹理格式不对");
        }
        assert_eq!(
            (hi.width(), hi.height()),
            (lo.width(), lo.height()),
            "两张光晕源统计的尺寸不同"
        );
        assert!(
            hi.width() <= input.width() && hi.height() <= input.height(),
            "光晕网格 {}×{} 不能比原图 {}×{} 大",
            hi.width(),
            hi.height(),
            input.width(),
            input.height()
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let (input_view, hi_view, lo_view) = (view(input), view(hi), view(lo));
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let mut entries = vec![texture(0, &input_view), texture(1, &hi_view)];
        if is_float {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: self.params.as_entire_binding(),
            });
        } else {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: self.table.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: self.params.as_entire_binding(),
            });
        }
        entries.push(texture(4, &lo_view));
        let layout = if is_float {
            &self.stats_layout_float
        } else {
            &self.stats_layout
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("input-transform-halation-stats"),
            layout,
            entries: &entries,
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("input-transform-halation-stats"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(hi.width(), hi.height(), 1);
    }

    /// 将区域参数重置为整幅模式（调用 [`Self::transform_region`] 后若要再调用 [`Self::transform`] 时用）。
    pub fn reset_region(&self, queue: &wgpu::Queue) {
        queue.write_buffer(&self.params, 48, &[0u8; 16]);
    }

    fn bind_group(
        &self,
        device: &wgpu::Device,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("input-transform"),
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
                    resource: self.table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.params.as_entire_binding(),
                },
            ],
        })
    }

    fn bind_group_float(
        &self,
        device: &wgpu::Device,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("input-transform-float"),
            layout: &self.layout_float,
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
        })
    }
}

fn integer_source_entry(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn float_source_entry(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn output_entry(visibility: wgpu::ShaderStages, binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: OUTPUT_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn uniform_entry(visibility: wgpu::ShaderStages, binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// 规格 3.1：GPU 用的表，前段为 16 位表（R、G、B 各 65536 项），后段为 8 位表（各 256 项），
/// 均由参考实现的 f64 值四舍五入成 f32。
pub(crate) fn linear_table(color_space: &SourceColorSpace) -> Vec<f32> {
    let mut table = Vec::with_capacity(3 * (TABLE_LEN_16 + TABLE_LEN_8));
    for curve in color_space.curves() {
        table.extend(
            reference::linearize_all(curve)
                .into_iter()
                .map(|v| v as f32),
        );
    }
    for curve in color_space.curves() {
        table.extend(
            reference::linearize_all_8(curve)
                .into_iter()
                .map(|v| v as f32),
        );
    }
    debug_assert_eq!(table.len(), 3 * (TABLE_LEN_16 + TABLE_LEN_8));
    table
}

/// 规格 3.3：矩阵 M 四舍五入成 f32，按行存，每行补一个 0 凑成 vec4；第一行补的那个数是“A 通道是分母”
/// （规格 3.1，相机说明是 1）。
pub(crate) fn matrix_rows(color_space: &SourceColorSpace) -> Vec<f32> {
    let mut rows: Vec<f32> = color_space
        .to_working_space_matrix()
        .iter()
        .flat_map(|row| [row[0] as f32, row[1] as f32, row[2] as f32, 0.0])
        .collect();
    if color_space.alpha_is_denominator() {
        rows[3] = 1.0;
    }
    rows
}

fn params_bytes(color_space: &SourceColorSpace, tile_origin: [u32; 2], full_size: Size) -> Vec<u8> {
    let mut bytes = f32_bytes(&matrix_rows(color_space));
    for u in [
        tile_origin[0],
        tile_origin[1],
        full_size.width,
        full_size.height,
    ] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// 输入转换作为流水线的第一个环节。不读编辑状态。
impl Stage for InputTransform {
    fn name(&self) -> &'static str {
        "input-transform"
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
        let geometry = params.geometry;
        assert_eq!(
            (input.width(), input.height()),
            (geometry.source.width, geometry.source.height),
            "原图纹理和 RenderGeometry::source 尺寸不同"
        );
        self.transform(gpu.device, encoder, input, output);
    }
}
