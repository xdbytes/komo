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
        34,
        "当前仓库含 16 款负片、7 款彩色正片（Velvia 50、Provia 100F、Astia 100F、Velvia 100、Ektachrome E100、Ektachrome E100VS、Kodachrome 64）、6 款印放介质、3 款黑白负片（Tri-X 400、T-Max 100、T-Max 400）和 2 款黑白相纸（Multigrade V RC、Multigrade FB Warmtone）"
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

/// Portra 400 的 C-41 有色成色剂色罩抵消拆分（胶片模型规格第 12、24.1 节，修订 D-31）：
/// 验证拟合残差、消耗系数 θ_C / θ_M、中灰严格守恒（< 1e-12）与青层向绿区副吸收抵消。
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
    let neutral_curve = portra
        .curve("spectral_dye_density", "midscale_neutral")
        .unwrap();
    let dmin_curve = portra
        .curve("spectral_dye_density", "minimum_density")
        .unwrap();
    let result = split::split(neutral_curve, dmin_curve, &templates).unwrap();
    assert!(
        (result.rms - 0.0171).abs() < 0.0005,
        "Portra 400 C-41 色罩拆分中灰 RMS 应约 0.0171，实际 {}",
        result.rms
    );
    assert!(
        (result.theta[0] - 0.176).abs() < 0.005 && (result.theta[1] - 0.080).abs() < 0.005,
        "Portra 400 θ 应约 [0.176, 0.080]，实际 {:?}",
        result.theta
    );
    assert_eq!(result.range.map(spectral::lambda), [400.0, 700.0]);
    for i in result.range[0]..=result.range[1] {
        let lambda = spectral::lambda(i);
        let sum: f64 = result.dyes.iter().map(|d| d[i]).sum();
        let neutral = at(neutral_curve, lambda) - at(dmin_curve, lambda);
        assert!(
            (sum - neutral).abs() < 1e-12,
            "{lambda} nm 按比例分配并扣除色罩后三条之和必须严格等于中灰净光谱"
        );
    }
    // 扣除色罩后，青染料在绿区（540 nm）显著低于旧版正向副吸收，且三条染料峰值落在合理波段。
    let peaks: [f64; 3] = std::array::from_fn(|j| {
        let idx = (0..COUNT)
            .max_by(|&a, &b| result.dyes[j][a].total_cmp(&result.dyes[j][b]))
            .unwrap();
        spectral::lambda(idx)
    });
    assert!(
        (695.0..=720.0).contains(&peaks[0])
            && (535.0..=555.0).contains(&peaks[1])
            && (440.0..=460.0).contains(&peaks[2]),
        "Portra 400 净染料主峰位置异常：{peaks:?}"
    );
}

/// 规格第 12.3、24.1 节（修订 D-31）：VISION3 250D / 200T / 500T“藏起来再拆回来”物理盲拆验证。
/// 用无色罩的 Endura Premier 作为模板，仅从 VISION3 自有的 midscale_neutral 与 minimum_density 拆出
/// 净染料，印至 Endura Premier 与真三条染料的 L2–L5 输出对比 ΔE00。
#[test]
fn vision3_blind_split_matches_spec() {
    use spektrum_core::film::reference::{curve_lookup, print_exposure, print_offsets, scan};

    let (datasheets, films) = repository();
    let endura_sheet = Sheet::load(&datasheets, "kodak-endura-premier-e4070").unwrap();
    let templates = ["cyan", "magenta", "yellow"].map(|name| {
        endura_sheet
            .curve("spectral_dye_density", name)
            .unwrap()
            .clone()
    });
    let paper = FilmStock::from_toml(
        &std::fs::read_to_string(films.join("kodak-endura-premier.toml")).unwrap(),
    )
    .unwrap();

    for (stock_id, sheet_id) in [
        ("kodak-vision3-250d", "kodak-vision3-250d-5207"),
        ("kodak-vision3-200t", "kodak-vision3-200t-5213"),
        ("kodak-vision3-500t", "kodak-vision3-500t-5219"),
    ] {
        let sheet = Sheet::load(&datasheets, sheet_id).unwrap();
        let split_res = split::split(
            sheet
                .curve("spectral_dye_density", "midscale_neutral")
                .unwrap(),
            sheet
                .curve("spectral_dye_density", "minimum_density")
                .unwrap(),
            &templates,
        )
        .unwrap();
        let real_stock = FilmStock::from_toml(
            &std::fs::read_to_string(films.join(format!("{stock_id}.toml"))).unwrap(),
        )
        .unwrap();
        let mut blind_stock = real_stock.clone();
        blind_stock.dye = split_res.dyes.map(normalize_peak);

        let m_real = FilmModel::build(&real_stock, &paper).unwrap();
        let m_blind = FilmModel::build(&blind_stock, &paper).unwrap();
        let w_real = scan(&m_real, [0.0; 3]).xyz;
        let w_blind = scan(&m_blind, [0.0; 3]).xyz;
        let o_real = print_offsets(&m_real, &Default::default());
        let o_blind = print_offsets(&m_blind, &Default::default());
        let render_lab = |m: &FilmModel, o: [f64; 3], w: [f64; 3], lh: [f64; 3]| {
            let c = curve_lookup(&m.negative_curve, lh);
            let lhp = print_exposure(m, o, c);
            let p = curve_lookup(&m.optical().unwrap().paper_curve, lhp);
            lab(scan(m, p).xyz, w)
        };
        let x_ref = m_real.log_h_ref;
        let mut gray_max = 0.0f64;
        for step in 0..=35 {
            let x = x_ref - 1.5 + 0.1 * f64::from(step);
            let de = delta_e00(
                render_lab(&m_real, o_real, w_real, [x; 3]),
                render_lab(&m_blind, o_blind, w_blind, [x; 3]),
            );
            gray_max = gray_max.max(de);
        }
        let mut color_des = Vec::new();
        for center in [-1.0, -0.5, 0.0, 0.5, 1.0, 1.5] {
            for r in -3..=3 {
                for g in -3..=3 {
                    for b in -3..=3 {
                        let lh = [
                            x_ref + center + 0.2 * f64::from(r),
                            x_ref + center + 0.2 * f64::from(g),
                            x_ref + center + 0.2 * f64::from(b),
                        ];
                        color_des.push(delta_e00(
                            render_lab(&m_real, o_real, w_real, lh),
                            render_lab(&m_blind, o_blind, w_blind, lh),
                        ));
                    }
                }
            }
        }
        color_des.sort_by(f64::total_cmp);
        let mean = color_des.iter().sum::<f64>() / color_des.len() as f64;
        let p95 = color_des[(color_des.len() as f64 * 0.95) as usize];
        eprintln!(
            "VISION3 盲拆 {stock_id}：rms={:.4} theta={:?} gray_max={gray_max:.2} mean={mean:.2} p95={p95:.2}",
            split_res.rms, split_res.theta
        );
        assert!(
            gray_max <= 0.50,
            "{stock_id} 灰阶盲拆 ΔE00 超限：{gray_max}"
        );
        assert!(mean <= 2.66, "{stock_id} 颜色盲拆均值超限：{mean}");
        assert!(p95 <= 6.62, "{stock_id} 颜色盲拆 p95 超限：{p95}");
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
