//! 导出编码的验证：GPU 版本与 f64 参考逐级对比（8 位与 16 位），再和金样图比。
//!
//! 阈值与规格（`docs/specs/export-encode.md`）第 5 节一致。

use super::gpu::{SHADER_CORE, WORKGROUP_SIZE};
use super::{ExportBitDepth, ExportEncoder, ExportSpace, reference};
use crate::display_encode::reference::{SRGB_THRESHOLD, clip, gamut_compress, uniform01};
use crate::input_transform::reference::Mat3;
use crate::pipeline::Gpu;
use crate::testing::golden::{self, Rgb8Image, Rgb16Image, Tolerance, Tolerance16};
use crate::testing::gpu::{self as test_gpu, TestGpu, f32_bytes};

/// 传递函数本身的最大绝对误差：2⁻¹⁸ ≈ 3.81e-6（≈ 0.25 个 16 位码值）。
const MAX_ENCODED_ERROR: f64 = 1.0 / 262_144.0;
const MATRIX_RELATIVE: f64 = 1.0 / 2_097_152.0;
const PRE_QUANTIZE_8_ROUNDING: f64 = 1.0 / 16_384.0;
const PRE_QUANTIZE_16_ROUNDING: f64 = 1.0 / 1_024.0;

const GOLDEN_TOLERANCE_8: Tolerance = Tolerance {
    max_abs_diff: 1,
    max_mismatch_fraction: 1e-3,
};

const GOLDEN_TOLERANCE_16: Tolerance16 = Tolerance16 {
    max_abs_diff: 1,
    max_mismatch_fraction: 0.02,
};

fn golden_name_8(space: ExportSpace) -> &'static str {
    match space {
        ExportSpace::Srgb => "export_encode_srgb_8",
        ExportSpace::DisplayP3 => "export_encode_p3_8",
        ExportSpace::AdobeRgb => "export_encode_adobergb_8",
    }
}

fn golden_name_16(space: ExportSpace) -> &'static str {
    match space {
        ExportSpace::Srgb => "export_encode_srgb_16",
        ExportSpace::DisplayP3 => "export_encode_p3_16",
        ExportSpace::AdobeRgb => "export_encode_adobergb_16",
    }
}

/// 第 2 级每采样误差上限（规格第 5 节）。
fn encoded_bound(
    space: ExportSpace,
    matrix: &Mat3,
    luma: [f64; 3],
    rgb: [f64; 3],
    channel: usize,
) -> f64 {
    let channel_mag = |ch: usize| -> f64 { (0..3).map(|j| (matrix[ch][j] * rgb[j]).abs()).sum() };
    let display = [0, 1, 2].map(|ch| (0..3).map(|j| matrix[ch][j] * rgb[j]).sum::<f64>());
    let c_min = display[0].min(display[1]).min(display[2]);
    let max_mag = channel_mag(0).max(channel_mag(1)).max(channel_mag(2));
    let linear_err = if c_min <= MATRIX_RELATIVE * max_mag {
        let w_min = luma[0].min(luma[1]).min(luma[2]);
        (2.0 + 1.0 / w_min) * MATRIX_RELATIVE * max_mag
    } else {
        MATRIX_RELATIVE * channel_mag(channel)
    };
    let c = clip(gamut_compress(display, luma)[channel]);
    let slope = match space {
        ExportSpace::Srgb | ExportSpace::DisplayP3 => 12.92,
        ExportSpace::AdobeRgb => {
            // d/dc (c^(256/563)) = (256/563) * c^(-307/563)。
            // 极暗处（c ≈ 0）斜率发散，用 Δc 处的割线斜率上界。
            let c_eff = c.max(linear_err).max(1e-12);
            let inv_g = 1.0 / reference::ADOBE_RGB_GAMMA;
            inv_g * c_eff.powf(inv_g - 1.0)
        }
    };
    MAX_ENCODED_ERROR + slope * linear_err
}

struct LinearImage {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
    values: Vec<[f64; 3]>,
}

impl LinearImage {
    fn from_f32(width: u32, height: u32, pixels: Vec<[f32; 4]>) -> Self {
        let values = pixels
            .iter()
            .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
            .collect();
        Self {
            width,
            height,
            bytes: f32_bytes(&pixels),
            values,
        }
    }

    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        gpu.upload_texture(
            wgpu::TextureFormat::Rgba32Float,
            self.width,
            self.height,
            &self.bytes,
        )
    }

    fn xy(&self, index: usize) -> (u32, u32) {
        let w = self.width as usize;
        ((index % w) as u32, (index / w) as u32)
    }
}

fn sweep_input() -> LinearImage {
    let (width, height) = (509u32, 503u32);
    let count = (width * height) as usize;
    let last = (count - 1) as f64;
    let mut pixels: Vec<[f32; 4]> = (0..count)
        .map(|i| {
            let s = i as f64 / last;
            let r = -0.05 + 1.1 * s;
            let g = 10f64.powf(-6.0 + 6.0 * s);
            let b = -0.05 + 1.1 * uniform01(i as u32 ^ 0x5bd1_e995);
            [r as f32, g as f32, b as f32, 1.0]
        })
        .collect();
    let threshold = SRGB_THRESHOLD as f32;
    let specials = [
        0.0,
        -0.0,
        1.0,
        threshold,
        0.5,
        0.18,
        1e-6,
        1e-4,
        1.0 + f32::EPSILON,
        1.5,
        -0.2,
    ];
    for (i, v) in specials.into_iter().enumerate() {
        pixels[i] = [v, v, v, 1.0];
    }
    LinearImage::from_f32(width, height, pixels)
}

fn golden_input() -> LinearImage {
    let (width, height) = (256u32, 128u32);
    let patches: [[f32; 3]; 8] = [
        [-0.1; 3],
        [0.0; 3],
        [SRGB_THRESHOLD as f32; 3],
        [0.18; 3],
        [0.5; 3],
        [1.0; 3],
        [1.5; 3],
        [0.8, 0.3, 0.05],
    ];
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let s = ((f64::from(x) + 0.5) / f64::from(width)).powf(2.2) as f32;
            let rgb = match y / 24 {
                0 => [s, s, s],
                1 => [s, 0.0, 0.0],
                2 => [0.0, s, 0.0],
                3 => [0.0, 0.0, s],
                _ => patches[(x / 32) as usize],
            };
            pixels.push([rgb[0], rgb[1], rgb[2], 1.0]);
        }
    }
    LinearImage::from_f32(width, height, pixels)
}

fn run_probe(gpu: &TestGpu, space: ExportSpace, input: &LinearImage) -> Vec<[f32; 4]> {
    let encoder_stage = ExportEncoder::new(&gpu.device, space, ExportBitDepth::Bit16);
    let source = format!("{SHADER_CORE}\n{}", include_str!("probe.wgsl"));
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("export-encode-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let mode_adobe = match space {
        ExportSpace::AdobeRgb => 1.0,
        _ => 0.0,
    };
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe_encoded"),
            layout: None,
            module: &module,
            entry_point: Some("probe_encoded"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("MODE_ADOBE_RGB", mode_adobe)],
                ..Default::default()
            },
            cache: None,
        });
    let texture = input.upload(gpu);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let probe = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe"),
        size: u64::from(input.width) * u64::from(input.height) * 16,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("probe"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: encoder_stage.params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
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
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(
            input.width.div_ceil(WORKGROUP_SIZE),
            input.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    gpu.read_vec4_f32(&probe)
}

fn run_export_8(gpu: &TestGpu, space: ExportSpace, input: &LinearImage) -> Vec<[u8; 4]> {
    let stage = ExportEncoder::new(&gpu.device, space, ExportBitDepth::Bit8);
    let src = input.upload(gpu);
    let dst =
        ExportEncoder::create_output(&gpu.device, input.width, input.height, ExportBitDepth::Bit8);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    stage.encode(&gpu.device, &mut encoder, &src, &dst);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba8(&dst)
}

fn run_export_16(gpu: &TestGpu, space: ExportSpace, input: &LinearImage) -> Vec<[u16; 4]> {
    let stage = ExportEncoder::new(&gpu.device, space, ExportBitDepth::Bit16);
    let src = input.upload(gpu);
    let dst = ExportEncoder::create_output(
        &gpu.device,
        input.width,
        input.height,
        ExportBitDepth::Bit16,
    );
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    stage.encode(&gpu.device, &mut encoder, &src, &dst);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba16u(&dst)
}

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

#[test]
fn stage2_encoded_all_spaces() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    for space in ExportSpace::ALL {
        let probe = run_probe(gpu, space, &input);
        let matrix = reference::export_matrix(space);
        let luma = reference::export_luma(space);
        let mut worst_ratio = 0.0f64;
        let mut worst_err = 0.0f64;
        let mut failures = Vec::new();
        for (i, (gpu_v, rgb)) in probe.iter().zip(&input.values).enumerate() {
            let trace = reference::trace_pixel_16(space, *rgb);
            for k in 0..3 {
                let err = (f64::from(gpu_v[k]) - trace.encoded[k]).abs();
                let bound = encoded_bound(space, &matrix, luma, *rgb, k);
                worst_err = worst_err.max(err);
                worst_ratio = worst_ratio.max(err / bound);
                if err > bound {
                    failures.push(format!(
                        "像素 {:?} 通道 {k}：误差 {err:e}，阈值 {bound:e}",
                        input.xy(i)
                    ));
                }
            }
        }
        eprintln!(
            "导出编码 第 2 级（{space:?}，{}）：最大误差 {worst_err:.3e}，最多用掉阈值的 {:.1}%",
            gpu.info.name,
            worst_ratio * 100.0
        );
        assert!(
            failures.is_empty(),
            "{space:?} 第 2 级 {} 处超阈值：\n{}",
            failures.len(),
            failures[..failures.len().min(8)].join("\n")
        );
    }
}

#[test]
fn stage4_8bit_all_spaces() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    for space in ExportSpace::ALL {
        let output = run_export_8(gpu, space, &input);
        let matrix = reference::export_matrix(space);
        let luma = reference::export_luma(space);
        let mut mismatched = 0usize;
        let mut failures = Vec::new();
        for (i, (pixel, rgb)) in output.iter().zip(&input.values).enumerate() {
            let (x, y) = input.xy(i);
            assert_eq!(pixel[3], 255);
            let trace = reference::trace_pixel_8(space, *rgb, x, y);
            for k in 0..3 {
                if pixel[k] == trace.code[k] {
                    continue;
                }
                mismatched += 1;
                let t = trace.pre_quantize[k];
                let margin = (t - t.round()).abs();
                let limit =
                    255.0 * encoded_bound(space, &matrix, luma, *rgb, k) + PRE_QUANTIZE_8_ROUNDING;
                if pixel[k].abs_diff(trace.code[k]) > 1 || margin > limit {
                    failures.push(format!(
                        "像素 ({x},{y}) 通道 {k}：GPU {} vs 参考 {}，边界距离 {margin:e} > {limit:e}",
                        pixel[k], trace.code[k]
                    ));
                }
            }
        }
        let frac = mismatched as f64 / (output.len() * 3) as f64;
        eprintln!(
            "导出编码 8 位（{space:?}，{}）：不一致 {mismatched}/{}（{:.4}%）",
            gpu.info.name,
            output.len() * 3,
            frac * 100.0
        );
        assert!(
            failures.is_empty(),
            "前几处：\n{}",
            failures[..failures.len().min(8)].join("\n")
        );
        assert!(frac <= 1e-3);
    }
}

#[test]
fn stage4_16bit_all_spaces() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    for space in ExportSpace::ALL {
        let output = run_export_16(gpu, space, &input);
        let matrix = reference::export_matrix(space);
        let luma = reference::export_luma(space);
        let mut max_diff = 0u16;
        let mut mismatched = 0usize;
        let mut failures = Vec::new();
        for (i, (pixel, rgb)) in output.iter().zip(&input.values).enumerate() {
            assert_eq!(pixel[3], 65_535);
            let trace = reference::trace_pixel_16(space, *rgb);
            for k in 0..3 {
                let diff = pixel[k].abs_diff(trace.code[k]);
                max_diff = max_diff.max(diff);
                if diff == 0 {
                    continue;
                }
                mismatched += 1;
                let limit_codes = 65_535.0 * encoded_bound(space, &matrix, luma, *rgb, k)
                    + PRE_QUANTIZE_16_ROUNDING;
                let t = trace.pre_quantize[k];
                let margin = (t - t.round()).abs();
                if f64::from(diff) > limit_codes.ceil().max(1.0)
                    || (diff == 1 && margin > limit_codes)
                {
                    failures.push(format!(
                        "像素 {:?} 通道 {k}：GPU {} vs 参考 {}（差 {diff}，边界距离 {margin:e}，上限 {limit_codes:e}）",
                        input.xy(i),
                        pixel[k],
                        trace.code[k]
                    ));
                }
            }
        }
        let frac = mismatched as f64 / (output.len() * 3) as f64;
        eprintln!(
            "导出编码 16 位（{space:?}，{}）：最大差 {max_diff} LSB，不一致 {mismatched}/{}（{:.4}%）",
            gpu.info.name,
            output.len() * 3,
            frac * 100.0
        );
        assert!(
            failures.is_empty(),
            "{space:?} 16 位 {} 处超阈值：\n{}",
            failures.len(),
            failures[..failures.len().min(8)].join("\n")
        );
        assert!(frac <= 0.02, "{space:?} 16 位不一致比例过高：{frac:.4}");
    }
}

/// 8 位与 16 位导出均支持 `tile_origin`，与整幅对应区域逐位一致。
#[test]
fn tiled_encode_at_matches_full_render() {
    let gpu = gpu_or_skip!();
    let input = golden_input();
    let (ox, oy, tw, th) = (37u32, 29u32, 64u32, 48u32);
    let values = &input.values;
    let width = input.width;
    let tile_pixels: Vec<[f32; 4]> = (oy..oy + th)
        .flat_map(|y| {
            (ox..ox + tw).map(move |x| {
                let v = values[(y * width + x) as usize];
                [v[0] as f32, v[1] as f32, v[2] as f32, 1.0]
            })
        })
        .collect();
    let tile_in = LinearImage::from_f32(tw, th, tile_pixels);
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };

    for depth in [
        ExportBitDepth::Bit8,
        ExportBitDepth::Bit10,
        ExportBitDepth::Bit16,
    ] {
        let stage = ExportEncoder::new(&gpu.device, ExportSpace::DisplayP3, depth);
        let full_src = input.upload(gpu);
        let full_dst = ExportEncoder::create_output(&gpu.device, input.width, input.height, depth);
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        stage.encode_at(handles, &mut enc, &full_src, &full_dst, [0, 0]);
        gpu.submit_and_wait(enc);

        let tile_src = tile_in.upload(gpu);
        let tile_dst = ExportEncoder::create_output(&gpu.device, tw, th, depth);
        let mut enc2 = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        stage.encode_at(handles, &mut enc2, &tile_src, &tile_dst, [ox, oy]);
        gpu.submit_and_wait(enc2);

        match depth {
            ExportBitDepth::Bit8 => {
                let full = gpu.read_rgba8(&full_dst);
                let tile = gpu.read_rgba8(&tile_dst);
                for y in 0..th {
                    for x in 0..tw {
                        let f = full[((oy + y) * input.width + (ox + x)) as usize];
                        let t = tile[(y * tw + x) as usize];
                        assert_eq!(f, t, "8 位分块像素 ({x},{y}) 不一致");
                    }
                }
            }
            ExportBitDepth::Bit10 | ExportBitDepth::Bit16 => {
                let full = gpu.read_rgba16u(&full_dst);
                let tile = gpu.read_rgba16u(&tile_dst);
                for y in 0..th {
                    for x in 0..tw {
                        let f = full[((oy + y) * input.width + (ox + x)) as usize];
                        let t = tile[(y * tw + x) as usize];
                        assert_eq!(f, t, "{depth:?} 分块像素 ({x},{y}) 不一致");
                    }
                }
            }
        }
    }
}

fn reference_golden_8(space: ExportSpace) -> Rgb8Image {
    let input = golden_input();
    Rgb8Image {
        width: input.width,
        height: input.height,
        pixels: reference::encode_image_8(space, input.width, input.height, &input.values),
    }
}

fn reference_golden_16(space: ExportSpace) -> Rgb16Image {
    let input = golden_input();
    Rgb16Image {
        width: input.width,
        height: input.height,
        pixels: reference::encode_image_16(space, input.width, input.height, &input.values),
    }
}

#[test]
fn golden_cpu_reference() {
    for space in ExportSpace::ALL {
        golden::assert_matches(
            golden_name_8(space),
            "CPU 参考 8 位",
            &reference_golden_8(space),
            GOLDEN_TOLERANCE_8,
        );
        golden::assert_matches_u16(
            golden_name_16(space),
            "CPU 参考 16 位",
            &reference_golden_16(space),
            GOLDEN_TOLERANCE_16,
        );
    }
}

#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    let input = golden_input();
    for space in ExportSpace::ALL {
        let pixels8: Vec<[u8; 3]> = run_export_8(gpu, space, &input)
            .into_iter()
            .map(|[r, g, b, _]| [r, g, b])
            .collect();
        golden::assert_matches(
            golden_name_8(space),
            "GPU 8 位",
            &Rgb8Image {
                width: input.width,
                height: input.height,
                pixels: pixels8,
            },
            GOLDEN_TOLERANCE_8,
        );

        let pixels16: Vec<[u16; 3]> = run_export_16(gpu, space, &input)
            .into_iter()
            .map(|[r, g, b, _]| [r, g, b])
            .collect();
        golden::assert_matches_u16(
            golden_name_16(space),
            "GPU 16 位",
            &Rgb16Image {
                width: input.width,
                height: input.height,
                pixels: pixels16,
            },
            GOLDEN_TOLERANCE_16,
        );
    }
}

#[test]
fn stage4_codes_10bit_with_frame_seed() {
    let gpu = gpu_or_skip!();
    let input = golden_input();
    let src = input.upload(gpu);
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    for space in [ExportSpace::Srgb, ExportSpace::DisplayP3] {
        let stage = ExportEncoder::new(&gpu.device, space, ExportBitDepth::Bit10);
        let dst = ExportEncoder::create_output(
            &gpu.device,
            input.width,
            input.height,
            ExportBitDepth::Bit10,
        );
        let run = |seed: u32| {
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            stage.encode_at_frame(handles, &mut enc, &src, &dst, [0, 0], seed);
            gpu.submit_and_wait(enc);
            gpu.read_rgba16u(&dst)
        };
        let f0 = run(0);
        let f1 = run(1);
        let f2 = run(2);
        for (seed, actual) in [(0u32, &f0), (1u32, &f1), (2u32, &f2)] {
            let expected =
                reference::encode_image_10(space, input.width, input.height, &input.values, seed);
            let mut mismatched = 0usize;
            for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(a[3], 1023, "10 位导出 Alpha 须恒为 1023");
                for k in 0..3 {
                    assert!(a[k] <= 1023, "10 位导出码值越界：{}", a[k]);
                    assert!(
                        a[k].abs_diff(e[k]) <= 1,
                        "10 位导出 {space:?} seed={seed} px={i} ch={k}: gpu={} ref={}",
                        a[k],
                        e[k]
                    );
                    mismatched += usize::from(a[k] != e[k]);
                }
            }
            let frac = mismatched as f64 / (actual.len() * 3) as f64;
            eprintln!(
                "导出 10 位（{space:?}，seed={seed}，{}）：不一致 {mismatched}/{}（{:.4}%）",
                gpu.info.name,
                actual.len() * 3,
                frac * 100.0
            );
            assert!(frac <= 0.002, "10 位导出不一致比例过高：{frac:.4}");
        }
        let diff_12 = f1.iter().zip(&f2).filter(|(a, b)| a != b).count();
        assert!(
            diff_12 > f1.len() / 5,
            "10 位导出相邻帧 TPDF 抖动差异过小：{diff_12}/{}",
            f1.len()
        );
    }
}

#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    for space in ExportSpace::ALL {
        golden::update(golden_name_8(space), &reference_golden_8(space));
        golden::update_u16(golden_name_16(space), &reference_golden_16(space));
    }
}
