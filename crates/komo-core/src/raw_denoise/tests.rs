//! RAW 降噪的验证：GPU 版本和 f64 参考逐级对比，再和金样图比。
//!
//! 阈值和规格（`docs/specs/raw-denoise.md`）第 5 节一致，改阈值要同时改规格并写明理由。噪声表和去马赛克
//! 是否一致、噪声估计、降噪之后误差有没有变小，在 `komo-raw` 的 `noise::tests` 里查。

use super::reference::{self, Field, LEVELS};
use super::*;
use crate::pipeline::Gpu;
use crate::testing::golden::{self, Rgb16Image};
use crate::testing::gpu::{TestGpu, gpu};

// ---------------------------------------------------------------------------
// 阈值（规格第 5 节）
// ---------------------------------------------------------------------------

/// 第 1 级：g_l（rgba16float）的最大差，每层累加这么多。值小于 2，存一次最多丢 2⁻¹⁰（Metal 是截断）。
const MAX_LEVEL_ERROR: f64 = 1e-3;
/// 第 2 级：D₁…D₃ 的平均差、99.9% 分位。硬阈值在边界上会因精度翻转，所以不要求最大差。
const MAX_CHANGE_MEAN: f64 = 3e-4;
const MAX_CHANGE_TAIL: f64 = 5e-3;
/// 第 3 级：白平衡后的线性值。
const MAX_OUTPUT_MEAN: f64 = 2e-4;
const MAX_OUTPUT_TAIL: f64 = 3e-3;
/// 噪声极小时，输出和输入的码值差。
const MAX_IDENTITY_CODES: u16 = 1;

// ---------------------------------------------------------------------------
// 测试输入
// ---------------------------------------------------------------------------

const WHITE: [f64; 3] = [0.45, 1.0, 0.62];

/// 相当于 APS-C 相机 ISO 2500 前后。
fn noise(cfa: CfaKind) -> RawNoise {
    RawNoise {
        a: 11e-4,
        b: 3e-6,
        camera_white: WHITE,
        cfa,
    }
}

struct Image {
    width: usize,
    height: usize,
    codes: Vec<[u16; 4]>,
}

fn hash(i: usize) -> f64 {
    let mut v = (i as u32).wrapping_mul(0x9e37_79b9);
    v ^= v >> 16;
    v = v.wrapping_mul(0x21f0_aaad);
    v ^= v >> 15;
    f64::from(v) / 2f64.powi(32)
}

/// 近似正态的噪声（12 个均匀随机数的和）。
fn gaussian(i: usize) -> f64 {
    (0..12).map(|j| hash(i * 12 + j)).sum::<f64>() - 6.0
}

/// 白平衡后的场景：上半是渐变和斜边，下半是条纹和一块纯黑，右边有一块过曝。
fn scene(x: f64, y: f64) -> [f64; 3] {
    if (0.1..0.3).contains(&x) && (0.6..0.9).contains(&y) {
        return [0.0; 3];
    }
    let level = if y < 0.5 {
        0.01 + 0.4 * x * x + if x + 0.4 * y > 0.7 { 0.2 } else { 0.0 }
    } else {
        0.05 + 0.04 * (90.0 * x * x + 20.0 * y).sin()
    };
    let level = if x > 0.9 && y > 0.8 { 1.4 } else { level };
    [level * (0.7 + 0.5 * y), level, level * (1.2 - 0.7 * x)]
}

/// 场景加噪声，像去马赛克那样由拜耳采样双线性插值：彩色噪声是低频的，和真的 RAW 相近。
/// 一部分像素当成高光恢复过的，分母不是 65535。
fn photo(width: usize, height: usize, noise: &RawNoise) -> Image {
    let sampled = |x: usize, y: usize, k: usize| {
        let value = scene(x as f64 / width as f64, y as f64 / height as f64)[k] * WHITE[k];
        let deviation = (noise.a * value + noise.b).sqrt();
        (value + deviation * gaussian(y * width + x)).clamp(0.0, 1.0)
    };
    let color = |x: usize, y: usize| x % 2 + y % 2;
    let codes = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let mut value = [0.0; 3];
            for (k, value) in value.iter_mut().enumerate() {
                let mut weights = 0.0;
                for dy in 0..3 {
                    for dx in 0..3 {
                        let (px, py) = (x + dx, y + dy);
                        if px < 1 || py < 1 || px > width || py > height {
                            continue;
                        }
                        let (px, py) = (px - 1, py - 1);
                        if color(px, py) == k {
                            let weight = [1.0, 2.0, 1.0][dx] * [1.0, 2.0, 1.0][dy];
                            *value += weight * sampled(px, py, k);
                            weights += weight;
                        }
                    }
                }
                if weights > 0.0 {
                    *value /= weights;
                }
            }
            let alpha: u16 = if value[1] >= 1.0 { 30_000 } else { u16::MAX };
            let code = value.map(|v| (v * f64::from(alpha)).round() as u16);
            [code[0], code[1], code[2], alpha]
        })
        .collect();
    Image {
        width,
        height,
        codes,
    }
}

impl Image {
    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width: self.width as u32,
            height: self.height as u32,
            depth_or_array_layers: 1,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-raw"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IMAGE_FORMAT,
            usage: IMAGE_USAGES | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = self
            .codes
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 8),
                rows_per_image: None,
            },
            size,
        );
        texture
    }

    fn reference(&self, noise: &RawNoise) -> reference::Trace {
        reference::trace(&self.codes, self.width, self.height, noise)
    }

    /// 码值换到白平衡后的线性值，和参考比。
    fn linear(&self, codes: &[[u16; 4]]) -> Vec<[f64; 3]> {
        codes
            .iter()
            .map(|c| std::array::from_fn(|k| f64::from(c[k]) / (f64::from(c[3]) * WHITE[k])))
            .collect()
    }
}

fn handle(gpu: &TestGpu) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

/// GPU 降噪整幅，读回码值。`strip_rows` 是最细层一条的工作组行数。
fn run(gpu: &TestGpu, image: &Image, noise: &RawNoise, strip_rows: Option<u32>) -> Vec<[u16; 4]> {
    let denoiser = RawDenoiser::new(&gpu.device);
    let texture = image.upload(gpu);
    match strip_rows {
        None => denoiser.denoise(handle(gpu), &texture, noise),
        Some(rows) => denoiser.denoise_in_strips(handle(gpu), &texture, noise, rows),
    }
    gpu.read_rgba16u(&texture)
}

/// 平均差、99.9% 分位、最大差。
fn differences(actual: &[[f64; 3]], expected: &[[f64; 3]]) -> [f64; 3] {
    assert_eq!(actual.len(), expected.len());
    let mut all: Vec<f64> = actual
        .iter()
        .zip(expected)
        .flat_map(|(a, e)| [0, 1, 2].map(|k| (a[k] - e[k]).abs()))
        .collect();
    all.sort_by(f64::total_cmp);
    [
        all.iter().sum::<f64>() / all.len() as f64,
        all[(all.len() - 1) * 999 / 1000],
        all[all.len() - 1],
    ]
}

// ---------------------------------------------------------------------------
// 参考实现自己的性质
// ---------------------------------------------------------------------------

#[test]
fn opponent_round_trip() {
    let rgb = [0.3, 0.7, 0.2];
    let back = reference::from_opponent(reference::to_opponent(rgb));
    assert!((0..3).all(|k| (back[k] - rgb[k]).abs() < 1e-15));
    // 灰没有彩色分量
    assert_eq!(reference::to_opponent([0.5; 3]), [0.5, 0.0, 0.0]);
}

/// 正交：来回不变，能量守恒（规格 3.5 靠它把系数的能量当成像素的能量）。
#[test]
fn dct_is_orthonormal() {
    let block: [f64; 64] = std::array::from_fn(gaussian);
    let coefficients = reference::dct(&block);
    let back = reference::inverse_dct(&coefficients);
    let energy = |v: &[f64; 64]| v.iter().map(|x| x * x).sum::<f64>();
    assert!((0..64).all(|i| (back[i] - block[i]).abs() < 1e-13));
    assert!((energy(&coefficients) / energy(&block) - 1.0).abs() < 1e-13);
    let mean = block.iter().sum::<f64>() / 64.0;
    assert!((coefficients[0] / 8.0 - mean).abs() < 1e-14);
    // 下标是 v · 8 + u：只随 x 变的块只有第 0 行有值
    let ramp = reference::dct(&std::array::from_fn(|i| (i % 8) as f64));
    assert!(ramp[1].abs() > 1.0 && ramp[8].abs() < 1e-13);
}

#[test]
fn pyramid_keeps_ramps() {
    let ramp = Field::from_fn(33, 21, |x, y| [x as f64, y as f64, 1.0]);
    let coarse = reference::downsample(&ramp);
    assert_eq!((coarse.width, coarse.height), (17, 11));
    let fine = reference::upsample(&coarse, 33, 21);
    for y in 4..17 {
        for x in 4..29 {
            let (p, q) = (ramp.pixels[y * 33 + x], fine.pixels[y * 33 + x]);
            assert!((0..3).all(|k| (p[k] - q[k]).abs() < 1e-12), "({x}, {y})");
        }
    }
}

#[test]
fn mirror_stays_inside() {
    assert_eq!(
        [-2, -1, 0, 4, 5, 6].map(|q| reference::mirror(q, 5)),
        [2, 1, 0, 4, 3, 2]
    );
    // 比核还小的图夹住
    assert_eq!([-4, 7].map(|q| reference::mirror(q, 2)), [0, 0]);
    assert_eq!([-4, 7].map(|q| reference::mirror(q, 1)), [0, 0]);
}

/// 噪声表横竖对称，直流以外都大于 0。
#[test]
fn noise_tables_are_symmetric() {
    for cfa in [CfaKind::Bayer, CfaKind::XTrans] {
        for power in cfa.noise_power().iter().flatten() {
            for i in 1..64 {
                assert!(power[i] > 0.0);
                assert_eq!(power[i], power[i % 8 * 8 + i / 8]);
            }
        }
    }
}

/// 规格 3.5：开方域求平均丢掉的光量补回来，平场降噪前后的平均值不变。
#[test]
fn flat_field_keeps_its_mean() {
    for level in [0.002, 0.02, 0.2] {
        let noise = noise(CfaKind::Bayer);
        let (width, height) = (192, 192);
        let codes: Vec<[u16; 4]> = (0..width * height)
            .map(|i| {
                let value = |k: usize| {
                    let c = level * WHITE[k];
                    let sigma = (noise.a * c + noise.b).sqrt();
                    // 黑电平以上留够余量，不让裁切参与
                    ((c + 0.4 * sigma * gaussian(3 * i + k)).max(0.0) * 65535.0).round() as u16
                };
                [value(0), value(1), value(2), u16::MAX]
            })
            .collect();
        let mean = |codes: &[[u16; 4]], k: usize| {
            codes.iter().map(|c| f64::from(c[k])).sum::<f64>() / codes.len() as f64
        };
        let output = reference::denoise(&codes, width, height, &noise);
        for k in 0..3 {
            let ratio = mean(&output, k) / mean(&codes, k);
            eprintln!("亮度 {level}，通道 {k}：降噪后 / 降噪前的平均值 {ratio:.4}");
            assert!((ratio - 1.0).abs() < 0.02);
        }
    }
}

// ---------------------------------------------------------------------------
// GPU 对参考
// ---------------------------------------------------------------------------

#[test]
fn gpu_matches_reference() {
    let Some(gpu) = gpu() else { return };
    for (cfa, width, height) in [(CfaKind::Bayer, 333, 261), (CfaKind::XTrans, 264, 203)] {
        let noise = noise(cfa);
        let image = photo(width, height, &noise);
        let expected = image.reference(&noise);

        let denoiser = RawDenoiser::new(&gpu.device);
        let texture = image.upload(gpu);
        let pyramid = denoiser.coarse_levels(handle(gpu), &texture, &noise);
        let read = |texture: &wgpu::Texture| -> Vec<[f64; 3]> {
            gpu.read_rgba16f(texture)
                .iter()
                .map(|p| [p[0], p[1], p[2]])
                .collect()
        };
        for level in 1..LEVELS {
            let [_, _, max] = differences(
                &read(&pyramid.levels[level - 1]),
                &expected.levels[level].pixels,
            );
            let limit = level as f64 * MAX_LEVEL_ERROR;
            eprintln!("{cfa:?} g{level}：最大差 {max:.2e}（≤ {limit:.0e}）");
            assert!(max <= limit);
        }
        for level in (1..LEVELS).rev() {
            let [mean, tail, max] = differences(
                &read(&pyramid.changes[level - 1]),
                &expected.changes[level].pixels,
            );
            eprintln!(
                "{cfa:?} D{level}：平均差 {mean:.2e}（≤ {MAX_CHANGE_MEAN:.0e}），99.9% 分位 {tail:.2e}（≤ {MAX_CHANGE_TAIL:.0e}），最大 {max:.2e}"
            );
            assert!(mean <= MAX_CHANGE_MEAN && tail <= MAX_CHANGE_TAIL);
        }

        let output = run(gpu, &image, &noise, None);
        assert_output(
            &format!("{cfa:?} 输出"),
            &image,
            &output,
            &expected.restored,
        );
        // 真的去掉了东西：和输入的差远大于和参考的差
        let [changed, ..] = differences(&image.linear(&output), &image.linear(&image.codes));
        assert!(changed > 10.0 * MAX_OUTPUT_MEAN, "改动只有 {changed:.2e}");
    }
}

fn assert_output(label: &str, image: &Image, output: &[[u16; 4]], restored: &[[f64; 3]]) {
    assert!(
        output.iter().zip(&image.codes).all(|(o, i)| o[3] == i[3]),
        "{label}：分母变了"
    );
    let expected: Vec<[f64; 3]> = restored
        .iter()
        .zip(&image.codes)
        .map(|(&x, &code)| reference::encode_code(code, x, WHITE))
        .zip(&image.codes)
        .map(|(o, i)| std::array::from_fn(|k| f64::from(o[k]) / (f64::from(i[3]) * WHITE[k])))
        .collect();
    let [mean, tail, max] = differences(&image.linear(output), &expected);
    eprintln!(
        "{label}：平均差 {mean:.2e}（≤ {MAX_OUTPUT_MEAN:.0e}），99.9% 分位 {tail:.2e}（≤ {MAX_OUTPUT_TAIL:.0e}），最大 {max:.2e}"
    );
    assert!(
        mean <= MAX_OUTPUT_MEAN && tail <= MAX_OUTPUT_TAIL,
        "{label}"
    );
}

/// 比块、比核还小的图也照公式来，不越界。
#[test]
fn gpu_handles_tiny_images() {
    let Some(gpu) = gpu() else { return };
    let noise = noise(CfaKind::Bayer);
    for (width, height) in [(1, 1), (2, 9), (7, 3), (9, 8)] {
        let image = photo(width, height, &noise);
        let output = run(gpu, &image, &noise, None);
        let expected = reference::denoise(&image.codes, width, height, &noise);
        let max = differences(&image.linear(&output), &image.linear(&expected))[2];
        assert!(max <= MAX_OUTPUT_TAIL, "{width}×{height}：最大差 {max:.2e}");
    }
}

/// 最细层分条不影响结果，逐位相同。高度挑最后一条只剩 1–7 行、镜像要往回读上一条的情况。
#[test]
fn strips_are_bit_identical() {
    let Some(gpu) = gpu() else { return };
    let noise = noise(CfaKind::Bayer);
    for height in 48..=56 {
        let image = photo(61, height, &noise);
        let whole = run(gpu, &image, &noise, Some(64));
        for rows in [1, 2, 3] {
            let strips = run(gpu, &image, &noise, Some(rows));
            assert!(whole == strips, "高 {height}，每条 {rows} 行工作组");
        }
    }
}

/// 噪声极小时什么都不去掉：输出等于输入。
#[test]
fn negligible_noise_changes_nothing() {
    let Some(gpu) = gpu() else { return };
    let image = photo(200, 120, &noise(CfaKind::Bayer));
    let tiny = RawNoise {
        a: 1e-13,
        b: 1e-15,
        ..noise(CfaKind::Bayer)
    };
    let output = run(gpu, &image, &tiny, None);
    let max = output
        .iter()
        .zip(&image.codes)
        .flat_map(|(o, i)| [0, 1, 2].map(|k| o[k].abs_diff(i[k])))
        .max()
        .unwrap();
    eprintln!("噪声极小：输出和输入最大差 {max} 个码值（≤ {MAX_IDENTITY_CODES}）");
    assert!(max <= MAX_IDENTITY_CODES);
}

/// 纯黑不会变成亮点：整幅黑、黑里只有一个白点、b 取 14 位相机的量化下限。
#[test]
fn black_stays_black() {
    let Some(gpu) = gpu() else { return };
    let quiet = RawNoise {
        a: 0.0,
        b: 1.0 / (12.0 * 16383f64.powi(2)),
        ..noise(CfaKind::Bayer)
    };
    for noise in [noise(CfaKind::Bayer), quiet] {
        for spark in [false, true] {
            let (width, height) = (96, 80);
            let mut codes = vec![[0, 0, 0, u16::MAX]; width * height];
            if spark {
                codes[40 * width + 48] = [u16::MAX; 4];
            }
            let image = Image {
                width,
                height,
                codes,
            };
            let output = run(gpu, &image, &noise, None);
            let brightest = output
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    !spark || (i % width).abs_diff(48) > 1 || (i / width).abs_diff(40) > 1
                })
                .flat_map(|(_, c)| [c[0], c[1], c[2]])
                .max()
                .unwrap();
            eprintln!("a = {:.1e}，白点 {spark}：黑处最大 {brightest}", noise.a);
            assert!(brightest <= 655, "黑处出现 {brightest}");
        }
    }
}

// ---------------------------------------------------------------------------
// 金样图（规格第 5 节）
// ---------------------------------------------------------------------------

const GOLDEN: &str = "raw_denoise";

fn golden_input() -> (Image, RawNoise) {
    let noise = noise(CfaKind::Bayer);
    (photo(160, 112, &noise), noise)
}

fn to_golden(image: &Image, codes: &[[u16; 4]]) -> Rgb16Image {
    Rgb16Image {
        width: image.width as u32,
        height: image.height as u32,
        pixels: codes.iter().map(|c| [c[0], c[1], c[2]]).collect(),
    }
}

/// 金样图按分母换成白平衡后的线性值，用和逐级对比相同的阈值比。
fn assert_golden(label: &str, image: &Image, codes: &[[u16; 4]]) {
    let expected = golden::read_tiff_u16(&golden::golden_tiff_path(GOLDEN))
        .expect("读不了金样图；第一次生成请运行 cargo update-golden");
    let expected: Vec<[u16; 4]> = expected
        .pixels
        .iter()
        .zip(&image.codes)
        .map(|(p, i)| [p[0], p[1], p[2], i[3]])
        .collect();
    let [mean, tail, max] = differences(&image.linear(codes), &image.linear(&expected));
    eprintln!(
        "金样图 {GOLDEN} / {label}：平均差 {mean:.2e}，99.9% 分位 {tail:.2e}，最大 {max:.2e}"
    );
    assert!(mean <= MAX_OUTPUT_MEAN && tail <= MAX_OUTPUT_TAIL);
}

#[test]
fn golden_cpu_reference() {
    let (image, noise) = golden_input();
    let output = reference::denoise(&image.codes, image.width, image.height, &noise);
    assert_golden("CPU", &image, &output);
}

#[test]
fn golden_gpu() {
    let Some(gpu) = gpu() else { return };
    let (image, noise) = golden_input();
    assert_golden("GPU", &image, &run(gpu, &image, &noise, None));
}

#[test]
#[ignore = "重写金样图，只在有意改变输出时运行（cargo update-golden）"]
fn update_golden() {
    let (image, noise) = golden_input();
    let output = reference::denoise(&image.codes, image.width, image.height, &noise);
    golden::update_u16(GOLDEN, &to_golden(&image, &output));
}
