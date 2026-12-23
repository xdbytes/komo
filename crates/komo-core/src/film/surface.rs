//! 反射相纸的纸面（`docs/specs/film-model.md` 第 25.2 节，D-28）：彩色、黑白反射相纸都有；电影正片、
//! 底片直扫和反转片没有纸面，编辑状态里的值原样保留、不起作用。
//!
//! 纸面是渲染参数，不进查找表：L5 算出相纸的反射率（纸白 = 1）以后，逐通道乘一次、加一次
//! （[`PrintSurface::affine`]）。实体纸面加一层均匀的反光；“纯净”不加反光，改做黑点补偿。

use serde::{Deserialize, Serialize};

/// 反射相纸的纸面。文件里写 [`PrintSurface::id`]，定了不改、不重用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrintSurface {
    /// 纯净（默认）：没有反光，相纸最黑处补偿到 0。
    #[default]
    Clean,
    /// 光泽：反光 0.5%。
    Glossy,
    /// 绒面：反光 1.2%。
    Lustre,
    /// 哑光：反光 2.5%。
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

    /// 纸面反光 `f`：均匀加在整张照片上的那层光，占纸白的比例（依据见规格第 25.2 节）。
    pub const fn flare(self) -> f64 {
        match self {
            Self::Clean => 0.0,
            Self::Glossy => 0.005,
            Self::Lustre => 0.012,
            Self::Matte => 0.025,
        }
    }

    /// 规格 22.7、25.2：L5 末尾一次乘加的 `[系数, 加数]`，输出 = 系数 · r + 加数，纸白 1 总是映射到 1。
    /// `black` 是相纸最黑处的反射率（纸白 = 1）；没有纸面的介质是 0，原样输出。
    pub fn affine(self, black: f64) -> [f64; 2] {
        if black == 0.0 {
            return [1.0, 0.0];
        }
        match self {
            Self::Clean => {
                let scale = 1.0 / (1.0 - black);
                [scale, -black * scale]
            }
            Self::Glossy | Self::Lustre | Self::Matte => [1.0 - self.flare(), self.flare()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_ids_and_affine_are_consistent() {
        const BLACK: f64 = 0.004;
        let mut previous = -1.0;
        for (i, surface) in PrintSurface::ALL.into_iter().enumerate() {
            assert_eq!(surface.index(), i);
            let value = toml::Value::try_from(surface).unwrap();
            assert_eq!(value.as_str(), Some(surface.id()));
            assert_eq!(value.try_into::<PrintSurface>().unwrap(), surface);
            // 四档纸白都是 1，最黑处依次抬高；没有纸面的介质不受影响。
            let [scale, offset] = surface.affine(BLACK);
            assert!((scale + offset - 1.0).abs() < 1e-15, "{surface:?}");
            let black = scale * BLACK + offset;
            assert!(black > previous, "{surface:?}");
            previous = black;
            assert_eq!(surface.affine(0.0), [1.0, 0.0]);
        }
        assert_eq!(PrintSurface::default(), PrintSurface::Clean);
        let [scale, offset] = PrintSurface::Clean.affine(BLACK);
        assert!((scale * BLACK + offset).abs() < 1e-15);
    }
}
