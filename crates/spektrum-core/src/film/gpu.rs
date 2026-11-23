//! 胶片环节的 GPU 版本：WGSL 计算着色器，用调用方的 `wgpu::Device`，结果写进一张 `rgba32float`。
//!
//! 换胶片、相纸时在 CPU 上按 f64 建表（[`FilmModel::build`]），存成 f32 上传；拖曝光、印放参数时
//! 只写参数缓冲（第 1.4、13.2 节）。

use std::borrow::Cow;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use super::library::FilmLibrary;
use super::model::{DYE_CURVE_POINTS, DyeCurve, FilmModel, Lut3, MIDDLE_GRAY};
use super::reference::{self, EXPOSURE_LIMIT, FILTER_LIMIT, FilmParams};
use crate::edit::EditState;
use crate::pipeline::{Gpu, RenderParams, Size, Stage};

/// 输入和输出纹理的格式：工作空间的线性 RGB；输入的 A 不读，输出的 A 恒为 1（D-21）。
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 着色器源码。
pub(super) const SHADER_SOURCE: &str = include_str!("film.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(super) const WORKGROUP_SIZE: u32 = 8;

/// 参数缓冲的大小：WGSL 的 `Params`，10 个 vec4。
const PARAMS_SIZE: u64 = 10 * 16;

impl FilmParams {
    /// 编辑状态里胶片环节读的那几项（第 1.2 节）。
    pub fn from_state(state: &EditState) -> Self {
        Self {
            exposure: state.film.exposure,
            print_exposure: state.print.exposure,
            filters: [state.print.cyan, state.print.magenta, state.print.yellow],
        }
    }
}

/// 一个模型的五张表，存成 f32 的 vec4。
pub(super) struct TableBuffers {
    pub exposure: wgpu::Buffer,
    pub negative_curve: wgpu::Buffer,
    pub print: wgpu::Buffer,
    pub paper_curve: wgpu::Buffer,
    pub scan: wgpu::Buffer,
}

fn vec4_bytes(nodes: &[[f64; 3]]) -> Vec<u8> {
    nodes
        .iter()
        .flat_map(|n| [n[0] as f32, n[1] as f32, n[2] as f32, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect()
}

impl TableBuffers {
    pub fn new(device: &wgpu::Device, model: &FilmModel) -> Self {
        let buffer = |label: &str, nodes: &[[f64; 3]]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &vec4_bytes(nodes),
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        Self {
            exposure: buffer("film-exposure-table", &model.exposure),
            negative_curve: buffer("film-negative-curve", &model.negative_curve.values),
            print: buffer("film-print-table", &model.print.nodes),
            paper_curve: buffer("film-paper-curve", &model.paper_curve.values),
            scan: buffer("film-scan-table", &model.scan.nodes),
        }
    }
}

fn curve_params(curve: &DyeCurve) -> [f64; 2] {
    let [x0, x1] = curve.range;
    [x0, (DYE_CURVE_POINTS - 1) as f64 / (x1 - x0)]
}

fn lut_params(lut: &Lut3) -> ([f64; 4], [f64; 4]) {
    let last = (lut.size - 1) as f64;
    let mut lo = [0.0; 4];
    let mut scale = [0.0; 4];
    for axis in 0..3 {
        let [a, b] = lut.range[axis];
        lo[axis] = a;
        scale[axis] = last / (b - a);
    }
    (lo, scale)
}

/// WGSL `Params` 的字节：由 f64 的模型和参数算好，每个数四舍五入成 f32 一次。
/// 参数超出有效范围时 panic（第 1.5、13.2 节）。
pub(super) fn params_bytes(model: &FilmModel, params: &FilmParams) -> Vec<u8> {
    for (name, value, limit) in [
        ("负片曝光", params.exposure, EXPOSURE_LIMIT),
        ("印放曝光", params.print_exposure, EXPOSURE_LIMIT),
        ("青滤色", params.filters[0], FILTER_LIMIT),
        ("品滤色", params.filters[1], FILTER_LIMIT),
        ("黄滤色", params.filters[2], FILTER_LIMIT),
    ] {
        assert!(
            value.is_finite() && value.abs() <= limit,
            "{name} {value} 超出范围 ±{limit}"
        );
    }
    let negative = curve_params(&model.negative_curve);
    let paper = curve_params(&model.paper_curve);
    let offsets = reference::print_offsets(model, params);
    let (print_lo, print_scale) = lut_params(&model.print);
    let (scan_lo, scan_scale) = lut_params(&model.scan);
    let rows: [[f64; 4]; 3] = std::array::from_fn(|k| {
        let m = model.xyz_to_rgb[k];
        let w = model.white_rgb[k];
        [m[0] / w, m[1] / w, m[2] / w, 0.0]
    });
    let words: [[f64; 4]; 10] = [
        [
            params.exposure.exp2(),
            model.log_h_ref - MIDDLE_GRAY.log10(),
            0.0,
            0.0,
        ],
        [negative[0], negative[1], paper[0], paper[1]],
        [offsets[0], offsets[1], offsets[2], 0.0],
        print_lo,
        print_scale,
        scan_lo,
        scan_scale,
        rows[0],
        rows[1],
        rows[2],
    ];
    words
        .iter()
        .flatten()
        .flat_map(|&v| (v as f32).to_le_bytes())
        .collect()
}

/// 已经建好、传上 GPU 的一对。
struct Loaded {
    model: Arc<FilmModel>,
    tables: TableBuffers,
}

/// 胶片环节。外壳把胶片包交给它（[`FilmLibrary`]），每次渲染从编辑状态取胶片、相纸和参数。
pub struct FilmStage {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    library: Arc<FilmLibrary>,
    loaded: Option<Loaded>,
}

/// 绑定组布局：0 输入纹理，1 输出纹理，2 参数，3–7 五张表（只读存储缓冲）；`probe` 时再加
/// 8（逐级对比测试读回中间结果的存储缓冲）。
pub(super) fn bind_group_layout(device: &wgpu::Device, probe: bool) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: compute,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let mut entries = vec![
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
        storage(3),
        storage(4),
        storage(5),
        storage(6),
        storage(7),
    ];
    if probe {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("film"),
        entries: &entries,
    })
}

/// 表的绑定（3–7）。
pub(super) fn table_entries(tables: &TableBuffers) -> [wgpu::BindGroupEntry<'_>; 5] {
    [
        (3, &tables.exposure),
        (4, &tables.negative_curve),
        (5, &tables.print),
        (6, &tables.paper_curve),
        (7, &tables.scan),
    ]
    .map(|(binding, buffer)| wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    })
}

impl FilmStage {
    pub fn new(device: &wgpu::Device, library: Arc<FilmLibrary>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let layout = bind_group_layout(device, false);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("film"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("film"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-params"),
            size: PARAMS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            params,
            library,
            loaded: None,
        }
    }

    /// 新建一张可以作为输出的纹理（也能拷贝出去和采样）。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("film-output"),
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

    /// 现在用的模型（还没渲染过时是 `None`）。
    pub fn model(&self) -> Option<&Arc<FilmModel>> {
        self.loaded.as_ref().map(|loaded| &loaded.model)
    }

    /// 换成 `negative`、`paper` 这一对（编号按库查，找不到的用默认的）；已经是这一对时什么也不做。
    /// 建表出错时（数据有问题）退回默认的一对；默认的一对也建不了时 panic。
    pub fn load(&mut self, device: &wgpu::Device, negative: &str, paper: &str) {
        let resolved = self.library.resolve(negative, paper);
        let current = self.loaded.as_ref().is_some_and(|loaded| {
            loaded.model.negative == resolved.negative.id && loaded.model.paper == resolved.paper.id
        });
        if current {
            return;
        }
        let model = match FilmModel::build(&resolved.negative, &resolved.paper) {
            Ok(model) => model,
            Err(_) => {
                let fallback = self.library.resolve("", "");
                FilmModel::build(&fallback.negative, &fallback.paper)
                    .expect("默认的胶片和相纸建表失败")
            }
        };
        let tables = TableBuffers::new(device, &model);
        self.loaded = Some(Loaded {
            model: Arc::new(model),
            tables,
        });
    }

    /// 把命令记进 `encoder`：读 `input`，走 L1–L5，写进 `output`。两张纹理尺寸必须相同。
    ///
    /// 胶片、相纸按 `state` 换（换的时候在 CPU 上建表）；参数用 `queue.write_buffer` 写，在调用方提交时
    /// 才生效，所以同一个实例在一次提交里只能记录一次。参数超出有效范围时 panic。
    pub fn apply(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        assert_eq!(input.format(), FORMAT, "胶片环节只接受 {FORMAT:?} 输入");
        assert_eq!(output.format(), FORMAT, "输出纹理格式不对");
        assert_eq!(
            (input.width(), input.height()),
            (output.width(), output.height()),
            "输入和输出尺寸不同"
        );
        self.load(gpu.device, &state.film.stock, &state.print.paper);
        let loaded = self.loaded.as_ref().expect("刚刚建好");
        gpu.queue.write_buffer(
            &self.params,
            0,
            &params_bytes(&loaded.model, &FilmParams::from_state(state)),
        );
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let mut entries = vec![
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
        ];
        entries.extend(table_entries(&loaded.tables));
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film"),
            layout: &self.layout,
            entries: &entries,
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("film"),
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

    /// 测试用：现在这一对的表（[`FilmStage::load`] 之后）。
    #[cfg(test)]
    pub(super) fn tables(&self) -> Option<&TableBuffers> {
        self.loaded.as_ref().map(|loaded| &loaded.tables)
    }

    /// 测试用：参数缓冲（[`FilmStage::apply`] 写过之后）。
    #[cfg(test)]
    pub(super) fn params_buffer(&self) -> &wgpu::Buffer {
        &self.params
    }
}

/// 胶片环节作为流水线的环节：从编辑状态的 `[film]`、`[print]` 取参数。
impl Stage for FilmStage {
    fn name(&self) -> &'static str {
        "film"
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
        self.apply(gpu, encoder, params.state, input, output);
    }
}
