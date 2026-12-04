//! 胶片包的解析和校验（film-data.md 第 4 节），以及胶片包的库（第 5 节：找不到时用默认的）。

use super::data;
use crate::film::{
    DEFAULT_NEGATIVE, DEFAULT_PAPER, Densitometry, FilmDataError, FilmLibrary, FilmStock,
    Illuminant, LibraryError, StockKind,
};

#[test]
fn repository_packs_parse() {
    let portra = data::portra();
    assert_eq!(portra.id, "kodak-portra-400");
    assert_eq!(portra.kind, StockKind::Negative);
    assert_eq!(portra.densitometry, Densitometry::StatusM);
    let exposure = portra.exposure.unwrap();
    assert_eq!(exposure.illuminant, Illuminant::D55);
    assert_eq!(exposure.log_h_ref, -1.44);
    assert_eq!(portra.sources.len(), 2, "手册和拆分的模板");
    assert_eq!(data::vision3().exposure.unwrap().log_h_ref, -1.3);
    let endura = data::endura();
    assert_eq!(endura.kind, StockKind::Paper);
    assert_eq!(endura.densitometry, Densitometry::StatusA);
    assert!(endura.dmin.is_none() && endura.exposure.is_none());
    let portra_endura = data::portra_endura();
    assert_eq!(portra_endura.id, "kodak-portra-endura");
    assert_eq!(portra_endura.kind, StockKind::Paper);
    assert_eq!(portra_endura.densitometry, Densitometry::StatusA);
    assert!(portra_endura.dmin.is_none() && portra_endura.exposure.is_none());
}

/// 把仓库里的 Portra 400 改一处，应该报哪一项。
fn broken(from: &str, to: &str) -> FilmDataError {
    let text = data::PORTRA_400.replacen(from, to, 1);
    assert_ne!(text, data::PORTRA_400, "没有找到要改的 {from}");
    FilmStock::from_toml(&text).unwrap_err()
}

fn key(error: FilmDataError) -> String {
    match error {
        FilmDataError::Invalid { key, .. } => key,
        other => panic!("应该是某一项的值不对，实际：{other}"),
    }
}

#[test]
fn invalid_packs_are_rejected() {
    let format = data::PORTRA_400
        .lines()
        .find(|line| line.starts_with("format = "))
        .expect("胶片包有格式版本");
    // 第 2/3 版的 DIR 系数和第 4 版含义不同，一律拒读（film-data.md 第 3.4 节）。
    for found in [1, 2, 3, 5] {
        assert_eq!(
            broken(format, &format!("format = {found}")),
            FilmDataError::Format { found }
        );
    }
    assert_eq!(key(broken(format, "format = \"3\"")), "format");
    assert_eq!(
        key(broken("id = \"kodak-portra-400\"", "id = \"Kodak Portra\"")),
        "id"
    );
    assert_eq!(
        key(broken("kind = \"negative\"", "kind = \"slide\"")),
        "kind"
    );
    assert_eq!(
        key(broken(
            "densitometry = \"status-m\"",
            "densitometry = \"status-a\""
        )),
        "characteristic.densitometry"
    );
    assert_eq!(key(broken("start = 380", "start = 400")), "spectral");
    assert_eq!(
        key(broken("illuminant = \"D55\"", "illuminant = \"D50\"")),
        "exposure.illuminant"
    );
    assert_eq!(
        key(broken("log_h_ref = -1.44", "log_h_ref = 3.0")),
        "exposure.log_h_ref"
    );
    assert_eq!(
        key(broken("halation_radius_um = 250", "halation_radius_um = 0")),
        "spatial.halation_radius_um"
    );
    assert_eq!(
        key(broken("aperture_um = 48", "aperture_um = -1")),
        "granularity.aperture_um"
    );
    assert!(matches!(
        broken("generated_by =", "colour = 1\ngenerated_by ="),
        FilmDataError::Fields(_)
    ));
    assert!(matches!(
        broken(format, &format!("{format}\n[[[")),
        FilmDataError::Syntax(_)
    ));
}

/// 数组的个数、染料峰值、特性曲线的横坐标：直接改解析出来的文本里的数。
#[test]
fn spectral_and_curve_checks() {
    let mut table: toml::Table = data::PORTRA_400.parse().unwrap();
    let spectral = table["spectral"].as_table_mut().unwrap();
    let dye = spectral["dye"].as_table_mut().unwrap();
    let cyan = dye["cyan"].as_array_mut().unwrap();
    let peak = cyan.iter().position(|v| v.as_float() == Some(1.0)).unwrap();
    cyan[peak] = toml::Value::Float(0.98);
    let error = FilmStock::from_toml(&toml::to_string(&table).unwrap()).unwrap_err();
    assert_eq!(key(error), "spectral.dye.cyan");

    let mut table: toml::Table = data::PORTRA_400.parse().unwrap();
    let spectral = table["spectral"].as_table_mut().unwrap();
    spectral["dmin"].as_array_mut().unwrap().pop();
    let error = FilmStock::from_toml(&toml::to_string(&table).unwrap()).unwrap_err();
    assert_eq!(key(error), "spectral.dmin");

    let mut table: toml::Table = data::PORTRA_400.parse().unwrap();
    let curve = table["characteristic"].as_table_mut().unwrap()["green"]
        .as_array_mut()
        .unwrap();
    let second = curve[1].clone();
    curve[2] = second;
    let error = FilmStock::from_toml(&toml::to_string(&table).unwrap()).unwrap_err();
    assert_eq!(key(error), "characteristic.green");

    // 相纸不能有 [exposure]；负片不能没有最小密度。
    let mut table: toml::Table = data::ENDURA_PREMIER.parse().unwrap();
    let mut exposure = toml::Table::new();
    exposure.insert("illuminant".into(), "D55".into());
    exposure.insert("log_h_ref".into(), toml::Value::Float(-1.0));
    table.insert("exposure".into(), toml::Value::Table(exposure));
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&table).unwrap()).unwrap_err()),
        "exposure"
    );
    let mut table: toml::Table = data::PORTRA_400.parse().unwrap();
    table["spectral"].as_table_mut().unwrap().remove("dmin");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&table).unwrap()).unwrap_err()),
        "spectral.dmin"
    );
}

#[test]
fn library_resolves_ids() {
    let library = FilmLibrary::new([
        data::portra().clone(),
        data::vision3().clone(),
        data::endura().clone(),
        data::portra_endura().clone(),
        data::supra_endura().clone(),
    ])
    .unwrap();
    let resolved = library.resolve("kodak-vision3-250d", DEFAULT_PAPER);
    assert_eq!(resolved.negative.id, "kodak-vision3-250d");
    assert_eq!(resolved.paper.id, DEFAULT_PAPER);
    assert!(resolved.direct_scan.is_none());
    assert!(resolved.missing.is_empty());
    // 找不到、种类不对：用默认的，记下缺哪个编号。
    let resolved = library.resolve("acme-100", "kodak-portra-400");
    assert_eq!(resolved.negative.id, DEFAULT_NEGATIVE);
    assert_eq!(resolved.paper.id, DEFAULT_PAPER);
    assert!(resolved.direct_scan.is_none());
    assert_eq!(resolved.missing, ["acme-100", "kodak-portra-400"]);
    assert_eq!(library.stocks().count(), 5);
}

#[test]
fn direct_neg_scan_resolves_shares_unmix_and_trims_caches() {
    use crate::film::{DIRECT_SCAN_SOFT_ID, DIRECT_SCAN_STANDARD_ID, DirectScanProfile};
    use std::sync::Arc;

    let library = FilmLibrary::new([
        data::portra().clone(),
        data::vision3().clone(),
        data::supra_endura().clone(),
    ])
    .unwrap();

    // 彩色负片配内置底片直扫编号：不记入 missing，且标准/柔顺共享同一份 33³ 去串色表 Arc<Lut3>。
    let r_std = library.resolve("kodak-portra-400", DIRECT_SCAN_STANDARD_ID);
    assert!(r_std.missing.is_empty());
    assert_eq!(r_std.direct_scan, Some(DirectScanProfile::Standard));
    let m_std = library.model(&r_std).unwrap();

    let r_soft = library.resolve("kodak-portra-400", DIRECT_SCAN_SOFT_ID);
    assert!(r_soft.missing.is_empty());
    assert_eq!(r_soft.direct_scan, Some(DirectScanProfile::Soft));
    let m_soft = library.model(&r_soft).unwrap();

    assert!(Arc::ptr_eq(
        &m_std.direct_neg_scan().unwrap().unmix,
        &m_soft.direct_neg_scan().unwrap().unmix,
    ));

    // trim_caches 仅保留活跃负片与活跃直扫档案，清空后仍可无缝重建。
    let r_v3 = library.resolve("kodak-vision3-250d", DIRECT_SCAN_STANDARD_ID);
    let _ = library.model(&r_v3).unwrap();
    assert_eq!(library.cached_pairs(), 3);
    library.trim_caches(Some("kodak-portra-400"), Some(DIRECT_SCAN_STANDARD_ID));
    assert_eq!(library.cached_pairs(), 1);
    assert_eq!(library.cached_negatives(), 1);
    library.trim_caches(None, None);
    assert_eq!(library.cached_pairs(), 0);
    assert_eq!(library.cached_negatives(), 0);
    let rebuilt = library.model(&r_std).unwrap();
    assert_eq!(
        rebuilt.direct_neg_scan().unwrap().profile,
        DirectScanProfile::Standard
    );
}

#[test]
fn recommended_paper_validation_and_library_fallback() {
    // 彩色负片允许写合规的 recommended_paper。
    let mut neg: toml::Table = data::PORTRA_400.parse().unwrap();
    neg.insert("recommended_paper".into(), "kodak-supra-endura".into());
    let stock = FilmStock::from_toml(&toml::to_string(&neg).unwrap()).unwrap();
    assert_eq!(
        stock.recommended_paper.as_deref(),
        Some("kodak-supra-endura")
    );

    // 非法编号报错。
    let mut bad_id = neg.clone();
    bad_id.insert("recommended_paper".into(), "Kodak Supra".into());
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&bad_id).unwrap()).unwrap_err()),
        "recommended_paper"
    );

    // 相纸不允许写 recommended_paper。
    let mut paper: toml::Table = data::SUPRA_ENDURA.parse().unwrap();
    paper.insert("recommended_paper".into(), "kodak-supra-endura".into());
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&paper).unwrap()).unwrap_err()),
        "recommended_paper"
    );

    // FilmLibrary::recommended_paper：推荐相纸存在时返回之，不存在时退回默认相纸。
    let mut missing_rec = stock.clone();
    missing_rec.id = "test-neg-missing".into();
    missing_rec.recommended_paper = Some("nonexistent-paper".into());
    let library = FilmLibrary::new([
        stock,
        missing_rec,
        data::endura().clone(),
        data::supra_endura().clone(),
    ])
    .unwrap();
    assert_eq!(
        library.recommended_paper("kodak-portra-400"),
        "kodak-supra-endura"
    );
    assert_eq!(library.recommended_paper("test-neg-missing"), DEFAULT_PAPER);
}

#[test]
fn library_needs_both_kinds_and_unique_ids() {
    assert_eq!(
        FilmLibrary::new([data::portra().clone(), data::portra().clone()]).unwrap_err(),
        LibraryError::Duplicate("kodak-portra-400".into())
    );
    assert_eq!(
        FilmLibrary::new([data::portra().clone()]).unwrap_err(),
        LibraryError::Missing(StockKind::Paper)
    );
    // 默认的负片不在：用编号最小的负片。
    let library = FilmLibrary::new([data::vision3().clone(), data::endura().clone()]).unwrap();
    assert_eq!(library.resolve("", "").negative.id, "kodak-vision3-250d");
}

#[test]
fn print_film_parses_and_builds_model() {
    use crate::densitometry::STATUS_A;
    use crate::film::{
        FilmModel, MIDDLE_GRAY, PRINT_FILM_LAD_GROSS, integral_densities, reference, spectral,
        spectral_density,
    };

    // 1. 不带 dmin（清晰片基按 0 处理）：按规格第 25.1 节走 Kodak H-1-2383 LAD 定时与 5400 K 氙灯白适应
    let mut table: toml::Table = data::PORTRA_ENDURA.parse().unwrap();
    table.insert("id".into(), "test-print-2383".into());
    table.insert("kind".into(), "print_film".into());
    let text = toml::to_string(&table).unwrap();
    let pf = FilmStock::from_toml(&text).unwrap();
    assert_eq!(pf.kind, StockKind::PrintFilm);
    assert!(pf.kind.is_print_media());
    assert!(pf.dmin.is_none());

    let library = FilmLibrary::new([data::vision3().clone(), pf.clone()]).unwrap();
    let resolved = library.resolve("kodak-vision3-250d", "test-print-2383");
    assert!(resolved.missing.is_empty());
    assert_eq!(resolved.paper.kind, StockKind::PrintFilm);

    let model = FilmModel::build(data::vision3(), &pf).unwrap();
    let tr = reference::trace(&model, &Default::default(), [MIDDLE_GRAY; 3]);
    // 中灰严格中性（三个通道一致），且 gross Status A 密度命中 (1.09, 1.06, 1.03)
    assert!(
        (tr.rgb[0] - tr.rgb[1]).abs() < 1e-4 && (tr.rgb[1] - tr.rgb[2]).abs() < 1e-4,
        "电影正片 LAD 中灰应中性：{:?}",
        tr.rgb
    );
    let mins: [f64; 3] = std::array::from_fn(|k| {
        pf.characteristic[k]
            .iter()
            .map(|p| p[1])
            .fold(f64::MAX, f64::min)
    });
    let products = spectral::products(&STATUS_A);
    let status_a_net = integral_densities(&products, &spectral_density(&[0.0; 81], &pf.dye, tr.p));
    for k in 0..3 {
        let gross = status_a_net[k] + mins[k];
        assert!(
            (gross - PRINT_FILM_LAD_GROSS[k]).abs() < 1e-3,
            "通道 {k} gross Status A = {gross:.4}，预期 {}",
            PRINT_FILM_LAD_GROSS[k]
        );
    }

    // 2. 带可选片基 dmin 光谱：清片基最高通道归一到 1.0，保留暖高光色偏而不逐通道抹平
    let mut table_dmin = table;
    let base: Vec<toml::Value> = (0..81)
        .map(|i| toml::Value::Float(0.05 + 0.02 * (i as f64 / 80.0)))
        .collect();
    table_dmin["spectral"]
        .as_table_mut()
        .unwrap()
        .insert("dmin".into(), toml::Value::Array(base));
    let pf_dmin = FilmStock::from_toml(&toml::to_string(&table_dmin).unwrap()).unwrap();
    assert!(pf_dmin.dmin.is_some());
    let model_dmin = FilmModel::build(data::vision3(), &pf_dmin).unwrap();
    let white = reference::scan(&model_dmin, [0.0; 3]).rgb;
    let max_ch = white[0].max(white[1]).max(white[2]);
    assert!(
        (max_ch - 1.0).abs() < 1e-4,
        "电影正片清片基最高通道应归一到 1.0：{white:?}"
    );
}

#[test]
fn print_surface_cache_and_trim_behavior() {
    use crate::edit::EditState;
    use crate::film::PrintSurface;
    use std::sync::Arc;

    let library = FilmLibrary::new([
        data::portra().clone(),
        data::supra_endura().clone(),
        data::vision_2383().clone(),
        data::tri_x().clone(),
        data::multigrade_rc().clone(),
        data::velvia50().clone(),
    ])
    .unwrap();

    // 1. 彩色反射相纸：不同纸面分别缓存，共享同一条相纸染料曲线与同一套 Clean 自动平衡
    let r_clean = library.resolve_with_surface(
        "kodak-portra-400",
        "kodak-supra-endura",
        PrintSurface::Clean,
    );
    let r_matte = library.resolve_with_surface(
        "kodak-portra-400",
        "kodak-supra-endura",
        PrintSurface::Matte,
    );
    assert_eq!(r_clean.surface, PrintSurface::Clean);
    assert_eq!(r_matte.surface, PrintSurface::Matte);
    let m_clean = library.model(&r_clean).unwrap();
    let m_matte = library.model(&r_matte).unwrap();
    assert!(!Arc::ptr_eq(&m_clean, &m_matte));
    assert_eq!(
        m_clean.optical().unwrap().balance,
        m_matte.optical().unwrap().balance,
        "切换纸面不重平衡"
    );
    assert!(Arc::ptr_eq(
        &m_clean.optical().unwrap().paper_curve,
        &m_matte.optical().unwrap().paper_curve
    ));
    assert!(library.cached_papers() >= 2);

    // 2. 黑白反射相纸：保留纸面，共享号数表
    let mut bw_state = EditState::default();
    bw_state.film.stock = "kodak-tri-x-400".into();
    bw_state.print.surface = PrintSurface::Lustre;
    let r_bw = library.resolve_state(&bw_state);
    assert_eq!(r_bw.surface, PrintSurface::Lustre);
    let m_bw = library.model(&r_bw).unwrap();
    assert_eq!(m_bw.bw().unwrap().surface, PrintSurface::Lustre);

    // 3. 电影正片、底片直扫、反转片自动归一为 Clean（忽略纸面）
    let r_2383 =
        library.resolve_with_surface("kodak-portra-400", "kodak-vision-2383", PrintSurface::Matte);
    assert_eq!(r_2383.surface, PrintSurface::Clean);
    let r_dns = library.resolve_with_surface(
        "kodak-portra-400",
        "direct-scan-standard",
        PrintSurface::Matte,
    );
    assert_eq!(r_dns.surface, PrintSurface::Clean);
    let r_rev = library.resolve_with_surface(
        "fujichrome-velvia-50",
        "kodak-supra-endura",
        PrintSurface::Matte,
    );
    assert_eq!(r_rev.surface, PrintSurface::Clean);

    // 4. trim_caches 完整回收所有纸面缓存
    library.trim_caches(Some("kodak-portra-400"), Some("kodak-supra-endura"));
    assert_eq!(library.cached_bw_papers(), 0);
    library.trim_caches(None, None);
    assert_eq!(library.cached_papers(), 0);
    assert_eq!(library.cached_pairs(), 0);
}

#[test]
fn auto_exposure_metering_properties() {
    use crate::film::{MIDDLE_GRAY, auto_exposure, auto_exposure_rgba32f};

    assert_eq!(auto_exposure(&[]), 0.0);
    assert_eq!(auto_exposure(&[[0.0, 0.0, 0.0], [1e-5, 1e-5, 1e-5]]), 0.0);
    assert_eq!(auto_exposure(&[[MIDDLE_GRAY; 3]; 16]), 0.0);
    assert_eq!(auto_exposure(&[[MIDDLE_GRAY * 0.5; 3]; 16]), 1.0);
    assert_eq!(auto_exposure(&[[MIDDLE_GRAY * 2.0; 3]; 16]), -1.0);
    // 钳位在 ±4.0 档
    assert_eq!(auto_exposure(&[[0.001; 3]; 8]), 4.0);
    assert_eq!(auto_exposure(&[[10.0; 3]; 8]), -4.0);
    // rgba32f 封装与 f64 参考一致（忽略黑边像素）
    let rgba = [
        0.0f32, 0.0, 0.0, 1.0, // 黑边忽略
        0.09, 0.09, 0.09, 1.0, // -1 档 -> 建议 +1.0
        0.09, 0.09, 0.09, 1.0,
    ];
    assert_eq!(auto_exposure_rgba32f(&rgba), 1.0);

    // 剔除最亮 5%（2026-11-29）：19 个中灰 + 1 个极亮高光 → 高光被剔除，仍为 0 档。
    let mut with_sky = vec![[MIDDLE_GRAY; 3]; 19];
    with_sky.push([1000.0; 3]);
    assert_eq!(auto_exposure(&with_sky), 0.0);
    // 不足 20 个有效像素时一个都不剔除：1 个中灰 + 1 个 +2 档 → 平均 +1 档 → 建议 -1.0。
    assert_eq!(
        auto_exposure(&[[MIDDLE_GRAY; 3], [MIDDLE_GRAY * 4.0; 3]]),
        -1.0
    );
    // 一半亮天空（+3 档）一半暗部（-2 档）：剔除最亮 5% 后均值偏暗，建议补偿比不剔除时更正。
    let mut half = vec![[MIDDLE_GRAY * 8.0; 3]; 50];
    half.extend(vec![[MIDDLE_GRAY * 0.25; 3]; 50]);
    // 100 个有效像素剔除 5 个最亮：45 × (+3) + 50 × (-2) = 35 → 均值 +35/95 档。
    assert_eq!(auto_exposure(&half), -0.37);
    // 与像素顺序无关。
    half.reverse();
    assert_eq!(auto_exposure(&half), -0.37);
}

#[test]
fn reversal_parses_resolves_and_trims_caches() {
    use crate::film::{FilmModel, reference};
    use std::sync::Arc;

    let rev_toml = data::synthetic_reversal_toml();
    let rev = FilmStock::from_toml(&rev_toml).unwrap();
    assert_eq!(rev.kind, StockKind::Reversal);
    assert!(rev.kind.is_camera_film());
    assert!(rev.kind.is_reversal());
    assert!(!rev.kind.is_print_media());
    assert_eq!(rev.densitometry, Densitometry::StatusA);
    assert!(rev.dmin.is_none());

    // 反转片不允许使用 status-m；必须包含 [exposure]、[spatial]、[granularity]。
    assert_eq!(
        key(FilmStock::from_toml(&rev_toml.replacen("status-a", "status-m", 1)).unwrap_err()),
        "characteristic.densitometry"
    );
    let mut no_exp: toml::Table = rev_toml.parse().unwrap();
    no_exp.remove("exposure");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&no_exp).unwrap()).unwrap_err()),
        "exposure"
    );
    let mut no_sp: toml::Table = rev_toml.parse().unwrap();
    no_sp.remove("spatial");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&no_sp).unwrap()).unwrap_err()),
        "spatial"
    );
    let mut no_gr: toml::Table = rev_toml.parse().unwrap();
    no_gr.remove("granularity");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&no_gr).unwrap()).unwrap_err()),
        "granularity"
    );

    // 可选 dmin 光谱：允许携带，且 p = 0 依然归一到片基白 (1, 1, 1)。
    let mut with_dmin: toml::Table = rev_toml.parse().unwrap();
    let base: Vec<toml::Value> = (0..81)
        .map(|i| toml::Value::Float(0.12 + 0.03 * (i as f64 / 80.0)))
        .collect();
    with_dmin["spectral"]
        .as_table_mut()
        .unwrap()
        .insert("dmin".into(), toml::Value::Array(base));
    let rev_dmin = FilmStock::from_toml(&toml::to_string(&with_dmin).unwrap()).unwrap();
    assert!(rev_dmin.dmin.is_some());
    let model_dmin = FilmModel::build_reversal(&rev_dmin).unwrap();
    let white = reference::scan(&model_dmin, [0.0; 3]).rgb;
    for ch in white {
        assert!((ch - 1.0).abs() < 1e-4, "片基白应归一到 1.0：{white:?}");
    }

    // FilmLibrary::resolve 选中反转片时，相纸编号缺失不记入 missing；不同相纸拿到同一个反转片模型 Arc。
    let library = FilmLibrary::new([
        data::portra().clone(),
        rev.clone(),
        data::portra_endura().clone(),
        data::endura().clone(),
    ])
    .unwrap();
    let r_missing_paper = library.resolve("test-reversal-100", "nonexistent-paper");
    assert_eq!(r_missing_paper.negative.id, "test-reversal-100");
    assert!(
        r_missing_paper.missing.is_empty(),
        "选中反转片时相纸缺失不应报 missing：{:?}",
        r_missing_paper.missing
    );
    let r_other_paper = library.resolve("test-reversal-100", "kodak-endura-premier");
    let m1 = library.model(&r_missing_paper).unwrap();
    let m2 = library.model(&r_other_paper).unwrap();
    assert!(m1.is_direct_scan());
    assert!(Arc::ptr_eq(&m1, &m2), "反转片模型应按单卷缓存，与相纸无关");
    assert_eq!(library.cached_reversals(), 1);
    assert_eq!(library.cached_pairs(), 0);

    // trim_caches 保留或回收反转片缓存。
    let r_neg = library.resolve(DEFAULT_NEGATIVE, DEFAULT_PAPER);
    library.model(&r_neg).unwrap();
    assert_eq!(library.cached_reversals(), 1);
    assert_eq!(library.cached_pairs(), 1);
    library.trim_caches(Some("test-reversal-100"), None);
    assert_eq!(library.cached_reversals(), 1);
    assert_eq!(library.cached_negatives(), 1);
    assert_eq!(library.cached_pairs(), 0);
    assert_eq!(library.cached_papers(), 0);
    library.trim_caches(None, None);
    assert_eq!(library.cached_reversals(), 0);
    assert_eq!(library.cached_negatives(), 0);
}

/// 反转片三层锚点 `[exposure] layer_shift`（film-data.md 第 3.5 节，胶片模型规格第 21.1 节，修订 D-39）：
/// 解析、不写是 0、只有反转片能写、数值和锚点范围的检查。
#[test]
fn reversal_layer_shift_parses_and_validates() {
    let rev_toml = data::synthetic_reversal_toml();
    let exposure = FilmStock::from_toml(&rev_toml).unwrap().exposure.unwrap();
    assert_eq!(exposure.layer_shift, [0.06, 0.0, -0.09]);
    assert_eq!(exposure.anchors(), [-0.72 + 0.06, -0.72, -0.72 - 0.09]);

    let edit = |text: &str, log_h_ref: Option<f64>, shift: Option<[f64; 3]>| {
        let mut table: toml::Table = text.parse().unwrap();
        let exposure = table["exposure"].as_table_mut().unwrap();
        if let Some(v) = log_h_ref {
            exposure.insert("log_h_ref".into(), toml::Value::Float(v));
        }
        match shift {
            Some(shift) => {
                exposure.insert(
                    "layer_shift".into(),
                    toml::Value::Array(shift.into_iter().map(toml::Value::Float).collect()),
                );
            }
            None => {
                exposure.remove("layer_shift");
            }
        }
        FilmStock::from_toml(&toml::to_string(&table).unwrap())
    };

    // 不写是 0：格式第 4 版原有的反转片包照常读，语义是三层同一个锚点。
    let plain = edit(&rev_toml, None, None).unwrap().exposure.unwrap();
    assert_eq!(plain.layer_shift, [0.0; 3]);
    assert_eq!(plain.anchors(), [-0.72; 3]);

    // 只有反转片能写：彩色负片、黑白负片写了（哪怕全 0）都报错。
    for text in [data::PORTRA_400, data::TRI_X_400] {
        assert_eq!(
            key(edit(text, None, Some([0.0; 3])).unwrap_err()),
            "exposure.layer_shift"
        );
    }
    // 不是有限数、绝对值超过 0.5、锚点出了这一层特性曲线的范围（合成反转片的横轴是 [−3, 1]）。
    for (log_h_ref, shift) in [
        (None, [f64::NAN, 0.0, 0.0]),
        (None, [0.0, 0.0, 0.51]),
        (None, [-0.500_001, 0.0, 0.0]),
        (Some(0.8), [0.0, 0.0, 0.3]),
        (Some(-2.9), [-0.2, 0.0, 0.0]),
    ] {
        assert_eq!(
            key(edit(&rev_toml, log_h_ref, Some(shift)).unwrap_err()),
            "exposure.layer_shift",
            "{log_h_ref:?} {shift:?}"
        );
    }
    // 边界上可以：±0.5，锚点正好落在曲线端点。
    assert!(edit(&rev_toml, None, Some([0.5, 0.0, -0.5])).is_ok());
    assert!(edit(&rev_toml, Some(0.5), Some([0.5, 0.0, 0.0])).is_ok());
}

#[test]
fn format4_dir_and_donor_validation() {
    use crate::film::spectral::COUNT;

    // 不写可选的非线性 DIR 字段和第 4 青感层的第 4 版胶片包。
    let mut base: toml::Table = data::PORTRA_400.parse().unwrap();
    if let Some(sp) = base.get_mut("spatial").and_then(|v| v.as_table_mut()) {
        sp.remove("dir_kappa");
        sp.remove("dir_gamma");
        sp.remove("donor");
    }
    if let Some(spec) = base.get_mut("spectral").and_then(|v| v.as_table_mut()) {
        spec.remove("donor");
    }

    // 1. 第 2/3 版的 dir_matrix 乘的是染料量，第 4 版改乘归一化释放量 c / c_max；旧数按新含义读会让 DIR
    //    只剩 25%–61%，所以一律拒读，并提示重新生成（film-data.md 第 3.4 节，2026-11-27 项目所有者定）。
    for old in [2, 3] {
        let mut stale = base.clone();
        stale.insert("format".into(), toml::Value::Integer(old));
        let error = FilmStock::from_toml(&toml::to_string(&stale).unwrap()).unwrap_err();
        assert!(error.to_string().contains("重新生成"), "{error}");
        assert_eq!(error, FilmDataError::Format { found: old });
    }

    // 2. 第 4 版不写可选字段时：dir_kappa = [1; 3]、dir_gamma = 1.0（线性释放），没有第 4 层。
    let parsed_plain = FilmStock::from_toml(&toml::to_string(&base).unwrap()).unwrap();
    let sp_plain = parsed_plain.spatial.unwrap();
    assert_eq!(sp_plain.dir_kappa, [1.0; 3]);
    assert_eq!(sp_plain.dir_gamma, 1.0);
    assert!(sp_plain.donor.is_none());
    assert!(parsed_plain.donor_sensitivity.is_none());

    // 3. 第 4 版合法的非线性 DIR 与第 4 青感捐助层字段能完整解析。
    let mut v4 = base.clone();
    let donor_curve: Vec<toml::Value> = (0..COUNT)
        .map(|i| {
            let lam = 380.0 + 5.0 * i as f64;
            let d = (lam - 490.0) / 25.0;
            toml::Value::Float(0.2 - 0.5 * d * d)
        })
        .collect();
    let mut spec_donor = toml::Table::new();
    spec_donor.insert("cyan_sensitive".into(), toml::Value::Array(donor_curve));
    v4["spectral"]
        .as_table_mut()
        .unwrap()
        .insert("donor".into(), toml::Value::Table(spec_donor));
    let sp4 = v4["spatial"].as_table_mut().unwrap();
    sp4.insert(
        "dir_kappa".into(),
        toml::Value::Array(vec![
            toml::Value::Float(0.75),
            toml::Value::Float(0.70),
            toml::Value::Float(0.70),
        ]),
    );
    sp4.insert("dir_gamma".into(), toml::Value::Float(1.15));
    let mut sp_donor = toml::Table::new();
    sp_donor.insert(
        "weights".into(),
        toml::Value::Array(vec![
            toml::Value::Float(0.25),
            toml::Value::Float(0.0),
            toml::Value::Float(0.0),
        ]),
    );
    sp_donor.insert("kappa".into(), toml::Value::Float(0.60));
    sp4.insert("donor".into(), toml::Value::Table(sp_donor));

    let parsed_v4 = FilmStock::from_toml(&toml::to_string(&v4).unwrap()).unwrap();
    assert!(parsed_v4.donor_sensitivity.is_some());
    let sp = parsed_v4.spatial.unwrap();
    assert_eq!(sp.dir_kappa, [0.75, 0.70, 0.70]);
    assert_eq!(sp.dir_gamma, 1.15);
    let d = sp.donor.unwrap();
    assert_eq!(d.weights, [0.25, 0.0, 0.0]);
    assert_eq!(d.kappa, 0.60);

    // 4. 超界与配对一致性校验。
    let mut bad_kappa = v4.clone();
    bad_kappa["spatial"].as_table_mut().unwrap().insert(
        "dir_kappa".into(),
        toml::Value::Array(vec![toml::Value::Float(1.2); 3]),
    );
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&bad_kappa).unwrap()).unwrap_err()),
        "spatial.dir_kappa"
    );

    let mut bad_gamma = v4.clone();
    bad_gamma["spatial"]
        .as_table_mut()
        .unwrap()
        .insert("dir_gamma".into(), toml::Value::Float(4.5));
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&bad_gamma).unwrap()).unwrap_err()),
        "spatial.dir_gamma"
    );

    let mut bad_weights = v4.clone();
    bad_weights["spatial"]["donor"]
        .as_table_mut()
        .unwrap()
        .insert(
            "weights".into(),
            toml::Value::Array(vec![
                toml::Value::Float(-0.1),
                toml::Value::Float(0.0),
                toml::Value::Float(0.0),
            ]),
        );
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&bad_weights).unwrap()).unwrap_err()),
        "spatial.donor.weights"
    );

    // 只有 [spectral.donor] 没有 [spatial.donor]（或反过来）应拒绝。
    let mut only_spec_donor = v4.clone();
    only_spec_donor["spatial"]
        .as_table_mut()
        .unwrap()
        .remove("donor");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&only_spec_donor).unwrap()).unwrap_err()),
        "spatial.donor"
    );
    let mut only_sp_donor = v4.clone();
    only_sp_donor["spectral"]
        .as_table_mut()
        .unwrap()
        .remove("donor");
    assert_eq!(
        key(FilmStock::from_toml(&toml::to_string(&only_sp_donor).unwrap()).unwrap_err()),
        "spectral.donor"
    );
}
