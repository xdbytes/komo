//! CIE 的标准数表（决定记录 D-25：当作标准规定的常数使用，写明出处）。
//!
//! - [`cie1931_2deg`]：CIE 1931 2° 标准色度观察者的色匹配函数，360–830 nm，每 1 nm。
//!   DNG 的 IlluminantData 给光谱时用它积分出色度（输入转换规格 4.5.2）；胶片模型的光谱积分
//!   （`docs/specs/film-model.md` 第 2 节，380–780 nm、每 5 nm）也取自这张表。

pub mod cie1931_2deg;

/// 光谱 S(λ) 在 CIE 1931 2° 观察者下的色度 (x, y)：在 360–830 nm 每 1 nm 求和
/// X = Σ S(λ) x̄(λ) 等，x = X / (X + Y + Z)。`spectrum` 给出任一波长（nm）上的值。
/// X + Y + Z 不是正数时返回 `None`。
pub fn spectrum_xy(spectrum: impl Fn(f64) -> f64) -> Option<[f64; 2]> {
    let mut xyz = [0.0f64; 3];
    for (index, cmf) in cie1931_2deg::CMF.iter().enumerate() {
        let lambda = f64::from(cie1931_2deg::LAMBDA_MIN) + index as f64;
        let power = spectrum(lambda);
        for k in 0..3 {
            xyz[k] += power * cmf[k];
        }
    }
    let sum = xyz[0] + xyz[1] + xyz[2];
    (sum.is_finite() && sum > 0.0).then(|| [xyz[0] / sum, xyz[1] / sum])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 等能光谱 E 的色度按定义是 (1/3, 1/3)：CIE 1931 的三条函数积分相等。数表按 1 nm
    /// 求和得 X、Y、Z = 106.865、106.857、106.892，色度 (0.33331, 0.33329)，差 2 × 10⁻⁵ 来自
    /// 数表的有效数字和 360–830 nm 的截断。
    #[test]
    fn equal_energy_is_one_third() {
        let [x, y] = spectrum_xy(|_| 1.0).unwrap();
        assert!((x - 0.333_314).abs() < 1e-6, "x = {x}");
        assert!((y - 0.333_288).abs() < 1e-6, "y = {y}");
        assert!((x - 1.0 / 3.0).abs() < 1e-4 && (y - 1.0 / 3.0).abs() < 1e-4);
    }

    #[test]
    fn table_covers_360_to_830() {
        assert_eq!(
            cie1931_2deg::CMF.len() as u32,
            cie1931_2deg::LAMBDA_MAX - cie1931_2deg::LAMBDA_MIN + 1
        );
        // ȳ 在 555 nm 附近取最大值 1（CIE 015:2018 表 B.1）。
        let peak = cie1931_2deg::CMF
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))
            .unwrap();
        assert_eq!(peak.0 as u32 + cie1931_2deg::LAMBDA_MIN, 555);
        assert_eq!(peak.1[1], 1.0);
    }
}
