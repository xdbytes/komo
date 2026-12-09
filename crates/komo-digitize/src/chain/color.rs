//! 第三层校验用的色度换算：CIELAB 和 CIEDE2000 色差。只在开发工具里用，产品不用。
//!
//! - CIELAB：CIE 015:2018 第 8.2.1 节（式 8.6–8.8），白点由调用方给。
//! - CIEDE2000：CIE 142-2001；写法和中间量照 G. Sharma, W. Wu, E. N. Dalal, The CIEDE2000
//!   Color-Difference Formula: Implementation Notes, Supplementary Test Data, and Mathematical
//!   Observations, Color Research & Application 30(1), 2005，式 1–17，测试数据取它的表 1。

use std::f64::consts::PI;

/// XYZ → CIELAB，白点 `white`（同一个尺度，例如白的 Y = 1）。
pub fn lab(xyz: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    let delta: f64 = 6.0 / 29.0;
    let f = |t: f64| {
        if t > delta.powi(3) {
            t.cbrt()
        } else {
            t / (3.0 * delta * delta) + 4.0 / 29.0
        }
    };
    let [fx, fy, fz] = [0, 1, 2].map(|k| f(xyz[k] / white[k]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// 彩度 C*ab。
pub fn chroma(lab: [f64; 3]) -> f64 {
    lab[1].hypot(lab[2])
}

/// 色相角 h_ab（度，0–360）；彩度为 0 时为 0。
pub fn hue(lab: [f64; 3]) -> f64 {
    if lab[1] == 0.0 && lab[2] == 0.0 {
        return 0.0;
    }
    lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0)
}

/// 两个色相角之差 h₂ − h₁，折到 (−180, 180]。
pub fn hue_difference(h1: f64, h2: f64) -> f64 {
    let d = (h2 - h1).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// CIEDE2000 色差，k_L = k_C = k_H = 1（Sharma 等 2005 式 1–17）。
pub fn delta_e00(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    let rad = |deg: f64| deg * PI / 180.0;
    let pow7 = |x: f64| x.powi(7);
    let c_bar = (chroma(lab1) + chroma(lab2)) / 2.0;
    let g = 0.5 * (1.0 - (pow7(c_bar) / (pow7(c_bar) + pow7(25.0))).sqrt());
    let prime = |lab: [f64; 3]| [lab[0], (1.0 + g) * lab[1], lab[2]];
    let (p1, p2) = (prime(lab1), prime(lab2));
    let (c1, c2) = (chroma(p1), chroma(p2));
    let (h1, h2) = (hue(p1), hue(p2));
    let dl = p2[0] - p1[0];
    let dc = c2 - c1;
    let dh_angle = if c1 * c2 == 0.0 {
        0.0
    } else {
        hue_difference(h1, h2)
    };
    let dh = 2.0 * (c1 * c2).sqrt() * (rad(dh_angle) / 2.0).sin();
    let l_bar = (p1[0] + p2[0]) / 2.0;
    let c_bar_p = (c1 + c2) / 2.0;
    let h_bar = if c1 * c2 == 0.0 {
        h1 + h2
    } else if (h1 - h2).abs() <= 180.0 {
        (h1 + h2) / 2.0
    } else if h1 + h2 < 360.0 {
        (h1 + h2 + 360.0) / 2.0
    } else {
        (h1 + h2 - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * rad(h_bar - 30.0).cos()
        + 0.24 * rad(2.0 * h_bar).cos()
        + 0.32 * rad(3.0 * h_bar + 6.0).cos()
        - 0.20 * rad(4.0 * h_bar - 63.0).cos();
    let d_theta = 30.0 * (-((h_bar - 275.0) / 25.0).powi(2)).exp();
    let r_c = 2.0 * (pow7(c_bar_p) / (pow7(c_bar_p) + pow7(25.0))).sqrt();
    let s_l = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -rad(2.0 * d_theta).sin() * r_c;
    let (l, c, h) = (dl / s_l, dc / s_c, dh / s_h);
    (l * l + c * c + h * h + r_t * c * h).sqrt()
}

#[cfg(test)]
mod tests {
    use super::{delta_e00, hue_difference, lab};

    /// Sharma 等 2005 表 1 里的几对（覆盖色相跨 0°、一边是灰、彩度大的几种情况），四位小数。
    #[test]
    fn delta_e00_matches_sharma_table() {
        let pairs = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0011], 7.2195),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
            (
                [22.7233, 20.0904, -46.694],
                [23.0331, 14.973, -42.5619],
                2.0373,
            ),
            ([2.0776, 0.0795, -1.135], [0.9033, -0.0636, -0.5514], 0.9082),
        ];
        for (a, b, expected) in pairs {
            let de = delta_e00(a, b);
            assert!(
                (de - expected).abs() < 5e-5,
                "{a:?} {b:?}: {de} ≠ {expected}"
            );
            assert!((delta_e00(b, a) - de).abs() < 1e-12, "不对称");
        }
    }

    #[test]
    fn lab_of_white_and_gray() {
        let white = [0.9504, 1.0, 1.0888];
        assert_eq!(lab(white, white), [100.0, 0.0, 0.0]);
        let gray = lab(white.map(|v| v * 0.18), white);
        assert!((gray[0] - 49.496).abs() < 1e-3 && gray[1].abs() < 1e-12 && gray[2].abs() < 1e-12);
        assert_eq!(hue_difference(350.0, 10.0), 20.0);
        assert_eq!(hue_difference(10.0, 350.0), -20.0);
    }
}
