//! 噪声估计的测试，和引擎噪声表的标定（`docs/specs/raw-denoise.md` 第 4 节、第 3.4 节）。
//!
//! 噪声表说的是“这个 crate 的去马赛克把白噪声变成了什么频谱”，引擎不能依赖这个 crate，所以标定放在这里：
//! [`noise_table_matches_demosaic`] 每次重算一遍，和引擎里的表比。改了去马赛克之后运行
//!
//! ```sh
//! cargo test -p komo-raw --release update_noise_table -- --ignored --nocapture
//! cargo fmt -p komo-core && cargo update-golden
//! ```

use std::fmt::Write as _;
use std::path::Path;

use komo_core::raw_denoise::reference::{
    self as denoise, Field, LEVELS, NoisePower, downsample, encode_sqrt, noise_density,
    sqrt_variance, to_opponent, upsample,
};

use super::*;
use crate::demosaic::{self, Cfa, xtrans::CANONICAL_XTRANS};
use crate::tags::Mosaic;

const BAYER: CfaPattern = CfaPattern::Bayer([[0, 1], [1, 2]]);
const X_TRANS: CfaPattern = CfaPattern::XTrans(CANONICAL_XTRANS);

/// 标定用的平场：白平衡后的亮度、相机白、噪声参数。表和它们无关（开方域里噪声功率已经除掉），取中间调。
const FLAT: f64 = 0.05;
const WHITE: [f64; 3] = [0.5, 1.0, 0.6];
const SLOPE: f64 = 11e-4;
const FLOOR: f64 = 3e-6;
/// 边长 1020（2 和 6 的公倍数）的平场做 24 张，最粗层的独立块才够多。
const TILE: usize = 1020;
const TILES: u32 = 24;

/// 规格第 5 节：表和现场标定，每格的差。
const MAX_TABLE_ERROR: f64 = 0.03;
/// 规格第 5 节：半幅是纹理时估出的 σ 和真值的相对差。全图的 10% 分位落在平坦那半的 20% 分位上，本来就会高约
/// 9%，再加统计误差；离有害的“估高到 2 倍”还远。
const MAX_SIGMA_ERROR: f64 = 0.15;

fn pattern(kind: CfaKind) -> CfaPattern {
    match kind {
        CfaKind::Bayer => BAYER,
        CfaKind::XTrans => X_TRANS,
    }
}

/// 可重复的均匀随机数（splitmix64），[0, 1)。
struct Random(u64);

impl Random {
    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn gaussian(&mut self) -> f64 {
        let (u, v) = (self.uniform().max(1e-300), self.uniform());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

/// 把白平衡后的场景排成 CFA，加上 σ² = a · c + b 的高斯噪声。
fn noisy_mosaic(
    [width, height]: [usize; 2],
    kind: CfaKind,
    [a, b]: [f64; 2],
    seed: u64,
    scene: impl Fn(usize, usize) -> [f64; 3],
) -> Planes {
    let cfa = Cfa::new(pattern(kind), [0, 0]);
    let mut random = Random(seed);
    let data = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let k = cfa.color(y, x);
            let c = scene(x, y)[k] * WHITE[k];
            (c + (a * c + b).sqrt() * random.gaussian()).min(1.0) as f32
        })
        .collect();
    Planes {
        width,
        height,
        planes: 1,
        data,
    }
}

/// 去马赛克，再换到降噪用的开方域（规格 3.1）。
fn demosaic_to_field(mosaic: Planes, kind: CfaKind) -> Field {
    let image = demosaic::demosaic(mosaic, pattern(kind), [0, 0], WHITE.map(|w| w as f32)).unwrap();
    Field::from_fn(image.width, image.height, |x, y| {
        to_opponent(std::array::from_fn(|k| {
            encode_sqrt((f64::from(image.get(x, y, k)) / WHITE[k]).max(0.0))
        }))
    })
}

/// 规格 3.4 的标定：每层收缩时，输入里剩下的噪声在各频率上的功率，除以 N。
///
/// 收缩第 l 层时，比它粗的层已经降过噪：输入 g_l + ↑(D_{l+1}) 里的低频噪声换成了（平场上的）干净值，
/// 剩下 g_l − ↑(g_{l+1} − 均值)。
fn calibrate(kind: CfaKind, first_seed: u64) -> [[[f64; 64]; 3]; LEVELS] {
    let parameters = RawNoise {
        a: SLOPE,
        b: FLOOR,
        camera_white: WHITE,
        cfa: kind,
    };
    let density = noise_density(kind, sqrt_variance(&parameters, [encode_sqrt(FLAT); 3]));
    let tiles: Vec<[[[f64; 64]; 3]; LEVELS]> = (0..TILES)
        .into_par_iter()
        .map(|tile| {
            let mosaic = noisy_mosaic(
                [TILE, TILE],
                kind,
                [SLOPE, FLOOR],
                (first_seed + u64::from(tile)) << 32,
                |_, _| [FLAT; 3],
            );
            let mut levels = vec![demosaic_to_field(mosaic, kind)];
            for l in 1..LEVELS {
                levels.push(downsample(&levels[l - 1]));
            }
            std::array::from_fn(|l| level_power(&levels, l))
        })
        .collect();
    std::array::from_fn(|l| {
        std::array::from_fn(|k| {
            let mean =
                |i: usize| tiles.iter().map(|tile| tile[l][k][i]).sum::<f64>() / tiles.len() as f64;
            // 横竖对称：照片转向不影响。直流一格不用，填 0。
            std::array::from_fn(|i| match i {
                0 => 0.0,
                _ => 0.5 * (mean(i) + mean(i % 8 * 8 + i / 8)) / density[k],
            })
        })
    })
}

fn level_power(levels: &[Field], l: usize) -> [[f64; 64]; 3] {
    let mut residual = levels[l].clone();
    if let Some(coarser) = levels.get(l + 1) {
        let count = coarser.pixels.len() as f64;
        let mean: [f64; 3] =
            [0, 1, 2].map(|k| coarser.pixels.iter().map(|p| p[k]).sum::<f64>() / count);
        let low = upsample(coarser, residual.width, residual.height);
        for (p, q) in residual.pixels.iter_mut().zip(&low.pixels) {
            for k in 0..3 {
                p[k] -= q[k] - mean[k];
            }
        }
    }
    // 避开图边（镜像的地方噪声相关）；粗层像素少，块排得密一些
    let margin = 32 >> l;
    let margin = margin.max(8);
    let step = [8, 4, 4, 2][l];
    let mut power = [[0.0; 64]; 3];
    let mut count = 0.0;
    for top in (margin..residual.height - margin - 8).step_by(step) {
        for left in (margin..residual.width - margin - 8).step_by(step) {
            for (k, power) in power.iter_mut().enumerate() {
                let block: [f64; 64] = std::array::from_fn(|i| {
                    residual.pixels[(top + i / 8) * residual.width + left + i % 8][k]
                });
                let mean = block.iter().sum::<f64>() / 64.0;
                for (sum, c) in power.iter_mut().zip(denoise::dct(&block.map(|v| v - mean))) {
                    *sum += c * c;
                }
            }
            count += 1.0;
        }
    }
    power.map(|p| p.map(|v| v / count))
}

/// 两张表每格之差（相对值）的最大值，不含不用的直流。
fn max_difference(actual: &[[[f64; 64]; 3]; LEVELS], expected: &[[[f64; 64]; 3]; LEVELS]) -> f64 {
    let flatten = |table: &[[[f64; 64]; 3]; LEVELS]| -> Vec<f64> {
        table
            .iter()
            .flatten()
            .flat_map(|power| power[1..].iter().copied())
            .collect()
    };
    flatten(actual)
        .iter()
        .zip(flatten(expected))
        .map(|(a, e)| (a / e - 1.0).abs())
        .fold(0.0, f64::max)
}

fn to_f64(table: &NoisePower) -> [[[f64; 64]; 3]; LEVELS] {
    table.map(|level| level.map(|power| power.map(f64::from)))
}

/// 规格第 5 节：引擎里的噪声表和现在这份去马赛克一致。不一致就是改了去马赛克没有重新标定。
#[test]
fn noise_table_matches_demosaic() {
    for kind in [CfaKind::Bayer, CfaKind::XTrans] {
        let error = max_difference(&to_f64(kind.noise_power()), &calibrate(kind, 0));
        eprintln!(
            "{kind:?} 噪声表和现场标定：每格最大差 {:.4}%",
            error * 100.0
        );
        assert!(
            error <= MAX_TABLE_ERROR,
            "{kind:?} 的噪声表和去马赛克对不上（差 {:.1}%）：运行 update_noise_table 重新标定",
            error * 100.0
        );
    }
}

/// 估计噪声只看黑白电平，其余的填什么都行。
fn layout(black: f64, white: f64) -> Layout {
    Layout {
        width: 0,
        height: 0,
        samples: 1,
        bits: 16,
        compression: 1,
        mosaic: Mosaic::Cfa(BAYER),
        active: [0; 4],
        linearization: None,
        black_repeat: [1, 1],
        black: vec![black],
        black_delta_h: None,
        black_delta_v: None,
        white: vec![white],
        crop_origin: [0.0; 2],
        crop_size: [0.0; 2],
        opcode_lists: [None, None, None],
    }
}

/// 上半是渐变，下半同样的渐变乘上细密的纹理。
fn half_textured(size: [usize; 2]) -> impl Fn(usize, usize) -> [f64; 3] {
    move |x, y| {
        let ramp = 0.004 + 0.7 * (x as f64 / size[0] as f64).powi(2);
        let texture = if y * 2 < size[1] {
            1.0
        } else {
            1.0 + 0.3 * (x as f64 * 0.9).sin() * (y as f64 * 0.7).cos()
        };
        [ramp * texture; 3]
    }
}

/// 规格第 4 节：半幅是纹理，估出的 σ 仍和真值对得上。低感、高感和极高感各一组。
#[test]
fn estimate_recovers_known_noise() {
    let size = [1536, 1024];
    for kind in [CfaKind::Bayer, CfaKind::XTrans] {
        for (seed, truth) in [[2e-5, 4e-8], [1.1e-3, 3e-6], [9e-3, 2e-4]]
            .into_iter()
            .enumerate()
        {
            let mosaic = noisy_mosaic(size, kind, truth, seed as u64, half_textured(size));
            let noise = measure(&mosaic, pattern(kind), &layout(512.0, 16383.0), Some(WHITE))
                .expect("应能估出噪声");
            let sigma = |[a, b]: [f64; 2], c: f64| (a * c + b).sqrt();
            let error = [0.01, 0.03, 0.1, 0.3, 0.6]
                .map(|c| (sigma([noise.a, noise.b], c) / sigma(truth, c) - 1.0).abs())
                .into_iter()
                .fold(0.0, f64::max);
            eprintln!(
                "{kind:?} a = {:.1e}、b = {:.1e}：估出 {:.2e}、{:.2e}，σ 最大差 {:.1}%",
                truth[0],
                truth[1],
                noise.a,
                noise.b,
                error * 100.0
            );
            assert!(error <= MAX_SIGMA_ERROR, "σ 差 {:.1}%", error * 100.0);
            assert_eq!((noise.camera_white, noise.cfa), (WHITE, kind));
        }
    }
}

/// 规格第 4 节：估不出来就不降噪；b 不低于量化噪声。
#[test]
fn estimate_edge_cases() {
    let size = [512, 512];
    let flat = |value: f32| Planes {
        width: size[0],
        height: size[1],
        planes: 1,
        data: vec![value; size[0] * size[1]],
    };
    let bits12 = layout(0.0, 4095.0);
    assert!(
        measure(&flat(1.0), BAYER, &bits12, Some(WHITE)).is_none(),
        "全部过曝"
    );
    assert!(
        measure(&flat(0.0), BAYER, &bits12, Some(WHITE)).is_none(),
        "全黑"
    );
    let noisy = || noisy_mosaic(size, CfaKind::Bayer, [1e-3, 0.0], 7, |_, _| [0.2; 3]);
    assert!(
        measure(&noisy(), BAYER, &bits12, None).is_none(),
        "没有相机白"
    );
    let noise = measure(&noisy(), BAYER, &bits12, Some(WHITE)).unwrap();
    assert!(noise.b >= 1.0 / (12.0 * 4095.0 * 4095.0));
}

/// 整条链路：加了噪声的 CFA 经真的去马赛克、再经引擎的 f64 参考降噪，要比不降噪更接近干净的那张。
#[test]
fn denoising_brings_the_photo_closer_to_clean() {
    let size = [384, 384];
    let truth = [1.1e-3, 3e-6];
    for kind in [CfaKind::Bayer, CfaKind::XTrans] {
        let codes = |noise: [f64; 2]| -> Vec<[u16; 4]> {
            let mosaic = noisy_mosaic(size, kind, noise, 11, half_textured(size));
            let image =
                demosaic::demosaic(mosaic, pattern(kind), [0, 0], WHITE.map(|w| w as f32)).unwrap();
            crate::develop::crop_quantize(&image, 0, size[0], 0..size[1])
                .as_chunks::<8>()
                .0
                .iter()
                .map(|p| [0, 1, 2, 3].map(|k| u16::from_ne_bytes([p[2 * k], p[2 * k + 1]])))
                .collect()
        };
        let (clean, noisy) = (codes([0.0, 0.0]), codes(truth));
        let parameters = RawNoise {
            a: truth[0],
            b: truth[1],
            camera_white: WHITE,
            cfa: kind,
        };
        let denoised = denoise::denoise(&noisy, size[0], size[1], &parameters);
        let field = |codes: &[[u16; 4]]| denoise::decode(codes, size[0], size[1], WHITE);
        let reference = field(&clean);
        // 上半平坦、下半有纹理，分开算均方根误差
        let error = |codes: &[[u16; 4]]| -> [[f64; 3]; 2] {
            let field = field(codes);
            let half = field.pixels.len() / 2;
            [0..half, half..2 * half].map(|range| {
                [0, 1, 2].map(|k| {
                    let sum: f64 = range
                        .clone()
                        .map(|i| (field.pixels[i][k] - reference.pixels[i][k]).powi(2))
                        .sum();
                    (sum / half as f64).sqrt()
                })
            })
        };
        let (before, after) = (error(&noisy), error(&denoised));
        for (half, name) in ["平坦", "纹理"].into_iter().enumerate() {
            let [luma, co, cg] = [0, 1, 2].map(|k| after[half][k] / before[half][k]);
            eprintln!("{kind:?} {name}：误差降到原来的 Y {luma:.3}、Co {co:.3}、Cg {cg:.3}");
            let limits = [[0.6, 0.2], [0.8, 0.6]][half];
            assert!(luma <= limits[0], "{kind:?} {name}：亮度噪声没去够");
            assert!(co.max(cg) <= limits[1], "{kind:?} {name}：彩噪没去够");
        }
    }
}

/// 重写引擎里的噪声表，并用另一组随机数估计标定自己的误差。
#[test]
#[ignore = "重写 komo-core 的噪声表"]
fn update_noise_table() {
    let mut source = String::from(
        "//! RAW 降噪的噪声表 R²（规格 3.4）：`[层][Y、Co、Cg][v · 8 + u]`，直流一格不用。\n\
         //!\n\
         //! 由 `komo-raw` 的测试 `update_noise_table` 用它自己的去马赛克标定、生成，不手改。\n\n\
         use super::reference::NoisePower;\n",
    );
    for (kind, name) in [
        (CfaKind::Bayer, "NOISE_POWER_BAYER"),
        (CfaKind::XTrans, "NOISE_POWER_XTRANS"),
    ] {
        let table = calibrate(kind, 0);
        let again = calibrate(kind, 1 << 20);
        eprintln!(
            "{kind:?}：换一组随机数，每格最大差 {:.2}%；和旧表最大差 {:.2}%",
            max_difference(&again, &table) * 100.0,
            max_difference(&to_f64(kind.noise_power()), &table) * 100.0
        );
        for l in 0..LEVELS {
            let total = |t: &[[[f64; 64]; 3]; LEVELS]| {
                [0, 1, 2].map(|k| t[l][k][1..].iter().sum::<f64>() / 64.0)
            };
            eprintln!("  第 {l} 层总功率 / N（Y、Co、Cg）：{:.3?}", total(&table));
        }
        writeln!(source, "\npub static {name}: NoisePower = [").unwrap();
        for level in &table {
            source.push('[');
            for power in level {
                source.push('[');
                for &value in power {
                    // 4 位有效数字，写成 f32 的最短写法
                    let rounded: f32 = format!("{value:.3e}").parse().unwrap();
                    write!(source, "{rounded:e},").unwrap();
                }
                source.push_str("],");
            }
            source.push_str("],");
        }
        source.push_str("];\n");
    }
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../komo-core/src/raw_denoise/noise_table.rs");
    std::fs::write(&path, source).unwrap();
    eprintln!("已写入 {}，请运行 cargo fmt -p komo-core", path.display());
}
