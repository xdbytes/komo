//! 胶片环节的 GPU 版本：按 D-21 / D-50 拆分为 [`NegativeStage`]（L1–L2，含光学散射、光晕与 DIR，
//! 输出 `rgba32float` 负片染料量 `c`）与 [`PrintStage`]（L3–L5、影调/色彩/曲线及末尾双尺度结构颗粒，
//! 输出 `rgba32float` 工作空间线性 RGB）。
//!
//! 换胶片、相纸时在 CPU 上按 f64 建表，存成 f32 上传；拖曝光、印放参数时只写参数缓冲。
//! [`NegativeStage`] 声明 `[film]`（不含 `[grain]`）为缓存键，切颗粒档位与拖印放参数时跳过它直接跑 [`PrintStage`]。

use std::borrow::Cow;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use super::bw::{BwFilter, GRADE_TABLE_POINTS, grade_taps};
use super::curve::{ToneCurve, ToneCurveLut};
use super::direct_scan::S_CURVE_A0;
use super::grain::{
    self, GRAIN_PARAMS_SIZE, GrainConfig, GrainGpuKernels, GrainRoughness, GrainTone,
};
use super::library::FilmLibrary;
use super::model::{
    DYE_CURVE_POINTS, DyeCurve, FilmModel, Lut3, MIDDLE_GRAY, NegativeModel, PrintOutput,
};
use super::reference::{
    self, COLOR_DEPTH_LIMIT, EXPOSURE_LIMIT, FILTER_LIMIT, FilmParams, HALATION_LIMIT, TONE_LIMIT,
    WB_LIMIT,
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
/// 印放着色器源码。
pub(super) const PRINT_SHADER_SOURCE: &str = include_str!("print.wgsl");
/// 成片域双尺度结构颗粒着色器源码（D-50、D-56）。
pub(super) const GRAIN_SHADER_SOURCE: &str = include_str!("grain.wgsl");

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
pub(super) const WORKGROUP_SIZE: u32 = 8;

/// `NegativeParams` 的大小：13 个 vec4（208 字节）。
const NEGATIVE_PARAMS_SIZE: u64 = 13 * 16;
/// `ConvolveParams` 的大小：1 个 vec4<u32> + 65 个 vec4<f32>（1056 字节）。
const CONVOLVE_PARAMS_SIZE: u64 = (1 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `HalationParams` 的大小：2 个 vec4 + 65 个 vec4<f32>（1072 字节）。
const HALATION_PARAMS_SIZE: u64 = (2 + MAX_KERNEL_RADIUS as u64 + 1) * 16;
/// `DirParams` 的大小：3 个 vec4 + 降采样 32 个、插值 8 个 vec4<f32>。
const DIR_PARAMS_SIZE: u64 = (3 + 4 * DIR_MAX_STEP as u64 + DIR_MAX_STEP as u64) * 16;
/// `PrintParams` 的大小：13 个 vec4（208 字节）。
const PRINT_PARAMS_SIZE: u64 = 13 * 16;

impl FilmParams {
    /// 编辑状态里胶片环节读的那几项（第 1.2、19、27 节）。DIR 恒按标称 1.0（D-43）。
    pub fn from_state(state: &EditState) -> Self {
        Self {
            exposure: state.film.effective_exposure(),
            temperature: state.film.temperature,
            tint: state.film.tint,
            halation: state.film.halation,
            grain: state.grain,
            print_exposure: state.print.exposure,
            filters: [state.print.cyan, state.print.magenta, state.print.yellow],
            bw_filter: state.film.bw_filter,
            bw_grade: state.print.bw_grade,
            contrast: state.tone.contrast,
            highlights: state.tone.highlights,
            shadows: state.tone.shadows,
            saturation: state.tone.saturation,
            color_depth: state.tone.color_depth,
            curve: state.curve.clone(),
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

// ---------------------------------------------------------------------------
// 负片环节（L1 曝光 → 散射/光晕 → L2 初始冲洗 → DIR）
// ---------------------------------------------------------------------------

pub(super) struct NegativeTables {
    pub exposure: wgpu::Buffer,
    /// 前 4096 项为中灰曲线 `C_gray`，后 4096 项为前向中性补偿表 `N_j`（第 24.2、24.3 节）。
    pub negative_curve: wgpu::Buffer,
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

/// 没有经 [`Stage::prepare_global`] 拿到光晕输入时（直接调 [`NegativeStage::apply`]：输入就是整幅原图），
/// 复用 [`InputTransform`]（线性 Rec.2020 单位矩阵）把输入面积平均缩到光晕网格；输入本身 ≤ 512 px 时零降采样。
struct StandaloneHalation {
    transform: Option<InputTransform>,
    size: Size,
    downsampled: Option<wgpu::Texture>,
    map: wgpu::Texture,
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
        f.base_exposure.is_finite() && f.base_exposure.abs() <= EXPOSURE_LIMIT,
        "负片测光基准曝光 {} 超出范围 ±{EXPOSURE_LIMIT}",
        f.base_exposure
    );
    assert!(
        f.exposure.is_finite() && f.exposure.abs() <= EXPOSURE_LIMIT,
        "负片曝光 {} 超出范围 ±{EXPOSURE_LIMIT}",
        f.exposure
    );
    let effective_exposure = f.effective_exposure();
    assert!(
        f.halation.is_finite() && (0.0..=HALATION_LIMIT).contains(&f.halation),
        "光晕 {} 超出范围 [0, {HALATION_LIMIT}]",
        f.halation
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
    let donor_w = sp.donor.map_or([0.0; 3], |d| d.weights);

    let float_words: [[f64; 4]; 7] = [
        [
            effective_exposure.exp2(),
            negative.log_h_ref - MIDDLE_GRAY.log10(),
            DIR_STRENGTH,
            0.0,
        ],
        [curve[0], curve[1], is_reversal, 0.0],
        [
            1.0 / negative.c_max[0],
            1.0 / negative.c_max[1],
            1.0 / negative.c_max[2],
            has_donor,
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
    ];
    let mut bytes = Vec::with_capacity(NEGATIVE_PARAMS_SIZE as usize);
    for v in float_words.iter().flatten() {
        bytes.extend_from_slice(&(*v as f32).to_le_bytes());
    }
    // 黑白（第 22.2 节）：x = 这种滤镜的曝光表从第几个分表起（五张首尾相接，每张 3 个分表）。
    let table_base = if negative.mono {
        3 * f.bw_filter.index() as u32
    } else {
        0
    };
    for u in [
        tile_origin[0],
        tile_origin[1],
        full_size.width,
        full_size.height,
        table_base,
        0,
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
    /// 光晕低分辨率输入的代号（[`GlobalContext::halation_id`]）。
    halation_id: u64,
    stock_id: String,
    /// 黑白负片的镜头滤镜改变 L1（第 22.2 节）。
    bw_filter: BwFilter,
    exposure_bits: u64,
    /// 入片前白平衡改变 L1（第 27.1 节）。
    temperature_bits: u64,
    tint_bits: u64,
    hal_size: Size,
}

/// 正式链路的 DIR 强度：恒按标称 1.0（第 19.3、24.2 节，D-43）。
const DIR_STRENGTH: f64 = 1.0;

/// 负片环节（L1 曝光 → 乳剂散射/光晕 → L2 初始冲洗 → DIR → 物理颗粒，输出 `rgba32float` 染料量 `c`）。
pub struct NegativeStage {
    /// 第 19.2 节：单张 ≤ 512 px 面积平均线性 RGB → 光晕源 S（`negative.wgsl` 的 `halation_source`）。
    halation_source_pipeline: wgpu::ComputePipeline,
    halation_source_layout: wgpu::BindGroupLayout,
    convolve_h_pipeline: wgpu::ComputePipeline,
    convolve_v_pipeline: wgpu::ComputePipeline,
    convolve_layout: wgpu::BindGroupLayout,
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
    /// 最后一遍（DIR 的最后一步 + 前向中性补偿），下标 0 = 直接卷积、1 = 低分辨率格子。
    final_layouts: [wgpu::BindGroupLayout; 2],
    final_pipelines: [wgpu::ComputePipeline; 2],
    params: wgpu::Buffer,
    /// 光晕源那一遍用的参数（和 `params` 同一结构，分开存：光晕图和负片环节记在同一次提交里时互不覆盖）。
    hal_params: wgpu::Buffer,
    /// 光晕的三级高斯各一份。
    hal_conv: [wgpu::Buffer; HALATION_GAUSSIANS.len()],
    scatter_conv: wgpu::Buffer,
    dir_conv: wgpu::Buffer,
    dir_params: wgpu::Buffer,
    /// 按渲染尺寸的中间纹理，每种尺寸一份（最多 [`SCRATCH_SIZES`] 种），最近用过的在后面。
    scratch: Vec<NegativeScratch>,
    hal_scratch: Option<HalScratch>,
    /// 经 [`Stage::prepare_global`] 算好、缓存的光晕低频图 H（整幅、100% 视口、分块共用）。
    external_hal: Option<(HalCacheKey, wgpu::Texture)>,
    /// 最近一次 [`Stage::prepare_global`] 给的光晕输入代号（[`Stage::record`] 拿它核对 `external_hal`；换照片、
    /// 释放缓存时清掉）。
    context_halation_id: Option<u64>,
    /// 没有全图上下文时由输入自算光晕图（见 [`StandaloneHalation`]），用到才建。
    standalone_hal: Option<StandaloneHalation>,
    /// 最近一次负片环节用的光晕低频图（测试读回比对）。
    #[cfg(test)]
    last_hal: Option<wgpu::Texture>,
    library: Arc<FilmLibrary>,
    loaded: Option<LoadedNegative>,
}

#[cfg(test)]
thread_local! {
    /// 测试用：这个线程上算了几次光晕低频图 H（单次 L1 + ψ + 三级高斯），看缓存命中没有。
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
                    storage_tex_entry(3, NEGATIVE_FORMAT),
                    uniform_entry(5),
                    ro_storage_entry(7),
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

        let dir_develop_entries = [
            tex_entry(0),
            tex_entry(1),
            tex_entry(2),
            storage_tex_entry(3, NEGATIVE_FORMAT),
            uniform_entry(5),
            uniform_entry(6),
            ro_storage_entry(7),
        ];
        // 低分辨率格子的那一种：没有卷积核（6），多一个格子参数（12）。
        let final_layouts = [false, true].map(|grid| {
            let entries = dir_develop_entries.map(|e| {
                if grid && e.binding == 6 {
                    uniform_entry(12)
                } else {
                    e
                }
            });
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("film-dir-develop"),
                entries: &entries,
            })
        });
        let final_pipelines = [
            make_compute(
                device,
                "film-dir-develop",
                &neg_module,
                "dir_develop",
                &final_layouts[0],
            ),
            make_compute(
                device,
                "film-dir-up-develop",
                &neg_module,
                "dir_up_develop",
                &final_layouts[1],
            ),
        ];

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
            params: make_uniform("film-negative-params", NEGATIVE_PARAMS_SIZE),
            hal_params: make_uniform("film-halation-params", NEGATIVE_PARAMS_SIZE),
            hal_conv: std::array::from_fn(|_| make_uniform("film-hal-conv", HALATION_PARAMS_SIZE)),
            scatter_conv: make_uniform("film-scatter-conv", CONVOLVE_PARAMS_SIZE),
            dir_conv: make_uniform("film-dir-conv", CONVOLVE_PARAMS_SIZE),
            dir_params: make_uniform("film-dir-params", DIR_PARAMS_SIZE),
            scratch: Vec::new(),
            hal_scratch: None,
            external_hal: None,
            context_halation_id: None,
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
            negative_curve: storage_buffer_pair(
                device,
                "film-negative-curve-and-comp",
                &model.curve.values,
                &model.neutral_comp.values,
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

    /// 在尺寸为 `input.size == output.size` 的区域上运行负片环节（整幅或图块，静态默认 `frame_seed = 0`）。`external_hal` 是经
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
        self.apply_region_for_frame(
            gpu,
            encoder,
            state,
            input,
            output,
            full_size,
            tile_origin,
            0,
            external_hal,
        );
    }

    /// 带时域帧种子 `frame_seed` 的负片环节区域渲染（`0` 与静态照片逐位一致）。
    #[allow(clippy::too_many_arguments)]
    pub fn apply_region_for_frame(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        full_size: Size,
        tile_origin: [u32; 2],
        frame_seed: u32,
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
        let tex_size = Size::new(output.width(), output.height());
        // 第 19.2 节：光晕低频图 H。没有全图上下文时由输入自算（只能整幅）。
        let need_hal = self.halation_gain(state).iter().any(|&g| g > 0.0);
        let hal_map = match (need_hal, external_hal) {
            (false, _) => None,
            (true, Some(map)) => Some(map.clone()),
            (true, None) => {
                assert!(
                    tile_origin == [0, 0] && tex_size == full_size,
                    "分块或 100% 视口渲染之前要先经 prepare_global 给光晕低分辨率输入"
                );
                Some(self.standalone_halation_map(gpu, encoder, state, input))
            }
        };
        #[cfg(test)]
        {
            self.last_hal = hal_map.clone();
        }
        let loaded = self.loaded.as_ref().expect("刚刚建好");

        let px_um = spatial::pixel_um(full_size);
        let _ = frame_seed;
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
        // C_raw^(1) 抑制 + 物理颗粒）。
        let use_grid = matches!(&blur, Some(b) if b.step > 1);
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
                dispatch(
                    encoder,
                    "film-dir-h",
                    &self.convolve_h_pipeline,
                    &bg,
                    tex_size,
                );
                tmp_v
            }
            (DirScratch::Grid(grid), Some(_)) => self.record_dir_grid(gpu, encoder, &c0_v, grid),
            _ => c0_v.clone(),
        };
        let conv_entry = if use_grid {
            buffer_bind(12, &self.dir_params)
        } else {
            if blur.is_none() {
                // 不用模糊：最后一遍的竖向卷积只取中心。
                gpu.queue.write_buffer(
                    &self.dir_conv,
                    0,
                    &convolve_params_bytes(&[Kernel1D::identity(); 3]),
                );
            }
            buffer_bind(6, &self.dir_conv)
        };
        let layout = &self.final_layouts[usize::from(use_grid)];
        let pipeline = &self.final_pipelines[usize::from(use_grid)];
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-dir-develop"),
            layout,
            entries: &[
                texture_bind(0, &log_h_v),
                texture_bind(1, &c0_v),
                texture_bind(2, &c_bar_v),
                texture_bind(3, &output_v),
                buffer_bind(5, &self.params),
                conv_entry,
                buffer_bind(7, &loaded.tables.negative_curve),
            ],
        });
        dispatch(encoder, "film-dir-develop", pipeline, &bg, tex_size);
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
    fn hal_key(&self, state: &EditState, halation_id: u64, hal_size: Size) -> HalCacheKey {
        let resolved = self.library.resolve(&state.film.stock, "");
        HalCacheKey {
            halation_id,
            stock_id: resolved.negative.id.clone(),
            bw_filter: state.film.bw_filter,
            exposure_bits: state.film.effective_exposure().to_bits(),
            temperature_bits: state.film.temperature.to_bits(),
            tint_bits: state.film.tint.to_bits(),
            hal_size,
        }
    }

    /// 规格 19.2：由面积平均到光晕网格的线性 Rec.2020 输入 `hal_input` 算光晕低频图 H，写进 `out`（同样大）：
    /// 单次 L1 取 ψ 得光晕源 S（`halation_source`），再三级高斯（`out` 既是第一级的输入也是最后的输出）。
    fn build_halation(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        hal_input: &wgpu::Texture,
        out: &wgpu::Texture,
    ) {
        let hal_size = Size::new(out.width(), out.height());
        assert_eq!(
            (hal_input.width(), hal_input.height()),
            (hal_size.width, hal_size.height),
            "光晕输入和光晕图的尺寸不同"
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
        let (in_v, out_v, tmp_v) = (view(hal_input), view(out), view(&hal.tmp));
        let level_v = hal.levels.each_ref().map(view);
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-halation-source"),
            layout: &self.halation_source_layout,
            entries: &[
                texture_bind(0, &in_v),
                texture_bind(3, &out_v),
                buffer_bind(5, &self.hal_params),
                buffer_bind(7, &loaded.tables.exposure),
            ],
        });
        dispatch(
            encoder,
            "film-halation-source",
            &self.halation_source_pipeline,
            &bg,
            hal_size,
        );
        let radius_px = loaded.model.spatial.halation_radius_um / spatial::pixel_um(hal_size);
        self.record_halation_blur(
            gpu, encoder, radius_px, hal_size, &out_v, &tmp_v, &level_v, &out_v,
        );
        #[cfg(test)]
        HALATION_MAP_BUILDS.with(|n| n.set(n.get() + 1));
    }

    /// 没有全图上下文时：把整幅输入 `input`（工作空间线性 RGB）缩到光晕网格（≤ 512 px 时直接复用），再算光晕低频图。
    fn standalone_halation_map(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
    ) -> wgpu::Texture {
        let input_size = Size::new(input.width(), input.height());
        let hal_size = spatial::halation_size(input_size);
        let need_downsample = hal_size != input_size;
        if self
            .standalone_hal
            .as_ref()
            .is_none_or(|s| s.size != hal_size || (need_downsample && s.downsampled.is_none()))
        {
            let transform = match self.standalone_hal.take().and_then(|old| old.transform) {
                Some(old) => Some(old),
                None if need_downsample => Some(InputTransform::new(
                    gpu.device,
                    &SourceColorSpace::linear_rec2020(),
                )),
                None => None,
            };
            let downsampled =
                need_downsample.then(|| InputTransform::create_output(gpu.device, hal_size));
            self.standalone_hal = Some(StandaloneHalation {
                transform,
                size: hal_size,
                downsampled,
                map: create_texture(gpu.device, "film-neg-hal-map", NEGATIVE_FORMAT, hal_size),
            });
        }
        let sa = self.standalone_hal.as_ref().expect("刚刚建好");
        let (hal_input, map) = if let (Some(transform), Some(downsampled)) =
            (sa.transform.as_ref(), sa.downsampled.as_ref())
        {
            transform.transform(gpu.device, encoder, input, downsampled);
            (downsampled.clone(), sa.map.clone())
        } else {
            (input.clone(), sa.map.clone())
        };
        self.build_halation(gpu, encoder, state, &hal_input, &map);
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
        self.context_halation_id = Some(context.halation_id);
        if !self.halation_gain(state).iter().any(|&g| g > 0.0) {
            return;
        }
        let hal_size = Size::new(
            context.halation_input.width(),
            context.halation_input.height(),
        );
        let key = self.hal_key(state, context.halation_id, hal_size);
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
        self.build_halation(gpu, encoder, state, context.halation_input, &map);
        self.external_hal = Some((key, map));
    }

    fn clear_global(&mut self) {
        self.external_hal = None;
        self.context_halation_id = None;
    }

    fn release_caches(&mut self) {
        self.scratch.clear();
        self.hal_scratch = None;
        self.external_hal = None;
        self.context_halation_id = None;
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
        // 只用和最近一次 prepare_global 的光晕输入代号、这次参数都对得上的那张；对不上（没调 prepare_global，
        // 或输入换了）时整幅渲染自算、分块和 100% 视口报错。
        let hal_size = spatial::halation_size(params.geometry.size);
        let ext = self.context_halation_id.and_then(|halation_id| {
            let key = self.hal_key(params.state, halation_id, hal_size);
            self.external_hal
                .as_ref()
                .and_then(|(cached, map)| (*cached == key).then(|| map.clone()))
        });
        self.apply_region_for_frame(
            gpu,
            encoder,
            params.state,
            input,
            output,
            params.geometry.size,
            params.geometry.tile_origin,
            params.frame_seed,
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
    /// 颗粒影调表和算它用的参数（[`GrainTone::inputs`]）；换模型时跟着 `loaded` 一起丢掉。
    grain_tone: Option<(FilmParams, GrainTone)>,
}

#[cfg(test)]
thread_local! {
    /// 测试用：这个线程上建过几次颗粒影调表。
    pub(super) static GRAIN_TONE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    let curve_flags = [
        if adjust.curve.is_some() { 1.0 } else { 0.0 },
        0.0,
        0.0,
        0.0,
    ];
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
                let b = model.black_rgb[k];
                if b == 0.0 {
                    [m[0] / w, m[1] / w, m[2] / w, 0.0]
                } else {
                    let denom = w * (1.0 - b);
                    [m[0] / denom, m[1] / denom, m[2] / denom, -b / (1.0 - b)]
                }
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
                let b = model.black_rgb[k];
                if b == 0.0 {
                    [m[0] / w, m[1] / w, m[2] / w, 0.0]
                } else {
                    let denom = w * (1.0 - b);
                    [m[0] / denom, m[1] / denom, m[2] / denom, -b / (1.0 - b)]
                }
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
            let (scale, offset) = bw.table.reflectance_affine(bw.surface);
            (
                [lo, (GRADE_TABLE_POINTS - 1) as f64 / (hi - lo), 0.0, 0.0],
                [offsets[0], k as f64, t, 0.0],
                [0.0; 4],
                [0.0; 4],
                [scale, offset, 0.0, 0.0],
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
    let words: [[f64; 4]; 13] = [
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
        curve_flags,
    ];
    words
        .iter()
        .flatten()
        .flat_map(|&v| (v as f32).to_le_bytes())
        .collect()
}

/// 印放绑定组布局：0 输入纹理（rgba32f），1 输出纹理（rgba32f），2 参数，3 印放表，4 相纸曲线，5 扫描表，7 曲线 LUT；`probe` 加 6。
pub(super) fn print_bind_group_layout(device: &wgpu::Device, probe: bool) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
        ro_storage_entry(3),
        ro_storage_entry(4),
        ro_storage_entry(5),
        ro_storage_entry(7),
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

/// 反转片直扫绑定组布局（D-39）：0 输入纹理，1 输出纹理，2 参数，5 扫描表，7 曲线 LUT（不分配印放表与相纸曲线）；`probe` 加 6。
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
        ro_storage_entry(7),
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

/// 黑白印放绑定组布局（第 22.7 节）：0 输入纹理，1 输出纹理，2 参数，4 号数表，7 曲线 LUT；`probe` 加 6。
pub(super) fn bw_bind_group_layout(device: &wgpu::Device, probe: bool) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let mut entries = vec![
        tex_entry(0),
        storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
        uniform_entry(2),
        ro_storage_entry(4),
        ro_storage_entry(7),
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

/// 彩色负片底片直扫绑定组布局（第 23 节）：0 输入纹理，1 输出纹理，2 参数，3 去串色表（33³），7 曲线 LUT；`probe` 加 6。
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
        ro_storage_entry(7),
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

/// 印放/直扫环节（负片：L3 印放 → L4 相纸冲洗 → L5 扫描，或底片直扫；反转片：直接 L5 透射扫描；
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
    /// 第 27.4 节四通道曲线 1024 点合并感知 LUT（16 KiB，仅在曲线变化时上传）。
    tone_curve: wgpu::Buffer,
    cached_curve: Option<(bool, ToneCurve)>,
    /// D-50 成片域双尺度颗粒（两条固定管线，Off 时零额外 Pass 与零纹理分配）。
    grain_direct_pipeline: wgpu::ComputePipeline,
    grain_bspline_pipeline: wgpu::ComputePipeline,
    grain_layout: wgpu::BindGroupLayout,
    grain_params: wgpu::Buffer,
    grain_kernel_cache: Option<((Size, GrainRoughness), GrainGpuKernels)>,
    /// 按渲染尺寸留存的颗粒输入暂存纹理（最多 [`SCRATCH_SIZES`] 种，`Off` 时不分配）。
    grain_scratch: Vec<wgpu::Texture>,
    library: Arc<FilmLibrary>,
    loaded: Option<LoadedPrint>,
}

impl PrintStage {
    pub fn new(device: &wgpu::Device, library: Arc<FilmLibrary>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-print"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(PRINT_SHADER_SOURCE)),
        });
        let grain_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-grain"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(GRAIN_SHADER_SOURCE)),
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
        let grain_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-grain"),
            entries: &[
                tex_entry(0),
                storage_tex_entry(1, PRINT_OUTPUT_FORMAT),
                uniform_entry(2),
            ],
        });
        let grain_direct_pipeline = make_compute(
            device,
            "film-grain-direct",
            &grain_module,
            "grain_direct",
            &grain_layout,
        );
        let grain_bspline_pipeline = make_compute(
            device,
            "film-grain-bspline",
            &grain_module,
            "grain_bspline",
            &grain_layout,
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-print-params"),
            size: PRINT_PARAMS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let grain_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("film-grain-params"),
            size: GRAIN_PARAMS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tone_curve = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("film-tone-curve-lut"),
            contents: &ToneCurveLut::identity_gpu_bytes(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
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
            tone_curve,
            cached_curve: None,
            grain_direct_pipeline,
            grain_bspline_pipeline,
            grain_layout,
            grain_params,
            grain_kernel_cache: None,
            grain_scratch: Vec::new(),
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
        self.loaded = Some(LoadedPrint {
            model,
            tables,
            grain_tone: None,
        });
    }

    /// 整幅渲染的便捷入口（`full_size` 等于输出纹理尺寸，`tile_origin = [0, 0]`，`frame_seed = 0`）。
    pub fn apply(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let full_size = Size::new(output.width(), output.height());
        self.apply_region_for_frame(gpu, encoder, state, input, output, full_size, [0, 0], 0);
    }

    /// 区域渲染入口（含末尾成片域双尺度结构颗粒；`Off` 档零额外 Pass 与零纹理分配直写 `output`）。
    #[allow(clippy::too_many_arguments)]
    pub fn apply_region_for_frame(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
        full_size: Size,
        tile_origin: [u32; 2],
        frame_seed: u32,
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
        let loaded = self.loaded.as_mut().expect("刚刚建好");
        let film_params = FilmParams::from_state(state);
        gpu.queue.write_buffer(
            &self.params,
            0,
            &print_params_bytes(&loaded.model, &film_params),
        );
        if state.curve.is_active_for(loaded.model.mono) {
            let needs_upload = !matches!(
                &self.cached_curve,
                Some((mono, cached)) if *mono == loaded.model.mono && *cached == state.curve
            );
            if needs_upload {
                let lut = ToneCurveLut::build(&state.curve, loaded.model.mono);
                gpu.queue
                    .write_buffer(&self.tone_curve, 0, &lut.to_gpu_bytes());
                self.cached_curve = Some((loaded.model.mono, state.curve.clone()));
            }
        }
        let size = Size::new(output.width(), output.height());
        let grain_on = state.grain.is_enabled();
        let print_target = if grain_on {
            let pos = self
                .grain_scratch
                .iter()
                .position(|t| (t.width(), t.height()) == (size.width, size.height));
            let tex = match pos {
                Some(idx) => self.grain_scratch.remove(idx),
                None => create_texture(gpu.device, "film-grain-input", PRINT_OUTPUT_FORMAT, size),
            };
            self.grain_scratch.push(tex.clone());
            if self.grain_scratch.len() > SCRATCH_SIZES {
                self.grain_scratch.remove(0);
            }
            tex
        } else {
            output.clone()
        };

        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let print_target_view = print_target.create_view(&wgpu::TextureViewDescriptor::default());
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
                        texture_bind(1, &print_target_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(3, print),
                        buffer_bind(4, paper_curve),
                        buffer_bind(5, scan),
                        buffer_bind(7, &self.tone_curve),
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
                        texture_bind(1, &print_target_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(5, scan),
                        buffer_bind(7, &self.tone_curve),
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
                        texture_bind(1, &print_target_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(4, grades),
                        buffer_bind(7, &self.tone_curve),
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
                        texture_bind(1, &print_target_view),
                        buffer_bind(2, &self.params),
                        buffer_bind(3, unmix),
                        buffer_bind(7, &self.tone_curve),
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

        if grain_on {
            let cfg = GrainConfig::default();
            let cache_key = (full_size, state.grain.roughness);
            let kernels = match self.grain_kernel_cache {
                Some((cached, k)) if cached == cache_key => k,
                _ => {
                    let k = GrainGpuKernels::build(full_size, state.grain.roughness, &cfg);
                    self.grain_kernel_cache = Some((cache_key, k));
                    k
                }
            };
            let inputs = GrainTone::inputs(&film_params);
            let tone = match &mut loaded.grain_tone {
                Some((cached, tone)) if *cached == inputs => tone,
                slot => {
                    #[cfg(test)]
                    GRAIN_TONE_BUILDS.with(|n| n.set(n.get() + 1));
                    let tone = GrainTone::build(&loaded.model, &inputs, &cfg);
                    &mut slot.insert((inputs, tone)).1
                }
            };
            gpu.queue.write_buffer(
                &self.grain_params,
                0,
                &grain::grain_params_bytes(tile_origin, frame_seed, tone, &kernels),
            );
            let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
            let grain_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("film-grain"),
                layout: &self.grain_layout,
                entries: &[
                    texture_bind(0, &print_target_view),
                    texture_bind(1, &output_view),
                    buffer_bind(2, &self.grain_params),
                ],
            });
            let (label, pipeline) = if kernels.is_bspline() {
                ("film-grain-bspline", &self.grain_bspline_pipeline)
            } else {
                ("film-grain-direct", &self.grain_direct_pipeline)
            };
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &grain_bg, &[]);
            pass.dispatch_workgroups(size.width.div_ceil(16), size.height.div_ceil(16), 1);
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

    #[cfg(test)]
    pub(super) fn tone_curve_buffer(&self) -> &wgpu::Buffer {
        &self.tone_curve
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
        self.apply_region_for_frame(
            gpu,
            encoder,
            params.state,
            input,
            output,
            params.geometry.size,
            params.geometry.tile_origin,
            params.frame_seed,
        );
    }

    fn release_caches(&mut self) {
        self.grain_scratch.clear();
        self.loaded = None;
    }
}
