//! 色彩空间说明：原图的三条传递曲线和原色矩阵（规格第 2 节）。
//!
//! 有 ICC 配置时用 [`SourceColorSpace::from_icc`] 解析（规格第 5 节）；没有时用
//! [`SourceColorSpace::from_chromaticities`] 由色度坐标构造（规格 4.4）。构造时就做完全部检查，
//! 之后参考实现和 GPU 版本都可以假定它合法。

use std::fmt;

use super::reference::{self, Mat3};

/// ICC 参数曲线（`para`，ICC.1:2022 第 10.18 节表 68），规格 3.1。
///
/// 参数按文件里的顺序 g, a, b, c, d, e, f 存，类型用不到的补 0。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parametric {
    function: u8,
    params: [f64; 7],
}

impl Parametric {
    /// 每种函数类型（0–4）的参数个数。
    pub const PARAM_COUNTS: [usize; 5] = [1, 3, 4, 5, 7];

    /// sRGB 的传递曲线（IEC 61966-2-1），类型 3：g = 2.4，a = 1/1.055，b = 0.055/1.055，
    /// c = 1/12.92，d = 0.04045。
    pub const SRGB: Self = Self {
        function: 3,
        params: [
            2.4,
            1.0 / 1.055,
            0.055 / 1.055,
            1.0 / 12.92,
            0.040_45,
            0.0,
            0.0,
        ],
    };

    /// 函数类型 `function`（0–4）和它的参数。类型不认识或参数个数不对时返回 `None`。
    pub fn new(function: u16, params: &[f64]) -> Option<Self> {
        let count = *Self::PARAM_COUNTS.get(usize::from(function))?;
        if params.len() != count {
            return None;
        }
        let mut all = [0.0; 7];
        all[..count].copy_from_slice(params);
        Some(Self {
            function: function as u8,
            params: all,
        })
    }

    /// 函数类型 0–4。
    pub fn function(&self) -> u8 {
        self.function
    }

    /// 这种类型用到的参数，顺序是 g, a, b, c, d, e, f 的前几个。
    pub fn params(&self) -> &[f64] {
        &self.params[..Self::PARAM_COUNTS[usize::from(self.function)]]
    }

    /// 全部 7 个参数 [g, a, b, c, d, e, f]，用不到的是 0。
    pub fn all_params(&self) -> [f64; 7] {
        self.params
    }
}

/// 一条传递曲线：编码值 X ∈ [0, 1] → 线性值（规格 3.1）。
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// 恒等（ICC `curv`，n = 0）。
    Identity,
    /// 幂函数 X^γ（ICC `curv`，n = 1）。
    Gamma(f64),
    /// ICC 参数曲线（`para`）。
    Parametric(Parametric),
    /// 查表曲线（ICC `curv`，n ≥ 2）：等距的 16 位值，中间线性插值。
    Table(Vec<u16>),
}

/// 原图的色彩空间说明（规格第 2 节）。构造时检查过，一定合法。
#[derive(Clone, Debug, PartialEq)]
pub struct SourceColorSpace {
    curves: [Curve; 3],
    /// 原色矩阵 C：第 k 列是原色 k 在 D50 连接空间里的 XYZ。
    colorants: Mat3,
    /// A 通道是三个码值共用的分母（相机说明，规格第 2、4.6.5 节）。
    alpha_denominator: bool,
}

/// 规格第 2 节：原色矩阵行列式绝对值的下限。常见配置在 0.16 到 0.44 之间。
pub const MIN_COLORANT_DETERMINANT: f64 = 1e-6;

const CHANNEL_NAMES: [&str; 3] = ["R", "G", "B"];

impl SourceColorSpace {
    /// 由三条曲线（R、G、B）和三个原色列构造。`colorant_columns[k]` 是原色 k
    /// （线性值 (1, 0, 0)、(0, 1, 0)、(0, 0, 1)）在 D50 连接空间里的 XYZ，即 ICC 的
    /// `rXYZ`、`gXYZ`、`bXYZ`。按规格第 2 节检查，不合法就报错。
    pub fn new(
        curves: [Curve; 3],
        colorant_columns: [[f64; 3]; 3],
    ) -> Result<Self, ColorSpaceError> {
        let colorants: Mat3 =
            [0, 1, 2].map(|row| [0, 1, 2].map(|column| colorant_columns[column][row]));
        if colorants.iter().flatten().any(|value| !value.is_finite()) {
            return Err(ColorSpaceError::ColorantNotFinite);
        }
        let determinant = reference::det(&colorants);
        if determinant.abs() < MIN_COLORANT_DETERMINANT {
            return Err(ColorSpaceError::ColorantsSingular { determinant });
        }
        for (channel, curve) in curves.iter().enumerate() {
            check_curve(channel, curve)?;
        }
        Ok(Self {
            curves,
            colorants,
            alpha_denominator: false,
        })
    }

    /// 由色度坐标构造（规格 4.4）：`primaries` 是 R、G、B 的 (x, y)，`white` 是白点的 (x, y)。
    pub fn from_chromaticities(
        primaries: [[f64; 2]; 3],
        white: [f64; 2],
        curves: [Curve; 3],
    ) -> Result<Self, ColorSpaceError> {
        let matrix = reference::from_chromaticities(primaries, white);
        let columns = [0, 1, 2].map(|column| [0, 1, 2].map(|row| matrix[row][column]));
        Self::new(curves, columns)
    }

    /// sRGB（IEC 61966-2-1）：BT.709 原色、D65，三条都是 sRGB 参数曲线（规格 4.4）。
    pub fn srgb() -> Self {
        let curve = Curve::Parametric(Parametric::SRGB);
        Self::from_chromaticities(
            reference::SRGB_PRIMARIES,
            reference::D65,
            [curve.clone(), curve.clone(), curve],
        )
        .expect("sRGB 的说明一定合法")
    }

    /// 由相机 → D50 的原色列构造相机说明（规格 4.5.8）：三条曲线是恒等，A 通道是分母。
    pub(super) fn from_camera_columns(
        colorant_columns: [[f64; 3]; 3],
    ) -> Result<Self, ColorSpaceError> {
        let curves = [Curve::Identity, Curve::Identity, Curve::Identity];
        Ok(Self {
            alpha_denominator: true,
            ..Self::new(curves, colorant_columns)?
        })
    }

    /// 线性 sRGB（BT.709 原色、D65、恒等曲线，v5，供扩展线性浮点输入使用）。
    pub fn linear_srgb() -> Self {
        Self::from_chromaticities(
            reference::SRGB_PRIMARIES,
            reference::D65,
            [Curve::Identity, Curve::Identity, Curve::Identity],
        )
        .expect("线性 sRGB 的说明一定合法")
    }

    /// 线性 Display P3（P3 原色、D65、恒等曲线，v5，对应 iOS `kCGColorSpaceExtendedLinearDisplayP3`）。
    pub fn linear_display_p3() -> Self {
        Self::from_chromaticities(
            reference::DISPLAY_P3_PRIMARIES,
            reference::D65,
            [Curve::Identity, Curve::Identity, Curve::Identity],
        )
        .expect("线性 Display P3 的说明一定合法")
    }

    /// 线性 Rec.2020（BT.2020 原色、D65、恒等曲线，v5，对应引擎工作空间原色）。
    pub fn linear_rec2020() -> Self {
        Self::from_chromaticities(
            reference::REC2020_PRIMARIES,
            reference::D65,
            [Curve::Identity, Curve::Identity, Curve::Identity],
        )
        .expect("线性 Rec.2020 的说明一定合法")
    }

    /// 能不能用线性浮点输入（规格第 2 节 v5）：三条传递曲线都是 [`Curve::Identity`]，并且不是相机说明
    /// （v6 起相机说明的曲线也是恒等，但它的像素只收 16 位整数：A 通道是分母）。
    pub fn is_linear(&self) -> bool {
        !self.alpha_denominator && self.curves.iter().all(|c| matches!(c, Curve::Identity))
    }

    /// 解析照片里嵌入的 ICC 配置（规格第 5 节）。只支持矩阵/TRC 模型的 RGB 配置。
    pub fn from_icc(bytes: &[u8]) -> Result<Self, super::IccError> {
        super::icc::parse(bytes)
    }

    /// R、G、B 三条传递曲线。
    pub fn curves(&self) -> &[Curve; 3] {
        &self.curves
    }

    /// 原色矩阵 C（第 k 列是原色 k 的 XYZ）。
    pub fn colorants(&self) -> &Mat3 {
        &self.colorants
    }

    /// A 通道是不是三个码值共用的分母（规格第 2 节，只有相机说明是）。
    pub fn alpha_is_denominator(&self) -> bool {
        self.alpha_denominator
    }

    /// 规格 3.3 的矩阵 M = M_ws⁻¹ · C：原图的线性 RGB → 工作空间。
    pub fn to_working_space_matrix(&self) -> Mat3 {
        reference::source_to_working(&self.colorants)
    }

    /// 返回在线性工作空间上按 `2^ev` 缩放曝光的色彩空间副本（用于原图对比时匹配负片曝光，
    /// 直接复用 `InputTransform` 矩阵乘法，不引入额外的像素运算环节）。
    pub fn with_exposure_ev(&self, ev: f64) -> Self {
        if !ev.is_finite() || ev == 0.0 {
            return self.clone();
        }
        let scale = 2.0_f64.powf(ev.clamp(-20.0, 20.0));
        let colorants = self.colorants.map(|row| row.map(|v| v * scale));
        Self {
            curves: self.curves.clone(),
            colorants,
            alpha_denominator: self.alpha_denominator,
        }
    }
}

/// 规格第 2 节对一条曲线的检查：参数是有限数、类型 1 和 2 的 a ≠ 0、查表至少 2 项、
/// 每个码值都得到有限数，乘方的底数不为负。
fn check_curve(channel: usize, curve: &Curve) -> Result<(), ColorSpaceError> {
    match curve {
        Curve::Identity => {}
        Curve::Gamma(gamma) => {
            if !gamma.is_finite() {
                return Err(ColorSpaceError::ParameterNotFinite { channel });
            }
        }
        Curve::Parametric(parametric) => {
            if parametric.params().iter().any(|value| !value.is_finite()) {
                return Err(ColorSpaceError::ParameterNotFinite { channel });
            }
            let a = parametric.all_params()[1];
            if matches!(parametric.function(), 1 | 2) && a == 0.0 {
                return Err(ColorSpaceError::ZeroSlope { channel });
            }
        }
        Curve::Table(values) => {
            if values.len() < 2 {
                return Err(ColorSpaceError::TableTooShort {
                    channel,
                    len: values.len(),
                });
            }
        }
    }
    for code in 0..=u16::MAX {
        match reference::transfer(curve, reference::code_to_x(code)) {
            Some(value) if value.is_finite() => {}
            _ => return Err(ColorSpaceError::Undefined { channel, code }),
        }
    }
    Ok(())
}

/// 色彩空间说明不合法（规格第 2 节）。
#[derive(Clone, Debug, PartialEq)]
pub enum ColorSpaceError {
    /// 原色矩阵里有非有限数。
    ColorantNotFinite,
    /// 原色矩阵奇异或接近奇异。
    ColorantsSingular { determinant: f64 },
    /// 曲线参数里有非有限数。
    ParameterNotFinite { channel: usize },
    /// 参数曲线类型 1 或 2 的 a 是 0（分界 −b/a 无定义）。
    ZeroSlope { channel: usize },
    /// 查表曲线不到 2 项。
    TableTooShort { channel: usize, len: usize },
    /// 这个码值算出来无定义：乘方的底数为负，或者结果不是有限数。
    Undefined { channel: usize, code: u16 },
}

impl ColorSpaceError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ColorantNotFinite => "color_space.colorant_not_finite",
            Self::ColorantsSingular { .. } => "color_space.colorants_singular",
            Self::ParameterNotFinite { .. } => "color_space.parameter_not_finite",
            Self::ZeroSlope { .. } => "color_space.zero_slope",
            Self::TableTooShort { .. } => "color_space.table_too_short",
            Self::Undefined { .. } => "color_space.curve_undefined",
        }
    }
}

impl fmt::Display for ColorSpaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::ColorantNotFinite => write!(f, "原色矩阵里有非有限数"),
            Self::ColorantsSingular { determinant } => write!(
                f,
                "原色矩阵接近奇异（行列式 {determinant:e}，下限 {MIN_COLORANT_DETERMINANT:e}）"
            ),
            Self::ParameterNotFinite { channel } => {
                write!(f, "{} 通道的曲线参数里有非有限数", CHANNEL_NAMES[channel])
            }
            Self::ZeroSlope { channel } => write!(
                f,
                "{} 通道的参数曲线 a = 0，分界 −b/a 无定义",
                CHANNEL_NAMES[channel]
            ),
            Self::TableTooShort { channel, len } => write!(
                f,
                "{} 通道的查表曲线只有 {len} 项，至少要 2 项",
                CHANNEL_NAMES[channel]
            ),
            Self::Undefined { channel, code } => write!(
                f,
                "{} 通道的曲线在码值 {code} 处无定义（乘方的底数为负，或结果不是有限数）",
                CHANNEL_NAMES[channel]
            ),
        }
    }
}

impl std::error::Error for ColorSpaceError {}

#[cfg(test)]
mod tests {
    use super::SourceColorSpace;

    #[test]
    fn with_exposure_ev_scales_working_matrix_by_power_of_two() {
        let base = SourceColorSpace::srgb();
        assert_eq!(base.with_exposure_ev(0.0), base);

        let plus_one = base.with_exposure_ev(1.0);
        let base_m = base.to_working_space_matrix();
        let plus_m = plus_one.to_working_space_matrix();
        for r in 0..3 {
            for c in 0..3 {
                assert!((plus_m[r][c] - base_m[r][c] * 2.0).abs() < 1e-12);
            }
        }
        assert_eq!(plus_one.curves(), base.curves());
    }
}
