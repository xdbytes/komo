//! L1 负片曝光：光谱重建的系数表和曝光表（规格第 4.1 节“要测的”）。

use super::data;
use crate::display_encode::reference::uniform01;
use crate::film::jh::{self, ALPHA0, Colorimetry, SIZE};
use crate::film::model::exposure_table;
use crate::film::reference::{self, gamut_map, luminance, negative_exposure};
use crate::film::spectral::{COUNT, Spectrum};
use crate::film::{FilmModel, Illuminant, SceneLight};
use crate::input_transform::reference::{
    D65, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// 规格 4.1：可达的节点往返误差（ΔE76）不超过 0.01。
const MAX_ROUND_TRIP: f64 = 0.01;

/// 到不了的节点：Rec.2020 的绿、蓝原色本身（分表 1、2 的 u = v = 0）。原色在光谱轨迹上，平滑的反射率
/// 到不了，系数一路变大（|c| ~ 10⁴）。实测 ΔE76 0.107、0.080（2026-11-23）。
const UNREACHABLE: [(usize, usize, usize); 2] = [(1, 0, 0), (2, 0, 0)];

/// 节点的往返误差：除了两个原色，都 ≤ 0.01；两个原色也不远（< 0.2）。
#[test]
fn node_round_trip() {
    let table = jh::coefficients();
    let colorimetry = Colorimetry::new();
    let mut worst = (0.0f64, (0, 0, 0));
    let mut unreachable = Vec::new();
    for t in 0..3 {
        for b in 0..SIZE {
            for a in 0..SIZE {
                let error =
                    colorimetry.round_trip(table[jh::node_index(t, a, b)], jh::node_color(t, a, b));
                if error > MAX_ROUND_TRIP {
                    unreachable.push(((t, a, b), error));
                } else if error > worst.0 {
                    worst = (error, (t, a, b));
                }
            }
        }
    }
    eprintln!(
        "系数表往返误差：可达的节点最大 {:.2e}（分表、u、v 下标 {:?}），到不了的 {unreachable:?}",
        worst.0, worst.1
    );
    assert_eq!(
        unreachable.iter().map(|u| u.0).collect::<Vec<_>>(),
        UNREACHABLE
    );
    assert!(unreachable.iter().all(|u| u.1 < 0.2));
}

/// 分表相接的边上（两个分量相等），同一个颜色在两个分表里的节点系数逐位相同；中灰是解析解。
#[test]
fn seams_are_identical() {
    let table = jh::coefficients();
    let last = SIZE - 1;
    for t in 0..3 {
        for b in 0..SIZE {
            assert_eq!(
                jh::node_color(t, last, b),
                jh::node_color((t + 1) % 3, b, last)
            );
            assert_eq!(
                table[jh::node_index(t, last, b)],
                table[jh::node_index((t + 1) % 3, b, last)],
                "分表 {t} 的 (64, {b})"
            );
        }
        assert_eq!(
            table[jh::node_index(t, last, last)],
            jh::gray_coefficients()
        );
    }
    let flat = jh::reflectance(jh::gray_coefficients());
    assert!(flat.iter().all(|f| (f - ALPHA0).abs() < 1e-15));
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
            let a = negative_exposure(model, SceneLight::Matched, 0.0, x);
            let b = negative_exposure(model, SceneLight::Matched, 0.0, x.map(|v| v * k));
            let c = negative_exposure(model, SceneLight::Matched, f64::log2(k), x);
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
        let log_h = negative_exposure(model, SceneLight::Matched, 0.0, [gray; 3]);
        let expected = model.log_h_ref + (gray / 0.18f64).log10();
        for layer in log_h {
            assert!((layer - expected).abs() < 1e-12, "{gray}：{log_h:?}");
        }
    }
    // 黑：E 取下限 10⁻¹⁰。
    let black = negative_exposure(model, SceneLight::Matched, 0.0, [0.0; 3]);
    assert!((black[0] - (-10.0 + model.log_h_ref - 0.18f64.log10())).abs() < 1e-12);
}

/// 匹配胶片就是规格 4.4 的表：直接按定义（没有亮度比那一项）算的表逐位相同；选和标定光源相同的那一项也
/// 逐位相同（第 4.5 节）。
#[test]
fn matched_light_is_bit_identical() {
    for (stock, same) in [
        (data::portra(), SceneLight::D55),
        (data::vision3_500t(), SceneLight::Blackbody3200),
    ] {
        let film = stock.exposure.unwrap().illuminant;
        let light = film.spectrum();
        let weights: [Spectrum; 3] = std::array::from_fn(|k| {
            let raw: Spectrum =
                std::array::from_fn(|i| light[i] * 10f64.powf(stock.sensitivity[k][i]));
            let total: f64 = raw.iter().sum();
            raw.map(|w| w / total)
        });
        let expected: Vec<[f64; 3]> = jh::coefficients()
            .iter()
            .map(|&c| {
                let f = jh::reflectance(c);
                weights.map(|w| w.iter().zip(&f).map(|(w, f)| w * f).sum())
            })
            .collect();
        let table = |light| exposure_table(film, &stock.sensitivity, light);
        assert_eq!(table(SceneLight::Matched), expected, "{}", stock.id);
        assert_eq!(table(same), expected, "{}", stock.id);
    }
}

/// 场景光源错配时中灰的三层偏移（第 4.5 节）。参考值是审计复核时另写的程序算的（D55 的中灰对 3200 K，
/// 感光度、数表相同），三位小数。
#[test]
fn mismatched_light_shifts_layers() {
    for (stock, light, expected) in [
        (
            data::vision3_500t(),
            SceneLight::D55,
            [-0.162, 0.054, 0.342],
        ),
        (
            data::vision3_200t(),
            SceneLight::D55,
            [-0.163, 0.049, 0.345],
        ),
        (
            data::portra(),
            SceneLight::Blackbody3200,
            [0.159, -0.071, -0.348],
        ),
    ] {
        let model = FilmModel::build(stock, data::portra_endura()).unwrap();
        for gray in [0.18, 0.02] {
            let shift = |light| negative_exposure(&model, light, 0.0, [gray; 3]);
            let (matched, mismatched) = (shift(SceneLight::Matched), shift(light));
            let delta: [f64; 3] = std::array::from_fn(|k| mismatched[k] - matched[k]);
            eprintln!("{} → {}：{delta:.4?}（{expected:?}）", stock.id, light.id());
            for k in 0..3 {
                assert!((delta[k] - expected[k]).abs() <= 0.0015, "{delta:?}");
            }
        }
    }
}

/// 亮度对齐（第 4.5 节）：感光度正好是 ȳ 的“全色片”在任何光源下曝光都不变；换光源不等于改曝光。
#[test]
fn light_is_aligned_by_luminance() {
    let cmf = crate::film::spectral::cmf();
    let luminous: Spectrum = std::array::from_fn(|i| cmf[i][1].max(1e-12).log10());
    for film in [Illuminant::D55, Illuminant::Blackbody3200] {
        for light in SceneLight::ALL {
            let table = exposure_table(film, &[luminous; 3], light);
            let last = SIZE - 1;
            let gray = table[jh::node_index(0, last, last)];
            for v in gray {
                assert!((v / ALPHA0 - 1.0).abs() < 1e-12, "{film:?} {light:?}：{v}");
            }
        }
    }
}

/// 分表接缝两边的颜色连续：两个最大分量只差一点点时，走两个分表的结果几乎相同。
#[test]
fn exposure_is_continuous_across_tables() {
    let model = data::first_pair();
    for third in [0.0, 0.03, 0.09, 0.1] {
        let on = negative_exposure(model, SceneLight::Matched, 0.0, [0.1, 0.1, third]);
        let red = negative_exposure(model, SceneLight::Matched, 0.0, [0.1 + 1e-12, 0.1, third]);
        let green = negative_exposure(model, SceneLight::Matched, 0.0, [0.1, 0.1 + 1e-12, third]);
        for layer in 0..3 {
            assert!((on[layer] - red[layer]).abs() < 1e-9);
            assert!((on[layer] - green[layer]).abs() < 1e-9);
        }
    }
}

/// 色域外映射（第 4.1 节第 2 条）保持亮度，结果的分量都 ≥ 0，色域内的颜色不动；Y ≤ 0 当成黑。
#[test]
fn gamut_mapping_keeps_luminance() {
    for i in 0..10_000u32 {
        let x = [0, 1, 2].map(|k| -0.5 + 2.0 * uniform01(i * 3 + k));
        let y = luminance(x);
        match gamut_map(x) {
            Some(mapped) => {
                assert!(y > 0.0);
                assert!(mapped.iter().all(|&v| v >= 0.0), "{x:?} → {mapped:?}");
                assert!((luminance(mapped) - y).abs() < 1e-12, "{x:?}");
                if x.iter().all(|&v| v >= 0.0) {
                    assert_eq!(mapped, x);
                }
            }
            None => assert!(y <= 0.0),
        }
    }
    assert_eq!(gamut_map([-1.0, 0.1, 0.1]), None);
}

/// 规格 4.2 实验 3 用真的 CIE 数表重测（2026-11-23，结果写进规格第 4.2 节）：曝光表 65² 的双线性插值
/// 和“逐个颜色单独求解系数”的差，看 |Δ lg E| 的最大值和 99.9 百分位，分 sRGB 三角内外；胶片是
/// Portra 400（D55）。平时不跑：`cargo test -p spektrum-core --release --lib -- --ignored measure_exposure_table --nocapture`。
#[test]
#[ignore = "测量，结果写进规格第 4.2 节"]
fn measure_exposure_table_resolution() {
    let colorimetry = Colorimetry::new();
    let negative = data::portra();
    let model = data::first_pair();
    let light = negative.exposure.unwrap().illuminant.spectrum();
    let weights: [Spectrum; 3] = std::array::from_fn(|k| {
        let raw: Spectrum =
            std::array::from_fn(|i| light[i] * 10f64.powf(negative.sensitivity[k][i]));
        let total: f64 = raw.iter().sum();
        raw.map(|w| w / total)
    });
    let to_srgb = mat_mul(
        &mat_inv(&rgb_to_xyz(SRGB_PRIMARIES, D65)),
        &rgb_to_xyz(REC2020_PRIMARIES, D65),
    );
    let table = jh::coefficients();
    let mut inside = Vec::new();
    let mut outside = Vec::new();
    let mut failed = 0;
    for n in 0..60_000u32 {
        let t = (n % 3) as usize;
        let (u, v) = (uniform01(n * 2 + 7), uniform01(n * 2 + 8));
        let mut rgb = [0.0; 3];
        rgb[t] = ALPHA0;
        rgb[(t + 1) % 3] = ALPHA0 * u;
        rgb[(t + 2) % 3] = ALPHA0 * v;
        let last = (SIZE - 1) as f64;
        let nearest =
            table[jh::node_index(t, (u * last).round() as usize, (v * last).round() as usize)];
        let (c, error) = jh::fit_node(&colorimetry, rgb, nearest);
        if error > MAX_ROUND_TRIP {
            failed += 1;
            continue;
        }
        let f = jh::reflectance(c);
        let exact: [f64; 3] = weights.map(|w| (0..COUNT).map(|i| w[i] * f[i]).sum());
        let n = reference::normalize(rgb).unwrap();
        let table_value = reference::exposure_lookup(model.exposure.get(SceneLight::Matched), n);
        let difference = (0..3)
            .map(|k| (exact[k].log10() - table_value[k].log10()).abs())
            .fold(0.0f64, f64::max);
        if mat_vec(&to_srgb, rgb).iter().all(|&v| v >= 0.0) {
            inside.push(difference);
        } else {
            outside.push(difference);
        }
    }
    for (label, values) in [
        ("sRGB 三角内", &mut inside),
        ("sRGB 外、Rec.2020 内", &mut outside),
    ] {
        values.sort_by(f64::total_cmp);
        let p999 = values[(values.len() as f64 * 0.999) as usize];
        eprintln!(
            "曝光表 65²，{label}（{} 个）：|Δ lg E| 最大 {:.2e}，99.9% {:.2e}",
            values.len(),
            values[values.len() - 1],
            p999
        );
    }
    eprintln!("单独求解往返误差超过 0.01 的颜色 {failed} 个（没算进去）");
}

/// 重新生成系数表。平时不跑；要跑（release 快得多）：
/// `cargo test -p spektrum-core --release --lib -- --ignored update_jh_coefficients`。
/// 系数表是模型的一部分（D-22、D-28），改了等于改输出，金样图要跟着重新生成。
#[test]
#[ignore = "只在有意改变光谱重建时运行"]
fn update_jh_coefficients() {
    let table = jh::fit_table();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/film/jh_coefficients.bin");
    std::fs::write(&path, jh::table_bytes(&table)).unwrap();
    eprintln!("{} 个节点，写到 {}", table.len(), path.display());
}
