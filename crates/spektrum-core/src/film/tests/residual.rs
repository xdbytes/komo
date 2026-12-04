//! 光谱重建的统计校正（规格第 4.6 节“要测的”）。

use std::time::Instant;

use super::data;
use crate::film::bw::{self, BwFilter};
use crate::film::jh::{self, Colorimetry, SIZE};
use crate::film::model::exposure_table;
use crate::film::residual::{
    self, FADE_DISTANCE, ResidualField, SKY_CHROMA_RAMP, SKY_CYAN_RAMP, SKY_DIRECTION,
    SKY_MAGENTA_RAMP, chromaticity, correct_nodes, fit, hull_distance, node_coordinates, sky_mask,
};
use crate::film::spectral::{self, COUNT, Spectrum};
use crate::input_transform::reference::{mat_inv, mat_vec};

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

/// 色度 `p` 的方向角（度，0–360），同 [`sky_mask`]。
fn direction(p: [f64; 2]) -> f64 {
    p[1].atan2(p[0]).to_degrees().rem_euclid(360.0)
}

/// 方向角 `angle`（度）、|p| = `r` 的色度。
fn at_direction(angle: f64, r: f64) -> [f64; 2] {
    let a = angle.to_radians();
    [r * a.cos(), r * a.sin()]
}

/// 天光颜色带的方向范围就是瑞利家族 (1 − α) + α(λ/550)^−n（n 1–4、α 0.3–1）的色度方向，取整到 0.1°：
/// 家族全在范围里，两端离范围的边都不到 0.1°。方向只由 n 定（α 只改 |p|）。家族在颜色带里全关（s = 1）。
#[test]
fn sky_band_covers_rayleigh_family() {
    let colorimetry = Colorimetry::new();
    let to_rgb = mat_inv(&colorimetry.rgb_to_xyz);
    let p_of = |r: &Spectrum| chromaticity(mat_vec(&to_rgb, colorimetry.xyz(r)));
    assert!(
        p_of(&[0.5; COUNT]).iter().all(|v| v.abs() < 1e-12),
        "平谱是中灰"
    );
    let (mut lo, mut hi, mut r_max) = (f64::MAX, f64::MIN, 0.0f64);
    for step in 0..=12 {
        let n = 1.0 + 0.25 * f64::from(step);
        for alpha in [0.3, 0.6, 1.0] {
            let sky: Spectrum = std::array::from_fn(|i| {
                (1.0 - alpha) + alpha * (spectral::lambda(i) / 550.0).powf(-n)
            });
            let p = p_of(&sky);
            lo = lo.min(direction(p));
            hi = hi.max(direction(p));
            r_max = r_max.max(p[0].hypot(p[1]));
            assert_eq!(sky_mask(p), 1.0, "n {n} α {alpha}：p {p:?}");
        }
    }
    eprintln!("瑞利家族：方向 {lo:.3}°–{hi:.3}°，|p| 最大 {r_max:.4}；颜色带 {SKY_DIRECTION:?}");
    assert!(lo >= SKY_DIRECTION[0] && lo - SKY_DIRECTION[0] < 0.1);
    assert!(hi <= SKY_DIRECTION[1] && SKY_DIRECTION[1] - hi < 0.1);
}

/// 颜色带的形状：方向范围里、彩度段以内是 1；往青、品红两侧和往高彩度各按斜坡线性降到 0；中灰、
/// 反方向（红橙）是 0。
#[test]
fn sky_mask_shape() {
    let [lo, hi] = SKY_DIRECTION;
    let mid = (lo + hi) / 2.0;
    let half = |r: [f64; 2]| (r[0] + r[1]) / 2.0;
    let close = |p: [f64; 2], want: f64| {
        let got = sky_mask(p);
        assert!((got - want).abs() < 1e-12, "p {p:?}：{got}，应是 {want}");
    };
    close([0.0, 0.0], 0.0);
    close(at_direction(mid, 0.1), 1.0);
    close(at_direction(lo, SKY_CHROMA_RAMP[0]), 1.0);
    close(at_direction(mid, half(SKY_CHROMA_RAMP)), 0.5);
    close(at_direction(mid, SKY_CHROMA_RAMP[1]), 0.0);
    close(at_direction(lo - SKY_CYAN_RAMP[0], 0.1), 1.0);
    close(at_direction(lo - half(SKY_CYAN_RAMP), 0.1), 0.5);
    close(at_direction(lo - SKY_CYAN_RAMP[1], 0.1), 0.0);
    close(at_direction(hi + SKY_MAGENTA_RAMP[0], 0.1), 1.0);
    close(at_direction(hi + half(SKY_MAGENTA_RAMP), 0.1), 0.5);
    close(at_direction(hi + SKY_MAGENTA_RAMP[1], 0.1), 0.0);
    close(
        at_direction(lo - half(SKY_CYAN_RAMP), half(SKY_CHROMA_RAMP)),
        0.25,
    );
    close(at_direction(mid - 180.0, 0.1), 0.0);
}

/// 颜色带全关（s = 1）的节点就是 JH 光谱本身（逐位）；部分关的节点仍校正过。皮肤（NIST 100 人）的色度上
/// s 都是 0，皮肤的校正一点不变（规格 4.6 第 6 步）。
#[test]
fn sky_band_nodes_keep_jh_spectrum() {
    let nodes = residual::node_reflectances();
    let base = jh::reflectances();
    let (mut full, mut partial) = (0, 0);
    for (j, (f, b)) in nodes.iter().zip(base).enumerate() {
        let (t, a, c) = node_coordinates(j);
        let s = sky_mask(chromaticity(jh::node_color(t, a, c)));
        if s == 1.0 {
            full += 1;
            assert_eq!(f, b, "节点 {:?}", node_coordinates(j));
        } else if s > 0.0 {
            partial += 1;
        }
    }
    eprintln!("颜色带全关的节点 {full} 个，部分关的 {partial} 个");
    assert!(full > 0 && partial > 0);
    let colorimetry = Colorimetry::new();
    let to_rgb = mat_inv(&colorimetry.rgb_to_xyz);
    let skin: Vec<[f64; 2]> = fit::parse(TRAINING)
        .iter()
        .filter(|s| s.skin)
        .map(|s| fit::residual(&colorimetry, &to_rgb, &s.reflectance).0)
        .collect();
    assert_eq!(skin.len(), 100);
    assert!(skin.iter().all(|&p| sky_mask(p) == 0.0), "皮肤不在颜色带里");
}

/// 冷光（8000–20000 K 黑体）下按 D65 白平衡拍的中性灰卡全落在颜色带里（s = 1）：拿色温、色调把它拉回中性时，
/// 调色温前的颜色不再被当成蓝色材料校正（规格 4.6“和白平衡”、第 6 步）。
#[test]
fn cold_gray_card_is_in_sky_band() {
    let colorimetry = Colorimetry::new();
    let to_rgb = mat_inv(&colorimetry.rgb_to_xyz);
    let cmf = spectral::cmf();
    for kelvin in [8000.0, 10000.0, 12000.0, 15000.0, 20000.0] {
        let light = spectral::blackbody(kelvin);
        let y: f64 = (0..COUNT).map(|i| light[i] * cmf[i][1]).sum();
        let xyz: [f64; 3] = std::array::from_fn(|k| {
            0.18 * (0..COUNT).map(|i| light[i] * cmf[i][k]).sum::<f64>() / y
        });
        let p = chromaticity(mat_vec(&to_rgb, xyz));
        eprintln!(
            "{kelvin} K：方向 {:.2}°，|p| {:.4}",
            direction(p),
            p[0].hypot(p[1])
        );
        assert_eq!(sky_mask(p), 1.0, "{kelvin} K");
    }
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
