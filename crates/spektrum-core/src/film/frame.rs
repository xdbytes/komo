//! 画幅：一张照片拍在多大的底片上（胶片模型规格第 19.1 节，SIM-03）。
//!
//! 照片的长边对上画幅的长边，由此把像素换成底片上的微米，空间效果和颗粒都按这个尺度算。6×4.5 和 6×6
//! 的长边都是 56 mm，效果相同，合成一项。

use serde::{Deserialize, Serialize};

/// 画幅。文件里写编号（[`Frame::id`]），定了不改、不重用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Frame {
    /// Super 16，16 mm 胶片的 W 型片窗：7.42 × 12.35 mm（SMPTE 201M-1996 表 1）。
    #[serde(rename = "super16")]
    Super16,
    /// 135 的半格：18 × 24 mm（ISO 1007:1995 第 1 节）。
    #[serde(rename = "half")]
    Half,
    /// 135：24 × 36 mm（ISO 1007）。
    #[default]
    #[serde(rename = "135")]
    F135,
    /// 120 的 6×4.5（41.5 × 56.0 mm）和 6×6（56.0 × 56.0 mm）。
    #[serde(rename = "6x6")]
    F6x6,
    /// 120 的 6×7：56.0 × 69.0 mm。
    #[serde(rename = "6x7")]
    F6x7,
    /// 120 的 6×9：56.0 × 82.6 mm。
    #[serde(rename = "6x9")]
    F6x9,
}

impl Frame {
    /// 全部画幅，从小到大（界面按这个顺序列）。
    pub const ALL: [Self; 6] = [
        Self::Super16,
        Self::Half,
        Self::F135,
        Self::F6x6,
        Self::F6x7,
        Self::F6x9,
    ];

    /// 长边（mm）。135 和半格按 ISO 1007:1995，Super 16 按 SMPTE 201M-1996 表 1（标称值），120 按
    /// ISO 1203:1984 表 2 的图像尺寸（公差 ±1.0 mm）。
    pub const fn long_edge_mm(self) -> f64 {
        match self {
            Self::Super16 => 12.35,
            Self::Half => 24.0,
            Self::F135 => 36.0,
            Self::F6x6 => 56.0,
            Self::F6x7 => 69.0,
            Self::F6x9 => 82.6,
        }
    }

    /// 编辑状态文件里的编号。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Super16 => "super16",
            Self::Half => "half",
            Self::F135 => "135",
            Self::F6x6 => "6x6",
            Self::F6x7 => "6x7",
            Self::F6x9 => "6x9",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_match_serialized_names() {
        for frame in Frame::ALL {
            let value = toml::Value::try_from(frame).unwrap();
            assert_eq!(value.as_str(), Some(frame.id()));
            assert_eq!(value.try_into::<Frame>().unwrap(), frame);
        }
        assert_eq!(Frame::default(), Frame::F135);
        assert!(
            Frame::ALL
                .windows(2)
                .all(|w| w[0].long_edge_mm() < w[1].long_edge_mm())
        );
    }
}
