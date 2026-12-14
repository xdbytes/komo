//! 显示编码的验证：GPU 版本和 f64 参考逐级对比，再和金样图比。
//!
//! 阈值和规格（`docs/specs/display-encode.md`）第 5 节一致，改阈值要同时改规格并写明理由。
//! 每个测试都把实测值和阈值打印出来（`cargo test -- --nocapture` 可见），方便看余量。

use super::gpu::{SHADER_SOURCE, WORKGROUP_SIZE};
use super::{ChannelOrder, DisplayEncoder, DisplayProfile, DisplaySpace, DisplayTarget, reference};
use crate::input_transform::reference::Mat3;
use crate::testing::golden::{self, Rgb8Image, Tolerance};
use crate::testing::gpu::{self as test_gpu, TestGpu, f16_bytes, f16_to_f64, f32_bytes};

// ---------------------------------------------------------------------------
// 阈值（规格第 5 节）
// ---------------------------------------------------------------------------

/// 第 2 级：sRGB 编码这一步自己的最大绝对误差，2⁻¹⁸ ≈ 3.8e-6。
/// v1 实测（2026-11-21，没有原色转换）Metal 2.2e-7、lavapipe 2.4e-7，余量约 16 倍。
const MAX_ENCODED_ERROR: f64 = 1.0 / 262_144.0;

/// 第 2 级：原色转换（规格 3.0）的相对误差上限 2⁻²¹（4u 的 2 倍），相对 Σ_j |M_kj · x_j|。
const MATRIX_RELATIVE: f64 = 1.0 / 2_097_152.0;

/// sRGB 编码在 [0, 1] 上的最大斜率（线性段的 12.92；幂函数段在分界处约 12.70，往上更小）。
/// 裁剪不放大误差，所以原色转换的误差到编码值最多放大这么多倍。
const MAX_ENCODE_SLOPE: f64 = 12.92;

/// 第 4 级：GPU 用 f32 算 t 本身的舍入（t < 257，三次运算各差半个 ulp 以内）。
const PRE_QUANTIZE_ROUNDING: f64 = 1.0 / 16_384.0;

/// 第 2 级阈值（规格第 5 节，v5 含 3.0.1 保亮度负分量收域）。
///
/// 域内像素（c_min > 矩阵误差）：保持 v4 阈值 `2⁻¹⁸ + 12.92 · 2⁻²¹ · Σ_j |M_kj · x_j|`；
/// 触发负分量保亮度收域（c_min ≤ 矩阵误差）时，收域映射对亮度与通道误差的综合放大上界取 `2 + 1 / w_min`
/// （由 `w_k c_k ≤ Y − c_min` 推出），误差源来自三通道原色误差之最大值。
fn encoded_bound(matrix: &Mat3, luma: [f64; 3], rgb: [f64; 3], channel: usize) -> f64 {
    let channel_mag = |ch: usize| -> f64 { (0..3).map(|j| (matrix[ch][j] * rgb[j]).abs()).sum() };
    let mag = channel_mag(channel);
    let display = [0, 1, 2].map(|ch| (0..3).map(|j| matrix[ch][j] * rgb[j]).sum::<f64>());
    let c_min = display[0].min(display[1]).min(display[2]);
    let max_mag = channel_mag(0).max(channel_mag(1)).max(channel_mag(2));
    let matrix_err = MATRIX_RELATIVE * mag;
    let linear_err = if c_min <= MATRIX_RELATIVE * max_mag {
        let w_min = luma[0].min(luma[1]).min(luma[2]);
        let compress_amp = 2.0 + 1.0 / w_min;
        compress_amp * MATRIX_RELATIVE * max_mag
    } else {
        matrix_err
    };
    MAX_ENCODED_ERROR + MAX_ENCODE_SLOPE * linear_err
}

/// 第 4 级：码值不一致只允许出现在舍入边界附近——参考的 t 离最近的整数不超过
/// 255 × 第 2 级阈值 + t 本身的舍入。
fn boundary_margin(matrix: &Mat3, luma: [f64; 3], rgb: [f64; 3], channel: usize) -> f64 {
    255.0 * encoded_bound(matrix, luma, rgb, channel) + PRE_QUANTIZE_ROUNDING
}

/// 第 4 级：码值不一致的通道采样占比上限（防止“都在边界附近但多得离谱”）。
const MAX_CODE_MISMATCH_FRACTION: f64 = 1e-3;

/// 金样图容差：每个通道最多差 1，不一致的采样不超过 0.1%。
/// CPU 参考在不同平台的 libm 上 powf 可能差 1 ulp，所以 CPU 和金样图比也用同一个容差。
const GOLDEN_TOLERANCE: Tolerance = Tolerance {
    max_abs_diff: 1,
    max_mismatch_fraction: 1e-3,
};

/// 金样图的名字（规格第 6 节）。sRGB 的沿用 v2 的名字，v3 没有改变它的输出。
fn golden_name(space: DisplaySpace) -> &'static str {
    match space {
        DisplaySpace::Srgb => "display_encode",
        DisplaySpace::DisplayP3 => "display_encode_p3",
    }
}

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

/// 一幅测试输入：上传给 GPU 的字节，以及参考实现看到的同一组值（f64，精确）。
struct LinearImage {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    bytes: Vec<u8>,
    values: Vec<[f64; 3]>,
}

impl LinearImage {
    fn from_f32(width: u32, height: u32, pixels: Vec<[f32; 4]>) -> Self {
        assert_eq!(pixels.len(), (width * height) as usize);
        let values = pixels
            .iter()
            .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
            .collect();
        Self {
            width,
            height,
            format: wgpu::TextureFormat::Rgba32Float,
            bytes: f32_bytes(&pixels),
            values,
        }
    }

    fn from_f16(width: u32, height: u32, pixels: Vec<[u16; 4]>) -> Self {
        assert_eq!(pixels.len(), (width * height) as usize);
        let values = pixels
            .iter()
            .map(|p| [f16_to_f64(p[0]), f16_to_f64(p[1]), f16_to_f64(p[2])])
            .collect();
        Self {
            width,
            height,
            format: wgpu::TextureFormat::Rgba16Float,
            bytes: f16_bytes(&pixels),
            values,
        }
    }

    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        gpu.upload_texture(self.format, self.width, self.height, &self.bytes)
    }

    fn xy(&self, index: usize) -> (u32, u32) {
        let width = self.width as usize;
        ((index % width) as u32, (index / width) as u32)
    }
}

/// 稠密扫描，约 100 万像素；宽高故意不是工作组大小的整数倍，检查边界处理。
/// - R：线性扫描 −0.05 → 1.05（含两端的裁剪）；
/// - G：对数扫描 1e-7 → 1（暗部和线性段、分界附近最密）；
/// - B：[−0.1, 1.1] 里的伪随机值；
/// - 第一行开头放一组特殊值：0、−0、1、分界值和它两边的 f32、非规格化数、极大值。
fn sweep_input() -> LinearImage {
    let (width, height) = (1027, 1021);
    let count = (width * height) as usize;
    let last = (count - 1) as f64;
    let mut pixels: Vec<[f32; 4]> = (0..count)
        .map(|i| {
            let s = i as f64 / last;
            let r = -0.05 + 1.1 * s;
            let g = 10f64.powf(-7.0 + 7.0 * s);
            let b = -0.1 + 1.2 * reference::uniform01(i as u32 ^ 0x5bd1_e995);
            [r as f32, g as f32, b as f32, 1.0]
        })
        .collect();
    let threshold = reference::SRGB_THRESHOLD as f32;
    let specials = [
        0.0,
        -0.0,
        1.0,
        threshold,
        f32::from_bits(threshold.to_bits() - 1),
        f32::from_bits(threshold.to_bits() + 1),
        0.5,
        0.18,
        1e-30,
        f32::MIN_POSITIVE,
        1e-40,
        1.0 + f32::EPSILON,
        1.0 - f32::EPSILON / 2.0,
        1e6,
        -1e6,
        f32::MAX,
        -f32::MAX,
    ];
    for (i, value) in specials.into_iter().enumerate() {
        pixels[i] = [value, value, value, 1.0];
    }
    LinearImage::from_f32(width, height, pixels)
}

/// 所有有限的 f16 值（65536 − 2048 个 NaN/∞ = 63488 = 256 × 248）。
/// R 按顺序排；G、B 用和 63488 互素的步长打乱，让三个通道的值各不相同。
fn f16_exhaustive_input() -> LinearImage {
    let finite: Vec<u16> = (0..=u16::MAX)
        .filter(|bits| (bits >> 10) & 0x1f != 0x1f)
        .collect();
    let count = finite.len();
    assert_eq!(count, 256 * 248);
    let pixels = (0..count)
        .map(|i| {
            [
                finite[i],
                finite[(i * 7_919) % count],
                finite[(i * 104_729) % count],
                0x3c00,
            ]
        })
        .collect();
    LinearImage::from_f16(256, 248, pixels)
}

/// 金样图的固定输入，256 × 128：
/// - 第 0–95 行：灰、红、绿、蓝四条横向渐变（各 24 行），线性值 = s^2.2，编码后接近等距，
///   每个码值附近都有像素，能看出抖动；
/// - 第 96–127 行：8 块 32 × 32 的色块：负值、0、分界值、18% 灰、0.5、1、超出 1、一块彩色。
fn golden_input() -> LinearImage {
    let (width, height) = (256u32, 128u32);
    let patches: [[f32; 3]; 8] = [
        [-0.1; 3],
        [0.0; 3],
        [reference::SRGB_THRESHOLD as f32; 3],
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

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

/// 跑 `probe.wgsl` 里的一个入口，读回每像素一个 vec4。`probe_encoded` 要用规格 3.0 的矩阵与反 TRC 表，
/// 从按 `target` 建的正式 [`DisplayEncoder`] 借它的参数缓冲。
fn run_probe_target(
    gpu: &TestGpu,
    target: &DisplayTarget,
    input: &LinearImage,
    entry_point: &str,
) -> Vec<[f32; 4]> {
    let encoder_pipeline = DisplayEncoder::from_target(&gpu.device, target, ChannelOrder::Rgba);
    let source = format!("{SHADER_SOURCE}\n{}", include_str!("probe.wgsl"));
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("display-encode-probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry_point),
            layout: None,
            module: &module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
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
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        },
        wgpu::BindGroupEntry {
            binding: 2,
            resource: encoder_pipeline.params.as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 4,
            resource: probe.as_entire_binding(),
        },
    ];
    if entry_point == "probe_encoded" {
        entries.push(wgpu::BindGroupEntry {
            binding: 3,
            resource: encoder_pipeline.inv_trc.as_entire_binding(),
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
            input.width.div_ceil(WORKGROUP_SIZE),
            input.height.div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
    gpu.submit_and_wait(encoder);
    gpu.read_vec4_f32(&probe)
}

fn run_probe(
    gpu: &TestGpu,
    space: DisplaySpace,
    input: &LinearImage,
    entry_point: &str,
) -> Vec<[f32; 4]> {
    run_probe_target(gpu, &DisplayTarget::Preset(space), input, entry_point)
}

/// 用正式的 [`DisplayEncoder`] 编码，读回 8 位像素。
fn run_encoder(
    gpu: &TestGpu,
    space: DisplaySpace,
    input: &LinearImage,
    order: ChannelOrder,
) -> Vec<[u8; 4]> {
    let encoder_pipeline = DisplayEncoder::new(&gpu.device, space, order);
    assert_eq!(encoder_pipeline.space(), Some(space));
    let source = input.upload(gpu);
    let output = DisplayEncoder::create_output(&gpu.device, input.width, input.height);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder_pipeline.encode(&gpu.device, &mut encoder, &source, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba8(&output)
}

fn run_encoder_target(
    gpu: &TestGpu,
    target: &DisplayTarget,
    input: &LinearImage,
    order: ChannelOrder,
) -> Vec<[u8; 4]> {
    let encoder_pipeline = DisplayEncoder::from_target(&gpu.device, target, order);
    let source = input.upload(gpu);
    let output = DisplayEncoder::create_output(&gpu.device, input.width, input.height);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder_pipeline.encode(&gpu.device, &mut encoder, &source, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba8(&output)
}

fn rgb_codes(pixel: [u8; 4], order: ChannelOrder) -> [u8; 3] {
    match order {
        ChannelOrder::Rgba => [pixel[0], pixel[1], pixel[2]],
        ChannelOrder::Bgra => [pixel[2], pixel[1], pixel[0]],
    }
}

// ---------------------------------------------------------------------------
// 逐级检查
// ---------------------------------------------------------------------------

/// 第 2 级（原色转换 + 负分量收域 + 裁剪 + sRGB 编码）：GPU 的 V 和参考的误差不超过每个采样的阈值。
fn check_encoded(gpu: &TestGpu, space: DisplaySpace, input: &LinearImage, label: &str) {
    let probe = run_probe(gpu, space, input, "probe_encoded");
    let matrix = reference::display_matrix(space);
    let luma = reference::display_luma(space);
    let mut worst_error = (0.0f64, 0usize, 0usize);
    let mut worst_ratio = 0.0f64;
    let mut failures = Vec::new();
    for (i, (gpu_v, rgb)) in probe.iter().zip(&input.values).enumerate() {
        let display = reference::to_display_primaries(space, *rgb);
        let compressed = reference::gamut_compress(display, luma);
        for k in 0..3 {
            let expected = reference::srgb_encode(reference::clip(compressed[k]));
            let error = (f64::from(gpu_v[k]) - expected).abs();
            let bound = encoded_bound(&matrix, luma, *rgb, k);
            if error > worst_error.0 {
                worst_error = (error, i, k);
            }
            worst_ratio = worst_ratio.max(error / bound);
            if error > bound {
                failures.push(format!(
                    "像素 {:?} 通道 {k}：输入 {rgb:?}，误差 {error:e}，阈值 {bound:e}",
                    input.xy(i)
                ));
            }
        }
    }
    let (error, index, channel) = worst_error;
    eprintln!(
        "第 2 级 编码值 V（{label}，{space:?}，{}）：最大误差 {error:.3e}（像素 {:?} 通道 {channel}，阈值 {:.3e}），最多用掉阈值的 {:.1}%；不含原色转换的部分阈值 {MAX_ENCODED_ERROR:.3e}",
        gpu.info.name,
        input.xy(index),
        encoded_bound(&matrix, luma, input.values[index], channel),
        worst_ratio * 100.0,
    );
    assert!(
        failures.is_empty(),
        "第 2 级 {} 处超出阈值，前几处：\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
}

/// 第 3 级（抖动噪声）：GPU 的 n 必须和参考逐位一致。噪声和显示色彩空间无关。
fn check_noise(gpu: &TestGpu, input: &LinearImage) {
    let probe = run_probe(gpu, DisplaySpace::Srgb, input, "probe_noise");
    let mut mismatches = Vec::new();
    for (i, gpu_n) in probe.iter().enumerate() {
        let (x, y) = input.xy(i);
        let expected = reference::dither_noise(x, y);
        for k in 0..3 {
            if gpu_n[k].to_bits() != (expected[k] as f32).to_bits() {
                mismatches.push(((x, y), k, gpu_n[k], expected[k]));
            }
        }
    }
    eprintln!(
        "第 3 级 抖动噪声（{}）：{} 个采样里不一致 {} 个，要求 0",
        gpu.info.name,
        probe.len() * 3,
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "噪声和参考不一致，前几个（像素、通道、GPU、参考）：{:?}",
        &mismatches[..mismatches.len().min(8)]
    );
}

/// 第 4 级（量化后的码值）：每个通道最多差 1；每个不一致都必须落在舍入边界附近；
/// 不一致的比例不超过上限；A 恒为 255。
fn check_codes(
    gpu: &TestGpu,
    space: DisplaySpace,
    input: &LinearImage,
    order: ChannelOrder,
    label: &str,
) {
    let output = run_encoder(gpu, space, input, order);
    let matrix = reference::display_matrix(space);
    let luma = reference::display_luma(space);
    let mut mismatched = 0usize;
    let mut widest_margin = 0.0f64;
    let mut failures = Vec::new();
    for (i, (pixel, rgb)) in output.iter().zip(&input.values).enumerate() {
        let (x, y) = input.xy(i);
        if pixel[3] != 255 {
            failures.push(format!("像素 {:?} 的 A = {}", (x, y), pixel[3]));
        }
        let trace = reference::trace_pixel(space, *rgb, x, y);
        let codes = rgb_codes(*pixel, order);
        for k in 0..3 {
            if codes[k] == trace.code[k] {
                continue;
            }
            mismatched += 1;
            let t = trace.pre_quantize[k];
            let margin = (t - t.round()).abs();
            widest_margin = widest_margin.max(margin);
            if codes[k].abs_diff(trace.code[k]) > 1
                || margin > boundary_margin(&matrix, luma, *rgb, k)
            {
                failures.push(format!(
                    "像素 {:?} 通道 {k}：GPU {}，参考 {}，参考 t = {t}，离整数 {margin:e}",
                    (x, y),
                    codes[k],
                    trace.code[k]
                ));
            }
        }
    }
    let total = output.len() * 3;
    let fraction = mismatched as f64 / total as f64;
    eprintln!(
        "第 4 级 码值（{label}，{space:?}，{:?}，{}）：不一致 {mismatched}/{total}（{:.5}%，上限 {:.3}%），离舍入边界最远 {widest_margin:.3e}（上限因像素而异，至少 {:.3e}）",
        order,
        gpu.info.name,
        fraction * 100.0,
        MAX_CODE_MISMATCH_FRACTION * 100.0,
        255.0 * MAX_ENCODED_ERROR + PRE_QUANTIZE_ROUNDING,
    );
    assert!(
        failures.is_empty(),
        "{} 处不符合要求，前几处：\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
    assert!(
        fraction <= MAX_CODE_MISMATCH_FRACTION,
        "码值不一致比例 {fraction:e} 超过上限 {MAX_CODE_MISMATCH_FRACTION:e}"
    );
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

#[test]
fn stage2_encoded_f32_input() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    for space in DisplaySpace::ALL {
        check_encoded(gpu, space, &input, "f32 稠密扫描");
    }
}

#[test]
fn stage2_encoded_f16_input() {
    let gpu = gpu_or_skip!();
    let input = f16_exhaustive_input();
    for space in DisplaySpace::ALL {
        check_encoded(gpu, space, &input, "全部有限 f16");
    }
}

#[test]
fn stage3_noise_is_bit_exact() {
    let gpu = gpu_or_skip!();
    check_noise(gpu, &sweep_input());
}

#[test]
fn stage4_codes_f32_input() {
    let gpu = gpu_or_skip!();
    let input = sweep_input();
    for space in DisplaySpace::ALL {
        check_codes(gpu, space, &input, ChannelOrder::Rgba, "f32 稠密扫描");
    }
}

#[test]
fn stage4_codes_f16_input() {
    let gpu = gpu_or_skip!();
    let input = f16_exhaustive_input();
    for space in DisplaySpace::ALL {
        check_codes(gpu, space, &input, ChannelOrder::Rgba, "全部有限 f16");
    }
}

#[test]
fn stage4_codes_bgra_order() {
    let gpu = gpu_or_skip!();
    let input = golden_input();
    for space in DisplaySpace::ALL {
        check_codes(gpu, space, &input, ChannelOrder::Bgra, "金样图输入");
    }
}

fn reference_golden_image(space: DisplaySpace) -> Rgb8Image {
    let input = golden_input();
    Rgb8Image {
        width: input.width,
        height: input.height,
        pixels: reference::encode_image(space, input.width, input.height, &input.values),
    }
}

#[test]
fn golden_cpu_reference() {
    for space in DisplaySpace::ALL {
        golden::assert_matches(
            golden_name(space),
            "CPU 参考",
            &reference_golden_image(space),
            GOLDEN_TOLERANCE,
        );
    }
}

#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    let input = golden_input();
    for space in DisplaySpace::ALL {
        let pixels = run_encoder(gpu, space, &input, ChannelOrder::Rgba)
            .into_iter()
            .map(|p| rgb_codes(p, ChannelOrder::Rgba))
            .collect();
        let actual = Rgb8Image {
            width: input.width,
            height: input.height,
            pixels,
        };
        golden::assert_matches(golden_name(space), "GPU", &actual, GOLDEN_TOLERANCE);
    }
}

/// 两张金样图确实不同：彩色的部分 Display P3 的码值和 sRGB 不一样，灰的部分一样（规格第 2 节）。
/// 防止 P3 的金样图其实是按 sRGB 生成的。
#[test]
fn golden_spaces_differ_only_in_color() {
    let srgb = reference_golden_image(DisplaySpace::Srgb);
    let p3 = reference_golden_image(DisplaySpace::DisplayP3);
    let width = srgb.width as usize;
    let mut gray_mismatched = 0usize;
    let mut color_mismatched = 0usize;
    for (i, (a, b)) in srgb.pixels.iter().zip(&p3.pixels).enumerate() {
        let (x, y) = (i % width, i / width);
        // 第 0–23 行是灰渐变；第 96 行以下前 7 块色块都是灰（含负值、超出 1）。
        let gray = y < 24 || (y >= 96 && x < 7 * 32);
        if gray {
            gray_mismatched += usize::from(a != b);
        } else {
            color_mismatched += usize::from(a != b);
        }
    }
    eprintln!(
        "金样图 sRGB 和 Display P3：灰的部分不同 {gray_mismatched} 个像素，彩色部分不同 {color_mismatched} 个"
    );
    assert_eq!(gray_mismatched, 0);
    assert!(color_mismatched > 1000);
}

#[test]
fn stage4_custom_icc_matches_reference() {
    let gpu = gpu_or_skip!();
    let icc = crate::input_transform::icc_srgb_for_test();
    let profile = DisplayProfile::from_icc(&icc).unwrap();
    let target = DisplayTarget::Icc(Box::new(profile));
    let input = golden_input();

    let probe = run_probe_target(gpu, &target, &input, "probe_encoded");
    let mut max_err = 0.0f64;
    for (i, (gpu_v, rgb)) in probe.iter().zip(&input.values).enumerate() {
        let (x, y) = input.xy(i);
        let trace = reference::trace_pixel_target(&target, *rgb, x, y);
        for k in 0..3 {
            max_err = max_err.max((f64::from(gpu_v[k]) - trace.encoded[k]).abs());
        }
    }
    eprintln!(
        "自定义显示器 ICC 第 2 级（{}）：最大误差 {max_err:.3e}",
        gpu.info.name
    );
    assert!(max_err < 1e-4, "自定义显示器 ICC 编码误差过大：{max_err:e}");

    let output = run_encoder_target(gpu, &target, &input, ChannelOrder::Rgba);
    let mut mismatched = 0usize;
    for (i, (pixel, rgb)) in output.iter().zip(&input.values).enumerate() {
        let (x, y) = input.xy(i);
        assert_eq!(pixel[3], 255);
        let trace = reference::trace_pixel_target(&target, *rgb, x, y);
        for k in 0..3 {
            assert!(
                pixel[k].abs_diff(trace.code[k]) <= 1,
                "自定义显示器 ICC 像素 ({x},{y}) 通道 {k}：GPU {} vs 参考 {}",
                pixel[k],
                trace.code[k]
            );
            mismatched += usize::from(pixel[k] != trace.code[k]);
        }
    }
    let fraction = mismatched as f64 / (output.len() * 3) as f64;
    eprintln!(
        "自定义显示器 ICC 第 4 级（{}）：不一致 {mismatched}/{}（{:.4}%）",
        gpu.info.name,
        output.len() * 3,
        fraction * 100.0
    );
    assert!(fraction <= MAX_CODE_MISMATCH_FRACTION);
}

/// 视频时域帧种子 `frame_seed`：0 与静态照片逐位一致，非 0 帧与参考一致且帧间去相关。
#[test]
fn frame_seed_dither_matches_reference_and_varies_across_frames() {
    let gpu = gpu_or_skip!();
    let w = 64u32;
    let h = 48u32;
    // 选一个落在两个 8-bit 码值正中间的线性值，使抖动噪声决定取整结果。
    let mid_v = 127.5 / 255.0;
    let mid_lin = ((mid_v + 0.055) / 1.055_f64).powf(2.4);
    let mid_f32 = mid_lin as f32;
    let input = LinearImage::from_f32(
        w,
        h,
        vec![[mid_f32, mid_f32, mid_f32, 1.0]; (w * h) as usize],
    );
    let in_tex = input.upload(gpu);
    let out_tex = DisplayEncoder::create_output(&gpu.device, w, h);
    let disp = DisplayEncoder::new(&gpu.device, DisplaySpace::Srgb, ChannelOrder::Rgba);

    let run = |seed: u32| {
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        disp.encode_at_frame(
            crate::pipeline::Gpu {
                device: &gpu.device,
                queue: &gpu.queue,
            },
            &mut enc,
            &in_tex,
            &out_tex,
            [0, 0],
            seed,
        );
        gpu.submit_and_wait(enc);
        gpu.read_rgba8(&out_tex)
    };

    let f0 = run(0);
    let f1 = run(1);
    let f2 = run(2);
    // 静态基线：seed=0 与无 seed 路径逐位一致。
    assert_eq!(
        f0,
        run_encoder(gpu, DisplaySpace::Srgb, &input, ChannelOrder::Rgba)
    );
    // 非零帧种子：与 f64 参考逐像素匹配，且相邻帧不同。
    let mut diff_01 = 0usize;
    let mut diff_12 = 0usize;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let n1 = reference::dither_noise_for_frame(x, y, 1);
            for k in 0..3 {
                let expected = reference::quantize(reference::pre_quantize(
                    reference::srgb_encode(mid_lin),
                    n1[k],
                ));
                assert!(
                    f1[idx][k].abs_diff(expected) <= 1,
                    "frame_seed=1 ({x},{y}) ch={k}: gpu={} ref={expected}",
                    f1[idx][k]
                );
                diff_01 += usize::from(f0[idx][k] != f1[idx][k]);
                diff_12 += usize::from(f1[idx][k] != f2[idx][k]);
            }
        }
    }
    let total = (w * h * 3) as usize;
    assert!(
        diff_01 > total / 4 && diff_12 > total / 4,
        "相邻帧 TPDF 抖动差异过小：diff_01={diff_01}/{total}, diff_12={diff_12}/{total}"
    );
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    for space in DisplaySpace::ALL {
        golden::update(golden_name(space), &reference_golden_image(space));
    }
}
