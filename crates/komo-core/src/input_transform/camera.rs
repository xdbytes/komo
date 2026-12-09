//! 由相机色彩构造色彩空间说明（规格 4.5，DNG 规范 1.7.1 第 6 章，决定记录 D-24）。
//!
//! 外壳解码 DNG 以后，把色彩标签原样放进 [`CameraColor`] 交给引擎；引擎在这里算出相机 → D50
//! 连接空间的矩阵和相机白，构造成普通的 [`SourceColorSpace`]：三条曲线是恒等、A 通道是分母
//! （规格第 2 节；高光由 [`recover_highlights`](super::recover_highlights) 恢复，规格 4.6），原色矩阵是 2^(BaselineExposure + BaselineExposureOffset) 乘
//! 相机 → D50 的矩阵。之后的线性化、缩小、转工作空间和 TIFF 走同一套代码，GPU 不用改。
//!
//! 全部用 f64，函数名和规格 4.5 的小节对应。规范没写的细节照 Adobe DNG SDK 1.4 的实现
//! （`dng_color_spec.cpp`、`dng_temperature.cpp`、`dng_camera_profile.cpp`），注释里标了“照 SDK”。

use std::fmt;

use serde::{Deserialize, Serialize};

use super::color_space::{ColorSpaceError, SourceColorSpace};
use super::reference::{self, D50_PCS, Mat3};
use crate::cie;

/// 标定光源（DNG 的 CalibrationIlluminant1/2，规格 4.5.2）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Illuminant {
    /// EXIF LightSource 的代码（DNG 规范第 4 章 CalibrationIlluminant1）。255（Other）而且没有
    /// IlluminantData 时也用它，色温当作未知。
    LightSource(u16),
    /// 255（Other），IlluminantData 给的色度 (x, y)。
    Xy([f64; 2]),
    /// 255（Other），IlluminantData 给的光谱：第一个采样的波长、采样间隔（nm）和各采样的值。
    Spectrum {
        min_lambda: f64,
        spacing: f64,
        values: Vec<f64>,
    },
}

/// DNG 的相机色彩标签，外壳原样读出（规格 4.5.1，胶片模型规格第 3.1 节的表）。
///
/// 矩阵都按 DNG 的存法：`m[行][列]`，ColorMatrix 是 XYZ → 参考相机（3 行对应相机的 3 个通道），
/// ForwardMatrix 是白平衡后的相机 → XYZ D50，CameraCalibration 是相机 → 参考相机。下标 0、1
/// 是第 1、2 组标定；第 3 组（DNG 1.6 起）不用（D-24 的补充）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraColor {
    pub calibration_illuminant: [Option<Illuminant>; 2],
    pub color_matrix: [Option<Mat3>; 2],
    pub forward_matrix: [Option<Mat3>; 2],
    pub camera_calibration: [Option<Mat3>; 2],
    pub camera_calibration_signature: Option<String>,
    pub profile_calibration_signature: Option<String>,
    pub analog_balance: Option<[f64; 3]>,
    pub as_shot_neutral: Option<[f64; 3]>,
    pub as_shot_white_xy: Option<[f64; 2]>,
    /// BaselineExposure，没有时是 0。
    pub baseline_exposure: f64,
    /// BaselineExposureOffset，没有时是 0。
    pub baseline_exposure_offset: f64,
}

impl CameraColor {
    /// AsShotNeutral 和 AsShotWhiteXY 都没有：白点按 D65，界面要提示（规格 4.5.5，D-24 的补充）。
    pub fn white_balance_assumed(&self) -> bool {
        self.as_shot_neutral.is_none() && self.as_shot_white_xy.is_none()
    }
}

/// 白点从哪来（规格 4.5.5）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhiteSource {
    /// AsShotNeutral，迭代求出 xy。
    AsShotNeutral,
    /// AsShotWhiteXY。
    AsShotWhiteXy,
    /// 两个都没有，按 D65。
    AssumedD65,
}

/// 第 6 章的中间结果，测试和日志用。
#[derive(Clone, Debug, PartialEq)]
pub struct CameraSolution {
    pub white_source: WhiteSource,
    /// 白点 (x, y)。
    pub white_xy: [f64; 2],
    /// 白点的相关色温（K）。
    pub white_temperature: f64,
    /// 第 1 组标定的权重 g（规格 4.5.4）。
    pub weight: f64,
    /// 排好序以后两组标定的色温（K）。只有一组可用时都是 5000。
    pub temperatures: [f64; 2],
    /// 相机白 w（规格 4.5.6），最大分量是 1。
    pub camera_white: [f64; 3],
    /// 用没用前向矩阵（规格 4.5.7）。
    pub used_forward_matrix: bool,
    /// 相机 → D50 连接空间的 XYZ（规格 4.5.7），不含基准曝光。
    pub camera_to_pcs: Mat3,
    /// 原色矩阵 C = 2^(BaselineExposure + BaselineExposureOffset) · CameraToPCS（规格 4.5.8）。
    pub colorants: Mat3,
}

impl SourceColorSpace {
    /// 由 DNG 的相机色彩标签构造（规格 4.5）。
    pub fn from_camera(camera: &CameraColor) -> Result<Self, CameraColorError> {
        let solution = solve(camera)?;
        from_solution(&solution).map_err(CameraColorError::ColorSpace)
    }
}

/// 规格 4.5.8：由第 6 章的结果组成色彩空间说明。
pub fn from_solution(solution: &CameraSolution) -> Result<SourceColorSpace, ColorSpaceError> {
    let columns = [0, 1, 2].map(|column| [0, 1, 2].map(|row| solution.colorants[row][column]));
    SourceColorSpace::from_camera_columns(columns)
}

/// 规格 4.5：整个第 6 章，求出白点、相机白和相机 → D50 的矩阵。
pub fn solve(camera: &CameraColor) -> Result<CameraSolution, CameraColorError> {
    check(camera)?;
    let calibrations = calibrations(camera)?;
    let (white_xy, white_source) = white_xy(camera, &calibrations)?;
    let interpolated = interpolate(&calibrations, white_xy);
    let camera_white = camera_white(&interpolated.color_matrix, white_xy)?;
    let (camera_to_pcs, used_forward_matrix) =
        camera_to_pcs(camera, &interpolated, white_xy, camera_white)?;
    let exposure = (camera.baseline_exposure + camera.baseline_exposure_offset).exp2();
    let colorants = camera_to_pcs.map(|row| row.map(|value| value * exposure));
    Ok(CameraSolution {
        white_source,
        white_xy,
        white_temperature: xy_temperature(white_xy),
        weight: interpolated.weight,
        temperatures: [calibrations[0].temperature, calibrations[1].temperature],
        camera_white,
        used_forward_matrix,
        camera_to_pcs,
        colorants,
    })
}

// ---------------------------------------------------------------------------
// 规格 4.5.1 检查
// ---------------------------------------------------------------------------

/// 规格 4.5.1：标签的值都是有限数；ColorMatrix1 必须有；中性值、模拟增益都是正数；
/// 白点的 y 是正数；基准曝光在 ±20 档以内。
fn check(camera: &CameraColor) -> Result<(), CameraColorError> {
    if camera.color_matrix[0].is_none() {
        return Err(CameraColorError::MissingColorMatrix1);
    }
    let matrices = [
        ("ColorMatrix", &camera.color_matrix),
        ("ForwardMatrix", &camera.forward_matrix),
        ("CameraCalibration", &camera.camera_calibration),
    ];
    for (name, pair) in matrices {
        for (index, matrix) in pair.iter().enumerate() {
            if let Some(matrix) = matrix
                && matrix.iter().flatten().any(|value| !value.is_finite())
            {
                return Err(CameraColorError::NotFinite(format!("{name}{}", index + 1)));
            }
        }
    }
    for (name, values) in [
        ("AnalogBalance", camera.analog_balance),
        ("AsShotNeutral", camera.as_shot_neutral),
    ] {
        if let Some(values) = values
            && values
                .iter()
                .any(|value| !(value.is_finite() && *value > 0.0))
        {
            return Err(CameraColorError::NotPositive(name));
        }
    }
    if let Some([x, y]) = camera.as_shot_white_xy
        && !(x.is_finite() && y.is_finite() && x >= 0.0 && y > 0.0 && x + y <= 1.0)
    {
        return Err(CameraColorError::InvalidWhiteXy([x, y]));
    }
    for (index, illuminant) in camera.calibration_illuminant.iter().enumerate() {
        let valid = match illuminant {
            Some(Illuminant::Xy([x, y])) => {
                x.is_finite() && y.is_finite() && *x >= 0.0 && *y > 0.0 && x + y <= 1.0
            }
            Some(Illuminant::Spectrum {
                min_lambda,
                spacing,
                values,
            }) => {
                min_lambda.is_finite()
                    && spacing.is_finite()
                    && *spacing > 0.0
                    && values.len() >= 2
                    && values.iter().all(|value| value.is_finite())
            }
            _ => true,
        };
        if !valid {
            return Err(CameraColorError::InvalidIlluminantData(index + 1));
        }
    }
    let exposure = camera.baseline_exposure + camera.baseline_exposure_offset;
    if !(exposure.is_finite() && exposure.abs() <= MAX_BASELINE_EXPOSURE) {
        return Err(CameraColorError::BaselineExposure(exposure));
    }
    Ok(())
}

/// 规格 4.5.1：BaselineExposure + BaselineExposureOffset 的绝对值上限（档）。常见相机在 −1 到 +2，
/// 这个界只为挡掉坏文件，和负片曝光的有效范围一样。
pub const MAX_BASELINE_EXPOSURE: f64 = 20.0;

// ---------------------------------------------------------------------------
// 规格 4.5.2 标定光源的色温
// ---------------------------------------------------------------------------

/// 规格 4.5.2：Robertson 法的等温线表（Wyszecki & Stiles《Color Science》第 2 版第 228 页）：
/// 每行是 [倒色温（mired）, u, v, 等温线的斜率 t]，u、v 是 CIE 1960 UCS 坐标。和 SDK 的表相同。
#[rustfmt::skip]
pub const ROBERTSON: [[f64; 4]; 31] = [
    [  0.0, 0.18006, 0.26352,   -0.24341],
    [ 10.0, 0.18066, 0.26589,   -0.25479],
    [ 20.0, 0.18133, 0.26846,   -0.26876],
    [ 30.0, 0.18208, 0.27119,   -0.28539],
    [ 40.0, 0.18293, 0.27407,   -0.30470],
    [ 50.0, 0.18388, 0.27709,   -0.32675],
    [ 60.0, 0.18494, 0.28021,   -0.35156],
    [ 70.0, 0.18611, 0.28342,   -0.37915],
    [ 80.0, 0.18740, 0.28668,   -0.40955],
    [ 90.0, 0.18880, 0.28997,   -0.44278],
    [100.0, 0.19032, 0.29326,   -0.47888],
    [125.0, 0.19462, 0.30141,   -0.58204],
    [150.0, 0.19962, 0.30921,   -0.70471],
    [175.0, 0.20525, 0.31647,   -0.84901],
    [200.0, 0.21142, 0.32312,   -1.0182],
    [225.0, 0.21807, 0.32909,   -1.2168],
    [250.0, 0.22511, 0.33439,   -1.4512],
    [275.0, 0.23247, 0.33904,   -1.7298],
    [300.0, 0.24010, 0.34308,   -2.0637],
    [325.0, 0.24702, 0.34655,   -2.4681],
    [350.0, 0.25591, 0.34951,   -2.9641],
    [375.0, 0.26400, 0.35200,   -3.5814],
    [400.0, 0.27218, 0.35407,   -4.3633],
    [425.0, 0.28039, 0.35577,   -5.3762],
    [450.0, 0.28863, 0.35714,   -6.7262],
    [475.0, 0.29685, 0.35823,   -8.5955],
    [500.0, 0.30505, 0.35907,  -11.324],
    [525.0, 0.31320, 0.35968,  -15.628],
    [550.0, 0.32129, 0.36011,  -23.325],
    [575.0, 0.32931, 0.36038,  -40.770],
    [600.0, 0.33724, 0.36051, -116.45],
];

/// 规格 4.5.2：色度 (x, y) 的相关色温（K），Robertson 法（[Rob68]），算法照 SDK 的
/// `dng_temperature::Set_xy_coord`：从低倒色温往高找，测试点落到等温线下方时，在这条和上一条
/// 之间按到两条线的距离插值倒色温；比表里最高的倒色温还低的，取最后两条外推出的值。
pub fn xy_temperature(xy: [f64; 2]) -> f64 {
    1.0e6 / xy_mired(xy)
}

/// 同 [`xy_temperature`]，返回倒色温（mired）。胶片模型规格第 27.1 节的 $m_{\text{D65}}$ 也用它。
pub fn xy_mired(xy: [f64; 2]) -> f64 {
    let [u, v] = xy_to_uv(xy);
    let mut last_dt = 0.0;
    for index in 1..ROBERTSON.len() {
        let [_, ui, vi, ti] = ROBERTSON[index];
        let length = (1.0 + ti * ti).sqrt();
        let (du, dv) = (1.0 / length, ti / length);
        // 测试点在等温线哪一侧（有向距离）。
        let dt = -(u - ui) * dv + (v - vi) * du;
        if dt <= 0.0 || index == ROBERTSON.len() - 1 {
            let dt = -dt.min(0.0);
            let f = if index == 1 { 0.0 } else { dt / (last_dt + dt) };
            return ROBERTSON[index - 1][0] * f + ROBERTSON[index][0] * (1.0 - f);
        }
        last_dt = dt;
    }
    unreachable!("最后一条等温线一定会返回")
}

/// CIE 1931 (x, y) → CIE 1960 UCS (u, v)：u = 2x / (1.5 − x + 6y)，v = 3y / (1.5 − x + 6y)
/// （胶片模型规格第 27.1 节第 1 步）。
pub fn xy_to_uv(xy: [f64; 2]) -> [f64; 2] {
    let [x, y] = xy;
    let denominator = 1.5 - x + 6.0 * y;
    [2.0 * x / denominator, 3.0 * y / denominator]
}

/// CIE 1960 UCS (u, v) → CIE 1931 (x, y)：x = 3u / (2u − 8v + 4)，y = 2v / (2u − 8v + 4)（第 27.1 节第 1 步）。
pub fn uv_to_xy(uv: [f64; 2]) -> [f64; 2] {
    let [u, v] = uv;
    let denominator = 2.0 * u - 8.0 * v + 4.0;
    [3.0 * u / denominator, 2.0 * v / denominator]
}

/// 胶片模型规格第 27.1 节第 2 步：倒色温 `mired`（夹到表的范围里）处的普朗克点 (u, v) 和等温线斜率 t，
/// 在 [`ROBERTSON`] 相邻两行之间按倒色温线性插值。
pub(crate) fn planck_at(mired: f64) -> ([f64; 2], f64) {
    let last = ROBERTSON.len() - 1;
    let m = mired.clamp(ROBERTSON[0][0], ROBERTSON[last][0]);
    let index = ROBERTSON[..last]
        .iter()
        .rposition(|row| row[0] <= m)
        .unwrap_or(0);
    let (a, b) = (ROBERTSON[index], ROBERTSON[index + 1]);
    let s = (m - a[0]) / (b[0] - a[0]);
    let lerp = |k: usize| a[k] + s * (b[k] - a[k]);
    ([lerp(1), lerp(2)], lerp(3))
}

/// 胶片模型规格第 27.1 节第 2 步：斜率为 `t`（< 0）的等温线方向上、指向普朗克轨迹上方（偏绿、+Duv）的
/// 单位向量 $\hat n = (-1, -t) / \sqrt{1 + t^2}$。
pub(crate) fn isotherm_normal(t: f64) -> [f64; 2] {
    let length = (1.0 + t * t).sqrt();
    [-1.0 / length, -t / length]
}

/// 规格 4.5.2：EXIF LightSource 代码 → 色温（K），照 SDK 的
/// `dng_camera_profile::IlluminantToTemperature`。不认识的代码（含 0“未知”和没有 IlluminantData
/// 的 255）返回 0，表示色温未知。
pub fn light_source_temperature(code: u16) -> f64 {
    match code {
        // Standard light A、Tungsten
        17 | 3 => 2850.0,
        // ISO studio tungsten
        24 => 3200.0,
        // D50
        23 => 5000.0,
        // D55、Daylight、Fine weather、Flash、Standard light B
        20 | 1 | 9 | 4 | 18 => 5500.0,
        // D65、Standard light C、Cloudy weather
        21 | 19 | 10 => 6500.0,
        // D75、Shade
        22 | 11 => 7500.0,
        // Daylight fluorescent
        12 => (5700.0 + 7100.0) * 0.5,
        // Day white fluorescent
        13 => (4600.0 + 5500.0) * 0.5,
        // Cool white fluorescent、Fluorescent
        14 | 2 => (3800.0 + 4500.0) * 0.5,
        // White fluorescent
        15 => (3250.0 + 3800.0) * 0.5,
        // Warm white fluorescent
        16 => (2600.0 + 3250.0) * 0.5,
        _ => 0.0,
    }
}

/// 规格 4.5.2：IlluminantData 的光谱 → 色度：用 CIE 1931 2° 观察者在 360–830 nm 积分
/// （DNG 规范第 84 页）。最小波长以下取第一个采样，最大波长以上取最后一个，中间线性插值。
pub fn spectrum_xy(min_lambda: f64, spacing: f64, values: &[f64]) -> Option<[f64; 2]> {
    let last = values.len() - 1;
    cie::spectrum_xy(|lambda| {
        let position = (lambda - min_lambda) / spacing;
        if position <= 0.0 {
            values[0]
        } else if position >= last as f64 {
            values[last]
        } else {
            let index = position.floor() as usize;
            let t = position - index as f64;
            values[index] + t * (values[index + 1] - values[index])
        }
    })
}

/// 规格 4.5.2：一个标定光源的色温（K），0 表示未知。
pub fn illuminant_temperature(illuminant: &Illuminant) -> f64 {
    match illuminant {
        Illuminant::LightSource(code) => light_source_temperature(*code),
        Illuminant::Xy(xy) => xy_temperature(*xy),
        Illuminant::Spectrum {
            min_lambda,
            spacing,
            values,
        } => spectrum_xy(*min_lambda, *spacing, values).map_or(0.0, xy_temperature),
    }
}

// ---------------------------------------------------------------------------
// 规格 4.5.3 两组标定
// ---------------------------------------------------------------------------

/// 一组标定（规格 4.5.3）：色温和已经乘好的矩阵。
#[derive(Clone, Debug, PartialEq)]
pub struct Calibration {
    /// 色温（K）。
    pub temperature: f64,
    /// AB · CC · CM：XYZ → 这台相机。
    pub color_matrix: Mat3,
    /// 归一过的前向矩阵：单位向量映射到 D50。
    pub forward_matrix: Option<Mat3>,
    /// CC（签名不同时是单位矩阵）。
    pub camera_calibration: Mat3,
}

const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn diagonal(values: [f64; 3]) -> Mat3 {
    [0, 1, 2].map(|row| [0, 1, 2].map(|column| if row == column { values[row] } else { 0.0 }))
}

/// 规格 4.5.3：前向矩阵按行缩放，使单位向量 (1, 1, 1) 正好映射到 D50（照 SDK 的
/// `NormalizeForwardMatrix`）。某一行的和是 0 时这个前向矩阵不能用。
pub fn normalize_forward_matrix(matrix: &Mat3) -> Option<Mat3> {
    let sums = reference::mat_vec(matrix, [1.0; 3]);
    if sums.contains(&0.0) {
        return None;
    }
    Some([0, 1, 2].map(|row| matrix[row].map(|value| value * D50_PCS[row] / sums[row])))
}

/// 规格 4.5.3：整理两组标定。CM_k ← AB · CC_k · CM_k；CameraCalibration 只在
/// CameraCalibrationSignature 和 ProfileCalibrationSignature 相同时用（两个都没有也算相同，照 SDK），
/// 否则用单位矩阵。只有一组、或者两组的色温有一个未知、或者相同时，两组都用第 1 组，色温都记
/// 5000 K（照 SDK），不插值。否则按色温从低到高排。
pub fn calibrations(camera: &CameraColor) -> Result<[Calibration; 2], CameraColorError> {
    let analog = diagonal(camera.analog_balance.unwrap_or([1.0; 3]));
    let use_calibration =
        camera.camera_calibration_signature == camera.profile_calibration_signature;
    let make = |index: usize| -> Option<Calibration> {
        let color_matrix = camera.color_matrix[index]?;
        let camera_calibration = camera.camera_calibration[index]
            .filter(|_| use_calibration)
            .unwrap_or(IDENTITY);
        let temperature = camera.calibration_illuminant[index]
            .as_ref()
            .map_or(0.0, illuminant_temperature);
        Some(Calibration {
            temperature,
            color_matrix: reference::mat_mul(
                &analog,
                &reference::mat_mul(&camera_calibration, &color_matrix),
            ),
            forward_matrix: camera.forward_matrix[index]
                .as_ref()
                .and_then(normalize_forward_matrix),
            camera_calibration,
        })
    };
    let first = make(0).ok_or(CameraColorError::MissingColorMatrix1)?;
    let second = make(1);
    let pair = match second {
        Some(second)
            if first.temperature > 0.0
                && second.temperature > 0.0
                && first.temperature != second.temperature =>
        {
            if first.temperature < second.temperature {
                [first, second]
            } else {
                [second, first]
            }
        }
        _ => {
            let single = Calibration {
                temperature: SINGLE_TEMPERATURE,
                ..first
            };
            [single.clone(), single]
        }
    };
    for calibration in &pair {
        if reference::det(&calibration.color_matrix).abs() < MIN_MATRIX_DETERMINANT {
            return Err(CameraColorError::Singular("ColorMatrix"));
        }
    }
    Ok(pair)
}

/// 规格 4.5.3：只有一组可用的标定时记的色温（照 SDK）。两组相同，插值权重不起作用。
pub const SINGLE_TEMPERATURE: f64 = 5000.0;

/// 规格 4.5.1：要求逆的矩阵，行列式绝对值的下限。相机的 ColorMatrix 一般在 0.1 到 2 之间。
pub const MIN_MATRIX_DETERMINANT: f64 = 1e-9;

// ---------------------------------------------------------------------------
// 规格 4.5.4 插值
// ---------------------------------------------------------------------------

/// 规格 4.5.4：在两组标定之间插值的结果。
#[derive(Clone, Debug, PartialEq)]
pub struct Interpolated {
    /// 第 1 组的权重 g。
    pub weight: f64,
    pub color_matrix: Mat3,
    pub forward_matrix: Option<Mat3>,
    pub camera_calibration: Mat3,
}

/// 规格 4.5.4：第 1 组的权重。按相关色温的倒数线性插值（DNG 规范第 100 页）：T ≤ T₁ 时 g = 1，
/// T ≥ T₂ 时 g = 0，否则 g = (1/T − 1/T₂) / (1/T₁ − 1/T₂)。
pub fn calibration_weight(temperature: f64, t1: f64, t2: f64) -> f64 {
    if temperature <= t1 {
        1.0
    } else if temperature >= t2 {
        0.0
    } else {
        (1.0 / temperature - 1.0 / t2) / (1.0 / t1 - 1.0 / t2)
    }
}

fn blend(g: f64, a: &Mat3, b: &Mat3) -> Mat3 {
    if g >= 1.0 {
        *a
    } else if g <= 0.0 {
        *b
    } else {
        [0, 1, 2].map(|row| [0, 1, 2].map(|column| g * a[row][column] + (1.0 - g) * b[row][column]))
    }
}

/// 规格 4.5.4：按白点 `xy` 的色温插值出色彩矩阵、前向矩阵和相机校准（照 SDK 的
/// `FindXYZtoCamera`）。只有一组有前向矩阵时就用那一组的。
pub fn interpolate(calibrations: &[Calibration; 2], xy: [f64; 2]) -> Interpolated {
    let [first, second] = calibrations;
    let g = calibration_weight(xy_temperature(xy), first.temperature, second.temperature);
    let forward_matrix = match (&first.forward_matrix, &second.forward_matrix) {
        (Some(a), Some(b)) => Some(blend(g, a, b)),
        (Some(a), None) => Some(*a),
        (None, Some(b)) => Some(*b),
        (None, None) => None,
    };
    Interpolated {
        weight: g,
        color_matrix: blend(g, &first.color_matrix, &second.color_matrix),
        forward_matrix,
        camera_calibration: blend(g, &first.camera_calibration, &second.camera_calibration),
    }
}

// ---------------------------------------------------------------------------
// 规格 4.5.5 白点
// ---------------------------------------------------------------------------

/// XYZ → 色度 (x, y)。
pub fn xyz_to_xy(xyz: [f64; 3]) -> [f64; 2] {
    let sum = xyz[0] + xyz[1] + xyz[2];
    [xyz[0] / sum, xyz[1] / sum]
}

/// 规格 4.5.5：迭代的上限和收敛条件（照 SDK 的 `NeutralToXY`）。
pub const NEUTRAL_MAX_PASSES: usize = 30;
pub const NEUTRAL_TOLERANCE: f64 = 1e-7;

/// 规格 4.5.5：相机的中性值 → 白点 (x, y)（DNG 规范第 102 页）。从 D50 开始，按当前的 xy 插值出
/// XYZ → 相机的矩阵，xy ← 色度(矩阵⁻¹ · 中性值)，直到 |Δx| + |Δy| < 10⁻⁷；30 次还不收敛时
/// 取最后两次的平均（照 SDK）。
pub fn neutral_to_xy(calibrations: &[Calibration; 2], neutral: [f64; 3]) -> [f64; 2] {
    let mut last = xyz_to_xy(D50_PCS);
    for pass in 0..NEUTRAL_MAX_PASSES {
        let matrix = interpolate(calibrations, last).color_matrix;
        let mut next = xyz_to_xy(reference::mat_vec(&reference::mat_inv(&matrix), neutral));
        if (next[0] - last[0]).abs() + (next[1] - last[1]).abs() < NEUTRAL_TOLERANCE {
            return next;
        }
        if pass == NEUTRAL_MAX_PASSES - 1 {
            next = [(last[0] + next[0]) * 0.5, (last[1] + next[1]) * 0.5];
        }
        last = next;
    }
    last
}

/// 规格 4.5.5：白点。有 AsShotNeutral 时迭代求 xy（两个标签都有时也用它，照 SDK）；
/// 否则有 AsShotWhiteXY 就用它；两个都没有时按 D65（D-24 的补充）。
pub fn white_xy(
    camera: &CameraColor,
    calibrations: &[Calibration; 2],
) -> Result<([f64; 2], WhiteSource), CameraColorError> {
    let (xy, source) = if let Some(neutral) = camera.as_shot_neutral {
        (
            neutral_to_xy(calibrations, neutral),
            WhiteSource::AsShotNeutral,
        )
    } else if let Some(xy) = camera.as_shot_white_xy {
        (xy, WhiteSource::AsShotWhiteXy)
    } else {
        (reference::D65, WhiteSource::AssumedD65)
    };
    let [x, y] = xy;
    if !(x.is_finite() && y.is_finite() && x > 0.0 && y > 0.0 && x + y < 1.0) {
        return Err(CameraColorError::WhiteOutOfRange(xy));
    }
    Ok((xy, source))
}

// ---------------------------------------------------------------------------
// 规格 4.5.6 相机白
// ---------------------------------------------------------------------------

/// 规格 4.5.6：相机白下限（照 SDK）。
pub const CAMERA_WHITE_MIN: f64 = 0.001;

/// 规格 4.5.6：相机白 w = 色彩矩阵 · 白点的 XYZ（Y = 1）（DNG 规范第 101 页），按最大分量归一成
/// 1，各分量限制在 [0.001, 1]（照 SDK）。最大分量不是正数时报错。
pub fn camera_white(color_matrix: &Mat3, white_xy: [f64; 2]) -> Result<[f64; 3], CameraColorError> {
    let white = reference::mat_vec(color_matrix, reference::xy_to_xyz(white_xy));
    let max = white.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !(max.is_finite() && max > 0.0) {
        return Err(CameraColorError::CameraWhite(white));
    }
    Ok(white.map(|value| (value / max).clamp(CAMERA_WHITE_MIN, 1.0)))
}

// ---------------------------------------------------------------------------
// 规格 4.5.7 相机 → D50
// ---------------------------------------------------------------------------

/// 规格 4.5.7：白点 → 白点的线性 Bradford，照 SDK 的 `MapWhiteMatrix`：锥响应的负数当 0，
/// 每个通道的比例限制在 [0.1, 10]。正常的白点用不到这两条限制，结果和规格 4.2 的 `bradford`
/// 相同。
pub fn map_white(from: [f64; 3], to: [f64; 3]) -> Mat3 {
    let rho_from = reference::mat_vec(&reference::BRADFORD, from).map(|value| value.max(0.0));
    let rho_to = reference::mat_vec(&reference::BRADFORD, to).map(|value| value.max(0.0));
    let scale = [0, 1, 2].map(|k| {
        let ratio = if rho_from[k] > 0.0 {
            rho_to[k] / rho_from[k]
        } else {
            10.0
        };
        ratio.clamp(0.1, 10.0)
    });
    reference::mat_mul(
        &reference::mat_inv(&reference::BRADFORD),
        &reference::mat_mul(&diagonal(scale), &reference::BRADFORD),
    )
}

/// 规格 4.5.7：相机 → D50 连接空间的 XYZ。返回矩阵和用没用前向矩阵。
///
/// - 有前向矩阵（DNG 规范第 103 页）：CameraToPCS = FM · diag(参考中性值)⁻¹ · (AB · CC)⁻¹，
///   参考中性值 = (AB · CC)⁻¹ · w。
/// - 没有（第 102 页）：CameraToPCS = (CM · CA⁻¹)⁻¹，CA 是白点 → D50 的 Bradford；再照 SDK
///   整体缩放，使 PCStoCamera · D50 的最大分量正好是 1（D50 白让最先饱和的通道正好饱和）。
///
/// 两条路都把相机白 w 映射到 D50。D50 取 ICC 连接空间的值（规格 4.3；SDK 用 xy (0.3457, 0.3585)，
/// 差 2 × 10⁻⁴），接着乘的 M_ws⁻¹ 正好把它变成工作空间的 (1, 1, 1)。
pub fn camera_to_pcs(
    camera: &CameraColor,
    interpolated: &Interpolated,
    white_xy: [f64; 2],
    camera_white: [f64; 3],
) -> Result<(Mat3, bool), CameraColorError> {
    if let Some(forward) = &interpolated.forward_matrix {
        let analog = diagonal(camera.analog_balance.unwrap_or([1.0; 3]));
        let individual = reference::mat_mul(&analog, &interpolated.camera_calibration);
        if reference::det(&individual).abs() < MIN_MATRIX_DETERMINANT {
            return Err(CameraColorError::Singular(
                "AnalogBalance · CameraCalibration",
            ));
        }
        let individual_to_reference = reference::mat_inv(&individual);
        let reference_white = reference::mat_vec(&individual_to_reference, camera_white);
        if reference_white
            .iter()
            .any(|value| !(value.is_finite() && *value > 0.0))
        {
            return Err(CameraColorError::CameraWhite(reference_white));
        }
        let matrix = reference::mat_mul(
            forward,
            &reference::mat_mul(
                &diagonal(reference_white.map(|value| 1.0 / value)),
                &individual_to_reference,
            ),
        );
        Ok((matrix, true))
    } else {
        let pcs_to_camera = reference::mat_mul(
            &interpolated.color_matrix,
            &map_white(D50_PCS, reference::xy_to_xyz(white_xy)),
        );
        let scale = reference::mat_vec(&pcs_to_camera, D50_PCS)
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        if !(scale.is_finite() && scale > 0.0) {
            return Err(CameraColorError::Singular("PCStoCamera"));
        }
        let pcs_to_camera = pcs_to_camera.map(|row| row.map(|value| value / scale));
        if reference::det(&pcs_to_camera).abs() < MIN_MATRIX_DETERMINANT {
            return Err(CameraColorError::Singular("PCStoCamera"));
        }
        Ok((reference::mat_inv(&pcs_to_camera), false))
    }
}

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

/// 相机色彩标签不能用（规格 4.5.1）。
#[derive(Clone, Debug, PartialEq)]
pub enum CameraColorError {
    /// 没有 ColorMatrix1（DNG 规范要求必须有）。
    MissingColorMatrix1,
    /// 某个矩阵里有非有限数。
    NotFinite(String),
    /// 中性值或模拟增益不是正数。
    NotPositive(&'static str),
    /// AsShotWhiteXY 不是合法的色度坐标。
    InvalidWhiteXy([f64; 2]),
    /// IlluminantData 不合法（第几组）。
    InvalidIlluminantData(usize),
    /// 基准曝光不是有限数或者超出 ±20 档。
    BaselineExposure(f64),
    /// 要求逆的矩阵奇异。
    Singular(&'static str),
    /// 求出的白点不是合法的色度坐标。
    WhiteOutOfRange([f64; 2]),
    /// 相机白（或参考中性值）不是正数。
    CameraWhite([f64; 3]),
    /// 组成的色彩空间说明没通过检查（规格第 2 节）。
    ColorSpace(ColorSpaceError),
}

impl CameraColorError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MissingColorMatrix1 => "camera.missing_color_matrix1",
            Self::NotFinite(_) => "camera.not_finite",
            Self::NotPositive(_) => "camera.not_positive",
            Self::InvalidWhiteXy(_) => "camera.invalid_white_xy",
            Self::InvalidIlluminantData(_) => "camera.invalid_illuminant_data",
            Self::BaselineExposure(_) => "camera.baseline_exposure",
            Self::Singular(_) => "camera.singular_matrix",
            Self::WhiteOutOfRange(_) => "camera.white_out_of_range",
            Self::CameraWhite(_) => "camera.invalid_camera_white",
            Self::ColorSpace(error) => error.code(),
        }
    }
}

impl fmt::Display for CameraColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingColorMatrix1 => write!(f, "DNG 里没有 ColorMatrix1"),
            Self::NotFinite(name) => write!(f, "DNG 的 {name} 里有非有限数"),
            Self::NotPositive(name) => write!(f, "DNG 的 {name} 不全是正数"),
            Self::InvalidWhiteXy([x, y]) => {
                write!(f, "DNG 的 AsShotWhiteXY ({x}, {y}) 不是合法的色度坐标")
            }
            Self::InvalidIlluminantData(index) => {
                write!(f, "DNG 的 IlluminantData{index} 不合法")
            }
            Self::BaselineExposure(value) => write!(
                f,
                "DNG 的基准曝光 {value} 档超出范围（±{MAX_BASELINE_EXPOSURE}）"
            ),
            Self::Singular(what) => write!(f, "DNG 的色彩矩阵 {what} 不可逆"),
            Self::WhiteOutOfRange([x, y]) => {
                write!(f, "由 DNG 求出的白点 ({x}, {y}) 不是合法的色度坐标")
            }
            Self::CameraWhite(white) => write!(f, "由 DNG 求出的相机白 {white:?} 不是正数"),
            Self::ColorSpace(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for CameraColorError {}

// 合成相机（`tests::synthetic_camera`）输入转换的逐级对比和金样图也用。
#[cfg(test)]
pub(crate) mod tests;
