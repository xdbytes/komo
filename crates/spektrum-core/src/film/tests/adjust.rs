//! 基础调参（胶片模型规格第 27 节，D-43）的 f64 参考检查：入片前白平衡（色温、色调）。
//! GPU 的逐级对比在 `gpu.rs`（L1 探针沿用第 6.3 节的阈值）。

use super::data;
use crate::display_encode::reference::uniform01;
use crate::film::reference::{
    self, FilmParams, luminance, negative_exposure, white_balance, white_balance_matrix,
};
use crate::film::{FilmModel, MIDDLE_GRAY};
use crate::input_transform::reference::{Mat3, mat_mul, mat_vec};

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
        (-200.0, -1.258),
        (-150.0, -0.925),
        (-100.0, -0.597),
        (-50.0, -0.282),
        (50.0, 0.264),
        (100.0, 0.527),
        (150.0, 0.783),
        (200.0, 1.039),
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
    assert!((magenta - -0.188).abs() < 0.002 && (green - 0.222).abs() < 0.002);
}
