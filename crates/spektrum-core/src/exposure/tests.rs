//! 曝光的验证：GPU 版本和 f64 参考逐级对比，再和金样图比。
//!
//! 阈值和规格（`docs/specs/exposure.md`）第 5 节一致，改阈值要同时改规格并写明理由。
//! 每个测试都把实测值和阈值打印出来（`cargo test -- --nocapture` 可见），方便看余量。

use super::reference::{self, EV_LIMIT};
use super::{ExposureStage, FORMAT};
use crate::display_encode::reference::lowbias32;
use crate::edit::{EditState, Exposure};
use crate::pipeline::{Gpu, Pipeline, RenderGeometry, RenderParams, Size};
use crate::testing::golden::{self, RgbF32Image};
use crate::testing::gpu::{self as test_gpu, TestGpu, f32_bytes};

// ---------------------------------------------------------------------------
// 阈值（规格第 5 节）
// ---------------------------------------------------------------------------

/// 第 2 级的相对误差上限：4u = 2⁻²²（u = 2⁻²⁴ 是 f32 的单位舍入）。
const RELATIVE: f64 = 1.0 / 4_194_304.0;

/// f32 最小的正规数 2⁻¹²⁶。GPU 可以把非规格化数当成 0：输入当成 0 时绝对误差不超过 g · 2⁻¹²⁶，
/// 输出当成 0 时不超过 2⁻¹²⁶。
const MIN_NORMAL: f64 = f32::MIN_POSITIVE as f64;

/// f32 的单位舍入 u = 2⁻²⁴，金样图自身存成 f32 的舍入。
const U: f64 = 1.0 / 16_777_216.0;

/// 第 2 级阈值：2⁻²² · |out_参考| + (g + 1) · 2⁻¹²⁶。
fn output_bound(gain: f64, expected: f64) -> f64 {
    RELATIVE * expected.abs() + (gain + 1.0) * MIN_NORMAL
}

/// 非零、绝对值小于 2⁻¹²⁶ 的 f32。
fn is_subnormal(value: f32) -> bool {
    value != 0.0 && value.abs() < f32::MIN_POSITIVE
}

/// 测试用的 ev：0、整数、非整数、两个端点。
const EVS: [f64; 8] = [0.0, 1.0, -1.0, 0.5, -2.75, 7.3, -EV_LIMIT, EV_LIMIT];

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

/// 一幅 f32 线性图，A 填 1（规格第 2 节：A 不读）。
struct LinearImage {
    size: Size,
    pixels: Vec<[f32; 3]>,
}

impl LinearImage {
    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        let rgba: Vec<[f32; 4]> = self
            .pixels
            .iter()
            .map(|&[r, g, b]| [r, g, b, 1.0])
            .collect();
        gpu.upload_texture(FORMAT, self.size.width, self.size.height, &f32_bytes(&rgba))
    }

    fn as_f64(&self) -> Vec<[f64; 3]> {
        self.pixels.iter().map(|p| p.map(f64::from)).collect()
    }
}

/// 规格第 6 节的 f32 扫描，1027 × 1021。
fn sweep_input() -> LinearImage {
    let size = Size::new(1027, 1021);
    let specials: [f32; 9] = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        f32::MIN_POSITIVE,
        f32::from_bits(0x0000_1234), // 非规格化数
        1e6,
        -1e6,
        0.18,
    ];
    let count = size.pixels() as usize;
    let pixels = (0..count)
        .map(|i| {
            let (x, y) = ((i as u32) % size.width, (i as u32) / size.width);
            if y == 0 && (x as usize) < specials.len() {
                let v = specials[x as usize];
                return [v, v, v];
            }
            let t = i as f64 / (count - 1) as f64;
            let r = -2.0 + 4.0 * t;
            let magnitude = 10f64.powf(-7.0 + 10.0 * t);
            let g = if x % 2 == 1 { -magnitude } else { magnitude };
            let b = -1.5 + 3.0 * f64::from(lowbias32(i as u32) >> 8) / 16_777_216.0;
            [r as f32, g as f32, b as f32]
        })
        .collect();
    LinearImage { size, pixels }
}

/// 全是 1 的小图：输出就是 GPU 用的增益（第 1 级）。
fn ones() -> LinearImage {
    let size = Size::new(9, 7);
    LinearImage {
        size,
        pixels: vec![[1.0; 3]; size.pixels() as usize],
    }
}

/// 规格第 6 节的金样图输入，256 × 128。
fn golden_input() -> LinearImage {
    let size = Size::new(256, 128);
    let patches: [[f32; 3]; 8] = [
        [-0.1; 3],
        [0.0; 3],
        [1e-6; 3],
        [0.18; 3],
        [0.5; 3],
        [1.0; 3],
        [1.5; 3],
        [0.7, -0.05, 0.3],
    ];
    let mut pixels = Vec::with_capacity(size.pixels() as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let s = (1.25 * f64::from(x) / f64::from(size.width - 1)) as f32;
            pixels.push(match y / 24 {
                0 => [s, s, s],
                1 => [s, 0.0, 0.0],
                2 => [0.0, s, 0.0],
                3 => [0.0, 0.0, s],
                _ => patches[(x / 32) as usize],
            });
        }
    }
    LinearImage { size, pixels }
}

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

fn handles(gpu: &TestGpu) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

/// 直接调用正式环节，读回 RGBA。
fn run_stage(gpu: &TestGpu, image: &LinearImage, ev: f64) -> Vec<[f32; 4]> {
    let stage = ExposureStage::new(&gpu.device);
    let input = image.upload(gpu);
    let output = ExposureStage::create_output(&gpu.device, image.size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    stage.apply(handles(gpu), &mut encoder, ev, &input, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&output)
}

// ---------------------------------------------------------------------------
// 参考实现自己的检查（只跑 CPU）
// ---------------------------------------------------------------------------

#[test]
fn reference_gain_known_values() {
    assert_eq!(reference::gain(0.0), 1.0);
    assert_eq!(reference::gain(1.0), 2.0);
    assert_eq!(reference::gain(-1.0), 0.5);
    assert_eq!(reference::gain(EV_LIMIT), 1_048_576.0);
    assert_eq!(reference::gain(-EV_LIMIT), 1.0 / 1_048_576.0);
    assert!((reference::gain(0.5) - std::f64::consts::SQRT_2).abs() < 1e-15);
    // 加一档光量加倍。
    for ev in EVS {
        if ev < EV_LIMIT {
            let ratio = reference::gain(ev + 1.0) / reference::gain(ev);
            assert!((ratio - 2.0).abs() < 1e-14, "ev {ev}：{ratio}");
        }
    }
}

#[test]
fn reference_apply_keeps_sign_and_does_not_clip() {
    assert_eq!(reference::apply(2.0, [-0.25, 0.0, 1.5]), [-0.5, 0.0, 3.0]);
    assert_eq!(
        reference::apply_image(-1.0, &[[2.0, -4.0, 8.0]]),
        vec![[1.0, -2.0, 4.0]]
    );
}

// ---------------------------------------------------------------------------
// 第 1 级：增益
// ---------------------------------------------------------------------------

#[test]
fn stage1_gain_is_bit_exact() {
    let gpu = gpu_or_skip!();
    let image = ones();
    for ev in EVS {
        let expected = reference::gain(ev) as f32;
        for pixel in run_stage(gpu, &image, ev) {
            for value in &pixel[..3] {
                assert_eq!(
                    value.to_bits(),
                    expected.to_bits(),
                    "ev {ev}：{value} ≠ {expected}"
                );
            }
            assert_eq!(pixel[3], 1.0, "A 恒为 1");
        }
        eprintln!("第 1 级 ev {ev}：增益 {expected:e}，全部逐位相同");
    }
}

// ---------------------------------------------------------------------------
// 第 2 级：输出
// ---------------------------------------------------------------------------

#[test]
fn stage2_output() {
    let gpu = gpu_or_skip!();
    let image = sweep_input();
    let input = image.as_f64();
    for ev in EVS {
        let gain = reference::gain(ev);
        let expected = reference::apply_image(ev, &input);
        let actual = run_stage(gpu, &image, ev);
        let mut worst_ratio = 0.0f64;
        let mut worst_relative = 0.0f64;
        let (mut normal, mut exact) = (0usize, 0usize);
        for (index, (e, a)) in expected.iter().zip(&actual).enumerate() {
            for k in 0..3 {
                let diff = (f64::from(a[k]) - e[k]).abs();
                let bound = output_bound(gain, e[k]);
                assert!(
                    diff <= bound,
                    "ev {ev} 像素 {index} 通道 {k}：参考 {}，GPU {}，差 {diff:e}，允许 {bound:e}",
                    e[k],
                    a[k]
                );
                worst_ratio = worst_ratio.max(diff / bound);
                // 下面只是统计，只算输入、输出都是正规数的采样：相对误差有多大，
                // GPU 和“f32 增益乘 f32 输入、正确舍入”逐位相同的有多少。
                let x = image.pixels[index][k];
                if is_subnormal(x) || e[k].abs() < MIN_NORMAL {
                    continue;
                }
                normal += 1;
                worst_relative = worst_relative.max(diff / e[k].abs());
                if a[k].to_bits() == (gain as f32 * x).to_bits() {
                    exact += 1;
                }
            }
            assert_eq!(a[3], 1.0, "A 恒为 1");
        }
        eprintln!(
            "第 2 级 ev {ev}：最多用掉阈值的 {:.1}%；输入、输出都是正规数的 {normal} 个采样里，\
             最大相对误差 {worst_relative:.2e}，和 f32 模拟逐位相同 {exact}（{:.4}%）",
            worst_ratio * 100.0,
            exact as f64 / normal as f64 * 100.0
        );
    }
}

/// ev = 0 时逐位原样（非规格化数可能变成 0），A 恒为 1。
#[test]
fn zero_ev_is_identity() {
    let gpu = gpu_or_skip!();
    let image = sweep_input();
    let actual = run_stage(gpu, &image, 0.0);
    for (index, (input, output)) in image.pixels.iter().zip(&actual).enumerate() {
        for k in 0..3 {
            if is_subnormal(input[k]) {
                assert!(output[k] == input[k] || output[k] == 0.0, "像素 {index}");
            } else {
                assert_eq!(
                    output[k].to_bits(),
                    input[k].to_bits(),
                    "像素 {index} 通道 {k}"
                );
            }
        }
        assert_eq!(output[3], 1.0);
    }
}

/// 经流水线跑（增益取自编辑状态）和直接调用逐位相同。
#[test]
fn runs_as_pipeline_stage() {
    let gpu = gpu_or_skip!();
    let image = sweep_input();
    let input = image.upload(gpu);
    let mut pipeline = Pipeline::new(vec![Box::new(ExposureStage::new(&gpu.device))]).unwrap();
    for ev in [-2.75, 7.3] {
        let state = EditState {
            exposure: Exposure { ev },
        };
        let params = RenderParams {
            state: &state,
            geometry: RenderGeometry::unscaled(image.size),
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let output = pipeline
            .record(handles(gpu), &params, &mut encoder, &input)
            .clone();
        gpu.submit_and_wait(encoder);
        assert_eq!(
            gpu.read_rgba32f(&output),
            run_stage(gpu, &image, ev),
            "ev {ev}"
        );
    }
}

/// 超出范围的 ev 交到环节里就 panic（规格第 2 节）；端点本身可以。
#[test]
fn out_of_range_ev_panics() {
    super::gpu::gain_bytes(EV_LIMIT);
    super::gpu::gain_bytes(-EV_LIMIT);
    for ev in [EV_LIMIT + 0.5, -EV_LIMIT - 1e-9, f64::NAN, f64::INFINITY] {
        let result = std::panic::catch_unwind(|| super::gpu::gain_bytes(ev));
        assert!(result.is_err(), "ev {ev} 应该 panic");
    }
}

// ---------------------------------------------------------------------------
// 金样图
// ---------------------------------------------------------------------------

const GOLDEN_NAME: &str = "exposure";

/// 规格第 6 节：金样图用 ev = 1.5（增益 2√2）。
const GOLDEN_EV: f64 = 1.5;

fn to_image(size: Size, pixels: impl Iterator<Item = [f32; 3]>) -> RgbF32Image {
    RgbF32Image {
        width: size.width,
        height: size.height,
        pixels: pixels.collect(),
    }
}

fn reference_golden_image() -> RgbF32Image {
    let image = golden_input();
    let output = reference::apply_image(GOLDEN_EV, &image.as_f64());
    to_image(image.size, output.iter().map(|p| p.map(|v| v as f32)))
}

/// 金样图容差：第 2 级的阈值，加上金样图存成 f32 的舍入（u · |金样图的值|）。
fn golden_check(label: &str, actual: &RgbF32Image) {
    let image = golden_input();
    let expected = reference::apply_image(GOLDEN_EV, &image.as_f64());
    golden::assert_matches_f32(GOLDEN_NAME, label, actual, |index, channel, stored| {
        output_bound(reference::gain(GOLDEN_EV), expected[index][channel])
            + U * f64::from(stored).abs()
    });
}

#[test]
fn golden_cpu_reference() {
    golden_check("CPU 参考", &reference_golden_image());
}

#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    let image = golden_input();
    let output = run_stage(gpu, &image, GOLDEN_EV);
    golden_check(
        "GPU",
        &to_image(image.size, output.iter().map(|p| [p[0], p[1], p[2]])),
    );
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    golden::update_f32(GOLDEN_NAME, &reference_golden_image());
}
