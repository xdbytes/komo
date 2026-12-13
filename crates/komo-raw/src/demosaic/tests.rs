//! 去马赛克的测试（`docs/specs/demosaic.md` 第 6 节）：快的版本对照照公式直写的 f64 版本；常数、线性的场精确；
//! 量到的采样不变；各种 CFA 相位、小图、分带都一样。

use super::*;
use crate::planes::Planes;

const WHITE: [f32; 3] = [0.45, 1.0, 0.6];
const RGGB: [[u8; 2]; 2] = [[0, 1], [1, 2]];
const PATTERNS: [[[u8; 2]; 2]; 4] = [RGGB, [[1, 0], [2, 1]], [[1, 2], [0, 1]], [[2, 1], [1, 0]]];

/// 快的版本（f32）对 f64 直写版本的最大差（白平衡后的单位）。
const MAX_REFERENCE_ERROR: f64 = 1e-5;

fn hash(i: u32) -> f32 {
    let mut v = i.wrapping_mul(0x9e37_79b9);
    v ^= v >> 16;
    v = v.wrapping_mul(0x21f0_aaad);
    v ^= v >> 15;
    (v >> 8) as f32 / (1u32 << 24) as f32
}

/// 一幅 RGB 场景：斜边、条纹、渐变、噪声，相机值（没有白平衡）。
fn scene(width: usize, height: usize) -> Vec<[f32; 3]> {
    (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            let stripes = 0.5 + 0.5 * (0.9 * x + 0.35 * y).sin();
            let edge = if x + 0.3 * y > 0.6 * width as f32 {
                1.0
            } else {
                0.0
            };
            let level = 0.02 + 0.5 * stripes * edge + 0.25 * y / height as f32;
            let noise = 0.01 * (hash(i as u32) - 0.5);
            std::array::from_fn(|k| {
                let tint = [1.0 + 0.6 * edge, 1.0, 1.0 - 0.5 * edge][k];
                // 有一点低于黑电平的噪声。
                (level * tint + noise - 0.015 * (1.0 - edge) * f32::from(u8::from(y < 4.0)))
                    * WHITE[k]
            })
        })
        .collect()
}

fn mosaic(rgb: &[[f32; 3]], width: usize, cfa: Cfa) -> Planes {
    Planes {
        width,
        height: rgb.len() / width,
        planes: 1,
        data: rgb
            .iter()
            .enumerate()
            .map(|(i, p)| p[cfa.color(i / width, i % width)])
            .collect(),
    }
}

/// 规格的 f64 直写版本：整幅图、逐像素、图外镜像。
fn reference(image: &Planes, cfa: Cfa, white: [f32; 3]) -> Vec<[f64; 3]> {
    let (w, h) = (image.width, image.height);
    let a = f64::from(OFFSET);
    let root = a.sqrt();
    let forward = |y: f64| {
        if y >= 0.0 {
            (y + a).sqrt()
        } else {
            root + y / (2.0 * root)
        }
    };
    let inverse = |z: f64| {
        if z >= root {
            z * z - a
        } else {
            2.0 * root * (z - root)
        }
    };
    let index = |y: isize, x: isize| mirror(y, h) * w + mirror(x, w);
    let color = |y: isize, x: isize| cfa.color(mirror(y, h), mirror(x, w));
    let t: Vec<f64> = (0..w * h)
        .map(|i| {
            let k = cfa.color(i / w, i % w);
            forward(f64::from(image.data[i]) / f64::from(white[k]))
        })
        .collect();
    let at = |plane: &[f64], y: isize, x: isize| plane[index(y, x)];
    // 规格 2：Δ 的观测。
    let difference = |y: isize, x: isize, [dy, dx]: [isize; 2]| {
        let c = at(&t, y, x);
        let estimate = 0.5 * (at(&t, y - dy, x - dx) + at(&t, y + dy, x + dx))
            + 0.25 * (2.0 * c - at(&t, y - 2 * dy, x - 2 * dx) - at(&t, y + 2 * dy, x + 2 * dx));
        if color(y, x) == 1 {
            c - estimate
        } else {
            estimate - c
        }
    };
    // 规格 3：一个方向的 LMMSE。
    let weights = super::lowpass().map(f64::from);
    let lmmse = |y: isize, x: isize, d: [isize; 2]| {
        let l = L as isize;
        let observe = |k: isize| difference(y + k * d[0], x + k * d[1], d);
        let smooth = |k: isize| -> f64 {
            (-l..=l)
                .map(|j| weights[(j + l) as usize] * observe(k + j))
                .sum()
        };
        let s: Vec<f64> = (-l..=l).map(smooth).collect();
        let n = s.len() as f64;
        let mean = s.iter().sum::<f64>() / n;
        let var_x = s.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
        let var_n = (-l..=l)
            .map(|k| (s[(k + l) as usize] - observe(k)).powi(2))
            .sum::<f64>()
            / n;
        let total = var_x + var_n + f64::from(TINY);
        (
            mean + var_x / total * (observe(0) - mean),
            var_x * var_n / total,
        )
    };
    let g: Vec<f64> = (0..w * h)
        .map(|i| {
            let (y, x) = ((i / w) as isize, (i % w) as isize);
            if color(y, x) == 1 {
                return t[i];
            }
            let (xh, eh) = lmmse(y, x, [0, 1]);
            let (xv, ev) = lmmse(y, x, [1, 0]);
            let tiny = f64::from(TINY);
            t[i] + (xh * (ev + tiny) + xv * (eh + tiny)) / (eh + ev + 2.0 * tiny)
        })
        .collect();
    // 规格 4：红、蓝。
    let r = GUIDE as isize;
    let chroma = |k: usize| -> Vec<f64> {
        let window = |y: isize, x: isize| {
            (y - r..=y + r).flat_map(move |j| (x - r..=x + r).map(move |i| (j, i)))
        };
        let coefficients = |y: isize, x: isize| {
            let samples: Vec<(f64, f64)> = window(y, x)
                .filter(|&(j, i)| color(j, i) == k)
                .map(|(j, i)| (at(&g, j, i), at(&t, j, i) - at(&g, j, i)))
                .collect();
            let n = samples.len() as f64;
            let mean_g = samples.iter().map(|s| s.0).sum::<f64>() / n;
            let mean_p = samples.iter().map(|s| s.1).sum::<f64>() / n;
            let covariance = samples.iter().map(|s| s.0 * s.1).sum::<f64>() / n - mean_g * mean_p;
            let variance = samples.iter().map(|s| s.0 * s.0).sum::<f64>() / n - mean_g * mean_g;
            let a = covariance / (variance.max(0.0) + f64::from(GUIDE_EPSILON));
            (a, mean_p - a * mean_g)
        };
        let ab: Vec<(f64, f64)> = (0..w * h)
            .map(|i| coefficients((i / w) as isize, (i % w) as isize))
            .collect();
        let tentative: Vec<f64> = (0..w * h)
            .map(|i| {
                let (y, x) = ((i / w) as isize, (i % w) as isize);
                let (mut a, mut b) = (0.0, 0.0);
                for (j, i) in window(y, x) {
                    let (aa, bb) = ab[index(j, i)];
                    a += aa / 25.0;
                    b += bb / 25.0;
                }
                g[i] + a * g[i] + b
            })
            .collect();
        (0..w * h)
            .map(|i| {
                let (y, x) = ((i / w) as isize, (i % w) as isize);
                let mut sum = 0.0;
                for dy in -1..=1isize {
                    for dx in -1..=1isize {
                        if color(y + dy, x + dx) == k {
                            let weight = ((2 - dy.abs()) * (2 - dx.abs())) as f64;
                            let j = index(y + dy, x + dx);
                            sum += weight * (t[j] - tentative[j]);
                        }
                    }
                }
                tentative[i] + 0.25 * sum
            })
            .collect()
    };
    let (red, blue) = (chroma(0), chroma(2));
    (0..w * h)
        .map(|i| {
            let mut p: [f64; 3] = [red[i], g[i], blue[i]].map(inverse);
            for k in 0..3 {
                p[k] *= f64::from(white[k]);
            }
            p[cfa.color(i / w, i % w)] = f64::from(image.data[i]);
            p
        })
        .collect()
}

/// 快的版本和照公式直写的 f64 版本一致：四种 CFA 相位、TrimBounds 移过的相位、宽高都是奇数、跨好几带。
#[test]
fn matches_reference() {
    for (index, pattern) in PATTERNS.into_iter().enumerate() {
        let trim = [index % 2, index / 2];
        let (width, height) = ([47, 40, 33, 64][index], [35, 70, 133, 33][index]);
        let cfa = Cfa::new(CfaPattern::Bayer(pattern), trim);
        let image = mosaic(&scene(width, height), width, cfa);
        let expected = reference(&image, cfa, WHITE);
        let actual = demosaic(image, CfaPattern::Bayer(pattern), trim, WHITE).unwrap();
        let mut worst = 0.0f64;
        for (i, p) in expected.iter().enumerate() {
            for k in 0..3 {
                let e = (f64::from(actual.data[i * 3 + k]) - p[k]).abs() / f64::from(WHITE[k]);
                worst = worst.max(e);
            }
        }
        eprintln!(
            "去马赛克 {width}×{height} {pattern:?}：对 f64 直写版本最大差 {worst:.2e}（阈值 {MAX_REFERENCE_ERROR:.0e}）"
        );
        assert!(worst <= MAX_REFERENCE_ERROR);
    }
}

/// 量到的采样原样保留，逐位相同。
#[test]
fn measured_samples_are_kept() {
    let (width, height) = (77, 150);
    for pattern in PATTERNS {
        let cfa = Cfa::new(CfaPattern::Bayer(pattern), [0, 0]);
        let image = mosaic(&scene(width, height), width, cfa);
        let source = image.data.clone();
        let out = demosaic(image, CfaPattern::Bayer(pattern), [0, 0], WHITE).unwrap();
        for (i, &v) in source.iter().enumerate() {
            let k = cfa.color(i / width, i % width);
            assert_eq!(out.data[i * 3 + k].to_bits(), v.to_bits());
        }
    }
}

/// 分带并行的结果和带的划分无关：同一块内容放在图的不同行上（错开一带的一半），中间部分逐位相同。
#[test]
fn bands_do_not_change_the_result() {
    let (width, height) = (60, 260);
    let full = scene(width, height);
    let cfa = Cfa::new(CfaPattern::Bayer(RGGB), [0, 0]);
    let whole = demosaic(
        mosaic(&full, width, cfa),
        CfaPattern::Bayer(RGGB),
        [0, 0],
        WHITE,
    )
    .unwrap();
    let skip = 34;
    let part = demosaic(
        mosaic(&full[skip * width..], width, cfa),
        CfaPattern::Bayer(RGGB),
        [0, 0],
        WHITE,
    )
    .unwrap();
    for y in skip + 20..height - 20 {
        let a = &whole.data[y * width * 3..(y + 1) * width * 3];
        let b = &part.data[(y - skip) * width * 3..(y - skip + 1) * width * 3];
        assert!(a == b, "第 {y} 行");
    }
}

/// 常数的场（任何颜色）、白平衡后三个通道成比例的渐变都精确；最小的图能算，更小的报错。
#[test]
fn constants_are_exact_and_small_images_work() {
    for (width, height) in [(8, 8), (8, 9), (9, 8), (11, 200)] {
        for color in [
            [0.2, 0.4, 0.3],
            [0.45, 1.0, 0.6],
            [0.4, 0.01, 0.02],
            [0.0; 3],
        ] {
            let rgb = vec![color; width * height];
            let out = demosaic(
                mosaic(&rgb, width, Cfa::new(CfaPattern::Bayer(RGGB), [0, 0])),
                CfaPattern::Bayer(RGGB),
                [0, 0],
                WHITE,
            )
            .unwrap();
            for p in out.data.as_chunks::<3>().0 {
                for k in 0..3 {
                    assert!((p[k] - color[k]).abs() < 3e-6, "{color:?} → {p:?}");
                }
            }
        }
    }
    let tiny = mosaic(
        &vec![[0.1; 3]; 7 * 8],
        7,
        Cfa::new(CfaPattern::Bayer(RGGB), [0, 0]),
    );
    assert!(demosaic(tiny, CfaPattern::Bayer(RGGB), [0, 0], WHITE).is_err());
}

/// 平方根域的变换互逆，0 处连续、斜率连续。
#[test]
fn transform_round_trips() {
    for i in -2000..6000 {
        let y = i as f32 * 1e-3;
        assert!(
            (inverse(forward(y)) - y).abs() <= 2e-6 * (1.0 + y.abs()),
            "{y}"
        );
    }
    let h = 1e-3;
    let slope = (forward(h) - forward(-h)) / (2.0 * h);
    assert!((slope - 0.5 / OFFSET.sqrt()).abs() < 0.3);
}

/// 合成图（镜头模糊、没有噪声）上的最大误差和平均误差（白平衡后的单位）：中性的斜边几乎精确，饱和的斜边
/// 不比换算法以前（PPG：最大 0.21、平均 2 × 10⁻⁴）差太多。
#[test]
fn slanted_edges() {
    const SIZE: usize = 160;
    const SS: usize = 6;
    // 名字、暗侧、亮侧、角度、最大误差和平均误差的阈值。
    type Edge = (&'static str, [f32; 3], [f32; 3], f32, f64, f64);
    let edges: [Edge; 6] = [
        ("中性 5°", [0.05; 3], [0.8; 3], 5.0, 0.03, 1e-4),
        ("中性 30°", [0.05; 3], [0.8; 3], 30.0, 0.02, 1e-4),
        ("红/白 5°", [0.8, 0.06, 0.05], [0.85; 3], 5.0, 0.08, 4e-4),
        ("红/白 30°", [0.8, 0.06, 0.05], [0.85; 3], 30.0, 0.2, 1.2e-3),
        (
            "红/绿 5°",
            [0.7, 0.08, 0.06],
            [0.08, 0.6, 0.1],
            5.0,
            0.15,
            6e-4,
        ),
        (
            "蓝/黄 30°",
            [0.06, 0.1, 0.8],
            [0.8, 0.7, 0.08],
            30.0,
            0.3,
            2e-3,
        ),
    ];
    let mut failed = false;
    for (name, dark, bright, degrees, max_limit, mean_limit) in edges {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let coverage: Vec<f32> = (0..SIZE * SIZE)
            .map(|i| {
                let hits = (0..SS * SS)
                    .filter(|s| {
                        let x = (i % SIZE) as f32 + ((s % SS) as f32 + 0.5) / SS as f32;
                        let y = (i / SIZE) as f32 + ((s / SS) as f32 + 0.5) / SS as f32;
                        x * cos + y * sin > 0.62 * SIZE as f32
                    })
                    .count();
                hits as f32 / (SS * SS) as f32
            })
            .collect();
        let kernel: Vec<f32> = (-3..=3)
            .map(|d: i32| (-(d * d) as f32 / 0.72).exp())
            .collect();
        let total: f32 = kernel.iter().sum();
        let blur = |source: &[f32], dy: isize, dx: isize| -> Vec<f32> {
            (0..SIZE * SIZE)
                .map(|i| {
                    let (y, x) = ((i / SIZE) as isize, (i % SIZE) as isize);
                    (-3..=3isize)
                        .map(|d| {
                            let j = (y + d * dy).clamp(0, SIZE as isize - 1) as usize;
                            let k = (x + d * dx).clamp(0, SIZE as isize - 1) as usize;
                            kernel[(d + 3) as usize] * source[j * SIZE + k]
                        })
                        .sum::<f32>()
                        / total
                })
                .collect()
        };
        let coverage = blur(&blur(&coverage, 0, 1), 1, 0);
        let truth: Vec<[f32; 3]> = coverage
            .iter()
            .map(|&c| std::array::from_fn(|k| (dark[k] + c * (bright[k] - dark[k])) * WHITE[k]))
            .collect();
        let image = mosaic(&truth, SIZE, Cfa::new(CfaPattern::Bayer(RGGB), [0, 0]));
        let out = demosaic(image, CfaPattern::Bayer(RGGB), [0, 0], WHITE).unwrap();
        // 四边 8 个像素不算：图外镜像，斜边在那里折一下。
        let (mut max, mut sum, mut n) = (0.0f64, 0.0f64, 0.0f64);
        for (i, (p, t)) in out.data.as_chunks::<3>().0.iter().zip(&truth).enumerate() {
            let inside = |v: usize| (8..SIZE - 8).contains(&v);
            if inside(i % SIZE) && inside(i / SIZE) {
                for k in 0..3 {
                    let e = f64::from((p[k] - t[k]).abs() / WHITE[k]);
                    max = max.max(e);
                    sum += e;
                    n += 1.0;
                }
            }
        }
        let mean = sum / n;
        eprintln!(
            "去马赛克 {name}：最大误差 {max:.3}（≤ {max_limit}），平均 {mean:.1e}（≤ {mean_limit:.1e}）"
        );
        failed |= max > max_limit || mean > mean_limit;
    }
    assert!(!failed);
}

/// 4500 万像素的用时，和 rawler 的 PPG（换算法以前用的）比。平时不跑：
/// `cargo test -p komo-raw --release --lib measure_demosaic -- --ignored --nocapture`。
#[test]
#[ignore = "测量"]
fn measure_demosaic() {
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::imgop::sensor::Demosaic;
    use rawler::imgop::sensor::bayer::ppg::PPGDemosaic;
    use rawler::imgop::{Dim2, Point, Rect};
    use rawler::pixarray::PixF32;

    let (width, height) = (8192, 5464);
    let data: Vec<f32> = (0..width * height)
        .map(|i| 0.3 + 0.2 * hash(i as u32))
        .collect();
    let mut best = [f64::INFINITY; 2];
    for _ in 0..5 {
        let image = Planes {
            width,
            height,
            planes: 1,
            data: data.clone(),
        };
        let start = std::time::Instant::now();
        let out = demosaic(image, CfaPattern::Bayer(RGGB), [0, 0], WHITE).unwrap();
        best[0] = best[0].min(start.elapsed().as_secs_f64());
        drop(out);
        let start = std::time::Instant::now();
        let pixels = PixF32::new_with(data.clone(), width, height);
        let roi = Rect::new(Point::new(0, 0), Dim2::new(width, height));
        let rgb =
            PPGDemosaic::new().demosaic(&pixels, &CFA::new("RGGB"), &PlaneColor::new("RGB"), roi);
        let flat = rgb.flatten();
        best[1] = best[1].min(start.elapsed().as_secs_f64());
        drop(flat);
    }
    eprintln!(
        "4500 万像素去马赛克：{:.0} ms，rawler 的 PPG {:.0} ms（各 5 次取最快）",
        1e3 * best[0],
        1e3 * best[1]
    );
}

// ---------------------------------------------------------------------------
// 富士 6×6 X-Trans 去马赛克测试（规格第 7 节）
// ---------------------------------------------------------------------------

/// `DSCF2281.dng` 实拍阵列（标准 6×6 X-Trans 移位 `[0, 5]`）。
const XTRANS_DSCF: [[u8; 6]; 6] = [
    [1, 1, 2, 1, 1, 0],
    [2, 0, 1, 0, 2, 1],
    [1, 1, 2, 1, 1, 0],
    [1, 1, 0, 1, 1, 2],
    [0, 2, 1, 2, 0, 1],
    [1, 1, 0, 1, 1, 2],
];

/// 规格第 7 节 X-Trans 的 f64 直写参考实现（先按 6 周期同色相延拓工作区，再逐像素计算）。
fn reference_xtrans(
    image: &Planes,
    pattern: [[u8; 6]; 6],
    trim: [usize; 2],
    white: [f32; 3],
) -> Vec<[f64; 3]> {
    const PAD: usize = 12;
    let (w, h) = (image.width, image.height);
    let (pw, ph) = (w + 2 * PAD, h + 2 * PAD);
    let cfa = xtrans::XTransCfa::new(pattern, trim);
    let a = f64::from(OFFSET);
    let root = a.sqrt();
    let fwd = |y: f64| {
        if y >= 0.0 {
            (y + a).sqrt()
        } else {
            root + y / (2.0 * root)
        }
    };
    let inv = |z: f64| {
        if z >= root {
            z * z - a
        } else {
            2.0 * root * (z - root)
        }
    };
    // 工作区 `(y, x)` 对应原图坐标 `(y - PAD, x - PAD)`，`PAD = 12` 为 6 的倍数，相位一致。
    let color = |y: isize, x: isize| cfa.color_signed(y, x);
    let mut t = vec![0.0f64; pw * ph];
    for y in 0..ph {
        let sy = xtrans::pad_periodic(y as isize - PAD as isize, h);
        for x in 0..pw {
            let sx = xtrans::pad_periodic(x as isize - PAD as isize, w);
            let k = cfa.color(sy, sx);
            t[y * pw + x] = fwd(f64::from(image.data[sy * w + sx]) / f64::from(white[k]));
        }
    }
    let at = |plane: &[f64], y: isize, x: isize| plane[y as usize * pw + x as usize];

    // 第 1 步：4 方向同色梯度平方 + 5×5 平滑。
    let grad = |dir_idx: usize, y: isize, x: isize| -> f64 {
        let (dy, dx) = xtrans::DIRS[dir_idx];
        let step_len = if dir_idx < 2 {
            1.0
        } else {
            std::f64::consts::SQRT_2
        };
        let c0 = color(y, x);
        let cm1 = color(y - dy, x - dx);
        let cp1 = color(y + dy, x + dx);
        let cm2 = color(y - 2 * dy, x - 2 * dx);
        let cp2 = color(y + 2 * dy, x + 2 * dx);
        if cm1 == c0 && cp1 == c0 {
            let d1 = at(&t, y + dy, x + dx) - at(&t, y, x);
            let d2 = at(&t, y, x) - at(&t, y - dy, x - dx);
            0.5 * (d1 * d1 + d2 * d2) / (step_len * step_len)
        } else if cm1 == cp1 {
            ((at(&t, y + dy, x + dx) - at(&t, y - dy, x - dx)) / (2.0 * step_len)).powi(2)
        } else if cp1 == c0 {
            ((at(&t, y + dy, x + dx) - at(&t, y, x)) / step_len).powi(2)
        } else if cm1 == c0 {
            ((at(&t, y, x) - at(&t, y - dy, x - dx)) / step_len).powi(2)
        } else if cp2 == c0 {
            ((at(&t, y + 2 * dy, x + 2 * dx) - at(&t, y, x)) / (2.0 * step_len)).powi(2)
        } else if cm2 == c0 {
            ((at(&t, y, x) - at(&t, y - 2 * dy, x - 2 * dx)) / (2.0 * step_len)).powi(2)
        } else {
            let d1 = (at(&t, y + 2 * dy, x + 2 * dx) - at(&t, y - dy, x - dx)) / (3.0 * step_len);
            let d2 = (at(&t, y + dy, x + dx) - at(&t, y - 2 * dy, x - 2 * dx)) / (3.0 * step_len);
            0.5 * (d1 * d1 + d2 * d2)
        }
    };

    let r = GUIDE as isize;
    let window = |y: isize, x: isize| {
        (y - r..=y + r).flat_map(move |j| (x - r..=x + r).map(move |i| (j, i)))
    };

    let mut g = t.clone();
    for y in 4..ph - 4 {
        for x in 4..pw - 4 {
            let (yi, xi) = (y as isize, x as isize);
            let c0 = color(yi, xi);
            if c0 == 1 {
                continue;
            }
            let mut w_sum = 0.0;
            let mut g_sum = 0.0;
            for (dir_idx, &(dy, dx)) in xtrans::DIRS.iter().enumerate() {
                let energy = window(yi, xi)
                    .map(|(j, k)| grad(dir_idx, j, k))
                    .sum::<f64>()
                    / 25.0;
                let cm1 = color(yi - dy, xi - dx);
                let cp1 = color(yi + dy, xi + dx);
                let cm2 = color(yi - 2 * dy, xi - 2 * dx);
                let est = if cm1 == 1 && cp1 == 1 {
                    0.5 * (at(&t, yi - dy, xi - dx) + at(&t, yi + dy, xi + dx))
                } else {
                    let s = if cp1 == 1 && cm2 == 1 { 1 } else { -1 };
                    let gp = at(&t, yi + s * dy, xi + s * dx);
                    let gm = at(&t, yi - 2 * s * dy, xi - 2 * s * dx);
                    if dir_idx < 2 {
                        let c2 = at(&t, yi + 2 * s * dy, xi + 2 * s * dx);
                        (8.0 / 9.0) * gp + (1.0 / 9.0) * gm + (1.0 / 3.0) * (t[y * pw + x] - c2)
                    } else {
                        let cm3 = at(&t, yi - 3 * dy, xi - 3 * dx);
                        let cp3 = at(&t, yi + 3 * dy, xi + 3 * dx);
                        (2.0 / 3.0) * gp
                            + (1.0 / 3.0) * gm
                            + (1.0 / 9.0) * (2.0 * t[y * pw + x] - cm3 - cp3)
                    }
                };
                let inv_e = 1.0 / (energy + f64::from(xtrans::DIR_EPSILON));
                let wt = inv_e * inv_e;
                w_sum += wt;
                g_sum += wt * est;
            }
            g[y * pw + x] = g_sum / w_sum;
        }
    }

    // 第 2 步：绿引导残差插值（5×5 引导滤波 + 5×5 帐篷核归一化残差）。
    let chroma = |k: usize| -> Vec<f64> {
        let mut ab = vec![(0.0f64, 0.0f64); pw * ph];
        for y in GUIDE..ph - GUIDE {
            for x in GUIDE..pw - GUIDE {
                let samples: Vec<(f64, f64)> = window(y as isize, x as isize)
                    .filter(|&(j, l)| color(j, l) == k)
                    .map(|(j, l)| (at(&g, j, l), at(&t, j, l) - at(&g, j, l)))
                    .collect();
                let n = samples.len() as f64;
                let mean_g = samples.iter().map(|s| s.0).sum::<f64>() / n;
                let mean_p = samples.iter().map(|s| s.1).sum::<f64>() / n;
                let cov = samples.iter().map(|s| s.0 * s.1).sum::<f64>() / n - mean_g * mean_p;
                let var = samples.iter().map(|s| s.0 * s.0).sum::<f64>() / n - mean_g * mean_g;
                let a = cov / (var.max(0.0) + f64::from(GUIDE_EPSILON));
                ab[y * pw + x] = (a, mean_p - a * mean_g);
            }
        }
        let mut tentative = vec![0.0f64; pw * ph];
        for y in 2 * GUIDE..ph - 2 * GUIDE {
            for x in 2 * GUIDE..pw - 2 * GUIDE {
                let (mut a, mut b) = (0.0, 0.0);
                for (j, l) in window(y as isize, x as isize) {
                    let (aa, bb) = ab[j as usize * pw + l as usize];
                    a += aa / 25.0;
                    b += bb / 25.0;
                }
                tentative[y * pw + x] = g[y * pw + x] + a * g[y * pw + x] + b;
            }
        }
        let mut out = vec![0.0f64; w * h];
        for oy in 0..h {
            let y = (oy + PAD) as isize;
            for ox in 0..w {
                let x = (ox + PAD) as isize;
                let (mut sum, mut wsum) = (0.0, 0.0);
                for dy in -r..=r {
                    for dx in -r..=r {
                        if color(y + dy, x + dx) == k {
                            let wt = ((3 - dy.abs()) * (3 - dx.abs())) as f64;
                            let idx = (y + dy) as usize * pw + (x + dx) as usize;
                            sum += wt * (t[idx] - tentative[idx]);
                            wsum += wt;
                        }
                    }
                }
                out[oy * w + ox] = tentative[y as usize * pw + x as usize] + sum / wsum;
            }
        }
        out
    };

    let (red, blue) = (chroma(0), chroma(2));
    (0..w * h)
        .map(|i| {
            let (oy, ox) = (i / w, i % w);
            let gi = g[(oy + PAD) * pw + (ox + PAD)];
            let mut p: [f64; 3] = [red[i], gi, blue[i]].map(inv);
            for k in 0..3 {
                p[k] *= f64::from(white[k]);
            }
            p[cfa.color(oy, ox)] = f64::from(image.data[i]);
            p
        })
        .collect()
}

#[test]
fn xtrans_all_36_shifts_and_dscf_pattern_validate() {
    assert_eq!(xtrans::find_shift(&XTRANS_DSCF), Some([0, 5]));
    let mut unique = std::collections::HashSet::new();
    for sr in 0..6u8 {
        for sc in 0..6u8 {
            let pat = xtrans::from_shift([sr, sc]);
            let found = xtrans::find_shift(&pat).expect("任意移位均合法");
            assert_eq!(xtrans::from_shift(found), pat);
            unique.insert(found);
        }
    }
    // 移位 (+3, +3) 与原阵完全重合，故共 18 种本质不同的 6×6 X-Trans 排列。
    assert_eq!(unique.len(), 18);
    let mut broken = XTRANS_DSCF;
    broken[0][0] = 0;
    assert_eq!(xtrans::find_shift(&broken), None);
}

#[test]
fn xtrans_matches_reference() {
    let cases = [
        (xtrans::CANONICAL_XTRANS, [0, 0], 47, 35),
        (XTRANS_DSCF, [1, 2], 42, 73),
        (xtrans::from_shift([3, 4]), [5, 3], 37, 139),
        (xtrans::from_shift([5, 5]), [2, 0], 64, 33),
    ];
    for (pattern, trim, width, height) in cases {
        let cfa = Cfa::new(CfaPattern::XTrans(pattern), trim);
        let image = mosaic(&scene(width, height), width, cfa);
        let expected = reference_xtrans(&image, pattern, trim, WHITE);
        let actual = demosaic(image, CfaPattern::XTrans(pattern), trim, WHITE).unwrap();
        let mut worst = 0.0f64;
        for (i, p) in expected.iter().enumerate() {
            for k in 0..3 {
                let e = (f64::from(actual.data[i * 3 + k]) - p[k]).abs() / f64::from(WHITE[k]);
                worst = worst.max(e);
            }
        }
        eprintln!(
            "X-Trans 去马赛克 {width}×{height} trim={trim:?}：对 f64 参考最大差 {worst:.2e}（阈值 {MAX_REFERENCE_ERROR:.0e}）"
        );
        assert!(worst <= MAX_REFERENCE_ERROR);
    }
}

#[test]
fn xtrans_measured_samples_are_kept() {
    let (width, height) = (77, 150);
    for pat in [xtrans::CANONICAL_XTRANS, XTRANS_DSCF] {
        let cfa = Cfa::new(CfaPattern::XTrans(pat), [0, 0]);
        let image = mosaic(&scene(width, height), width, cfa);
        let source = image.data.clone();
        let out = demosaic(image, CfaPattern::XTrans(pat), [0, 0], WHITE).unwrap();
        for (i, &v) in source.iter().enumerate() {
            let k = cfa.color(i / width, i % width);
            assert_eq!(out.data[i * 3 + k].to_bits(), v.to_bits());
        }
    }
}

#[test]
fn xtrans_bands_do_not_change_the_result() {
    let (width, height) = (60, 260);
    let full = scene(width, height);
    let cfa = Cfa::new(CfaPattern::XTrans(XTRANS_DSCF), [0, 0]);
    let whole = demosaic(
        mosaic(&full, width, cfa),
        CfaPattern::XTrans(XTRANS_DSCF),
        [0, 0],
        WHITE,
    )
    .unwrap();
    // 故意选非 6 倍数的偏移行 `skip = 37` 验证任意切点相位对齐。
    let skip = 37;
    let part = demosaic(
        mosaic(
            &full[skip * width..],
            width,
            Cfa::new(CfaPattern::XTrans(XTRANS_DSCF), [0, skip]),
        ),
        CfaPattern::XTrans(XTRANS_DSCF),
        [0, skip],
        WHITE,
    )
    .unwrap();
    for y in skip + 16..height - 16 {
        let a = &whole.data[y * width * 3..(y + 1) * width * 3];
        let b = &part.data[(y - skip) * width * 3..(y - skip + 1) * width * 3];
        assert!(a == b, "X-Trans 第 {y} 行与整图不一致");
    }
}

#[test]
fn xtrans_constants_are_exact_and_small_images_work() {
    for (width, height) in [(12, 12), (13, 15), (17, 13), (18, 200)] {
        for color in [
            [0.2, 0.4, 0.3],
            [0.45, 1.0, 0.6],
            [0.4, 0.01, 0.02],
            [0.0; 3],
        ] {
            let rgb = vec![color; width * height];
            let out = demosaic(
                mosaic(
                    &rgb,
                    width,
                    Cfa::new(CfaPattern::XTrans(XTRANS_DSCF), [0, 0]),
                ),
                CfaPattern::XTrans(XTRANS_DSCF),
                [0, 0],
                WHITE,
            )
            .unwrap();
            for p in out.data.as_chunks::<3>().0 {
                for k in 0..3 {
                    assert!((p[k] - color[k]).abs() < 3e-6, "{color:?} → {p:?}");
                }
            }
        }
    }
    let tiny = mosaic(
        &vec![[0.1; 3]; 11 * 12],
        11,
        Cfa::new(CfaPattern::XTrans(XTRANS_DSCF), [0, 0]),
    );
    assert!(demosaic(tiny, CfaPattern::XTrans(XTRANS_DSCF), [0, 0], WHITE).is_err());
}

#[test]
fn xtrans_slanted_edges() {
    const SIZE: usize = 160;
    const SS: usize = 6;
    type Edge = (&'static str, [f32; 3], [f32; 3], f32, f64, f64);
    let edges: [Edge; 6] = [
        ("中性 5°", [0.05; 3], [0.8; 3], 5.0, 0.06, 3e-4),
        ("中性 30°", [0.05; 3], [0.8; 3], 30.0, 0.06, 3e-4),
        ("红/白 5°", [0.8, 0.06, 0.05], [0.85; 3], 5.0, 0.15, 8e-4),
        (
            "红/白 30°",
            [0.8, 0.06, 0.05],
            [0.85; 3],
            30.0,
            0.25,
            1.5e-3,
        ),
        (
            "红/绿 5°",
            [0.7, 0.08, 0.06],
            [0.08, 0.6, 0.1],
            5.0,
            0.22,
            1e-3,
        ),
        (
            "蓝/黄 30°",
            [0.06, 0.1, 0.8],
            [0.8, 0.7, 0.08],
            30.0,
            0.35,
            2.5e-3,
        ),
    ];
    let mut failed = false;
    for (name, dark, bright, degrees, max_limit, mean_limit) in edges {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let coverage: Vec<f32> = (0..SIZE * SIZE)
            .map(|i| {
                let hits = (0..SS * SS)
                    .filter(|s| {
                        let x = (i % SIZE) as f32 + ((s % SS) as f32 + 0.5) / SS as f32;
                        let y = (i / SIZE) as f32 + ((s / SS) as f32 + 0.5) / SS as f32;
                        x * cos + y * sin > 0.62 * SIZE as f32
                    })
                    .count();
                hits as f32 / (SS * SS) as f32
            })
            .collect();
        let kernel: Vec<f32> = (-3..=3)
            .map(|d: i32| (-(d * d) as f32 / 0.72).exp())
            .collect();
        let total: f32 = kernel.iter().sum();
        let blur = |source: &[f32], dy: isize, dx: isize| -> Vec<f32> {
            (0..SIZE * SIZE)
                .map(|i| {
                    let (y, x) = ((i / SIZE) as isize, (i % SIZE) as isize);
                    (-3..=3isize)
                        .map(|d| {
                            let j = (y + d * dy).clamp(0, SIZE as isize - 1) as usize;
                            let k = (x + d * dx).clamp(0, SIZE as isize - 1) as usize;
                            kernel[(d + 3) as usize] * source[j * SIZE + k]
                        })
                        .sum::<f32>()
                        / total
                })
                .collect()
        };
        let coverage = blur(&blur(&coverage, 0, 1), 1, 0);
        let truth: Vec<[f32; 3]> = coverage
            .iter()
            .map(|&c| std::array::from_fn(|k| (dark[k] + c * (bright[k] - dark[k])) * WHITE[k]))
            .collect();
        let image = mosaic(
            &truth,
            SIZE,
            Cfa::new(CfaPattern::XTrans(XTRANS_DSCF), [0, 0]),
        );
        let out = demosaic(image, CfaPattern::XTrans(XTRANS_DSCF), [0, 0], WHITE).unwrap();
        let (mut max, mut sum, mut n) = (0.0f64, 0.0f64, 0.0f64);
        for (i, (p, t)) in out.data.as_chunks::<3>().0.iter().zip(&truth).enumerate() {
            let inside = |v: usize| (12..SIZE - 12).contains(&v);
            if inside(i % SIZE) && inside(i / SIZE) {
                for k in 0..3 {
                    let e = f64::from((p[k] - t[k]).abs() / WHITE[k]);
                    max = max.max(e);
                    sum += e;
                    n += 1.0;
                }
            }
        }
        let mean = sum / n;
        eprintln!(
            "X-Trans 去马赛克 {name}：最大误差 {max:.3}（≤ {max_limit}），平均 {mean:.1e}（≤ {mean_limit:.1e}）"
        );
        failed |= max > max_limit || mean > mean_limit;
    }
    assert!(!failed);
}
