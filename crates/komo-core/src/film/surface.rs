//! 实体反射相纸表面质感（`docs/specs/film-model.md` 第 25.2 节，补充 D-28 / Phase 3）。
//!
//! 同时适用于彩色反射相纸（`StockKind::Paper`）与黑白反射相纸（`StockKind::BwPaper`）；
//! 电影正片、底片直扫与反转片忽略该选项并原样保留编辑状态中的值。
//!
//! 物理模型：
//! - 默认 [`PrintSurface::Clean`]：理想无眩光、100% 纸基白，并在 L5 输出层施以反射相纸精确黑点补偿
//!   （BPC），将相纸最大净密度黑点映射到显示纯黑 `0.0`、纸基白保持 `1.0`、中灰保持 `0.18`；
//! - 实体纸面（`Glossy / Lustre / Matte`）：不做黑点补偿，完整保留物理相纸最大黑度，并叠合第一表面
//!   非选择性漫反射眩光 `r_flare` 与纸基有效反射率 `ρ_base`：
//!   `ρ_eff(λ) = (1 − r_flare) · ρ_base · ρ_0(λ) + r_flare`。

use serde::{Deserialize, Serialize};

/// 实体反射相纸表面质感。文件里写 [`PrintSurface::id`]，定了不改、不重用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrintSurface {
    /// 纯净（默认）：100% 理想纸基白、零眩光，并施以反射相纸黑点补偿使最大密度黑位直达 0.0。
    #[default]
    Clean,
    /// 光泽纸：低第一表面漫反射眩光 0.5%，纸基反射率 98.5%，深黑扎实。
    Glossy,
    /// 绒面纸：中等漫反射眩光 1.2%，纸基反射率 97.0%，经典半光暗房纸感。
    Lustre,
    /// 哑光纸：较高漫反射眩光 2.5%，纸基反射率 95.0%，柔和抬黑与画廊美术纸观感。
    Matte,
}

impl PrintSurface {
    /// 全部纸面选项（界面按此顺序排列）。
    pub const ALL: [Self; 4] = [Self::Clean, Self::Glossy, Self::Lustre, Self::Matte];

    /// 在 [`Self::ALL`] 中的顺序下标。
    pub const fn index(self) -> usize {
        match self {
            Self::Clean => 0,
            Self::Glossy => 1,
            Self::Lustre => 2,
            Self::Matte => 3,
        }
    }

    /// 编辑状态文件里的编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Glossy => "glossy",
            Self::Lustre => "lustre",
            Self::Matte => "matte",
        }
    }

    /// 导出 EXIF 用的英文 ASCII 名称；默认 `Clean` 返回 `None`（不追加后缀）。
    pub const fn exif_name(self) -> Option<&'static str> {
        match self {
            Self::Clean => None,
            Self::Glossy => Some("Glossy"),
            Self::Lustre => Some("Lustre"),
            Self::Matte => Some("Matte"),
        }
    }

    /// 第一表面非选择性漫反射眩光比例 `r_flare`。
    pub const fn flare(self) -> f64 {
        match self {
            Self::Clean => 0.0,
            Self::Glossy => 0.005,
            Self::Lustre => 0.012,
            Self::Matte => 0.025,
        }
    }

    /// 纸基有效反射率 `ρ_base`。
    pub const fn base_reflectance(self) -> f64 {
        match self {
            Self::Clean => 1.0,
            Self::Glossy => 0.985,
            Self::Lustre => 0.970,
            Self::Matte => 0.950,
        }
    }

    /// 有效反射率线性参数 `(scale, flare)`，满足 `ρ_eff = scale · ρ_0 + flare`；
    /// `Clean` 精确返回 `(1.0, 0.0)`。
    pub const fn scale_and_flare(self) -> (f64, f64) {
        let flare = self.flare();
        let scale = (1.0 - flare) * self.base_reflectance();
        (scale, flare)
    }

    /// 将理想漫反射率 `rho` 映射为带纸面眩光与纸基反射率的有效反射率。
    /// `Clean` 逐位返回原值。
    #[inline]
    pub fn apply_reflectance(self, rho: f64) -> f64 {
        if self == Self::Clean {
            return rho;
        }
        let (scale, flare) = self.scale_and_flare();
        scale * rho + flare
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_ids_and_optics_are_consistent() {
        for (i, surface) in PrintSurface::ALL.into_iter().enumerate() {
            assert_eq!(surface.index(), i);
            let value = toml::Value::try_from(surface).unwrap();
            assert_eq!(value.as_str(), Some(surface.id()));
            assert_eq!(value.try_into::<PrintSurface>().unwrap(), surface);
        }
        assert_eq!(PrintSurface::default(), PrintSurface::Clean);
        assert_eq!(PrintSurface::Clean.scale_and_flare(), (1.0, 0.0));
        assert_eq!(PrintSurface::Clean.apply_reflectance(0.18), 0.18);
        assert!(PrintSurface::Glossy.flare() < PrintSurface::Lustre.flare());
        assert!(PrintSurface::Lustre.flare() < PrintSurface::Matte.flare());
        // 纸白单调递减，黑位单调抬升
        assert!(
            PrintSurface::Clean.apply_reflectance(1.0)
                > PrintSurface::Glossy.apply_reflectance(1.0)
        );
        assert!(
            PrintSurface::Glossy.apply_reflectance(1.0)
                > PrintSurface::Lustre.apply_reflectance(1.0)
        );
        assert!(
            PrintSurface::Lustre.apply_reflectance(1.0)
                > PrintSurface::Matte.apply_reflectance(1.0)
        );
        assert_eq!(PrintSurface::Matte.apply_reflectance(0.0), 0.025);
    }
}
