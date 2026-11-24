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
    assert_eq!(
        broken("format = 2", "format = 3"),
        FilmDataError::Format { found: 3 }
    );
    assert_eq!(key(broken("format = 2", "format = \"2\"")), "format");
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
        broken("format = 2", "format = 2\n[[["),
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
    ])
    .unwrap();
    let resolved = library.resolve("kodak-vision3-250d", DEFAULT_PAPER);
    assert_eq!(resolved.negative.id, "kodak-vision3-250d");
    assert!(resolved.missing.is_empty());
    // 找不到、种类不对：用默认的，记下缺哪个编号。
    let resolved = library.resolve("acme-100", "kodak-portra-400");
    assert_eq!(resolved.negative.id, DEFAULT_NEGATIVE);
    assert_eq!(resolved.paper.id, DEFAULT_PAPER);
    assert_eq!(resolved.missing, ["acme-100", "kodak-portra-400"]);
    assert_eq!(library.stocks().count(), 4);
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
