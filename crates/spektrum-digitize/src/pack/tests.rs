use std::path::Path;

use super::*;

fn repository() -> (PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    (root.join("data/datasheets"), root.join("data/films"))
}

/// 两份 TOML 相同（浮点数差不过 `tolerance`）；不同时返回第一个不同的位置。
fn same(a: &toml::Value, b: &toml::Value, path: &str, tolerance: f64) -> Result<(), String> {
    match (a, b) {
        (toml::Value::Float(x), toml::Value::Float(y)) if (x - y).abs() <= tolerance => Ok(()),
        (toml::Value::Table(x), toml::Value::Table(y)) => {
            if x.keys().ne(y.keys()) {
                return Err(path.to_string());
            }
            for (key, value) in x {
                same(value, &y[key], &format!("{path}.{key}"), tolerance)?;
            }
            Ok(())
        }
        (toml::Value::Array(x), toml::Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(path.to_string());
            }
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                same(u, v, &format!("{path}[{i}]"), tolerance)?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(path.to_string()),
    }
}

/// 仓库里的胶片包是最新的（film-data.md 第 1 节）：按 `stocks.toml` 重新生成，和文件比。拆分是一次
/// 优化，各平台的末位可能不同，所以数值允许差 2 × 10⁻⁶（写出的是 6 位小数）。
#[test]
fn repository_packs_are_fresh() {
    let (datasheets, films) = repository();
    let packs = generate(&datasheets, &films, "（重新生成）").unwrap();
    assert_eq!(
        packs.len(),
        22,
        "当前仓库含 16 款负片（Kodak Ektar 100 / Gold 200 / UltraMax 400 / Portra 160/400/800 / Pro Image 100 / VISION3 50D/200T/250D/500T、Fujicolor C200 / Pro 160C/160S/400H / Superia X-TRA 400）和 6 款印放介质（Endura Premier、Portra Endura、Supra Endura、Ultra Endura、Ever-Beauty Paper Type II、VISION 2383）"
    );
    for (path, text) in packs {
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("没有 {}，运行 spektrum-digitize pack", path.display()));
        let fresh: toml::Value = toml::from_str(&text).unwrap();
        let committed_value: toml::Value = toml::from_str(&committed).unwrap();
        if let Err(at) = same(&fresh, &committed_value, "pack", 2e-6) {
            panic!(
                "{} 不是最新的（{at}），重新运行 spektrum-digitize pack data/datasheets data/films",
                path.display()
            );
        }
        FilmStock::from_toml(&committed).unwrap();
    }
}

/// Portra 400 的拆分和胶片模型规格第 12.4 节记的一样：平移、拟合残差、拆出的三条（峰值归一前）。
#[test]
fn portra_split_matches_spec() {
    let (datasheets, _) = repository();
    let portra = Sheet::load(&datasheets, "kodak-portra-400-e4050").unwrap();
    let template = Sheet::load(&datasheets, "kodak-vision3-250d-5207").unwrap();
    let templates = ["cyan", "magenta", "yellow"].map(|name| {
        template
            .curve("spectral_dye_density", name)
            .unwrap()
            .clone()
    });
    let result = split::split(
        portra
            .curve("spectral_dye_density", "midscale_neutral")
            .unwrap(),
        portra
            .curve("spectral_dye_density", "minimum_density")
            .unwrap(),
        &templates,
    )
    .unwrap();
    assert!((result.rms - 0.021).abs() < 0.0005, "{}", result.rms);
    assert_eq!(result.range.map(spectral::lambda), [400.0, 700.0]);
    // 规格 12.4 的表（三位小数）：λ、青、品、黄。
    let table = [
        (400.0, [0.199, -0.001, 0.437]),
        (440.0, [0.101, -0.012, 0.966]),
        (480.0, [0.037, 0.167, 0.718]),
        (520.0, [0.032, 0.679, 0.184]),
        (560.0, [0.103, 0.711, 0.053]),
        (600.0, [0.292, 0.204, 0.012]),
        (640.0, [0.657, 0.081, -0.000]),
        (680.0, [0.954, 0.063, -0.004]),
        (700.0, [0.998, 0.056, -0.004]),
    ];
    for (lambda, expected) in table {
        let i = ((lambda - 380.0) / 5.0) as usize;
        for j in 0..3 {
            let value = result.dyes[j][i];
            assert!(
                (value - expected[j]).abs() <= 0.0006,
                "{lambda} nm 染料 {j}：{value}，规格 {}",
                expected[j]
            );
        }
        let sum: f64 = (0..3).map(|j| result.dyes[j][i]).sum();
        let neutral = at(
            portra
                .curve("spectral_dye_density", "midscale_neutral")
                .unwrap(),
            lambda,
        ) - at(
            portra
                .curve("spectral_dye_density", "minimum_density")
                .unwrap(),
            lambda,
        );
        assert!(
            (sum - neutral).abs() < 1e-12,
            "按比例分配后三条之和就是中灰"
        );
    }
}

/// 感光度的外推（第 16.1 节）：往外按端点的对数斜率降；往外是升的就取端点值。
#[test]
fn sensitivity_extrapolation() {
    let curve: Curve = vec![[400.0, 1.0], [420.0, 2.0], [500.0, 2.0], [520.0, 2.5]];
    let s = log_sensitivity(&curve);
    // 短波一侧：400–420 每 nm 升 0.05，所以 380 nm 是 1 − 20 × 0.05 = 0。
    assert!((s[0] - 0.0).abs() < 1e-12);
    // 长波一侧：500–520 往外是升的，取端点值。
    assert_eq!(s[80], 2.5);
    assert_eq!(s[4], 1.0);
}

/// PGI–颗粒度曲线（D-35 补充）：拟合柯达 E-58、E-182 的放大倍率表，残差在 PGI 取整的量级；
/// 放大倍率翻倍时 PGI 的增量和表里一致（4.4X → 8.8X 实测 +20…+22）；换算单调、自己对自己是 1。
#[test]
fn pgi_curve_matches_kodak_tables() {
    let curve = spatial::PgiCurve::fit();
    eprintln!(
        "PGI = {:.3} + {:.3} u + {:.3} u²，均方根残差 {:.2} PGI，范围 {:?}；每翻一倍：PGI 30 处 {:.1}，50 处 {:.1}，80 处 {:.1}",
        curve.a,
        curve.b,
        curve.c,
        curve.rms,
        curve.range,
        curve.pgi_per_doubling(30.0),
        curve.pgi_per_doubling(50.0),
        curve.pgi_per_doubling(80.0)
    );
    assert!(curve.rms < 2.5, "残差 {}", curve.rms);
    assert!((14.0..=24.0).contains(&curve.pgi_per_doubling(40.0)));
    // 同一款 4×6 印 41、8×10 印 62（E-58 的 Portra 400NC）：颗粒度应当一样。
    let same = curve.ratio(62.0, "8x10", 41.0, "4x6").unwrap();
    assert!((same - 1.0).abs() < 0.08, "{same}");
    assert_eq!(curve.ratio(37.0, "4x6", 37.0, "4x6").unwrap(), 1.0);
    let finer = curve.ratio(28.0, "4x6", 34.0, "4x6").unwrap();
    let coarser = curve.ratio(48.0, "4x6", 34.0, "4x6").unwrap();
    assert!(finer < 1.0 && coarser > 1.0);
    assert!(
        curve.ratio(16.0, "4x6", 34.0, "4x6").is_err(),
        "表的范围以外不外推"
    );
}

/// Status M 颗粒度 → 染料量颗粒度（胶片模型规格第 19.4 节）：VISION3 250D 三个通道净密度都是 1.0 处的
/// 染料量、σ_c；换回 Status M 等于原来的；三层独立解不出来（方差为负）时报错。
#[test]
fn status_m_granularity_to_dye() {
    let (datasheets, _) = repository();
    let sheet = Sheet::load(&datasheets, "kodak-vision3-250d-5207").unwrap();
    let dyes = sheet_dyes(&sheet).unwrap();
    let sigma_m = [5.38e-3, 6.31e-3, 13.41e-3];
    let n = grain::from_status_m(&dyes, [1.0; 3], sigma_m, [0.9; 3]).unwrap();
    eprintln!(
        "250D 净密度 1.0：c = {:.3?}，σ_c × 1000 = {:.2?}",
        n.c,
        n.sigma.map(|s| 1e3 * s)
    );
    for (value, expected) in n.c.iter().zip([1.081, 0.941, 1.001]) {
        assert!((value - expected).abs() < 5e-3, "{value} {expected}");
    }
    for (value, expected) in n.sigma.iter().zip([6.32e-3, 7.35e-3, 15.13e-3]) {
        assert!((value - expected).abs() < 2e-5, "{value} {expected}");
    }
    let products = spectral::products(&spektrum_core::densitometry::STATUS_M);
    for k in 0..3 {
        let g = grain::density_gradient(&products[k], &dyes, n.c);
        let back = (0..3)
            .map(|j| (g[j] * n.sigma[j]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!((back - sigma_m[k]).abs() < 1e-12);
    }
    let err = grain::from_status_m(&dyes, [1.0; 3], [1e-4, 6e-3, 13e-3], [0.9; 3]).unwrap_err();
    assert!(err.to_string().contains("方差"), "{err}");
}

#[test]
fn dates() {
    assert_eq!(civil_date(0), "1970-01-01");
    assert_eq!(civil_date(19_723), "2024-01-01");
    assert_eq!(civil_date(20_780), "2026-11-23");
    assert_eq!(number(-0.000_000_4), "0.000000");
    assert_eq!(number(-0.25), "-0.250000");
}
