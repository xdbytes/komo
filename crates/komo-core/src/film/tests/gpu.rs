//! GPU 版本和 f64 参考逐级对比（AGENTS.md 的验证闭环，规格第 6.3 节）。
//!
//! 负片环节（[`NegativeStage`]，L1–L2）与印放环节（[`PrintStage`]，L3–L5）各自用探针入口
//! （`probe_negative.wgsl`、`probe_print.wgsl`）把每一级的结果读回和参考对比；最后一级用正式的
//! [`NegativeStage`] → [`PrintStage`]。阈值写成常量，和规格第 6.3 节的表一致；测试打印实测值和阈值。

use std::sync::{Arc, OnceLock};

use super::data;
use crate::display_encode::reference::{srgb_encode, uniform01};
use crate::edit::{EditState, Film, Print, Tone};
use crate::film::gpu::{
    NEGATIVE_SHADER_SOURCE, PRINT_SHADER_SOURCE, PrintTables, WORKGROUP_SIZE, bw_bind_group_layout,
    direct_neg_bind_group_layout, print_bind_group_layout, reversal_bind_group_layout,
};
use crate::film::reference::{self, FilmParams, Trace};
use crate::film::spatial;
use crate::film::{FilmLibrary, FilmModel, Frame, NEGATIVE_FORMAT, NegativeStage, PrintStage};
use crate::pipeline::{Gpu, Size};
use crate::testing::gpu::{self as test_gpu, TestGpu, f32_bytes};

// ---------------------------------------------------------------------------
// 阈值（规格第 6.3 节）
// ---------------------------------------------------------------------------

pub(super) const MAX_LOG_H_ERROR: f64 = 5e-4;
pub(super) const MAX_C_ERROR: f64 = 5e-5;
const MAX_LOG_H_PRINT_ERROR: f64 = 5e-5;
const MAX_P_ERROR: f64 = 1e-4;
const MAX_XYZ_RELATIVE_ERROR: f64 = 2e-4;
/// 负片 → 印放的输出按 QA-02 的量法（第 6.1 节）的最大差：规格第 6.3 节给胶片环节分配 0.1。
const MAX_CODE_ERROR: f64 = 0.1;

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

pub struct LinearImage {
    pub size: Size,
    pub bytes: Vec<u8>,
    pub values: Vec<[f64; 3]>,
}

impl LinearImage {
    pub fn from_f32(size: Size, pixels: Vec<[f32; 3]>) -> Self {
        assert_eq!(pixels.len() as u64, size.pixels());
        let values = pixels.iter().map(|p| p.map(f64::from)).collect();
        let rgba: Vec<[f32; 4]> = pixels.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
        Self {
            size,
            bytes: f32_bytes(&rgba),
            values,
        }
    }

    pub fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        gpu.upload_texture(
            NEGATIVE_FORMAT,
            self.size.width,
            self.size.height,
            &self.bytes,
        )
    }
}

pub fn sweep_input() -> LinearImage {
    let size = Size::new(1027, 1021);
    let count = size.pixels() as usize;
    let random =
        |i: usize, k: u32| uniform01((i as u32).wrapping_mul(3).wrapping_add(k) ^ 0x2545_f491);
    let mut pixels: Vec<[f32; 3]> = (0..count)
        .map(|i| {
            let r = [random(i, 0), random(i, 1), random(i, 2)];
            let rgb: [f64; 3] = match i % 8 {
                0 => [10f64.powf(-6.0 + 7.5 * r[0]); 3],
                1 => r,
                2 => r.map(|v| 10f64.powf(-4.0 + 4.6 * v)),
                3 => {
                    let mut c = r;
                    c[i / 8 % 3] = 0.0;
                    c
                }
                4 => r.map(|v| -0.3 + 1.5 * v),
                5 => {
                    let mut c = [r[0]; 3];
                    c[i / 8 % 3] = r[0] * r[1];
                    c
                }
                6 => {
                    let mut c = [0.0; 3];
                    c[i / 8 % 3] = 3.0 * r[0];
                    if i / 24 % 2 == 1 {
                        c[(i / 8 + 1) % 3] = 3.0 * r[0];
                    }
                    c
                }
                _ => r.map(|v| 0.01 * v),
            };
            rgb.map(|v| v as f32)
        })
        .collect();
    let specials: [[f32; 3]; 12] = [
        [0.0; 3],
        [-1.0; 3],
        [0.18; 3],
        [1e-30; 3],
        [f32::MIN_POSITIVE; 3],
        [1e6; 3],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [-0.5, 1.0, 0.2],
        [5.0, -1.0, -1.0],
        [0.18, 0.18, 0.0],
    ];
    pixels[..specials.len()].copy_from_slice(&specials);
    LinearImage::from_f32(size, pixels)
}

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

/// 测试共用的库：仓库里的全部胶片包。
pub fn library() -> Arc<FilmLibrary> {
    static LIBRARY: OnceLock<Arc<FilmLibrary>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            Arc::new(
                FilmLibrary::new([
                    data::portra().clone(),
                    data::vision3().clone(),
                    data::velvia50().clone(),
                    data::provia100f().clone(),
                    data::endura().clone(),
                    data::portra_endura().clone(),
                    data::supra_endura().clone(),
                    data::vision_2383().clone(),
                    data::tri_x().clone(),
                    data::t_max_100().clone(),
                    data::multigrade_rc().clone(),
                    data::multigrade_fb().clone(),
                ])
                .unwrap(),
            )
        })
        .clone()
}

pub fn handles(gpu: &TestGpu) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

/// 参考的参数换成编辑状态（GPU 恒按 DIR 1.0 跑，无 DIR 对照的开关 `no_dir` 只有参考有，D-43）。
pub fn state(params: &FilmParams) -> EditState {
    EditState {
        film: Film {
            exposure: params.exposure,
            temperature: params.temperature,
            tint: params.tint,
            halation: params.halation,
            grain: params.grain,
            frame: params.frame,
            bw_filter: params.bw_filter,
            ..Film::default()
        },
        print: Print {
            bw_grade: params.bw_grade,
            exposure: params.print_exposure,
            cyan: params.filters[0],
            magenta: params.filters[1],
            yellow: params.filters[2],
            ..Print::default()
        },
        tone: Tone {
            contrast: params.contrast,
            highlights: params.highlights,
            shadows: params.shadows,
            saturation: params.saturation,
            color_depth: params.color_depth,
        },
        curve: params.curve.clone(),
        ..EditState::default()
    }
}

/// 跑正式的 [`NegativeStage`] → [`PrintStage`]，返回负片输出纹理 `c` 与读回的印放输出。
pub fn run_stages(
    gpu: &TestGpu,
    negative: &mut NegativeStage,
    print: &mut PrintStage,
    state: &EditState,
    input: &LinearImage,
) -> (wgpu::Texture, Vec<[f32; 4]>) {
    let source = input.upload(gpu);
    let c_tex = NegativeStage::create_output(&gpu.device, input.size);
    let out_tex = PrintStage::create_output(&gpu.device, input.size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    negative.apply(handles(gpu), &mut encoder, state, &source, &c_tex);
    print.apply(handles(gpu), &mut encoder, state, &c_tex, &out_tex);
    gpu.submit_and_wait(encoder);
    let pixels = gpu.read_rgba32f(&out_tex);
    (c_tex, pixels)
}

pub(super) fn run_negative_probe(
    gpu: &TestGpu,
    stage: &NegativeStage,
    input: &LinearImage,
    entry: &str,
    with_curve: bool,
) -> Vec<[f32; 4]> {
    let source = format!(
        "{NEGATIVE_SHADER_SOURCE}\n{}",
        include_str!("../probe_negative.wgsl")
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-negative-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let compute = wgpu::ShaderStages::COMPUTE;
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
            binding: 5,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 7,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
    ];
    if with_curve {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    let layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-negative-probe"),
            entries: &entries,
        });
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film-negative-probe"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
    let texture = input.upload(gpu);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: input.size.pixels() * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let tables = stage.tables().expect("已跑过 run_stages");
    let mut bg_entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        },
        wgpu::BindGroupEntry {
            binding: 5,
            resource: stage.params_buffer().as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 7,
            resource: tables.exposure.as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 9,
            resource: probe.as_entire_binding(),
        },
    ];
    if with_curve {
        bg_entries.push(wgpu::BindGroupEntry {
            binding: 8,
            resource: tables.negative_curve.as_entire_binding(),
        });
    }
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("film-negative-probe"),
        layout: &layout,
        entries: &bg_entries,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            input.size.width.div_ceil(WORKGROUP_SIZE),
            input.size.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    gpu.read_vec4_f32(&probe)
}

pub(super) fn run_print_probe(
    gpu: &TestGpu,
    stage: &PrintStage,
    c_tex: &wgpu::Texture,
    size: Size,
    entry: &str,
) -> Vec<[f32; 4]> {
    let source = format!(
        "{PRINT_SHADER_SOURCE}\n{}",
        include_str!("../probe_print.wgsl")
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-print-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let tables = stage.tables().expect("已跑过 run_stages");
    let layout = match tables {
        PrintTables::Optical { .. } => print_bind_group_layout(&gpu.device, true),
        PrintTables::DirectScan { .. } => reversal_bind_group_layout(&gpu.device, true),
        PrintTables::Bw { .. } => bw_bind_group_layout(&gpu.device, true),
        PrintTables::DirectNegScan { .. } => direct_neg_bind_group_layout(&gpu.device, true),
    };
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film-print-probe"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
    let view = c_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let unused = PrintStage::create_output(&gpu.device, Size::new(1, 1));
    let unused_view = unused.create_view(&wgpu::TextureViewDescriptor::default());
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: size.pixels() * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        },
        wgpu::BindGroupEntry {
            binding: 1,
            resource: wgpu::BindingResource::TextureView(&unused_view),
        },
        wgpu::BindGroupEntry {
            binding: 2,
            resource: stage.params_buffer().as_entire_binding(),
        },
    ];
    match tables {
        PrintTables::Optical {
            print,
            paper_curve,
            scan,
        } => {
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: print.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 4,
                resource: paper_curve.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 5,
                resource: scan.as_entire_binding(),
            });
        }
        PrintTables::DirectScan { scan } => {
            entries.push(wgpu::BindGroupEntry {
                binding: 5,
                resource: scan.as_entire_binding(),
            });
        }
        PrintTables::Bw { grades } => {
            entries.push(wgpu::BindGroupEntry {
                binding: 4,
                resource: grades.as_entire_binding(),
            });
        }
        PrintTables::DirectNegScan { unmix } => {
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: unmix.as_entire_binding(),
            });
        }
    }
    entries.push(wgpu::BindGroupEntry {
        binding: 6,
        resource: probe.as_entire_binding(),
    });
    entries.push(wgpu::BindGroupEntry {
        binding: 7,
        resource: stage.tone_curve_buffer().as_entire_binding(),
    });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("film-print-probe"),
        layout: &layout,
        entries: &entries,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            size.width.div_ceil(WORKGROUP_SIZE),
            size.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    gpu.read_vec4_f32(&probe)
}

/// QA-02 的量法（第 6.1 节）：工作空间原色，裁到 [0, 1]，sRGB 传递函数，乘 1023。
pub fn code(value: f64) -> f64 {
    1023.0 * srgb_encode(value.clamp(0.0, 1.0))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_values(
    gpu: &TestGpu,
    probe: &[[f32; 4]],
    input: &LinearImage,
    traces: &[Trace],
    label: &str,
    limit: f64,
    pick: impl Fn(&Trace) -> [f64; 3],
    error: impl Fn(f64, f64) -> f64,
) {
    let mut worst = (0.0f64, 0usize, 0usize);
    for (i, (gpu_value, trace)) in probe.iter().zip(traces).enumerate() {
        let expected = pick(trace);
        for k in 0..3 {
            let e = error(expected[k], f64::from(gpu_value[k]));
            if e.is_nan() || e > worst.0 {
                worst = (e, i, k);
            }
        }
    }
    let (e, i, k) = worst;
    eprintln!(
        "{label}（{}）：最大误差 {e:.3e}（像素 {i} 通道 {k}，输入 {:?}，参考 {:?}，GPU {:?}），阈值 {limit:.1e}",
        gpu.info.name,
        input.values[i],
        pick(&traces[i])[k],
        probe[i][k]
    );
    assert!(e <= limit, "{label} 超出阈值");
}

fn default_stages(gpu: &TestGpu) -> (NegativeStage, PrintStage) {
    let lib = library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);
    negative.load(&gpu.device, crate::film::DEFAULT_NEGATIVE);
    print.load(
        &gpu.device,
        crate::film::DEFAULT_NEGATIVE,
        crate::film::DEFAULT_PAPER,
        crate::film::PrintSurface::Clean,
    );
    (negative, print)
}

fn model(print: &PrintStage) -> Arc<FilmModel> {
    print.model().expect("装好了").clone()
}

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

/// 逐级对比逐像素 L1–L5：默认一对、带参数（L1/L2 用探针，L3–L5 喂入纯 L2 c 检验印放环节）。
#[test]
fn stages_match_reference() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    let (mut negative, mut print) = default_stages(gpu);
    // 入片前白平衡（第 27.1 节）：不做、界面两端、引擎两端（含色调到上限 0.05 Δuv）。
    for (temperature, tint) in [
        (0.0, 0.0),
        (100.0, 0.0),
        (-100.0, 40.0),
        (200.0, -200.0),
        (-200.0, 200.0),
    ] {
        eprintln!("色温 {temperature:+}、色调 {tint:+}");
        let params = FilmParams {
            temperature,
            tint,
            ..FilmParams::pixel_only()
        };
        check_stages(gpu, &input, &mut negative, &mut print, params);
    }
    // 影调（第 27.2 节）在 L3 lg H′ 里：两端的组合。
    for (contrast, highlights, shadows) in [(100.0, -100.0, 100.0), (-100.0, 100.0, -100.0)] {
        eprintln!("反差 {contrast:+}、高光 {highlights:+}、阴影 {shadows:+}");
        let params = FilmParams {
            contrast,
            highlights,
            shadows,
            ..FilmParams::pixel_only()
        };
        check_stages(gpu, &input, &mut negative, &mut print, params);
    }
}

fn check_stages(
    gpu: &TestGpu,
    input: &LinearImage,
    negative: &mut NegativeStage,
    print: &mut PrintStage,
    base: FilmParams,
) {
    let params = FilmParams {
        exposure: 0.7,
        print_exposure: -0.3,
        filters: [5.0, -10.0, 20.0],
        ..base
    };
    let (c_tex, _) = run_stages(gpu, negative, print, &state(&params), input);
    let model = model(print);
    let traces: Vec<Trace> = input
        .values
        .iter()
        .map(|&x| reference::trace(&model, &params, x))
        .collect();
    let absolute = |a: f64, b: f64| (a - b).abs();
    let [lo, hi] = model.negative_curve.range;
    let probe_log_h = run_negative_probe(gpu, negative, input, "probe_l1", false);
    check_values(
        gpu,
        &probe_log_h,
        input,
        &traces,
        "L1 lg H（夹到负片特性曲线的范围）",
        MAX_LOG_H_ERROR,
        |t| t.log_h,
        |a, b| (a.clamp(lo, hi) - b.clamp(lo, hi)).abs(),
    );
    check_values(
        gpu,
        &probe_log_h,
        input,
        &traces,
        "L1 lg H（不夹，只打印）",
        f64::INFINITY,
        |t| t.log_h,
        absolute,
    );
    let probe_c = run_negative_probe(gpu, negative, input, "probe_l2", true);
    check_values(
        gpu,
        &probe_c,
        input,
        &traces,
        "L2 c",
        MAX_C_ERROR,
        |t| t.c,
        absolute,
    );
    // 用无散射的纯 L2 c 测 L3–L5，单独隔离 PrintStage 的逐级误差。
    let pure_c_tex = gpu.upload_texture(
        NEGATIVE_FORMAT,
        input.size.width,
        input.size.height,
        &f32_bytes(
            &traces
                .iter()
                .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
                .collect::<Vec<_>>(),
        ),
    );
    let _ = c_tex;
    let probe_l3 = run_print_probe(gpu, print, &pure_c_tex, input.size, "probe_log_h_print");
    check_values(
        gpu,
        &probe_l3,
        input,
        &traces,
        "L3 lg H′",
        MAX_LOG_H_PRINT_ERROR,
        |t| t.log_h_print,
        absolute,
    );
    let probe_l4 = run_print_probe(gpu, print, &pure_c_tex, input.size, "probe_p");
    check_values(
        gpu,
        &probe_l4,
        input,
        &traces,
        "L4 p",
        MAX_P_ERROR,
        |t| t.p,
        absolute,
    );
    let probe_l5 = run_print_probe(gpu, print, &pure_c_tex, input.size, "probe_xyz");
    check_values(
        gpu,
        &probe_l5,
        input,
        &traces,
        "L5 XYZ（相对）",
        MAX_XYZ_RELATIVE_ERROR,
        |t| t.xyz,
        |a, b| (a - b).abs() / a.abs().max(1e-30),
    );
}

/// 把默认负片的散射、DIR 扩散、颗粒孔径和云径都放大 `magnify` 倍：小图上也有全分辨率的核（低分辨率格子、
/// 大的颗粒核），和 f64 参考比。
pub fn magnified_library(magnify: f64) -> (Arc<FilmLibrary>, Arc<FilmModel>) {
    let mut negative = data::portra().clone();
    let spatial = negative.spatial.as_mut().expect("负片有空间参数");
    spatial.scatter_um = spatial.scatter_um.map(|v| v * magnify);
    spatial.dir_sigma_um = spatial.dir_sigma_um.map(|v| v * magnify);
    let granularity = negative.granularity.as_mut().expect("负片有颗粒度");
    granularity.aperture_um *= magnify;
    granularity.cloud_diameter_um *= magnify;
    let paper = data::portra_endura().clone();
    let model = Arc::new(FilmModel::build(&negative, &paper).unwrap());
    (
        Arc::new(FilmLibrary::new([negative, paper]).unwrap()),
        model,
    )
}

/// M4 空间效果（乳剂散射、大半径光晕）、DIR 耦合剂与物理颗粒逐级对比 f64 参考。放大 1、8、22 倍：DIR 走
/// 直接卷积、2 格、7 格的低分辨率格子，颗粒核半宽 1、2、5。
#[test]
fn spatial_dir_grain_stages_match_reference() {
    let gpu = gpu_or_skip!();
    for (magnify, frame, step, radius) in [
        (1.0, Frame::F135, 1, 1),
        (1.0, Frame::F6x7, 1, 1),
        (8.0, Frame::F135, 2, 2),
        (22.0, Frame::F135, 7, 4),
        (22.0, Frame::F6x9, 3, 2),
        (1.0, Frame::Super16, 1, 1),
        (12.0, Frame::Super16, 8, 6),
    ] {
        let (library, model) = magnified_library(magnify);
        let px_um = spatial::pixel_um(Size::new(640, 400), frame);
        let blur = spatial::DirBlur::new(model.spatial.dir_sigma_um.map(|s| s / px_um));
        let g = &model.granularity;
        let kernel = spatial::grain_kernel(g.aperture_um, g.cloud_diameter_um, px_um);
        assert_eq!(
            (blur.step, kernel.radius),
            (step, radius),
            "{magnify} {frame:?}"
        );
        let mut negative = NegativeStage::new(&gpu.device, library.clone());
        let mut print = PrintStage::new(&gpu.device, library);
        negative.load(&gpu.device, crate::film::DEFAULT_NEGATIVE);
        print.load(
            &gpu.device,
            crate::film::DEFAULT_NEGATIVE,
            crate::film::DEFAULT_PAPER,
            crate::film::PrintSurface::Clean,
        );
        check_spatial_stages(
            gpu,
            &mut negative,
            &mut print,
            frame,
            &format!("放大 {magnify} 倍，{}", frame.id()),
        );
    }
}

fn check_spatial_stages(
    gpu: &TestGpu,
    negative: &mut NegativeStage,
    print: &mut PrintStage,
    frame: Frame,
    case: &str,
) {
    // 构造含高光亮块（触发光晕）、锐利高反差边界（触发散射与 DIR）、饱和色块与均匀中灰块的 2D 图。
    let size = Size::new(640, 400);
    let mut pixels = vec![[0.18f32; 3]; size.pixels() as usize];
    for y in 0..size.height {
        for x in 0..size.width {
            let idx = (y * size.width + x) as usize;
            if (80..140).contains(&x) && (60..120).contains(&y) {
                // 强光源（高于 18% 灰 5 档）触发大半径红色光晕。
                pixels[idx] = [6.0, 5.5, 4.5];
            } else if (220..340).contains(&x) && (80..220).contains(&y) {
                // 锐利棋盘格触发短半径乳剂散射与 DIR 边缘过冲。
                let bright = ((x / 12) + (y / 12)) % 2 == 0;
                pixels[idx] = if bright {
                    [0.9, 0.9, 0.9]
                } else {
                    [0.02, 0.02, 0.02]
                };
            } else if (400..560).contains(&x) && (100..300).contains(&y) {
                // 饱和红/绿/蓝块触发 DIR 层间串色。
                let band = (y - 100) / 67;
                pixels[idx] = match band {
                    0 => [0.8, 0.05, 0.04],
                    1 => [0.06, 0.7, 0.05],
                    _ => [0.04, 0.08, 0.75],
                };
            }
        }
    }
    let input = LinearImage::from_f32(size, pixels);
    let params = FilmParams {
        exposure: 0.3,
        halation: 37.5,
        grain: 1.0,
        frame,
        print_exposure: -0.2,
        filters: [5.0, -8.0, 12.0],
        ..FilmParams::default()
    };
    let (c_tex, _) = run_stages(gpu, negative, print, &state(&params), &input);
    let model = model(print);
    let expected = reference::trace_negative_image(&model, &params, size, &input.values);
    let scratch = negative.scratch().expect("跑过负片环节");

    let check_buf = |label: &str, gpu_px: &[[f32; 4]], ref_px: &[[f64; 3]], limit: f64| {
        let max_err = gpu_px
            .iter()
            .zip(ref_px)
            .flat_map(|(g, r)| (0..3).map(move |k| (f64::from(g[k]) - r[k]).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "M4 负片级间 {label}（{case}，{}）：最大误差 {max_err:.3e}，阈值 {limit:.1e}",
            gpu.info.name
        );
        assert!(
            max_err <= limit,
            "{label} 超出阈值：{max_err:.3e} > {limit:.1e}"
        );
    };

    check_buf(
        "N1 线性曝光 E",
        &gpu.read_rgba32f(&scratch.e_tex),
        &expected.linear_e,
        1e-4,
    );
    check_buf(
        "N_hal 光晕低频图",
        &gpu.read_rgba32f(negative.halation_map().expect("这组参数开着光晕")),
        &expected.halation_e,
        1e-4,
    );
    check_buf(
        "N2 散射+光晕 lg H",
        &gpu.read_rgba32f(&scratch.log_h_tex),
        &expected.scattered_log_h,
        5e-4,
    );
    check_buf(
        "N2 局域抑制剂释放率 r_local",
        &gpu.read_rgba32f(&scratch.c0_tex),
        &expected.r_local,
        5e-5,
    );
    check_buf(
        "N3 最终染料量 c′（含 DIR + 颗粒）",
        &gpu.read_rgba32f(&c_tex),
        &expected.c_out,
        2e-4,
    );
}

/// 规格 19.4：物理颗粒纯整数哈希 PRNG 在 GPU 与 f64 参考之间逐位相同（0 不一致）。
#[test]
fn grain_prng_is_bit_exact() {
    let gpu = gpu_or_skip!();
    let size = Size::new(256, 256);
    let input = LinearImage::from_f32(size, vec![[0.18; 3]; size.pixels() as usize]);
    let (mut negative, mut print) = default_stages(gpu);
    let _ = run_stages(
        gpu,
        &mut negative,
        &mut print,
        &EditState::default(),
        &input,
    );

    let source = format!(
        "{NEGATIVE_SHADER_SOURCE}\n{}",
        include_str!("../probe_negative.wgsl")
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-grain-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-grain-probe"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film-grain-probe"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe_grain_sums"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("probe_grain_sums"),
            compilation_options: Default::default(),
            cache: None,
        });
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("grain-probe"),
        size: size.pixels() * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("film-grain-probe"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 5,
                resource: negative.params_buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: probe.as_entire_binding(),
            },
        ],
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(
            size.width.div_ceil(WORKGROUP_SIZE),
            size.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    let actual = gpu.read_vec4_u32(&probe);
    let mut mismatches = 0usize;
    for y in 0..size.height {
        for x in 0..size.width {
            let [a, b, c] = spatial::grain_sums(x, y);
            let expected = [a, b, c, 0];
            if actual[(y * size.width + x) as usize] != expected {
                mismatches += 1;
            }
        }
    }
    eprintln!(
        "颗粒 PRNG 纯整数哈希（{}）：{} 个采样中不一致 {mismatches} 个，要求 0",
        gpu.info.name,
        size.pixels() * 3
    );
    assert_eq!(mismatches, 0);
}

/// 规格 19.3：大面积均匀灰阶上，无论 DIR 强度倍率取 0、1 还是 2，负片染料量严格不变。
#[test]
fn dir_preserves_uniform_gray() {
    let model = data::default_pair();
    for stops in [-2.5f64, -1.0, 0.0, 1.0, 2.5] {
        let gray = 0.18 * stops.exp2();
        let lh = reference::negative_exposure(model, 0.0, [gray; 3]);
        let c0 = reference::develop_uniform_patch_dir(model, 0.0, lh, None);
        for s_dir in [0.5, 1.0, 2.0] {
            let c = reference::develop_uniform_patch_dir(model, s_dir, lh, None);
            for k in 0..3 {
                assert!(
                    (c[k] - c0[k]).abs() < 1e-5,
                    "stops={stops} s_dir={s_dir} ch={k}: c0={} c={}",
                    c0[k],
                    c[k]
                );
            }
        }
    }
}

/// 正式的 NegativeStage → PrintStage 输出（`rgba32float`）按 QA-02 的量法和参考比（含全套 M4 空间与颗粒）。
#[test]
fn output_matches_reference_in_codes() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    let (mut negative, mut print) = default_stages(gpu);
    let model = model(&print);
    for params in [
        FilmParams::default(),
        FilmParams {
            exposure: 2.5,
            temperature: 60.0,
            tint: -25.0,
            halation: 37.5,
            grain: 1.2,
            frame: Frame::F6x6,
            print_exposure: -1.3,
            filters: [30.0, -45.0, 120.0],
            ..FilmParams::default()
        },
        FilmParams {
            exposure: -4.0,
            temperature: -150.0,
            tint: 120.0,
            halation: 0.0,
            grain: 0.0,
            frame: Frame::F135,
            print_exposure: 2.0,
            filters: [-200.0, 200.0, 0.0],
            ..FilmParams::default()
        },
    ] {
        let (_, output) = run_stages(gpu, &mut negative, &mut print, &state(&params), &input);
        let expected_img = reference::apply_image(&model, &params, input.size, &input.values);
        let mut worst = (0.0f64, 0usize, 0usize);
        for (i, (pixel, expected)) in output.iter().zip(&expected_img).enumerate() {
            assert_eq!(pixel[3], 1.0, "A 恒为 1");
            for k in 0..3 {
                let e = (code(expected[k]) - code(f64::from(pixel[k]))).abs();
                if e.is_nan() || e > worst.0 {
                    worst = (e, i, k);
                }
            }
        }
        let (e, i, k) = worst;
        eprintln!(
            "负片→印放输出 {params:?}（{}）：最大差 {e:.4} 个 10 位码值（像素 {i} 通道 {k}，输入 {:?}），阈值 {MAX_CODE_ERROR}",
            gpu.info.name, input.values[i]
        );
        assert!(e <= MAX_CODE_ERROR);
    }
}

/// 反转片（D-39）GPU 逐级对比 f64 参考：L1、L2、L5 直扫（`probe_reversal_xyz`）、空间+DIR(dir_sign=+1)+颗粒、
/// 完整输出 QA-02 码值误差，并验证修改 `[print]` 参数时输出逐位不变。
#[test]
fn reversal_stages_and_spatial_match_reference() {
    let gpu = gpu_or_skip!();
    let rev = data::synthetic_reversal().clone();
    let rev_id = rev.id.clone();
    let lib = Arc::new(
        FilmLibrary::new([data::portra().clone(), rev, data::portra_endura().clone()]).unwrap(),
    );
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);

    // 1. 逐像素 L1、L2、L5（直扫）探针 + 完整输出对比。
    let input = sweep_input();
    let params = FilmParams {
        exposure: 0.4,
        ..FilmParams::pixel_only()
    };
    let mut st = state(&params);
    st.film.stock = rev_id.clone();
    let (_, out_base) = run_stages(gpu, &mut negative, &mut print, &st, &input);
    let model = model(&print);
    assert!(model.is_direct_scan());
    let traces: Vec<Trace> = input
        .values
        .iter()
        .map(|&x| reference::trace(&model, &params, x))
        .collect();
    let absolute = |a: f64, b: f64| (a - b).abs();
    let [lo, hi] = model.negative_curve.range;
    let probe_l1 = run_negative_probe(gpu, &negative, &input, "probe_l1", false);
    check_values(
        gpu,
        &probe_l1,
        &input,
        &traces,
        "反转片 L1 lg H（夹到范围）",
        MAX_LOG_H_ERROR,
        |t| t.log_h,
        |a, b| (a.clamp(lo, hi) - b.clamp(lo, hi)).abs(),
    );
    let probe_l2 = run_negative_probe(gpu, &negative, &input, "probe_l2", true);
    check_values(
        gpu,
        &probe_l2,
        &input,
        &traces,
        "反转片 L2 c",
        MAX_C_ERROR,
        |t| t.c,
        absolute,
    );
    let pure_c_tex = gpu.upload_texture(
        NEGATIVE_FORMAT,
        input.size.width,
        input.size.height,
        &f32_bytes(
            &traces
                .iter()
                .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
                .collect::<Vec<_>>(),
        ),
    );
    let probe_l5 = run_print_probe(gpu, &print, &pure_c_tex, input.size, "probe_reversal_xyz");
    check_values(
        gpu,
        &probe_l5,
        &input,
        &traces,
        "反转片 L5 XYZ（直扫，相对）",
        MAX_XYZ_RELATIVE_ERROR,
        |t| t.xyz,
        |a, b| (a - b).abs() / a.abs().max(1e-30),
    );

    // 修改 EditState.print（曝光、滤色、相纸）时，反转片直扫输出应逐位一致。
    let mut st_diff_print = st.clone();
    st_diff_print.print.paper = "nonexistent-paper".into();
    st_diff_print.print.exposure = 3.5;
    st_diff_print.print.cyan = 80.0;
    st_diff_print.print.magenta = -60.0;
    st_diff_print.print.yellow = 120.0;
    let (_, out_diff_print) = run_stages(gpu, &mut negative, &mut print, &st_diff_print, &input);
    assert_eq!(
        out_base, out_diff_print,
        "反转片模式下改动 EditState.print 不应影响任何像素"
    );

    // 2. 含空间散射、光晕、DIR（dir_sign=+1，覆盖直接卷积和 7 格低分辨率格子）与颗粒的整图对比。
    for (magnify, frame) in [(1.0, Frame::F135), (14.0, Frame::F135)] {
        let mut rev_mag = data::synthetic_reversal().clone();
        let sp = rev_mag.spatial.as_mut().unwrap();
        sp.scatter_um = sp.scatter_um.map(|v| v * magnify);
        sp.dir_sigma_um = sp.dir_sigma_um.map(|v| v * magnify);
        let gr = rev_mag.granularity.as_mut().unwrap();
        gr.aperture_um *= magnify;
        gr.cloud_diameter_um *= magnify;
        let mag_lib = Arc::new(
            FilmLibrary::new([
                data::portra().clone(),
                rev_mag,
                data::portra_endura().clone(),
            ])
            .unwrap(),
        );
        let mut neg_s = NegativeStage::new(&gpu.device, mag_lib.clone());
        let mut prt_s = PrintStage::new(&gpu.device, mag_lib);

        let size = Size::new(512, 320);
        let mut pixels = vec![[0.18f32; 3]; size.pixels() as usize];
        for y in 0..size.height {
            for x in 0..size.width {
                let idx = (y * size.width + x) as usize;
                if (60..110).contains(&x) && (50..100).contains(&y) {
                    pixels[idx] = [5.0, 4.5, 4.0];
                } else if (180..280).contains(&x) && (60..200).contains(&y) {
                    let bright = ((x / 10) + (y / 10)) % 2 == 0;
                    pixels[idx] = if bright { [0.85; 3] } else { [0.03; 3] };
                } else if (320..460).contains(&x) && (80..240).contains(&y) {
                    pixels[idx] = match (y - 80) / 54 {
                        0 => [0.75, 0.06, 0.05],
                        1 => [0.06, 0.68, 0.06],
                        _ => [0.05, 0.08, 0.72],
                    };
                }
            }
        }
        let img = LinearImage::from_f32(size, pixels);
        let full_params = FilmParams {
            exposure: 0.2,
            halation: 37.5,
            grain: 1.0,
            frame,
            ..Default::default()
        };
        let mut full_st = state(&full_params);
        full_st.film.stock = rev_id.clone();
        let (c_tex, out_rgb) = run_stages(gpu, &mut neg_s, &mut prt_s, &full_st, &img);
        let m = prt_s.model().expect("装好了").clone();
        let ref_neg = reference::trace_negative_image(&m, &full_params, size, &img.values);
        let c_gpu = gpu.read_rgba32f(&c_tex);
        let c_err = c_gpu
            .iter()
            .zip(&ref_neg.c_out)
            .flat_map(|(g, r)| (0..3).map(move |k| (f64::from(g[k]) - r[k]).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "反转片空间+DIR+颗粒 c′（放大 {magnify} 倍，{}）：最大误差 {c_err:.3e}，阈值 2.0e-4",
            gpu.info.name
        );
        assert!(c_err <= 2e-4);

        let ref_rgb = reference::apply_image(&m, &full_params, size, &img.values);
        let code_err = out_rgb
            .iter()
            .zip(&ref_rgb)
            .flat_map(|(g, r)| (0..3).map(move |k| (code(r[k]) - code(f64::from(g[k]))).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "反转片完整输出（放大 {magnify} 倍，{}）：最大差 {code_err:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
            gpu.info.name
        );
        assert!(code_err <= MAX_CODE_ERROR);
    }
}

/// 规格第 23 节（Phase 1）：彩色负片底片直扫（标准与柔顺）的 GPU 逐级对比——
/// `probe_direct_neg_unmix`（u(c) ≤ 1e-4）+ 完整输出（10 位码值 ≤ 0.1）+ 含空间/DIR/颗粒整图对比，
/// 以及标准 ↔ 柔顺切换复用 GPU 去串色表缓冲。
#[test]
fn direct_neg_scan_matches_reference_at_every_stage() {
    use crate::film::{DIRECT_SCAN_SOFT_ID, DIRECT_SCAN_STANDARD_ID};

    let Some(gpu) = test_gpu::gpu() else {
        return;
    };
    let lib = library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib.clone());
    let input = sweep_input();

    for (paper_id, model, params) in [
        (
            DIRECT_SCAN_STANDARD_ID,
            data::portra_direct_scan_standard(),
            FilmParams {
                exposure: 0.35,
                print_exposure: -0.4,
                filters: [12.0, -8.0, 5.0],
                ..FilmParams::pixel_only()
            },
        ),
        (
            DIRECT_SCAN_SOFT_ID,
            data::portra_direct_scan_soft(),
            FilmParams {
                exposure: -0.5,
                print_exposure: 0.75,
                filters: [-15.0, 6.0, -10.0],
                ..FilmParams::pixel_only()
            },
        ),
    ] {
        let mut st = state(&params);
        st.print.paper = paper_id.into();
        let traces: Vec<Trace> = input
            .values
            .iter()
            .map(|&x| reference::trace(model, &params, x))
            .collect();
        // 用无散射的纯 L2 c 喂入 PrintStage，单独隔离直扫去串色与 S 曲线的逐像素误差。
        let pure_c: Vec<[f32; 4]> = traces
            .iter()
            .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
            .collect();
        let pure_c_tex = gpu.upload_texture(
            NEGATIVE_FORMAT,
            input.size.width,
            input.size.height,
            &f32_bytes(&pure_c),
        );
        let out_tex = PrintStage::create_output(&gpu.device, input.size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        print.apply(handles(gpu), &mut encoder, &st, &pure_c_tex, &out_tex);
        gpu.submit_and_wait(encoder);
        let out_rgb = gpu.read_rgba32f(&out_tex);

        // 1. 探针比对 33³ 四面体去串色净密度 u(c)。
        let probe_u = run_print_probe(
            gpu,
            &print,
            &pure_c_tex,
            input.size,
            "probe_direct_neg_unmix",
        );
        check_values(
            gpu,
            &probe_u,
            &input,
            &traces,
            &format!("底片直扫 {paper_id} u(c)"),
            1e-4,
            |t| t.log_h_print,
            |a, b| (a - b).abs(),
        );

        // 2. 完整输出工作空间线性 RGB（10 位码值 ≤ 0.1）。
        let worst_code = out_rgb
            .iter()
            .zip(&traces)
            .flat_map(|(g, t)| (0..3).map(move |k| (code(t.rgb[k]) - code(f64::from(g[k]))).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "底片直扫 {paper_id} 完整输出（{}）：最大差 {worst_code:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
            gpu.info.name
        );
        assert!(worst_code <= MAX_CODE_ERROR);
    }

    // 3. 含完整空间散射、光晕、解耦 DIR 与低密度防偏置颗粒的整图对比。
    let size = Size::new(320, 240);
    let mut pixels = vec![[0.18f32; 3]; size.pixels() as usize];
    for y in 0..size.height {
        for x in 0..size.width {
            let idx = (y * size.width + x) as usize;
            if x < 80 {
                // 含纯黑与 −3 EV 极暗区，同时考验 P0-5 低密度颗粒包络 GPU vs f64 精度。
                pixels[idx] = if y < 120 { [0.0; 3] } else { [0.0225; 3] };
            } else if x < 160 {
                let hi = ((x / 8) + (y / 8)) % 2 == 0;
                pixels[idx] = if hi { [0.9; 3] } else { [0.03; 3] };
            } else if x < 240 {
                pixels[idx] = [0.65, 0.12, 0.08];
            } else {
                pixels[idx] = [3.0, 2.5, 2.0];
            }
        }
    }
    let img = LinearImage::from_f32(size, pixels);
    let full_params = FilmParams {
        exposure: 0.25,
        halation: 25.0,
        grain: 1.0,
        print_exposure: -0.2,
        filters: [5.0, -4.0, 3.0],
        ..Default::default()
    };
    let mut full_st = state(&full_params);
    full_st.print.paper = DIRECT_SCAN_STANDARD_ID.into();
    let (_, out_rgb) = run_stages(gpu, &mut negative, &mut print, &full_st, &img);
    let ref_rgb = reference::apply_image(
        data::portra_direct_scan_standard(),
        &full_params,
        size,
        &img.values,
    );
    let worst = out_rgb
        .iter()
        .zip(&ref_rgb)
        .flat_map(|(g, r)| (0..3).map(move |k| (code(r[k]) - code(f64::from(g[k]))).abs()))
        .fold(0.0f64, f64::max);
    eprintln!(
        "底片直扫完整空间+DIR+P0-5颗粒输出（{}）：最大差 {worst:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
        gpu.info.name
    );
    assert!(worst <= MAX_CODE_ERROR);
}

/// 规格第 24.2–24.3 节（Phase 2）：DIR 释放 + 第 4 青感捐助层（`.w` 打包）GPU 逐级比对 f64 参考，
/// 涵盖多种场景光源的 `probe_l1`（含 `.w` 第 4 层 lg H）、整图 N1/N2/N3 含 `.w` 通道与最终输出码值误差。
#[test]
fn donor_layer_and_dir_release_match_reference() {
    use crate::film::DonorSpatial;
    use crate::film::bw::BwFilter;
    use crate::film::spectral::Spectrum;

    let gpu = gpu_or_skip!();
    let mut stock = data::portra().clone();
    stock.id = "test-fuji-donor-gpu".into();
    let cl_sens: Spectrum = std::array::from_fn(|i| {
        let lam = 380.0 + 5.0 * i as f64;
        let d = (lam - 490.0) / 22.0;
        0.3 - 0.5 * d * d
    });
    stock.donor_sensitivity = Some(cl_sens);
    stock.spatial.as_mut().unwrap().donor = Some(DonorSpatial {
        weights: [0.25, 0.0, 0.0],
    });
    let stock_id = stock.id.clone();
    let lib = Arc::new(
        FilmLibrary::new([data::portra().clone(), stock, data::portra_endura().clone()]).unwrap(),
    );
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);

    // 1. 几档负片曝光下的 probe_l1（含 .w 通道第 4 层 lg H）比对 f64 参考。
    let sweep = sweep_input();
    for exposure in [-1.5, 0.35, 2.0] {
        let params = FilmParams {
            exposure,
            ..FilmParams::pixel_only()
        };
        let mut st = state(&params);
        st.film.stock = stock_id.clone();
        let _ = run_stages(gpu, &mut negative, &mut print, &st, &sweep);
        let m = model(&print);
        let [lo, hi] = m.negative_curve.range;
        let probe = run_negative_probe(gpu, &negative, &sweep, "probe_l1", false);
        let mut worst_cl = 0.0f64;
        for (g, &x) in probe.iter().zip(&sweep.values) {
            let expected_cl =
                reference::negative_exposure_with_donor(&m, params.exposure, BwFilter::None, x)[3];
            let e = (expected_cl.clamp(lo, hi) - f64::from(g[3]).clamp(lo, hi)).abs();
            worst_cl = worst_cl.max(e);
        }
        eprintln!(
            "第 4 青感层 L1 lg H_CL（负片曝光 {exposure:+}，{}）：最大误差 {worst_cl:.3e}，阈值 {MAX_LOG_H_ERROR:.1e}",
            gpu.info.name
        );
        assert!(worst_cl <= MAX_LOG_H_ERROR);
    }

    // 2. 完整 2D 空间+DIR+第 4 青感层+颗粒全链路（含 .w 通道逐级与最终码值校验）。
    let size = Size::new(320, 240);
    let mut pixels = vec![[0.18f32; 3]; size.pixels() as usize];
    for y in 0..size.height {
        for x in 0..size.width {
            let idx = (y * size.width + x) as usize;
            if (30..90).contains(&x) && (30..90).contains(&y) {
                pixels[idx] = [5.0, 4.5, 4.0];
            } else if (120..210).contains(&x) && (40..200).contains(&y) {
                let hi = ((x / 8) + (y / 8)) % 2 == 0;
                pixels[idx] = if hi {
                    [0.08, 0.65, 0.55]
                } else {
                    [0.55, 0.08, 0.06]
                };
            } else if (230..300).contains(&x) {
                pixels[idx] = [0.05, 0.45, 0.40];
            }
        }
    }
    let img = LinearImage::from_f32(size, pixels);
    let full_params = FilmParams {
        exposure: 0.2,
        halation: 32.5,
        grain: 1.0,
        ..Default::default()
    };
    let mut st = state(&full_params);
    st.film.stock = stock_id;
    let (c_tex, out_rgb) = run_stages(gpu, &mut negative, &mut print, &st, &img);
    let m = model(&print);
    let expected = reference::trace_negative_image(&m, &full_params, size, &img.values);
    let scratch = negative.scratch().expect("跑过负片环节");

    let max_w = |gpu_px: &[[f32; 4]], ref_w: &[f64]| -> f64 {
        gpu_px
            .iter()
            .zip(ref_w)
            .map(|(g, &r)| (f64::from(g[3]) - r).abs())
            .fold(0.0f64, f64::max)
    };
    let err_e_cl = max_w(&gpu.read_rgba32f(&scratch.e_tex), &expected.linear_e_cl);
    let err_lh_cl = max_w(
        &gpu.read_rgba32f(&scratch.log_h_tex),
        &expected.scattered_log_h_cl,
    );
    let err_r_cl = max_w(&gpu.read_rgba32f(&scratch.c0_tex), &expected.r_cl);
    let c_gpu = gpu.read_rgba32f(&c_tex);
    let err_c = c_gpu
        .iter()
        .zip(&expected.c_out)
        .flat_map(|(g, r)| (0..3).map(move |k| (f64::from(g[k]) - r[k]).abs()))
        .fold(0.0f64, f64::max);
    let ref_rgb = reference::apply_image(&m, &full_params, size, &img.values);
    let err_code = out_rgb
        .iter()
        .zip(&ref_rgb)
        .flat_map(|(g, r)| (0..3).map(move |k| (code(r[k]) - code(f64::from(g[k]))).abs()))
        .fold(0.0f64, f64::max);
    eprintln!(
        "第 4 青感层+DIR 全链路（{}）：E_CL={err_e_cl:.3e} lgH_CL={err_lh_cl:.3e} r_CL={err_r_cl:.3e} c′={err_c:.3e} 码值={err_code:.4}",
        gpu.info.name
    );
    assert!(err_e_cl <= 1e-4);
    assert!(err_lh_cl <= 5e-4);
    assert!(err_r_cl <= 5e-5);
    assert!(err_c <= 2e-4);
    assert!(err_code <= MAX_CODE_ERROR);
}

/// 规格第 25.1–25.2 节（Phase 3）：VISION 2383（LAD + 5400 K 氙灯 + 3 通道窄带印片灯）与
/// 彩色/黑白反射相纸表面质感（Matte）GPU 逐级比对 f64 参考。
#[test]
fn vision_2383_and_print_surface_match_reference() {
    use crate::film::PrintSurface;

    let gpu = gpu_or_skip!();
    let lib = library();
    let mut print = PrintStage::new(&gpu.device, lib);
    let input = sweep_input();

    // 1. VISION3 250D → VISION 2383 电影正片（probe L3/L4/L5 + 完整输出码值）
    {
        let params = FilmParams {
            exposure: 0.2,
            print_exposure: 0.35,
            filters: [-6.0, 4.0, 2.0],
            ..FilmParams::pixel_only()
        };
        let mut st = state(&params);
        st.film.stock = "kodak-vision3-250d".into();
        st.print.paper = "kodak-vision-2383".into();
        st.print.surface = PrintSurface::Matte; // 电影正片应自动忽略纸面

        let model_2383 = data::vision3_2383_model();
        let traces: Vec<Trace> = input
            .values
            .iter()
            .map(|&x| reference::trace(model_2383, &params, x))
            .collect();
        let pure_c: Vec<[f32; 4]> = traces
            .iter()
            .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
            .collect();
        let pure_c_tex = gpu.upload_texture(
            NEGATIVE_FORMAT,
            input.size.width,
            input.size.height,
            &f32_bytes(&pure_c),
        );
        let out_tex = PrintStage::create_output(&gpu.device, input.size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        print.apply(handles(gpu), &mut encoder, &st, &pure_c_tex, &out_tex);
        gpu.submit_and_wait(encoder);
        let out_rgb = gpu.read_rgba32f(&out_tex);

        let probe_l3 = run_print_probe(gpu, &print, &pure_c_tex, input.size, "probe_log_h_print");
        check_values(
            gpu,
            &probe_l3,
            &input,
            &traces,
            "2383 L3 窄带加法印片 lg H′",
            5e-5,
            |t| t.log_h_print,
            |a, b| (a - b).abs(),
        );
        let probe_l5 = run_print_probe(gpu, &print, &pure_c_tex, input.size, "probe_xyz");
        check_values(
            gpu,
            &probe_l5,
            &input,
            &traces,
            "2383 L5 5400K 氙灯 XYZ",
            2e-4,
            |t| t.xyz,
            |a, b| (a - b).abs() / b.abs().max(1e-12),
        );
        let worst_code = out_rgb
            .iter()
            .zip(&traces)
            .flat_map(|(g, t)| (0..3).map(move |k| (code(t.rgb[k]) - code(f64::from(g[k]))).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "VISION 2383 LAD 输出（{}）：最大差 {worst_code:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
            gpu.info.name
        );
        assert!(worst_code <= MAX_CODE_ERROR);
    }

    // 2. 彩色反射相纸 Matte（Portra 400 → Supra Endura Matte）
    {
        let params = FilmParams {
            exposure: 0.1,
            print_exposure: -0.25,
            filters: [5.0, -3.0, 2.0],
            ..FilmParams::pixel_only()
        };
        let mut st = state(&params);
        st.print.surface = PrintSurface::Matte;
        let model_matte = data::portra_supra_matte_model();
        let traces: Vec<Trace> = input
            .values
            .iter()
            .map(|&x| reference::trace(model_matte, &params, x))
            .collect();
        let pure_c: Vec<[f32; 4]> = traces
            .iter()
            .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
            .collect();
        let pure_c_tex = gpu.upload_texture(
            NEGATIVE_FORMAT,
            input.size.width,
            input.size.height,
            &f32_bytes(&pure_c),
        );
        let out_tex = PrintStage::create_output(&gpu.device, input.size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        print.apply(handles(gpu), &mut encoder, &st, &pure_c_tex, &out_tex);
        gpu.submit_and_wait(encoder);
        let out_rgb = gpu.read_rgba32f(&out_tex);

        let worst_code = out_rgb
            .iter()
            .zip(&traces)
            .flat_map(|(g, t)| (0..3).map(move |k| (code(t.rgb[k]) - code(f64::from(g[k]))).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "彩色相纸 Matte 输出（{}）：最大差 {worst_code:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
            gpu.info.name
        );
        assert!(worst_code <= MAX_CODE_ERROR);
    }

    // 3. 黑白反射相纸 Matte（Tri-X 400 → Multigrade V RC Matte）
    {
        let params = FilmParams {
            exposure: -0.2,
            print_exposure: 0.3,
            bw_grade: 3.0,
            ..FilmParams::pixel_only()
        };
        let mut st = state(&params);
        st.film.stock = "kodak-tri-x-400".into();
        st.print.bw_paper = "ilford-multigrade-v-rc".into();
        st.print.bw_grade = 3.0;
        st.print.surface = PrintSurface::Matte;
        let model_bw_matte = data::tri_x_rc_matte_model();
        let traces: Vec<Trace> = input
            .values
            .iter()
            .map(|&x| reference::trace(model_bw_matte, &params, x))
            .collect();
        let pure_c: Vec<[f32; 4]> = traces
            .iter()
            .map(|t| [t.c[0] as f32, t.c[1] as f32, t.c[2] as f32, 1.0])
            .collect();
        let pure_c_tex = gpu.upload_texture(
            NEGATIVE_FORMAT,
            input.size.width,
            input.size.height,
            &f32_bytes(&pure_c),
        );
        let out_tex = PrintStage::create_output(&gpu.device, input.size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        print.apply(handles(gpu), &mut encoder, &st, &pure_c_tex, &out_tex);
        gpu.submit_and_wait(encoder);
        let out_rgb = gpu.read_rgba32f(&out_tex);

        let worst_code = out_rgb
            .iter()
            .zip(&traces)
            .flat_map(|(g, t)| (0..3).map(move |k| (code(t.rgb[k]) - code(f64::from(g[k]))).abs()))
            .fold(0.0f64, f64::max);
        eprintln!(
            "黑白相纸 Matte 输出（{}）：最大差 {worst_code:.4} 个 10 位码值，阈值 {MAX_CODE_ERROR}",
            gpu.info.name
        );
        assert!(worst_code <= MAX_CODE_ERROR);
    }
}

use crate::film::{DIRECT_SCAN_SOFT_ID as SOFT_SCAN, DIRECT_SCAN_STANDARD_ID as STANDARD_SCAN};

/// 第 27 节开头的整链精度：四条路径各自构造极端的非零组合（光晕 80 + 七项基础参数都不为 0），GPU 对 f64 参考
/// 全链误差 ≤ 1 个 10 位码值（目标 < 0.05）；黑白严格 R = G = B。
#[test]
fn basic_adjustments_match_reference_on_all_paths() {
    const LIMIT: f64 = 1.0;
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    let lib = library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);
    let extreme = FilmParams {
        exposure: 0.6,
        temperature: -70.0,
        tint: 35.0,
        halation: 80.0,
        grain: 1.0,
        print_exposure: -0.4,
        filters: [8.0, -6.0, 12.0],
        contrast: 45.0,
        highlights: -80.0,
        shadows: 60.0,
        saturation: 40.0,
        color_depth: 75.0,
        bw_grade: 3.0,
        ..FilmParams::default()
    };
    let other = FilmParams {
        temperature: 90.0,
        tint: -60.0,
        contrast: -60.0,
        highlights: 70.0,
        shadows: -50.0,
        saturation: -55.0,
        color_depth: 20.0,
        ..extreme.clone()
    };
    for (label, stock, paper, params) in [
        (
            "Portra 400 → Supra Endura",
            "kodak-portra-400",
            "kodak-supra-endura",
            &extreme,
        ),
        (
            "Portra 400 → Supra Endura（另一组）",
            "kodak-portra-400",
            "kodak-supra-endura",
            &other,
        ),
        (
            "VISION3 250D → 2383",
            "kodak-vision3-250d",
            "kodak-vision-2383",
            &extreme,
        ),
        (
            "Portra 400 底片直扫",
            "kodak-portra-400",
            STANDARD_SCAN,
            &extreme,
        ),
        (
            "Portra 400 底片直扫（柔顺，另一组）",
            "kodak-portra-400",
            SOFT_SCAN,
            &other,
        ),
        ("Velvia 50", "fujichrome-velvia-50", "", &extreme),
        ("Velvia 50（另一组）", "fujichrome-velvia-50", "", &other),
        ("Tri-X 400 → MG V RC", "kodak-tri-x-400", "", &extreme),
    ] {
        let mut st = state(params);
        st.film.stock = stock.into();
        if !paper.is_empty() {
            st.print.paper = paper.into();
        }
        let (_, output) = run_stages(gpu, &mut negative, &mut print, &st, &input);
        let model = model(&print);
        let expected = reference::apply_image(&model, params, input.size, &input.values);
        let mut worst = (0.0f64, 0usize);
        for (i, (pixel, e)) in output.iter().zip(&expected).enumerate() {
            if model.mono {
                assert!(
                    pixel[0] == pixel[1] && pixel[1] == pixel[2],
                    "{label} R = G = B"
                );
            }
            for k in 0..3 {
                let err = (code(e[k]) - code(f64::from(pixel[k]))).abs();
                if err.is_nan() || err > worst.0 {
                    worst = (err, i);
                }
            }
        }
        eprintln!(
            "基础调参整链 {label}（{}）：最大差 {:.4} 个 10 位码值（输入 {:?}），阈值 {LIMIT}（目标 < 0.05）",
            gpu.info.name, worst.0, input.values[worst.1]
        );
        assert!(worst.0 <= LIMIT, "{label}");
    }
}

/// 第 27.3 节的 Oklab 色彩单独一级：`probe_oklab_color` 对 `oklab_color_adjust`（输入当成工作空间线性 RGB）。
#[test]
fn oklab_color_probe_matches_reference() {
    const LIMIT: f64 = 1e-4;
    let gpu = gpu_or_skip!();
    let (mut negative, mut print) = default_stages(gpu);
    let size = Size::new(257, 131);
    let pixels: Vec<[f32; 3]> = (0..size.pixels() as u32)
        .map(|i| {
            let r = [0, 1, 2].map(|k| uniform01((i * 3 + k) ^ 0x0c1a));
            match i % 5 {
                0 => [r[0]; 3].map(|v| v as f32),
                1 => r.map(|v| (1.3 * v) as f32),
                2 => r.map(|v| (0.02 * v) as f32),
                3 => [r[0] as f32, (0.05 * r[1]) as f32, (0.05 * r[2]) as f32],
                _ => r.map(|v| (-0.05 + 0.6 * v) as f32),
            }
        })
        .collect();
    let input = LinearImage::from_f32(size, pixels);
    let texture = input.upload(gpu);
    for (saturation, color_depth) in [
        (60.0, 0.0),
        (-100.0, 0.0),
        (0.0, 100.0),
        (100.0, 100.0),
        (-40.0, 55.0),
    ] {
        let params = FilmParams {
            saturation,
            color_depth,
            ..FilmParams::pixel_only()
        };
        let _ = run_stages(gpu, &mut negative, &mut print, &state(&params), &input);
        let probe = run_print_probe(gpu, &print, &texture, size, "probe_oklab_color");
        let adjust = reference::ColorAdjust::new(saturation, color_depth);
        let mut worst = 0.0f64;
        for (g, x) in probe.iter().zip(&input.values) {
            let e = reference::oklab_color_adjust(&adjust, *x);
            let scale = x.iter().map(|v| v.abs()).fold(0.0, f64::max).max(1e-3);
            for k in 0..3 {
                worst = worst.max((f64::from(g[k]) - e[k]).abs() / scale);
            }
        }
        eprintln!(
            "Oklab 色彩 {saturation:+}、色彩深度 {color_depth}（{}）：最大误差 {worst:.2e}（相对输入最大分量，阈值 {LIMIT:.0e}）",
            gpu.info.name
        );
        assert!(worst <= LIMIT);
    }
}

/// 规格第 27.4 节：四通道色调曲线单级探针（`probe_tone_curve`）、四条渲染路径全链对 f64 参考，
/// 以及拖动曲线点 100% 命中 `NegativeStage` 缓存。
#[test]
fn tone_curve_probe_all_paths_and_negative_cache_hit() {
    use crate::film::curve::{ToneCurve, ToneCurveLut};

    const PROBE_LIMIT: f64 = 1e-4;
    const CHAIN_LIMIT: f64 = 1.0;

    let gpu = gpu_or_skip!();
    let lib = library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib.clone());

    let curve = ToneCurve {
        rgb: vec![[0.0, 0.04], [0.25, 0.18], [0.75, 0.84], [1.0, 0.96]],
        r: vec![[0.0, 0.0], [0.5, 0.57], [1.0, 1.0]],
        g: vec![[0.0, 0.0], [0.5, 0.49], [1.0, 1.0]],
        b: vec![[0.0, 0.03], [0.5, 0.44], [1.0, 0.95]],
    };

    // 1. 单独一级探针 probe_tone_curve 对 f64 ToneCurveLut::apply_rgb。
    let size = Size::new(129, 65);
    let pixels: Vec<[f32; 3]> = (0..size.pixels() as u32)
        .map(|i| {
            let r = [0, 1, 2].map(|k| uniform01((i * 3 + k) ^ 0x5c3e));
            match i % 4 {
                0 => [r[0] as f32; 3],
                1 => r.map(|v| (1.25 * v) as f32),
                2 => r.map(|v| (0.015 * v) as f32),
                _ => r.map(|v| (-0.05 + 0.9 * v) as f32),
            }
        })
        .collect();
    let input = LinearImage::from_f32(size, pixels);
    let texture = input.upload(gpu);
    let params = FilmParams {
        curve: curve.clone(),
        ..FilmParams::default()
    };
    let _ = run_stages(gpu, &mut negative, &mut print, &state(&params), &input);
    let probe = run_print_probe(gpu, &print, &texture, size, "probe_tone_curve");
    let lut = ToneCurveLut::build(&curve, false);
    let mut probe_worst = 0.0f64;
    for (g, x) in probe.iter().zip(&input.values) {
        let e = lut.apply_rgb(*x);
        for k in 0..3 {
            probe_worst = probe_worst.max((f64::from(g[k]) - e[k]).abs());
        }
    }
    eprintln!(
        "四通道曲线探针（{}）：最大绝对误差 {probe_worst:.2e}（阈值 {PROBE_LIMIT:.0e}）",
        gpu.info.name
    );
    assert!(probe_worst <= PROBE_LIMIT);

    // 2. 四条路径全链对 f64 参考（光学相纸、底片直扫、反转片、黑白）。
    const STANDARD_SCAN: &str = crate::film::DIRECT_SCAN_STANDARD_ID;
    let small_size = Size::new(48, 32);
    let small_pixels: Vec<[f32; 3]> = (0..small_size.pixels() as u32)
        .map(|i| {
            let r = [0, 1, 2].map(|k| uniform01((i * 3 + k) ^ 0x91a7));
            r.map(|v| (0.01 + 1.2 * v) as f32)
        })
        .collect();
    let small_input = LinearImage::from_f32(small_size, small_pixels);
    for (label, stock, paper) in [
        (
            "Portra 400 → Supra Endura",
            "kodak-portra-400",
            "kodak-supra-endura",
        ),
        ("Portra 400 底片直扫", "kodak-portra-400", STANDARD_SCAN),
        ("Velvia 50 反转片", "fujichrome-velvia-50", ""),
        ("Tri-X 400 黑白相纸", "kodak-tri-x-400", ""),
    ] {
        let mut st = state(&params);
        st.film.stock = stock.into();
        if !paper.is_empty() {
            st.print.paper = paper.into();
        }
        let (_, output) = run_stages(gpu, &mut negative, &mut print, &st, &small_input);
        let m = model(&print);
        let expected = reference::apply_image(&m, &params, small_input.size, &small_input.values);
        let mut worst = 0.0f64;
        for (px, e) in output.iter().zip(&expected) {
            if m.mono {
                assert!(
                    px[0] == px[1] && px[1] == px[2],
                    "{label}：黑白曲线输出须逐位 R=G=B，实测 {px:?}"
                );
            }
            for k in 0..3 {
                worst = worst.max((code(f64::from(px[k])) - code(e[k])).abs());
            }
        }
        eprintln!(
            "曲线整链 {label}（{}）：最大差 {worst:.4} 个 10 位码值（阈值 {CHAIN_LIMIT}）",
            gpu.info.name
        );
        assert!(worst <= CHAIN_LIMIT, "{label}");
    }

    // 3. 拖动曲线点 100% 命中 NegativeStage 缓存。
    let mut pipeline = crate::chain::pipeline(
        &gpu.device,
        lib,
        crate::display_encode::DisplaySpace::Srgb,
        crate::display_encode::ChannelOrder::Rgba,
    );
    let in_tex = small_input.upload(gpu);
    let mut st = EditState::default();
    let run = |pipeline: &mut crate::pipeline::Pipeline, st: &EditState| {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let rp = crate::pipeline::RenderParams::new(
            st,
            crate::pipeline::RenderGeometry::unscaled(small_size),
        );
        let _ = pipeline.record(
            crate::pipeline::Gpu {
                device: &gpu.device,
                queue: &gpu.queue,
            },
            &rp,
            &mut encoder,
            &in_tex,
        );
        gpu.submit_and_wait(encoder);
    };
    run(&mut pipeline, &st);
    let hits_before = pipeline.cache_hits();
    st.curve.rgb = vec![[0.0, 0.02], [0.5, 0.6], [1.0, 0.98]];
    run(&mut pipeline, &st);
    assert!(
        pipeline.cache_hits() > hits_before,
        "修改曲线应命中 NegativeStage 负片缓存"
    );
}

/// 视频时域帧种子 `frame_seed`：颗粒哈希在 GPU 与 f64 参考逐位一致、帧间近似独立，
/// 且 `Pipeline` 缓存键区分 `frame_seed`（同帧调印放仍命中缓存，换帧必重算颗粒）。
#[test]
fn frame_seed_grain_decorrelates_and_respects_pipeline_cache() {
    let gpu = gpu_or_skip!();
    let lib = library();
    let size = Size::new(64, 48);

    // 1. CPU 参考跨帧去相关校验（frame_seed=0 vs 1 vs 2）。
    let mut sum_ab = 0.0f64;
    let mut sum_a2 = 0.0f64;
    let mut sum_b2 = 0.0f64;
    for y in 0..size.height {
        for x in 0..size.width {
            assert_eq!(
                spatial::grain_sums(x, y),
                spatial::grain_sums_for_frame(x, y, 0)
            );
            let z1 = spatial::grain_z_for_frame(x, y, 1);
            let z2 = spatial::grain_z_for_frame(x, y, 2);
            for k in 0..3 {
                sum_ab += z1[k] * z2[k];
                sum_a2 += z1[k] * z1[k];
                sum_b2 += z2[k] * z2[k];
            }
        }
    }
    let corr = (sum_ab / (sum_a2 * sum_b2).sqrt()).abs();
    assert!(corr < 0.05, "相邻帧颗粒相关性过高：{corr}");

    // 2. GPU 负片输出：seed=0 与默认一致，seed=1 与 seed=2 明显不同，且同帧调印放命中缓存。
    let input = LinearImage::from_f32(size, vec![[0.18, 0.18, 0.18]; size.pixels() as usize]);
    let in_tex = input.upload(gpu);
    let mut pipeline = crate::chain::pipeline(
        &gpu.device,
        lib,
        crate::display_encode::DisplaySpace::Srgb,
        crate::display_encode::ChannelOrder::Rgba,
    );
    let mut st = EditState::default();
    st.film.grain = 1.5;

    let run = |pipeline: &mut crate::pipeline::Pipeline, st: &EditState, seed: u32| {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let rp =
            crate::pipeline::RenderParams::new(st, crate::pipeline::RenderGeometry::unscaled(size))
                .with_frame_seed(seed);
        let out = pipeline
            .record(
                crate::pipeline::Gpu {
                    device: &gpu.device,
                    queue: &gpu.queue,
                },
                &rp,
                &mut encoder,
                &in_tex,
            )
            .clone();
        gpu.submit_and_wait(encoder);
        gpu.read_rgba8(&out)
    };

    let f0 = run(&mut pipeline, &st, 0);
    let f1 = run(&mut pipeline, &st, 1);
    let hits_after_f1 = pipeline.cache_hits();
    // 同一帧（seed=1）改印放曝光应命中负片缓存。
    st.print.exposure = 0.25;
    let _ = run(&mut pipeline, &st, 1);
    assert!(
        pipeline.cache_hits() > hits_after_f1,
        "同一视频帧修改印放参数应命中负片缓存"
    );
    // 切到下一帧（seed=2）不能误命中 seed=1 的缓存。
    st.print.exposure = 0.0;
    let hits_before_f2 = pipeline.cache_hits();
    let f2 = run(&mut pipeline, &st, 2);
    assert_eq!(
        pipeline.cache_hits(),
        hits_before_f2,
        "切换视频帧种子后不应误命中上一帧负片缓存"
    );

    let diff_01 = f0.iter().zip(&f1).filter(|(a, b)| a != b).count();
    let diff_12 = f1.iter().zip(&f2).filter(|(a, b)| a != b).count();
    assert!(
        diff_01 > (size.pixels() as usize) / 2 && diff_12 > (size.pixels() as usize) / 2,
        "不同帧种子应生成明显不同的胶片颗粒分布：diff_01={diff_01}, diff_12={diff_12}"
    );
}
