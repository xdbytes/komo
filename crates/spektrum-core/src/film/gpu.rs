//! 胶片环节的 GPU 版本：按 D-21 拆分为 [`NegativeStage`]（L1–L2，含 M4 空间效果与物理颗粒，
//! 输出 `rgba32float` 负片染料量 `c`）与 [`PrintStage`]（L3–L5，输出 `rgba32float` 工作空间线性 RGB）。
//!
//! 换胶片、相纸时在 CPU 上按 f64 建表，存成 f32 上传；拖曝光、印放参数时只写参数缓冲。
//! [`NegativeStage`] 声明 `[film]` 为缓存键，拖动印放参数时渲染调度跳过它直接跑 [`PrintStage`]。

use std::borrow::Cow;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use super::bw::{BwFilter, GRADE_TABLE_POINTS, grade_taps};
use super::direct_scan::S_CURVE_A0;
use super::frame::Frame;
use super::grain::{
    self, GRAIN_BAKE_GROUPS, GRAIN_BAKED_LAYERS, GRAIN_CALIB_GRID, GRAIN_CELL_COUNT, GRAIN_LEVELS,
    GRAIN_TILE_PIXELS, GRAIN_TILE_SIZE, GrainKind, GrainRecipe,
};
use super::library::FilmLibrary;
use super::model::{
    DYE_CURVE_POINTS, DyeCurve, FilmModel, GRANULARITY_POINTS, Lut3, MIDDLE_GRAY, NegativeModel,
    PrintOutput,
};
use super::reference::{
    self, COLOR_DEPTH_LIMIT, EFFECT_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT, FilmParams,
    HALATION_LIMIT, TONE_LIMIT, WB_LIMIT,
};
use super::spatial::{
    self, DIR_MAX_STEP, DirBlur, HALATION_GAUSSIANS, Kernel1D, MAX_KERNEL_RADIUS,
};
use crate::edit::EditState;
use crate::input_transform::{InputTransform, SourceColorSpace};
use crate::pipeline::{GlobalContext, Gpu, RenderParams, Size, Stage, StageCacheKey};

/// 负片环节的输入和输出纹理格式：工作空间线性 RGB → 负片染料量 `c`（D-21）。
pub const NEGATIVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// 印放环节的输出纹理格式：工作空间线性 RGB，`rgba32float`（Metal 上 `rgba16float` 写入按截断舍入，会引入 0.33 10 位码值 / 2.4% 8 位抖动翻边误差，保持 `rgba32float` 以守住 QA-02 与金样图精度）。
pub const PRINT_OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// 通用空间算子着色器源码。
pub(super) const SPATIAL_SHADER_SOURCE: &str = include_str!("spatial.wgsl");
/// 负片着色器源码。
pub(super) const NEGATIVE_SHADER_SOURCE: &str = include_str!("negative.wgsl");
/// Phase 4A 物理颗粒瓦片 Compute 预生成着色器源码。
pub(super) const GRAIN_TILE_SHADER_SOURCE: &str = include_str!("grain_tile.wgsl");
/// Phase 4A 两级颗粒预烘焙着色器源码（Q14 i32 SAT → 当前帧 pt 的每通道 16 层 `R32Uint` 纹理数组，
/// 每个纹元打包相邻两档的半精度值）。
pub(super) const GRAIN_BAKE_SHADER_SOURCE: &str = include_str!("grain_bake.wgsl");
/// 印放着色器源码。
pub(super) const PRINT_SHADER_SOURCE: &str = include_str!("print.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(super) const WORKGROUP_SIZE: u32 = 8;

/// `NegativeParams` 的大小：15 个 vec4（240 字节）。
const NEGATIVE_PARAMS_SIZE: u64 = 15 * 16;
/// `ConvolveParams` 的大小：1 个 vec4<u32> + 65 个 vec4<f32>（1056 字节）。
const CONVOLVE_PARAMS_SIZE: u64 = (1 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `HalationParams` 的大小：2 个 vec4 + 65 个 vec4<f32>（1072 字节）。
const HALATION_PARAMS_SIZE: u64 = (2 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `DirParams` 的大小：3 个 vec4 + 降采样 32 个、插值 8 个 vec4<f32>。
const DIR_PARAMS_SIZE: u64 = (3 + 4 * DIR_MAX_STEP as u64 + DIR_MAX_STEP as u64) * 16;
/// `GrainTileParams` 的大小：2 个 vec4（32 字节，Phase 4A 物理瓦片采样参数）。
const GRAIN_TILE_PARAMS_SIZE: u64 = 2 * 16;
/// `GrainBakeParams` 的大小：2 个 vec4（32 字节）。
const GRAIN_BAKE_PARAMS_SIZE: u64 = 2 * 16;
/// `TileGenParams` 的大小：4 个头 vec4 + 17 个 `dev_prob` vec4（336 字节）。
const TILE_GEN_PARAMS_SIZE: u64 = (4 + GRAIN_LEVELS as u64) * 16;
/// 颗粒瓦片标定元数据缓冲大小：3 通道 × 17 层 × vec4<f32>（816 字节）。
const GRAIN_META_BYTES: u64 = (3 * GRAIN_LEVELS * 16) as u64;
/// GPU 颗粒瓦片 LRU 缓存池上限（4 卷彩色峰值 51 MiB，随 D-38 `release_caches` 清空）。
const MAX_GPU_GRAIN_TILES: usize = 4;
/// GPU 预烘焙颗粒纹理池上限（2 槽：彩色 128² 交互 3 MiB、256² 补全/100% 12 MiB；双 256² 峰值 ≤ 24 MiB，随 `release_caches` 清空）。
const MAX_GPU_GRAIN_BAKED: usize = 2;
/// 预烘焙颗粒纹理格式：`R32Uint`，第 `l` 层每个纹元存 `pack2x16float(B[l], B[l+1])`（规格第 26.4 节、
/// D-35 补充十、补充十二）。烘焙着色器先按 binary16 就近取偶舍入（`round_to_f16`）再打包，`pack2x16float`
/// 对能精确表示的值不再舍入、`unpack2x16float` 是精确的，所以存进去的半精度值和原来的 `Rgba16Float`
/// 逐位相同，f64 参考（`grain::round_to_f16`）同样舍入；读取仍是 4 次 `textureLoad` 手动双线性。
/// 每次读 4 字节、正好是用到的两档，比 `Rgba16Float` 步长 3 打包（读 8 字节只用一半）省一半读带宽。
const GRAIN_BAKED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
/// `PrintParams` 的大小：12 个 vec4（192 字节）。
const PRINT_PARAMS_SIZE: u64 = 12 * 16;
/// DIR 直接卷积改走“工作组共享内存 + 竖向单独一遍”的半径门槛（三层最大半径，像素）：拆出竖向那一遍要
/// 整图多写、多读一次 `rgba32float`，半径小时省下的抽头抵不过（审计第 2 条实测：半径 ≤ 3 慢 0.05–0.21 ms，
/// 4 持平，5 起才赚）。
const DIR_SMEM_MIN_RADIUS: usize = 5;
/// `spatial.wgsl` 共享内存卷积沿卷积方向每个工作组覆盖的像素数（`SMEM_RUN`），另一个方向 4 行（列）。
const DIR_SMEM_RUN: u32 = 64;

impl FilmParams {
    /// 编辑状态里胶片环节读的那几项（第 1.2、19、27 节）。DIR 恒按标称 1.0（D-43）。
    pub fn from_state(state: &EditState) -> Self {
        Self {
            exposure: state.film.exposure,
            temperature: state.film.temperature,
            tint: state.film.tint,
            halation: state.film.halation,
            grain: state.film.grain,
            frame: state.film.frame,
            print_exposure: state.print.exposure,
            filters: [state.print.cyan, state.print.magenta, state.print.yellow],
            bw_filter: state.film.bw_filter,
            bw_grade: state.print.bw_grade,
            contrast: state.tone.contrast,
            highlights: state.tone.highlights,
            shadows: state.tone.shadows,
            saturation: state.tone.saturation,
            color_depth: state.tone.color_depth,
            no_dir: false,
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

fn vec4_bytes_4(nodes: &[[f64; 4]]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(nodes.len() * 16);
    for n in nodes {
        for v in [n[0] as f32, n[1] as f32, n[2] as f32, n[3] as f32] {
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

fn storage_buffer_4(device: &wgpu::Device, label: &str, nodes: &[[f64; 4]]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: &vec4_bytes_4(nodes),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

fn storage_buffer_pair(
    device: &wgpu::Device,
    label: &str,
    first: &[[f64; 3]],
    second: &[[f64; 3]],
) -> wgpu::Buffer {
    let mut bytes = Vec::with_capacity((first.len() + second.len()) * 16);
    for n in first.iter().chain(second) {
        for v in [n[0] as f32, n[1] as f32, n[2] as f32, 0.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: &bytes,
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

pub(super) fn convolve_params_bytes(kernels: &[Kernel1D; 3]) -> Vec<u8> {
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
            // .w 复用绿层核，供第 4 青感捐助层在同一次 vec4 散射卷积中完成乳剂散射（第 24.3 节）。
            if d <= kernels[1].radius {
                kernels[1].weights[d] as f32
            } else {
                0.0
            },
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

fn push_vec4<T: Copy>(bytes: &mut Vec<u8>, values: [T; 4], to_bytes: impl Fn(T) -> [u8; 4]) {
    for v in values {
        bytes.extend_from_slice(&to_bytes(v));
    }
}

fn grain_tile_params_bytes(
    pt: f64,
    pixel_gain: f64,
    tile_channels: usize,
    baked_step: usize,
) -> Vec<u8> {
    let baked_size = (GRAIN_TILE_SIZE / baked_step) as u32;
    let mut bytes = Vec::with_capacity(GRAIN_TILE_PARAMS_SIZE as usize);
    push_vec4(
        &mut bytes,
        [
            pt as f32,
            pixel_gain as f32,
            (1.0 / baked_step as f64) as f32,
            0.0,
        ],
        f32::to_le_bytes,
    );
    push_vec4(
        &mut bytes,
        [tile_channels as u32, baked_size - 1, 0, 0],
        u32::to_le_bytes,
    );
    bytes
}

fn tile_gen_params_bytes(recipe: &GrainRecipe, ch: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(TILE_GEN_PARAMS_SIZE as usize);
    let is_bw = recipe.kind == GrainKind::BwNegative;
    let inv_norm_beta = if !is_bw {
        1.0 / (1.0 - (-recipe.beta).exp())
    } else {
        0.0
    };
    let inv_pool = if !is_bw {
        1.0 / recipe.pool_density
    } else {
        0.0
    };
    push_vec4(
        &mut bytes,
        [
            recipe.stock_seed,
            recipe.kind as u32,
            ch as u32,
            u32::from(recipe.channels == 1),
        ],
        u32::to_le_bytes,
    );
    push_vec4(
        &mut bytes,
        [
            recipe.cloud_sigma_texels as f32,
            recipe.aperture_texels as f32,
            recipe.beta as f32,
            recipe.pool_density as f32,
        ],
        f32::to_le_bytes,
    );
    push_vec4(
        &mut bytes,
        [
            recipe.strata_radius_mul[0] as f32,
            recipe.strata_radius_mul[1] as f32,
            recipe.strata_radius_mul[2] as f32,
            inv_norm_beta as f32,
        ],
        f32::to_le_bytes,
    );
    push_vec4(
        &mut bytes,
        [
            recipe.strata_peak[0] as f32,
            recipe.strata_peak[1] as f32,
            recipe.strata_peak[2] as f32,
            inv_pool as f32,
        ],
        f32::to_le_bytes,
    );
    for p in &recipe.dev_prob[ch] {
        push_vec4(
            &mut bytes,
            [p[0] as f32, p[1] as f32, p[2] as f32, 0.0],
            f32::to_le_bytes,
        );
    }
    bytes
}

/// DIR 低分辨率格子在当前纹理（整图坐标 `origin` 起）上的参数。
fn dir_params_bytes(step: usize, origin: [u32; 2]) -> Vec<u8> {
    let (offset, taps) = spatial::dir_decimation(step);
    let mut bytes = Vec::with_capacity(DIR_PARAMS_SIZE as usize);
    push_vec4(
        &mut bytes,
        [step as u32, taps.len() as u32, 0, 0],
        u32::to_le_bytes,
    );
    let first = origin.map(|o| spatial::dir_grid(o, 1, step).0 as i32);
    push_vec4(
        &mut bytes,
        [first[0], first[1], offset as i32, 0],
        i32::to_le_bytes,
    );
    push_vec4(
        &mut bytes,
        [origin[0] as i32, origin[1] as i32, 0, 0],
        i32::to_le_bytes,
    );
    for n in 0..4 * DIR_MAX_STEP {
        let w = taps.get(n).copied().unwrap_or(0.0) as f32;
        push_vec4(&mut bytes, [w, 0.0, 0.0, 0.0], f32::to_le_bytes);
    }
    for phase in 0..DIR_MAX_STEP {
        let w = if phase < step {
            spatial::dir_interpolation(step, phase).1
        } else {
            [0.0; 4]
        };
        push_vec4(&mut bytes, w.map(|v| v as f32), f32::to_le_bytes);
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

fn rw_storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// `texture_2d_array<u32>` 绑定（预烘焙颗粒纹理，`R32Uint`）。
fn uint_tex_array_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn storage_tex_array_entry(
    binding: u32,
    format: wgpu::TextureFormat,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2Array,
        },
        count: None,
    }
}

/// 从精确 Q14 `i32` SAT 预烘焙当前帧 `(pt, baked_step)` 纹理数组的 Compute 管线。
struct GrainBakePipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl GrainBakePipeline {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-grain-bake"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(GRAIN_BAKE_SHADER_SOURCE)),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-grain-bake"),
            entries: &[
                uniform_entry(0),
                ro_storage_entry(1),
                ro_storage_entry(2),
                storage_tex_array_entry(3, GRAIN_BAKED_FORMAT),
            ],
        });
        let pipeline = make_compute(
            device,
            "film-grain-bake",
            &module,
            "grain_bake_footprint",
            &layout,
        );
        Self { layout, pipeline }
    }
}

/// 单槽已按 `(recipe, pt)` 预烘焙的 `R32Uint` 相邻两档打包颗粒纹理数组（彩色 128² 交互 3 MiB，256² 补全 12 MiB）。
struct GpuBakedGrain {
    recipe: GrainRecipe,
    pt_bits: u32,
    channels: usize,
    baked_size: u32,
    texture: wgpu::Texture,
}

fn create_baked_grain_texture(
    device: &wgpu::Device,
    channels: usize,
    baked_size: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("film-grain-baked"),
        size: wgpu::Extent3d {
            width: baked_size,
            height: baked_size,
            depth_or_array_layers: (channels * GRAIN_BAKED_LAYERS) as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: GRAIN_BAKED_FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn baked_grain_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------
// Phase 4A：物理毫米坐标晶体 / 染料云瓦片 GPU Compute 生成管线与 LRU 池
// ---------------------------------------------------------------------------

struct GrainTileGenPipelines {
    layout: wgpu::BindGroupLayout,
    synthesize: wgpu::ComputePipeline,
    mean_part: wgpu::ComputePipeline,
    mean_finish: wgpu::ComputePipeline,
    max_part: wgpu::ComputePipeline,
    max_finish: wgpu::ComputePipeline,
    quantize_part: wgpu::ComputePipeline,
    quantize_finish: wgpu::ComputePipeline,
    sat_rows: wgpu::ComputePipeline,
    sat_cols: wgpu::ComputePipeline,
    calib_sample: wgpu::ComputePipeline,
    calib_reduce: wgpu::ComputePipeline,
}

impl GrainTileGenPipelines {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-grain-tile"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(GRAIN_TILE_SHADER_SOURCE)),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-grain-tile"),
            entries: &[
                uniform_entry(0),
                rw_storage_entry(1),
                rw_storage_entry(2),
                rw_storage_entry(3),
                rw_storage_entry(4),
                rw_storage_entry(5),
            ],
        });
        // 11 个入口都核对过：全体线程先写满各自用到的 `var<workgroup>` 数组、过屏障再读
        // （不变量写在 grain_tile.wgsl 文件头），原生端关掉 naga 的单线程清零（审计第 3 条）。
        let pipe =
            |entry: &str| make_compute_no_workgroup_zero(device, entry, &module, entry, &layout);
        Self {
            synthesize: pipe("grain_synthesize"),
            mean_part: pipe("grain_mean_part"),
            mean_finish: pipe("grain_mean_finish"),
            max_part: pipe("grain_max_part"),
            max_finish: pipe("grain_max_finish"),
            quantize_part: pipe("grain_quantize_part"),
            quantize_finish: pipe("grain_quantize_finish"),
            sat_rows: pipe("grain_sat_rows"),
            sat_cols: pipe("grain_sat_cols"),
            calib_sample: pipe("grain_calib_sample"),
            calib_reduce: pipe("grain_calib_reduce"),
            layout,
        }
    }
}

/// 颗粒瓦片预生成期的复用临时显存（4.32 MiB；惰性分配，随 `release_caches` 立即释放）。
struct GrainTileGenScratch {
    trans_buf: wgpu::Buffer,
    work_buf: wgpu::Buffer,
    stats_buf: wgpu::Buffer,
    params: [wgpu::Buffer; 3],
}

impl GrainTileGenScratch {
    fn new(device: &wgpu::Device) -> Self {
        let trans_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-gen-trans"),
            size: (GRAIN_LEVELS * GRAIN_TILE_PIXELS * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let work_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-gen-work"),
            size: (GRAIN_LEVELS * GRAIN_CALIB_GRID * GRAIN_CALIB_GRID * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let stats_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-gen-stats"),
            size: (GRAIN_LEVELS * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let params = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("film-grain-gen-params"),
                size: TILE_GEN_PARAMS_SIZE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Self {
            trans_buf,
            work_buf,
            stats_buf,
            params,
        }
    }
}

/// 单卷已预计算完成的物理颗粒 GPU 常驻缓冲（彩色 12.75 MiB，黑白 4.25 MiB）。
struct GpuGrainTile {
    recipe: GrainRecipe,
    sat_buf: wgpu::Buffer,
    meta_buf: wgpu::Buffer,
}

fn dispatch_grid(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::ComputePipeline,
    bg: &wgpu::BindGroup,
    x: u32,
    y: u32,
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bg, &[]);
    pass.dispatch_workgroups(x, y, 1);
}

/// 将单卷物理颗粒瓦片的全部 Compute 预生成步编码进当前 `encoder`（零 CPU 停顿、按通道复用 4.25 MiB 临时缓冲）。
fn record_grain_tile_gen(
    pipes: &GrainTileGenPipelines,
    scratch: &GrainTileGenScratch,
    gpu: Gpu<'_>,
    encoder: &mut wgpu::CommandEncoder,
    recipe: &GrainRecipe,
    sat_buf: &wgpu::Buffer,
    meta_buf: &wgpu::Buffer,
) {
    let levels = GRAIN_LEVELS as u32;
    let tile_size = GRAIN_TILE_SIZE as u32;
    let cell_count = GRAIN_CELL_COUNT as u32;
    let calib_groups = ((GRAIN_CALIB_GRID * GRAIN_CALIB_GRID) as u32).div_ceil(64);

    for ch in 0..recipe.channels {
        gpu.queue
            .write_buffer(&scratch.params[ch], 0, &tile_gen_params_bytes(recipe, ch));
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-grain-tile-gen"),
            layout: &pipes.layout,
            entries: &[
                buffer_bind(0, &scratch.params[ch]),
                buffer_bind(1, &scratch.trans_buf),
                buffer_bind(2, &scratch.work_buf),
                buffer_bind(3, &scratch.stats_buf),
                buffer_bind(4, sat_buf),
                buffer_bind(5, meta_buf),
            ],
        });
        // 各步独立 ComputePass 保证全后端（Metal / Vulkan / DX12）storage buffer 写入可见性零竞态。
        dispatch_grid(
            encoder,
            "grain-synthesize",
            &pipes.synthesize,
            &bg,
            cell_count,
            cell_count,
        );
        dispatch_grid(
            encoder,
            "grain-mean-part",
            &pipes.mean_part,
            &bg,
            tile_size,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-mean-finish",
            &pipes.mean_finish,
            &bg,
            levels,
            1,
        );
        dispatch_grid(
            encoder,
            "grain-max-part",
            &pipes.max_part,
            &bg,
            tile_size,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-max-finish",
            &pipes.max_finish,
            &bg,
            levels,
            1,
        );
        dispatch_grid(
            encoder,
            "grain-quantize-part",
            &pipes.quantize_part,
            &bg,
            tile_size,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-quantize-finish",
            &pipes.quantize_finish,
            &bg,
            levels,
            1,
        );
        dispatch_grid(
            encoder,
            "grain-sat-rows",
            &pipes.sat_rows,
            &bg,
            tile_size,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-sat-cols",
            &pipes.sat_cols,
            &bg,
            tile_size,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-calib-sample",
            &pipes.calib_sample,
            &bg,
            calib_groups,
            levels,
        );
        dispatch_grid(
            encoder,
            "grain-calib-reduce",
            &pipes.calib_reduce,
            &bg,
            levels,
            1,
        );
    }
}

// ---------------------------------------------------------------------------
// 负片环节（L1 曝光 → 散射/光晕 → L2 初始冲洗 → DIR → 物理颗粒）
// ---------------------------------------------------------------------------

pub(super) struct NegativeTables {
    /// 校正后的曝光表（第 4.4、4.6 节）。
    pub exposure: wgpu::Buffer,
    /// 彩色胶片未校正的曝光表，调过色温、色调时用（第 4.6 节“和白平衡”）；黑白负片不调白平衡，没有。
    pub exposure_raw: Option<wgpu::Buffer>,
    /// 前 4096 项为中灰曲线 `C_gray`，后 4096 项为前向中性补偿表 `N_j`（第 24.2、24.3 节）。
    pub negative_curve: wgpu::Buffer,
    pub granularity: wgpu::Buffer,
}

impl NegativeTables {
    /// 绑在 L1、光晕源 8 号位的未校正曝光表；黑白负片绑校正后的那张占位（着色器不读）。
    pub fn exposure_raw(&self) -> &wgpu::Buffer {
        self.exposure_raw.as_ref().unwrap_or(&self.exposure)
    }
}

struct LoadedNegative {
    model: Arc<NegativeModel>,
    tables: NegativeTables,
}

/// 负片环节按渲染尺寸的中间纹理最多留几种尺寸：拖动中、松手后各一份，来回换时不用重建（D-40 补充一）。
const SCRATCH_SIZES: usize = 2;

/// 负片环节的中间纹理，和输出一样大。
pub(super) struct NegativeScratch {
    size: Size,
    pub e_tex: wgpu::Texture,
    pub e_scat_h: wgpu::Texture,
    pub log_h_tex: wgpu::Texture,
    pub c0_tex: wgpu::Texture,
    dir: DirScratch,
}

/// 光晕低频图（长边 ≤ 512 px）三级高斯的中间纹理：尺寸只由整幅尺寸定。光晕源 S 和最后的 H 都在缓存的那张
/// 光晕图里（三级高斯的第一遍读它、最后一遍写它，中间两级不用它，第 19.2 节）。
pub(super) struct HalScratch {
    size: Size,
    pub tmp: wgpu::Texture,
    pub levels: [wgpu::Texture; 2],
}

impl HalScratch {
    fn new(device: &wgpu::Device, size: Size) -> Self {
        Self {
            size,
            tmp: create_texture(device, "film-neg-hal-tmp", NEGATIVE_FORMAT, size),
            levels: std::array::from_fn(|_| {
                create_texture(device, "film-neg-hal-level", NEGATIVE_FORMAT, size)
            }),
        }
    }
}

/// 没有经 [`Stage::prepare_global`] 拿到光晕源统计时（直接调 [`NegativeStage::apply`]：输入就是整幅原图），
/// 由输入自算统计用的东西（输入转换规格第 3.4 节，线性 Rec.2020，矩阵是单位阵）。
struct StandaloneHalation {
    transform: InputTransform,
    size: Size,
    hi: wgpu::Texture,
    lo: wgpu::Texture,
    map: wgpu::Texture,
}

/// DIR 直接卷积的工作组共享内存版横、竖两遍（规格第 19.3 节，审计第 2 条）。
struct DirSmemPipelines {
    h: wgpu::ComputePipeline,
    v: wgpu::ComputePipeline,
}

/// DIR 三层核的最大半径（像素），即 `ConvolveParams.radii.w`。
fn dir_max_radius(blur: &DirBlur) -> usize {
    blur.kernels.iter().map(|k| k.radius).max().unwrap_or(0)
}

/// DIR 化学扩散的中间纹理（规格第 19.3 节）。
enum DirScratch {
    /// 不用模糊。
    None,
    /// 直接卷积：横向一遍的结果。
    Direct(wgpu::Texture),
    Grid(Box<DirGrid>),
}

/// 低分辨率格子的纹理：`rows` 是横向降采样、竖向插值的结果（格子宽、全高），`cells` 是格子（乒乓两张）。
struct DirGrid {
    step: usize,
    rows: [wgpu::Texture; 2],
    cells: [wgpu::Texture; 2],
}

impl DirScratch {
    fn new(device: &wgpu::Device, size: Size, blur: Option<&DirBlur>) -> Self {
        match blur {
            None => Self::None,
            Some(blur) if blur.step == 1 => Self::Direct(create_texture(
                device,
                "film-neg-cbar-h",
                NEGATIVE_FORMAT,
                size,
            )),
            Some(blur) => {
                let (_, width) = spatial::dir_grid(0, size.width, blur.step);
                let (_, height) = spatial::dir_grid(0, size.height, blur.step);
                let texture = |label, size| {
                    std::array::from_fn(|_| create_texture(device, label, NEGATIVE_FORMAT, size))
                };
                Self::Grid(Box::new(DirGrid {
                    step: blur.step,
                    rows: texture("film-neg-dir-rows", Size::new(width, size.height)),
                    cells: texture("film-neg-dir-cells", Size::new(width, height)),
                }))
            }
        }
    }

    /// 现有的纹理够不够这次用（多出来的不释放：拖动 DIR 强度经过 0 时不来回分配）。
    fn fits(&self, blur: Option<&DirBlur>) -> bool {
        match (self, blur) {
            (_, None) => true,
            (Self::Direct(_), Some(blur)) => blur.step == 1,
            (Self::Grid(grid), Some(blur)) => blur.step == grid.step,
            (Self::None, Some(_)) => false,
        }
    }
}

impl NegativeScratch {
    fn new(device: &wgpu::Device, size: Size, blur: Option<&DirBlur>) -> Self {
        Self {
            size,
            e_tex: create_texture(device, "film-neg-e", NEGATIVE_FORMAT, size),
            e_scat_h: create_texture(device, "film-neg-scat-h", NEGATIVE_FORMAT, size),
            log_h_tex: create_texture(device, "film-neg-logh", NEGATIVE_FORMAT, size),
            c0_tex: create_texture(device, "film-neg-c0", NEGATIVE_FORMAT, size),
            dir: DirScratch::new(device, size, blur),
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
    assert!(
        f.halation.is_finite() && (0.0..=HALATION_LIMIT).contains(&f.halation),
        "光晕 {} 超出范围 [0, {HALATION_LIMIT}]",
        f.halation
    );
    assert!(
        f.grain.is_finite() && (0.0..=EFFECT_LIMIT).contains(&f.grain),
        "颗粒强度 {} 超出范围 [0, {EFFECT_LIMIT}]",
        f.grain
    );
    for (name, v) in [("色温", f.temperature), ("色调", f.tint)] {
        assert!(
            v.is_finite() && v.abs() <= WB_LIMIT,
            "{name} {v} 超出范围 ±{WB_LIMIT}"
        );
    }
    let sp = &negative.spatial;
    // 第 19.2 节：叠加增益 g(u) · c_ref（halation = 0 时全是 0，w 也是 0，着色器不碰光晕）。
    let g = spatial::halation_gain(f.halation, sp.halation_weight[0]);
    let hal_w = spatial::halation_color(sp.halation_weight, negative.mono).map(|c| g * c);
    let need_hal = if hal_w.iter().any(|&w| w > 0.0) {
        1.0
    } else {
        0.0
    };
    let curve = curve_params(&negative.curve);
    let is_reversal = if negative.kind == super::stock::StockKind::Reversal {
        1.0
    } else {
        0.0
    };
    let has_donor = if negative.has_donor { 1.0 } else { 0.0 };
    let (donor_w, donor_kappa) = match sp.donor {
        Some(d) => (d.weights, d.kappa),
        None => ([0.0; 3], 1.0),
    };
    let gran_last = (GRANULARITY_POINTS - 1) as f64;
    let gran_scale: [f64; 3] =
        std::array::from_fn(|k| gran_last / negative.granularity.max_density[k]);

    let float_words: [[f64; 4]; 9] = [
        [
            f.exposure.exp2(),
            negative.log_h_ref - MIDDLE_GRAY.log10(),
            DIR_STRENGTH,
            f.grain,
        ],
        [curve[0], curve[1], is_reversal, sp.dir_gamma],
        [
            1.0 / negative.c_max[0],
            1.0 / negative.c_max[1],
            1.0 / negative.c_max[2],
            has_donor,
        ],
        [
            sp.dir_kappa[0],
            sp.dir_kappa[1],
            sp.dir_kappa[2],
            donor_kappa,
        ],
        [hal_w[0], hal_w[1], hal_w[2], need_hal],
        [
            sp.dir_matrix[0][0],
            sp.dir_matrix[0][1],
            sp.dir_matrix[0][2],
            donor_w[0],
        ],
        [
            sp.dir_matrix[1][0],
            sp.dir_matrix[1][1],
            sp.dir_matrix[1][2],
            donor_w[1],
        ],
        [
            sp.dir_matrix[2][0],
            sp.dir_matrix[2][1],
            sp.dir_matrix[2][2],
            donor_w[2],
        ],
        [gran_scale[0], gran_scale[1], gran_scale[2], 0.0],
    ];
    let mut bytes = Vec::with_capacity(NEGATIVE_PARAMS_SIZE as usize);
    for v in float_words.iter().flatten() {
        bytes.extend_from_slice(&(*v as f32).to_le_bytes());
    }
    // 黑白（第 22.2、22.6 节）：x = 这种滤镜的曝光表从第几个分表起（五张首尾相接，每张 3 个分表），
    // y = 单色颗粒。彩色胶片都是 0，着色器的结果和原来逐位相同。
    let (table_base, mono) = if negative.mono {
        (3 * f.bw_filter.index() as u32, 1)
    } else {
        (0, 0)
    };
    for u in [
        tile_origin[0],
        tile_origin[1],
        full_size.width,
        full_size.height,
        table_base,
        mono,
        0,
        0,
    ] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    // 第 27.1 节：入片前白平衡 M_WB 逐行，第一行的 w = 1 表示要做（黑白负片、色温色调都是 0 时为 0，
    // 着色器原样返回，逐位恒等）。
    let wb = (!negative.mono && (f.temperature != 0.0 || f.tint != 0.0))
        .then(|| reference::white_balance_matrix(f.temperature, f.tint));
    let wb_rows: [[f64; 4]; 3] = match wb {
        Some(m) => {
            std::array::from_fn(|k| [m[k][0], m[k][1], m[k][2], if k == 0 { 1.0 } else { 0.0 }])
        }
        None => [[0.0; 4]; 3],
    };
    for v in wb_rows.iter().flatten() {
        bytes.extend_from_slice(&(*v as f32).to_le_bytes());
    }
    // 第 21.1 节：三层各自的 lg H 偏移 lgH_ref + δ_k − lg 0.18（反转片三层锚点；负片、黑白三层相同，
    // 和 l1.y 逐位相同）。
    let offsets = negative.log_h_offsets();
    for v in [offsets[0], offsets[1], offsets[2], 0.0] {
        bytes.extend_from_slice(&(v as f32).to_le_bytes());
    }
    debug_assert_eq!(bytes.len() as u64, NEGATIVE_PARAMS_SIZE);
    bytes
}

/// 光晕低频图 H 的缓存键（第 19.2 节）：H 只依赖光晕统计（照片与光晕网格）、胶片、画幅、负片曝光、色温色调、
/// 黑白镜头滤镜，不含光晕滑块的值（拖光晕时命中，只改叠加增益）。整幅、100% 视口、分块共用。
#[derive(Clone, Debug, PartialEq, Eq)]
struct HalCacheKey {
    /// 光晕源统计的代号（[`GlobalContext::stats_id`]）。
    stats_id: u64,
    stock_id: String,
    /// 黑白负片的镜头滤镜改变 L1（第 22.2 节）。
    bw_filter: BwFilter,
    exposure_bits: u64,
    /// 入片前白平衡改变 L1（第 27.1 节）。
    temperature_bits: u64,
    tint_bits: u64,
    frame: Frame,
    hal_size: Size,
}

/// 正式链路的 DIR 强度：恒按标称 1.0（第 19.3、24.2 节，D-43）。
const DIR_STRENGTH: f64 = 1.0;

/// 负片环节（L1 曝光 → 乳剂散射/光晕 → L2 初始冲洗 → DIR → 物理颗粒，输出 `rgba32float` 染料量 `c`）。
pub struct NegativeStage {
    /// 第 19.2 节：两组统计 → 光晕源 S（`negative.wgsl` 的 `halation_source`）。
    halation_source_pipeline: wgpu::ComputePipeline,
    halation_source_layout: wgpu::BindGroupLayout,
    convolve_h_pipeline: wgpu::ComputePipeline,
    convolve_v_pipeline: wgpu::ComputePipeline,
    convolve_layout: wgpu::BindGroupLayout,
    /// DIR 直接卷积的共享内存版横、竖两遍（`spatial.wgsl` 的 `convolve_h_smem` / `convolve_v_smem`）。
    /// 只在原生端建；wasm32 上是 `None`，一律走 `convolve_h` + 末遍竖向的老路径（D-04 补充，审计第 2 条）。
    dir_smem: Option<DirSmemPipelines>,
    dir_down_h_pipeline: wgpu::ComputePipeline,
    dir_down_v_pipeline: wgpu::ComputePipeline,
    dir_up_v_pipeline: wgpu::ComputePipeline,
    dir_layout: wgpu::BindGroupLayout,
    halation_h_pipeline: wgpu::ComputePipeline,
    halation_v_pipeline: wgpu::ComputePipeline,
    halation_v_mix_pipeline: wgpu::ComputePipeline,
    halation_layout: wgpu::BindGroupLayout,
    halation_mix_layout: wgpu::BindGroupLayout,
    l1_pipeline: wgpu::ComputePipeline,
    l1_layout: wgpu::BindGroupLayout,
    scatter_pipeline: wgpu::ComputePipeline,
    scatter_layout: wgpu::BindGroupLayout,
    /// 最后一遍（DIR 的最后一步 + Phase 4A 物理瓦片 SAT 颗粒），下标是 DIR 走不走低分辨率格子。
    final_layouts: [wgpu::BindGroupLayout; 2],
    final_pipelines: [wgpu::ComputePipeline; 2],
    /// Phase 4A 物理颗粒瓦片 Compute 预生成管线、临时缓冲、两级 GPU 缓存池及 `grain == 0` 占位资源。
    grain_gen: GrainTileGenPipelines,
    grain_bake: GrainBakePipeline,
    grain_gen_scratch: Option<GrainTileGenScratch>,
    grain_tiles: Vec<GpuGrainTile>,
    grain_baked: Vec<GpuBakedGrain>,
    dummy_grain_baked: wgpu::Texture,
    dummy_grain_meta: wgpu::Buffer,
    params: wgpu::Buffer,
    /// 光晕源那一遍用的参数（和 `params` 同一结构，分开存：光晕图和负片环节记在同一次提交里时互不覆盖）。
    hal_params: wgpu::Buffer,
    /// 光晕的三级高斯各一份。
    hal_conv: [wgpu::Buffer; HALATION_GAUSSIANS.len()],
    scatter_conv: wgpu::Buffer,
    dir_conv: wgpu::Buffer,
    /// 单位核（只取中心）：DIR 不用模糊、或竖向已经单独做完时，末遍的竖向卷积绑它，只读一个纹素。
    /// 在 [`NegativeStage::new`] 里一次写好，不再每帧往 `dir_conv` 写单位核。
    identity_conv: wgpu::Buffer,
    dir_params: wgpu::Buffer,
    grain_params: wgpu::Buffer,
    grain_bake_params: wgpu::Buffer,
    /// 按渲染尺寸的中间纹理，每种尺寸一份（最多 [`SCRATCH_SIZES`] 种），最近用过的在后面。
    scratch: Vec<NegativeScratch>,
    hal_scratch: Option<HalScratch>,
    /// 经 [`Stage::prepare_global`] 算好、缓存的光晕低频图 H（整幅、100% 视口、分块共用）。
    external_hal: Option<(HalCacheKey, wgpu::Texture)>,
    /// 最近一次 [`Stage::prepare_global`] 给的统计代号（[`Stage::record`] 拿它核对 `external_hal`；换照片、
    /// 释放缓存时清掉）。
    context_stats_id: Option<u64>,
    /// 没有全图上下文时由输入自算光晕统计（见 [`StandaloneHalation`]），用到才建。
    standalone_hal: Option<StandaloneHalation>,
    /// 最近一次负片环节用的光晕低频图（测试读回比对）。
    #[cfg(test)]
    last_hal: Option<wgpu::Texture>,
    library: Arc<FilmLibrary>,
    loaded: Option<LoadedNegative>,
}

#[cfg(test)]
thread_local! {
    /// 测试用：这个线程上算了几次光晕低频图 H（两组 L1 + ψ + 三级高斯），看缓存命中没有。
    pub(crate) static HALATION_MAP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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

        let halation_source_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("film-halation-source"),
                entries: &[
                    tex_entry(0),
                    tex_entry(1),
                    storage_tex_entry(3, NEGATIVE_FORMAT),
                    uniform_entry(5),
                    ro_storage_entry(7),
                    ro_storage_entry(8),
                ],
            });
        let halation_source_pipeline = make_compute(
            device,
            "film-halation-source",
            &neg_module,
            "halation_source",
            &halation_source_layout,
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
        let convolve_v_pipeline = make_compute(
            device,
            "film-convolve-v",
            &spatial_module,
            "convolve_v",
            &convolve_layout,
        );
        // 只在原生端建共享内存版（核对过先写后读，关掉 naga 的工作组清零，见 spatial.wgsl 末尾的不变量）。
        let dir_smem = (!cfg!(target_arch = "wasm32")).then(|| DirSmemPipelines {
            h: make_compute_no_workgroup_zero(
                device,
                "film-dir-h-smem",
                &spatial_module,
                "convolve_h_smem",
                &convolve_layout,
            ),
            v: make_compute_no_workgroup_zero(
                device,
                "film-dir-v-smem",
                &spatial_module,
                "convolve_v_smem",
                &convolve_layout,
            ),
        });
        let dir_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-dir-grid"),
            entries: &[
                tex_entry(0),
                storage_tex_entry(1, NEGATIVE_FORMAT),
                uniform_entry(6),
            ],
        });
        let dir_pipeline =
            |entry: &str| make_compute(device, entry, &spatial_module, entry, &dir_layout);
        let dir_down_h_pipeline = dir_pipeline("dir_down_h");
        let dir_down_v_pipeline = dir_pipeline("dir_down_v");
        let dir_up_v_pipeline = dir_pipeline("dir_up_v");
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
                ro_storage_entry(8),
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

        let dir_grain_entries = [
            tex_entry(0),
            tex_entry(1),
            tex_entry(2),
            storage_tex_entry(3, NEGATIVE_FORMAT),
            uniform_entry(5),
            uniform_entry(6),
            ro_storage_entry(7),
            ro_storage_entry(8),
            uniform_entry(11),
            uint_tex_array_entry(13),
            ro_storage_entry(14),
        ];
        // 低分辨率格子的那一种：没有卷积核（6），多一个格子参数（12）。
        let final_layouts = [false, true].map(|grid| {
            let entries = dir_grain_entries.map(|e| {
                if grid && e.binding == 6 {
                    uniform_entry(12)
                } else {
                    e
                }
            });
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("film-dir-grain"),
                entries: &entries,
            })
        });
        let final_pipelines = [
            make_compute(
                device,
                "film-dir-grain",
                &neg_module,
                "dir_and_grain",
                &final_layouts[0],
            ),
            make_compute(
                device,
                "film-dir-up-grain",
                &neg_module,
                "dir_up_and_grain",
                &final_layouts[1],
            ),
        ];
        let grain_gen = GrainTileGenPipelines::new(device);
        let grain_bake = GrainBakePipeline::new(device);
        let dummy_grain_baked = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("film-grain-dummy-baked"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: GRAIN_BAKED_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_grain_meta = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("film-grain-dummy-meta"),
            contents: &[0u8; 16],
            usage: wgpu::BufferUsages::STORAGE,
        });

        let make_uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        Self {
            halation_source_pipeline,
            halation_source_layout,
            convolve_h_pipeline,
            convolve_v_pipeline,
            convolve_layout,
            dir_smem,
            dir_down_h_pipeline,
            dir_down_v_pipeline,
            dir_up_v_pipeline,
            dir_layout,
            halation_h_pipeline,
            halation_v_pipeline,
            halation_v_mix_pipeline,
            halation_layout,
            halation_mix_layout,
            l1_pipeline,
            l1_layout,
            scatter_pipeline,
            scatter_layout,
            final_layouts,
            final_pipelines,
            grain_gen,
            grain_bake,
            grain_gen_scratch: None,
            grain_tiles: Vec::new(),
            grain_baked: Vec::new(),
            dummy_grain_baked,
            dummy_grain_meta,
            params: make_uniform("film-negative-params", NEGATIVE_PARAMS_SIZE),
            hal_params: make_uniform("film-halation-params", NEGATIVE_PARAMS_SIZE),
            hal_conv: std::array::from_fn(|_| make_uniform("film-hal-conv", HALATION_PARAMS_SIZE)),
            scatter_conv: make_uniform("film-scatter-conv", CONVOLVE_PARAMS_SIZE),
            dir_conv: make_uniform("film-dir-conv", CONVOLVE_PARAMS_SIZE),
            identity_conv: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("film-identity-conv"),
                contents: &convolve_params_bytes(&[Kernel1D::identity(); 3]),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            dir_params: make_uniform("film-dir-params", DIR_PARAMS_SIZE),
            grain_params: make_uniform("film-grain-params", GRAIN_TILE_PARAMS_SIZE),
            grain_bake_params: make_uniform("film-grain-bake-params", GRAIN_BAKE_PARAMS_SIZE),
            scratch: Vec::new(),
            hal_scratch: None,
            external_hal: None,
            context_stats_id: None,
            standalone_hal: None,
            #[cfg(test)]
            last_hal: None,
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
        if let Some(loaded) = &self.loaded
            && Arc::ptr_eq(&loaded.model, &model)
        {
            return;
        }
        let tables = NegativeTables {
            exposure: storage_buffer_4(device, "film-exposure-table", model.exposure.get()),
            exposure_raw: model
                .exposure
                .raw()
                .map(|raw| storage_buffer_4(device, "film-exposure-table-raw", raw)),
            negative_curve: storage_buffer_pair(
                device,
                "film-negative-curve-and-comp",
                &model.curve.values,
                &model.neutral_comp.values,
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

    /// 在尺寸为 `input.size == output.size` 的区域上运行负片环节（整幅或图块）。`external_hal` 是经
    /// [`Stage::prepare_global`] 算好的光晕低频图 H；没有时（直接调 [`Self::apply`]）由输入自算光晕源统计，
    /// 这时输入必须就是整幅原图（第 19.2 节）。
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
        let grain_recipe = self
            .loaded
            .as_ref()
            .expect("刚刚建好")
            .model
            .grain
            .recipe()
            .clone();
        let px_um = spatial::pixel_um(full_size, state.film.frame);
        let pt = px_um / grain_recipe.texel_um;
        let tex_size = Size::new(output.width(), output.height());
        // 第 19.2 节：光晕低频图 H。没有全图上下文时由输入自算统计（只能整幅）。
        let need_hal = self.halation_gain(state).iter().any(|&g| g > 0.0);
        let hal_map = match (need_hal, external_hal) {
            (false, _) => None,
            (true, Some(map)) => Some(map.clone()),
            (true, None) => {
                assert!(
                    tile_origin == [0, 0] && tex_size == full_size,
                    "分块或 100% 视口渲染之前要先经 prepare_global 给光晕源统计"
                );
                Some(self.standalone_halation_map(gpu, encoder, state, input))
            }
        };
        #[cfg(test)]
        {
            self.last_hal = hal_map.clone();
        }
        // 仅在启用颗粒时惰性生成或复用该卷 GPU 物理 SAT 瓦片与当前像素尺寸预烘焙纹理（`grain == 0.0` 零分配）。
        let grain_pair = (state.film.grain > 0.0).then(|| {
            let tile_idx = self.ensure_grain_tile(gpu, encoder, &grain_recipe);
            let baked_idx = self.ensure_grain_baked(gpu, encoder, tile_idx, pt);
            (tile_idx, baked_idx)
        });

        let loaded = self.loaded.as_ref().expect("刚刚建好");

        let sp = &loaded.model.spatial;
        let scatter_kernels: [Kernel1D; 3] =
            std::array::from_fn(|k| spatial::exp_kernel_1d(sp.scatter_um[k] / px_um));
        let need_scatter = scatter_kernels.iter().any(|k| k.radius > 0);
        let blur = DirBlur::new(sp.dir_sigma_um.map(|s| s / px_um));
        let blur = Some(blur).filter(|b| !b.is_identity());

        match self.scratch.iter().position(|s| s.size == tex_size) {
            Some(pos) => {
                let mut s = self.scratch.remove(pos);
                // 尺寸没变，只是换了 DIR 的算法（换胶片、换画幅）：别的纹理留着用。
                if !s.dir.fits(blur.as_ref()) {
                    s.dir = DirScratch::new(gpu.device, tex_size, blur.as_ref());
                }
                self.scratch.push(s);
            }
            None => {
                if self.scratch.len() == SCRATCH_SIZES {
                    self.scratch.remove(0);
                }
                self.scratch
                    .push(NegativeScratch::new(gpu.device, tex_size, blur.as_ref()));
            }
        }
        let scratch = self.scratch.last().expect("刚刚分配");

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
        if let Some(blur) = &blur {
            gpu.queue
                .write_buffer(&self.dir_conv, 0, &convolve_params_bytes(&blur.kernels));
            if blur.step > 1 {
                gpu.queue.write_buffer(
                    &self.dir_params,
                    0,
                    &dir_params_bytes(blur.step, tile_origin),
                );
            }
        }
        let g = &loaded.model.granularity;
        let px_gain = grain::pixel_gain(g.aperture_um, g.cloud_diameter_um, px_um);
        let baked_step = grain::grain_baked_step(pt);
        gpu.queue.write_buffer(
            &self.grain_params,
            0,
            &grain_tile_params_bytes(pt, px_gain, grain_recipe.channels, baked_step),
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let input_v = view(input);
        let e_v = view(&scratch.e_tex);
        let scat_h_v = view(&scratch.e_scat_h);
        let log_h_v = view(&scratch.log_h_tex);
        let c0_v = view(&scratch.c0_tex);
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
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: loaded.tables.exposure_raw().as_entire_binding(),
                },
            ],
        });
        dispatch(encoder, "film-l1", &self.l1_pipeline, &l1_bg, tex_size);

        // N_hal：大半径片基反射光晕的低频图 H（≤ 512 px 网格，上面准备好了；不用时绑一张不读的纹理）。
        let hal_view = match &hal_map {
            Some(map) => view(map),
            None => e_v.clone(),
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

        // N3：DIR 化学扩散（直接卷积的横向一遍，或低分辨率格子），再是最后一遍（扩散的最后一步 +
        // C_raw^(1) 抑制 + 物理颗粒）。直接卷积半径 ≥ DIR_SMEM_MIN_RADIUS 时（只在原生端），横向改用共享内存版，
        // 竖向也拆成单独的共享内存一遍、写进这时已经空闲的 e_scat_h，末遍只取中心；两条路径输出逐位相同。
        let use_grid = matches!(&blur, Some(b) if b.step > 1);
        let dir_smem = match (&self.dir_smem, &blur) {
            (Some(pipelines), Some(b))
                if b.step == 1 && dir_max_radius(b) >= DIR_SMEM_MIN_RADIUS =>
            {
                Some(pipelines)
            }
            _ => None,
        };
        let c_bar_v = match (&scratch.dir, &blur) {
            (DirScratch::Direct(tmp), Some(_)) => {
                let tmp_v = view(tmp);
                let bg = convolve_bg(
                    gpu.device,
                    &self.convolve_layout,
                    &c0_v,
                    &tmp_v,
                    &self.dir_conv,
                );
                match dir_smem {
                    Some(pipelines) => {
                        let rows = [
                            tex_size.width.div_ceil(DIR_SMEM_RUN),
                            tex_size.height.div_ceil(4),
                        ];
                        dispatch_groups(encoder, "film-dir-h-smem", &pipelines.h, &bg, rows);
                        let bg = convolve_bg(
                            gpu.device,
                            &self.convolve_layout,
                            &tmp_v,
                            &scat_h_v,
                            &self.dir_conv,
                        );
                        let cols = [
                            tex_size.width.div_ceil(4),
                            tex_size.height.div_ceil(DIR_SMEM_RUN),
                        ];
                        dispatch_groups(encoder, "film-dir-v-smem", &pipelines.v, &bg, cols);
                        scat_h_v.clone()
                    }
                    None => {
                        dispatch(
                            encoder,
                            "film-dir-h",
                            &self.convolve_h_pipeline,
                            &bg,
                            tex_size,
                        );
                        tmp_v
                    }
                }
            }
            (DirScratch::Grid(grid), Some(_)) => self.record_dir_grid(gpu, encoder, &c0_v, grid),
            _ => c0_v.clone(),
        };
        let conv_entry = if use_grid {
            buffer_bind(12, &self.dir_params)
        } else if blur.is_none() || dir_smem.is_some() {
            // 不用模糊，或竖向已经单独做完：最后一遍的竖向卷积只取中心（静态单位核）。
            buffer_bind(6, &self.identity_conv)
        } else {
            buffer_bind(6, &self.dir_conv)
        };
        let layout = &self.final_layouts[usize::from(use_grid)];
        let pipeline = &self.final_pipelines[usize::from(use_grid)];
        let (baked_view, meta_buf) = match grain_pair {
            Some((tile_idx, baked_idx)) => (
                baked_grain_view(&self.grain_baked[baked_idx].texture),
                &self.grain_tiles[tile_idx].meta_buf,
            ),
            None => (
                baked_grain_view(&self.dummy_grain_baked),
                &self.dummy_grain_meta,
            ),
        };
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-dir-grain"),
            layout,
            entries: &[
                texture_bind(0, &log_h_v),
                texture_bind(1, &c0_v),
                texture_bind(2, &c_bar_v),
                texture_bind(3, &output_v),
                buffer_bind(5, &self.params),
                conv_entry,
                buffer_bind(7, &loaded.tables.negative_curve),
                buffer_bind(8, &loaded.tables.granularity),
                buffer_bind(11, &self.grain_params),
                texture_bind(13, &baked_view),
                buffer_bind(14, meta_buf),
            ],
        });
        dispatch(encoder, "film-dir-grain", pipeline, &bg, tex_size);
    }

    /// 查找或按需从精确 Q14 `i32` SAT 预烘焙当前帧 `(pt, baked_step)` 的 `R32Uint` 相邻两档打包纹理数组（2 槽 LRU）。
    fn ensure_grain_baked(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        tile_idx: usize,
        pt: f64,
    ) -> usize {
        let recipe = self.grain_tiles[tile_idx].recipe.clone();
        let pt_f32 = pt as f32;
        let pt_bits = pt_f32.to_bits();
        if let Some(pos) = self
            .grain_baked
            .iter()
            .position(|b| b.recipe == recipe && b.pt_bits == pt_bits)
        {
            let last = self.grain_baked.len() - 1;
            if pos != last {
                let entry = self.grain_baked.remove(pos);
                self.grain_baked.push(entry);
            }
            return last;
        }
        let channels = recipe.channels;
        let baked_step = grain::grain_baked_step(pt) as u32;
        let baked_size = (GRAIN_TILE_SIZE as u32) / baked_step;
        // 淘汰最久未用槽位；若通道数与网格尺寸一致则原地复用纹理，避免窗口缩放时反复申请释放。
        let reused_tex = if self.grain_baked.len() >= MAX_GPU_GRAIN_BAKED {
            let old = self.grain_baked.remove(0);
            (old.channels == channels && old.baked_size == baked_size).then_some(old.texture)
        } else {
            None
        };
        let texture = reused_tex
            .unwrap_or_else(|| create_baked_grain_texture(gpu.device, channels, baked_size));

        let mut bake_bytes = Vec::with_capacity(GRAIN_BAKE_PARAMS_SIZE as usize);
        push_vec4(&mut bake_bytes, [pt_f32, 0.0, 0.0, 0.0], f32::to_le_bytes);
        push_vec4(
            &mut bake_bytes,
            [baked_step, baked_size, 0, 0],
            u32::to_le_bytes,
        );
        gpu.queue
            .write_buffer(&self.grain_bake_params, 0, &bake_bytes);

        let out_view = baked_grain_view(&texture);
        let tile = &self.grain_tiles[tile_idx];
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-grain-bake"),
            layout: &self.grain_bake.layout,
            entries: &[
                buffer_bind(0, &self.grain_bake_params),
                buffer_bind(1, &tile.sat_buf),
                buffer_bind(2, &tile.meta_buf),
                texture_bind(3, &out_view),
            ],
        });
        let groups_xy = baked_size.div_ceil(WORKGROUP_SIZE);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("grain-bake-footprint"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.grain_bake.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        // 每个线程算一个步长 3 的 4 元组、拆 3 层写出，z 仍是“通道数 × 6”（GRAIN_BAKE_GROUPS）。
        pass.dispatch_workgroups(groups_xy, groups_xy, (channels * GRAIN_BAKE_GROUPS) as u32);
        drop(pass);

        self.grain_baked.push(GpuBakedGrain {
            recipe,
            pt_bits,
            channels,
            baked_size,
            texture,
        });
        self.grain_baked.len() - 1
    }

    /// 查找或按需在 GPU 上预计算一卷物理颗粒瓦片（LRU 池上限 4 卷，编码进当前 `encoder` 零停顿）。
    fn ensure_grain_tile(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        recipe: &GrainRecipe,
    ) -> usize {
        if let Some(pos) = self.grain_tiles.iter().position(|t| t.recipe == *recipe) {
            let last = self.grain_tiles.len() - 1;
            if pos != last {
                let tile = self.grain_tiles.remove(pos);
                self.grain_tiles.push(tile);
            }
            return last;
        }
        if self.grain_tiles.len() >= MAX_GPU_GRAIN_TILES {
            self.grain_tiles.remove(0);
        }
        let sat_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-tile-sat"),
            size: recipe.sat_buffer_bytes(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let meta_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-tile-meta"),
            size: GRAIN_META_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let scratch = self
            .grain_gen_scratch
            .get_or_insert_with(|| GrainTileGenScratch::new(gpu.device));
        record_grain_tile_gen(
            &self.grain_gen,
            scratch,
            gpu,
            encoder,
            recipe,
            &sat_buf,
            &meta_buf,
        );
        self.grain_tiles.push(GpuGrainTile {
            recipe: recipe.clone(),
            sat_buf,
            meta_buf,
        });
        self.grain_tiles.len() - 1
    }

    /// 规格 19.3：DIR 化学扩散的低分辨率格子：横、竖降采样，格子上横、竖卷积，竖向插值。返回的纹理是格子
    /// 宽、全高，横向插值在最后一遍里做。
    fn record_dir_grid(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        c0: &wgpu::TextureView,
        grid: &DirGrid,
    ) -> wgpu::TextureView {
        let DirGrid { rows, cells, .. } = grid;
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let size = |t: &wgpu::Texture| Size::new(t.width(), t.height());
        let rows_v = rows.each_ref().map(view);
        let cells_v = cells.each_ref().map(view);
        let grid_bg = |src: &wgpu::TextureView, dst: &wgpu::TextureView| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("film-dir-grid"),
                layout: &self.dir_layout,
                entries: &[
                    texture_bind(0, src),
                    texture_bind(1, dst),
                    buffer_bind(6, &self.dir_params),
                ],
            })
        };
        let conv_bg = |src: &wgpu::TextureView, dst: &wgpu::TextureView| {
            convolve_bg(gpu.device, &self.convolve_layout, src, dst, &self.dir_conv)
        };
        let steps = [
            (
                &self.dir_down_h_pipeline,
                grid_bg(c0, &rows_v[0]),
                size(&rows[0]),
            ),
            (
                &self.dir_down_v_pipeline,
                grid_bg(&rows_v[0], &cells_v[0]),
                size(&cells[0]),
            ),
            (
                &self.convolve_h_pipeline,
                conv_bg(&cells_v[0], &cells_v[1]),
                size(&cells[1]),
            ),
            (
                &self.convolve_v_pipeline,
                conv_bg(&cells_v[1], &cells_v[0]),
                size(&cells[0]),
            ),
            (
                &self.dir_up_v_pipeline,
                grid_bg(&cells_v[0], &rows_v[1]),
                size(&rows[1]),
            ),
        ];
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("film-dir-grid"),
            timestamp_writes: None,
        });
        for (pipeline, bind_group, size) in &steps {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            let [x, y] = workgroups(*size);
            pass.dispatch_workgroups(x, y, 1);
        }
        drop(pass);
        let [_, up] = rows_v;
        up
    }

    /// 规格 19.2：这次渲染的叠加增益 g(u) · c_ref（三层）。
    fn halation_gain(&self, state: &EditState) -> [f64; 3] {
        let resolved = self.library.resolve(&state.film.stock, "");
        let Some(sp) = resolved.negative.spatial else {
            return [0.0; 3];
        };
        let mono = resolved.negative.kind.is_bw_negative();
        let g = spatial::halation_gain(state.film.halation, sp.halation_weight[0]);
        spatial::halation_color(sp.halation_weight, mono).map(|c| g * c)
    }

    /// 光晕低频图的缓存键（见 [`HalCacheKey`]）。
    fn hal_key(&self, state: &EditState, stats_id: u64, hal_size: Size) -> HalCacheKey {
        let resolved = self.library.resolve(&state.film.stock, "");
        HalCacheKey {
            stats_id,
            stock_id: resolved.negative.id.clone(),
            bw_filter: state.film.bw_filter,
            exposure_bits: state.film.exposure.to_bits(),
            temperature_bits: state.film.temperature.to_bits(),
            tint_bits: state.film.tint.to_bits(),
            frame: state.film.frame,
            hal_size,
        }
    }

    /// 规格 19.2：由两组统计 `hi`、`lo`（光晕网格那么大）算光晕低频图 H，写进 `out`（同样大）：两组颜色各走一次
    /// L1 取 ψ 得光晕源 S（`halation_source`），再三级高斯（`out` 既是第一级的输入也是最后的输出）。
    fn build_halation(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        hi: &wgpu::Texture,
        lo: &wgpu::Texture,
        out: &wgpu::Texture,
    ) {
        let hal_size = Size::new(out.width(), out.height());
        assert_eq!(
            (hi.width(), hi.height(), lo.width(), lo.height()),
            (
                hal_size.width,
                hal_size.height,
                hal_size.width,
                hal_size.height
            ),
            "光晕源统计和光晕图的尺寸不同"
        );
        self.load(gpu.device, &state.film.stock);
        if self.hal_scratch.as_ref().is_none_or(|h| h.size != hal_size) {
            self.hal_scratch = Some(HalScratch::new(gpu.device, hal_size));
        }
        let loaded = self.loaded.as_ref().expect("刚刚建好");
        let hal = self.hal_scratch.as_ref().expect("刚刚分配");
        gpu.queue.write_buffer(
            &self.hal_params,
            0,
            &negative_params_bytes(&loaded.model, state, hal_size, [0, 0]),
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let (hi_v, lo_v, out_v, tmp_v) = (view(hi), view(lo), view(out), view(&hal.tmp));
        let level_v = hal.levels.each_ref().map(view);
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-halation-source"),
            layout: &self.halation_source_layout,
            entries: &[
                texture_bind(0, &hi_v),
                texture_bind(1, &lo_v),
                texture_bind(3, &out_v),
                buffer_bind(5, &self.hal_params),
                buffer_bind(7, &loaded.tables.exposure),
                buffer_bind(8, loaded.tables.exposure_raw()),
            ],
        });
        dispatch(
            encoder,
            "film-halation-source",
            &self.halation_source_pipeline,
            &bg,
            hal_size,
        );
        let radius_px =
            loaded.model.spatial.halation_radius_um / spatial::pixel_um(hal_size, state.film.frame);
        self.record_halation_blur(
            gpu, encoder, radius_px, hal_size, &out_v, &tmp_v, &level_v, &out_v,
        );
        #[cfg(test)]
        HALATION_MAP_BUILDS.with(|n| n.set(n.get() + 1));
    }

    /// 没有全图上下文时：把整幅输入 `input`（工作空间线性 RGB）当原图自算光晕源统计，再算光晕低频图。
    fn standalone_halation_map(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
    ) -> wgpu::Texture {
        let hal_size = spatial::halation_size(Size::new(input.width(), input.height()));
        if self
            .standalone_hal
            .as_ref()
            .is_none_or(|s| s.size != hal_size)
        {
            let transform = match self.standalone_hal.take() {
                Some(old) => old.transform,
                None => InputTransform::new(gpu.device, &SourceColorSpace::linear_rec2020()),
            };
            self.standalone_hal = Some(StandaloneHalation {
                transform,
                size: hal_size,
                hi: InputTransform::create_stats_output(gpu.device, hal_size),
                lo: InputTransform::create_stats_output(gpu.device, hal_size),
                map: create_texture(gpu.device, "film-neg-hal-map", NEGATIVE_FORMAT, hal_size),
            });
        }
        let sa = self.standalone_hal.as_ref().expect("刚刚建好");
        sa.transform
            .halation_stats(gpu.device, encoder, input, &sa.hi, &sa.lo);
        let (hi, lo, map) = (sa.hi.clone(), sa.lo.clone(), sa.map.clone());
        self.build_halation(gpu, encoder, state, &hi, &lo, &map);
        map
    }

    /// 规格 19.2：光晕低频图。`src` 是光晕网格上的光晕源 S；三级高斯各横、竖一遍，前两级的结果留在
    /// `levels`，最后一遍把三级按权重加起来写进 `out`（`tmp` 是横向的中间结果，都是光晕网格大小）。`src` 只在
    /// 第一级横向读、`out` 只在最后一遍写，两者可以是同一张。
    #[allow(clippy::too_many_arguments)]
    fn record_halation_blur(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        radius_px: f64,
        hal_size: Size,
        src: &wgpu::TextureView,
        tmp: &wgpu::TextureView,
        levels: &[wgpu::TextureView; 2],
        out: &wgpu::TextureView,
    ) {
        let kernels = spatial::halation_kernels(radius_px);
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
    pub(super) fn grain_params_buffer(&self) -> &wgpu::Buffer {
        &self.grain_params
    }

    #[cfg(test)]
    pub(super) fn latest_grain_tile(&self) -> Option<(&wgpu::Buffer, &wgpu::Buffer)> {
        self.grain_tiles.last().map(|t| (&t.sat_buf, &t.meta_buf))
    }

    #[cfg(test)]
    pub(super) fn latest_grain_baked(&self) -> Option<wgpu::TextureView> {
        self.grain_baked
            .last()
            .map(|b| baked_grain_view(&b.texture))
    }

    #[cfg(test)]
    pub(super) fn grain_tile_count(&self) -> usize {
        self.grain_tiles.len()
    }

    #[cfg(test)]
    pub(super) fn grain_baked_count(&self) -> usize {
        self.grain_baked.len()
    }

    #[cfg(test)]
    pub(super) fn has_grain_gen_scratch(&self) -> bool {
        self.grain_gen_scratch.is_some()
    }

    #[cfg(test)]
    pub(super) fn scratch(&self) -> Option<&NegativeScratch> {
        self.scratch.last()
    }

    /// 最近一次负片环节用的光晕低频图（不用光晕时是 `None`）。
    #[cfg(test)]
    pub(super) fn halation_map(&self) -> Option<&wgpu::Texture> {
        self.last_hal.as_ref()
    }
}

fn make_compute(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    make_compute_with(device, label, module, entry, layout, true)
}

/// 同 [`make_compute`]，但在原生后端关掉 naga 的工作组共享内存清零。
///
/// naga 30 的 MSL、HLSL 后端（以及不支持 Vulkan 1.3 的 SPIR-V 驱动）只让 0 号线程把整块
/// `var<workgroup>` 清零，共享数组大时慢一到两个数量级（2026-12-03 引擎性能审计第 2、3 条）。
/// **只给逐个核对过“全体线程先写满整个 `var<workgroup>` 数组、过屏障再读”的入口用**，
/// 并在对应 WGSL 里写明这条不变量；新加的共享内存入口默认仍走 [`make_compute`] 清零，
/// 免得忘写初始化时原生端读到垃圾、Web 端（浏览器强制清零）却复现不了。
fn make_compute_no_workgroup_zero(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    make_compute_with(device, label, module, entry, layout, false)
}

fn make_compute_with(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: &wgpu::BindGroupLayout,
    zero_initialize_workgroup_memory: bool,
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
        compilation_options: wgpu::PipelineCompilationOptions {
            zero_initialize_workgroup_memory,
            ..Default::default()
        },
        cache: None,
    })
}

fn texture_bind(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn buffer_bind(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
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

/// 按给定的工作组数调度（共享内存卷积的工作组不是 8×8）。
fn dispatch_groups(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::ComputePipeline,
    bg: &wgpu::BindGroup,
    [x, y]: [u32; 2],
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bg, &[]);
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
        let px_um = spatial::pixel_um(params.geometry.size, params.state.film.frame);
        let scatter_r = sp
            .scatter_um
            .iter()
            .map(|&r| spatial::exp_kernel_1d(r / px_um).radius)
            .max()
            .unwrap_or(0);
        let dir_r = DirBlur::new(sp.dir_sigma_um.map(|s| s / px_um)).halo();
        (scatter_r + dir_r) as u32
    }

    fn prepare_global(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        context: &GlobalContext<'_>,
    ) {
        self.context_stats_id = Some(context.stats_id);
        if !self.halation_gain(state).iter().any(|&g| g > 0.0) {
            return;
        }
        let hal_size = Size::new(context.halation_hi.width(), context.halation_hi.height());
        let key = self.hal_key(state, context.stats_id, hal_size);
        if self.external_hal.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let map = self
            .external_hal
            .take()
            .map(|(_, t)| t)
            .filter(|t| (t.width(), t.height()) == (hal_size.width, hal_size.height))
            .unwrap_or_else(|| {
                create_texture(gpu.device, "film-neg-hal-map", NEGATIVE_FORMAT, hal_size)
            });
        self.build_halation(
            gpu,
            encoder,
            state,
            context.halation_hi,
            context.halation_lo,
            &map,
        );
        self.external_hal = Some((key, map));
    }

    fn clear_global(&mut self) {
        self.external_hal = None;
        self.context_stats_id = None;
    }

    fn release_caches(&mut self) {
        self.grain_tiles.clear();
        self.grain_baked.clear();
        self.grain_gen_scratch = None;
        self.scratch.clear();
        self.hal_scratch = None;
        self.external_hal = None;
        self.context_stats_id = None;
        self.standalone_hal = None;
        self.loaded = None;
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        // 只用和最近一次 prepare_global 的统计代号、这次参数都对得上的那张；对不上（没调 prepare_global，或者
        // 统计换了）时整幅渲染自算、分块和 100% 视口报错。
        let hal_size = spatial::halation_size(params.geometry.size);
        let ext = self.context_stats_id.and_then(|stats_id| {
            let key = self.hal_key(params.state, stats_id, hal_size);
            self.external_hal
                .as_ref()
                .and_then(|(cached, map)| (*cached == key).then(|| map.clone()))
        });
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
// 印放 / 反转片直扫环节（L3–L5 或反转片 L5）
// ---------------------------------------------------------------------------

pub(super) enum PrintTables {
    Optical {
        print: wgpu::Buffer,
        paper_curve: wgpu::Buffer,
        scan: wgpu::Buffer,
    },
    DirectScan {
        scan: wgpu::Buffer,
    },
    /// 黑白（第 22.7 节）：号数表，每条 [`GRADE_TABLE_POINTS`] 个相纸密度，每个 vec4 存 4 个。
    Bw {
        grades: wgpu::Buffer,
    },
    /// 彩色负片底片直扫（第 23 节）：33³ 四面体去串色表 `unmix`（复用 binding 3）。
    DirectNegScan {
        unmix: wgpu::Buffer,
    },
}

struct LoadedPrint {
    model: Arc<FilmModel>,
    tables: PrintTables,
}

pub(super) fn print_params_bytes(model: &FilmModel, params: &FilmParams) -> Vec<u8> {
    for (name, value, limit) in [
        ("反差", params.contrast, TONE_LIMIT),
        ("高光", params.highlights, TONE_LIMIT),
        ("阴影", params.shadows, TONE_LIMIT),
        ("色彩", params.saturation, TONE_LIMIT),
    ] {
        assert!(
            value.is_finite() && value.abs() <= limit,
            "{name} {value} 超出范围 ±{limit}"
        );
    }
    assert!(
        params.color_depth.is_finite() && (0.0..=COLOR_DEPTH_LIMIT).contains(&params.color_depth),
        "色彩深度 {} 超出范围 [0, {COLOR_DEPTH_LIMIT}]",
        params.color_depth
    );
    // 第 27.2、27.3 节：影调和色彩的 uniform（旁路时 w / z 是 0，着色器原样走原来的路，逐位不变）。
    let adjust = reference::PrintAdjust::from_params(model, params);
    let tone_hs = match &adjust.tone {
        Some(t) => [t.gamma, t.alpha_h, t.alpha_s, 1.0],
        None => [1.0, 0.0, 0.0, 0.0],
    };
    let tone_flags = match &adjust.color {
        Some(c) => [c.saturation, c.depth, 1.0, reference::COLOR_DEPTH_CHROMA],
        None => [1.0, 0.0, 0.0, reference::COLOR_DEPTH_CHROMA],
    };
    let mut tone_mid = [0.0, 0.0, 0.0, reference::TONE_KNEE];
    let (paper_word, offsets_word, print_lo, print_scale, scan_lo, scan_scale, rows) = match &model
        .output
    {
        PrintOutput::Optical(opt) => {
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
            let paper = curve_params(&opt.paper_curve);
            let offsets = reference::print_offsets(model, params);
            let (print_lo, print_scale) = lut_params(&opt.print);
            tone_mid = [
                opt.mid_log_h[0],
                opt.mid_log_h[1],
                opt.mid_log_h[2],
                reference::TONE_KNEE,
            ];
            let (scan_lo, scan_scale) = lut_params(&model.scan);
            let rows: [[f64; 4]; 3] = std::array::from_fn(|k| {
                let m = model.xyz_to_rgb[k];
                let w = model.white_rgb[k];
                [m[0] / w, m[1] / w, m[2] / w, 0.0]
            });
            (
                [paper[0], paper[1], 0.0, 0.0],
                [offsets[0], offsets[1], offsets[2], 0.0],
                print_lo,
                print_scale,
                scan_lo,
                scan_scale,
                rows,
            )
        }
        PrintOutput::DirectScan => {
            tone_mid[3] = reference::TONE_KNEE_REVERSAL;
            let (scan_lo, scan_scale) = lut_params(&model.scan);
            let rows: [[f64; 4]; 3] = std::array::from_fn(|k| {
                let m = model.xyz_to_rgb[k];
                let w = model.white_rgb[k];
                [m[0] / w, m[1] / w, m[2] / w, 0.0]
            });
            (
                [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], scan_lo, scan_scale, rows,
            )
        }
        PrintOutput::Bw(bw) => {
            assert!(
                params.print_exposure.is_finite() && params.print_exposure.abs() <= EXPOSURE_LIMIT,
                "印放曝光 {} 超出范围 ±{EXPOSURE_LIMIT}",
                params.print_exposure
            );
            assert!(
                params.bw_grade.is_finite(),
                "反差号数 {} 不是有限数",
                params.bw_grade
            );
            let offsets = reference::print_offsets(model, params);
            let (k, t) = grade_taps(&bw.table.grades, offsets[1]);
            let [lo, hi] = bw.table.range;
            let (scale, flare) = bw.surface.scale_and_flare();
            (
                [lo, (GRADE_TABLE_POINTS - 1) as f64 / (hi - lo), 0.0, 0.0],
                [offsets[0], k as f64, t, 0.0],
                [0.0; 4],
                [0.0; 4],
                [scale, flare, 0.0, 0.0],
                [0.0; 4],
                [[0.0; 4]; 3],
            )
        }
        PrintOutput::DirectNegScan(dns) => {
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
            let offsets = reference::print_offsets(model, params);
            let (print_lo, print_scale) = lut_params(&dns.unmix);
            let rows: [[f64; 4]; 3] = std::array::from_fn(|k| {
                let m = dns.srgb_to_2020[k];
                [m[0], m[1], m[2], 0.0]
            });
            // 第 27.2 节：影调在 d_rel = d − δ 上，黑点补偿按影调后的片基重算。
            tone_mid = [
                dns.deltas[0],
                dns.deltas[1],
                dns.deltas[2],
                reference::TONE_KNEE,
            ];
            let (y_base, inv_span) = match &adjust.tone {
                Some(tone) => dns.toned_black_point(tone),
                None => (dns.y_base, dns.inv_span),
            };
            (
                [
                    dns.profile.gamma() * std::f64::consts::LOG2_10,
                    S_CURVE_A0,
                    0.0,
                    0.0,
                ],
                [offsets[0], offsets[1], offsets[2], 0.0],
                print_lo,
                print_scale,
                [y_base[0], y_base[1], y_base[2], 0.0],
                [inv_span[0], inv_span[1], inv_span[2], 0.0],
                rows,
            )
        }
    };
    let words: [[f64; 4]; 12] = [
        paper_word,
        offsets_word,
        print_lo,
        print_scale,
        scan_lo,
        scan_scale,
        rows[0],
        rows[1],
        rows[2],
        tone_mid,
        tone_hs,
        tone_flags,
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

/// 反转片直扫绑定组布局（D-39）：0 输入纹理，1 输出纹理，2 参数，5 扫描表（不分配印放表与相纸曲线）；`probe` 加 6。
pub(super) fn reversal_bind_group_layout(
    device: &wgpu::Device,
    probe: bool,
) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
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
        label: Some("film-reversal-scan"),
        entries: &entries,
    })
}

/// 黑白印放绑定组布局（第 22.7 节）：0 输入纹理，1 输出纹理，2 参数，4 号数表；`probe` 加 6。
pub(super) fn bw_bind_group_layout(device: &wgpu::Device, probe: bool) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
        ro_storage_entry(4),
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
        label: Some("film-bw-print"),
        entries: &entries,
    })
}

/// 彩色负片底片直扫绑定组布局（第 23 节）：0 输入纹理，1 输出纹理，2 参数，3 去串色表（33³）；`probe` 加 6。
pub(super) fn direct_neg_bind_group_layout(
    device: &wgpu::Device,
    probe: bool,
) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
        ro_storage_entry(3),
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
        label: Some("film-direct-neg-scan"),
        entries: &entries,
    })
}

/// 号数表（第 22.7 节）：每条 [`GRADE_TABLE_POINTS`] 个相纸密度，按号数一条接一条，每个 vec4 存 4 个。
fn grade_buffer(device: &wgpu::Device, values: &[f64]) -> wgpu::Buffer {
    assert_eq!(values.len() % 4, 0);
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|&d| (d as f32).to_le_bytes())
        .collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("film-bw-grades"),
        contents: &bytes,
        usage: wgpu::BufferUsages::STORAGE,
    })
}

/// 印放/直扫环节（负片：L3 印放 → L4 相纸冲洗 → L5 扫描，或底片直扫；反转片：直接 L5 透射扫描 + 高光肩部；
/// 黑白：一维印放 → 号数插值 → 中性反射，输出 `rgba32float` 工作空间 RGB）。
pub struct PrintStage {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    reversal_pipeline: wgpu::ComputePipeline,
    reversal_layout: wgpu::BindGroupLayout,
    bw_pipeline: wgpu::ComputePipeline,
    bw_layout: wgpu::BindGroupLayout,
    direct_neg_pipeline: wgpu::ComputePipeline,
    direct_neg_layout: wgpu::BindGroupLayout,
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
        let reversal_layout = reversal_bind_group_layout(device, false);
        let reversal_pipeline = make_compute(
            device,
            "film-reversal-scan",
            &module,
            "reversal_scan",
            &reversal_layout,
        );
        let bw_layout = bw_bind_group_layout(device, false);
        let bw_pipeline = make_compute(
            device,
            "film-bw-print",
            &module,
            "bw_print_stage",
            &bw_layout,
        );
        let direct_neg_layout = direct_neg_bind_group_layout(device, false);
        let direct_neg_pipeline = make_compute(
            device,
            "film-direct-neg-scan",
            &module,
            "direct_neg_scan",
            &direct_neg_layout,
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-print-params"),
            size: PRINT_PARAMS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            reversal_pipeline,
            reversal_layout,
            bw_pipeline,
            bw_layout,
            direct_neg_pipeline,
            direct_neg_layout,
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

    pub fn load(
        &mut self,
        device: &wgpu::Device,
        negative: &str,
        paper: &str,
        surface: super::PrintSurface,
    ) {
        let resolved = self.library.resolve_with_surface(negative, paper, surface);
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
        let prev = self.loaded.take();
        let tables = match &model.output {
            PrintOutput::Optical(opt) => {
                // 只换负片时复用 paper_curve 与 scan；只换纸面时复用 paper_curve（甚至 print）。
                let (reused_print, reused_curve, reused_scan) = prev
                    .and_then(|loaded| match (loaded.tables, &loaded.model.output) {
                        (
                            PrintTables::Optical {
                                print,
                                paper_curve,
                                scan,
                            },
                            PrintOutput::Optical(old),
                        ) => {
                            let same_print =
                                loaded.model.negative == model.negative && old.paper == opt.paper;
                            let same_curve = Arc::ptr_eq(&old.paper_curve, &opt.paper_curve);
                            let same_scan = Arc::ptr_eq(&loaded.model.scan, &model.scan);
                            Some((
                                same_print.then_some(print),
                                same_curve.then_some(paper_curve),
                                same_scan.then_some(scan),
                            ))
                        }
                        _ => None,
                    })
                    .unwrap_or((None, None, None));
                PrintTables::Optical {
                    print: reused_print.unwrap_or_else(|| {
                        storage_buffer(device, "film-print-table", &opt.print.nodes)
                    }),
                    paper_curve: reused_curve.unwrap_or_else(|| {
                        storage_buffer(device, "film-paper-curve", &opt.paper_curve.values)
                    }),
                    scan: reused_scan.unwrap_or_else(|| {
                        storage_buffer(device, "film-scan-table", &model.scan.nodes)
                    }),
                }
            }
            PrintOutput::DirectScan => PrintTables::DirectScan {
                scan: storage_buffer(device, "film-scan-table", &model.scan.nodes),
            },
            PrintOutput::Bw(bw) => {
                // 只换负片时号数表不变，沿用已经传上去的。
                let reused = prev.and_then(|loaded| match (loaded.tables, &loaded.model.output) {
                    (PrintTables::Bw { grades }, PrintOutput::Bw(old))
                        if Arc::ptr_eq(&old.table, &bw.table) =>
                    {
                        Some(grades)
                    }
                    _ => None,
                });
                PrintTables::Bw {
                    grades: reused.unwrap_or_else(|| grade_buffer(device, &bw.table.values)),
                }
            }
            PrintOutput::DirectNegScan(dns) => {
                // 同一款负片切换「标准 ↔ 柔顺」直扫时 33³ 去串色表完全相同，沿用已上传缓冲。
                let reused = prev.and_then(|loaded| match (loaded.tables, &loaded.model.output) {
                    (PrintTables::DirectNegScan { unmix }, PrintOutput::DirectNegScan(old))
                        if Arc::ptr_eq(&old.unmix, &dns.unmix) =>
                    {
                        Some(unmix)
                    }
                    _ => None,
                });
                PrintTables::DirectNegScan {
                    unmix: reused.unwrap_or_else(|| {
                        storage_buffer(device, "film-direct-neg-unmix", &dns.unmix.nodes)
                    }),
                }
            }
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
        self.load(
            gpu.device,
            &state.film.stock,
            self.library.print_paper_id(state),
            state.print.surface,
        );
        let loaded = self.loaded.as_ref().expect("刚刚建好");
        gpu.queue.write_buffer(
            &self.params,
            0,
            &print_params_bytes(&loaded.model, &FilmParams::from_state(state)),
        );
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let size = Size::new(output.width(), output.height());
        match &loaded.tables {
            PrintTables::Optical {
                print,
                paper_curve,
                scan,
            } => {
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("film-print"),
                    layout: &self.layout,
                    entries: &[
                        texture_bind(0, &input_view),
                        texture_bind(1, &output_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(3, print),
                        buffer_bind(4, paper_curve),
                        buffer_bind(5, scan),
                    ],
                });
                dispatch(encoder, "film-print", &self.pipeline, &bind_group, size);
            }
            PrintTables::DirectScan { scan } => {
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("film-reversal-scan"),
                    layout: &self.reversal_layout,
                    entries: &[
                        texture_bind(0, &input_view),
                        texture_bind(1, &output_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(5, scan),
                    ],
                });
                dispatch(
                    encoder,
                    "film-reversal-scan",
                    &self.reversal_pipeline,
                    &bind_group,
                    size,
                );
            }
            PrintTables::Bw { grades } => {
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("film-bw-print"),
                    layout: &self.bw_layout,
                    entries: &[
                        texture_bind(0, &input_view),
                        texture_bind(1, &output_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(4, grades),
                    ],
                });
                dispatch(
                    encoder,
                    "film-bw-print",
                    &self.bw_pipeline,
                    &bind_group,
                    size,
                );
            }
            PrintTables::DirectNegScan { unmix } => {
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("film-direct-neg-scan"),
                    layout: &self.direct_neg_layout,
                    entries: &[
                        texture_bind(0, &input_view),
                        texture_bind(1, &output_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(3, unmix),
                    ],
                });
                dispatch(
                    encoder,
                    "film-direct-neg-scan",
                    &self.direct_neg_pipeline,
                    &bind_group,
                    size,
                );
            }
        }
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

    fn release_caches(&mut self) {
        self.loaded = None;
    }
}
