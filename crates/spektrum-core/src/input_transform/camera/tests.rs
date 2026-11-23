//! DNG 第 6 章换算的检查（规格 4.5、第 8 节），只跑 CPU。
//!
//! 没有 Adobe 的 `dng_validate` 可对照，所以查的是规范规定的性质：相机白映射到工作空间的白，
//! 中性值迭代的不动点，权重按色温倒数插值，签名、模拟增益、单组标定、缺白平衡的规则；
//! 色温对照 CIE 公布的标准光源色温。

use super::super::reference::{self, D50_PCS, Mat3};
use super::super::{Curve, SourceColorSpace};
use super::*;

/// 合成的相机：数字是编的，结构和常见的 DNG 一样（第 1 组 A 光、第 2 组 D65，各带前向矩阵）。
pub(crate) fn synthetic_camera() -> CameraColor {
    CameraColor {
        calibration_illuminant: [
            Some(Illuminant::LightSource(17)),
            Some(Illuminant::LightSource(21)),
        ],
        color_matrix: [Some(CM_A), Some(CM_D65)],
        forward_matrix: [Some(FM_A), Some(FM_D65)],
        camera_calibration: [None, None],
        camera_calibration_signature: None,
        profile_calibration_signature: None,
        analog_balance: None,
        as_shot_neutral: Some([0.47, 1.0, 0.63]),
        as_shot_white_xy: None,
        baseline_exposure: 0.35,
        baseline_exposure_offset: -0.1,
    }
}

/// [`synthetic_camera`] 的色彩空间说明，输入转换的逐级对比和金样图用。
pub(crate) fn synthetic_camera_space() -> SourceColorSpace {
    SourceColorSpace::from_camera(&synthetic_camera()).unwrap()
}

const CM_A: Mat3 = [
    [0.78, -0.18, -0.02],
    [-0.35, 1.15, 0.24],
    [-0.03, 0.12, 0.72],
];
const CM_D65: Mat3 = [
    [0.70, -0.10, -0.08],
    [-0.40, 1.20, 0.22],
    [-0.06, 0.18, 0.60],
];
const FM_A: Mat3 = [[0.68, 0.17, 0.11], [0.30, 0.76, -0.06], [0.04, -0.20, 0.98]];
const FM_D65: Mat3 = [[0.65, 0.20, 0.11], [0.27, 0.80, -0.07], [0.03, -0.15, 0.95]];

const ILLUMINANT_A: [f64; 2] = [0.44757, 0.40745];
const D50_XY: [f64; 2] = [0.34567, 0.35850];

fn close(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

/// 相机 → 工作空间的矩阵（规格 3.3 的 M）。
fn to_working(solution: &CameraSolution) -> Mat3 {
    reference::source_to_working(&solution.colorants)
}

// ---------------------------------------------------------------------------
// 规格 4.5.2 色温
// ---------------------------------------------------------------------------

/// Robertson 法对标准光源：CIE 015:2018 表 T.1 的相关色温 D65 约 6504 K、D50 约 5003 K、
/// A 2856 K。Robertson 法的误差约几 K。
#[test]
fn robertson_matches_standard_illuminants() {
    for (label, xy, expected) in [
        ("D65", reference::D65, 6504.0),
        ("D50", D50_XY, 5003.0),
        ("A", ILLUMINANT_A, 2856.0),
    ] {
        let temperature = xy_temperature(xy);
        eprintln!("{label} {xy:?} → {temperature:.1} K（应约 {expected} K）");
        assert!(close(temperature, expected, 5.0), "{label}：{temperature}");
    }
}

/// 黑体（普朗克定律）的光谱积分出色度，再求色温，应回到原来的温度。
#[test]
fn spectrum_of_blackbody_gives_its_temperature() {
    const C2: f64 = 1.438_776_877e-2; // 第二辐射常数 hc/k（m·K），CODATA 2018
    for kelvin in [2856.0, 4000.0, 6500.0] {
        let planck = |lambda_nm: f64| {
            let lambda = lambda_nm * 1e-9;
            1.0 / (lambda.powi(5) * ((C2 / (lambda * kelvin)).exp() - 1.0))
        };
        // 每 10 nm 一个采样，360–830 nm，和 DNG 规范第 84 页的例子一样。
        let values: Vec<f64> = (0..48).map(|k| planck(360.0 + 10.0 * k as f64)).collect();
        let illuminant = Illuminant::Spectrum {
            min_lambda: 360.0,
            spacing: 10.0,
            values,
        };
        let temperature = illuminant_temperature(&illuminant);
        eprintln!("黑体 {kelvin} K 的光谱 → {temperature:.1} K");
        assert!(close(temperature, kelvin, 0.002 * kelvin), "{temperature}");
    }
}

#[test]
fn light_source_codes() {
    assert_eq!(light_source_temperature(17), 2850.0);
    assert_eq!(light_source_temperature(21), 6500.0);
    assert_eq!(light_source_temperature(23), 5000.0);
    assert_eq!(light_source_temperature(0), 0.0);
    assert_eq!(light_source_temperature(255), 0.0);
    assert_eq!(
        illuminant_temperature(&Illuminant::Xy(reference::D65)),
        xy_temperature(reference::D65)
    );
}

// ---------------------------------------------------------------------------
// 规格 4.5.3、4.5.4 标定和插值
// ---------------------------------------------------------------------------

#[test]
fn weight_is_linear_in_inverse_temperature() {
    assert_eq!(calibration_weight(2000.0, 2850.0, 6500.0), 1.0);
    assert_eq!(calibration_weight(2850.0, 2850.0, 6500.0), 1.0);
    assert_eq!(calibration_weight(7000.0, 2850.0, 6500.0), 0.0);
    // 倒色温正好在中间时 g = 0.5。
    let middle = 2.0 / (1.0 / 2850.0 + 1.0 / 6500.0);
    assert!(close(
        calibration_weight(middle, 2850.0, 6500.0),
        0.5,
        1e-12
    ));
}

/// 两组按色温从低到高排；前向矩阵归一成单位向量 → D50。
#[test]
fn calibrations_are_sorted_and_normalized() {
    let mut camera = synthetic_camera();
    camera.calibration_illuminant.swap(0, 1);
    camera.color_matrix.swap(0, 1);
    camera.forward_matrix.swap(0, 1);
    let [first, second] = calibrations(&camera).unwrap();
    assert_eq!([first.temperature, second.temperature], [2850.0, 6500.0]);
    assert_eq!(first.color_matrix, CM_A);
    for calibration in [&first, &second] {
        let white = reference::mat_vec(calibration.forward_matrix.as_ref().unwrap(), [1.0; 3]);
        for k in 0..3 {
            assert!(close(white[k], D50_PCS[k], 1e-15), "{white:?}");
        }
    }
    // 换了顺序，结果和原来一样。
    assert_eq!(solve(&camera).unwrap(), solve(&synthetic_camera()).unwrap());
}

/// 只有一组、或者两组色温未知或相同时，不插值（两组都是第 1 组，色温 5000 K）。
#[test]
fn single_calibration_is_not_interpolated() {
    let cases = [
        ("没有第 2 组", {
            let mut camera = synthetic_camera();
            camera.color_matrix[1] = None;
            camera
        }),
        ("第 2 组色温未知", {
            let mut camera = synthetic_camera();
            camera.calibration_illuminant[1] = Some(Illuminant::LightSource(0));
            camera
        }),
        ("两组色温相同", {
            let mut camera = synthetic_camera();
            camera.calibration_illuminant[1] = Some(Illuminant::LightSource(3));
            camera
        }),
    ];
    for (label, camera) in cases {
        let pair = calibrations(&camera).unwrap();
        assert_eq!(pair[0], pair[1], "{label}");
        assert_eq!(pair[0].temperature, SINGLE_TEMPERATURE, "{label}");
        assert_eq!(pair[0].color_matrix, CM_A, "{label}");
    }
}

// ---------------------------------------------------------------------------
// 规格 4.5.5 白点
// ---------------------------------------------------------------------------

/// 中性值正好是 D65 下的相机响应时，迭代回到 D65（D65 的色温高于 6500 K，权重是 0，
/// 用的就是第 2 组）。
#[test]
fn neutral_of_d65_gives_d65() {
    let mut camera = synthetic_camera();
    let neutral = reference::mat_vec(&CM_D65, reference::xy_to_xyz(reference::D65));
    camera.as_shot_neutral = Some(neutral.map(|value| value / neutral[1]));
    let solution = solve(&camera).unwrap();
    assert_eq!(solution.white_source, WhiteSource::AsShotNeutral);
    assert_eq!(solution.weight, 0.0);
    for (actual, expected) in solution.white_xy.iter().zip(reference::D65) {
        assert!(close(*actual, expected, 1e-9));
    }
}

/// 色温在两组之间时，迭代的结果是不动点：用它插值出的矩阵把中性值映射回它自己。
#[test]
fn neutral_iteration_reaches_fixed_point() {
    let camera = synthetic_camera();
    let pair = calibrations(&camera).unwrap();
    let solution = solve(&camera).unwrap();
    assert!(
        solution.weight > 0.0 && solution.weight < 1.0,
        "{solution:?}"
    );
    let matrix = interpolate(&pair, solution.white_xy).color_matrix;
    let back = xyz_to_xy(reference::mat_vec(
        &reference::mat_inv(&matrix),
        camera.as_shot_neutral.unwrap(),
    ));
    eprintln!(
        "白点 {:?}，{:.1} K，g = {:.4}，相机白 {:?}",
        solution.white_xy, solution.white_temperature, solution.weight, solution.camera_white
    );
    for k in 0..2 {
        assert!(close(back[k], solution.white_xy[k], 1e-7));
    }
}

/// 两个标签都没有：白点按 D65，并告诉外壳要提示；只有 AsShotWhiteXY 时直接用它。
#[test]
fn white_without_tags_is_d65() {
    let mut camera = synthetic_camera();
    camera.as_shot_neutral = None;
    assert!(camera.white_balance_assumed());
    let solution = solve(&camera).unwrap();
    assert_eq!(solution.white_source, WhiteSource::AssumedD65);
    assert_eq!(solution.white_xy, reference::D65);

    camera.as_shot_white_xy = Some(ILLUMINANT_A);
    assert!(!camera.white_balance_assumed());
    let solution = solve(&camera).unwrap();
    assert_eq!(solution.white_source, WhiteSource::AsShotWhiteXy);
    assert_eq!(solution.white_xy, ILLUMINANT_A);
    // A 光的 xy 求出约 2856 K，比标定光源 A 记的 2850 K 稍高，所以权重略小于 1。
    assert!(
        solution.weight > 0.99 && solution.weight < 1.0,
        "{}",
        solution.weight
    );
}

// ---------------------------------------------------------------------------
// 规格 4.5.6–4.5.8 相机白和矩阵
// ---------------------------------------------------------------------------

/// 两条路（有、没有前向矩阵）都把相机白映射到 D50，转到工作空间正好是 2^基准曝光 · (1, 1, 1)。
#[test]
fn camera_white_maps_to_working_white() {
    let mut without_forward = synthetic_camera();
    without_forward.forward_matrix = [None, None];
    for (label, camera) in [
        ("前向矩阵", synthetic_camera()),
        ("色彩矩阵", without_forward),
    ] {
        let solution = solve(&camera).unwrap();
        assert_eq!(
            solution.used_forward_matrix,
            camera.forward_matrix[0].is_some()
        );
        let w = solution.camera_white;
        assert_eq!(w.iter().copied().fold(0.0, f64::max), 1.0);
        let pcs = reference::mat_vec(&solution.camera_to_pcs, w);
        let working = reference::mat_vec(&to_working(&solution), w);
        let scale = (0.35f64 - 0.1).exp2();
        eprintln!("{label}：相机白 {w:?} → D50 {pcs:?} → 工作空间 {working:?}");
        for k in 0..3 {
            assert!(close(pcs[k], D50_PCS[k], 1e-12), "{label} {pcs:?}");
            assert!(close(working[k], scale, 1e-12), "{label} {working:?}");
        }
    }
}

/// 没有前向矩阵时，D50 白让最先饱和的通道正好饱和：PCS → 相机的 D50 最大分量是 1。
#[test]
fn without_forward_matrix_d50_saturates_first_channel() {
    let mut camera = synthetic_camera();
    camera.forward_matrix = [None, None];
    let solution = solve(&camera).unwrap();
    let camera_d50 = reference::mat_vec(&reference::mat_inv(&solution.camera_to_pcs), D50_PCS);
    let max = camera_d50.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(close(max, 1.0, 1e-12), "{camera_d50:?}");
}

/// 模拟增益：原始值多乘了 a，中性值也乘 a，白点不变；矩阵把 a ⊙ x 和 x 映射到成比例的结果
/// （比例是 max(a ⊙ w)，因为相机白按最大分量归一）。
#[test]
fn analog_balance_is_undone() {
    let gain = [1.3, 1.0, 0.8];
    for forward in [true, false] {
        let mut plain = synthetic_camera();
        if !forward {
            plain.forward_matrix = [None, None];
        }
        let mut gained = plain.clone();
        gained.analog_balance = Some(gain);
        gained.as_shot_neutral =
            Some([0, 1, 2].map(|k| plain.as_shot_neutral.unwrap()[k] * gain[k]));
        let a = solve(&plain).unwrap();
        let b = solve(&gained).unwrap();
        for k in 0..2 {
            assert!(close(a.white_xy[k], b.white_xy[k], 1e-9));
        }
        let factor = [0, 1, 2]
            .map(|k| a.camera_white[k] * gain[k])
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        let x = [0.2, 0.5, 0.3];
        let gx = [0, 1, 2].map(|k| x[k] * gain[k]);
        let pa = reference::mat_vec(&a.camera_to_pcs, x);
        let pb = reference::mat_vec(&b.camera_to_pcs, gx);
        for k in 0..3 {
            assert!(
                close(pb[k], factor * pa[k], 1e-12),
                "{forward}: {pa:?} {pb:?}"
            );
        }
    }
}

/// 相机校准只在两个签名相同时用。
#[test]
fn camera_calibration_needs_matching_signatures() {
    let calibration: Mat3 = [[1.05, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.97]];
    let mut camera = synthetic_camera();
    camera.camera_calibration = [Some(calibration), Some(calibration)];
    camera.camera_calibration_signature = Some("com.example.cal".into());
    camera.profile_calibration_signature = Some("com.example.other".into());
    let pair = calibrations(&camera).unwrap();
    assert_eq!(pair[0].color_matrix, CM_A);

    camera.profile_calibration_signature = Some("com.example.cal".into());
    let pair = calibrations(&camera).unwrap();
    assert_eq!(
        pair[0].color_matrix,
        reference::mat_mul(&calibration, &CM_A)
    );
    // 用了相机校准，相机白仍然映射到 D50。
    let solution = solve(&camera).unwrap();
    let pcs = reference::mat_vec(&solution.camera_to_pcs, solution.camera_white);
    for k in 0..3 {
        assert!(close(pcs[k], D50_PCS[k], 1e-12));
    }
}

/// 构造出的说明：三条曲线裁到相机白，原色矩阵就是第 6 章的结果乘基准曝光。
#[test]
fn from_camera_builds_clip_curves() {
    let solution = solve(&synthetic_camera()).unwrap();
    let space = synthetic_camera_space();
    for (k, &w) in solution.camera_white.iter().enumerate() {
        assert_eq!(space.curves()[k], Curve::ClipAt(w));
        // 码值 65535 · w 附近：以下原样，以上裁到 w。
        let edge = (w * 65_535.0).floor() as u16;
        assert_eq!(
            reference::linearize(&space.curves()[k], edge),
            f64::from(edge) / 65_535.0
        );
        assert_eq!(reference::linearize(&space.curves()[k], u16::MAX), w);
    }
    assert_eq!(*space.colorants(), solution.colorants);
}

#[test]
fn rejects_bad_tags() {
    let mut camera = synthetic_camera();
    camera.color_matrix[0] = None;
    assert_eq!(
        SourceColorSpace::from_camera(&camera),
        Err(CameraColorError::MissingColorMatrix1)
    );

    let mut camera = synthetic_camera();
    camera.as_shot_neutral = Some([0.5, 0.0, 0.6]);
    assert_eq!(
        SourceColorSpace::from_camera(&camera),
        Err(CameraColorError::NotPositive("AsShotNeutral"))
    );

    let mut camera = synthetic_camera();
    camera.color_matrix[1] = Some([[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(
        SourceColorSpace::from_camera(&camera),
        Err(CameraColorError::Singular("ColorMatrix"))
    );

    let mut camera = synthetic_camera();
    camera.forward_matrix[0] = Some([[f64::NAN; 3]; 3]);
    assert_eq!(
        SourceColorSpace::from_camera(&camera),
        Err(CameraColorError::NotFinite("ForwardMatrix1".into()))
    );

    let mut camera = synthetic_camera();
    camera.baseline_exposure = 30.0;
    assert!(matches!(
        SourceColorSpace::from_camera(&camera),
        Err(CameraColorError::BaselineExposure(_))
    ));
}
