//! GPU 版本和 f64 参考逐级对比（AGENTS.md 的验证闭环，规格第 6.3 节）。
//!
//! 测试专用的着色器入口（`probe.wgsl`）把每一级的结果读回，和参考的同一级比；最后一级用正式的
//! [`FilmStage`]。每一级的误差都是从输入一路累积过来的。阈值写成常量，和规格第 6.3 节的表一致；
//! 测试打印实测值和阈值。

use std::sync::{Arc, OnceLock};

use super::data;
use crate::display_encode::reference::{srgb_encode, uniform01};
use crate::edit::{EditState, Film, Print};
use crate::film::gpu::{SHADER_SOURCE, WORKGROUP_SIZE, bind_group_layout, table_entries};
use crate::film::reference::{self, FilmParams, Trace};
use crate::film::{FilmLibrary, FilmModel, FilmStage, TEXTURE_FORMAT};
use crate::pipeline::{Gpu, Size};
use crate::testing::gpu::{self as test_gpu, TestGpu, f32_bytes};

// ---------------------------------------------------------------------------
// 阈值（规格第 6.3 节）
// ---------------------------------------------------------------------------

// 前五个是逐级对比的阈值：2026-11-23 在 Apple M1 Pro（Metal）上实测值的 6–10 倍，留给别的后端
// （超越函数 log2、exp2 的精度各后端不同，Metal 默认开快速数学）。误差都是从输入一路累积过来的。

/// L1 负片 lg H 的最大绝对误差（lg 单位），两边都先夹到负片特性曲线的范围里再比：L2 只读这个范围，
/// 范围外取端点值（规格第 11.2 节），左端以外的差对输出没有影响。不夹时最大的误差都出在色域外、
/// 亮度接近 0 的颜色上（亮度由几个大数相减得出，f32 的舍入和后端是否把乘加合成 FMA 决定了结果，
/// lg 再把相对误差放大），lavapipe 上到 1.6 × 10⁻³（lg H ≈ −5.1）；这个数只打印，不检查。
/// 夹到范围内实测：Metal 8.7 × 10⁻⁵（2026-11-23，未夹时），lavapipe 见规格第 6.3 节。
const MAX_LOG_H_ERROR: f64 = 5e-4;
/// L2 负片染料量 c 的最大绝对误差（峰值密度）。实测 5.7 × 10⁻⁶。
const MAX_C_ERROR: f64 = 5e-5;
/// L3 相纸 lg H′ 的最大绝对误差。实测 4.7 × 10⁻⁶。
const MAX_LOG_H_PRINT_ERROR: f64 = 5e-5;
/// L4 相纸染料量 p 的最大绝对误差。实测 7.0 × 10⁻⁶。
const MAX_P_ERROR: f64 = 1e-4;
/// L5 XYZ 的最大相对误差。实测 1.4 × 10⁻⁵。
const MAX_XYZ_RELATIVE_ERROR: f64 = 2e-4;
/// 胶片环节的输出按 QA-02 的量法（第 6.1 节：工作空间原色、sRGB 传递函数、乘 1023）的最大差：
/// 规格第 6.3 节分给胶片环节 0.1 个码值。
const MAX_CODE_ERROR: f64 = 0.1;

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

/// 一幅测试输入：上传给 GPU 的 f32，以及参考看到的同一组值（f64，精确）。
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
            TEXTURE_FORMAT,
            self.size.width,
            self.size.height,
            &self.bytes,
        )
    }
}

/// 稠密的测试集，约 100 万像素，宽高故意不是工作组的整数倍：
/// 灰阶（10⁻⁶ 到 30）、[0, 1]³ 和更亮的随机颜色、一个分量为 0 的饱和色、色域外（有负分量）的、
/// 两个最大分量相等的（分表的接缝）、原色和二次色、很暗的颜色；开头放一组特殊值。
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

/// 测试共用的库：仓库里的三个胶片包。
pub fn library() -> Arc<FilmLibrary> {
    static LIBRARY: OnceLock<Arc<FilmLibrary>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            Arc::new(
                FilmLibrary::new([
                    data::portra().clone(),
                    data::vision3().clone(),
                    data::endura().clone(),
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

pub fn state(params: &FilmParams) -> EditState {
    EditState {
        film: Film {
            exposure: params.exposure,
            ..Film::default()
        },
        print: Print {
            exposure: params.print_exposure,
            cyan: params.filters[0],
            magenta: params.filters[1],
            yellow: params.filters[2],
            ..Print::default()
        },
    }
}

/// 用正式的 [`FilmStage`] 跑一遍，读回输出。`stage` 已经装好第一对时不重新建表。
pub fn run_stage(
    gpu: &TestGpu,
    stage: &mut FilmStage,
    state: &EditState,
    input: &LinearImage,
) -> Vec<[f32; 4]> {
    let source = input.upload(gpu);
    let output = FilmStage::create_output(&gpu.device, input.size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    stage.apply(handles(gpu), &mut encoder, state, &source, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&output)
}

/// 跑 `probe.wgsl` 的一个入口。用 `stage` 的表和参数缓冲（先用同样的参数跑过一次 [`run_stage`]）。
fn run_probe(gpu: &TestGpu, stage: &FilmStage, input: &LinearImage, entry: &str) -> Vec<[f32; 4]> {
    let source = format!("{SHADER_SOURCE}\n{}", include_str!("../probe.wgsl"));
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let layout = bind_group_layout(&gpu.device, true);
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("film-probe"),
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
    let unused = FilmStage::create_output(&gpu.device, Size::new(1, 1));
    let unused_view = unused.create_view(&wgpu::TextureViewDescriptor::default());
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: input.size.pixels() * 16,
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
        wgpu::BindGroupEntry {
            binding: 8,
            resource: probe.as_entire_binding(),
        },
    ];
    entries.extend(table_entries(stage.tables().expect("跑过 run_stage")));
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("film-probe"),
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
            input.size.width.div_ceil(WORKGROUP_SIZE),
            input.size.height.div_ceil(WORKGROUP_SIZE),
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

// ---------------------------------------------------------------------------
// 逐级检查
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
/// 一级的比较：`error(参考, GPU, 通道)` 给出误差，最大值不超过 `limit`。
fn check_stage(
    gpu: &TestGpu,
    stage: &FilmStage,
    input: &LinearImage,
    traces: &[Trace],
    entry: &str,
    label: &str,
    limit: f64,
    pick: impl Fn(&Trace) -> [f64; 3],
    error: impl Fn(f64, f64) -> f64,
) {
    let probe = run_probe(gpu, stage, input, entry);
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

fn first_pair_stage(gpu: &TestGpu) -> FilmStage {
    let mut stage = FilmStage::new(&gpu.device, library());
    stage.load(
        &gpu.device,
        crate::film::DEFAULT_NEGATIVE,
        crate::film::DEFAULT_PAPER,
    );
    stage
}

fn model(stage: &FilmStage) -> Arc<FilmModel> {
    stage.model().expect("装好了").clone()
}

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

/// 逐级对比 L1–L5：第一对、默认参数。
#[test]
fn stages_match_reference() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    let mut stage = first_pair_stage(gpu);
    let params = FilmParams {
        exposure: 0.7,
        print_exposure: -0.3,
        filters: [5.0, -10.0, 20.0],
    };
    run_stage(gpu, &mut stage, &state(&params), &input);
    let model = model(&stage);
    let traces: Vec<Trace> = input
        .values
        .iter()
        .map(|&x| reference::trace(&model, &params, x))
        .collect();
    let absolute = |a: f64, b: f64| (a - b).abs();
    let [lo, hi] = model.negative_curve.range;
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_log_h",
        "L1 lg H（夹到负片特性曲线的范围）",
        MAX_LOG_H_ERROR,
        |t| t.log_h,
        |a, b| (a.clamp(lo, hi) - b.clamp(lo, hi)).abs(),
    );
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_log_h",
        "L1 lg H（不夹，只打印）",
        f64::INFINITY,
        |t| t.log_h,
        absolute,
    );
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_c",
        "L2 c",
        MAX_C_ERROR,
        |t| t.c,
        absolute,
    );
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_log_h_print",
        "L3 lg H′",
        MAX_LOG_H_PRINT_ERROR,
        |t| t.log_h_print,
        absolute,
    );
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_p",
        "L4 p",
        MAX_P_ERROR,
        |t| t.p,
        absolute,
    );
    check_stage(
        gpu,
        &stage,
        &input,
        &traces,
        "probe_xyz",
        "L5 XYZ（相对）",
        MAX_XYZ_RELATIVE_ERROR,
        |t| t.xyz,
        |a, b| (a - b).abs() / a.abs().max(1e-30),
    );
}

/// 正式的环节（L1–L5 的输出）按 QA-02 的量法和参考比，几组参数。
#[test]
fn output_matches_reference_in_codes() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    let mut stage = first_pair_stage(gpu);
    let model = model(&stage);
    for params in [
        FilmParams::default(),
        FilmParams {
            exposure: 2.5,
            print_exposure: -1.3,
            filters: [30.0, -45.0, 120.0],
        },
        FilmParams {
            exposure: -4.0,
            print_exposure: 2.0,
            filters: [-200.0, 200.0, 0.0],
        },
    ] {
        let output = run_stage(gpu, &mut stage, &state(&params), &input);
        let mut worst = (0.0f64, 0usize, 0usize);
        for (i, (pixel, &x)) in output.iter().zip(&input.values).enumerate() {
            assert_eq!(pixel[3], 1.0, "A 恒为 1");
            let expected = reference::trace(&model, &params, x).rgb;
            for k in 0..3 {
                let e = (code(expected[k]) - code(f64::from(pixel[k]))).abs();
                if e.is_nan() || e > worst.0 {
                    worst = (e, i, k);
                }
            }
        }
        let (e, i, k) = worst;
        eprintln!(
            "胶片环节输出 {params:?}（{}）：最大差 {e:.4} 个 10 位码值（像素 {i} 通道 {k}，输入 {:?}），阈值 {MAX_CODE_ERROR}",
            gpu.info.name, input.values[i]
        );
        assert!(e <= MAX_CODE_ERROR);
    }
}
