//! 场景光源：照亮场景的标准光源（胶片模型规格第 4.5 节，SIM-03、D-28 补充）。
//!
//! 默认匹配胶片的标定光源；选别的光源时反射率不变、亮度对齐，各层仍按标定光源归一，所以错配会偏色。

use serde::{Deserialize, Serialize};

use super::spectral::{self, Spectrum};
use super::stock::Illuminant;

/// 场景光源。文件里写编号（[`SceneLight::id`]），定了不改、不重用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SceneLight {
    /// 匹配胶片：胶片包的标定光源，不偏色。
    #[default]
    #[serde(rename = "matched")]
    Matched,
    /// CIE D55，日光 5500 K。
    #[serde(rename = "D55")]
    D55,
    /// CIE D65，日光 6500 K（阴天）。
    #[serde(rename = "D65")]
    D65,
    /// 钨丝灯，3200 K 黑体（灯光型胶片的标定光源）。
    #[serde(rename = "blackbody-3200")]
    Blackbody3200,
    /// CIE 标准光源 A，白炽灯（约 2856 K）。
    #[serde(rename = "A")]
    A,
}

impl SceneLight {
    /// 全部光源（界面按这个顺序列）。
    pub const ALL: [Self; 5] = [
        Self::Matched,
        Self::D55,
        Self::D65,
        Self::Blackbody3200,
        Self::A,
    ];

    /// 编辑状态文件里的编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::D55 => "D55",
            Self::D65 => "D65",
            Self::Blackbody3200 => "blackbody-3200",
            Self::A => "A",
        }
    }

    /// 在 [`SceneLight::ALL`] 里的位置。
    pub(super) fn index(self) -> usize {
        self as usize
    }

    /// 网格上的光谱；匹配胶片时是标定光源 `film`。
    pub fn spectrum(self, film: Illuminant) -> Spectrum {
        match self {
            Self::Matched => film.spectrum(),
            Self::D55 => spectral::d55(),
            Self::D65 => spectral::d65(),
            Self::Blackbody3200 => spectral::blackbody(3200.0),
            Self::A => spectral::illuminant_a(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_match_serialized_names() {
        for (index, light) in SceneLight::ALL.into_iter().enumerate() {
            let value = toml::Value::try_from(light).unwrap();
            assert_eq!(value.as_str(), Some(light.id()));
            assert_eq!(value.try_into::<SceneLight>().unwrap(), light);
            assert_eq!(light.index(), index);
        }
        assert_eq!(SceneLight::default(), SceneLight::Matched);
    }

    #[test]
    fn explicit_film_illuminants_are_the_same_spectrum() {
        assert_eq!(
            SceneLight::D55.spectrum(Illuminant::Blackbody3200),
            Illuminant::D55.spectrum()
        );
        assert_eq!(
            SceneLight::Blackbody3200.spectrum(Illuminant::D55),
            Illuminant::Blackbody3200.spectrum()
        );
    }
}
