//! 基础调参（胶片模型规格第 27 节，D-43）的 f64 参考检查：入片前白平衡（色温、色调，第 27.1 节）、
//! 统一对数影调（第 27.2 节）、Oklab 色彩（第 27.3 节）。GPU 的逐级对比在 `gpu.rs`。

use super::data;
use crate::display_encode::reference::uniform01;
use crate::film::reference::{
    self, ColorAdjust, FilmParams, PrintAdjust, TONE_KNEE, Tone, luminance, negative_exposure,
    oklab_color_adjust, tone_delta, tone_shape_3, white_balance, white_balance_matrix,
};
use crate::film::{FilmModel, MIDDLE_GRAY};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul, mat_vec, rgb_to_xyz,
};

/// 规格 27.1 的精度表：`white_balance_matrix(0, 0)` 和单位阵的差。
const MAX_IDENTITY_ERROR: f64 = 1e-14;
/// 规格 27.1：非零时中灰光度亮度 Y 的相对误差。
const MAX_LUMINANCE_ERROR: f64 = 1e-12;
/// 规格 27.1：`+t` 与 `−t` 的矩阵乘积和单位阵只差一个标量（去掉标量后的差）。
const MAX_SYMMETRY_ERROR: f64 = 1e-12;
/// 规格 27.1：Portra 400 中灰 R − B 在 ±100 处的绝对值相差不超过 15%。
const MAX_ASYMMETRY: f64 = 0.15;
/// 规格 27.1 覆盖：日光卷在 3200 K 下的偏色（旧场景光源，lg H 的 R − B）。
const DAYLIGHT_UNDER_3200K: f64 = 0.506;
/// 规格 27.1 覆盖：灯光卷 500T 在 D55 下的偏色。
const TUNGSTEN_UNDER_D55: f64 = -0.504;

fn max_abs_diff(a: &Mat3, b: &Mat3) -> f64 {
    (0..3)
        .flat_map(|i| (0..3).map(move |j| (a[i][j] - b[i][j]).abs()))
        .fold(0.0, f64::max)
}

const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// 中灰三层 lg H 在色温 `temperature`、色调 `tint` 下相对 0 的偏移。
fn gray_shift(model: &FilmModel, temperature: f64, tint: f64) -> [f64; 3] {
    let m = white_balance_matrix(temperature, tint);
    let base = negative_exposure(model, 0.0, [MIDDLE_GRAY; 3]);
    let shifted = negative_exposure(model, 0.0, mat_vec(&m, [MIDDLE_GRAY; 3]));
    std::array::from_fn(|k| shifted[k] - base[k])
}

fn portra_400() -> &'static FilmModel {
    data::default_pair()
}

fn vision3_500t() -> FilmModel {
    FilmModel::build(data::vision3_500t(), data::portra_endura()).unwrap()
}

#[test]
fn white_balance_is_identity_at_zero() {
    let m = white_balance_matrix(0.0, 0.0);
    let error = max_abs_diff(&m, &IDENTITY);
    eprintln!("M_WB(0, 0) 离单位阵 {error:.2e}（阈值 {MAX_IDENTITY_ERROR:.0e}）");
    assert!(error < MAX_IDENTITY_ERROR);
    // 旁路：色温色调都是 0、黑白负片都不做。
    assert!(white_balance(portra_400(), &FilmParams::default()).is_none());
    let bw = FilmParams {
        temperature: 80.0,
        tint: -30.0,
        ..FilmParams::default()
    };
    assert!(white_balance(data::tri_x_rc_model(), &bw).is_none());
    assert!(white_balance(portra_400(), &bw).is_some());
    // 黑白负片忽略色温色调：整条链逐位不变（第 27 节的生效矩阵）。
    let model = data::tri_x_rc_model();
    for x in [[0.18; 3], [0.6, 0.2, 0.05], [0.02, 0.1, 0.9]] {
        assert_eq!(
            reference::trace(model, &bw, x),
            reference::trace(model, &FilmParams::default(), x)
        );
    }
}

#[test]
fn white_balance_keeps_gray_luminance() {
    let mut worst = 0.0f64;
    for i in 0..2000u32 {
        let t = -200.0 + 400.0 * uniform01(i * 2);
        let tint = -200.0 + 400.0 * uniform01(i * 2 + 1);
        let m = white_balance_matrix(t, tint);
        for g in [0.18, 1e-4, 3.0] {
            let y = luminance(mat_vec(&m, [g; 3]));
            worst = worst.max((y - g).abs() / g);
        }
    }
    eprintln!(
        "色温色调 ±200：中灰亮度 Y 的最大相对误差 {worst:.2e}（阈值 {MAX_LUMINANCE_ERROR:.0e}）"
    );
    assert!(worst < MAX_LUMINANCE_ERROR);
}

#[test]
fn white_balance_directions() {
    for t in [10.0, 50.0, 100.0, 200.0] {
        let warm = mat_vec(&white_balance_matrix(t, 0.0), [1.0; 3]);
        assert!(warm[0] > 1.0 && warm[2] < 1.0, "+{t} 应偏暖：{warm:?}");
        let cool = mat_vec(&white_balance_matrix(-t, 0.0), [1.0; 3]);
        assert!(cool[0] < 1.0 && cool[2] > 1.0, "−{t} 应偏冷：{cool:?}");
        let magenta = mat_vec(&white_balance_matrix(0.0, t), [1.0; 3]);
        assert!(magenta[1] < 1.0, "+{t} 色调应偏品：{magenta:?}");
        let green = mat_vec(&white_balance_matrix(0.0, -t), [1.0; 3]);
        assert!(green[1] > 1.0, "−{t} 色调应偏绿：{green:?}");
    }
}

/// 规格 27.1：两侧互逆（亮度归一后差一个标量），Portra 400 中灰 R − B 在 ±100 处差不超过 15%。
#[test]
fn white_balance_is_symmetric() {
    let mut worst = 0.0f64;
    for t in [1.0, 25.0, 50.0, 100.0, 150.0, 200.0] {
        let product = mat_mul(
            &white_balance_matrix(t, 0.0),
            &white_balance_matrix(-t, 0.0),
        );
        let scale = product[1][1];
        let normalized = product.map(|row| row.map(|v| v / scale));
        worst = worst.max(max_abs_diff(&normalized, &IDENTITY));
    }
    eprintln!("M(+t)·M(−t) 去掉标量后离单位阵 {worst:.2e}（阈值 {MAX_SYMMETRY_ERROR:.0e}）");
    assert!(worst < MAX_SYMMETRY_ERROR);
    let rb = |t| {
        let s = gray_shift(portra_400(), t, 0.0);
        s[0] - s[2]
    };
    let (plus, minus) = (rb(100.0), rb(-100.0));
    let asymmetry = (plus.abs() - minus.abs()).abs() / plus.abs().max(minus.abs());
    eprintln!("Portra 400 中灰 R − B：+100 {plus:+.3}，−100 {minus:+.3}，相差 {asymmetry:.3}");
    assert!(asymmetry <= MAX_ASYMMETRY);
}

/// 规格 27.1 覆盖与实测表：界面范围 ±100 盖住日光卷在 3200 K 下、灯光卷在 D55 下的偏色。
#[test]
fn white_balance_covers_removed_scene_lights() {
    let rb = |model: &FilmModel, t: f64| {
        let s = gray_shift(model, t, 0.0);
        s[0] - s[2]
    };
    let portra = portra_400();
    let table = [
        (-200.0, -1.262),
        (-150.0, -0.886),
        (-100.0, -0.561),
        (-50.0, -0.265),
        (50.0, 0.255),
        (100.0, 0.518),
        (150.0, 0.782),
        (200.0, 1.058),
    ];
    for (t, expected) in table {
        let measured = rb(portra, t);
        eprintln!("Portra 400 色温 {t:+}：R − B {measured:+.3}（规格表 {expected:+.3}）");
        assert!((measured - expected).abs() < 0.002, "{t}: {measured}");
    }
    assert!(rb(portra, 100.0) >= DAYLIGHT_UNDER_3200K);
    let vision = vision3_500t();
    let cool = rb(&vision, -100.0);
    eprintln!("VISION3 500T 色温 −100：R − B {cool:+.3}（D55 下的偏色 {TUNGSTEN_UNDER_D55}）");
    assert!(cool <= TUNGSTEN_UNDER_D55);
    // VISION3 500T 和 Portra 400 相差不超过 4%（规格 27.1 第 6 步）。
    for (t, _) in table {
        let (a, b) = (rb(portra, t), rb(&vision, t));
        assert!((a - b).abs() / a.abs() <= 0.04, "{t}: {a} {b}");
    }
    // 色调 ±100：中灰的 G 相对 (R + B)/2（偏品 / 偏绿）。
    let g = |tint| {
        let s = gray_shift(portra, 0.0, tint);
        s[1] - 0.5 * (s[0] + s[2])
    };
    let (magenta, green) = (g(100.0), g(-100.0));
    eprintln!("Portra 400 色调 +100 / −100：G − (R + B)/2 {magenta:+.3} / {green:+.3}");
    assert!((magenta - -0.169).abs() < 0.002 && (green - 0.201).abs() < 0.002);
}

// ---------------------------------------------------------------------------
// 第 27.2 节 影调
// ---------------------------------------------------------------------------

/// 界面两端的组合（反差、高光、阴影）。
const TONE_EXTREMES: [(f64, f64, f64); 7] = [
    (100.0, 100.0, 100.0),
    (-100.0, -100.0, -100.0),
    (100.0, -100.0, 100.0),
    (-100.0, 100.0, -100.0),
    (0.0, 100.0, 0.0),
    (0.0, 0.0, -100.0),
    (37.0, -58.0, 81.0),
];

/// 规格 27.2：中灰零偏移；沿中性轴严格单调；非中性色每个通道对自己的偏导 ≥ 0.6 γ_p；δ 在 0 处 C²。
#[test]
fn tone_shape_is_monotonic_and_smooth() {
    for (c, h, s) in TONE_EXTREMES {
        let tone = Tone::new(c, h, s);
        assert_eq!(tone_shape_3(&tone, [0.0; 3], TONE_KNEE), [0.0; 3]);
        // 中性轴：x = (v, v, v) 时输出也是中性的，且严格递增。
        let mut last = f64::NEG_INFINITY;
        for n in -4000..=4000 {
            let v = f64::from(n) * 1e-3;
            let out = tone_shape_3(&tone, [v; 3], TONE_KNEE);
            assert!((out[0] - out[1]).abs() < 1e-12 && (out[1] - out[2]).abs() < 1e-12);
            assert!(out[0] > last, "({c}, {h}, {s}) 在 {v} 不单调");
            last = out[0];
        }
        // 非中性色：每个通道对自己的偏导 ≥ 0.6 γ_p（数值差分）。
        let mut worst = f64::INFINITY;
        for i in 0..4000u32 {
            let x = [0, 1, 2].map(|k| -3.0 + 6.0 * uniform01(i * 3 + k));
            for k in 0..3 {
                let eps = 1e-6;
                let mut up = x;
                up[k] += eps;
                let mut down = x;
                down[k] -= eps;
                let d = (tone_shape_3(&tone, up, TONE_KNEE)[k]
                    - tone_shape_3(&tone, down, TONE_KNEE)[k])
                    / (2.0 * eps);
                worst = worst.min(d / tone.gamma);
            }
        }
        assert!(
            worst >= 0.6 - 1e-6,
            "({c}, {h}, {s})：偏导 / γ_p 最小 {worst}"
        );
        // C²：δ、δ′、δ″ 在 0 两侧都随 d 趋于 0（δ″ ≈ 2α d / s₀²，线性地趋于 0）。
        let f = |x: f64| tone_delta(&tone, x, TONE_KNEE);
        let second = |d: f64| {
            let e = d.abs() * 0.1;
            (f(d + e) - 2.0 * f(d) + f(d - e)) / (e * e)
        };
        for d in [1e-3, -1e-3] {
            assert!(f(d / 10.0).abs() < 1e-8, "({c}, {h}, {s}) {d}");
            let (s1, s2) = (second(d), second(d / 10.0));
            assert!(
                s2.abs() <= 0.11 * s1.abs() + 1e-9,
                "({c}, {h}, {s}) {d}: {s1} {s2}"
            );
        }
    }
    // 范围（第 27.2 节第 1 步）。
    let lo = Tone::new(-100.0, -100.0, 100.0);
    let hi = Tone::new(100.0, 100.0, -100.0);
    assert!((lo.gamma - 0.637).abs() < 1e-3 && (hi.gamma - 1.569).abs() < 1e-3);
    assert!((lo.alpha_h - -0.580).abs() < 1e-3 && (hi.alpha_h - 1.378).abs() < 1e-3);
    assert!((lo.alpha_s - -0.580).abs() < 1e-3 && (hi.alpha_s - 1.378).abs() < 1e-3);
}

/// 规格 27.2：全 0 时四条路径旁路、逐位不变；高光提亮、阴影提亮的方向（左暗右亮）；反差加大时高光更亮、
/// 阴影更暗；黑白只看高光、阴影，输出严格 R = G = B；底片直扫未曝光片基 c = 0 严格输出 0。
#[test]
fn tone_paths_directions_and_bypass() {
    let models: [(&str, &FilmModel); 5] = [
        ("Portra 400 → Portra Endura", data::default_pair()),
        ("VISION3 250D → 2383", data::vision3_2383_model()),
        ("Portra 400 底片直扫", data::portra_direct_scan_standard()),
        ("Velvia 50", data::velvia50_model()),
        ("Tri-X → MG V RC", data::tri_x_rc_model()),
    ];
    let y = |model: &FilmModel, p: &FilmParams, g: f64| {
        luminance(reference::trace(model, p, [g; 3]).rgb)
    };
    for (label, model) in models {
        let base = FilmParams::default();
        assert_eq!(
            PrintAdjust::from_params(model, &base),
            PrintAdjust::default()
        );
        let (bright, dark) = (MIDDLE_GRAY * 8.0, MIDDLE_GRAY / 8.0);
        let with = |c: f64, h: f64, s: f64| FilmParams {
            contrast: c,
            highlights: h,
            shadows: s,
            ..FilmParams::default()
        };
        let y0 = y(model, &base, MIDDLE_GRAY);
        let yb = y(model, &base, bright);
        let yd = y(model, &base, dark);
        // 只调高光、阴影不动中灰（底片直扫按影调后的片基重算黑点补偿，中灰跟着挪一点，单独量）。
        let gray_shift =
            |c: f64, h: f64, s: f64| (y(model, &with(c, h, s), MIDDLE_GRAY) / y0).log2();
        if model.direct_neg_scan().is_some() {
            let worst = TONE_EXTREMES
                .iter()
                .map(|&(c, h, s)| gray_shift(c, h, s).abs())
                .fold(0.0, f64::max);
            eprintln!("{label}：影调两端组合下中灰的移动最多 {worst:.2e} 档（黑点补偿重算）");
            assert!(worst < 0.02, "{worst}");
        } else {
            for (h, s) in [(60.0, 0.0), (0.0, 60.0), (-100.0, 100.0)] {
                let shift = gray_shift(0.0, h, s).abs();
                assert!(shift < 1e-9, "{label} 高光 {h} 阴影 {s}：中灰移动 {shift}");
            }
        }
        assert!(
            y(model, &with(0.0, 60.0, 0.0), bright) > yb,
            "{label} 高光 +60 应更亮"
        );
        assert!(
            y(model, &with(0.0, -60.0, 0.0), bright) < yb,
            "{label} 高光 −60 应更暗"
        );
        assert!(
            y(model, &with(0.0, 0.0, 60.0), dark) > yd,
            "{label} 阴影 +60 应更亮"
        );
        assert!(
            y(model, &with(0.0, 0.0, -60.0), dark) < yd,
            "{label} 阴影 −60 应更暗"
        );
        if model.mono {
            // 黑白不看反差（由号数承担）。
            assert_eq!(y(model, &with(80.0, 0.0, 0.0), bright), yb, "{label}");
            let p = FilmParams {
                temperature: 70.0,
                tint: -40.0,
                contrast: 50.0,
                highlights: -35.0,
                shadows: 45.0,
                saturation: 90.0,
                color_depth: 100.0,
                ..FilmParams::default()
            };
            for x in [[0.6, 0.2, 0.05], [0.02, 0.1, 0.9], [3.0, 2.0, 1.0]] {
                let rgb = reference::trace(model, &p, x).rgb;
                assert!(
                    rgb[0] == rgb[1] && rgb[1] == rgb[2],
                    "{label} {x:?}: {rgb:?}"
                );
            }
        } else {
            assert!(
                y(model, &with(60.0, 0.0, 0.0), bright) > yb,
                "{label} 反差 +60 高光应更亮"
            );
            assert!(
                y(model, &with(60.0, 0.0, 0.0), dark) < yd,
                "{label} 反差 +60 阴影应更暗"
            );
        }
    }
    // 底片直扫：未曝光片基 c = 0 在任意影调下严格输出 0（第 27.2 节路径 ②）。
    let dns_model = data::portra_direct_scan_standard();
    let dns = dns_model.direct_neg_scan().unwrap();
    for (c, h, s) in TONE_EXTREMES {
        let p = FilmParams {
            contrast: c,
            highlights: h,
            shadows: s,
            ..FilmParams::default()
        };
        let offsets = reference::print_offsets(dns_model, &p);
        let u = reference::tetrahedral(&dns.unmix, [0.0; 3]);
        let tone = Tone::from_params(dns_model, &p);
        let rgb = dns.tone_map_toned(offsets, u, tone.as_ref());
        assert_eq!(rgb, [0.0; 3], "({c}, {h}, {s})");
    }
}

/// 规格 27.2 路径 ③（审计第 5 条）：高光、阴影不为 0 时，反差 ±1 对 0 的输出差随反差趋于 0
/// （饱和红、天蓝、肤色三色块）。
#[test]
fn reversal_tone_is_continuous_in_contrast() {
    let model = data::velvia50_model();
    let patches = [[0.9, 0.02, 0.02], [0.12, 0.25, 0.55], [0.45, 0.30, 0.22]];
    for (h, s) in [(60.0, -40.0), (-70.0, 55.0), (100.0, 100.0)] {
        for x in patches {
            let rgb = |c: f64| {
                let p = FilmParams {
                    contrast: c,
                    highlights: h,
                    shadows: s,
                    ..FilmParams::default()
                };
                reference::trace(model, &p, x).rgb
            };
            let zero = rgb(0.0);
            let diff = |c: f64| {
                let r = rgb(c);
                (0..3).map(|k| (r[k] - zero[k]).abs()).fold(0.0, f64::max)
            };
            let (d1, d01) = (diff(1.0).max(diff(-1.0)), diff(0.01).max(diff(-0.01)));
            eprintln!(
                "反转片 高光 {h:+} 阴影 {s:+} 色块 {x:?}：反差 ±1 差 {d1:.2e}，±0.01 差 {d01:.2e}"
            );
            assert!(d1 < 0.02, "{d1}");
            assert!(
                d01 < 0.02 * d1 + 1e-9,
                "反差趋于 0 时输出差应线性趋于 0：{d01} vs {d1}"
            );
        }
    }
}

/// 规格 21.6（2026-12-05 撤回高光肩部）：反转片透光片基白正好是 1；过曝、高光和色彩往上拉让输出超过 1 时，
/// 显示编码和导出编码逐通道截顶：不出 NaN、编码值在 [0, 1]，目标原色下三通道的大小次序不翻转（色相不跳）。
#[test]
fn reversal_over_one_clips_in_encoders() {
    use crate::display_encode::reference::{DisplaySpace, trace_pixel};
    use crate::export_encode::reference::{ExportSpace, trace_pixel_16};

    // 收域（只动负分量，正比缩放）和截顶都不改变三通道的大小次序。
    fn keeps_order(label: &str, before: [f64; 3], encoded: [f64; 3]) {
        for i in 0..3 {
            assert!(
                encoded[i].is_finite() && (0.0..=1.0).contains(&encoded[i]),
                "{label}：编码值 {encoded:?}"
            );
            for j in 0..3 {
                if before[i] > before[j] {
                    assert!(
                        encoded[i] >= encoded[j],
                        "{label}：次序翻转 {before:?} → {encoded:?}"
                    );
                }
            }
        }
    }

    let patches = [
        [0.9, 0.9, 0.9],
        [0.12, 0.25, 0.55],
        [0.45, 0.30, 0.22],
        [0.9, 0.02, 0.02],
    ];
    let settings = [(0.0, 100.0, 100.0), (100.0, 100.0, 100.0)];
    for (label, model) in [
        ("Velvia 50", data::velvia50_model()),
        ("Provia 100F", data::provia100f_model()),
    ] {
        let offsets = reference::print_offsets(model, &FilmParams::default());
        let white = reference::print_pixel(model, offsets, [0.0; 3]);
        eprintln!("{label}：透光片基白 {white:?}");
        assert!(white.iter().all(|&v| (v - 1.0).abs() < 1e-12), "{white:?}");

        let mut brightest = 0.0f64;
        for (contrast, highlights, saturation) in settings {
            for step in 0..=6 {
                let p = FilmParams {
                    exposure: 0.5 * f64::from(step),
                    contrast,
                    highlights,
                    saturation,
                    ..FilmParams::default()
                };
                for x in patches {
                    let rgb = reference::trace(model, &p, x).rgb;
                    assert!(
                        rgb.iter().all(|v| v.is_finite()),
                        "{label} {p:?} {x:?}：{rgb:?}"
                    );
                    brightest = rgb.iter().fold(brightest, |m, &v| m.max(v));
                    for space in DisplaySpace::ALL {
                        let t = trace_pixel(space, rgb, 3, 5);
                        keeps_order(&format!("{label} {space:?} {x:?}"), t.display, t.encoded);
                    }
                    for space in ExportSpace::ALL {
                        let t = trace_pixel_16(space, rgb);
                        keeps_order(&format!("{label} {space:?} {x:?}"), t.linear, t.encoded);
                    }
                }
            }
        }
        eprintln!("{label}：过曝 + 高光、色彩拉满时线性输出最大 {brightest:.3}");
        assert!(brightest > 1.5, "测试应覆盖超过 1 的输出：{brightest}");
    }
}

// ---------------------------------------------------------------------------
// 第 27.3 节 色彩、色彩深度
// ---------------------------------------------------------------------------

/// 线性 sRGB（码值 0–255 经 sRGB 曲线）→ 工作空间线性 Rec.2020。
fn srgb8_to_working(rgb: [f64; 3]) -> [f64; 3] {
    let lin = rgb.map(|v| {
        let x = v / 255.0;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    let m = mat_mul(
        &mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65)),
        &rgb_to_xyz(SRGB_PRIMARIES, D65),
    );
    mat_vec(&m, lin)
}

/// 规格 27.3 精度表：中性灰经任意色彩、色彩深度严格 R = G = B（< 1e-12，调整后的 M₂）；色彩深度只压深、
/// 不溢色（线性光乘同一标量 m³ ∈ (0, 1]）；浅肤色压深 < 0.05 档；色彩 −100 是灰度。
#[test]
fn oklab_color_keeps_gray_and_hue() {
    let mut worst_gray = 0.0f64;
    for i in 0..400u32 {
        let adjust = ColorAdjust::new(
            -100.0 + 200.0 * uniform01(2 * i),
            100.0 * uniform01(2 * i + 1),
        );
        for g in [1e-5, 0.01, 0.18, 1.0, 4.0] {
            for v in oklab_color_adjust(&adjust, [g; 3]) {
                worst_gray = worst_gray.max((v - g).abs() / g);
            }
        }
    }
    eprintln!("Oklab 色彩调节对中性灰的最大相对偏差 {worst_gray:.2e}（阈值 1e-12）");
    assert!(worst_gray < 1e-12);
    // 色彩深度：输出是输入乘同一个 (0, 1] 的标量。
    let depth = ColorAdjust::new(0.0, 100.0);
    for x in [
        [0.6, 0.05, 0.04],
        [0.06, 0.4, 0.05],
        [0.05, 0.1, 0.6],
        [0.45, 0.3, 0.22],
    ] {
        let out = oklab_color_adjust(&depth, x);
        let k = out[0] / x[0];
        assert!(k > 0.0 && k <= 1.0 + 1e-12, "{k}");
        for c in 0..3 {
            assert!((out[c] - k * x[c]).abs() < 1e-12, "{x:?} → {out:?}");
        }
    }
    // 浅肤色（ColorChecker 第 2 块，sRGB 194, 150, 130）：拉满只压深 < 0.05 档。
    let skin = srgb8_to_working([194.0, 150.0, 130.0]);
    let stops = (luminance(skin) / luminance(oklab_color_adjust(&depth, skin))).log2();
    let red = srgb8_to_working([175.0, 54.0, 60.0]);
    let red_stops = (luminance(red) / luminance(oklab_color_adjust(&depth, red))).log2();
    eprintln!(
        "色彩深度 100：浅肤色压深 {stops:.3} 档（阈值 0.05），ColorChecker 红 {red_stops:.3} 档"
    );
    assert!(stops < 0.05 && red_stops > 0.3);
    // 色彩 −100 是灰度（a = b = 0，三通道相等），+100 是 1.6 倍彩度。
    let gray = oklab_color_adjust(&ColorAdjust::new(-100.0, 0.0), red);
    assert!((gray[0] - gray[1]).abs() < 1e-12 && (gray[1] - gray[2]).abs() < 1e-12);
    assert_eq!(ColorAdjust::new(100.0, 0.0).saturation, 1.6);
    // 旁路：两项都是 0、黑白负片。
    assert!(ColorAdjust::from_params(data::default_pair(), &FilmParams::default()).is_none());
    let p = FilmParams {
        saturation: 50.0,
        ..FilmParams::default()
    };
    assert!(ColorAdjust::from_params(data::tri_x_rc_model(), &p).is_none());
}

/// `print.wgsl` 里的 Oklab 常量是参考实现 `oklab_matrices()` 的 f64 值舍入成 f32，逐位相同。
#[test]
fn oklab_wgsl_constants_match_reference() {
    let source = crate::film::gpu::PRINT_SHADER_SOURCE;
    let m = reference::oklab_matrices();
    for (name, mat) in [
        ("OKLAB_RGB_TO_LMS", m.rgb_to_lms),
        ("OKLAB_LMS_TO_RGB", m.lms_to_rgb),
        ("OKLAB_M2", m.m2),
        ("OKLAB_M2_INV", m.m2_inv),
    ] {
        let start = source
            .find(&format!("const {name}: mat3x3<f32> = mat3x3<f32>("))
            .unwrap_or_else(|| panic!("找不到 {name}"));
        let body = &source[start..];
        let body =
            body[body.find('(').unwrap() + 1..body.find(");").unwrap()].replace("vec3<f32>", "");
        let values: Vec<f32> = body
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e'))
            .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
            .map(|t| t.parse().unwrap())
            .collect();
        assert_eq!(values.len(), 9, "{name}: {values:?}");
        // 按列构造。
        for c in 0..3 {
            for r in 0..3 {
                assert_eq!(
                    values[c * 3 + r].to_bits(),
                    (mat[r][c] as f32).to_bits(),
                    "{name}[{r}][{c}]"
                );
            }
        }
    }
}

/// 规格第 27.4 节：Fritsch–Carlson 单调样条、精确 sRGB 感知往返、四通道合成、旁路与黑白灰度守恒。
#[test]
fn tone_curve_spline_monotonicity_bypass_and_bw_invariance() {
    use crate::film::curve::{
        MonotoneSpline, ToneCurve, ToneCurveLut, linear_to_perceptual, perceptual_to_linear,
    };

    // 1. 感知域传递函数精确往返。
    for i in 0..=1000 {
        let v = i as f64 / 1000.0;
        let rt = perceptual_to_linear(linear_to_perceptual(v));
        assert!((rt - v).abs() < 1e-14, "v={v} rt={rt}");
    }

    // 2. S 曲线严格穿过每个控制点、全域单调无过冲、端点外水平延拓。
    let s_pts = [
        [0.05, 0.08],
        [0.25, 0.19],
        [0.5, 0.52],
        [0.75, 0.85],
        [0.95, 0.94],
    ];
    let spline = MonotoneSpline::build(&s_pts);
    for &[x, y] in &s_pts {
        assert!((spline.eval(x) - y).abs() < 1e-12, "控制点 [{x}, {y}] 偏离");
    }
    assert_eq!(spline.eval(0.0), 0.08);
    assert_eq!(spline.eval(0.02), 0.08);
    assert_eq!(spline.eval(0.98), 0.94);
    assert_eq!(spline.eval(1.0), 0.94);
    let mut prev = -1.0f64;
    for i in 0..=2000 {
        let y = spline.eval(i as f64 / 2000.0);
        assert!(
            y >= prev - 1e-12,
            "单调递增控制点出现振铃下降：{prev} -> {y}"
        );
        assert!((0.0..=1.0).contains(&y));
        prev = y;
    }

    // 3. 阶跃平段（Fritsch–Carlson 经典防过冲用例）：值严格留在上下限之间。
    let step_pts = [[0.0, 0.0], [0.3, 0.0], [0.4, 0.8], [0.7, 0.8], [1.0, 1.0]];
    let step_spline = MonotoneSpline::build(&step_pts);
    for i in 0..=1000 {
        let x = i as f64 / 1000.0;
        let y = step_spline.eval(x);
        if x <= 0.3 {
            assert!(y.abs() < 1e-12, "平段 x={x} 过冲 y={y}");
        } else if (0.4..=0.7).contains(&x) {
            assert!((y - 0.8).abs() < 1e-12, "上平段 x={x} 过冲 y={y}");
        }
    }

    // 4. 旁路与黑白守恒：默认直线旁路；黑白负片仅响应主曲线，忽略 R/G/B 且输出严格逐位 R=G=B。
    assert!(
        PrintAdjust::from_params(data::default_pair(), &FilmParams::default())
            .curve
            .is_none()
    );
    let rgb_only = ToneCurve {
        r: vec![[0.0, 0.1], [0.5, 0.7], [1.0, 0.95]],
        b: vec![[0.0, 0.0], [0.5, 0.3], [1.0, 0.9]],
        ..ToneCurve::default()
    };
    let bw_color_only = FilmParams {
        curve: rgb_only.clone(),
        ..FilmParams::default()
    };
    assert!(
        PrintAdjust::from_params(data::tri_x_rc_model(), &bw_color_only)
            .curve
            .is_none(),
        "黑白负片仅有 R/G/B 分通道曲线时应完全旁路"
    );
    let mut full_curve = rgb_only;
    full_curve.rgb = vec![[0.0, 0.05], [0.3, 0.22], [0.7, 0.82], [1.0, 0.95]];
    let bw_with_master = FilmParams {
        curve: full_curve.clone(),
        ..FilmParams::default()
    };
    let bw_out = reference::trace(data::tri_x_rc_model(), &bw_with_master, [0.18; 3]).rgb;
    assert!(
        bw_out[0] == bw_out[1] && bw_out[1] == bw_out[2],
        "黑白主曲线输出须严格逐位 R=G=B：{bw_out:?}"
    );
    // 彩色胶片合并 LUT：红抬蓝降使中性灰明显偏暖。
    let lut = ToneCurveLut::build(&full_curve, false);
    let color_mid = lut.apply_rgb([0.18; 3]);
    assert!(
        color_mid[0] > color_mid[1] && color_mid[1] > color_mid[2],
        "红抬蓝降分通道曲线应使中灰 R > G > B：{color_mid:?}"
    );
}
