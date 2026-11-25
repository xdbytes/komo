//! 胶片环节的 GPU 版本：按 D-21 拆分为 [`NegativeStage`]（L1–L2，含 M4 空间效果与物理颗粒，
//! 输出 `rgba32float` 负片染料量 `c`）与 [`PrintStage`]（L3–L5，输出 `rgba32float` 工作空间线性 RGB）。
//!
//! 换胶片、相纸时在 CPU 上按 f64 建表，存成 f32 上传；拖曝光、印放参数时只写参数缓冲。
//! [`NegativeStage`] 声明 `[film]` 为缓存键，拖动印放参数时渲染调度跳过它直接跑 [`PrintStage`]。

use std::borrow::Cow;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use super::library::FilmLibrary;
use super::model::{
    DYE_CURVE_POINTS, DyeCurve, FilmModel, GRANULARITY_POINTS, Lut3, MIDDLE_GRAY, NegativeModel,
};
use super::reference::{self, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT, FilmParams};
use super::spatial::{self, HALATION_GAUSSIANS, Kernel1D, MAX_KERNEL_RADIUS};
use crate::edit::EditState;
use crate::pipeline::{Gpu, RenderParams, Size, Stage, StageCacheKey};

/// 负片环节的输入和输出纹理格式：工作空间线性 RGB → 负片染料量 `c`（D-21）。
pub const NEGATIVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// 印放环节的输出纹理格式：工作空间线性 RGB，`rgba32float`（Metal 上 `rgba16float` 写入按截断舍入，会引入 0.33 10 位码值 / 2.4% 8 位抖动翻边误差，保持 `rgba32float` 以守住 QA-02 与金样图精度）。
pub const PRINT_OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 通用空间算子着色器源码。
pub(super) const SPATIAL_SHADER_SOURCE: &str = include_str!("spatial.wgsl");
/// 负片着色器源码。
pub(super) const NEGATIVE_SHADER_SOURCE: &str = include_str!("negative.wgsl");
/// 印放着色器源码。
pub(super) const PRINT_SHADER_SOURCE: &str = include_str!("print.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(super) const WORKGROUP_SIZE: u32 = 8;

/// `NegativeParams` 的大小：11 个 vec4（176 字节）。
const NEGATIVE_PARAMS_SIZE: u64 = 11 * 16;
/// `ConvolveParams` 的大小：1 个 vec4<u32> + 65 个 vec4<f32>（1056 字节）。
const CONVOLVE_PARAMS_SIZE: u64 = (1 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `HalationParams` 的大小：2 个 vec4 + 65 个 vec4<f32>（1072 字节）。
const HALATION_PARAMS_SIZE: u64 = (2 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `PrintParams` 的大小：9 个 vec4（144 字节）。
const PRINT_PARAMS_SIZE: u64 = 9 * 16;

impl FilmParams {
    /// 编辑状态里胶片环节读的那几项（第 1.2、19 节）。
    pub fn from_state(state: &EditState) -> Self {
        Self {
            exposure: state.film.exposure,
            halation: state.film.halation,
            dir: state.film.dir,
            grain: state.film.grain,
            print_exposure: state.print.exposure,
            filters: [state.print.cyan, state.print.magenta, state.print.yellow],
        }
    }
}

fn vec4_bytes(nodes: &[[f64; 3]]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(nodes.len() * 16);
    for n in nodes {
        for v in [n[0] as f32, n[1] as f32, n[2] as f32, 0.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    bytes
}

fn storage_buffer(device: &wgpu::Device, label: &str, nodes: &[[f64; 3]]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: &vec4_bytes(nodes),
        usage: wgpu::BufferUsages::STORAGE,
    })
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

fn create_texture(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    size: Size,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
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

fn convolve_params_bytes(kernels: &[Kernel1D; 3]) -> Vec<u8> {
    debug_assert!(kernels.iter().all(|k| k.step == 1), "通用卷积逐个像素取样");
    let r0 = kernels[0].radius as u32;
    let r1 = kernels[1].radius as u32;
    let r2 = kernels[2].radius as u32;
    let max_r = r0.max(r1).max(r2);
    let mut bytes = Vec::with_capacity(CONVOLVE_PARAMS_SIZE as usize);
    for u in [r0, r1, r2, max_r] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    for d in 0..=MAX_KERNEL_RADIUS {
        let w = [
            if d <= kernels[0].radius {
                kernels[0].weights[d] as f32
            } else {
                0.0
            },
            if d <= kernels[1].radius {
                kernels[1].weights[d] as f32
            } else {
                0.0
            },
            if d <= kernels[2].radius {
                kernels[2].weights[d] as f32
            } else {
                0.0
            },
            0.0f32,
        ];
        for v in w {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    bytes
}

fn halation_params_bytes(kernel: &Kernel1D) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HALATION_PARAMS_SIZE as usize);
    for u in [kernel.radius as u32, kernel.step as u32, 0, 0] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let [w0, w1, w2] = HALATION_GAUSSIANS.map(|(weight, _)| weight as f32);
    for v in [w0, w1, w2, 0.0] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for &w in &kernel.weights {
        for v in [w as f32, 0.0, 0.0, 0.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    bytes
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn storage_tex_entry(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn ro_storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

// ---------------------------------------------------------------------------
// 负片环节（L1 曝光 → 散射/光晕 → L2 初始冲洗 → DIR → 物理颗粒）
// ---------------------------------------------------------------------------

pub(super) struct NegativeTables {
    pub exposure: wgpu::Buffer,
    pub negative_curve: wgpu::Buffer,
    pub negative_curve_raw: wgpu::Buffer,
    pub granularity: wgpu::Buffer,
}

struct LoadedNegative {
    model: Arc<NegativeModel>,
    tables: NegativeTables,
}

pub(super) struct NegativeScratch {
    size: Size,
    pub e_tex: wgpu::Texture,
    pub e_scat_h: wgpu::Texture,
    pub log_h_tex: wgpu::Texture,
    pub c0_tex: wgpu::Texture,
    pub c_bar_h: wgpu::Texture,
    hal_size: Size,
    pub hal_src: wgpu::Texture,
    pub hal_tmp: wgpu::Texture,
    pub hal_levels: [wgpu::Texture; 2],
    pub hal_out: wgpu::Texture,
}

impl NegativeScratch {
    fn new(device: &wgpu::Device, size: Size, hal_size: Size) -> Self {
        Self {
            size,
            e_tex: create_texture(device, "film-neg-e", NEGATIVE_FORMAT, size),
            e_scat_h: create_texture(device, "film-neg-scat-h", NEGATIVE_FORMAT, size),
            log_h_tex: create_texture(device, "film-neg-logh", NEGATIVE_FORMAT, size),
            c0_tex: create_texture(device, "film-neg-c0", NEGATIVE_FORMAT, size),
            c_bar_h: create_texture(device, "film-neg-cbar-h", NEGATIVE_FORMAT, size),
            hal_size,
            hal_src: create_texture(device, "film-neg-hal-src", NEGATIVE_FORMAT, hal_size),
            hal_tmp: create_texture(device, "film-neg-hal-tmp", NEGATIVE_FORMAT, hal_size),
            hal_levels: std::array::from_fn(|_| {
                create_texture(device, "film-neg-hal-level", NEGATIVE_FORMAT, hal_size)
            }),
            hal_out: create_texture(device, "film-neg-hal-out", NEGATIVE_FORMAT, hal_size),
        }
    }
}

fn negative_params_bytes(
    negative: &NegativeModel,
    state: &EditState,
    full_size: Size,
    tile_origin: [u32; 2],
) -> Vec<u8> {
    let f = &state.film;
    assert!(
        f.exposure.is_finite() && f.exposure.abs() <= EXPOSURE_LIMIT,
        "负片曝光 {} 超出范围 ±{EXPOSURE_LIMIT}",
        f.exposure
    );
    for (name, v) in [("光晕", f.halation), ("DIR", f.dir), ("颗粒", f.grain)] {
        assert!(
            v.is_finite() && (0.0..=EFFECT_LIMIT).contains(&v),
            "{name}强度 {v} 超出范围 [0, {EFFECT_LIMIT}]"
        );
    }
    let px_um = spatial::pixel_um(full_size);
    let sp = &negative.spatial;
    let hal_w: [f64; 3] = std::array::from_fn(|k| {
        (f.halation * sp.halation_weight[k]).clamp(0.0, spatial::MAX_HALATION_WEIGHT)
    });
    let need_hal = if hal_w.iter().any(|&w| w > 0.0) {
        1.0
    } else {
        0.0
    };
    let gw = spatial::grain_kernel_3x3(negative.granularity.cloud_diameter_um, px_um);
    let g_scale = spatial::grain_scale(
        negative.granularity.aperture_um,
        negative.granularity.cloud_diameter_um,
        px_um,
        f.grain,
    );

    let curve = curve_params(&negative.curve);
    let raw_last = (DYE_CURVE_POINTS - 1) as f64;
    let raw_x0: [f64; 3] = std::array::from_fn(|j| negative.curve_raw.range[j][0]);
    let raw_scale: [f64; 3] = std::array::from_fn(|j| {
        let [a, b] = negative.curve_raw.range[j];
        raw_last / (b - a)
    });
    let gran_last = (GRANULARITY_POINTS - 1) as f64;
    let gran_scale: [f64; 3] =
        std::array::from_fn(|k| gran_last / negative.granularity.max_density[k]);

    let float_words: [[f64; 4]; 10] = [
        [
            f.exposure.exp2(),
            negative.log_h_ref - MIDDLE_GRAY.log10(),
            f.dir,
            g_scale,
        ],
        [curve[0], curve[1], 0.0, 0.0],
        [raw_x0[0], raw_x0[1], raw_x0[2], 0.0],
        [raw_scale[0], raw_scale[1], raw_scale[2], 0.0],
        [hal_w[0], hal_w[1], hal_w[2], need_hal],
        [
            sp.dir_matrix[0][0],
            sp.dir_matrix[0][1],
            sp.dir_matrix[0][2],
            0.0,
        ],
        [
            sp.dir_matrix[1][0],
            sp.dir_matrix[1][1],
            sp.dir_matrix[1][2],
            0.0,
        ],
        [
            sp.dir_matrix[2][0],
            sp.dir_matrix[2][1],
            sp.dir_matrix[2][2],
            0.0,
        ],
        [gran_scale[0], gran_scale[1], gran_scale[2], 0.0],
        [gw[0], gw[1], gw[2], 0.0],
    ];
    let mut bytes = Vec::with_capacity(NEGATIVE_PARAMS_SIZE as usize);
    for v in float_words.iter().flatten() {
        bytes.extend_from_slice(&(*v as f32).to_le_bytes());
    }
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

/// 预计算整幅光晕低频图的缓存键（分块渲染与 100% 平移复用）。
#[derive(Clone, Debug, PartialEq, Eq)]
struct HalCacheKey {
    stock_id: String,
    exposure_bits: u64,
    hal_size: Size,
}

/// 负片环节（L1 曝光 → 乳剂散射/光晕 → L2 初始冲洗 → DIR → 物理颗粒，输出 `rgba32float` 染料量 `c`）。
pub struct NegativeStage {
    downsample_pipeline: wgpu::ComputePipeline,
    downsample_layout: wgpu::BindGroupLayout,
    convolve_h_pipeline: wgpu::ComputePipeline,
    convolve_layout: wgpu::BindGroupLayout,
    halation_h_pipeline: wgpu::ComputePipeline,
    halation_v_pipeline: wgpu::ComputePipeline,
    halation_v_mix_pipeline: wgpu::ComputePipeline,
    halation_layout: wgpu::BindGroupLayout,
    halation_mix_layout: wgpu::BindGroupLayout,
    l1_pipeline: wgpu::ComputePipeline,
    l1_layout: wgpu::BindGroupLayout,
    scatter_pipeline: wgpu::ComputePipeline,
    scatter_layout: wgpu::BindGroupLayout,
    dir_grain_pipeline: wgpu::ComputePipeline,
    dir_grain_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    /// 光晕的三级高斯各一份。
    hal_conv: [wgpu::Buffer; HALATION_GAUSSIANS.len()],
    scatter_conv: wgpu::Buffer,
    dir_conv: wgpu::Buffer,
    scratch: Option<NegativeScratch>,
    /// 分块 / 100% 视口渲染时缓存的整幅低频光晕图。
    external_hal: Option<(HalCacheKey, wgpu::Texture)>,
    library: Arc<FilmLibrary>,
    loaded: Option<LoadedNegative>,
}

impl NegativeStage {
    pub fn new(device: &wgpu::Device, library: Arc<FilmLibrary>) -> Self {
        let spatial_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-spatial"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SPATIAL_SHADER_SOURCE)),
        });
        let neg_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-negative"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(NEGATIVE_SHADER_SOURCE)),
        });

        let downsample_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-downsample"),
            entries: &[tex_entry(0), storage_tex_entry(1, NEGATIVE_FORMAT)],
        });
        let downsample_pipeline = make_compute(
            device,
            "film-downsample",
            &spatial_module,
            "downsample_area",
            &downsample_layout,
        );

        let convolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-convolve"),
            entries: &[
                tex_entry(0),
                storage_tex_entry(1, NEGATIVE_FORMAT),
                uniform_entry(2),
            ],
        });
        let convolve_h_pipeline = make_compute(
            device,
            "film-convolve-h",
            &spatial_module,
            "convolve_h",
            &convolve_layout,
        );
        let halation_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-halation"),
            entries: &[
                tex_entry(0),
                storage_tex_entry(1, NEGATIVE_FORMAT),
                uniform_entry(3),
            ],
        });
        let halation_h_pipeline = make_compute(
            device,
            "film-halation-h",
            &spatial_module,
            "halation_h",
            &halation_layout,
        );
        let halation_v_pipeline = make_compute(
            device,
            "film-halation-v",
            &spatial_module,
            "halation_v",
            &halation_layout,
        );
        let halation_mix_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("film-halation-mix"),
                entries: &[
                    tex_entry(0),
                    storage_tex_entry(1, NEGATIVE_FORMAT),
                    uniform_entry(3),
                    tex_entry(4),
                    tex_entry(5),
                ],
            });
        let halation_v_mix_pipeline = make_compute(
            device,
            "film-halation-v-mix",
            &spatial_module,
            "halation_v_mix",
            &halation_mix_layout,
        );

        let l1_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-l1"),
            entries: &[
                tex_entry(0),
                storage_tex_entry(3, NEGATIVE_FORMAT),
                uniform_entry(5),
                ro_storage_entry(7),
            ],
        });
        let l1_pipeline = make_compute(device, "film-l1", &neg_module, "l1_linear", &l1_layout);

        let scatter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-scatter"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                storage_tex_entry(3, NEGATIVE_FORMAT),
                storage_tex_entry(4, NEGATIVE_FORMAT),
                uniform_entry(5),
                uniform_entry(6),
                ro_storage_entry(7),
            ],
        });
        let scatter_pipeline = make_compute(
            device,
            "film-scatter",
            &neg_module,
            "scatter_blend_c0",
            &scatter_layout,
        );

        let dir_grain_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-dir-grain"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                storage_tex_entry(3, NEGATIVE_FORMAT),
                uniform_entry(5),
                uniform_entry(6),
                ro_storage_entry(7),
                ro_storage_entry(8),
            ],
        });
        let dir_grain_pipeline = make_compute(
            device,
            "film-dir-grain",
            &neg_module,
            "dir_and_grain",
            &dir_grain_layout,
        );

        let make_uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        Self {
            downsample_pipeline,
            downsample_layout,
            convolve_h_pipeline,
            convolve_layout,
            halation_h_pipeline,
            halation_v_pipeline,
            halation_v_mix_pipeline,
            halation_layout,
            halation_mix_layout,
            l1_pipeline,
            l1_layout,
            scatter_pipeline,
            scatter_layout,
            dir_grain_pipeline,
            dir_grain_layout,
            params: make_uniform("film-negative-params", NEGATIVE_PARAMS_SIZE),
            hal_conv: std::array::from_fn(|_| make_uniform("film-hal-conv", HALATION_PARAMS_SIZE)),
            scatter_conv: make_uniform("film-scatter-conv", CONVOLVE_PARAMS_SIZE),
            dir_conv: make_uniform("film-dir-conv", CONVOLVE_PARAMS_SIZE),
            scratch: None,
            external_hal: None,
            library,
            loaded: None,
        }
    }

    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        create_texture(device, "film-negative-output", NEGATIVE_FORMAT, size)
    }

    pub fn load(&mut self, device: &wgpu::Device, negative_id: &str) {
        let resolved = self.library.resolve(negative_id, "");
        let model = self
            .library
            .negative_model(&resolved.negative)
            .unwrap_or_else(|_| {
                let fallback = self.library.resolve("", "");
                self.library
                    .negative_model(&fallback.negative)
                    .expect("默认的负片建表失败")
            });
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| Arc::ptr_eq(&loaded.model, &model))
        {
            return;
        }
        let tables = NegativeTables {
            exposure: storage_buffer(device, "film-exposure-table", &model.exposure),
            negative_curve: storage_buffer(device, "film-negative-curve", &model.curve.values),
            negative_curve_raw: storage_buffer(
                device,
                "film-negative-curve-raw",
                &model.curve_raw.values,
            ),
            granularity: storage_buffer(
                device,
                "film-granularity-table",
                &model.granularity.values,
            ),
        };
        self.loaded = Some(LoadedNegative { model, tables });
    }

    /// 整幅渲染的便捷入口（`full_size` 等于输出纹理尺寸，`tile_origin = [0, 0]`）。
    pub fn apply(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let full_size = Size::new(output.width(), output.height());
        self.apply_region(gpu, encoder, state, input, output, full_size, [0, 0], None);
    }

    /// 在尺寸为 `input.size == output.size` 的区域上运行负片环节（整幅或图块）；
    /// 当 `external_hal` 给出预计算好的整幅光晕低频图时直接复用，不再内部重算光晕（阶段 4 分块用）。
    #[allow(clippy::too_many_arguments)]
    pub fn apply_region(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        full_size: Size,
        tile_origin: [u32; 2],
        external_hal: Option<&wgpu::Texture>,
    ) {
        assert_eq!(
            input.format(),
            NEGATIVE_FORMAT,
            "负片环节只接受 rgba32float 输入"
        );
        assert_eq!(output.format(), NEGATIVE_FORMAT, "负片环节输出纹理格式不对");
        assert_eq!(
            (input.width(), input.height()),
            (output.width(), output.height()),
            "输入和输出尺寸不同"
        );
        self.load(gpu.device, &state.film.stock);
        let loaded = self.loaded.as_ref().expect("刚刚建好");
        let tex_size = Size::new(output.width(), output.height());
        let hal_size = spatial::halation_size(full_size);
        let need_alloc = self
            .scratch
            .as_ref()
            .is_none_or(|s| s.size != tex_size || s.hal_size != hal_size);
        if need_alloc {
            self.scratch = Some(NegativeScratch::new(gpu.device, tex_size, hal_size));
        }
        let scratch = self.scratch.as_ref().expect("刚刚分配");

        let px_um = spatial::pixel_um(full_size);
        let sp = &loaded.model.spatial;
        let scatter_kernels: [Kernel1D; 3] =
            std::array::from_fn(|k| spatial::exp_kernel_1d(sp.scatter_um[k] / px_um));
        let dir_kernels: [Kernel1D; 3] =
            std::array::from_fn(|k| spatial::gaussian_kernel_1d(sp.dir_sigma_um[k] / px_um));
        let need_scatter = scatter_kernels.iter().any(|k| k.radius > 0);
        let need_hal = external_hal.is_none()
            && state.film.halation > 0.0
            && sp.halation_weight.iter().any(|&w| w > 0.0);
        let need_dir = state.film.dir > 0.0;
        let need_dir_blur = need_dir && dir_kernels.iter().any(|k| k.radius > 0);

        gpu.queue.write_buffer(
            &self.params,
            0,
            &negative_params_bytes(&loaded.model, state, full_size, tile_origin),
        );
        gpu.queue.write_buffer(
            &self.scatter_conv,
            0,
            &convolve_params_bytes(&scatter_kernels),
        );
        gpu.queue
            .write_buffer(&self.dir_conv, 0, &convolve_params_bytes(&dir_kernels));
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let input_v = view(input);
        let e_v = view(&scratch.e_tex);
        let scat_h_v = view(&scratch.e_scat_h);
        let log_h_v = view(&scratch.log_h_tex);
        let c0_v = view(&scratch.c0_tex);
        let c_bar_h_v = view(&scratch.c_bar_h);
        let output_v = view(output);

        // N1：L1 线性有效曝光 E。
        let l1_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-l1"),
            layout: &self.l1_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input_v),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&e_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: loaded.tables.exposure.as_entire_binding(),
                },
            ],
        });
        dispatch(encoder, "film-l1", &self.l1_pipeline, &l1_bg, tex_size);

        // N_hal：大半径片基反射光晕（≤ 512 px 网格）。
        let hal_view = if let Some(ext) = external_hal {
            view(ext)
        } else if need_hal {
            let hal_src_v = view(&scratch.hal_src);
            let hal_tmp_v = view(&scratch.hal_tmp);
            let hal_level_v = scratch.hal_levels.each_ref().map(view);
            let hal_out_v = view(&scratch.hal_out);
            let src_for_blur = if hal_size == tex_size {
                &e_v
            } else {
                let ds_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("film-hal-downsample"),
                    layout: &self.downsample_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&e_v),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&hal_src_v),
                        },
                    ],
                });
                dispatch(
                    encoder,
                    "film-hal-downsample",
                    &self.downsample_pipeline,
                    &ds_bg,
                    hal_size,
                );
                &hal_src_v
            };
            self.record_halation_blur(
                gpu,
                encoder,
                sp.halation_radius_um,
                hal_size,
                src_for_blur,
                &hal_tmp_v,
                &hal_level_v,
                &hal_out_v,
            );
            hal_out_v
        } else {
            view(&scratch.hal_out)
        };

        // N2-H：短半径乳剂散射水平卷积（若半径全为 0 则跳过，N2-V 直接读 e_tex）。
        let n2_in_v = if need_scatter {
            let bg = convolve_bg(
                gpu.device,
                &self.convolve_layout,
                &e_v,
                &scat_h_v,
                &self.scatter_conv,
            );
            dispatch(
                encoder,
                "film-scatter-h",
                &self.convolve_h_pipeline,
                &bg,
                tex_size,
            );
            &scat_h_v
        } else {
            &e_v
        };

        // N2-V：短半径乳剂散射垂直卷积 + 光晕叠加 + lg H + c0。
        let scatter_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-scatter-v"),
            layout: &self.scatter_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(n2_in_v),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&log_h_v),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&c0_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.scatter_conv.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: loaded.tables.negative_curve.as_entire_binding(),
                },
            ],
        });
        dispatch(
            encoder,
            "film-scatter-v",
            &self.scatter_pipeline,
            &scatter_bg,
            tex_size,
        );

        // N3-H：DIR 化学扩散水平高斯卷积（仅在 s_dir > 0 且核非单位冲激时跑）。
        let n3_cbar_v = if need_dir_blur {
            let bg = convolve_bg(
                gpu.device,
                &self.convolve_layout,
                &c0_v,
                &c_bar_h_v,
                &self.dir_conv,
            );
            dispatch(
                encoder,
                "film-dir-h",
                &self.convolve_h_pipeline,
                &bg,
                tex_size,
            );
            &c_bar_h_v
        } else {
            &c0_v
        };

        // N3-V：DIR 垂直扩散 + C_raw^(1) 抑制 + 3×3 染料云物理颗粒。
        let dir_grain_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-dir-grain"),
            layout: &self.dir_grain_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&log_h_v),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&c0_v),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(n3_cbar_v),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&output_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.dir_conv.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: loaded.tables.negative_curve_raw.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: loaded.tables.granularity.as_entire_binding(),
                },
            ],
        });
        dispatch(
            encoder,
            "film-dir-grain",
            &self.dir_grain_pipeline,
            &dir_grain_bg,
            tex_size,
        );
    }

    /// 计算整幅光晕低频图并写进 `hal_out`（供阶段 4 分块渲染在循环前预计算一次）。
    pub fn build_halation_map(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        lowres_linear_input: &wgpu::Texture,
        hal_out: &wgpu::Texture,
    ) {
        let hal_size = Size::new(hal_out.width(), hal_out.height());
        assert_eq!(
            (lowres_linear_input.width(), lowres_linear_input.height()),
            (hal_size.width, hal_size.height)
        );
        self.load(gpu.device, &state.film.stock);
        let loaded = self.loaded.as_ref().expect("刚刚建好");
        let need_alloc = self.scratch.as_ref().is_none_or(|s| s.hal_size != hal_size);
        if need_alloc {
            let cur_size = self.scratch.as_ref().map_or(hal_size, |s| s.size);
            self.scratch = Some(NegativeScratch::new(gpu.device, cur_size, hal_size));
        }
        let scratch = self.scratch.as_ref().expect("刚刚分配");
        gpu.queue.write_buffer(
            &self.params,
            0,
            &negative_params_bytes(&loaded.model, state, hal_size, [0, 0]),
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let in_v = view(lowres_linear_input);
        let src_v = view(&scratch.hal_src);
        let tmp_v = view(&scratch.hal_tmp);
        let level_v = scratch.hal_levels.each_ref().map(view);
        let out_v = view(hal_out);

        let l1_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-hal-l1"),
            layout: &self.l1_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&in_v),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&src_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: loaded.tables.exposure.as_entire_binding(),
                },
            ],
        });
        dispatch(encoder, "film-hal-l1", &self.l1_pipeline, &l1_bg, hal_size);
        self.record_halation_blur(
            gpu,
            encoder,
            loaded.model.spatial.halation_radius_um,
            hal_size,
            &src_v,
            &tmp_v,
            &level_v,
            &out_v,
        );
    }

    /// 规格 19.2：光晕低频图。`src` 是光晕网格上的线性曝光；三级高斯各横、竖一遍，前两级的结果留在
    /// `levels`，最后一遍把三级按权重加起来写进 `out`（`tmp` 是横向的中间结果，都是光晕网格大小）。
    #[allow(clippy::too_many_arguments)]
    fn record_halation_blur(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        radius_um: f64,
        hal_size: Size,
        src: &wgpu::TextureView,
        tmp: &wgpu::TextureView,
        levels: &[wgpu::TextureView; 2],
        out: &wgpu::TextureView,
    ) {
        let kernels = spatial::halation_kernels(radius_um / spatial::pixel_um(hal_size));
        for (buffer, kernel) in self.hal_conv.iter().zip(&kernels) {
            gpu.queue
                .write_buffer(buffer, 0, &halation_params_bytes(kernel));
        }
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let bind = |layout, buffer: &wgpu::Buffer, src, dst, extra: &[(u32, _)]| {
            let mut entries = vec![
                texture(0, src),
                texture(1, dst),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: buffer.as_entire_binding(),
                },
            ];
            entries.extend(extra.iter().map(|&(binding, view)| texture(binding, view)));
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("film-halation"),
                layout,
                entries: &entries,
            })
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("film-hal"),
            timestamp_writes: None,
        });
        let mut run = |pipeline, bind_group: &wgpu::BindGroup| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            let [x, y] = workgroups(hal_size);
            pass.dispatch_workgroups(x, y, 1);
        };
        for (i, buffer) in self.hal_conv.iter().enumerate() {
            let input = if i == 0 { src } else { &levels[i - 1] };
            let h_bg = bind(&self.halation_layout, buffer, input, tmp, &[]);
            run(&self.halation_h_pipeline, &h_bg);
            if let Some(level) = levels.get(i) {
                let v_bg = bind(&self.halation_layout, buffer, tmp, level, &[]);
                run(&self.halation_v_pipeline, &v_bg);
            } else {
                let extra = [(4, &levels[0]), (5, &levels[1])];
                let v_bg = bind(&self.halation_mix_layout, buffer, tmp, out, &extra);
                run(&self.halation_v_mix_pipeline, &v_bg);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn tables(&self) -> Option<&NegativeTables> {
        self.loaded.as_ref().map(|loaded| &loaded.tables)
    }

    #[cfg(test)]
    pub(super) fn params_buffer(&self) -> &wgpu::Buffer {
        &self.params
    }

    #[cfg(test)]
    pub(super) fn scratch(&self) -> Option<&NegativeScratch> {
        self.scratch.as_ref()
    }
}

fn make_compute(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn convolve_bg(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    src: &wgpu::TextureView,
    dst: &wgpu::TextureView,
    conv: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("film-convolve"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(dst),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: conv.as_entire_binding(),
            },
        ],
    })
}

fn workgroups(size: Size) -> [u32; 2] {
    [
        size.width.div_ceil(WORKGROUP_SIZE),
        size.height.div_ceil(WORKGROUP_SIZE),
    ]
}

fn dispatch(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::ComputePipeline,
    bg: &wgpu::BindGroup,
    size: Size,
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bg, &[]);
    let [x, y] = workgroups(size);
    pass.dispatch_workgroups(x, y, 1);
}

impl Stage for NegativeStage {
    fn name(&self) -> &'static str {
        "film-negative"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &[NEGATIVE_FORMAT]
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        NEGATIVE_FORMAT
    }

    fn cache_key(&self, state: &EditState) -> Option<StageCacheKey> {
        Some(StageCacheKey::from_film(&state.film))
    }

    fn halo(&self, params: &RenderParams<'_>) -> u32 {
        let resolved = self.library.resolve(&params.state.film.stock, "");
        let Some(sp) = resolved.negative.spatial else {
            return 0;
        };
        let px_um = spatial::pixel_um(params.geometry.size);
        let scatter_r = sp
            .scatter_um
            .iter()
            .map(|&r| spatial::exp_kernel_1d(r / px_um).radius)
            .max()
            .unwrap_or(0);
        let dir_r = if params.state.film.dir > 0.0 {
            sp.dir_sigma_um
                .iter()
                .map(|&s| spatial::gaussian_kernel_1d(s / px_um).radius)
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        (scatter_r + dir_r) as u32
    }

    fn prepare_global(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        lowres_linear: &wgpu::Texture,
    ) {
        let resolved = self.library.resolve(&state.film.stock, "");
        let hal_size = Size::new(lowres_linear.width(), lowres_linear.height());
        let key = HalCacheKey {
            stock_id: resolved.negative.id.clone(),
            exposure_bits: state.film.exposure.to_bits(),
            hal_size,
        };
        if self.external_hal.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let hal_tex = self
            .external_hal
            .take()
            .map(|(_, t)| t)
            .filter(|t| (t.width(), t.height()) == (hal_size.width, hal_size.height))
            .unwrap_or_else(|| {
                create_texture(gpu.device, "film-neg-ext-hal", NEGATIVE_FORMAT, hal_size)
            });
        self.build_halation_map(gpu, encoder, state, lowres_linear, &hal_tex);
        self.external_hal = Some((key, hal_tex));
    }

    fn clear_global(&mut self) {
        self.external_hal = None;
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let ext = self.external_hal.as_ref().map(|(_, t)| t.clone());
        self.apply_region(
            gpu,
            encoder,
            params.state,
            input,
            output,
            params.geometry.size,
            params.geometry.tile_origin,
            ext.as_ref(),
        );
    }
}

// ---------------------------------------------------------------------------
// 印放环节（L3–L5）
// ---------------------------------------------------------------------------

pub(super) struct PrintTables {
    pub print: wgpu::Buffer,
    pub paper_curve: wgpu::Buffer,
    pub scan: wgpu::Buffer,
}

struct LoadedPrint {
    model: Arc<FilmModel>,
    tables: PrintTables,
}

pub(super) fn print_params_bytes(model: &FilmModel, params: &FilmParams) -> Vec<u8> {
    for (name, value, limit) in [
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
    let paper = curve_params(&model.paper_curve);
    let offsets = reference::print_offsets(model, params);
    let (print_lo, print_scale) = lut_params(&model.print);
    let (scan_lo, scan_scale) = lut_params(&model.scan);
    let rows: [[f64; 4]; 3] = std::array::from_fn(|k| {
        let m = model.xyz_to_rgb[k];
        let w = model.white_rgb[k];
        [m[0] / w, m[1] / w, m[2] / w, 0.0]
    });
    let words: [[f64; 4]; 9] = [
        [paper[0], paper[1], 0.0, 0.0],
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

/// 印放绑定组布局：0 输入纹理（rgba32f），1 输出纹理（rgba32f），2 参数，3 印放表，4 相纸曲线，5 扫描表；`probe` 加 6。
pub(super) fn print_bind_group_layout(device: &wgpu::Device, probe: bool) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
        ro_storage_entry(3),
        ro_storage_entry(4),
        ro_storage_entry(5),
    ];
    if probe {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 6,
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
        label: Some("film-print"),
        entries: &entries,
    })
}

/// 印放环节（L3 印放 → L4 相纸冲洗 → L5 扫描，输入 `rgba32float` `c`，输出 `rgba32float` 工作空间 RGB）。
pub struct PrintStage {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    library: Arc<FilmLibrary>,
    loaded: Option<LoadedPrint>,
}

impl PrintStage {
    pub fn new(device: &wgpu::Device, library: Arc<FilmLibrary>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-print"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(PRINT_SHADER_SOURCE)),
        });
        let layout = print_bind_group_layout(device, false);
        let pipeline = make_compute(device, "film-print", &module, "print_stage", &layout);
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-print-params"),
            size: PRINT_PARAMS_SIZE,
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

    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        create_texture(device, "film-print-output", PRINT_OUTPUT_FORMAT, size)
    }

    pub fn model(&self) -> Option<&Arc<FilmModel>> {
        self.loaded.as_ref().map(|loaded| &loaded.model)
    }

    pub fn load(&mut self, device: &wgpu::Device, negative: &str, paper: &str) {
        let resolved = self.library.resolve(negative, paper);
        let model = self.library.model(&resolved).unwrap_or_else(|_| {
            let fallback = self.library.resolve("", "");
            self.library
                .model(&fallback)
                .expect("默认的胶片和相纸建表失败")
        });
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| Arc::ptr_eq(&loaded.model, &model))
        {
            return;
        }
        // 只换负片时相纸的表不变：扫描表有 4 MB 多，沿用已经传上去的。
        let same_paper = self
            .loaded
            .take()
            .filter(|loaded| Arc::ptr_eq(&loaded.model.scan, &model.scan));
        let (paper_curve, scan) = match same_paper {
            Some(loaded) => (loaded.tables.paper_curve, loaded.tables.scan),
            None => (
                storage_buffer(device, "film-paper-curve", &model.paper_curve.values),
                storage_buffer(device, "film-scan-table", &model.scan.nodes),
            ),
        };
        let tables = PrintTables {
            print: storage_buffer(device, "film-print-table", &model.print.nodes),
            paper_curve,
            scan,
        };
        self.loaded = Some(LoadedPrint { model, tables });
    }

    pub fn apply(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        assert_eq!(
            input.format(),
            NEGATIVE_FORMAT,
            "印放环节只接受 rgba32float 输入"
        );
        assert_eq!(
            output.format(),
            PRINT_OUTPUT_FORMAT,
            "印放环节输出纹理格式不对"
        );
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
            &print_params_bytes(&loaded.model, &FilmParams::from_state(state)),
        );
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-print"),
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
                    resource: loaded.tables.print.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: loaded.tables.paper_curve.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: loaded.tables.scan.as_entire_binding(),
                },
            ],
        });
        let size = Size::new(output.width(), output.height());
        dispatch(encoder, "film-print", &self.pipeline, &bind_group, size);
    }

    #[cfg(test)]
    pub(super) fn tables(&self) -> Option<&PrintTables> {
        self.loaded.as_ref().map(|loaded| &loaded.tables)
    }

    #[cfg(test)]
    pub(super) fn params_buffer(&self) -> &wgpu::Buffer {
        &self.params
    }
}

impl Stage for PrintStage {
    fn name(&self) -> &'static str {
        "film-print"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &[NEGATIVE_FORMAT]
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        PRINT_OUTPUT_FORMAT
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
