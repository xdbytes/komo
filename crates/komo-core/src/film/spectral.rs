//! 胶片模型的光谱网格和网格上的常数光谱（`docs/specs/film-model.md` 第 2 节）。
//!
//! 380–780 nm，每 5 nm 一个，共 81 个；积分一律按 5 nm 求和（Σ · 5 nm，各级相除时 5 nm 约掉）。

use crate::cie::{cie1931_2deg, d55, d65};
use crate::densitometry::Response;

/// 第一个波长（nm）。
pub const LAMBDA_MIN: u32 = 380;
/// 波长间隔（nm）。
pub const STEP: u32 = 5;
/// 波长个数：380–780 nm。
pub const COUNT: usize = 81;

/// 网格上的一条光谱。
pub type Spectrum = [f64; COUNT];

/// 第 `index` 个波长（nm）。
pub fn lambda(index: usize) -> f64 {
    f64::from(LAMBDA_MIN) + f64::from(STEP) * index as f64
}

/// 第 `index` 个波长的整数 nm。
fn lambda_nm(index: usize) -> u32 {
    LAMBDA_MIN + STEP * index as u32
}

/// CIE D65（数表，D-25）：工作空间的白（第 4.1 节）、观看光源（第 15 节）。
pub fn d65() -> Spectrum {
    std::array::from_fn(|i| d65::SPD[(lambda_nm(i) - d65::LAMBDA_MIN) as usize])
}

/// CIE D55（数表，D-25）：日光型胶片的标定日光（第 4.4 节，D-28）。
pub fn d55() -> Spectrum {
    std::array::from_fn(|i| d55::SPD[((lambda_nm(i) - d55::LAMBDA_MIN) / d55::STEP) as usize])
}

/// 第二辐射常数 c₂（m·K），普朗克公式用（第 13.1 节）。
pub const PLANCK_C2: f64 = 1.438_777e-2;

/// 温度 `kelvin` 的黑体，普朗克公式的相对值（只用形状）：λ⁻⁵ / (exp(c₂ / (λT)) − 1)，在 560 nm 归一为 1。
/// 印放光源是 3200 K（D-28）。
pub fn blackbody(kelvin: f64) -> Spectrum {
    let planck = |nm: f64| {
        let meters = nm * 1e-9;
        1.0 / (meters.powi(5) * ((PLANCK_C2 / (meters * kelvin)).exp() - 1.0))
    };
    let reference = planck(560.0);
    std::array::from_fn(|i| planck(lambda(i)) / reference)
}

/// CIE 标准光源 A（白炽灯，约 2856 K）：ISO/CIE DIS 11664-2:2020 式 1、4，560 nm 处是 100。场景光源用
/// （第 4.5 节）。
pub fn illuminant_a() -> Spectrum {
    // c₂ / T = 1.435 × 10⁷ / 2848 nm（1931 年的定义，温标改了以后合约 2856 K）。
    const C2_OVER_T: f64 = 1.435e7 / 2848.0;
    let shape = |nm: f64| nm.powi(-5) / ((C2_OVER_T / nm).exp() - 1.0);
    let reference = shape(560.0);
    std::array::from_fn(|i| 100.0 * shape(lambda(i)) / reference)
}

/// CIE 1931 2° 色匹配函数（数表，D-25），每个波长 [x̄, ȳ, z̄]。
pub fn cmf() -> [[f64; 3]; COUNT] {
    std::array::from_fn(|i| cie1931_2deg::CMF[(lambda_nm(i) - cie1931_2deg::LAMBDA_MIN) as usize])
}

/// D65 照明下反射率 1 的 XYZ（Y = 1）：工作空间的白（第 4.1 节）、片基白（第 15 节）、2383 白适应的
/// 目标（第 25.1 节）都用它。
pub fn d65_white_xyz() -> [f64; 3] {
    let (d65, cmf) = (d65(), cmf());
    let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
    std::array::from_fn(|k| (0..COUNT).map(|i| d65[i] * cmf[i][k] / norm).sum())
}

/// 密度计三个通道（红、绿、蓝）的光谱乘积 Π 在网格上的值（第 11.3 节，5 nm 在 log 上插值）。
pub fn products(responses: &[Response; 3]) -> [Spectrum; 3] {
    responses.map(|response| std::array::from_fn(|i| response.product(lambda(i))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_is_380_to_780_every_5_nm() {
        assert_eq!(lambda(0), 380.0);
        assert_eq!(lambda(COUNT - 1), 780.0);
        assert_eq!(d65()[36], 100.0, "560 nm 归一为 100");
        assert_eq!(d55()[0], d55::SPD[16]);
        assert_eq!(blackbody(3200.0)[36], 1.0);
        assert!(blackbody(3200.0)[80] > blackbody(3200.0)[0]);
        // 光源 A 约等于 2856 K 的黑体（CIE 015:2018 的说法）：形状相差不到 0.1%。
        let (a, black) = (illuminant_a(), blackbody(2856.0));
        assert_eq!(a[36], 100.0);
        for i in 0..COUNT {
            assert!(
                (a[i] / (100.0 * black[i]) - 1.0).abs() < 1e-3,
                "{}",
                lambda(i)
            );
        }
        assert_eq!(cmf()[35][1], 1.0, "555 nm 的 ȳ 是 1（CIE 015:2018 表 B.1）");
    }
}
