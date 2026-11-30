//! 输入转换的验证：GPU 版本和 f64 参考逐级对比，再和金样图比。
//!
//! 阈值和规格（`docs/specs/input-transform.md`）第 7 节一致，改阈值要同时改规格并写明理由。
//! 每个测试都把实测值和阈值打印出来（`cargo test -- --nocapture` 可见），方便看余量。

use super::camera::CameraColor;
use super::camera::tests::{synthetic_camera, synthetic_camera_space};
use super::gpu::{SHADER_SOURCE, WORKGROUP_SIZE};
use super::reference::{self, Mat3, PixelTrace};
use super::{
    ColorSpaceError, Curve, InputTransform, Parametric, SourceColorSpace, recover_highlights,
};
use crate::display_encode::reference::lowbias32;
use crate::pipeline::Size;
use crate::testing::golden::{self, RgbF32Image};
use crate::testing::gpu::{self as test_gpu, TestGpu};

// ---------------------------------------------------------------------------
// 阈值（规格第 7 节）
// ---------------------------------------------------------------------------

/// 2u = 2⁻²³（u = 2⁻²⁴ 是 f32 的单位舍入）。
const TWO_U: f64 = 1.0 / 8_388_608.0;

/// 第 2 级：除了 n_x + n_y 次加法，还有查表、两次权重除法（各按 3u）、两次乘法，共 8 个 u。
const AVERAGE_EXTRA_TERMS: f64 = 8.0;

/// 第 3 级：矩阵那一步自己的相对误差上限，2⁻²¹（4u 的 2 倍）。
const MATRIX_RELATIVE: f64 = 1.0 / 2_097_152.0;

/// 第 2 级阈值：(n_x + n_y + 8) · 2⁻²³ · A_参考。
fn average_bound(span: [u32; 2], average: f64) -> f64 {
    (f64::from(span[0] + span[1]) + AVERAGE_EXTRA_TERMS) * TWO_U * average
}

/// 第 3 级阈值：((n_x + n_y + 8) · 2⁻²³ + 2⁻²¹) · Σ_j |M_ij| · A_参考,j。
fn output_bound(trace: &PixelTrace, matrix: &Mat3, channel: usize) -> f64 {
    let relative =
        (f64::from(trace.span[0] + trace.span[1]) + AVERAGE_EXTRA_TERMS) * TWO_U + MATRIX_RELATIVE;
    let magnitude: f64 = (0..3)
        .map(|j| matrix[channel][j].abs() * trace.average[j])
        .sum();
    relative * magnitude
}

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

/// 一幅 8 位原图（v4，IN-03）。
struct CodeImage8 {
    size: Size,
    codes: Vec<[u8; 3]>,
}

impl CodeImage8 {
    fn new(size: Size, codes: Vec<[u8; 3]>) -> Self {
        assert_eq!(codes.len() as u64, size.pixels());
        Self { size, codes }
    }

    /// 上传成 rgba8uint 纹理，A 填 255（规格第 2 节：A 不读）。
    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        let bytes: Vec<u8> = self
            .codes
            .iter()
            .flat_map(|[r, g, b]| [*r, *g, *b, u8::MAX])
            .collect();
        gpu.upload_texture(
            super::INPUT_FORMAT_8,
            self.size.width,
            self.size.height,
            &bytes,
        )
    }
}

/// 全部 256 个 8 位码值，16 × 16，三个通道用不同的排列。
fn all_codes_8() -> CodeImage8 {
    let codes = (0..=u8::MAX)
        .map(|q| [q, q.wrapping_mul(53), q.wrapping_mul(197)])
        .collect();
    CodeImage8::new(Size::new(16, 16), codes)
}

/// 伪随机 8 位码值。
fn random_codes_8(size: Size, salt: u32) -> CodeImage8 {
    let codes = (0..size.pixels() as u32)
        .map(|i| {
            let h = lowbias32(i ^ salt);
            [h as u8, (h >> 8) as u8, (h >> 16) as u8]
        })
        .collect();
    CodeImage8::new(size, codes)
}

/// 8 位金样图的固定输入，256 × 128（与 16 位金样图同构，码值 0..=255）。
fn golden_codes_8() -> CodeImage8 {
    let size = Size::new(256, 128);
    let patches: [[u8; 3]; 8] = [
        [0, 0, 0],
        [255; 3],
        [128; 3],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [47, 117, 195],
    ];
    let mut codes = Vec::with_capacity(size.pixels() as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let s = x as u8;
            codes.push(match y / 24 {
                0 => [s, s, s],
                1 => [s, 0, 0],
                2 => [0, s, 0],
                3 => [0, 0, s],
                _ => patches[(x / 32) as usize],
            });
        }
    }
    CodeImage8::new(size, codes)
}

/// 一幅 16 位原图，R、G、B、A（A 只有相机说明读，规格第 2 节）。
pub(crate) struct CodeImage {
    pub(crate) size: Size,
    pub(crate) codes: Vec<[u16; 4]>,
}

impl CodeImage {
    /// A 填 65535。
    pub(crate) fn new(size: Size, codes: Vec<[u16; 3]>) -> Self {
        assert_eq!(codes.len() as u64, size.pixels());
        let codes = codes
            .into_iter()
            .map(|[r, g, b]| [r, g, b, u16::MAX])
            .collect();
        Self { size, codes }
    }

    /// 按相机色彩恢复高光（规格 4.6），和外壳解码以后做的一样。
    pub(crate) fn recover_highlights(mut self, camera: &CameraColor) -> Self {
        let mut bytes: Vec<u8> = self
            .codes
            .iter()
            .flatten()
            .flat_map(|c| c.to_ne_bytes())
            .collect();
        recover_highlights(&mut bytes, self.size.width as usize, camera).unwrap();
        self.codes = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|p| std::array::from_fn(|k| u16::from_ne_bytes([p[2 * k], p[2 * k + 1]])))
            .collect();
        self
    }

    /// 上传成 rgba16uint 纹理。
    pub(crate) fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        let bytes: Vec<u8> = self
            .codes
            .iter()
            .flatten()
            .flat_map(|code| code.to_le_bytes())
            .collect();
        gpu.upload_texture(
            super::INPUT_FORMAT,
            self.size.width,
            self.size.height,
            &bytes,
        )
    }
}

/// 伪随机码值，三个通道各自独立、覆盖全部 16 位范围。
pub(crate) fn random_codes(size: Size, salt: u32) -> CodeImage {
    let codes = (0..size.pixels() as u32)
        .map(|i| {
            let h = lowbias32(i ^ salt);
            let h2 = lowbias32(h ^ 0x9e37_79b9);
            [h as u16, (h >> 16) as u16, h2 as u16]
        })
        .collect();
    CodeImage::new(size, codes)
}

/// 全部 65536 个码值，256 × 256。R 按顺序；G、B 乘一个奇数再对 65536 取模（是一一对应），
/// 让三个通道的值各不相同。
fn all_codes() -> CodeImage {
    let codes = (0..=u16::MAX)
        .map(|q| [q, q.wrapping_mul(7_919), q.wrapping_mul(40_503)])
        .collect();
    CodeImage::new(Size::new(256, 256), codes)
}

/// 金样图的固定输入，256 × 128：
/// - 第 0–95 行：灰、红、绿、蓝四条横向渐变（各 24 行），码值从 0 到 65535；
/// - 第 96–127 行：8 块 32 × 32 的色块：黑、白、中间码值的灰、三个原色、黄、一块混合色。
pub(crate) fn golden_codes() -> CodeImage {
    let size = Size::new(256, 128);
    let patches: [[u16; 3]; 8] = [
        [0, 0, 0],
        [65_535; 3],
        [32_768; 3],
        [65_535, 0, 0],
        [0, 65_535, 0],
        [0, 0, 65_535],
        [65_535, 65_535, 0],
        [12_000, 30_000, 50_000],
    ];
    let mut codes = Vec::with_capacity(size.pixels() as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let s = (f64::from(x) / f64::from(size.width - 1) * 65_535.0).round() as u16;
            codes.push(match y / 24 {
                0 => [s, s, s],
                1 => [s, 0, 0],
                2 => [0, s, 0],
                3 => [0, 0, s],
                _ => patches[(x / 32) as usize],
            });
        }
    }
    CodeImage::new(size, codes)
}

const PROPHOTO_PRIMARIES: [[f64; 2]; 3] = [[0.7347, 0.2653], [0.1596, 0.8404], [0.0366, 0.0001]];
const D50_XY: [f64; 2] = [0.3457, 0.3585];

fn prophoto() -> SourceColorSpace {
    let gamma = Curve::Gamma(461.0 / 256.0);
    SourceColorSpace::from_chromaticities(
        PROPHOTO_PRIMARIES,
        D50_XY,
        [gamma.clone(), gamma.clone(), gamma],
    )
    .unwrap()
}

fn with_srgb_primaries(curves: [Curve; 3]) -> SourceColorSpace {
    SourceColorSpace::from_chromaticities(reference::SRGB_PRIMARIES, reference::D65, curves)
        .unwrap()
}

fn parametric(function: u16, params: &[f64]) -> Curve {
    Curve::Parametric(Parametric::new(function, params).unwrap())
}

/// 第 1 级要测的曲线，三条一组（R、G、B 各一条），覆盖规格 3.1 表里的每一种。
fn curve_sets() -> Vec<(&'static str, [Curve; 3])> {
    let srgb = Curve::Parametric(Parametric::SRGB);
    let sampled = Curve::Table(
        (0..1024)
            .map(|k| {
                let value = reference::transfer(&srgb, f64::from(k) / 1023.0).unwrap();
                (value * 65_535.0).round() as u16
            })
            .collect(),
    );
    vec![
        (
            "sRGB / γ = 563/256 / γ = 461/256",
            [
                srgb.clone(),
                Curve::Gamma(563.0 / 256.0),
                Curve::Gamma(461.0 / 256.0),
            ],
        ),
        (
            "恒等 / 1024 项查表 / 参数类型 0",
            [Curve::Identity, sampled, parametric(0, &[2.2])],
        ),
        (
            "参数类型 1 / 2 / 4",
            [
                parametric(1, &[2.0, 1.1, -0.1]),
                parametric(2, &[1.8, 0.9, 0.05, 0.02]),
                parametric(
                    4,
                    &[
                        2.4,
                        1.0 / 1.055,
                        0.055 / 1.055,
                        1.0 / 12.92,
                        0.040_45,
                        0.01,
                        0.005,
                    ],
                ),
            ],
        ),
        (
            "会裁到 0 和 1 的参数",
            [
                parametric(2, &[1.0, 1.2, -0.1, -0.05]),
                parametric(4, &[1.0, 1.3, 0.0, 0.5, 0.5, -0.1, -0.05]),
                Curve::Gamma(0.45),
            ],
        ),
    ]
}

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

/// 跑 `probe.wgsl` 里的一个入口，读回每像素一个 vec4。`output` 给出时绑定成输出纹理
/// （`probe_average` 按它的尺寸算）。
fn run_probe(
    gpu: &TestGpu,
    transform: &InputTransform,
    source: &wgpu::Texture,
    output: Option<&wgpu::Texture>,
    entry_point: &str,
) -> Vec<[f32; 4]> {
    let shader = format!("{SHADER_SOURCE}\n{}", include_str!("probe.wgsl"));
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("input-transform-probe"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
    let is_8bit = match source.format() {
        super::INPUT_FORMAT_8 => 1.0,
        _ => 0.0,
    };
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry_point),
            layout: None,
            module: &module,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("IS_8BIT", is_8bit)],
                ..Default::default()
            },
            cache: None,
        });
    let (width, height) = match output {
        Some(texture) => (texture.width(), texture.height()),
        None => (source.width(), source.height()),
    };
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: u64::from(width) * u64::from(height) * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
    let output_view = output.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&source_view),
        },
        wgpu::BindGroupEntry {
            binding: 2,
            resource: transform.table.as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 3,
            resource: transform.params.as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 4,
            resource: probe.as_entire_binding(),
        },
    ];
    if let Some(view) = &output_view {
        entries.push(wgpu::BindGroupEntry {
            binding: 1,
            resource: wgpu::BindingResource::TextureView(view),
        });
    }
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("probe"),
        layout: &pipeline.get_bind_group_layout(0),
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
            width.div_ceil(WORKGROUP_SIZE),
            height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    gpu.read_vec4_f32(&probe)
}

/// 用正式的 [`InputTransform`] 跑整个环节，读回 `size` 那么大的输出。
fn run_transform(
    gpu: &TestGpu,
    color_space: &SourceColorSpace,
    image: &CodeImage,
    size: Size,
) -> Vec<[f32; 4]> {
    let transform = InputTransform::new(&gpu.device, color_space);
    let source = image.upload(gpu);
    let output = InputTransform::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, &source, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&output)
}

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

// ---------------------------------------------------------------------------
// 第 1 级：线性化
// ---------------------------------------------------------------------------

/// 第 1 级：GPU 查表的结果逐位等于参考值四舍五入成的 f32。
#[test]
fn stage1_linear_is_bit_exact() {
    let gpu = gpu_or_skip!();
    let image = all_codes();
    let source = image.upload(gpu);
    for (label, curves) in curve_sets() {
        let color_space = with_srgb_primaries(curves);
        let transform = InputTransform::new(&gpu.device, &color_space);
        let probe = run_probe(gpu, &transform, &source, None, "probe_linear");
        let mut mismatches = Vec::new();
        for (pixel, codes) in probe.iter().zip(&image.codes) {
            for k in 0..3 {
                let expected = reference::linearize(&color_space.curves()[k], codes[k]) as f32;
                if pixel[k].to_bits() != expected.to_bits() {
                    mismatches.push((k, codes[k], pixel[k], expected));
                }
            }
        }
        eprintln!(
            "第 1 级 线性值（{label}，{}）：{} 个采样里不一致 {} 个，要求 0",
            gpu.info.name,
            probe.len() * 3,
            mismatches.len()
        );
        assert!(
            mismatches.is_empty(),
            "{label}：和参考不一致，前几个（通道、码值、GPU、参考）：{:?}",
            &mismatches[..mismatches.len().min(8)]
        );
    }
}

/// 第 1 级（v6）：相机说明的 A 通道是分母。A = 65535 的像素逐位等于 q / 65535，别的是一次除法，
/// WGSL 的 f32 除法允许 2.5 ulp。A = 0 按 1 算。
#[test]
fn stage1_alpha_denominator() {
    const MAX_RELATIVE: f64 = 2.5 * TWO_U;
    let gpu = gpu_or_skip!();
    let mut image = all_codes();
    for (i, code) in image.codes.iter_mut().enumerate() {
        code[3] = match i % 4 {
            0 => u16::MAX,
            1 => 21_845 + (lowbias32(i as u32) % 43_690) as u16,
            2 => 65_534,
            _ => (i % 3) as u16,
        };
    }
    let space = synthetic_camera_space();
    assert!(space.alpha_is_denominator());
    let transform = InputTransform::new(&gpu.device, &space);
    let probe = run_probe(gpu, &transform, &image.upload(gpu), None, "probe_linear");
    let mut worst = 0.0f64;
    for (pixel, codes) in probe.iter().zip(&image.codes) {
        for k in 0..3 {
            let expected = reference::linearize_scaled(codes[k], codes[3]);
            if codes[3] == u16::MAX {
                assert_eq!(pixel[k].to_bits(), (expected as f32).to_bits());
            } else if expected > 0.0 {
                worst = worst.max((f64::from(pixel[k]) / expected - 1.0).abs());
            } else {
                assert_eq!(pixel[k], 0.0);
            }
        }
    }
    eprintln!(
        "第 1 级 分母（{}）：A < 65535 的最大相对误差 {worst:.2e}，阈值 {MAX_RELATIVE:.2e}",
        gpu.info.name
    );
    assert!(worst <= MAX_RELATIVE);
    // 别的说明不读 A。
    let srgb = SourceColorSpace::srgb();
    let transform = InputTransform::new(&gpu.device, &srgb);
    let probe = run_probe(gpu, &transform, &image.upload(gpu), None, "probe_linear");
    for (pixel, codes) in probe.iter().zip(&image.codes) {
        for k in 0..3 {
            let expected = reference::linearize(&srgb.curves()[k], codes[k]) as f32;
            assert_eq!(pixel[k].to_bits(), expected.to_bits());
        }
    }
}

// ---------------------------------------------------------------------------
// 第 2 级：面积平均
// ---------------------------------------------------------------------------

fn check_average(gpu: &TestGpu, image: &CodeImage, sizes: &[Size]) {
    let color_space = SourceColorSpace::srgb();
    let transform = InputTransform::new(&gpu.device, &color_space);
    let source = image.upload(gpu);
    let linear = reference::linearize_image(&color_space, &image.codes);
    let matrix = reference::working_space_matrix();
    for &size in sizes {
        let output = InputTransform::create_output(&gpu.device, size);
        let probe = run_probe(gpu, &transform, &source, Some(&output), "probe_average");
        let identity = size == image.size;
        let mut worst = (0.0f64, 0.0f64, [0u32; 2]);
        let mut failures = Vec::new();
        for y in 0..size.height {
            for x in 0..size.width {
                let index = (y * size.width + x) as usize;
                let trace = reference::trace_pixel(&linear, &matrix, image.size, size, x, y);
                for k in 0..3 {
                    let gpu_value = probe[index][k];
                    let expected = trace.average[k];
                    if identity {
                        if gpu_value.to_bits() != (expected as f32).to_bits() {
                            failures.push(format!("1:1 的像素 ({x}, {y}) 通道 {k} 不是原样"));
                        }
                        continue;
                    }
                    let error = (f64::from(gpu_value) - expected).abs();
                    let bound = average_bound(trace.span, expected);
                    let ratio = if bound > 0.0 { error / bound } else { error };
                    if ratio > worst.0 {
                        worst = (ratio, error, trace.span);
                    }
                    if error > bound {
                        failures.push(format!(
                            "像素 ({x}, {y}) 通道 {k}：GPU {gpu_value}，参考 {expected}，误差 {error:e}，阈值 {bound:e}"
                        ));
                    }
                }
            }
        }
        if identity {
            eprintln!(
                "第 2 级 面积平均（{}×{} → 原尺寸，{}）：要求逐位原样，不一致 {} 个",
                image.size.width,
                image.size.height,
                gpu.info.name,
                failures.len()
            );
        } else {
            let (ratio, error, span) = worst;
            eprintln!(
                "第 2 级 面积平均（{}×{} → {}×{}，{}）：最多用掉阈值的 {:.1}%（误差 {error:.2e}，n_x = {}，n_y = {}）",
                image.size.width,
                image.size.height,
                size.width,
                size.height,
                gpu.info.name,
                ratio * 100.0,
                span[0],
                span[1],
            );
        }
        assert!(
            failures.is_empty(),
            "{} 处不符合要求，前几处：\n{}",
            failures.len(),
            failures[..failures.len().min(8)].join("\n")
        );
    }
}

#[test]
fn stage2_area_average() {
    let gpu = gpu_or_skip!();
    let image = random_codes(Size::new(1027, 1021), 0x1234_5678);
    check_average(
        gpu,
        &image,
        &[
            Size::new(1027, 1021),
            Size::new(1027, 400),
            Size::new(513, 510),
            Size::new(342, 340),
            Size::new(400, 333),
            Size::new(97, 61),
            Size::new(1, 1),
        ],
    );
}

#[test]
fn stage2_area_average_exact_half() {
    let gpu = gpu_or_skip!();
    let image = random_codes(Size::new(2054, 2042), 0x0bad_cafe);
    check_average(gpu, &image, &[Size::new(1027, 1021)]);
}

// ---------------------------------------------------------------------------
// 第 3 级：整个环节
// ---------------------------------------------------------------------------

/// 第 3 级：正式环节的输出和参考的误差不超过阈值，A 恒为 1。
fn check_output(
    gpu: &TestGpu,
    label: &str,
    color_space: &SourceColorSpace,
    image: &CodeImage,
    size: Size,
) {
    let output = run_transform(gpu, color_space, image, size);
    let traces = reference::transform_image(color_space, &image.codes, image.size, size);
    let matrix = color_space.to_working_space_matrix();
    let mut worst = (0.0f64, 0.0f64);
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    let mut failures = Vec::new();
    for (index, (pixel, trace)) in output.iter().zip(&traces).enumerate() {
        if pixel[3] != 1.0 {
            failures.push(format!("像素 {index} 的 A = {}", pixel[3]));
        }
        for k in 0..3 {
            let expected = trace.output[k];
            range = (range.0.min(expected), range.1.max(expected));
            let error = (f64::from(pixel[k]) - expected).abs();
            let bound = output_bound(trace, &matrix, k);
            let ratio = if bound > 0.0 { error / bound } else { error };
            if ratio > worst.0 {
                worst = (ratio, error);
            }
            if error > bound {
                failures.push(format!(
                    "像素 {index} 通道 {k}：GPU {}，参考 {expected}，误差 {error:e}，阈值 {bound:e}",
                    pixel[k]
                ));
            }
        }
    }
    eprintln!(
        "第 3 级 输出（{label}，{}×{} → {}×{}，{}）：最多用掉阈值的 {:.1}%（误差 {:.2e}），参考值范围 [{:.4}, {:.4}]",
        image.size.width,
        image.size.height,
        size.width,
        size.height,
        gpu.info.name,
        worst.0 * 100.0,
        worst.1,
        range.0,
        range.1,
    );
    assert!(
        failures.is_empty(),
        "{} 处不符合要求，前几处：\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
}

#[test]
fn stage3_output() {
    let gpu = gpu_or_skip!();
    let image = random_codes(Size::new(1027, 1021), 0x5bd1_e995);
    let recovered =
        random_codes(Size::new(1027, 1021), 0x5bd1_e995).recover_highlights(&synthetic_camera());
    assert!(
        recovered.codes.iter().any(|c| c[3] < u16::MAX),
        "有恢复出大于 1 的像素"
    );
    for (label, color_space, image) in [
        ("sRGB", SourceColorSpace::srgb(), &image),
        ("ProPhoto", prophoto(), &image),
        ("合成相机", synthetic_camera_space(), &image),
        ("合成相机，高光恢复过", synthetic_camera_space(), &recovered),
    ] {
        for size in [
            Size::new(1027, 1021),
            Size::new(400, 333),
            Size::new(97, 61),
        ] {
            check_output(gpu, label, &color_space, image, size);
        }
    }
}

/// 换色彩空间以后，下一次提交用的是新的表和矩阵。
#[test]
fn set_color_space_takes_effect() {
    let gpu = gpu_or_skip!();
    let image = random_codes(Size::new(64, 48), 7);
    let mut transform = InputTransform::new(&gpu.device, &SourceColorSpace::srgb());
    transform.set_color_space(&gpu.queue, &prophoto());
    assert_eq!(transform.color_space(), &prophoto());
    let source = image.upload(gpu);
    let output = InputTransform::create_output(&gpu.device, image.size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, &source, &output);
    gpu.submit_and_wait(encoder);
    let actual = gpu.read_rgba32f(&output);
    let expected = run_transform(gpu, &prophoto(), &image, image.size);
    assert_eq!(actual, expected);
}

/// 输入转换接在流水线里、后面接显示编码：格式接得上，尺寸按 RenderGeometry 缩小。
#[test]
fn chains_with_display_encode() {
    use crate::display_encode::{ChannelOrder, DisplayEncoder, DisplaySpace};
    use crate::edit::EditState;
    use crate::pipeline::{Gpu, Pipeline, RenderGeometry, RenderParams, Stage};

    let gpu = gpu_or_skip!();
    let color_space = SourceColorSpace::srgb();
    let stages: Vec<Box<dyn Stage>> = vec![
        Box::new(InputTransform::new(&gpu.device, &color_space)),
        Box::new(DisplayEncoder::new(
            &gpu.device,
            DisplaySpace::Srgb,
            ChannelOrder::Rgba,
        )),
    ];
    let mut pipeline = Pipeline::new(stages).expect("输入转换的 rgba32float 显示编码接得上");
    let image = random_codes(Size::new(130, 70), 99);
    let source = image.upload(gpu);
    let state = EditState::default();
    let params = RenderParams {
        state: &state,
        geometry: RenderGeometry::full(image.size, Size::new(65, 35)),
    };
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let output = pipeline.record(
        Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        },
        &params,
        &mut encoder,
        &source,
    );
    assert_eq!((output.width(), output.height()), (65, 35));
    gpu.submit_and_wait(encoder);
}

// ---------------------------------------------------------------------------
// 色彩空间说明的检查（规格第 2 节），只跑 CPU
// ---------------------------------------------------------------------------

#[test]
fn rejects_invalid_color_spaces() {
    let srgb = Curve::Parametric(Parametric::SRGB);
    let curves = || [srgb.clone(), srgb.clone(), srgb.clone()];
    let columns = super::icc::tests::colorant_columns(reference::SRGB_PRIMARIES, reference::D65);

    let singular = [columns[0], columns[1], columns[0]];
    assert!(matches!(
        SourceColorSpace::new(curves(), singular),
        Err(ColorSpaceError::ColorantsSingular { .. })
    ));

    let mut not_finite = columns;
    not_finite[1][2] = f64::NAN;
    assert_eq!(
        SourceColorSpace::new(curves(), not_finite),
        Err(ColorSpaceError::ColorantNotFinite)
    );

    let with = |channel: usize, curve: Curve| {
        let mut all = curves();
        all[channel] = curve;
        SourceColorSpace::new(all, columns)
    };
    assert_eq!(
        with(0, Curve::Gamma(f64::NAN)),
        Err(ColorSpaceError::ParameterNotFinite { channel: 0 })
    );
    assert_eq!(
        with(1, parametric(1, &[2.0, 0.0, 0.1])),
        Err(ColorSpaceError::ZeroSlope { channel: 1 })
    );
    assert_eq!(
        with(2, Curve::Table(vec![5])),
        Err(ColorSpaceError::TableTooShort { channel: 2, len: 1 })
    );
    // d = 0.1 < −b/a = 0.5：X 在 [0.1, 0.5) 时底数为负（ICC.1:2022 第 10.18 节注 1），
    // 第一个落进去的码值是 ⌈0.1 · 65535⌉ = 6554。
    assert_eq!(
        with(0, parametric(3, &[2.4, 1.0, -0.5, 0.1, 0.1])),
        Err(ColorSpaceError::Undefined {
            channel: 0,
            code: 6554
        })
    );
    // 0 的负数次方是无穷大。
    assert_eq!(
        with(1, Curve::Gamma(-1.0)),
        Err(ColorSpaceError::Undefined {
            channel: 1,
            code: 0
        })
    );
    // 参数曲线类型只有 0–4，参数个数要对。
    assert!(Parametric::new(5, &[1.0]).is_none());
    assert!(Parametric::new(3, &[1.0, 2.0]).is_none());
}

// ---------------------------------------------------------------------------
// 金样图
// ---------------------------------------------------------------------------

const GOLDEN_SIZES: [Size; 2] = [Size::new(256, 128), Size::new(151, 75)];

/// 金样图的输入：合成相机的先恢复高光（和外壳解码以后做的一样）。
fn golden_input(color_space: &SourceColorSpace) -> CodeImage {
    let image = golden_codes();
    if color_space.alpha_is_denominator() {
        image.recover_highlights(&synthetic_camera())
    } else {
        image
    }
}

fn golden_cases() -> Vec<(String, SourceColorSpace, Size)> {
    let mut cases = Vec::new();
    for (name, color_space) in [
        ("srgb", SourceColorSpace::srgb()),
        ("prophoto", prophoto()),
        ("camera", synthetic_camera_space()),
    ] {
        for size in GOLDEN_SIZES {
            cases.push((
                format!("input_transform_{name}_{}x{}", size.width, size.height),
                color_space.clone(),
                size,
            ));
        }
    }
    cases
}

fn to_image(size: Size, pixels: impl Iterator<Item = [f32; 3]>) -> RgbF32Image {
    RgbF32Image {
        width: size.width,
        height: size.height,
        pixels: pixels.collect(),
    }
}

/// 金样图容差：第 3 级的阈值，加上金样图存成 f32 的舍入（u · |金样图的值|）。
fn golden_check(
    name: &str,
    label: &str,
    color_space: &SourceColorSpace,
    size: Size,
    actual: &RgbF32Image,
) {
    let image = golden_input(color_space);
    let traces = reference::transform_image(color_space, &image.codes, image.size, size);
    let matrix = color_space.to_working_space_matrix();
    golden::assert_matches_f32(name, label, actual, |index, channel, stored| {
        output_bound(&traces[index], &matrix, channel) + TWO_U / 2.0 * f64::from(stored).abs()
    });
}

#[test]
fn golden_cpu_reference() {
    for (name, color_space, size) in golden_cases() {
        let image = golden_input(&color_space);
        let traces = reference::transform_image(&color_space, &image.codes, image.size, size);
        let actual = to_image(size, traces.iter().map(|t| t.output.map(|v| v as f32)));
        golden_check(&name, "CPU 参考", &color_space, size, &actual);
    }
}

#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    for (name, color_space, size) in golden_cases() {
        let image = golden_input(&color_space);
        let output = run_transform(gpu, &color_space, &image, size);
        let actual = to_image(size, output.iter().map(|p| [p[0], p[1], p[2]]));
        golden_check(&name, "GPU", &color_space, size, &actual);
    }
}

/// 用正式的 [`InputTransform`] 跑整个环节（8 位输入，v4），读回 `size` 那么大的输出。
fn run_transform_8(
    gpu: &TestGpu,
    color_space: &SourceColorSpace,
    image: &CodeImage8,
    size: Size,
) -> Vec<[f32; 4]> {
    let transform = InputTransform::new(&gpu.device, color_space);
    let source = image.upload(gpu);
    let output = InputTransform::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, &source, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&output)
}

/// 第 1 级（8 位，v4）：GPU 查表的结果逐位等于参考值四舍五入成的 f32。
#[test]
fn stage1_linear_8bit_is_bit_exact() {
    let gpu = gpu_or_skip!();
    let image = all_codes_8();
    let source = image.upload(gpu);
    for (label, curves) in curve_sets() {
        let color_space = with_srgb_primaries(curves);
        let transform = InputTransform::new(&gpu.device, &color_space);
        let probe = run_probe(gpu, &transform, &source, None, "probe_linear");
        let mut mismatches = Vec::new();
        for (pixel, codes) in probe.iter().zip(&image.codes) {
            for k in 0..3 {
                let expected = reference::linearize_8(&color_space.curves()[k], codes[k]) as f32;
                if pixel[k].to_bits() != expected.to_bits() {
                    mismatches.push((k, codes[k], pixel[k], expected));
                }
            }
        }
        eprintln!(
            "第 1 级 8 位线性值（{label}，{}）：{} 个采样里不一致 {} 个，要求 0",
            gpu.info.name,
            probe.len() * 3,
            mismatches.len()
        );
        assert!(
            mismatches.is_empty(),
            "{label}：8 位线性化与参考不一致：{:?}",
            &mismatches[..mismatches.len().min(8)]
        );
    }
}

/// 第 3 级（8 位，v4）：正式环节输出与 f64 参考对比。
#[test]
fn stage3_output_8bit() {
    let gpu = gpu_or_skip!();
    let image = random_codes_8(Size::new(503, 397), 0x8b17_c0de);
    for (label, color_space) in [
        ("sRGB 8-bit", SourceColorSpace::srgb()),
        ("ProPhoto 8-bit", prophoto()),
    ] {
        for size in [Size::new(503, 397), Size::new(211, 157), Size::new(64, 48)] {
            let output = run_transform_8(gpu, &color_space, &image, size);
            let traces = reference::transform_image_8(&color_space, &image.codes, image.size, size);
            let matrix = color_space.to_working_space_matrix();
            let mut worst = (0.0f64, 0.0f64);
            let mut failures = Vec::new();
            for (index, (pixel, trace)) in output.iter().zip(&traces).enumerate() {
                if pixel[3] != 1.0 {
                    failures.push(format!("像素 {index} 的 A = {}", pixel[3]));
                }
                for k in 0..3 {
                    let expected = trace.output[k];
                    let error = (f64::from(pixel[k]) - expected).abs();
                    let bound = output_bound(trace, &matrix, k);
                    let ratio = if bound > 0.0 { error / bound } else { error };
                    if ratio > worst.0 {
                        worst = (ratio, error);
                    }
                    if error > bound {
                        failures.push(format!(
                            "像素 {index} 通道 {k}：GPU {}，参考 {expected}，误差 {error:e}，阈值 {bound:e}",
                            pixel[k]
                        ));
                    }
                }
            }
            eprintln!(
                "第 3 级 输出（{label}，{}×{} → {}×{}，{}）：最多用掉阈值的 {:.1}%（误差 {:.2e}）",
                image.size.width,
                image.size.height,
                size.width,
                size.height,
                gpu.info.name,
                worst.0 * 100.0,
                worst.1,
            );
            assert!(
                failures.is_empty(),
                "{} 处不符合要求：\n{}",
                failures.len(),
                failures[..failures.len().min(8)].join("\n")
            );
        }
    }
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    for (name, color_space, size) in golden_cases() {
        let image = golden_input(&color_space);
        let traces = reference::transform_image(&color_space, &image.codes, image.size, size);
        golden::update_f32(
            &name,
            &to_image(size, traces.iter().map(|t| t.output.map(|v| v as f32))),
        );
    }
    let image8 = golden_codes_8();
    let srgb = SourceColorSpace::srgb();
    for size in GOLDEN_SIZES {
        let name = format!("input_transform_srgb_8bit_{}x{}", size.width, size.height);
        let traces = reference::transform_image_8(&srgb, &image8.codes, image8.size, size);
        golden::update_f32(
            &name,
            &to_image(size, traces.iter().map(|t| t.output.map(|v| v as f32))),
        );
    }
}

fn golden_check_8(name: &str, label: &str, size: Size, actual: &RgbF32Image) {
    let image = golden_codes_8();
    let srgb = SourceColorSpace::srgb();
    let traces = reference::transform_image_8(&srgb, &image.codes, image.size, size);
    let matrix = srgb.to_working_space_matrix();
    golden::assert_matches_f32(name, label, actual, |index, channel, stored| {
        output_bound(&traces[index], &matrix, channel) + TWO_U / 2.0 * f64::from(stored).abs()
    });
}

#[test]
fn golden_cpu_reference_8bit() {
    let image = golden_codes_8();
    let srgb = SourceColorSpace::srgb();
    for size in GOLDEN_SIZES {
        let name = format!("input_transform_srgb_8bit_{}x{}", size.width, size.height);
        let traces = reference::transform_image_8(&srgb, &image.codes, image.size, size);
        let actual = to_image(size, traces.iter().map(|t| t.output.map(|v| v as f32)));
        golden_check_8(&name, "CPU 参考 8 位", size, &actual);
    }
}

#[test]
fn golden_gpu_8bit() {
    let gpu = gpu_or_skip!();
    let image = golden_codes_8();
    let srgb = SourceColorSpace::srgb();
    for size in GOLDEN_SIZES {
        let name = format!("input_transform_srgb_8bit_{}x{}", size.width, size.height);
        let output = run_transform_8(gpu, &srgb, &image, size);
        let actual = to_image(size, output.iter().map(|p| [p[0], p[1], p[2]]));
        golden_check_8(&name, "GPU 8 位", size, &actual);
    }
}

// ---------------------------------------------------------------------------
// 线性浮点输入（v5，D-24：Rgba16Float / Rgba32Float）
// ---------------------------------------------------------------------------

/// 将有限 f32 转为 IEEE 754 半精度位模式（就近偶舍入，用于构造 Rgba16Float 测试纹理）。
fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    assert!(exp != 0xff, "测试输入必须是有限数：{value}");
    let unbiased = exp - 127;
    if unbiased < -24 {
        return sign;
    }
    if unbiased < -14 {
        let mant = frac | 0x0080_0000;
        let shift = (-14 - unbiased + 13) as u32;
        let half_lsb = 1u32 << (shift - 1);
        let rounded = mant + half_lsb - 1 + ((mant >> shift) & 1);
        return sign | ((rounded >> shift) as u16);
    }
    if unbiased > 15 {
        return sign | 0x7bff;
    }
    let h_exp = ((unbiased + 15) as u16) << 10;
    let rounded = frac + 0x0000_0fff + ((frac >> 13) & 1);
    if rounded >= 0x0080_0000 {
        return sign | (h_exp + 0x0400);
    }
    sign | h_exp | ((rounded >> 13) as u16)
}

/// 一幅半精度线性浮点原图（v5，含 < 0 广色域边缘值与 > 1.0 扩展高光场景光）。
struct LinearF16Image {
    size: Size,
    /// 每个像素存储精确的 f16 位模式（R, G, B），A 固定 1.0（0x3c00）。
    bits: Vec<[u16; 3]>,
}

impl LinearF16Image {
    fn random(size: Size, salt: u32) -> Self {
        let bits = (0..size.pixels() as u32)
            .map(|i| {
                let h0 = lowbias32(i ^ salt);
                let h1 = lowbias32(h0 ^ 0x9e37_79b9);
                let h2 = lowbias32(h1 ^ 0x85eb_ca6b);
                // 映射到 [-0.25, 4.75]，同时覆盖负色域分量、常规 [0, 1] 与 > 1 HDR 场景高光。
                let to_val = |h: u32| (f64::from(h) / f64::from(u32::MAX) * 5.0 - 0.25) as f32;
                [
                    f32_to_f16(to_val(h0)),
                    f32_to_f16(to_val(h1)),
                    f32_to_f16(to_val(h2)),
                ]
            })
            .collect();
        Self { size, bits }
    }

    fn as_f64(&self) -> Vec<[f64; 3]> {
        self.bits
            .iter()
            .map(|rgb| rgb.map(test_gpu::f16_to_f64))
            .collect()
    }

    fn upload_f16(&self, gpu: &TestGpu) -> wgpu::Texture {
        let pixels: Vec<[u16; 4]> = self
            .bits
            .iter()
            .map(|&[r, g, b]| [r, g, b, 0x3c00])
            .collect();
        gpu.upload_texture(
            super::INPUT_FORMAT_F16,
            self.size.width,
            self.size.height,
            &test_gpu::f16_bytes(&pixels),
        )
    }

    fn upload_f32(&self, gpu: &TestGpu) -> wgpu::Texture {
        let pixels: Vec<[f32; 4]> = self
            .bits
            .iter()
            .map(|&[r, g, b]| {
                [
                    test_gpu::f16_to_f64(r) as f32,
                    test_gpu::f16_to_f64(g) as f32,
                    test_gpu::f16_to_f64(b) as f32,
                    1.0,
                ]
            })
            .collect();
        gpu.upload_texture(
            super::INPUT_FORMAT_F32,
            self.size.width,
            self.size.height,
            &test_gpu::f32_bytes(&pixels),
        )
    }
}

/// 含符号浮点输入的面积平均绝对值和对应的第 3 级误差阈值（抵消项按绝对值累积舍入）。
fn signed_output_bound(abs_avg: [f64; 3], span: [u32; 2], matrix: &Mat3, channel: usize) -> f64 {
    let relative = (f64::from(span[0] + span[1]) + AVERAGE_EXTRA_TERMS) * TWO_U + MATRIX_RELATIVE;
    let magnitude: f64 = (0..3).map(|j| matrix[channel][j].abs() * abs_avg[j]).sum();
    relative * magnitude
}

fn check_float_output(
    gpu: &TestGpu,
    label: &str,
    color_space: &SourceColorSpace,
    image: &LinearF16Image,
    source_tex: &wgpu::Texture,
    size: Size,
) {
    let transform = InputTransform::new(&gpu.device, color_space);
    let output = InputTransform::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, source_tex, &output);
    gpu.submit_and_wait(encoder);
    let actual = gpu.read_rgba32f(&output);

    let linear = image.as_f64();
    let abs_linear: Vec<[f64; 3]> = linear.iter().map(|p| p.map(f64::abs)).collect();
    let traces = reference::transform_image_linear(color_space, &linear, image.size, size);
    let matrix = color_space.to_working_space_matrix();
    let mut worst = (0.0f64, 0.0f64);
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    let mut failures = Vec::new();
    for y in 0..size.height {
        for x in 0..size.width {
            let index = (y * size.width + x) as usize;
            let pixel = actual[index];
            let trace = &traces[index];
            let abs_avg = reference::area_average(&abs_linear, image.size, size, x, y);
            if pixel[3] != 1.0 {
                failures.push(format!("像素 ({x}, {y}) 的 A = {}", pixel[3]));
            }
            for k in 0..3 {
                let expected = trace.output[k];
                range = (range.0.min(expected), range.1.max(expected));
                let error = (f64::from(pixel[k]) - expected).abs();
                let bound = signed_output_bound(abs_avg, trace.span, &matrix, k);
                let ratio = if bound > 0.0 { error / bound } else { error };
                if ratio > worst.0 {
                    worst = (ratio, error);
                }
                if error > bound {
                    failures.push(format!(
                        "像素 ({x}, {y}) 通道 {k}：GPU {}，参考 {expected}，误差 {error:e}，阈值 {bound:e}",
                        pixel[k]
                    ));
                }
            }
        }
    }
    eprintln!(
        "第 3 级 浮点输出（{label}，{}×{} → {}×{}，{}）：最多用掉阈值的 {:.1}%（误差 {:.2e}），范围 [{:.3}, {:.3}]",
        image.size.width,
        image.size.height,
        size.width,
        size.height,
        gpu.info.name,
        worst.0 * 100.0,
        worst.1,
        range.0,
        range.1,
    );
    assert!(
        failures.is_empty(),
        "{} 处不符合要求，前几处：\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
}

/// v5 浮点输入（Rgba16Float 与 Rgba32Float）：验证扩展范围（< 0 与 > 1.0 HDR）、
/// 线性 Display P3 / sRGB / Rec.2020 以及 `with_exposure_ev` 与 f64 参考一致。
#[test]
fn stage3_output_linear_float() {
    let gpu = gpu_or_skip!();
    let image = LinearF16Image::random(Size::new(197, 149), 0xf160_2026);
    let tex_f16 = image.upload_f16(gpu);
    let tex_f32 = image.upload_f32(gpu);
    for (label, color_space) in [
        ("线性 Display P3", SourceColorSpace::linear_display_p3()),
        ("线性 sRGB", SourceColorSpace::linear_srgb()),
        ("线性 Rec.2020", SourceColorSpace::linear_rec2020()),
        (
            "线性 Display P3 +1.5 EV",
            SourceColorSpace::linear_display_p3().with_exposure_ev(1.5),
        ),
    ] {
        for size in [Size::new(197, 149), Size::new(83, 61), Size::new(17, 11)] {
            check_float_output(
                gpu,
                &format!("{label} f16"),
                &color_space,
                &image,
                &tex_f16,
                size,
            );
            check_float_output(
                gpu,
                &format!("{label} f32"),
                &color_space,
                &image,
                &tex_f32,
                size,
            );
        }
    }
}

/// v5 浮点输入局部区域渲染（`transform_region`）与整幅渲染在重叠区域逐位一致。
#[test]
fn linear_float_transform_region_matches_full() {
    use crate::pipeline::Gpu;

    let gpu = gpu_or_skip!();
    let image = LinearF16Image::random(Size::new(163, 127), 0x711e_f160);
    let source = image.upload_f16(gpu);
    let color_space = SourceColorSpace::linear_display_p3();
    let full_size = Size::new(89, 67);
    let tile_origin = [23u32, 17u32];
    let tile_size = Size::new(41, 31);

    let transform = InputTransform::new(&gpu.device, &color_space);
    let full_out = InputTransform::create_output(&gpu.device, full_size);
    let tile_out = InputTransform::create_output(&gpu.device, tile_size);

    let mut enc1 = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut enc1, &source, &full_out);
    gpu.submit_and_wait(enc1);
    let full_pixels = gpu.read_rgba32f(&full_out);

    let mut enc2 = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform_region(
        Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        },
        &mut enc2,
        &source,
        &tile_out,
        full_size,
        tile_origin,
    );
    gpu.submit_and_wait(enc2);
    let tile_pixels = gpu.read_rgba32f(&tile_out);

    for ty in 0..tile_size.height {
        for tx in 0..tile_size.width {
            let tile_idx = (ty * tile_size.width + tx) as usize;
            let full_idx =
                ((tile_origin[1] + ty) * full_size.width + (tile_origin[0] + tx)) as usize;
            for k in 0..4 {
                assert_eq!(
                    tile_pixels[tile_idx][k].to_bits(),
                    full_pixels[full_idx][k].to_bits(),
                    "浮点分块 ({tx}, {ty}) 通道 {k} 与整幅渲染不一致"
                );
            }
        }
    }
}

/// 线性浮点输入若传入非线性曲线（如 sRGB 编码曲线），应明确拒绝。
#[test]
#[should_panic(expected = "Curve::Identity")]
fn linear_float_rejects_nonlinear_color_space() {
    let gpu = gpu_or_skip!();
    let image = LinearF16Image::random(Size::new(4, 4), 1);
    let source = image.upload_f16(gpu);
    let transform = InputTransform::new(&gpu.device, &SourceColorSpace::srgb());
    let output = InputTransform::create_output(&gpu.device, Size::new(4, 4));
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, &source, &output);
}

// ---------------------------------------------------------------------------
// 光晕源统计（规格 3.4，v7）
// ---------------------------------------------------------------------------

/// 规格第 7 节：光晕源统计 GPU 对 f64 参考的相对误差（离阈值远的格子比两组，贴着阈值的只比合起来的）。
const MAX_STATS_RELATIVE: f64 = 1e-5;
/// 规格第 7 节：像素离分组阈值 t 在 `1e-5 · Y_max` 以内就算“贴着阈值”。
const STATS_NEAR_THRESHOLD: f64 = 1e-5;

/// 光晕网格的格 (x, y) 里的 (权重 ω, 工作空间 RGB, 误差的尺度 Σ_j |M_kj| |L_j|)，和参考实现同一套归属
/// （规格 3.2）。尺度同第 3 级（规格第 7 节）：矩阵有负系数时输出会抵消，不能按 |x| 算相对误差。
fn stats_cell_pixels(
    linear: &[[f64; 3]],
    matrix: &Mat3,
    source: Size,
    grid: Size,
    x: u32,
    y: u32,
) -> Vec<(f64, [f64; 3], [f64; 3])> {
    let (i0, i1) = reference::area_span(x, source.width, grid.width);
    let (j0, j1) = reference::area_span(y, source.height, grid.height);
    let mut out = Vec::new();
    for j in j0..=j1 {
        let wy = f64::from(reference::area_overlap(j, y, source.height, grid.height))
            / f64::from(source.height);
        for i in i0..=i1 {
            let wx = f64::from(reference::area_overlap(i, x, source.width, grid.width))
                / f64::from(source.width);
            let value = linear[(j * source.width + i) as usize];
            let scale =
                std::array::from_fn(|k| (0..3).map(|c| matrix[k][c].abs() * value[c].abs()).sum());
            out.push((wy * wx, reference::to_working_space(matrix, value), scale));
        }
    }
    out
}

/// 用正式的 [`InputTransform::halation_stats`] 跑一遍，读回两张统计。
fn run_stats(
    gpu: &TestGpu,
    color_space: &SourceColorSpace,
    source: &wgpu::Texture,
    grid: Size,
) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    let transform = InputTransform::new(&gpu.device, color_space);
    let hi = InputTransform::create_stats_output(&gpu.device, grid);
    let lo = InputTransform::create_stats_output(&gpu.device, grid);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.halation_stats(&gpu.device, &mut encoder, source, &hi, &lo);
    gpu.submit_and_wait(encoder);
    (gpu.read_rgba32f(&hi), gpu.read_rgba32f(&lo))
}

/// GPU 的两组统计对 f64 参考（规格第 7 节）：离阈值远的格子比占比和两组平均（相对按 Σ ω|x| 算，带符号的
/// 颜色也管得住），有像素贴着阈值的格子只比合起来的平均颜色。
#[allow(clippy::too_many_arguments)]
fn check_stats(
    gpu: &TestGpu,
    label: &str,
    color_space: &SourceColorSpace,
    linear: &[[f64; 3]],
    source_size: Size,
    source: &wgpu::Texture,
    grid: Size,
) {
    let matrix = color_space.to_working_space_matrix();
    let expected = reference::halation_stats(linear, &matrix, source_size, grid);
    let (hi, lo) = run_stats(gpu, color_space, source, grid);
    let mut worst = 0.0f64;
    let mut near_cells = 0usize;
    let mut failures = Vec::new();
    for y in 0..grid.height {
        for x in 0..grid.width {
            let index = (y * grid.width + x) as usize;
            let pixels = stats_cell_pixels(linear, &matrix, source_size, grid, x, y);
            let ys: Vec<f64> = pixels.iter().map(|p| reference::luminance(p.1)).collect();
            let y_min = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let y_max = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let t = 0.5 * (y_min + y_max);
            let near = ys
                .iter()
                .any(|&v| (v - t).abs() <= STATS_NEAR_THRESHOLD * y_max);
            let split = y_max - y_min > reference::HALATION_SPLIT_EPSILON;
            // 每组（参考的分法）Σ ω s / Σ ω，以及全格的 Σ ω s（s 是逐像素的误差尺度）。
            let mut abs_hi = [0.0f64; 4];
            let mut abs_lo = [0.0f64; 4];
            let mut abs_all = [0.0f64; 3];
            for (&(w, _, scale), &v) in pixels.iter().zip(&ys) {
                let group = if !split || v >= t {
                    &mut abs_hi
                } else {
                    &mut abs_lo
                };
                for k in 0..3 {
                    group[k] += w * scale[k];
                    abs_all[k] += w * scale[k];
                }
                group[3] += w;
            }
            let mut compare = |what: &str, gpu_value: f64, ref_value: f64, scale: f64| {
                let bound = MAX_STATS_RELATIVE * scale + 1e-30;
                let error = (gpu_value - ref_value).abs();
                worst = worst.max(error / bound * MAX_STATS_RELATIVE);
                if error > bound {
                    failures.push(format!(
                        "格 ({x}, {y}) {what}：GPU {gpu_value}，参考 {ref_value}，误差 {error:e}，阈值 {bound:e}"
                    ));
                }
            };
            if near {
                near_cells += 1;
                let combined = expected.combined(index);
                let f = f64::from(hi[index][3]);
                for k in 0..3 {
                    let c = f * f64::from(hi[index][k]) + (1.0 - f) * f64::from(lo[index][k]);
                    compare("合起来的平均", c, combined[k], abs_all[k]);
                }
            } else {
                let [r, g, b, f] = expected.hi[index];
                compare("f_hi", f64::from(hi[index][3]), f, f);
                for (k, m) in [r, g, b].into_iter().enumerate() {
                    compare(
                        "高组平均",
                        f64::from(hi[index][k]),
                        m,
                        abs_hi[k] / abs_hi[3],
                    );
                    if abs_lo[3] > 0.0 {
                        compare(
                            "低组平均",
                            f64::from(lo[index][k]),
                            expected.lo[index][k],
                            abs_lo[k] / abs_lo[3],
                        );
                    }
                }
            }
            assert_eq!(lo[index][3], 0.0, "低组纹理的 A 是 0");
        }
    }
    eprintln!(
        "光晕源统计（{label}，{}×{} → {}×{}，{}）：最大相对误差 {worst:.2e}，阈值 {MAX_STATS_RELATIVE:.0e}；贴着阈值的格子 {near_cells} / {}",
        source_size.width,
        source_size.height,
        grid.width,
        grid.height,
        gpu.info.name,
        grid.pixels()
    );
    assert!(
        failures.is_empty(),
        "{} 处不符合要求，前几处：\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
}

/// 规格 3.4 参考实现自己的检查：两组按占比合起来等于同一网格上第 3.2、3.3 节的结果（f64 舍入以内）；
/// 均匀的格子全格一组；阈值落在两种码值正中间。
#[test]
fn halation_stats_reference_properties() {
    // 合起来等于面积平均再乘矩阵。
    let image = random_codes(Size::new(257, 131), 0x51a7);
    let space = prophoto();
    let linear = reference::linearize_image(&space, &image.codes);
    let matrix = space.to_working_space_matrix();
    for grid in [
        Size::new(257, 131),
        Size::new(128, 65),
        Size::new(97, 61),
        Size::new(3, 2),
        Size::new(1, 1),
    ] {
        let stats = reference::halation_stats(&linear, &matrix, image.size, grid);
        let mut worst = 0.0f64;
        for y in 0..grid.height {
            for x in 0..grid.width {
                let index = (y * grid.width + x) as usize;
                let expected = reference::trace_pixel(&linear, &matrix, image.size, grid, x, y);
                let combined = stats.combined(index);
                let f = stats.hi[index][3];
                assert!((0.0..=1.0 + 1e-12).contains(&f), "{f}");
                for k in 0..3 {
                    worst = worst.max((combined[k] - expected.output[k]).abs());
                }
            }
        }
        eprintln!("两组合起来对面积平均（{grid:?}）：最大差 {worst:.2e}");
        assert!(worst < 1e-13);
    }
    // 1:1 和均匀的格子：一组，f_hi = 1，低组为 0。
    let uniform = CodeImage::new(Size::new(40, 30), vec![[30_000, 20_000, 9_000]; 1200]);
    let linear = reference::linearize_image(&space, &uniform.codes);
    let stats = reference::halation_stats(&linear, &matrix, uniform.size, Size::new(7, 5));
    for (hi, lo) in stats.hi.iter().zip(&stats.lo) {
        assert_eq!(hi[3], 1.0);
        assert_eq!(*lo, [0.0; 3]);
    }
    // 两种码值：每格 3 × 3 个原图像素，亮的那几个是一组，占比就是它们的个数 / 9，平均颜色正好是那种码值。
    let srgb = SourceColorSpace::srgb();
    let size = Size::new(6, 6);
    let codes: Vec<[u16; 3]> = (0..36u32)
        .map(|i| {
            if lowbias32(i).is_multiple_of(3) {
                [60_000; 3]
            } else {
                [2_000, 1_000, 500]
            }
        })
        .collect();
    let image = CodeImage::new(size, codes.clone());
    let linear = reference::linearize_image(&srgb, &image.codes);
    let matrix = srgb.to_working_space_matrix();
    let stats = reference::halation_stats(&linear, &matrix, size, Size::new(2, 2));
    let bright = reference::to_working_space(
        &matrix,
        linear[codes.iter().position(|c| c[0] == 60_000).unwrap()],
    );
    let dark = reference::to_working_space(
        &matrix,
        linear[codes.iter().position(|c| c[0] == 2_000).unwrap()],
    );
    for cy in 0..2u32 {
        for cx in 0..2u32 {
            let count = (0..3)
                .flat_map(|j| (0..3).map(move |i| ((cy * 3 + j) * 6 + cx * 3 + i) as usize))
                .filter(|&p| codes[p][0] == 60_000)
                .count();
            let index = (cy * 2 + cx) as usize;
            let [r, g, b, f] = stats.hi[index];
            if count == 0 || count == 9 {
                assert_eq!(f, 1.0);
                continue;
            }
            assert!((f - count as f64 / 9.0).abs() < 1e-15, "{f} {count}");
            for k in 0..3 {
                assert!(([r, g, b][k] - bright[k]).abs() < 1e-15);
                assert!((stats.lo[index][k] - dark[k]).abs() < 1e-15);
            }
        }
    }
}

/// 规格第 7 节：光晕源统计 GPU 对 f64 参考，覆盖 16 位（sRGB、ProPhoto）、8 位、线性浮点和相机说明（A 通道
/// 分母）四种输入，网格比例取整数倍、非整数倍和 1:1。
#[test]
fn halation_stats_gpu_matches_reference() {
    let gpu = gpu_or_skip!();
    // 16 位：伪随机图，加一些贴着阈值的成对码值和高光块。
    let mut image = random_codes(Size::new(1027, 1021), 0x4a10);
    for (i, code) in image.codes.iter_mut().enumerate() {
        match i % 97 {
            0..=3 => *code = [u16::MAX, u16::MAX, u16::MAX, u16::MAX],
            4..=9 => *code = [1_000, 1_000, 1_000, u16::MAX],
            _ => {}
        }
    }
    let source = image.upload(gpu);
    for (label, space) in [("sRGB", SourceColorSpace::srgb()), ("ProPhoto", prophoto())] {
        let linear = reference::linearize_image(&space, &image.codes);
        for grid in [
            Size::new(1027, 1021),
            Size::new(513, 510),
            Size::new(342, 340),
            Size::new(97, 61),
        ] {
            check_stats(gpu, label, &space, &linear, image.size, &source, grid);
        }
    }
    let double = random_codes(Size::new(2054, 2042), 0x4a11);
    let space = SourceColorSpace::srgb();
    let linear = reference::linearize_image(&space, &double.codes);
    check_stats(
        gpu,
        "sRGB 正好 2:1",
        &space,
        &linear,
        double.size,
        &double.upload(gpu),
        Size::new(1027, 1021),
    );
    // 8 位。
    let image8 = random_codes_8(Size::new(503, 397), 0x8b17);
    let linear8 = reference::linearize_image_8(&space, &image8.codes);
    for grid in [Size::new(503, 397), Size::new(211, 157), Size::new(64, 48)] {
        check_stats(
            gpu,
            "8 位 sRGB",
            &space,
            &linear8,
            image8.size,
            &image8.upload(gpu),
            grid,
        );
    }
    // 线性浮点（f16、f32，含负数和大于 1 的值）。
    let float = LinearF16Image::random(Size::new(197, 149), 0xf1a7);
    let linear_float = float.as_f64();
    let p3 = SourceColorSpace::linear_display_p3();
    for grid in [Size::new(197, 149), Size::new(83, 61), Size::new(17, 11)] {
        check_stats(
            gpu,
            "f16 线性 P3",
            &p3,
            &linear_float,
            float.size,
            &float.upload_f16(gpu),
            grid,
        );
        check_stats(
            gpu,
            "f32 线性 P3",
            &p3,
            &linear_float,
            float.size,
            &float.upload_f32(gpu),
            grid,
        );
    }
    // 相机说明：A 通道是分母（v6），值可以大于 1。
    let mut camera = random_codes(Size::new(301, 203), 0xca3e);
    for (i, code) in camera.codes.iter_mut().enumerate() {
        code[3] = match i % 3 {
            0 => u16::MAX,
            1 => 21_845 + (lowbias32(i as u32) % 43_690) as u16,
            _ => 32_768,
        };
    }
    let camera_space = synthetic_camera_space();
    let linear_camera = reference::linearize_image(&camera_space, &camera.codes);
    for grid in [Size::new(301, 203), Size::new(150, 101), Size::new(37, 29)] {
        check_stats(
            gpu,
            "合成相机",
            &camera_space,
            &linear_camera,
            camera.size,
            &camera.upload(gpu),
            grid,
        );
    }
}
