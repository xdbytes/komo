//! 测试用的胶片包：仓库里的 `data/films/*.toml`（film-data.md 第 4 节：`include_str!` 只在测试里）。

use std::sync::OnceLock;

use crate::film::{FilmModel, FilmStock};

pub const PORTRA_400: &str = include_str!("../../../../../data/films/kodak-portra-400.toml");
pub const VISION3_250D: &str = include_str!("../../../../../data/films/kodak-vision3-250d.toml");
pub const VISION3_500T: &str = include_str!("../../../../../data/films/kodak-vision3-500t.toml");
pub const ENDURA_PREMIER: &str =
    include_str!("../../../../../data/films/kodak-endura-premier.toml");
pub const PORTRA_ENDURA: &str = include_str!("../../../../../data/films/kodak-portra-endura.toml");
pub const SUPRA_ENDURA: &str = include_str!("../../../../../data/films/kodak-supra-endura.toml");
pub const VELVIA_50: &str = include_str!("../../../../../data/films/fujichrome-velvia-50.toml");
pub const PROVIA_100F: &str = include_str!("../../../../../data/films/fujichrome-provia-100f.toml");
pub const TRI_X_400: &str = include_str!("../../../../../data/films/kodak-tri-x-400.toml");
pub const T_MAX_100: &str = include_str!("../../../../../data/films/kodak-t-max-100.toml");
pub const MULTIGRADE_RC: &str =
    include_str!("../../../../../data/films/ilford-multigrade-v-rc.toml");
pub const MULTIGRADE_FB_WARMTONE: &str =
    include_str!("../../../../../data/films/ilford-multigrade-fb-warmtone.toml");
pub const VISION_2383: &str = include_str!("../../../../../data/films/kodak-vision-2383.toml");

pub fn portra() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(PORTRA_400).unwrap())
}

pub fn vision3() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION3_250D).unwrap())
}

pub fn vision3_500t() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION3_500T).unwrap())
}

pub fn endura() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(ENDURA_PREMIER).unwrap())
}

pub fn portra_endura() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(PORTRA_ENDURA).unwrap())
}

pub fn supra_endura() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(SUPRA_ENDURA).unwrap())
}

pub fn velvia50() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VELVIA_50).unwrap())
}

pub fn provia100f() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(PROVIA_100F).unwrap())
}

pub fn tri_x() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(TRI_X_400).unwrap())
}

pub fn t_max_100() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(T_MAX_100).unwrap())
}

pub fn multigrade_rc() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(MULTIGRADE_RC).unwrap())
}

pub fn multigrade_fb() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(MULTIGRADE_FB_WARMTONE).unwrap())
}

pub fn vision_2383() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION_2383).unwrap())
}

/// Phase 3：VISION3 250D → VISION 2383 电影正片（LAD + 5400 K 氙灯 + 3 通道窄带印片灯）。
pub fn vision3_2383_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(vision3(), vision_2383()).unwrap())
}

/// Phase 3：Portra 400 → Supra Endura 哑光纸面（Matte）。
pub fn portra_supra_matte_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        FilmModel::build_with_surface(portra(), supra_endura(), crate::film::PrintSurface::Matte)
            .unwrap()
    })
}

/// Phase 3：Tri-X 400 → Multigrade V RC 哑光纸面（Matte）。
pub fn tri_x_rc_matte_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        FilmModel::build_with_surface(tri_x(), multigrade_rc(), crate::film::PrintSurface::Matte)
            .unwrap()
    })
}

/// 黑白（第 22 节）：Tri-X 400 印到 Multigrade V RC，建一次，各测试共用。
pub fn tri_x_rc_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(tri_x(), multigrade_rc()).unwrap())
}

/// 黑白：T-Max 100 印到 Multigrade FB Warmtone。
pub fn t_max_fb_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(t_max_100(), multigrade_fb()).unwrap())
}

/// M3 跑通的第一对：Portra 400 印到 Endura Premier（D-19）。建一次，各测试共用。
pub fn first_pair() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(portra(), endura()).unwrap())
}

/// Phase 1 起默认的一对：Portra 400 印到 Supra Endura（修订 D-34）。建一次，各测试共用。
pub fn default_pair() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(portra(), supra_endura()).unwrap())
}

/// 彩色负片底片直扫（标准）代表模型：Portra 400 → direct-scan-standard（第 23 节）。
pub fn portra_direct_scan_standard() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        FilmModel::build_direct_neg_scan(portra(), crate::film::DirectScanProfile::Standard)
            .unwrap()
    })
}

/// 彩色负片底片直扫（柔顺）代表模型：Portra 400 → direct-scan-soft（第 23 节）。
pub fn portra_direct_scan_soft() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        FilmModel::build_direct_neg_scan(portra(), crate::film::DirectScanProfile::Soft).unwrap()
    })
}

/// 真实反转片（Velvia 50）模型，建一次，金样图与端到端测试共用（D-39）。
pub fn velvia50_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build_reversal(velvia50()).unwrap())
}

/// 真实反转片（Provia 100F）模型，建一次，金样图与 DNG 测试共用（D-39）。
pub fn provia100f_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build_reversal(provia100f()).unwrap())
}

/// 合成的物理彩色正片（反转片）胶片包 TOML：递减 Status A 特性曲线（D_max ≈ 3.4 → D_min ≈ 0.14）、
/// Status A 染料、Siedentopf 平方根颗粒度与正片量级 DIR 矩阵，用于隔离检验引擎的反转片路径。
pub fn synthetic_reversal_toml() -> String {
    let mut table: toml::Table = PORTRA_400.parse().unwrap();
    let paper: toml::Table = PORTRA_ENDURA.parse().unwrap();
    table.insert("id".into(), "test-reversal-100".into());
    table.insert("kind".into(), "reversal".into());
    table.insert("name".into(), "Test Reversal 100".into());
    table.remove("recommended_paper");

    // 反转片使用 Status A 染料，默认无 dmin 光谱（按清晰片基处理）。
    let spectral = table["spectral"].as_table_mut().unwrap();
    spectral.remove("dmin");
    spectral.insert("dye".into(), paper["spectral"]["dye"].clone());

    // 递减 Status A 特性曲线（log H ∈ [-3.0, +1.0]，D_max ≈ 3.4 → D_min ≈ 0.14，带轻微通道偏置）。
    let make_curve = |dmax: f64, dmin: f64, x_mid: f64, slope: f64| -> toml::Value {
        let pts: Vec<toml::Value> = (0..=40)
            .map(|i| {
                let x = -3.0 + 4.0 * (i as f64 / 40.0);
                // S 形递减曲线：x → -∞ 时趋于 dmax，x → +∞ 时趋于 dmin。
                let t = 1.0 / (1.0 + (slope * (x - x_mid)).exp());
                let d = dmin + (dmax - dmin) * t;
                toml::Value::Array(vec![toml::Value::Float(x), toml::Value::Float(d)])
            })
            .collect();
        toml::Value::Array(pts)
    };
    let mut char_tbl = toml::Table::new();
    char_tbl.insert("densitometry".into(), "status-a".into());
    char_tbl.insert("red".into(), make_curve(3.45, 0.14, -1.05, 2.2));
    char_tbl.insert("green".into(), make_curve(3.40, 0.13, -1.02, 2.25));
    char_tbl.insert("blue".into(), make_curve(3.50, 0.16, -1.00, 2.15));
    table.insert("characteristic".into(), toml::Value::Table(char_tbl));

    // 三层锚点（第 21.1 节，修订 D-39）：绿层 -0.72，红、蓝层各自在曝光轴上平移，量级和 7 款真反转片相当，
    // 让 GPU 逐级对比、分块零接缝和均匀灰阶 DIR 不变性都走三层错开的路径（含沿错开的中灰建的中性补偿表）。
    let exposure = table["exposure"].as_table_mut().unwrap();
    exposure.insert("illuminant".into(), "D55".into());
    exposure.insert("log_h_ref".into(), toml::Value::Float(-0.72));
    exposure.insert(
        "layer_shift".into(),
        toml::Value::Array(vec![
            toml::Value::Float(0.06),
            toml::Value::Float(0.0),
            toml::Value::Float(-0.09),
        ]),
    );

    // 正片量级空间与 DIR 参数（斜率 ~2× 时保证 g'(x) = 1 - Σ A_ji |c'_i| > 0）。
    let spatial = table["spatial"].as_table_mut().unwrap();
    spatial.insert(
        "scatter_um".into(),
        toml::Value::Array(vec![
            toml::Value::Float(4.5),
            toml::Value::Float(3.8),
            toml::Value::Float(3.2),
        ]),
    );
    spatial.insert("halation_radius_um".into(), toml::Value::Float(220.0));
    spatial.insert(
        "halation_weight".into(),
        toml::Value::Array(vec![
            toml::Value::Float(0.010),
            toml::Value::Float(0.002),
            toml::Value::Float(0.0),
        ]),
    );
    spatial.insert(
        "dir_sigma_um".into(),
        toml::Value::Array(vec![
            toml::Value::Float(28.0),
            toml::Value::Float(28.0),
            toml::Value::Float(28.0),
        ]),
    );
    let row =
        |vals: [f64; 3]| toml::Value::Array(vals.into_iter().map(toml::Value::Float).collect());
    spatial.insert(
        "dir_matrix".into(),
        toml::Value::Array(vec![
            row([0.24, 0.14, 0.03]),
            row([0.17, 0.24, 0.16]),
            row([0.03, 0.16, 0.24]),
        ]),
    );

    // Siedentopf 平方根颗粒度（c = 0 时 sigma = 0，避免高光截断色偏）。
    let make_gran = |c_max: f64, k: f64| -> toml::Value {
        let pts: Vec<toml::Value> = (0..32)
            .map(|i| {
                let frac = i as f64 / 31.0;
                let c = c_max * frac * frac;
                let sigma = k * c.sqrt();
                toml::Value::Array(vec![toml::Value::Float(c), toml::Value::Float(sigma)])
            })
            .collect();
        toml::Value::Array(pts)
    };
    let mut gran_tbl = toml::Table::new();
    gran_tbl.insert("aperture_um".into(), toml::Value::Float(48.0));
    gran_tbl.insert("cloud_diameter_um".into(), toml::Value::Float(10.0));
    gran_tbl.insert("red".into(), make_gran(4.2, 0.008));
    gran_tbl.insert("green".into(), make_gran(4.2, 0.008));
    gran_tbl.insert("blue".into(), make_gran(4.2, 0.008));
    table.insert("granularity".into(), toml::Value::Table(gran_tbl));

    toml::to_string(&table).unwrap()
}

pub fn synthetic_reversal() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(&synthetic_reversal_toml()).unwrap())
}

pub fn synthetic_reversal_model() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build_reversal(synthetic_reversal()).unwrap())
}
