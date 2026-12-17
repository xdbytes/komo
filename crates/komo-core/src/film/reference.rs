//! 胶片环节的 f64 CPU 参考实现：逐像素的 L1–L5（`docs/specs/film-model.md`）。
//!
//! 这是规格的可执行版本，GPU 版本的对错以它为准。查找表是模型的一部分（D-22）：这里用
//! [`FilmModel`] 里 f64 的表，插值方法和 GPU 一样。函数名和规格的小节对应。

use super::bw::{self, BwFilter, DEFAULT_BW_GRADE};
use super::curve::{ToneCurve, ToneCurveLut};
use super::frame::Frame;
use super::jh::{self, ALPHA0, SIZE};
use super::model::{
    DYE_CURVE_POINTS, DyeCurve, FilmModel, GRANULARITY_POINTS, GranularityCurve, Lut3, MIDDLE_GRAY,
    NeutralCompCurve, PrintOutput,
};
use super::spatial;
use super::stock::StockKind;
use crate::input_transform::camera::{isotherm_normal, planck_at, uv_to_xy, xy_mired, xy_to_uv};
use crate::input_transform::reference::{
    D65, Mat3, REC2020_PRIMARIES, bradford, mat_inv, mat_mul, mat_vec, rgb_to_xyz, xy_to_xyz,
};
use crate::pipeline::Size;

/// 负片曝光、印放曝光的有效范围（档，第 1.5、13.2 节）。
pub const EXPOSURE_LIMIT: f64 = 20.0;
/// 印放滤色的有效范围（CC，第 13.2 节）。
pub const FILTER_LIMIT: f64 = 200.0;
/// 颗粒强度倍率的有效上限（第 19.4 节，D-35；D-43 前光晕、DIR 也用它）。
pub const EFFECT_LIMIT: f64 = 5.0;
/// 色温、色调的有效范围（第 27.1 节，D-43）：界面 ±100，参数文件或预设可以到 ±200。
pub const WB_LIMIT: f64 = 200.0;
/// 光晕的有效上限（0–100 刻度，第 19.2 节，D-43）。
pub const HALATION_LIMIT: f64 = 100.0;
/// 光晕的默认值（第 19.2 节，D-43）。
pub const DEFAULT_HALATION: f64 = 25.0;
/// 反差、高光、阴影、色彩的有效范围（第 27.2、27.3 节，D-43）。
pub const TONE_LIMIT: f64 = 100.0;
/// 色彩深度的有效上限（第 27.3 节，D-43）。
pub const COLOR_DEPTH_LIMIT: f64 = 100.0;
/// 三层有效曝光的下限：黑（E = 0）的 lg 按它取（第 4.4 节）。
pub const MIN_EXPOSURE: f64 = 1e-10;
/// 规格 23.2：彩色负片底片直扫的 33³ 去串色表查表 `c → u(c)`。
pub fn direct_neg_unmix(model: &FilmModel, c: [f64; 3]) -> [f64; 3] {
    let dns = model
        .direct_neg_scan()
        .expect("底片直扫去串色查表需要 DirectNegScan 模型");
    tetrahedral(&dns.unmix, c)
}

/// 编辑状态里胶片环节读的参数（第 1.2、19、27 节）。
#[derive(Clone, Debug, PartialEq)]
pub struct FilmParams {
    /// 负片曝光，档（`[film] exposure`）。
    pub exposure: f64,
    /// 色温（`[film] temperature`，第 27.1 节）。
    pub temperature: f64,
    /// 色调（`[film] tint`，第 27.1 节）。
    pub tint: f64,
    /// 片基反射光晕，0–100（`[film] halation`，默认 [`DEFAULT_HALATION`]，第 19.2 节）。
    pub halation: f64,
    /// 物理颗粒强度倍率（`[film] grain`，默认 1.0）。
    pub grain: f64,
    /// 画幅（`[film] frame`，默认 135，第 19.1 节）。
    pub frame: Frame,
    /// 印放曝光，档（`[print] exposure`）。
    pub print_exposure: f64,
    /// 印放滤色，CC：青、品、黄（`[print] cyan、magenta、yellow`）。
    pub filters: [f64; 3],
    /// 黑白负片的镜头滤镜（`[film] bw_filter`，第 22.2 节）。
    pub bw_filter: BwFilter,
    /// 黑白相纸的反差号数（`[print] bw_grade`，第 22.7 节）。
    pub bw_grade: f64,
    /// 反差（`[tone] contrast`，第 27.2 节）。
    pub contrast: f64,
    /// 高光（`[tone] highlights`，第 27.2 节）。
    pub highlights: f64,
    /// 阴影（`[tone] shadows`，第 27.2 节）。
    pub shadows: f64,
    /// 色彩（`[tone] saturation`，第 27.3 节）。
    pub saturation: f64,
    /// 色彩深度（`[tone] color_depth`，第 27.3 节）。
    pub color_depth: f64,
    /// 四通道色调曲线（`[curve]`，第 27.4 节）。
    pub curve: ToneCurve,
    /// 无 DIR 对照：正式链路恒按标称 1.0 运行 DIR（第 19.3、24.2 节，D-43），这个开关只给开发工具
    /// （`komo-digitize` 的 MTF、颗粒度检查）和引擎测试用，编辑状态里没有它。
    #[doc(hidden)]
    pub no_dir: bool,
}

impl Default for FilmParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            halation: DEFAULT_HALATION,
            grain: 1.0,
            frame: Frame::F135,
            print_exposure: 0.0,
            filters: [0.0; 3],
            bw_filter: BwFilter::None,
            bw_grade: DEFAULT_BW_GRADE,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            saturation: 0.0,
            color_depth: 0.0,
            curve: ToneCurve::default(),
            no_dir: false,
        }
    }
}

impl FilmParams {
    /// 关闭光晕、DIR 与颗粒（仅保留逐像素曲线，用于隔离检验；DIR 用无 DIR 对照的开关关）。
    pub fn pixel_only() -> Self {
        Self {
            halation: 0.0,
            grain: 0.0,
            no_dir: true,
            ..Self::default()
        }
    }

    /// DIR 强度 $s_{\text{dir}}$：正式链路恒为 1（第 19.3 节，D-43），无 DIR 对照时为 0。
    pub fn dir_strength(&self) -> f64 {
        if self.no_dir { 0.0 } else { 1.0 }
    }
}

/// 一个像素在每一级的中间结果，逐级对比测试用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    /// L1：负片三层 lg H。
    pub log_h: [f64; 3],
    /// L2：负片染料量 c。
    pub c: [f64; 3],
    /// L3：相纸三层 lg H′（含平衡、印放曝光、滤色）。
    pub log_h_print: [f64; 3],
    /// L4：相纸染料量 p。
    pub p: [f64; 3],
    /// L5：XYZ（D65 下，片基白的 Y = 1）。
    pub xyz: [f64; 3],
    /// L5：输出的工作空间线性 RGB（片基白 = 1）。
    pub rgb: [f64; 3],
}

// ---------------------------------------------------------------------------
// 第 27.1 节 入片前相对白平衡（色温、色调）
// ---------------------------------------------------------------------------

/// 色温每单位走多少倒色温（mired，第 27.1 节第 3 步）：±100 是 ±125 mired。
pub const WB_MIRED_PER_UNIT: f64 = 1.25;
/// 色温暖端白点的倒色温上限（mired，第 27.1 节第 3 步）。
pub const WB_MAX_MIRED: f64 = 580.0;
/// 色调每单位在等温线法向上走多少 Δuv（第 27.1 节第 4 步）：±100 是 ±0.030。
pub const WB_TINT_DUV_PER_UNIT: f64 = 0.0003;
/// 色调的 Δuv 上限（第 27.1 节第 4 步）。
pub const WB_MAX_TINT_DUV: f64 = 0.05;

/// 规格 27.1：色温 `temperature`、色调 `tint` 的相对白平衡矩阵 $M_{\text{WB}}$（工作空间线性 Rec.2020，
/// 作用在 L1 之前的场景颜色上）。两侧互逆、都走普朗克轨迹的暖端并锚定 D65，中性灰的亮度 Y 不变。
pub fn white_balance_matrix(temperature: f64, tint: f64) -> Mat3 {
    // 第 2 步：D65 的 uv、倒色温、普朗克点、等温线法向和离轨迹的 Δuv。
    let uv_d65 = xy_to_uv(D65);
    let m_d65 = xy_mired(D65);
    let (p_d65, t_d65) = planck_at(m_d65);
    let n_d65 = isotherm_normal(t_d65);
    let duv_d65 = (uv_d65[0] - p_d65[0]) * n_d65[0] + (uv_d65[1] - p_d65[1]) * n_d65[1];
    // 第 3 步：色温的暖端白点（两侧共用），平移到 D65 上：temperature = 0 时正好是 D65。
    let m_w = (m_d65 + WB_MIRED_PER_UNIT * temperature.abs()).min(WB_MAX_MIRED);
    let (p_w, t_w) = planck_at(m_w);
    let n_w = isotherm_normal(t_w);
    let w: [f64; 2] = std::array::from_fn(|k| {
        uv_d65[k] + ((p_w[k] + duv_d65 * n_w[k]) - (p_d65[k] + duv_d65 * n_d65[k]))
    });
    // 第 4 步：色调的白点（D65 沿等温线法向挪开，正为偏绿的源，适应到 D65 后画面偏品）。
    let shift = (WB_TINT_DUV_PER_UNIT * tint).clamp(-WB_MAX_TINT_DUV, WB_MAX_TINT_DUV);
    let c: [f64; 2] = std::array::from_fn(|k| uv_d65[k] + shift * n_d65[k]);
    // 第 5 步：Bradford（锥空间里是对角阵，两项可交换），换到工作空间，按中性灰的亮度归一。
    let xyz = |uv: [f64; 2]| xy_to_xyz(uv_to_xy(uv));
    let (xyz_d65, xyz_w, xyz_c) = (xyz(uv_d65), xyz(w), xyz(c));
    let m_temp = if temperature >= 0.0 {
        bradford(xyz_d65, xyz_w)
    } else {
        bradford(xyz_w, xyz_d65)
    };
    let m_tint = bradford(xyz_c, xyz_d65);
    let rec2020 = rgb_to_xyz(REC2020_PRIMARIES, D65);
    let m0 = mat_mul(
        &mat_inv(&rec2020),
        &mat_mul(&m_temp, &mat_mul(&m_tint, &rec2020)),
    );
    let y = luminance(mat_vec(&m0, [1.0; 3]));
    m0.map(|row| row.map(|v| v / y))
}

/// 规格 27.1：这次渲染要不要做白平衡；要的话给出 $M_{\text{WB}}$。黑白负片、色温色调都是 0 时不做
/// （$M_{\text{WB}} = I$，逐位恒等）。
pub fn white_balance(model: &FilmModel, params: &FilmParams) -> Option<Mat3> {
    (!model.mono && (params.temperature != 0.0 || params.tint != 0.0))
        .then(|| white_balance_matrix(params.temperature, params.tint))
}

/// 规格 27.1：L1 之前的 $x \leftarrow M_{\text{WB}}\,x$（`None` 时原样返回）。
pub fn apply_white_balance(wb: Option<&Mat3>, x: [f64; 3]) -> [f64; 3] {
    match wb {
        Some(m) => mat_vec(m, x),
        None => x,
    }
}

// ---------------------------------------------------------------------------
// 第 4 节 L1 负片曝光
// ---------------------------------------------------------------------------

/// 规格 4.1 第 2 条的亮度：Y = 0.2627 R + 0.6780 G + 0.0593 B（同输入转换规格第 3.4、4.1 节）。
pub fn luminance(x: [f64; 3]) -> f64 {
    crate::input_transform::reference::luminance(x)
}

/// 规格 4.1 第 2 条：色域外的颜色沿着到同亮度中灰的直线往里收，收到所有分量 ≥ 0 为止：
/// x′ = Y·(1, 1, 1) + t·(x − Y·(1, 1, 1))，t ∈ [0, 1] 取最大的。Y ≤ 0 的当成全黑（`None`）。
pub fn gamut_map(x: [f64; 3]) -> Option<[f64; 3]> {
    let y = luminance(x);
    if y.is_nan() || y <= 0.0 {
        return None;
    }
    let mut t: f64 = 1.0;
    for value in x {
        if value < 0.0 {
            t = t.min(y / (y - value));
        }
    }
    Some(x.map(|value| (y + t * (value - y)).max(0.0)))
}

/// 规格 4.1 第 1 条（论文算法 2）：x = s · x̂，x̂ 的最大分量是 α₀；分表 i 是最大分量，
/// (u, v) 是第 (i+1) mod 3、(i+2) mod 3 个分量除以最大分量。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Normalized {
    pub scale: f64,
    pub table: usize,
    pub u: f64,
    pub v: f64,
}

/// 规格 4.1：色域内的颜色 `x`（分量都 ≥ 0）的 (s, i, u, v)；最大分量是 0 时 `None`（全黑）。
/// 最大分量有几个相等时取靠前的那个（接缝上两个分表的节点相同，取哪个都一样）。
pub fn normalize(x: [f64; 3]) -> Option<Normalized> {
    let mut table = 0;
    for k in 1..3 {
        if x[k] > x[table] {
            table = k;
        }
    }
    let max = x[table];
    if max.is_nan() || max <= 0.0 {
        return None;
    }
    Some(Normalized {
        scale: max / ALPHA0,
        table,
        u: x[(table + 1) % 3] / max,
        v: x[(table + 2) % 3] / max,
    })
}

/// 规格 4.1、24.3：4 通道曝光表的双线性插值（`[R, G, B, CL]`，无第 4 捐助层时 `[3] = 0.0`）。
pub fn exposure_lookup4(table: &[[f64; 4]], n: Normalized) -> [f64; 4] {
    let last = (SIZE - 1) as f64;
    let (ga, gb) = ((n.u * last).clamp(0.0, last), (n.v * last).clamp(0.0, last));
    let (a, b) = (
        (ga.floor() as usize).min(SIZE - 2),
        (gb.floor() as usize).min(SIZE - 2),
    );
    let (fa, fb) = (ga - a as f64, gb - b as f64);
    let at = |a: usize, b: usize| table[jh::node_index(n.table, a, b)];
    let (n00, n10, n01, n11) = (at(a, b), at(a + 1, b), at(a, b + 1), at(a + 1, b + 1));
    std::array::from_fn(|k| {
        (n00[k] * (1.0 - fa) + n10[k] * fa) * (1.0 - fb) + (n01[k] * (1.0 - fa) + n11[k] * fa) * fb
    })
}

/// 规格 4.1：曝光表的双线性插值 bilerp(T_k, i, u, v)（返回主三层 `[R, G, B]`）。
pub fn exposure_lookup(table: &[[f64; 4]], n: Normalized) -> [f64; 3] {
    let t = exposure_lookup4(table, n);
    [t[0], t[1], t[2]]
}

/// 规格 4.4、22.2、24.3：负片主三层与第 4 青感捐助层的线性有效曝光 `[E_R, E_G, E_B, E_CL]`
/// （无第 4 层时 `E_CL = 0.0`）。
pub fn linear_exposure_with_donor(
    model: &FilmModel,
    exposure: f64,
    filter: BwFilter,
    x: [f64; 3],
) -> [f64; 4] {
    match gamut_map(x).and_then(normalize) {
        Some(n) => {
            let t = exposure_lookup4(model.exposure_for(filter), n);
            let gain = exposure.exp2() * n.scale;
            t.map(|t| gain * t)
        }
        None => [0.0; 4],
    }
}

/// 规格 4.1、4.4、19.2：负片三层的线性有效曝光 `E_k = 2^ev · s · bilerp(T_k)`（≥ 0，取对数之前）。
/// 黑白负片按不加滤镜算，要滤镜用 [`linear_exposure_filtered`]。
pub fn linear_exposure(model: &FilmModel, exposure: f64, x: [f64; 3]) -> [f64; 3] {
    linear_exposure_filtered(model, exposure, BwFilter::None, x)
}

/// 规格 4.4、22.2：同 [`linear_exposure`]，黑白负片用 `filter` 那张曝光表（彩色胶片不看 `filter`）。
pub fn linear_exposure_filtered(
    model: &FilmModel,
    exposure: f64,
    filter: BwFilter,
    x: [f64; 3],
) -> [f64; 3] {
    let e = linear_exposure_with_donor(model, exposure, filter, x);
    [e[0], e[1], e[2]]
}

/// 规格 4.4、24.3：负片主三层与第 4 青感捐助层的 lg H（无第 4 层时第 4 分量返回 `0.0`）。
pub fn negative_exposure_with_donor(
    model: &FilmModel,
    exposure: f64,
    filter: BwFilter,
    x: [f64; 3],
) -> [f64; 4] {
    // 第 21.1 节：反转片三层各一个锚点；负片、黑白三层相同。第 4 青感层（只有负片）用公共的 lgH_ref。
    let offsets = model.log_h_offsets();
    let e = linear_exposure_with_donor(model, exposure, filter, x);
    let cl = if model.has_donor {
        e[3].max(MIN_EXPOSURE).log10() + (model.log_h_ref - MIDDLE_GRAY.log10())
    } else {
        0.0
    };
    [
        e[0].max(MIN_EXPOSURE).log10() + offsets[0],
        e[1].max(MIN_EXPOSURE).log10() + offsets[1],
        e[2].max(MIN_EXPOSURE).log10() + offsets[2],
        cl,
    ]
}

/// 规格 4.1、4.4、21.1：负片三层的 lg H。E_k = 2^ev · s · bilerp(T_k)，lgH_k = lg E_k + lgH_ref + δ_k − lg 0.18
/// （δ_k 只有反转片不为 0，见 [`FilmModel::log_h_offsets`]）；E_k 不小于 [`MIN_EXPOSURE`]。
pub fn negative_exposure(model: &FilmModel, exposure: f64, x: [f64; 3]) -> [f64; 3] {
    negative_exposure_filtered(model, exposure, BwFilter::None, x)
}

/// 规格 4.4、22.2：同 [`negative_exposure`]，黑白负片用 `filter` 那张曝光表。
pub fn negative_exposure_filtered(
    model: &FilmModel,
    exposure: f64,
    filter: BwFilter,
    x: [f64; 3],
) -> [f64; 3] {
    let lh = negative_exposure_with_donor(model, exposure, filter, x);
    [lh[0], lh[1], lh[2]]
}

// ---------------------------------------------------------------------------
// 第 11 节 L2、第 14 节 L4、第 19.3–19.4 节：查染料量、DIR、颗粒度曲线
// ---------------------------------------------------------------------------

/// 规格 11.2：每层按自己的 lg H 线性插值，范围外取端点值；第 j 层取曲线的第 j 个分量。
pub fn curve_lookup(curve: &DyeCurve, log_h: [f64; 3]) -> [f64; 3] {
    let last = (DYE_CURVE_POINTS - 1) as f64;
    let [x0, x1] = curve.range;
    std::array::from_fn(|j| {
        let g = ((log_h[j] - x0) / (x1 - x0) * last).clamp(0.0, last);
        let i = (g.floor() as usize).min(DYE_CURVE_POINTS - 2);
        let f = g - i as f64;
        curve.values[i][j] * (1.0 - f) + curve.values[i + 1][j] * f
    })
}

/// 规格 11.2：查单通道染料量曲线 `C_gray,channel(x)`。
#[inline]
pub fn curve_lookup_channel(curve: &DyeCurve, channel: usize, x: f64) -> f64 {
    let last = (DYE_CURVE_POINTS - 1) as f64;
    let [x0, x1] = curve.range;
    let g = ((x - x0) / (x1 - x0) * last).clamp(0.0, last);
    let i = (g.floor() as usize).min(DYE_CURVE_POINTS - 2);
    let f = g - i as f64;
    curve.values[i][channel] * (1.0 - f) + curve.values[i + 1][channel] * f
}

/// 规格 24.2：查前向中性补偿表 `N_j(log_h[j])`（与 `negative_curve` 同 4096 点等间隔网格）。
pub fn neutral_comp_lookup(curve: &NeutralCompCurve, log_h: [f64; 3]) -> [f64; 3] {
    let last = (DYE_CURVE_POINTS - 1) as f64;
    let [x0, x1] = curve.range;
    std::array::from_fn(|j| {
        let g = ((log_h[j] - x0) / (x1 - x0) * last).clamp(0.0, last);
        let i = (g.floor() as usize).min(DYE_CURVE_POINTS - 2);
        let f = g - i as f64;
        curve.values[i][j] * (1.0 - f) + curve.values[i + 1][j] * f
    })
}

/// 规格 24.2、24.3：由初始染料量 `c0` 与可选第 4 层曝光 `log_h_cl` 计算 DIR 释放场 `(r_local, r_cl)`，
/// 释放量即归一化显影度 `r = a`。
#[inline]
pub fn compute_dir_release(
    model: &FilmModel,
    c0: [f64; 3],
    log_h_cl: Option<f64>,
) -> ([f64; 3], f64) {
    let is_rev = model.kind == StockKind::Reversal;
    let r = std::array::from_fn(|j| {
        let frac = (c0[j] / model.c_max[j]).clamp(0.0, 1.0);
        if is_rev { 1.0 - frac } else { frac }
    });
    let r_cl = match (model.spatial.donor, log_h_cl) {
        (Some(_), Some(x_cl)) => {
            let cg = curve_lookup_channel(&model.negative_curve, 1, x_cl);
            (cg / model.c_max[1]).clamp(0.0, 1.0)
        }
        _ => 0.0,
    };
    (r, r_cl)
}

/// 规格 19.4：查颗粒度曲线（按染料量 `c[k]` 线性插值，得染料量的 `sigma_aperture`）。
pub fn granularity_lookup(curve: &GranularityCurve, c: [f64; 3]) -> [f64; 3] {
    let last = (GRANULARITY_POINTS - 1) as f64;
    std::array::from_fn(|k| {
        let g = (c[k] / curve.max_density[k] * last).clamp(0.0, last);
        let i = (g.floor() as usize).min(GRANULARITY_POINTS - 2);
        let f = g - i as f64;
        curve.values[i][k] * (1.0 - f) + curve.values[i + 1][k] * f
    })
}

/// 规格 24.2、24.3：大面积均匀色块的冲洗（含 DIR 层间抑制与可选第 4 青感捐助层，不含随机颗粒），
/// DIR 恒按标称 1.0（D-43）。空间卷积为恒等（`r_bar = r`）；任意大面积中性灰阶下前向中性补偿严格归零。
pub fn develop_uniform_patch_with_donor(
    model: &FilmModel,
    log_h: [f64; 3],
    log_h_cl: Option<f64>,
) -> [f64; 3] {
    develop_uniform_patch_dir(model, 1.0, log_h, log_h_cl)
}

/// 同 [`develop_uniform_patch_with_donor`]，DIR 强度是 `dir_strength`（规格第 24.2 节的 $s_{\text{dir}}$）。
/// 正式链路恒为 1（D-43），其他值只给开发工具和测试做对照。
#[doc(hidden)]
pub fn develop_uniform_patch_dir(
    model: &FilmModel,
    dir_strength: f64,
    log_h: [f64; 3],
    log_h_cl: Option<f64>,
) -> [f64; 3] {
    let c0 = curve_lookup(&model.negative_curve, log_h);
    if dir_strength <= 0.0 {
        return c0;
    }
    let (r, r_cl) = compute_dir_release(model, c0, log_h_cl);
    let n_comp = neutral_comp_lookup(&model.neutral_comp, log_h);
    let a = &model.spatial.dir_matrix;
    let b = model.spatial.donor.map_or([0.0; 3], |d| d.weights);
    let log_h_eff: [f64; 3] = std::array::from_fn(|j| {
        let inhib = a[j][0] * r[0] + a[j][1] * r[1] + a[j][2] * r[2] + b[j] * r_cl;
        log_h[j] - dir_strength * (inhib - n_comp[j])
    });
    curve_lookup(&model.negative_curve, log_h_eff)
}

/// 规格 24.2：大面积均匀色块的冲洗（未显式传入第 4 层曝光时，若胶片启用第 4 层则按绿层曝光 `log_h[1]`
/// 对齐，确保中性灰与三通道测试严格不变；彩色色样校验请调用 [`develop_uniform_patch_with_donor`]）。
pub fn develop_uniform_patch(model: &FilmModel, log_h: [f64; 3]) -> [f64; 3] {
    let cl = model.has_donor.then_some(log_h[1]);
    develop_uniform_patch_with_donor(model, log_h, cl)
}

// ---------------------------------------------------------------------------
// 第 13 节 L3 印放
// ---------------------------------------------------------------------------

/// 第 1.4 节：三维表的四面体插值。坐标换成节点单位并夹在表的范围里，取所在的格子；按小数部分
/// (f₀, f₁, f₂) 的大小顺序走格子的对角线（(0,0,0) → (1,1,1)），沿途三个顶点加上两端共四个顶点：
/// 值 = (1 − f_a) · v₀ + (f_a − f_b) · v_a + (f_b − f_c) · v_ab + f_c · v₁，f_a ≥ f_b ≥ f_c。
pub fn tetrahedral(lut: &Lut3, x: [f64; 3]) -> [f64; 3] {
    let last = (lut.size - 1) as f64;
    let mut base = [0usize; 3];
    let mut fraction = [0.0; 3];
    for axis in 0..3 {
        let [lo, hi] = lut.range[axis];
        let g = ((x[axis] - lo) / (hi - lo) * last).clamp(0.0, last);
        base[axis] = (g.floor() as usize).min(lut.size - 2);
        fraction[axis] = g - base[axis] as f64;
    }
    // 小数部分从大到小的轴序；相等时按轴号（相等时几种走法的值一样）。
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| fraction[b].total_cmp(&fraction[a]));
    let node = |offset: [usize; 3]| {
        lut.nodes[lut.index(
            base[0] + offset[0],
            base[1] + offset[1],
            base[2] + offset[2],
        )]
    };
    let mut offset = [0usize; 3];
    let mut weights = [0.0; 4];
    let mut corners = [[0.0; 3]; 4];
    corners[0] = node(offset);
    let f = [fraction[order[0]], fraction[order[1]], fraction[order[2]]];
    weights[0] = 1.0 - f[0];
    for step in 0..3 {
        offset[order[step]] = 1;
        corners[step + 1] = node(offset);
        weights[step + 1] = if step < 2 {
            f[step] - f[step + 1]
        } else {
            f[2]
        };
    }
    std::array::from_fn(|k| (0..4).map(|n| weights[n] * corners[n][k]).sum())
}

/// 规格 13.2、22.7、23.3：印放表外面加的数。
/// - 彩色光学印放：`b_k + lg 2 · E_p − F_k / 100`；
/// - 彩色负片底片直扫：`−u_mid_k − lg 2 · E_p + F_k / 100 + δ_k`；
/// - 反转片直扫无印放，返回 0；
/// - 黑白（第 22.7 节，和 GPU 参数的写法一致）：第 0 个是 `b + lg 2 · E_p`，第 1 个是反差号数
///   （夹到相纸的号数范围里），第 2 个是 0。
pub fn print_offsets(model: &FilmModel, params: &FilmParams) -> [f64; 3] {
    if let Some(bw) = model.bw() {
        let last = bw.table.grades.len() - 1;
        let grade = params
            .bw_grade
            .clamp(bw.table.grades[0], bw.table.grades[last]);
        return [
            bw.balance + 2f64.log10() * params.print_exposure,
            grade,
            0.0,
        ];
    }
    if let Some(dns) = model.direct_neg_scan() {
        return dns.offsets(params.print_exposure, params.filters);
    }
    let Some(opt) = model.optical() else {
        return [0.0; 3];
    };
    std::array::from_fn(|k| {
        opt.balance[k] + 2f64.log10() * params.print_exposure - params.filters[k] / 100.0
    })
}

/// 规格 22.7：黑白印放的中间结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BwPrinted {
    /// L3：相纸的 u = −d + b + lg 2 · E_p（中灰对齐后的相对 lg H′）。
    pub u: f64,
    /// L4：号数插值后的相纸密度（纸基以上）。
    pub density: f64,
    /// L5：反射率 10^(−D)，也是输出的 R = G = B。
    pub reflectance: f64,
}

/// 规格 22.7、25.2：黑白负片的净银密度 `d`（染料量的第 0 个分量）→ 相纸（含反射纸面质感）。
/// `offsets` 由 [`print_offsets`] 给。
pub fn bw_print(model: &FilmModel, offsets: [f64; 3], d: f64) -> BwPrinted {
    bw_print_toned(model, offsets, None, d)
}

/// 规格 22.7、25.2、27.2：同 [`bw_print`]，相纸的 u 在号数表之前加影调 `tone`（只有高光、阴影）。
pub fn bw_print_toned(
    model: &FilmModel,
    offsets: [f64; 3],
    tone: Option<&Tone>,
    d: f64,
) -> BwPrinted {
    let bw = model.bw().expect("黑白印放要黑白模型");
    let (k, t) = bw::grade_taps(&bw.table.grades, offsets[1]);
    let u = -d + offsets[0];
    let u = tone.map_or(u, |tone| bw_tone(tone, u));
    let density = bw.table.density(k, t, u);
    let (scale, offset) = bw.table.reflectance_affine(bw.surface);
    let reflectance = (scale * 10f64.powf(-density) + offset).max(0.0);
    BwPrinted {
        u,
        density,
        reflectance,
    }
}

/// 规格 13.1、13.2：lgH′_k = lgH′⁰_k(c) + 偏移；反转片直扫无印放，返回 0。
pub fn print_exposure(model: &FilmModel, offsets: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    if model.bw().is_some() {
        return [bw_print(model, offsets, c[0]).u; 3];
    }
    let Some(opt) = model.optical() else {
        return [0.0; 3];
    };
    let printed = tetrahedral(&opt.print, c);
    std::array::from_fn(|k| printed[k] + offsets[k])
}

// ---------------------------------------------------------------------------
// 第 27.2 节 统一对数影调：反差、高光、阴影
// ---------------------------------------------------------------------------

/// 反差每单位（−1…+1）的档数：γ_p = 2^(0.65 c)（第 27.2 节第 1 步）。
pub const TONE_CONTRAST_STOPS: f64 = 0.65;
/// 高光、阴影每单位的档数：α = 2^(±1.25 h) − 1（第 27.2 节第 1 步）。
pub const TONE_SLOPE_STOPS: f64 = 1.25;
/// 路径 ①②④ 的膝部尺度 s₀（lg H′、净密度，第 27.2 节）。
pub const TONE_KNEE: f64 = 0.15;
/// 路径 ③（反转片）的膝部尺度 s₀,rev（lg，约 1.16 档输出，第 27.2 节）。
pub const TONE_KNEE_REVERSAL: f64 = 0.35;
/// 路径 ③ 的支点：全部 7 款反转片正常曝光中灰的输出亮度（第 27.2 节）。
pub const REVERSAL_TONE_PIVOT: f64 = 0.18;
/// 路径 ③ 取对数前的下限（第 27.2 节）。
pub const REVERSAL_TONE_FLOOR: f64 = 1e-6;

/// 规格 27.2 第 1 步：由 `[tone]` 的反差、高光、阴影换算的系数（CPU 预计算，GPU 走 uniform）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// 反差倍率 γ_p ∈ [0.637, 1.569]。
    pub gamma: f64,
    /// 高光斜率增量 α_h ∈ [−0.580, +1.378]。
    pub alpha_h: f64,
    /// 阴影斜率增量 α_s ∈ [−0.580, +1.378]。
    pub alpha_s: f64,
}

impl Tone {
    /// 由 −100…+100 的界面值算系数。
    pub fn new(contrast: f64, highlights: f64, shadows: f64) -> Self {
        Self {
            gamma: (TONE_CONTRAST_STOPS * contrast / 100.0).exp2(),
            alpha_h: (TONE_SLOPE_STOPS * highlights / 100.0).exp2() - 1.0,
            alpha_s: (-TONE_SLOPE_STOPS * shadows / 100.0).exp2() - 1.0,
        }
    }

    /// 这次渲染的影调：三项都是 0 时为 `None`，各路径旁路、逐位不变；黑白负片只看高光、阴影
    /// （γ_p ≡ 1，第 27 节的生效矩阵）。
    pub fn from_params(model: &FilmModel, params: &FilmParams) -> Option<Self> {
        let contrast = if model.mono { 0.0 } else { params.contrast };
        (contrast != 0.0 || params.highlights != 0.0 || params.shadows != 0.0)
            .then(|| Self::new(contrast, params.highlights, params.shadows))
    }
}

/// 规格 27.2 第 2 步：平滑膝部 φ_{s₀}(u) = u − s₀ arctan(u / s₀)（u ≥ 0，φ、φ′、φ″ 在 0 处都是 0）。
pub fn tone_knee(u: f64, s0: f64) -> f64 {
    u - s0 * (u / s0).atan()
}

/// 规格 27.2 第 3 步：δ(d) = +α_h φ(d)（d > 0）、−α_s φ(−d)（d < 0）、0（d = 0）。
pub fn tone_delta(tone: &Tone, d: f64, s0: f64) -> f64 {
    if d > 0.0 {
        tone.alpha_h * tone_knee(d, s0)
    } else if d < 0.0 {
        -tone.alpha_s * tone_knee(-d, s0)
    } else {
        0.0
    }
}

/// 规格 27.2 第 3 步：三通道影调映射（亮正暗负的相对对数量 x，中灰为 0）：x⁽¹⁾ = γ_p x，
/// d = Y(x⁽¹⁾)（亮度加权），三层加同一标量 δ(d)。
pub fn tone_shape_3(tone: &Tone, x: [f64; 3], s0: f64) -> [f64; 3] {
    let x1 = x.map(|v| tone.gamma * v);
    let delta = tone_delta(tone, luminance(x1), s0);
    x1.map(|v| v + delta)
}

/// 规格 27.2：黑白的单通道影调（γ_p ≡ 1，只有高光、阴影）。
pub fn tone_shape_1(tone: &Tone, x: f64, s0: f64) -> f64 {
    x + tone_delta(tone, x, s0)
}

/// 规格 27.2 路径 ③：反转片在线性透射光上的影调。按通道 x_k = lg(max(rgb_k, 10⁻⁶) / 0.18)，
/// x⁽¹⁾ = γ_p x，d = lg(Y(0.18 · 10^{x⁽¹⁾}) / 0.18)（反差为 0 时就是 lg(Y(rgb) / 0.18)），输出
/// 0.18 · 10^{x⁽¹⁾ + δ(d)}；原来 ≤ 0 的通道输出 0。输入的 Y ≤ 0 时原样返回。
pub fn reversal_tone(tone: &Tone, rgb: [f64; 3]) -> [f64; 3] {
    if luminance(rgb) <= 0.0 {
        return rgb;
    }
    let x1 = rgb.map(|v| tone.gamma * (v.max(REVERSAL_TONE_FLOOR) / REVERSAL_TONE_PIVOT).log10());
    let d =
        (luminance(x1.map(|v| REVERSAL_TONE_PIVOT * 10f64.powf(v))) / REVERSAL_TONE_PIVOT).log10();
    let delta = tone_delta(tone, d, TONE_KNEE_REVERSAL);
    std::array::from_fn(|k| {
        if rgb[k] > 0.0 {
            REVERSAL_TONE_PIVOT * 10f64.powf(x1[k] + delta)
        } else {
            0.0
        }
    })
}

// ---------------------------------------------------------------------------
// 第 27.3 节 L5 后的色彩：色彩、色彩深度（Oklab，Ottosson 2020）
// ---------------------------------------------------------------------------

/// 色彩为正时的倍率斜率：k_sat = 1 + 0.6 s（第 27.3 节第 3 步）。
pub const SATURATION_BOOST: f64 = 0.6;
/// 色彩深度拉满时最多压多少档：m = 2^(−0.4 d_c w)（第 27.3 节第 4 步）。
pub const COLOR_DEPTH_STOPS: f64 = 0.4;
/// 色彩深度的彩度拐点 C₀（Oklab 彩度，第 27.3 节第 4 步；阶段 2 用真照片再定）。
pub const COLOR_DEPTH_CHROMA: f64 = 0.18;

/// Ottosson (2020) 公布的 M₁（XYZ → LMS）。
const OKLAB_M1: Mat3 = [
    [0.8189330101, 0.3618667424, -0.1288597137],
    [0.0329845436, 0.9293118715, 0.0361456387],
    [0.0482003018, 0.2643662691, 0.6338517070],
];
/// Ottosson (2020) 公布的 M₂（LMS′ → Lab）。
const OKLAB_M2: Mat3 = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

/// 规格 27.3 第 1 步的四个矩阵（f64）：线性 Rec.2020 ↔ LMS（M₁ 乘 Rec.2020 → XYZ，三行各除以行和，灰映射到灰），
/// M₂ 和它的逆（a、b 两行各减去本行行和的三分之一，行和为 0）。WGSL 里是它们舍入成 f32 的常量。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OklabMatrices {
    pub rgb_to_lms: Mat3,
    pub lms_to_rgb: Mat3,
    pub m2: Mat3,
    pub m2_inv: Mat3,
}

/// 规格 27.3 第 1 步：见 [`OklabMatrices`]。
pub fn oklab_matrices() -> &'static OklabMatrices {
    static MATRICES: std::sync::OnceLock<OklabMatrices> = std::sync::OnceLock::new();
    MATRICES.get_or_init(|| {
        let raw = mat_mul(&OKLAB_M1, &rgb_to_xyz(REC2020_PRIMARIES, D65));
        let rgb_to_lms = raw.map(|row| {
            let sum: f64 = row.iter().sum();
            row.map(|v| v / sum)
        });
        let mut m2 = OKLAB_M2;
        for row in &mut m2[1..] {
            let third = row.iter().sum::<f64>() / 3.0;
            *row = row.map(|v| v - third);
        }
        OklabMatrices {
            rgb_to_lms,
            lms_to_rgb: mat_inv(&rgb_to_lms),
            m2,
            m2_inv: mat_inv(&m2),
        }
    })
}

/// 规格 27.3 第 2 步：带符号的立方根，v = 0 时返回 0。
pub fn signed_cbrt(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v.signum() * v.abs().cbrt()
    }
}

/// 规格 27.3：色彩、色彩深度的系数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorAdjust {
    /// 彩度倍率 k_sat ∈ [0, 1.6]。
    pub saturation: f64,
    /// 色彩深度 d_c ∈ [0, 1]。
    pub depth: f64,
}

impl ColorAdjust {
    /// 由 −100…+100 的色彩、0…100 的色彩深度算系数。
    pub fn new(saturation: f64, color_depth: f64) -> Self {
        let s = saturation / 100.0;
        Self {
            saturation: if s <= 0.0 {
                1.0 + s
            } else {
                1.0 + SATURATION_BOOST * s
            },
            depth: color_depth / 100.0,
        }
    }

    /// 这次渲染的色彩调节：两项都是 0、黑白负片时为 `None`（旁路、逐位不变）。
    pub fn from_params(model: &FilmModel, params: &FilmParams) -> Option<Self> {
        (!model.mono && (params.saturation != 0.0 || params.color_depth != 0.0))
            .then(|| Self::new(params.saturation, params.color_depth))
    }
}

/// 规格 27.3：在 Oklab 里调色彩与色彩深度，输入输出都是工作空间线性 RGB。
pub fn oklab_color_adjust(adjust: &ColorAdjust, rgb: [f64; 3]) -> [f64; 3] {
    let m = oklab_matrices();
    let lms = mat_vec(&m.rgb_to_lms, rgb).map(signed_cbrt);
    let [l, a, b] = mat_vec(&m.m2, lms);
    let (a, b) = (adjust.saturation * a, adjust.saturation * b);
    let chroma = (a * a + b * b).sqrt();
    let c3 = chroma * chroma * chroma;
    let weight = c3 / (c3 + COLOR_DEPTH_CHROMA.powi(3));
    let scale = (-COLOR_DEPTH_STOPS * adjust.depth * weight).exp2();
    let lms = mat_vec(&m.m2_inv, [scale * l, scale * a, scale * b]).map(|v| v * v * v);
    mat_vec(&m.lms_to_rgb, lms)
}

/// 印放环节的第 27.2、27.3、27.4 节三项调节（`None` 是旁路）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrintAdjust {
    pub tone: Option<Tone>,
    pub color: Option<ColorAdjust>,
    pub curve: Option<ToneCurveLut>,
}

impl PrintAdjust {
    pub fn from_params(model: &FilmModel, params: &FilmParams) -> Self {
        Self {
            tone: Tone::from_params(model, params),
            color: ColorAdjust::from_params(model, params),
            curve: params
                .curve
                .is_active_for(model.mono)
                .then(|| ToneCurveLut::build(&params.curve, model.mono)),
        }
    }

    fn finish_rgb(&self, rgb: [f64; 3]) -> [f64; 3] {
        let rgb = match &self.color {
            Some(c) => oklab_color_adjust(c, rgb),
            None => rgb,
        };
        match &self.curve {
            Some(lut) => lut.apply_rgb(rgb),
            None => rgb,
        }
    }

    fn finish_mono(&self, rho: f64) -> f64 {
        match &self.curve {
            Some(lut) => lut.apply_mono(rho),
            None => rho,
        }
    }
}

/// 规格 27.2 路径 ①：相纸的 lg H′ 加影调（`print_exposure` 之后、相纸冲洗之前）：x = lgH′_mid − lgH′，
/// lgH′_eff = lgH′_mid − tone_shape_3(x)。
pub fn optical_tone(tone: &Tone, mid_log_h: [f64; 3], log_h_print: [f64; 3]) -> [f64; 3] {
    let x: [f64; 3] = std::array::from_fn(|k| mid_log_h[k] - log_h_print[k]);
    let out = tone_shape_3(tone, x, TONE_KNEE);
    std::array::from_fn(|k| mid_log_h[k] - out[k])
}

/// 规格 27.2 路径 ④：黑白相纸的 u 加影调（`u = b + lg 2 · E_p − d` 之后、号数表之前）：x = −u，u_eff = −x_out。
pub fn bw_tone(tone: &Tone, u: f64) -> f64 {
    -tone_shape_1(tone, -u, TONE_KNEE)
}

// ---------------------------------------------------------------------------
// 第 15 节 L5 扫描
// ---------------------------------------------------------------------------

/// L5 的两个中间结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scanned {
    pub xyz: [f64; 3],
    pub rgb: [f64; 3],
}

/// 规格 15、25.2：查扫描表得 lg XYZ，取 10 的幂，乘 XYZ → 工作空间的矩阵，逐通道除以片基白的 RGB；
/// 对 `PrintSurface::Clean` 反射相纸（`black_rgb != [0; 3]`）再施以仿射黑点补偿 `(r − b) / (1 − b)`，
/// 使片基白保持 1.0、相纸最大密度黑点映射至 0.0（其余介质与实体纸面 `black_rgb = 0`，逐位不变）。
pub fn scan(model: &FilmModel, p: [f64; 3]) -> Scanned {
    let log_xyz = tetrahedral(&model.scan, p);
    let xyz = log_xyz.map(|v| 10f64.powf(v));
    let rgb = mat_vec(&model.xyz_to_rgb, xyz);
    Scanned {
        xyz,
        rgb: std::array::from_fn(|k| {
            let normalized = rgb[k] / model.white_rgb[k];
            let black = model.black_rgb[k];
            if black == 0.0 {
                normalized
            } else {
                (normalized - black) / (1.0 - black)
            }
        }),
    }
}

// ---------------------------------------------------------------------------
// 整个环节
// ---------------------------------------------------------------------------

/// 一个像素走完 L1–L5，记下每一级。反转片直扫跳过 L3/L4（`log_h_print = [0; 3]`，`p = c`）。
/// 第 27.2 节的影调在 `log_h_print`（光学印放、黑白）或 `rgb`（反转片、底片直扫）里，第 27.3 节的色彩在 `rgb` 里；
/// `xyz` 是扫描表给的，色彩调节之前。
pub fn trace(model: &FilmModel, params: &FilmParams, x: [f64; 3]) -> Trace {
    let wb = white_balance(model, params);
    let x = apply_white_balance(wb.as_ref(), x);
    let log_h = negative_exposure_filtered(model, params.exposure, params.bw_filter, x);
    let c = curve_lookup(&model.negative_curve, log_h);
    let adjust = PrintAdjust::from_params(model, params);
    let offsets = print_offsets(model, params);
    if model.bw().is_some() {
        let printed = bw_print_toned(model, offsets, adjust.tone.as_ref(), c[0]);
        let rho = printed.reflectance;
        let out_rho = adjust.finish_mono(rho);
        let white = mat_vec(
            &crate::input_transform::reference::mat_inv(&model.xyz_to_rgb),
            [1.0; 3],
        );
        return Trace {
            log_h,
            c,
            log_h_print: [printed.u; 3],
            p: [printed.density; 3],
            xyz: white.map(|w| w * rho),
            rgb: [out_rho; 3],
        };
    }
    if let Some(dns) = model.direct_neg_scan() {
        let u = tetrahedral(&dns.unmix, c);
        let rgb = dns.tone_map_toned(offsets, u, adjust.tone.as_ref());
        let to_xyz = crate::input_transform::reference::mat_inv(&model.xyz_to_rgb);
        return Trace {
            log_h,
            c,
            log_h_print: u,
            p: [0.0; 3],
            xyz: mat_vec(&to_xyz, rgb),
            rgb: adjust.finish_rgb(rgb),
        };
    }
    let (log_h_print, p, is_reversal) = match &model.output {
        PrintOutput::Optical(opt) => {
            let printed = print_exposure(model, offsets, c);
            let log_h_print = match &adjust.tone {
                Some(tone) => optical_tone(tone, opt.mid_log_h, printed),
                None => printed,
            };
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            (log_h_print, p, false)
        }
        PrintOutput::DirectScan => ([0.0; 3], c, true),
        PrintOutput::Bw(_) | PrintOutput::DirectNegScan(_) => {
            unreachable!("黑白与底片直扫在上面已经返回")
        }
    };
    let Scanned { xyz, rgb } = scan(model, p);
    let rgb = if is_reversal {
        match &adjust.tone {
            Some(tone) => reversal_tone(tone, rgb),
            None => rgb,
        }
    } else {
        rgb
    };
    Trace {
        log_h,
        c,
        log_h_print,
        p,
        xyz,
        rgb: adjust.finish_rgb(rgb),
    }
}

/// 负片环节 2D 整图的全部中间结果（规格第 19、24 节），用于逐级对比测试。
#[derive(Clone, Debug)]
pub struct NegativeImageTrace {
    /// N1：L1 线性有效曝光 E（取对数前，主三层）。
    pub linear_e: Vec<[f64; 3]>,
    /// N1：第 4 青感捐助层线性有效曝光 E_CL（无第 4 层为 0）。
    pub linear_e_cl: Vec<f64>,
    /// N_hal：光晕网格（≤ 512 px）的尺寸、光晕源 S（第 0 个分量，规格第 19.2 节“每帧的光晕源”）和径向扩散后的
    /// 低频图 H（第 0 个分量；另两个分量是 0，GPU 的三通道模糊同样只用 .x）。
    pub halation_size: Size,
    pub halation_source: Vec<[f64; 3]>,
    pub halation_e: Vec<[f64; 3]>,
    /// N2：乳剂散射 + 光晕混合后的三层 lg H。
    pub scattered_log_h: Vec<[f64; 3]>,
    /// N2：乳剂散射后的第 4 青感捐助层 lg H_CL（无第 4 层为 0）。
    pub scattered_log_h_cl: Vec<f64>,
    /// N2：中灰曲线初始染料量 c0。
    pub c0: Vec<[f64; 3]>,
    /// N2：局域释放场 r = a（三层）与第 4 层释放 r_CL。
    pub r_local: Vec<[f64; 3]>,
    pub r_cl: Vec<f64>,
    /// N3-H/V：DIR 化学扩散后的局部释放场 r_bar。
    pub r_bar: Vec<[f64; 3]>,
    /// N3-V：DIR 作用后的染料量 c（加颗粒前）。
    pub c_dir: Vec<[f64; 3]>,
    /// N3-V：最终负片输出染料量 c′（含物理颗粒）。
    pub c_out: Vec<[f64; 3]>,
}

/// 规格第 19、24 节：整幅图走完负片环节（L1 线性曝光含第 4 层 → 乳剂散射 + 光晕 → L2 DIR 释放 →
/// 解耦前向中性补偿 DIR → 物理颗粒），返回每一级的中间缓冲。`pixels` 就是原图（工作空间线性 RGB）：光晕输入
/// 由它按输入转换面积平均缩到 `halation_size(size)`；原图比 `size` 大时用
/// [`trace_negative_image_with_halation_input`]。
pub fn trace_negative_image(
    model: &FilmModel,
    params: &FilmParams,
    size: Size,
    pixels: &[[f64; 3]],
) -> NegativeImageTrace {
    let (hal_size, hal_pixels) = halation_input_of(size, pixels);
    trace_negative_image_with_halation_input(model, params, size, pixels, hal_size, &hal_pixels)
}

/// 把 `pixels`（`size` 那么大，工作空间线性 RGB）按输入转换面积平均缩到光晕网格 `halation_size(size)`。
pub fn halation_input_of(size: Size, pixels: &[[f64; 3]]) -> (Size, Vec<[f64; 3]>) {
    let grid = spatial::halation_size(size);
    if grid == size {
        return (grid, pixels.to_vec());
    }
    let mut out = Vec::with_capacity(grid.pixels() as usize);
    for y in 0..grid.height {
        for x in 0..grid.width {
            out.push(crate::input_transform::reference::area_average(
                pixels, size, grid, x, y,
            ));
        }
    }
    (grid, out)
}

/// 规格 19.2：每帧的光晕源 `S = ψ(E_R(x̄))`（单次 L1，含白平衡、负片曝光、黑白镜头滤镜；`E_R` 取红层，
/// 黑白取那一层）。
pub fn halation_source_map(
    model: &FilmModel,
    params: &FilmParams,
    hal_pixels: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    let wb = white_balance(model, params);
    hal_pixels
        .iter()
        .map(|&x| {
            let x = apply_white_balance(wb.as_ref(), x);
            let e_r = linear_exposure_filtered(model, params.exposure, params.bw_filter, x)[0];
            [spatial::halation_source(e_r), 0.0, 0.0]
        })
        .collect()
}

/// 规格 19.2：叠加增益 g(u)·c_ref（三层；`halation = 0` 或红层权重为 0 时全是 0）。
pub fn halation_gain(model: &FilmModel, params: &FilmParams) -> [f64; 3] {
    let sp = &model.spatial;
    let g = spatial::halation_gain(params.halation, sp.halation_weight[0]);
    spatial::halation_color(sp.halation_weight, model.mono).map(|c| g * c)
}

/// 同 [`trace_negative_image`]，光晕网格上的线性 Rec.2020 输入由调用方给（原图比渲染尺寸大时，直接从原图
/// 面积平均到 `halation_size(size)`）。
pub fn trace_negative_image_with_halation_input(
    model: &FilmModel,
    params: &FilmParams,
    size: Size,
    pixels: &[[f64; 3]],
    hal_input_size: Size,
    hal_pixels: &[[f64; 3]],
) -> NegativeImageTrace {
    assert_eq!(pixels.len() as u64, size.pixels());
    let px_um = spatial::pixel_um(size, params.frame);
    let sp = &model.spatial;

    // N1：L1 线性曝光 E（主三层 + 第 4 青感捐助层；之前先做入片前的白平衡，第 27.1 节）。
    let wb = white_balance(model, params);
    let mut linear_e = Vec::with_capacity(pixels.len());
    let mut linear_e_cl = Vec::with_capacity(pixels.len());
    for &x in pixels {
        let x = apply_white_balance(wb.as_ref(), x);
        let e4 = linear_exposure_with_donor(model, params.exposure, params.bw_filter, x);
        linear_e.push([e4[0], e4[1], e4[2]]);
        linear_e_cl.push(e4[3]);
    }

    // N_hal：大半径片基反射光晕（固定 ≤ 512 px 网格，规格第 19.2 节）：面积平均输入 → 单次 L1 → 光晕源 S → 径向扩散 H。
    let hal_size = spatial::halation_size(size);
    assert_eq!(
        hal_input_size, hal_size,
        "光晕输入的网格和 halation_size(size) 不同"
    );
    assert_eq!(
        hal_pixels.len() as u64,
        hal_size.pixels(),
        "光晕输入像素数和网格尺寸不符"
    );
    let hal_gain = halation_gain(model, params);
    let need_hal = hal_gain.iter().any(|&g| g > 0.0);
    let (halation_source, halation_e) = if need_hal {
        let source = halation_source_map(model, params, hal_pixels);
        let hal_px_um = spatial::pixel_um(hal_size, params.frame);
        let blurred = spatial::halation_blur(&source, hal_size, sp.halation_radius_um / hal_px_um);
        (source, blurred)
    } else {
        let zero = vec![[0.0; 3]; hal_size.pixels() as usize];
        (zero.clone(), zero)
    };

    // N2：短半径乳剂散射（Frieser 指数核；第 4 青感层复用绿层核）+ 光晕只加溢出 + lg H + r_local。
    let scatter_kernels: [spatial::Kernel1D; 3] =
        std::array::from_fn(|k| spatial::exp_kernel_1d(sp.scatter_um[k] / px_um));
    let need_scatter = scatter_kernels.iter().any(|k| k.radius > 0);
    let e_scat = if need_scatter {
        let tmp = spatial::convolve_h_3ch(&linear_e, size, &scatter_kernels);
        spatial::convolve_v_3ch(&tmp, size, &scatter_kernels)
    } else {
        linear_e.clone()
    };
    let e_scat_cl = if model.has_donor && scatter_kernels[1].radius > 0 {
        let tmp = spatial::convolve_h_1ch(&linear_e_cl, size, &scatter_kernels[1]);
        spatial::convolve_v_1ch(&tmp, size, &scatter_kernels[1])
    } else {
        linear_e_cl.clone()
    };

    // 第 21.1 节：三层各自的偏移（反转片三层锚点）；第 4 青感层用公共的 lgH_ref。
    let offsets = model.log_h_offsets();
    let offset = model.log_h_ref - MIDDLE_GRAY.log10();
    let w_usize = size.width as usize;
    let mut scattered_log_h = Vec::with_capacity(pixels.len());
    let mut scattered_log_h_cl = Vec::with_capacity(pixels.len());
    let mut c0 = Vec::with_capacity(pixels.len());
    let mut r_local = Vec::with_capacity(pixels.len());
    let mut r_cl = Vec::with_capacity(pixels.len());
    for y in 0..size.height {
        for x in 0..size.width {
            let idx = y as usize * w_usize + x as usize;
            let mut e = e_scat[idx];
            if need_hal {
                // 规格 19.2：E′_k = E_scat,k + g c_ref,k max(H − ψ(E_scat,R), 0)：亮点内部不加、外面整份加上、
                // 大面积均匀区不变。
                let hal = spatial::bilinear_sample_rgb(&halation_e, hal_size, size, x, y)[0];
                let overflow = (hal - spatial::halation_source(e[0])).max(0.0);
                for k in 0..3 {
                    e[k] += hal_gain[k] * overflow;
                }
            }
            let log_h: [f64; 3] =
                std::array::from_fn(|k| e[k].max(MIN_EXPOSURE).log10() + offsets[k]);
            let lh_cl = if model.has_donor {
                e_scat_cl[idx].max(MIN_EXPOSURE).log10() + offset
            } else {
                0.0
            };
            let c_init = curve_lookup(&model.negative_curve, log_h);
            let (r_init, rcl_init) =
                compute_dir_release(model, c_init, model.has_donor.then_some(lh_cl));
            scattered_log_h.push(log_h);
            scattered_log_h_cl.push(lh_cl);
            c0.push(c_init);
            r_local.push(r_init);
            r_cl.push(rcl_init);
        }
    }

    // N3：DIR 化学扩散与解耦非线性前向中性补偿（规格第 24.2、24.3 节：对角项作用于化学扩散后的 r̄_j，
    // 非对角层间项与第 4 捐助层作用于局域 r_k、r_CL，大面积均匀灰阶下误差严格为 0）。
    let s_dir = params.dir_strength();
    let (r_bar, c_dir) = if s_dir > 0.0 {
        let blur = spatial::DirBlur::new(sp.dir_sigma_um.map(|s| s / px_um));
        let bar = spatial::dir_blur(&r_local, size, &blur);
        let a = &sp.dir_matrix;
        let b = sp.donor.map_or([0.0; 3], |d| d.weights);
        let dir_out: Vec<[f64; 3]> = (0..pixels.len())
            .map(|i| {
                let lh = scattered_log_h[i];
                let rb = bar[i];
                let rl = r_local[i];
                let rcl = r_cl[i];
                let n_comp = neutral_comp_lookup(&model.neutral_comp, lh);
                let log_h_eff: [f64; 3] = std::array::from_fn(|j| {
                    let inhib = (0..3)
                        .map(|k| a[j][k] * if k == j { rb[k] } else { rl[k] })
                        .sum::<f64>()
                        + b[j] * rcl;
                    lh[j] - s_dir * (inhib - n_comp[j])
                });
                curve_lookup(&model.negative_curve, log_h_eff)
            })
            .collect();
        (bar, dir_out)
    } else {
        (r_local.clone(), c0.clone())
    };

    // N3 末步：物理颗粒（染料云和像素面积的空间相关 + 低密度 C¹ 防偏置包络，规格第 19.4 节 / P0-5）。
    let c_out = if params.grain > 0.0 {
        let g = &model.granularity;
        let kernel = spatial::grain_kernel(g.aperture_um, g.cloud_diameter_um, px_um);
        let gain = kernel.gain();
        let field = spatial::grain_field([0, 0], size, &kernel);
        c_dir
            .iter()
            .zip(&field)
            .map(|(&c, z)| {
                let sigma = granularity_lookup(g, c);
                // 黑白：三个通道都用第 0 个通道的噪声（单色颗粒，第 22.6 节）。
                let z = if model.mono { [z[0]; 3] } else { *z };
                std::array::from_fn(|k| {
                    let s = params.grain * sigma[k];
                    let sigma_px = s * gain;
                    let u = (c[k] / (3.0 * sigma_px).max(1e-12)).clamp(0.0, 1.0);
                    let env = u * u * (3.0 - 2.0 * u);
                    (c[k] + env * s * z[k]).max(0.0)
                })
            })
            .collect()
    } else {
        c_dir.clone()
    };

    NegativeImageTrace {
        linear_e,
        linear_e_cl,
        halation_size: hal_size,
        halation_source,
        halation_e,
        scattered_log_h,
        scattered_log_h_cl,
        c0,
        r_local,
        r_cl,
        r_bar,
        c_dir,
        c_out,
    }
}

/// 印放/直扫单像素（L3–L5、反转片 L5 透射扫描、黑白印放或彩色负片底片直扫）：
/// 胶片染料量 `c` → 工作空间线性 RGB。不加第 27.2、27.3 节的调节，要加用 [`print_pixel_adjusted`]。
pub fn print_pixel(model: &FilmModel, offsets: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    print_pixel_adjusted(model, offsets, &PrintAdjust::default(), c)
}

/// 同 [`print_pixel`]，加第 27.2 节的影调和第 27.3 节的色彩（`adjust` 由 [`PrintAdjust::from_params`] 给）。
pub fn print_pixel_adjusted(
    model: &FilmModel,
    offsets: [f64; 3],
    adjust: &PrintAdjust,
    c: [f64; 3],
) -> [f64; 3] {
    match &model.output {
        PrintOutput::Optical(opt) => {
            let printed = print_exposure(model, offsets, c);
            let log_h_print = match &adjust.tone {
                Some(tone) => optical_tone(tone, opt.mid_log_h, printed),
                None => printed,
            };
            let p = curve_lookup(&opt.paper_curve, log_h_print);
            adjust.finish_rgb(scan(model, p).rgb)
        }
        PrintOutput::DirectScan => {
            let rgb = scan(model, c).rgb;
            let toned = match &adjust.tone {
                Some(tone) => reversal_tone(tone, rgb),
                None => rgb,
            };
            adjust.finish_rgb(toned)
        }
        PrintOutput::Bw(_) => {
            let rho = bw_print_toned(model, offsets, adjust.tone.as_ref(), c[0]).reflectance;
            [adjust.finish_mono(rho); 3]
        }
        PrintOutput::DirectNegScan(dns) => adjust.finish_rgb(dns.tone_map_toned(
            offsets,
            tetrahedral(&dns.unmix, c),
            adjust.tone.as_ref(),
        )),
    }
}

/// 整幅图走完负片环节（含空间效果与物理颗粒）和印放环节，输出工作空间线性 RGB。
pub fn apply_image(
    model: &FilmModel,
    params: &FilmParams,
    size: Size,
    pixels: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    let (hal_size, hal_pixels) = halation_input_of(size, pixels);
    apply_image_with_halation_input(model, params, size, pixels, hal_size, &hal_pixels)
}

/// 同 [`apply_image`]，光晕输入由调用方给（见 [`trace_negative_image_with_halation_input`]）。
pub fn apply_image_with_halation_input(
    model: &FilmModel,
    params: &FilmParams,
    size: Size,
    pixels: &[[f64; 3]],
    hal_size: Size,
    hal_pixels: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    let neg =
        trace_negative_image_with_halation_input(model, params, size, pixels, hal_size, hal_pixels);
    let offsets = print_offsets(model, params);
    let adjust = PrintAdjust::from_params(model, params);
    neg.c_out
        .iter()
        .map(|&c| print_pixel_adjusted(model, offsets, &adjust, c))
        .collect()
}

// ---------------------------------------------------------------------------
// 第 20 节 确定性自动测光（M5，D-36；2026-12-08 升级为对数梯度加权测光）
// ---------------------------------------------------------------------------

/// 自动测光的有效最小亮度阈值（低于中灰约 10.8 档的纯黑/黑边像素不参与统计）。
pub const AUTO_EXPOSURE_MIN_LUMA: f64 = 1e-4;
/// 自动测光输出补偿档数的钳位上限（±4.0 档，落在界面 ±5.0 档以内）。
pub const AUTO_EXPOSURE_CLAMP: f64 = 4.0;
/// 自动测光聚合网格的长边上限（像素，等比保留画幅；兼顾分辨率无关与暗部降噪）。
pub const AUTO_EXPOSURE_GRID: u32 = 64;
/// 对数梯度噪声底座相对场景 $P_{90}$ 亮度的比例（约低于 $P_{90}$ 7.6 档，抑制极暗噪声伪梯度并保持曝光尺度不变）。
pub const AUTO_EXPOSURE_NOISE_FLOOR: f64 = 0.005;
/// 细节显著性权重的平坦基底 $\epsilon$（确保均匀灰卡/平场退化为严格均匀平均）。
pub const AUTO_EXPOSURE_DETAIL_BASE: f64 = 0.05;
/// 局部对数梯度的半饱和反差 $g_0$（档/格，抑制极端轮廓边独占权重）。
pub const AUTO_EXPOSURE_DETAIL_HALF: f64 = 0.35;
/// 柔和空间高斯先验的归一化标准差 $\sigma_s$（$[-1, 1]^2$ 坐标，三分法点保留约 91% 权重）。
pub const AUTO_EXPOSURE_SPATIAL_SIGMA: f64 = 1.1;

/// 规格第 20 节：基于工作空间线性 Rec.2020 二维图像的对数梯度加权确定性测光（D-36，2026-12-08 修订）。
///
/// 1. 逐像素算 Rec.2020 亮度 $Y = 0.2627 R + 0.6780 G + 0.0593 B$（非有限值或 $\le 0$ 按 `0` 计），
///    按面积平均聚合到长边 $\le 64$ px 的测光网格（不放大）；
/// 2. 排除 $Y_i \le 10^{-4}$ 的黑边/死黑格；无有效格时返回 `0.0`；
/// 3. 取有效格 $P_{90}$ 亮度并设噪声底座 $\delta_Y = \max(10^{-4},\; 0.005\,Y_{90})$，
///    在 $\tilde{L}_i = \log_2(Y_i + \delta_Y)$ 上按有效邻域中心差分算局部对数梯度 $g_i$；
/// 4. 综合细节显著性与柔和空间先验权重
///    $w_i = \bigl(\epsilon + \frac{g_i}{g_i + g_0}\bigr)\exp\!\bigl(-\frac{u_i^2 + v_i^2}{2\sigma_s^2}\bigr)$，
///    对有效格的 $\log_2 Y_i$ 求加权均值 $\overline{\log_2 Y}$；
/// 5. 令建议负片曝光补偿 $\Delta EV = \operatorname{clamp}(\log_2(0.18) - \overline{\log_2 Y}, -4, +4)$，
///    并按界面步长取整到 `0.01` 档。
pub fn auto_exposure(size: Size, pixels: &[[f64; 3]]) -> f64 {
    let Some(n) = (size.width as usize).checked_mul(size.height as usize) else {
        return 0.0;
    };
    if n == 0 || pixels.len() < n {
        return 0.0;
    }
    metered_ev(size, |idx| luminance(pixels[idx]))
}

/// 便捷封装：从 `rgba32float` 字节缓冲（或 f32 切片）调用 [`auto_exposure`]。
pub fn auto_exposure_rgba32f(size: Size, rgba: &[f32]) -> f64 {
    let Some(n) = (size.width as usize).checked_mul(size.height as usize) else {
        return 0.0;
    };
    let (chunks, _) = rgba.as_chunks::<4>();
    if n == 0 || chunks.len() < n {
        return 0.0;
    }
    metered_ev(size, |idx| {
        let px = chunks[idx];
        luminance([f64::from(px[0]), f64::from(px[1]), f64::from(px[2])])
    })
}

/// 等比缩放测光网格尺寸到长边不超过 [`AUTO_EXPOSURE_GRID`]（不放大）。
fn fit_metering_grid(source: Size) -> Size {
    let longest = source.width.max(source.height).max(1);
    if longest <= AUTO_EXPOSURE_GRID {
        return source;
    }
    let scale = f64::from(AUTO_EXPOSURE_GRID) / f64::from(longest);
    Size::new(
        ((f64::from(source.width) * scale).round() as u32).clamp(1, AUTO_EXPOSURE_GRID),
        ((f64::from(source.height) * scale).round() as u32).clamp(1, AUTO_EXPOSURE_GRID),
    )
}

/// 可分离精确面积平均：将二维亮度场聚合到测光网格（与 `InputTransform::area_overlap` 同构）。
fn downsample_metering_luma(
    size: Size,
    luma_at: impl Fn(usize) -> f64,
) -> (usize, usize, Vec<f64>) {
    let w = size.width as usize;
    let h = size.height as usize;
    let dst = fit_metering_grid(size);
    let nw = dst.width as usize;
    let nh = dst.height as usize;
    let clean = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };

    if nw == w && nh == h {
        let out = (0..w * h).map(|idx| clean(luma_at(idx))).collect();
        return (nw, nh, out);
    }

    let (w64, h64, nw64, nh64) = (w as u64, h as u64, nw as u64, nh as u64);
    let inv_w = 1.0 / (w as f64);
    let mut tmp = vec![0.0; h * nw];
    for x in 0..nw {
        let x64 = x as u64;
        let i0 = ((x64 * w64) / nw64) as usize;
        let i1 = (((x64 + 1) * w64 - 1) / nw64) as usize;
        let x_lo = x64 * w64;
        let x_hi = (x64 + 1) * w64;
        for r in 0..h {
            let row_off = r * w;
            let mut acc = 0.0;
            for i in i0..=i1 {
                let i64 = i as u64;
                let ov = ((i64 + 1) * nw64)
                    .min(x_hi)
                    .saturating_sub((i64 * nw64).max(x_lo));
                if ov > 0 {
                    acc += (ov as f64) * clean(luma_at(row_off + i));
                }
            }
            tmp[r * nw + x] = acc * inv_w;
        }
    }

    let inv_h = 1.0 / (h as f64);
    let mut out = vec![0.0; nh * nw];
    for y_idx in 0..nh {
        let y64 = y_idx as u64;
        let j0 = ((y64 * h64) / nh64) as usize;
        let j1 = (((y64 + 1) * h64 - 1) / nh64) as usize;
        let y_lo = y64 * h64;
        let y_hi = (y64 + 1) * h64;
        for x in 0..nw {
            let mut acc = 0.0;
            for j in j0..=j1 {
                let j64 = j as u64;
                let ov = ((j64 + 1) * nh64)
                    .min(y_hi)
                    .saturating_sub((j64 * nh64).max(y_lo));
                if ov > 0 {
                    acc += (ov as f64) * tmp[j * nw + x];
                }
            }
            out[y_idx * nw + x] = acc * inv_h;
        }
    }
    (nw, nh, out)
}

/// 已升序排列切片的线性插值分位数（`q ∈ [0, 1]`）。
fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    let pos = q * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let t = pos - lo as f64;
    sorted[lo] * (1.0 - t) + sorted[hi] * t
}

/// 第 20 节第 1–5 步：由二维亮度场算建议补偿档数（两个入口共用，保证逐位一致）。
fn metered_ev(size: Size, luma_at: impl Fn(usize) -> f64) -> f64 {
    let (w, h, y) = downsample_metering_luma(size, luma_at);
    let mut valid_y: Vec<f64> = y
        .iter()
        .copied()
        .filter(|&v| v > AUTO_EXPOSURE_MIN_LUMA)
        .collect();
    if valid_y.is_empty() {
        return 0.0;
    }
    valid_y.sort_unstable_by(f64::total_cmp);
    let p90 = quantile_sorted(&valid_y, 0.90);
    let delta_y = (AUTO_EXPOSURE_NOISE_FLOOR * p90).max(AUTO_EXPOSURE_MIN_LUMA);

    // 带相对噪声底座的对数亮度，用于计算抗暗部噪声且尺度不变的局部梯度。
    let l_grad: Vec<f64> = y
        .iter()
        .map(|&v| {
            if v > AUTO_EXPOSURE_MIN_LUMA {
                (v + delta_y).log2()
            } else {
                f64::NAN
            }
        })
        .collect();

    let inv_two_sigma2 = 1.0 / (2.0 * AUTO_EXPOSURE_SPATIAL_SIGMA * AUTO_EXPOSURE_SPATIAL_SIGMA);
    let mut w_sum = 0.0;
    let mut wl_sum = 0.0;
    for r in 0..h {
        let v_norm = ((r as f64 + 0.5) / h as f64) * 2.0 - 1.0;
        let v2 = v_norm * v_norm;
        for c in 0..w {
            let idx = r * w + c;
            let yi = y[idx];
            if yi <= AUTO_EXPOSURE_MIN_LUMA {
                continue;
            }
            let lc = l_grad[idx];
            let l_left = (c > 0 && y[idx - 1] > AUTO_EXPOSURE_MIN_LUMA).then(|| l_grad[idx - 1]);
            let l_right =
                (c + 1 < w && y[idx + 1] > AUTO_EXPOSURE_MIN_LUMA).then(|| l_grad[idx + 1]);
            let l_up = (r > 0 && y[idx - w] > AUTO_EXPOSURE_MIN_LUMA).then(|| l_grad[idx - w]);
            let l_down =
                (r + 1 < h && y[idx + w] > AUTO_EXPOSURE_MIN_LUMA).then(|| l_grad[idx + w]);

            let dx = match (l_left, l_right) {
                (Some(a), Some(b)) => 0.5 * (b - a),
                (Some(a), None) => lc - a,
                (None, Some(b)) => b - lc,
                (None, None) => 0.0,
            };
            let dy = match (l_up, l_down) {
                (Some(a), Some(b)) => 0.5 * (b - a),
                (Some(a), None) => lc - a,
                (None, Some(b)) => b - lc,
                (None, None) => 0.0,
            };
            let g = dx.hypot(dy);
            let w_detail = AUTO_EXPOSURE_DETAIL_BASE + g / (g + AUTO_EXPOSURE_DETAIL_HALF);
            let u_norm = ((c as f64 + 0.5) / w as f64) * 2.0 - 1.0;
            let w_spatial = (-(u_norm * u_norm + v2) * inv_two_sigma2).exp();
            let wt = w_detail * w_spatial;
            w_sum += wt;
            wl_sum += wt * yi.log2();
        }
    }
    if w_sum <= 0.0 {
        return 0.0;
    }
    let mean_log2 = wl_sum / w_sum;
    let raw = (MIDDLE_GRAY.log2() - mean_log2).clamp(-AUTO_EXPOSURE_CLAMP, AUTO_EXPOSURE_CLAMP);
    let rounded = (raw * 100.0).round() / 100.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

// ---------------------------------------------------------------------------
// 第 20.1 节 灰阶响应（只读查询，2026-12-18）
// ---------------------------------------------------------------------------

/// 规格第 20.1 节：中性灰在负片曝光 `evs[i]` 档时的成片亮度（Rec.2020 Y，相对相纸白或片基白）。
///
/// 每个档数取工作空间 0.18 灰走一遍 [`trace`]（[`FilmParams::pixel_only`]，只改负片曝光，其余调参为默认），
/// 取输出的亮度。大面积中性灰阶上 DIR 的前向中性补偿严格归零（第 24.2 节），所以和关掉 DIR 的结果相同；
/// 光晕与颗粒是空间效果，不在这里。只读，不参与渲染：外壳用它把成片明度换回输入档数。
pub fn gray_response(model: &FilmModel, evs: &[f64]) -> Vec<f64> {
    let mut params = FilmParams::pixel_only();
    evs.iter()
        .map(|&exposure| {
            params.exposure = exposure;
            luminance(trace(model, &params, [MIDDLE_GRAY; 3]).rgb)
        })
        .collect()
}
