//! L1 负片曝光：光谱重建的节点表和曝光表（规格第 4.1 节“要测的”）。

use super::data;
use crate::display_encode::reference::uniform01;
use crate::film::model::{exposure_table, exposure_weights};
use crate::film::reconstruct::{self, NODE_FLOOR, NODES, Node, SIZE};
use crate::film::reference::{self, gamut_map, negative_exposure};
use crate::film::spectral::{COUNT, Spectrum};
use crate::film::{FilmStock, Illuminant};
use crate::input_transform::reference::{
    D65, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// 规格 4.1：颜色约束的残差（光谱的颜色和目标的差，按亮度归一）。
const MAX_RESIDUAL: f64 = 1e-9;
/// 规格 4.1：由节点递推出的光谱和直接解出的差，|Δ ln r|。
const MAX_RECURRENCE: f64 = 1e-6;

/// 第 `n` 个节点求解时用的颜色（小于 [`NODE_FLOOR`] 的分量按它算）。
fn floored_color(n: usize) -> [f64; 3] {
    let (table, a, b) = (n / (SIZE * SIZE), n % SIZE, n / SIZE % SIZE);
    assert_eq!(reconstruct::node_index(table, a, b), n);
    reconstruct::node_color(table, a, b).map(|v| v.max(NODE_FLOOR))
}

/// 光谱 `r` 的颜色和工作空间颜色 `rgb` 的最大差：两边都按白归一的 XYZ，再除以 `rgb` 的亮度。
fn color_residual(weights: &[Spectrum; 3], r: &Spectrum, rgb: [f64; 3]) -> f64 {
    let to_xyz = rgb_to_xyz(REC2020_PRIMARIES, D65);
    let (xyz, white) = (mat_vec(&to_xyz, rgb), mat_vec(&to_xyz, [1.0; 3]));
    (0..3)
        .map(|k| {
            let got: f64 = weights[k].iter().zip(r).map(|(w, r)| w * r).sum();
            ((got - xyz[k] / white[k]) / (xyz[1] / white[1])).abs()
        })
        .fold(0.0, f64::max)
}

/// 两条光谱的 |Δ ln r| 最大值。
fn log_difference(a: &Spectrum, b: &Spectrum) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a / b).ln().abs())
        .fold(0.0, f64::max)
}

/// 整张节点表：递推出的光谱恒为正，颜色和节点的颜色一致。
#[test]
fn node_spectra_reproduce_their_colors() {
    let weights = reconstruct::color_weights();
    let spectra = reconstruct::spectra();
    assert_eq!(spectra.len(), NODES);
    let mut worst = (0.0f64, 0);
    let mut range = [f64::MAX, 0.0f64];
    for (n, r) in spectra.iter().enumerate() {
        assert!(r.iter().all(|&v| v > 0.0 && v.is_finite()), "节点 {n}");
        range = r.iter().fold(range, |[lo, hi], &v| [lo.min(v), hi.max(v)]);
        let error = color_residual(&weights, r, floored_color(n));
        if error > worst.0 {
            worst = (error, n);
        }
    }
    eprintln!(
        "节点表：递推后颜色的残差最大 {:.1e}（节点 {}，阈值 {MAX_RECURRENCE:.0e}），光谱值 {:.1e}…{:.2}",
        worst.0, worst.1, range[0], range[1]
    );
    assert!(worst.0 <= MAX_RECURRENCE);
}

/// 仓库里的节点表就是求解器的解：抽查一部分节点（全部节点在 `update_reconstruction_nodes` 里比）。
#[test]
fn node_table_matches_solver() {
    let weights = reconstruct::color_weights();
    let spectra = reconstruct::spectra();
    let (mut residual, mut recurrence) = (0.0f64, 0.0f64);
    for n in (0..NODES).step_by(211) {
        let solution = reconstruct::solve(&weights, floored_color(n)).expect("节点有解");
        residual = residual.max(solution.residual);
        recurrence = recurrence.max(log_difference(&spectra[n], &solution.spectrum));
    }
    eprintln!("抽查：求解残差 {residual:.1e}，递推还原 |Δ ln r| {recurrence:.1e}");
    assert!(residual <= MAX_RESIDUAL && recurrence <= MAX_RECURRENCE);
}

/// 分表相接的边上（两个分量相等），同一个颜色在两个分表里的节点逐位相同；中灰严格平坦；最外一圈节点取
/// 里一圈的值（分量下限 1/64）。
#[test]
fn seams_gray_and_border_nodes() {
    let nodes = reconstruct::nodes();
    let at = |t: usize, a: usize, b: usize| -> Node { nodes[reconstruct::node_index(t, a, b)] };
    let last = SIZE - 1;
    for t in 0..3 {
        for b in 0..SIZE {
            assert_eq!(
                reconstruct::node_color(t, last, b),
                reconstruct::node_color((t + 1) % 3, b, last)
            );
            assert_eq!(
                at(t, last, b),
                at((t + 1) % 3, b, last),
                "分表 {t} 的 (64, {b})"
            );
            assert_eq!(at(t, 0, b), at(t, 1, b));
            assert_eq!(at(t, b, 0), at(t, b, 1));
        }
        assert_eq!(at(t, last, last), [0.0; 5]);
        assert_eq!(
            reconstruct::spectra()[reconstruct::node_index(t, last, last)],
            [1.0; COUNT]
        );
    }
}

/// 曝光对光量正好成比例：E(k·x) = k·E(x)，即 lg H 加 lg k（第 4.1 节第 1 条）。
#[test]
fn exposure_is_proportional() {
    let model = data::first_pair();
    for (i, x) in [
        [0.3, 0.1, 0.05],
        [0.01, 0.2, 0.9],
        [1.5, 1.5, 0.2],
        [0.7, -0.1, 0.3],
    ]
    .into_iter()
    .enumerate()
    {
        for k in [0.25, 2.0, 37.0] {
            let a = negative_exposure(model, 0.0, x);
            let b = negative_exposure(model, 0.0, x.map(|v| v * k));
            let c = negative_exposure(model, f64::log2(k), x);
            for layer in 0..3 {
                assert!(
                    (b[layer] - a[layer] - f64::log10(k)).abs() < 1e-12,
                    "{i} {k}"
                );
                assert!((c[layer] - b[layer]).abs() < 1e-12, "负片曝光就是乘 2^ev");
            }
        }
    }
}

/// 中性灰正好给出平衡曝光：0.18 灰、负片曝光 0 档，三层都是正常曝光点（第 4.4 节）。
#[test]
fn gray_is_balanced() {
    let model = data::first_pair();
    for gray in [0.18, 0.001, 3.0] {
        let log_h = negative_exposure(model, 0.0, [gray; 3]);
        let expected = model.log_h_ref + (gray / 0.18f64).log10();
        for layer in log_h {
            assert!((layer - expected).abs() < 1e-12, "{gray}：{log_h:?}");
        }
    }
    // 黑：E 取下限 10⁻¹⁰。
    let black = negative_exposure(model, 0.0, [0.0; 3]);
    assert!((black[0] - (-10.0 + model.log_h_ref - 0.18f64.log10())).abs() < 1e-12);
}

/// 曝光表就是规格 4.4 的表：直接按定义算的表逐位相同（2026-11-30 删场景光源前，“匹配胶片”那张也是它）。
#[test]
fn exposure_table_matches_definition() {
    for stock in [data::portra(), data::vision3_500t()] {
        let film = stock.exposure.unwrap().illuminant;
        let light = film.spectrum();
        let weights: [Spectrum; 3] = std::array::from_fn(|k| {
            let raw: Spectrum =
                std::array::from_fn(|i| light[i] * 10f64.powf(stock.sensitivity[k][i]));
            let total: f64 = raw.iter().sum();
            raw.map(|w| w / total)
        });
        let expected: Vec<[f64; 3]> = reconstruct::spectra()
            .iter()
            .map(|r| weights.map(|w| w.iter().zip(r).map(|(w, r)| w * r).sum()))
            .collect();
        assert_eq!(
            exposure_table(film, &stock.sensitivity),
            expected,
            "{}",
            stock.id
        );
    }
}

/// 各层按标定光源归一（第 4.4 节）：平坦的光谱（中性灰节点）在任何标定光源下三层都正好是 1。
#[test]
fn gray_node_is_normalized() {
    let cmf = crate::film::spectral::cmf();
    let luminous: Spectrum = std::array::from_fn(|i| cmf[i][1].max(1e-12).log10());
    for film in [Illuminant::D55, Illuminant::Blackbody3200] {
        let table = exposure_table(film, &[luminous; 3]);
        let last = SIZE - 1;
        for v in table[reconstruct::node_index(0, last, last)] {
            assert!((v - 1.0).abs() < 1e-12, "{film:?}：{v}");
        }
    }
}

/// 分表接缝两边的颜色连续：两个最大分量只差一点点时，走两个分表的结果几乎相同。
#[test]
fn exposure_is_continuous_across_tables() {
    let model = data::first_pair();
    for third in [0.0, 0.03, 0.09, 0.1] {
        let on = negative_exposure(model, 0.0, [0.1, 0.1, third]);
        let red = negative_exposure(model, 0.0, [0.1 + 1e-12, 0.1, third]);
        let green = negative_exposure(model, 0.0, [0.1, 0.1 + 1e-12, third]);
        for layer in 0..3 {
            assert!((on[layer] - red[layer]).abs() < 1e-9);
            assert!((on[layer] - green[layer]).abs() < 1e-9);
        }
    }
}

/// 色域外（第 4.1 节第 2 条）：负分量逐个截到 0，色域内的颜色不动；三个分量都 ≤ 0 才是黑，亮度算出来是
/// 负数的纯蓝光照样曝光。
#[test]
fn negative_components_are_clamped() {
    for i in 0..10_000u32 {
        let x = [0, 1, 2].map(|k| -0.5 + 2.0 * uniform01(i * 3 + k));
        let mapped = gamut_map(x);
        for k in 0..3 {
            assert_eq!(mapped[k], if x[k] > 0.0 { x[k] } else { 0.0 }, "{x:?}");
        }
        assert_eq!(
            reference::normalize(mapped).is_none(),
            x.iter().all(|&v| v <= 0.0)
        );
    }
    let model = data::first_pair();
    let blue = [-0.05, -0.1, 0.8];
    assert!(reference::luminance(blue) < 0.0);
    let lit = negative_exposure(model, 0.0, blue);
    assert_eq!(lit, negative_exposure(model, 0.0, [0.0, 0.0, 0.8]));
    let black = negative_exposure(model, 0.0, [-0.1, 0.0, -0.3]);
    assert_eq!(black, negative_exposure(model, 0.0, [0.0; 3]));
    assert!((0..3).all(|k| lit[k] > black[k] + 1.0), "{lit:?} {black:?}");
}

/// 截零是连续的：分量从正到负穿过 0，三层曝光没有跳变，负的一侧不再变。
#[test]
fn exposure_is_continuous_across_zero() {
    let model = data::first_pair();
    for base in [[0.0, 0.3, 0.7], [0.5, 0.0, 0.2], [0.9, 0.4, 0.0]] {
        let k = base.iter().position(|&v| v == 0.0).unwrap();
        let shifted = |d: f64| {
            let mut x = base;
            x[k] += d;
            negative_exposure(model, 0.0, x)
        };
        let at_zero = shifted(0.0);
        assert_eq!(shifted(-1e-9), at_zero);
        assert_eq!(shifted(-0.4), at_zero);
        let above = shifted(1e-9);
        for layer in 0..3 {
            assert!((above[layer] - at_zero[layer]).abs() < 1e-7, "{base:?}");
        }
    }
}

/// 曝光表 65² 的双线性插值和“逐个颜色单独求解”的差（结果写进规格第 4.2 节）：看 |Δ lg E| 的最大值和
/// 99.9 百分位，分 sRGB 三角内外。平时不跑：
/// `cargo test -p komo-core --release --lib -- --ignored measure_exposure_table --nocapture`。
#[test]
#[ignore = "测量，结果写进规格第 4.2 节"]
fn measure_exposure_table_resolution() {
    let weights = reconstruct::color_weights();
    let to_srgb = mat_mul(
        &mat_inv(&rgb_to_xyz(SRGB_PRIMARIES, D65)),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    );
    let colors: Vec<[f64; 3]> = (0..100_000u32)
        .map(|n| [0, 1, 2].map(|k| uniform01(n * 3 + k)))
        .collect();
    // 逐个颜色求解时，分量下限和节点一样相对最大分量取。
    let solve = |rgb: [f64; 3]| -> Spectrum {
        let max = rgb.iter().copied().fold(0.0, f64::max);
        let floored = rgb.map(|v| v.max(NODE_FLOOR * max));
        reconstruct::solve(&weights, floored)
            .expect("有解")
            .spectrum
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let spectra: Vec<Spectrum> = std::thread::scope(|scope| {
        let workers: Vec<_> = colors
            .chunks(colors.len().div_ceil(threads))
            .map(|chunk| scope.spawn(|| chunk.iter().map(|&rgb| solve(rgb)).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    let superia = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/films/fujicolor-superia-xtra-400.toml"),
    )
    .unwrap();
    let superia = FilmStock::from_toml(&superia).unwrap();
    for stock in [data::portra(), &superia] {
        let label = &stock.id;
        let film = stock.exposure.unwrap().illuminant;
        let layers = exposure_weights(film, &stock.sensitivity);
        let table: Vec<[f64; 4]> = exposure_table(film, &stock.sensitivity)
            .into_iter()
            .map(|[r, g, b]| [r, g, b, 0.0])
            .collect();
        let (mut inside, mut outside) = (Vec::new(), Vec::new());
        for (&rgb, r) in colors.iter().zip(&spectra) {
            let n = reference::normalize(rgb).unwrap();
            let interpolated = reference::exposure_lookup(&table, n).map(|v| n.scale * v);
            let difference = (0..3)
                .map(|k| {
                    let exact: f64 = layers[k].iter().zip(r).map(|(w, r)| w * r).sum();
                    (exact.log10() - interpolated[k].log10()).abs()
                })
                .fold(0.0f64, f64::max);
            if mat_vec(&to_srgb, rgb).iter().all(|&v| v >= 0.0) {
                inside.push(difference);
            } else {
                outside.push(difference);
            }
        }
        for (gamut, values) in [("sRGB 内", &mut inside), ("sRGB 外", &mut outside)] {
            values.sort_by(f64::total_cmp);
            eprintln!(
                "{label}，{gamut}（{} 个）：|Δ lg E| 99.9% {:.4}，最大 {:.4}",
                values.len(),
                values[values.len() * 999 / 1000],
                values[values.len() - 1],
            );
        }
    }
}

/// 节点表第一次展开成光谱的耗时（只发生一次，见 `docs/measurements/`）。平时不跑，命令同上，名字换掉。
#[test]
#[ignore = "测量，结果写进 docs/measurements"]
fn measure_node_expansion() {
    let start = std::time::Instant::now();
    let weights = reconstruct::color_weights();
    let spectra: Vec<Spectrum> = reconstruct::nodes()
        .iter()
        .map(|node| reconstruct::spectrum(&weights, node))
        .collect();
    eprintln!(
        "{} 个节点展开成光谱：{:.1} ms",
        spectra.len(),
        start.elapsed().as_secs_f64() * 1e3
    );
}

/// 重新生成节点表。平时不跑；要跑（release 快得多）：
/// `cargo test -p komo-core --release --lib -- --ignored update_reconstruction_nodes --nocapture`。
/// 节点表是模型的一部分（D-22、D-28），改了等于改输出，金样图要跟着重新生成。
#[test]
#[ignore = "只在有意改变光谱重建时运行"]
fn update_reconstruction_nodes() {
    let solutions = reconstruct::solve_table();
    let nodes: Vec<Node> = solutions.iter().map(|s| s.node).collect();
    let weights = reconstruct::color_weights();
    let max = |values: &mut dyn Iterator<Item = f64>| values.fold(0.0f64, f64::max);
    eprintln!(
        "{} 个节点，牛顿法最多 {} 次，约束残差 {:.1e}，递推还原 |Δ ln r| {:.1e}，和仓库里的表差 {:.1e}",
        nodes.len(),
        solutions.iter().map(|s| s.iterations).max().unwrap(),
        max(&mut solutions.iter().map(|s| s.residual)),
        max(&mut solutions
            .iter()
            .map(|s| log_difference(&reconstruct::spectrum(&weights, &s.node), &s.spectrum))),
        max(&mut solutions
            .iter()
            .zip(reconstruct::spectra())
            .map(|(s, old)| log_difference(&s.spectrum, old))),
    );
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/film/reconstruct_nodes.bin");
    std::fs::write(&path, reconstruct::table_bytes(&nodes)).unwrap();
    eprintln!("写到 {}", path.display());
}
