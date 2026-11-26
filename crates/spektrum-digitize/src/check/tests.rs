use std::path::Path;

use super::*;
use crate::recipe::{CheckFacts, Light};

fn curve(f: impl Fn(f64) -> f64, from: f64, to: f64) -> Vec<[f64; 2]> {
    let mut points = Vec::new();
    let mut x = from;
    while x <= to + 1e-9 {
        points.push([x, f(x)]);
        x += 1.0;
    }
    points
}

fn facts(series: &str, speed: f64, light: Option<Light>) -> CheckFacts {
    CheckFacts {
        series: series.to_string(),
        speed: Some(speed),
        speed_text: None,
        light,
        light_text: None,
        dyes_peak_normalized: true,
        has_fourth_layer: false,
        curve_direction: CurveDirection::Rising,
        sensitivity_criterion: None,
        bw_curve: None,
        bw_sensitivity: None,
        filter_factors: Default::default(),
        filter_factors_text: None,
        iso_range: Default::default(),
        iso_range_text: None,
    }
}

fn figure(id: &str, x_quantity: &str, curves: Vec<(&str, Vec<[f64; 2]>)>) -> Figure {
    Figure {
        id: id.to_string(),
        x_quantity: x_quantity.to_string(),
        y_unit: String::new(),
        annotations: Vec::new(),
        curves: curves
            .into_iter()
            .map(|(n, p)| (n.to_string(), p))
            .collect(),
        bitmap: Vec::new(),
    }
}

#[test]
fn curve_tools() {
    let points = [[0.0, 0.0], [1.0, 2.0], [1.0, 3.0], [3.0, 4.0]];
    assert_eq!(value_at(&points, 0.5), Some(1.0));
    assert_eq!(value_at(&points, 2.0), Some(3.5));
    assert_eq!(value_at(&points, -0.1), None);
    assert_eq!(value_at(&points, 3.1), None);
    assert_eq!(crossing(&points, 2.5), Some(1.0));
    assert_eq!(crossing(&points, 3.5), Some(2.0));
    assert_eq!(backtrack(&points), 0.0);
    assert_eq!(backtrack(&[[0.0, 0.0], [2.0, 0.0], [1.5, 0.0]]), 0.5);
    let csv = "curve,x,y\na,1,2\na,2,3\nb,1,5\n";
    let curves = read_csv(csv).unwrap();
    assert_eq!(curves.len(), 2);
    assert_eq!(curves[0].1, vec![[1.0, 2.0], [2.0, 3.0]]);
    assert!(read_csv("curve,x,y\na,1\n").is_err());
}

#[test]
fn least_squares_recovers_coefficients() {
    let a: Vec<f64> = (0..50).map(|i| (i as f64 * 0.3).sin()).collect();
    let b: Vec<f64> = (0..50).map(|i| (i as f64 * 0.11).cos()).collect();
    let target: Vec<f64> = a.iter().zip(&b).map(|(x, y)| 0.7 * x - 1.3 * y).collect();
    let c = least_squares(&[a.clone(), b], &target).unwrap();
    assert!(
        (c[0] - 0.7).abs() < 1e-12 && (c[1] + 1.3).abs() < 1e-12,
        "{c:?}"
    );
    assert!(least_squares(&[a.clone(), a], &target).is_none());
}

/// CIE 的元数据给了 D55 数表的校验值：两列的和是 52380 和 7276.149。
#[test]
fn d55_table_matches_cie_checksums() {
    let lambdas: u32 = (0..d55::SPD.len() as u32)
        .map(|i| d55::LAMBDA_MIN + i * d55::STEP)
        .sum();
    assert_eq!(lambdas, 52380);
    let total: f64 = d55::SPD.iter().sum();
    assert!((total - 7276.149).abs() < 1e-9, "{total}");
    // 第 26 行（从 1 数）是 425 nm、69.746。
    assert_eq!(light_power(Light::D55, 425.0), 69.746);
    assert_eq!(
        light_power(Light::D55, 427.5),
        (69.746 + d55::SPD[26]) / 2.0
    );
    assert_eq!(light_power(Light::D55, 290.0), 0.0);
    // 3200 K 的黑体峰值在 2898/3200 μm ≈ 906 nm，可见光里一路上升。
    assert!(planck(3200.0, 780.0) > planck(3200.0, 550.0));
    assert!(planck(3200.0, 550.0) > planck(3200.0, 400.0));
}

/// 感光度 s(λ) = k·V(λ)（cm²/erg）的层：1 lx·s 的光按定义满足 Σ H(λ) V(λ) Δλ = 10³/Km erg/cm²，
/// 所以有效曝光是 k·10³/Km，和光源无关。取 k = Km/10³，任何光源下 1 lx·s 正好到达规定密度，lg H = 0。
#[test]
fn sensitivity_proportional_to_v_needs_one_lux_second() {
    let sensitivity = curve(
        |l| (v_lambda(l as u32) * KM / 1e3).log10(),
        f64::from(LAMBDA_FROM),
        f64::from(LAMBDA_TO),
    );
    for light in [Light::D55, Light::Tungsten3200] {
        let lg_h = log_exposure_for_criterion(&sensitivity, light);
        assert!(lg_h.abs() < 1e-12, "{light:?}: {lg_h}");
    }
    // 感光度整体高 1（印错一位），lg H 低 1。
    let shifted: Vec<[f64; 2]> = sensitivity.iter().map(|p| [p[0], p[1] + 1.0]).collect();
    let lg_h = log_exposure_for_criterion(&shifted, Light::D55);
    assert!((lg_h + 1.0).abs() < 1e-12, "{lg_h}");
}

fn gaussian(center: f64, width: f64) -> impl Fn(f64) -> f64 {
    move |l| (-((l - center) / width).powi(2) / 2.0).exp()
}

/// 合成的染料：中灰按三种染料加最小密度合成时通过并量回系数；中灰画错时不通过。
#[test]
fn mtf_layer_order_catches_swapped_labels() {
    // 洛伦兹形的光学 MTF：半径越大，高频越低（红层最大）。
    let mtf = |r_um: f64| {
        move |f: f64| 100.0 / (1.0 + (2.0 * std::f64::consts::PI * r_um * 1e-3 * f).powi(2))
    };
    let sheet = |red: f64, blue: f64| Datasheet {
        id: "test".to_string(),
        facts: None,
        figures: vec![figure(
            "mtf",
            "spatial_frequency",
            vec![
                ("red", curve(mtf(red), 2.0, 80.0)),
                ("green", curve(mtf(3.4), 2.0, 80.0)),
                ("blue", curve(mtf(blue), 2.0, 80.0)),
            ],
        )],
    };
    let right = mtf_layer_order(&sheet(5.0, 3.0)).unwrap();
    assert!(right.passed, "{:?}", right.measured);
    let swapped = mtf_layer_order(&sheet(3.0, 5.0)).unwrap();
    assert!(!swapped.passed, "{:?}", swapped.measured);
    // 只有单条 visual 的不查。
    let visual = Datasheet {
        id: "test".to_string(),
        facts: None,
        figures: vec![figure(
            "mtf",
            "spatial_frequency",
            vec![("visual", curve(mtf(3.0), 2.0, 80.0))],
        )],
    };
    assert!(mtf_layer_order(&visual).is_none());
}

#[test]
fn neutral_fit_recovers_amounts() {
    let dyes = |neutral: Vec<[f64; 2]>| Datasheet {
        id: "synthetic".to_string(),
        facts: Some(facts("s", 100.0, None)),
        figures: vec![figure(
            "spectral_dye_density",
            "wavelength",
            vec![
                ("yellow", curve(gaussian(445.0, 25.0), 400.0, 750.0)),
                ("magenta", curve(gaussian(545.0, 30.0), 400.0, 750.0)),
                ("cyan", curve(gaussian(680.0, 45.0), 400.0, 750.0)),
                ("midscale_neutral", neutral),
                ("minimum_density", curve(|l| 0.8 - l / 1000.0, 400.0, 750.0)),
            ],
        )],
    };
    let good = curve(
        |l| {
            0.6 * gaussian(445.0, 25.0)(l)
                + 0.7 * gaussian(545.0, 30.0)(l)
                + 0.65 * gaussian(680.0, 45.0)(l)
                + 0.8
                - l / 1000.0
        },
        400.0,
        750.0,
    );
    let sheet = dyes(good.clone());
    let outcome = neutral_vs_dyes(&sheet).unwrap();
    assert!(outcome.passed, "{outcome:?}");
    assert!((outcome.measured["yellow"] - 0.6).abs() < 1e-4);
    assert!((outcome.measured["cyan"] - 0.65).abs() < 1e-4);
    assert!((outcome.measured["free_dmin_coefficient"] - 1.0).abs() < 1e-4);
    assert!(dye_peaks(&sheet).unwrap().passed);
    // 中灰多出一个 580 nm 的峰（例如认错了曲线）。
    let bad: Vec<[f64; 2]> = good
        .iter()
        .map(|p| [p[0], p[1] + 0.2 * gaussian(580.0, 15.0)(p[0])])
        .collect();
    assert!(!neutral_vs_dyes(&dyes(bad)).unwrap().passed);
}

/// 合成的负片：三层的感光度都正比于 V(λ)，1 lx·s 到达规定密度；特性曲线在 lg H = 0 处到达
/// D-min + 0.2 时通过；横轴错一个 lg 单位（印错刻度）时不通过；三层错开时平衡不通过。
#[test]
fn sensitivity_matches_characteristic() {
    let layer = |shift: f64| {
        curve(
            move |l| (v_lambda(l as u32) * KM / 1e3).log10() + shift,
            380.0,
            700.0,
        )
    };
    let characteristic = |offsets: [f64; 3]| {
        figure(
            "characteristic",
            "log_exposure",
            ["red", "green", "blue"]
                .iter()
                .zip(offsets)
                .map(|(n, o)| {
                    // 直线 D = 0.3 + 0.6 (lg H − o)，D-min 0.3 在 lg H = o − 0.5 以下。
                    let points = (0..=60)
                        .map(|i| {
                            let x = -3.0 + i as f64 * 0.1;
                            [x, 0.3 + (0.6 * (x - o + 0.5)).max(0.0)]
                        })
                        .collect();
                    (*n, points)
                })
                .collect(),
        )
    };
    let sheet = |offsets: [f64; 3]| Datasheet {
        id: "synthetic".to_string(),
        facts: Some(facts("s", 100.0, Some(Light::D55))),
        figures: vec![
            // 到达 D-min + 0.2 时 lg H = o − 0.5 + 1/3，设 o = 1/6 时正好是 0。
            characteristic(offsets),
            figure(
                "spectral_sensitivity",
                "wavelength",
                vec![
                    ("cyan_forming", layer(0.0)),
                    ("magenta_forming", layer(0.0)),
                    ("yellow_forming", layer(0.0)),
                ],
            ),
        ],
    };
    let o = 0.5 - 0.2 / 0.6;
    let good = sensitivity_vs_characteristic(&sheet([o, o, o])).unwrap();
    assert!(good.passed, "{good:?}");
    assert!(good.measured["mean_difference"].abs() < 1e-3, "{good:?}");
    let decade = sensitivity_vs_characteristic(&sheet([o + 1.0, o + 1.0, o + 1.0])).unwrap();
    assert!(!decade.passed);
    assert!((decade.measured["mean_difference"] + 1.0).abs() < 1e-3);
    let unbalanced = sensitivity_vs_characteristic(&sheet([o, o, o + 0.5])).unwrap();
    assert!(!unbalanced.passed);
}

#[test]
fn reversal_decreasing_curve_and_sensitivity_check() {
    let down = [[0.0, 3.0], [1.0, 2.0], [2.0, 1.0], [3.0, 0.2]];
    assert_eq!(crossing_down(&down, 1.2), Some(1.8));
    let mut f = facts("rev", 100.0, Some(Light::D55));
    f.curve_direction = CurveDirection::Decreasing;
    f.sensitivity_criterion = Some(SensitivityCriterion::Gross(1.0));
    let layer = curve(
        |l| (v_lambda(l as u32) * KM / 1e3).log10() + 1.0,
        380.0,
        700.0,
    );
    // D = 3.0 - 2.0 * (x + 2.0)，在 x = -1.0 处到达 gross 1.0（与 shift=+1.0 对应 lg H = -1.0 对齐）。
    let char_pts: Vec<[f64; 2]> = (0..=40)
        .map(|i| {
            let x = -2.5 + i as f64 * 0.1;
            [x, (3.0 - 2.0 * (x + 2.0)).clamp(0.15, 3.5)]
        })
        .collect();
    let sheet = Datasheet {
        id: "rev-test".to_string(),
        facts: Some(f),
        figures: vec![
            figure(
                "characteristic",
                "log_exposure",
                vec![
                    ("red", char_pts.clone()),
                    ("green", char_pts.clone()),
                    ("blue", char_pts),
                ],
            ),
            figure(
                "spectral_sensitivity",
                "wavelength",
                vec![
                    ("cyan_forming", layer.clone()),
                    ("magenta_forming", layer.clone()),
                    ("yellow_forming", layer),
                ],
            ),
        ],
    };
    let mono = characteristic_rises(&sheet).unwrap();
    assert_eq!(mono.check, "characteristic_decreases");
    assert!(mono.passed, "{mono:?}");
    let sens = sensitivity_vs_characteristic(&sheet).unwrap();
    assert!(sens.passed, "{sens:?}");
    assert!(sens.measured["mean_difference"].abs() < 1e-3, "{sens:?}");
}

/// 仓库里的数据全部通过，`data/datasheets/checks.toml` 是最新的（改了数据或检查要重新生成：
/// `cargo run -p spektrum-digitize -- check data/datasheets`）。
#[test]
fn repository_data_passes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/datasheets");
    let sheets = load(&dir).unwrap();
    assert!(sheets.len() >= 8, "只读到 {} 份手册", sheets.len());
    let outcomes = run(&sheets);
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.passed).collect();
    assert!(failed.is_empty(), "不通过：{failed:#?}");
    // 和仓库里的 checks.toml 比：数要差不过 2 × 10⁻⁴（各平台的 exp、log10 末位可能不同，
    // 取四位小数时会差一个末位），其余逐字相同。
    let committed: toml::Value =
        toml::from_str(&std::fs::read_to_string(dir.join("checks.toml")).unwrap()).unwrap();
    let fresh: toml::Value = toml::from_str(&render(&outcomes).unwrap()).unwrap();
    if let Err(path) = same(&fresh, &committed, "checks") {
        panic!(
            "checks.toml 不是最新的（{path}），重新运行 spektrum-digitize check data/datasheets"
        );
    }
}

/// 两份 TOML 相同（浮点数差不过 2 × 10⁻⁴）；不同时返回第一个不同的位置。
pub(crate) fn same(a: &toml::Value, b: &toml::Value, path: &str) -> Result<(), String> {
    use toml::Value;
    match (a, b) {
        (Value::Float(x), Value::Float(y)) if (x - y).abs() <= 2e-4 => Ok(()),
        (Value::Float(x), Value::Integer(y)) | (Value::Integer(y), Value::Float(x))
            if (x - *y as f64).abs() <= 2e-4 =>
        {
            Ok(())
        }
        (Value::Table(x), Value::Table(y)) => {
            if x.keys().ne(y.keys()) {
                return Err(format!("{path} 的键"));
            }
            x.iter()
                .try_for_each(|(k, v)| same(v, &y[k], &format!("{path}.{k}")))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path} 的长度"));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .try_for_each(|(i, (u, v))| same(u, v, &format!("{path}[{i}]")))
        }
        _ if a == b => Ok(()),
        _ => Err(path.to_string()),
    }
}

#[test]
fn report_comparison_tolerance() {
    let parse = |s: &str| toml::from_str::<toml::Value>(s).unwrap();
    let base = parse("a = 1.0\nb = \"x\"\nc = [1, 2.5]\n");
    assert!(same(&base, &parse("a = 1.0001\nb = \"x\"\nc = [1, 2.5]\n"), "r").is_ok());
    assert_eq!(
        same(&base, &parse("a = 1.001\nb = \"x\"\nc = [1, 2.5]\n"), "r"),
        Err("r.a".to_string())
    );
    assert!(same(&base, &parse("a = 1.0\nb = \"y\"\nc = [1, 2.5]\n"), "r").is_err());
    assert!(same(&base, &parse("a = 1.0\nb = \"x\"\nc = [1]\n"), "r").is_err());
    assert!(
        same(
            &base,
            &parse("a = 1.0\nb = \"x\"\nc = [1, 2.5]\nd = 0\n"),
            "r"
        )
        .is_err()
    );
}

/// ISO 6846 的范围 R（黑白相纸，`check::bw`）：纸基 + 0.04 到最大密度的 0.9 之间的 lg 曝光差 × 100。
#[test]
fn bw_iso_range_of_a_straight_line() {
    // 纸基 0.05、斜率 2、最大密度 2.05（纸基以上 2.0）：0.04 → x = 0.02，0.9 × 2.0 = 1.8 → x = 0.9。
    let points: Vec<[f64; 2]> = (0..=200)
        .map(|i| {
            let x = f64::from(i) * 0.01;
            [x, 0.05 + (2.0 * x).min(2.0)]
        })
        .collect();
    let r = super::bw::iso_range(&points).unwrap();
    assert!((r - 88.0).abs() < 1e-9, "{r}");
}
