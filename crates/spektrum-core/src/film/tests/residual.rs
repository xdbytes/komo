//! 光谱重建的统计校正（规格第 4.6 节“要测的”）。

use std::time::Instant;

use super::data;
use crate::film::bw::{self, BwFilter};
use crate::film::jh::{self, Colorimetry, SIZE};
use crate::film::model::exposure_table;
use crate::film::residual::{
    self, FADE_DISTANCE, ResidualField, chromaticity, correct_nodes, fit, hull_distance,
    node_coordinates,
};
use crate::film::spectral::{COUNT, Spectrum};

/// 训练数据：仓库的 `data/reconstruction/training.csv`（1688 条，来源和许可见那里的 README）。
const TRAINING: &str = include_str!("../../../../../data/reconstruction/training.csv");

/// 重新拟合的 β 和仓库里的最大差，相对 β 的最大绝对值：拟合要算 ln，各平台的数学库只差最后几位。
const MAX_REFIT_BETA: f64 = 1e-9;
/// 重新拟合的凸包顶点和仓库里的最大差（色度单位）：只有加减乘除，同一平台上逐位相同。
const MAX_REFIT_HULL: f64 = 1e-12;
/// 校正后节点颜色的变化（D65 下的 ΔE76）上限：拉回、裁剪交替三轮，实测最大 4.9 × 10⁻⁵（两轮时色域边上的
/// 节点 0.013）；比 JH 系数表可达节点的往返误差（第 4.1 节，≤ 0.01）小两个量级以上，留出各平台数学库的差。
const MAX_COLOR_SHIFT: f64 = 1e-3;

/// 仓库里的系数就是从训练数据拟合出来的：重新拟合，β 和凸包都对得上。数据和条数也照 README。
#[test]
fn residual_field_matches_training_data() {
    let samples = fit::parse(TRAINING);
    assert_eq!(samples.len(), 1688);
    assert_eq!(samples.iter().filter(|s| s.skin).count(), 100);
    assert!(
        samples
            .iter()
            .all(|s| s.reflectance.iter().all(|v| (0.0..=1.0).contains(v))),
        "反射率都在 [0, 1] 里"
    );
    let refit = fit::fit(&samples);
    let stored = residual::field();
    let scale = stored
        .beta
        .iter()
        .flatten()
        .fold(0.0f64, |m, v| m.max(v.abs()));
    let beta_diff = refit
        .beta
        .iter()
        .flatten()
        .zip(stored.beta.iter().flatten())
        .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
    eprintln!("重新拟合：β 最大差 {beta_diff:.2e}（β 最大绝对值 {scale:.3}）");
    assert!(
        beta_diff <= MAX_REFIT_BETA * scale,
        "β 和训练数据对不上，见 film/residual.rs 开头"
    );
    assert_eq!(refit.hull.len(), stored.hull.len(), "凸包顶点数");
    for (a, b) in refit.hull.iter().zip(&stored.hull) {
        assert!(
            (a[0] - b[0]).abs() <= MAX_REFIT_HULL && (a[1] - b[1]).abs() <= MAX_REFIT_HULL,
            "凸包顶点 {a:?} 和仓库里的 {b:?}"
        );
    }
}

/// 中灰节点严格不变（三个分表各一个，第 4.6 节：中灰处特征都是 0），曝光表里中灰仍正好是 α₀。
#[test]
fn gray_nodes_are_unchanged() {
    let last = SIZE - 1;
    for t in 0..3 {
        let j = jh::node_index(t, last, last);
        assert_eq!(chromaticity(jh::node_color(t, last, last)), [0.0, 0.0]);
        assert_eq!(residual::node_reflectances()[j], jh::reflectances()[j]);
    }
    assert!(
        residual::field()
            .log_residual([0.0, 0.0])
            .iter()
            .all(|&v| v == 0.0)
    );
}

/// 分表相接的边上，同一个颜色的两个节点校正后仍逐位相同，跨分表时曝光连续。
#[test]
fn seam_nodes_are_identical() {
    let nodes = residual::node_reflectances();
    let last = SIZE - 1;
    for t in 0..3 {
        for b in 0..SIZE {
            assert_eq!(
                nodes[jh::node_index(t, last, b)],
                nodes[jh::node_index((t + 1) % 3, b, last)],
                "分表 {t} 第 {b} 行"
            );
        }
    }
}

/// 校正后的光谱还是反射率（在 [0, 1] 里），节点颜色几乎不变（拉回颜色，只有裁剪会再动一点）。
#[test]
fn correction_keeps_node_color() {
    let colorimetry = Colorimetry::new();
    let nodes = residual::node_reflectances();
    let mut worst = (0.0f64, 0);
    let mut clipped = 0;
    let mut changed = 0;
    for (j, (f, base)) in nodes.iter().zip(jh::reflectances()).enumerate() {
        assert!(
            f.iter().all(|v| (0.0..=1.0).contains(v)),
            "节点 {j} 出了 [0, 1]"
        );
        if f != base {
            changed += 1;
        }
        if f.iter().any(|&v| v == 0.0 || v == 1.0) {
            clipped += 1;
        }
        let a = colorimetry.lab(colorimetry.xyz(f));
        let b = colorimetry.lab(colorimetry.xyz(base));
        let shift = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        if shift > worst.0 {
            worst = (shift, j);
        }
    }
    eprintln!(
        "{} 个节点：校正过 {changed} 个，碰到 [0, 1] 边的 {clipped} 个；颜色变化最大 ΔE76 {:.2e}（节点 {:?}）",
        nodes.len(),
        worst.0,
        node_coordinates(worst.1)
    );
    assert!(worst.0 <= MAX_COLOR_SHIFT);
}

/// 凸包外的淡出：凸包里权重是 1；从最长的边往外走 d，权重是 1 − d / 0.2，走出 0.2 以后是 0，场也是 0。
#[test]
fn field_fades_outside_hull() {
    let field = residual::field();
    let hull = &field.hull;
    let n = hull.len();
    let (a, b) = (0..n)
        .map(|i| (hull[i], hull[(i + 1) % n]))
        .max_by(|x, y| {
            let len = |(a, b): &([f64; 2], [f64; 2])| (b[0] - a[0]).hypot(b[1] - a[1]);
            len(x).total_cmp(&len(y))
        })
        .expect("凸包有边");
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let len = (b[0] - a[0]).hypot(b[1] - a[1]);
    let outward = [(b[1] - a[1]) / len, -(b[0] - a[0]) / len];
    let at = |d: f64| [mid[0] + d * outward[0], mid[1] + d * outward[1]];
    // 凸包里面是 1；边上（中点算出来差最后一位）也是 1。
    let inside = hull.iter().fold([0.0, 0.0], |c, v| {
        [c[0] + v[0] / n as f64, c[1] + v[1] / n as f64]
    });
    assert_eq!(field.weight(inside), 1.0);
    assert!((field.weight(mid) - 1.0).abs() < 1e-12);
    for d in [0.05, 0.1, 0.15] {
        assert!((hull_distance(hull, at(d)) - d).abs() < 1e-12);
        assert!((field.weight(at(d)) - (1.0 - d / FADE_DISTANCE)).abs() < 1e-12);
    }
    assert_eq!(field.weight(at(0.3)), 0.0);
    assert!(field.log_residual(at(0.3)).iter().all(|&v| v == 0.0));
}

/// `residual_field.bin` 的读写互逆；字节数不对时拒绝。
#[test]
fn field_bytes_round_trip() {
    let field = residual::field();
    let bytes = field.to_bytes();
    assert_eq!(ResidualField::from_bytes(&bytes).as_ref(), Some(field));
    assert!(ResidualField::from_bytes(&bytes[..bytes.len() - 8]).is_none());
    assert!(ResidualField::from_bytes(&bytes[..bytes.len() - 1]).is_none());
    assert!(ResidualField::from_bytes(&bytes[..residual::FEATURES * COUNT * 8]).is_none());
}

/// 重新拟合系数。平时不跑；要跑（release 快得多）：
/// `cargo test -p spektrum-core --release --lib -- --ignored update_residual_field --nocapture`。
/// 系数是模型的一部分（D-22），改了就是改输出：金样图、`data/validation/chain.toml` 要跟着重新生成。
#[test]
#[ignore = "只在有意改变光谱重建的统计校正时运行"]
fn update_residual_field() {
    let samples = fit::parse(TRAINING);
    let field = fit::fit(&samples);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/film/residual_field.bin");
    std::fs::write(&path, field.to_bytes()).unwrap();
    // 训练集上的对数残差（加权均方根）：拟合前、拟合后。
    let colorimetry = Colorimetry::new();
    let to_rgb = crate::input_transform::reference::mat_inv(&colorimetry.rgb_to_xyz);
    let weights = fit::weights(&samples);
    let (mut before, mut after, mut total) = (0.0, 0.0, 0.0);
    for (s, w) in samples.iter().zip(&weights) {
        let (p, g) = fit::residual(&colorimetry, &to_rgb, &s.reflectance);
        let predicted = field.log_residual(p);
        for i in 0..COUNT {
            before += w * g[i] * g[i];
            after += w * (g[i] - predicted[i]).powi(2);
        }
        total += w * COUNT as f64;
    }
    eprintln!(
        "{} 条（皮肤 {}），凸包 {} 个顶点；训练集对数残差的加权均方根 {:.4} → {:.4}；写到 {}",
        samples.len(),
        samples.iter().filter(|s| s.skin).count(),
        field.hull.len(),
        (before / total).sqrt(),
        (after / total).sqrt(),
        path.display()
    );
}

fn percentile(values: &mut [f64], q: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values[((values.len() as f64 * q).ceil() as usize)
        .saturating_sub(1)
        .min(values.len() - 1)]
}

/// 规格 4.6 的曝光表诊断（结果写进规格）：校正前后 Portra 400 三层、Tri-X 无滤镜那张的 |Δ lg T|，
/// 分凸包里、外；校正全部节点的耗时。
/// `cargo test -p spektrum-core --release --lib -- --ignored measure_residual_table --nocapture`。
#[test]
#[ignore = "测量，结果写进规格第 4.6 节"]
fn measure_residual_table() {
    let field = residual::field();
    let start = Instant::now();
    let corrected = correct_nodes(field);
    let elapsed = start.elapsed();
    eprintln!(
        "校正 {} 个节点用 {:.1} ms",
        corrected.len(),
        elapsed.as_secs_f64() * 1e3
    );
    let base = jh::reflectances();
    let weights = |j: usize| {
        field.weight(chromaticity({
            let (t, a, b) = node_coordinates(j);
            jh::node_color(t, a, b)
        }))
    };
    let portra = data::portra();
    let film = portra.exposure.unwrap().illuminant;
    let after = exposure_table(film, &portra.sensitivity);
    let layer_weights = crate::film::model::exposure_weights(film, &portra.sensitivity);
    let mut inside: Vec<f64> = Vec::new();
    let mut fading: Vec<f64> = Vec::new();
    for (j, row) in after.iter().enumerate() {
        let before: [f64; 3] = layer_weights.map(|w| (0..COUNT).map(|i| w[i] * base[j][i]).sum());
        let diff = (0..3)
            .map(|k| (row[k].log10() - before[k].log10()).abs())
            .fold(0.0f64, f64::max);
        if weights(j) == 1.0 {
            inside.push(diff);
        } else {
            fading.push(diff);
        }
    }
    for (label, values) in [("凸包里", &mut inside), ("凸包外（淡出）", &mut fading)] {
        if values.is_empty() {
            eprintln!("Portra 400，{label}：没有节点");
            continue;
        }
        let max = percentile(values, 1.0);
        eprintln!(
            "Portra 400，{label} {} 个节点：三层 |Δ lg T| 最大 {max:.3}、99% {:.3}、中位 {:.3}",
            values.len(),
            percentile(values, 0.99),
            percentile(values, 0.5)
        );
    }
    let tri_x = data::tri_x();
    let film = tri_x.exposure.unwrap().illuminant;
    let tau = [bw::filter_transmittance(tri_x, BwFilter::None); 5];
    let table = bw::bw_exposure_tables(film, &tri_x.sensitivity[0], &tau);
    let raw: Spectrum =
        std::array::from_fn(|i| film.spectrum()[i] * 10f64.powf(tri_x.sensitivity[0][i]));
    let total: f64 = raw.iter().sum();
    let mut diffs: Vec<f64> = (0..base.len())
        .map(|j| {
            let before: f64 = (0..COUNT).map(|i| raw[i] / total * base[j][i]).sum();
            (table[j][0].log10() - before.log10()).abs()
        })
        .collect();
    eprintln!(
        "Tri-X 无滤镜：|Δ lg T| 最大 {:.3}、99% {:.3}、中位 {:.3}",
        percentile(&mut diffs, 1.0),
        percentile(&mut diffs, 0.99),
        percentile(&mut diffs, 0.5)
    );
}
