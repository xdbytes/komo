//! 高光恢复（规格 4.6）的测试。只有一份实现（f64、CPU），查的是规格的性质：没饱和的一个字节不动、跨过饱和
//! 边界连续、中性的仍是中性、不出品红、全饱和是中性的白、和线程数无关。

use super::*;
use crate::input_transform::camera::tests::synthetic_camera;
use crate::input_transform::reference::CODE_MAX;

/// 常见的相机白：绿先饱和，红还有 1.15 档、蓝 0.74 档。
const WHITE: [f64; 3] = [0.45, 1.0, 0.6];

/// 一幅图，值是相机值（0–1，大于 1 的裁到 1，即饱和），量化成 16 位，A 是 65535。
fn image(values: &[[f64; 3]]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|v| {
            let [r, g, b] = v.map(|v| (v.clamp(0.0, 1.0) * CODE_MAX).round() as u16);
            [r, g, b, u16::MAX]
        })
        .flat_map(u16::to_ne_bytes)
        .collect()
}

fn codes(pixels: &[u8]) -> Vec<[u16; 4]> {
    pixels
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| std::array::from_fn(|k| u16::from_ne_bytes([p[2 * k], p[2 * k + 1]])))
        .collect()
}

/// 白平衡后的值 x′（相机白是 1）。
fn balanced(pixels: &[u8], white: [f64; 3]) -> Vec<[f64; 3]> {
    codes(pixels)
        .into_iter()
        .map(|c| std::array::from_fn(|k| f64::from(c[k]) / f64::from(c[3]) / white[k]))
        .collect()
}

/// 一幅普通的照片垫底（先验要有没饱和的像素，堆积的判断要有像素总数）：亮度从暗到 0.85，颜色沿日光轨迹
/// 变，后面接 `tail`，补成整行。
fn with_scene(tail: &[[f64; 3]], width: usize) -> Vec<[f64; 3]> {
    let mut values: Vec<[f64; 3]> = (0..width * 64)
        .map(|i| {
            let level = 0.05 + 0.8 * ((i * 37) % 1000) as f64 / 1000.0;
            let warm = ((i * 91) % 1000) as f64 / 1000.0 - 0.5;
            let balanced = [1.0 + 0.4 * warm, 1.0, 1.0 - 0.4 * warm];
            std::array::from_fn(|k| level * 0.8 * balanced[k] * WHITE[k])
        })
        .collect();
    values.extend_from_slice(tail);
    values.resize(values.len().next_multiple_of(width), [0.0; 3]);
    values
}

/// 一条亮度从 0.2 到 6 的渐变，颜色是 `tint`（白平衡后的单位，绿是 1），每行一个值，宽 `width`。
fn ramp_image(tint: [f64; 3], width: usize, steps: usize) -> (Vec<f64>, Vec<[f64; 3]>) {
    let levels: Vec<f64> = (0..steps)
        .map(|i| 0.2 * 30f64.powf(i as f64 / (steps - 1) as f64))
        .collect();
    // 每行的亮度按列左右各变 2%：照片里的渐变不会一行都是同一个码值（那样会被当成堆积）。
    let rows = levels
        .iter()
        .flat_map(|&level| {
            (0..width).map(move |x| {
                let level = level * (1.0 + 0.04 * (x as f64 / width as f64 - 0.5));
                std::array::from_fn(|k| level * tint[k] * WHITE[k])
            })
        })
        .collect();
    (levels, rows)
}

const WIDTH: usize = 96;
const STEPS: usize = 480;

/// 恢复一条渐变，返回每个亮度上的 x′ 和恢复的参数。
fn recovered_ramp(tint: [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>, HighlightRecovery) {
    let (levels, rows) = ramp_image(tint, WIDTH, STEPS);
    let values = with_scene(&rows, WIDTH);
    let offset = values.len() - rows.len();
    let mut pixels = image(&values);
    let recovery = recover(&mut pixels, WIDTH, WHITE, 3).expect("有饱和的像素");
    let balanced = balanced(&pixels, WHITE);
    let column = (0..STEPS)
        .map(|y| balanced[offset + y * WIDTH + WIDTH / 2])
        .collect();
    (levels, column, recovery)
}

/// 没有通道到饱和电平附近时什么也不做；比相机白亮、但没有通道饱和的数据一个字节都不动。
#[test]
fn unsaturated_data_is_untouched() {
    // 红花：红到相机白的 1.9 倍，绿、蓝都低。
    let petals: Vec<[f64; 3]> = (0..400)
        .map(|i| {
            let level = 0.7 + 0.25 * i as f64 / 400.0;
            [0.9 * level, 0.2 * level, 0.1 * level]
        })
        .collect();
    let mut values = with_scene(&petals, WIDTH);
    let mut pixels = image(&values);
    let before = pixels.clone();
    assert_eq!(recover(&mut pixels, WIDTH, WHITE, 4), None);
    assert_eq!(pixels, before);
    // 另一处有饱和的像素时，这些仍然不动。
    let flower = WIDTH * 64..WIDTH * 64 + 400;
    // 隔开几行，不在膨胀的范围里。
    values.extend(std::iter::repeat_n([0.0; 3], WIDTH * 4));
    values.extend(std::iter::repeat_n([0.6, 1.2, 0.75], WIDTH * 12));
    let mut pixels = image(&values);
    let before = pixels.clone();
    let recovery = recover(&mut pixels, WIDTH, WHITE, 4).unwrap();
    assert!(recovery.pixels > 0);
    let flower = flower.start * 8..flower.end * 8;
    assert!(pixels[flower.clone()] == before[flower]);
}

/// 没有余量（ProRAW 那样白平衡已经做进去、w = (1, 1, 1)）时不动。
#[test]
fn no_headroom_is_left_alone() {
    let mut pixels = image(&with_scene(&[[1.0, 0.95, 0.9]; 2000], WIDTH));
    let before = pixels.clone();
    assert_eq!(recover(&mut pixels, WIDTH, [1.0; 3], 4), None);
    assert_eq!(pixels, before);
}

/// 中性的渐变：跨过三个饱和边界单调、连续、保持中性，全饱和是 (L_c, L_c, L_c)。
#[test]
fn neutral_ramp_is_monotonic_continuous_and_neutral() {
    let (levels, column, recovery) = recovered_ramp([1.0; 3]);
    assert!((recovery.white - 1.0 / WHITE[0]).abs() < 1e-12);
    let mut worst = [0.0f64; 3];
    for (i, (level, o)) in levels.iter().zip(&column).enumerate() {
        // 真值不超过 L_c 的一段恢复到真值附近；以上是平台。
        let truth = level.min(recovery.white);
        for v in o {
            worst[0] = worst[0].max((v / truth).log2().abs());
        }
        let (lo, hi) = (
            o.iter().copied().fold(f64::MAX, f64::min),
            o.iter().copied().fold(0.0, f64::max),
        );
        worst[1] = worst[1].max((hi / lo).log2());
        if i > 0 {
            let step = (level / levels[i - 1]).log2();
            for k in 0..3 {
                let d = (o[k] / column[i - 1][k]).log2();
                assert!(d >= -1e-3, "亮度 {level} 通道 {k} 变暗 {d}");
                worst[2] = worst[2].max(d / step);
            }
        }
    }
    eprintln!(
        "中性渐变：对真值最多差 {:.3} 档，三个通道最多差 {:.3} 档，相邻两级最多涨 {:.2} 倍",
        worst[0], worst[1], worst[2]
    );
    assert!(worst[0] <= 0.15 && worst[1] <= 0.06 && worst[2] <= 2.5);
    assert_eq!(
        column[STEPS - 1].map(|v| (v * 1e4).round()),
        [(recovery.white * 1e4).round(); 3]
    );
}

/// 带颜色的渐变：不出品红（绿不低于红、蓝里小的那个），相邻两级不跳，颜色的先后（红 > 蓝或反过来）
/// 不颠倒（允许 5%：快到全饱和时只剩一个通道有读数），尽头是中性的白。
#[test]
fn tinted_ramps_have_no_magenta_and_no_jumps() {
    for tint in [
        [1.3, 1.0, 0.75],
        [1.6, 1.0, 0.5],
        [0.8, 1.0, 1.2],
        [0.6, 1.0, 1.5],
        [1.1, 1.0, 0.9],
    ] {
        let (levels, column, recovery) = recovered_ramp(tint);
        let warm = tint[0] > tint[2];
        let mut jump = 0.0f64;
        let mut magenta = f64::INFINITY;
        for (i, o) in column.iter().enumerate() {
            let low = o[0].min(o[2]);
            magenta = magenta.min((o[1] / low).log2());
            let (first, last) = if warm { (o[0], o[2]) } else { (o[2], o[0]) };
            assert!(first >= last * 0.95, "{tint:?} 亮度 {}：{o:?}", levels[i]);
            if i > 0 {
                let step = (levels[i] / levels[i - 1]).log2();
                for k in 0..3 {
                    jump = jump.max((o[k] / column[i - 1][k]).log2().abs() / step);
                }
            }
        }
        eprintln!(
            "{tint:?} 的渐变：绿比红、蓝里小的那个最少 {magenta:+.3} 档，相邻两级最多变 {jump:.1} 倍"
        );
        assert!(magenta >= -0.05, "{tint:?}");
        assert!(jump <= 8.0, "{tint:?}");
        let end = column[STEPS - 1];
        for v in end {
            assert!((v / recovery.white - 1.0).abs() < 1e-3, "{tint:?}：{end:?}");
        }
    }
}

/// 去马赛克混出来的饱和边缘：绿的采样一半饱和、一半没有，插出 0.75（假的没饱和）；邻域里有饱和的像素，
/// 按红、蓝抬起来。离得远的同样颜色不动。
#[test]
fn false_unsaturated_edges_are_raised() {
    let bright = [1.35 * WHITE[0], 1.35, 1.35 * WHITE[2]];
    let fake = [1.1 * WHITE[0], 0.75, 1.1 * WHITE[2]];
    let mut rows = Vec::new();
    for _ in 0..16 {
        for x in 0..WIDTH {
            rows.push(match x {
                0..40 => bright,
                40 => fake,
                80 => fake,
                _ => [0.1 * WHITE[0], 0.1, 0.1 * WHITE[2]],
            });
        }
    }
    let values = with_scene(&rows, WIDTH);
    let offset = values.len() - rows.len();
    let mut pixels = image(&values);
    recover(&mut pixels, WIDTH, WHITE, 2).unwrap();
    let out = balanced(&pixels, WHITE);
    let at = |x: usize| out[offset + 8 * WIDTH + x];
    assert!((at(40)[1] - 1.1).abs() < 0.03, "{:?}", at(40));
    assert!((at(80)[1] - 0.75).abs() < 1e-4, "{:?}", at(80));
    // 暗的一侧也在膨胀的范围里，但红、蓝暗，抬不起来。
    for x in 41..44 {
        assert!((at(x)[1] - 0.1).abs() < 2e-3, "{:?}", at(x));
    }
}

/// 饱和电平：有堆积的通道定在堆积的下沿，没有的是 1；均匀渐变、只有一点点的都不算堆积。
#[test]
fn saturation_levels_follow_the_pile_up() {
    let mut values: Vec<[f64; 3]> = (0..60_000)
        .map(|i| {
            let v = (i % 3000) as f64 / 3000.0;
            [0.5 * v, 0.93 * v, 0.6 * v]
        })
        .collect();
    let smooth_levels = saturation_levels(&HighlightHistogram::of_rows(&image(&values)).0);
    assert_eq!(smooth_levels, [1.0; 3]);
    // 绿在 0.938 附近堆了 3000 个，摊在 3 格里；红在 1.0 堆了 900 个；蓝只有 5 个。
    for i in 0..3000 {
        values.push([0.2, 0.936 + 0.005 * (i % 100) as f64 / 100.0, 0.3]);
    }
    values.extend(std::iter::repeat_n([1.0, 0.5, 0.4], 900));
    values.extend(std::iter::repeat_n([0.1, 0.1, 1.0], 5));
    values.resize(values.len().next_multiple_of(100), [0.0; 3]);
    let levels = saturation_levels(&HighlightHistogram::of_rows(&image(&values)).0);
    eprintln!("饱和电平 {levels:?}");
    assert_eq!(levels[0], 1.0);
    assert!((0.933..=0.937).contains(&levels[1]), "{levels:?}");
    assert_eq!(levels[2], 1.0);
}

/// 结果和线程数无关（统计用整数加，分段的边上看得到邻段没改过的行）。
#[test]
fn result_does_not_depend_on_threads() {
    let mut values = with_scene(&[], WIDTH);
    for y in 0..61usize {
        for x in 0..WIDTH {
            let level = 0.3 + 2.5 * (((x * 13 + y * 29) % 97) as f64 / 97.0);
            values.push([level * 0.5, level, level * 0.55]);
        }
    }
    let source = image(&values);
    let mut first = source.clone();
    let recovery = recover(&mut first, WIDTH, WHITE, 1).unwrap();
    for threads in [0, 2, 3, 7, 64, 1000] {
        let mut other = source.clone();
        let got = recover(&mut other, WIDTH, WHITE, threads).unwrap();
        assert_eq!(got.pixels, recovery.pixels, "{threads} 个线程");
        assert_eq!(
            got.white.to_bits(),
            recovery.white.to_bits(),
            "{threads} 个线程"
        );
        for k in 0..3 {
            assert_eq!(
                got.saturation[k].to_bits(),
                recovery.saturation[k].to_bits(),
                "{threads} 个线程"
            );
            for j in 0..3 {
                assert_eq!(
                    got.coefficients[k][j].to_bits(),
                    recovery.coefficients[k][j].to_bits(),
                    "{threads} 个线程"
                );
            }
        }
        assert!(other == first, "{threads} 个线程");
    }
}

/// 写回的误差不超过半个分母，分母不超过 65535。
#[test]
fn encoding_round_trips() {
    for i in 0..5000u32 {
        let v: [f64; 3] = std::array::from_fn(|k| {
            3.0 * ((i
                .wrapping_mul(2_654_435_761)
                .wrapping_add(k as u32 * 77_777)
                >> 8)
                % 10_007) as f64
                / 10_007.0
        });
        let [r, g, b, a] = encode(v);
        let max = v.into_iter().fold(1.0, f64::max);
        assert_eq!(f64::from(a), (CODE_MAX / max).floor());
        for (code, v) in [r, g, b].into_iter().zip(v) {
            assert!((f64::from(code) / f64::from(a) - v).abs() <= 0.5 / f64::from(a) + 1e-15);
        }
    }
    assert_eq!(encode([0.25, 1.0, 0.0]), [16_384, 65_535, 0, 65_535]);
}

/// 先验：没有能用的像素时只剩中性先验，系数是两个通道的平均（差 0.995 的那一点）；红漆很多时，
/// 红、蓝差不多的反光仍估成接近中性，不出品红。
#[test]
fn neutral_prior_keeps_specular_highlights_neutral() {
    let neutral = coefficients([[0.0; 3]; 3]);
    for (k, c) in neutral.iter().enumerate() {
        assert_eq!(c[k], 0.0);
        for j in (0..3).filter(|&j| j != k) {
            assert!((c[j] - 0.995 / 1.995).abs() < 1e-12);
        }
    }
    let paint = [0.9, 0.1, 0.12];
    let moments = std::array::from_fn(|a| std::array::from_fn(|b| paint[a] * paint[b]));
    let c = coefficients(moments)[1];
    let specular = c[0] * 1.8 + c[2] * 1.5;
    eprintln!("红漆上的反光（红 1.8、蓝 1.5）：绿估成 {specular:.2}");
    assert!(specular > 1.3);
}

/// 公开的入口：按相机色彩求相机白，缺标签时报错。
#[test]
fn entry_point_uses_camera_white() {
    let camera = synthetic_camera();
    let white = crate::input_transform::camera::solve(&camera)
        .unwrap()
        .camera_white;
    let values: Vec<[f64; 3]> = (0..4000)
        .map(|i| {
            let level = 0.2 + 1.6 * (i % 100) as f64 / 100.0;
            white.map(|w| level * w)
        })
        .collect();
    let mut a = image(&values);
    let mut b = a.clone();
    let recovery = recover_highlights(&mut a, 100, &camera).unwrap();
    assert!(recovery.is_some());
    assert_eq!(recovery, recover(&mut b, 100, white, 1));
    assert_eq!(a, b);
    let mut bad = synthetic_camera();
    bad.color_matrix[0] = None;
    assert_eq!(
        recover_highlights(&mut a, 100, &bad),
        Err(CameraColorError::MissingColorMatrix1)
    );
}

/// 有大片高光、没有对称性的测试图（宽 [`WIDTH`]，125 行）。
fn mixed_highlights() -> Vec<u8> {
    let mut values = with_scene(&[], WIDTH);
    for y in 0..61usize {
        for x in 0..WIDTH {
            let level = 0.3 + 2.5 * (((x * 13 + y * 29) % 97) as f64 / 97.0);
            values.push([level * 0.5, level, level * 0.55]);
        }
    }
    image(&values)
}

/// 恢复结果的全部位（f64 按位比）。
fn recovery_bits(r: &HighlightRecovery) -> Vec<u64> {
    let mut bits: Vec<u64> = r.saturation.iter().map(|v| v.to_bits()).collect();
    bits.extend(r.coefficients.iter().flatten().map(|v| v.to_bits()));
    bits.extend([r.white.to_bits(), r.pixels]);
    bits
}

/// 规格 4.6.7：按任意分段走分段入口（统计量经字节往返再合并，邻行用改动前的），和整图的 `recover` 逐位相同。
#[test]
fn staged_entry_points_match_recover() {
    let source = mixed_highlights();
    let stride = WIDTH * PIXEL_BYTES;
    let height = source.len() / stride;
    let mut whole = source.clone();
    let expected = recover(&mut whole, WIDTH, WHITE, 1).expect("有饱和的像素");
    let cut_sets: [&[usize]; 6] = [
        &[],
        &[1],
        &[2, 3],
        &[64],
        &[7, 30, 31, 64, 100],
        &[1, 2, 3, 4, 5, 6, 120, 124],
    ];
    for cuts in cut_sets {
        let edges: Vec<usize> = [0]
            .into_iter()
            .chain(cuts.iter().copied())
            .chain([height])
            .collect();
        let bands: Vec<Range<usize>> = edges.windows(2).map(|e| e[0]..e[1]).collect();
        let rows = |r: Range<usize>| &source[r.start * stride..r.end * stride];
        let mut histogram: Option<HighlightHistogram> = None;
        for band in &bands {
            let part = HighlightHistogram::from_bytes(
                &HighlightHistogram::of_rows(rows(band.clone())).to_bytes(),
            )
            .unwrap();
            match &mut histogram {
                Some(h) => h.merge(&part),
                None => histogram = Some(part),
            }
        }
        let prelude = highlight_prelude(&histogram.unwrap(), WHITE).expect("有余量");
        let mut moments: Option<HighlightMoments> = None;
        for band in &bands {
            let part = HighlightMoments::from_bytes(
                &HighlightMoments::of_rows(rows(band.clone()), &prelude).to_bytes(),
            )
            .unwrap();
            match &mut moments {
                Some(m) => m.merge(&part),
                None => moments = Some(part),
            }
        }
        let plan = highlight_plan(&prelude, &moments.unwrap()).expect("有到斜坡上的像素");
        let mut stitched = Vec::with_capacity(source.len());
        let mut changed = 0;
        for band in &bands {
            let mut part = rows(band.clone()).to_vec();
            let above = rows(band.start.saturating_sub(HIGHLIGHT_REACH)..band.start);
            let below = rows(band.end..(band.end + HIGHLIGHT_REACH).min(height));
            changed += apply_highlight_rows(&mut part, above, below, WIDTH, &plan);
            stitched.extend_from_slice(&part);
        }
        assert_eq!(
            recovery_bits(&plan.recovery(changed)),
            recovery_bits(&expected),
            "切点 {cuts:?}"
        );
        assert!(stitched == whole, "切点 {cuts:?}");
    }
}

/// TIFF 方向 `code`（1–8）：输出 (x, y) 取存储的哪个像素（和 `spektrum-raw` 的约定一样）。
fn oriented(pixels: &[u8], width: usize, code: u8) -> (Vec<u8>, usize) {
    let height = pixels.len() / (width * PIXEL_BYTES);
    let (w, h) = (width - 1, height - 1);
    let (out_w, out_h) = if code >= 5 {
        (height, width)
    } else {
        (width, height)
    };
    let mut out = vec![0u8; pixels.len()];
    for y in 0..out_h {
        for x in 0..out_w {
            let (sx, sy) = match code {
                2 => (w - x, y),
                3 => (w - x, h - y),
                4 => (x, h - y),
                5 => (y, x),
                6 => (y, h - x),
                7 => (w - y, h - x),
                8 => (w - y, x),
                _ => (x, y),
            };
            let from = (sy * width + sx) * PIXEL_BYTES;
            let to = (y * out_w + x) * PIXEL_BYTES;
            out[to..to + PIXEL_BYTES].copy_from_slice(&pixels[from..from + PIXEL_BYTES]);
        }
    }
    (out, out_w)
}

/// 规格 4.6.7：恢复与 8 种方向可交换（邻域对称、统计量是全图的和），先恢复再转向和先转向再恢复逐位相同，
/// 恢复参数也相同。
#[test]
fn recovery_commutes_with_orientation() {
    let source = mixed_highlights();
    for code in 1..=8u8 {
        for threads in [1, 3] {
            let mut first = source.clone();
            let a = recover(&mut first, WIDTH, WHITE, threads).expect("有饱和的像素");
            let (after, _) = oriented(&first, WIDTH, code);
            let (mut before, out_w) = oriented(&source, WIDTH, code);
            let b = recover(&mut before, out_w, WHITE, threads).expect("有饱和的像素");
            assert_eq!(
                recovery_bits(&a),
                recovery_bits(&b),
                "方向 {code}，{threads} 个线程"
            );
            assert!(after == before, "方向 {code}，{threads} 个线程");
        }
    }
}
