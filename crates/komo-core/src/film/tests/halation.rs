//! 片基反射光晕（胶片模型规格第 19.2 节，D-43）的 f64 参考检查：单段光滑高光软阈值 ψ、
//! 单段光滑跨卷增益 g(u)、平场不变、网格面积平均能量守恒、强度的跨卷行为。GPU 的逐级对比在
//! `gpu.rs`（`spatial_dir_grain_stages_match_reference` 等），缓存与分块零接缝在 `chain/tests.rs`。

use super::data;
use crate::film::reference::{self, FilmParams, halation_input_of};
use crate::film::spatial::{self, halation_gain, halation_source};
use crate::film::{FilmModel, FilmStock, MIDDLE_GRAY};
use crate::pipeline::Size;

/// 规格 19.2 的精度表：任意均匀色块在任意光晕下的输出和光晕 0 的差。
const MAX_FLAT_FIELD_ERROR: f64 = 1e-12;

#[test]
fn halation_source_values_and_smoothness() {
    // 阈值以下恒为 0。
    for v in [-1.0, 0.0, 0.18, 0.45, 0.48] {
        assert_eq!(halation_source(v), 0.0, "{v}");
    }
    // 规格的典型数值（截顶白 v = 1.0 对齐原定稿 0.632）。
    for (v, expected) in [
        (0.65, 0.0720),
        (1.0, 0.6377),
        (1.8, 1.4369),
        (2.0, 1.5612),
        (4.0, 2.3181),
        (100.0, 5.5717),
    ] {
        let psi = halation_source(v);
        eprintln!("ψ({v}) = {psi:.4}（规格 {expected:.4}）");
        assert!((psi - expected).abs() < 1e-4, "{v}: {psi}");
    }
    // 阈值处 C²：ψ、ψ′、ψ″ 都从 0 连续起步（ψ″ 随 q 线性趋于 0）。
    let t = spatial::HALATION_THRESHOLD;
    let second = |q: f64| {
        let e = q * 0.1;
        (halation_source(t + q + e) - 2.0 * halation_source(t + q) + halation_source(t + q - e))
            / (e * e)
    };
    let (s1, s2) = (second(1e-3), second(1e-4));
    assert!(s2.abs() <= 0.12 * s1.abs(), "ψ″：{s1} {s2}");
    // 严格递增（一直到过曝约 9 档）。
    let mut last = 0.0;
    for n in 1..=50_000 {
        let v = t + f64::from(n) * 1e-2;
        let psi = halation_source(v);
        assert!(psi > last, "{v}");
        last = psi;
    }
    // 截顶白以上每多一档增量单调递减并渐近收敛至 ln 2。
    let step = |a: f64| halation_source(2.0 * a) - halation_source(a);
    assert!(step(4.0) < step(2.0) && step(2.0) < step(1.0));
    assert!((step(1024.0) - std::f64::consts::LN_2).abs() < 1e-3);
}

/// 规格 19.2：跨卷增益 g(u)——单段光滑幂函数，0 关闭，默认 25 精确过本卷背层锚点
/// （C-41 0.144–0.18、E-6 与黑白 0.045、VISION3 与 Kodachrome 0.018），100 精确到 g_max = 1.3；
/// 全程单调递增且在默认点 u₀ = 0.25 处 C¹ 光滑无折点。
#[test]
fn halation_gain_per_backing() {
    let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for entry in std::fs::read_dir(&films).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "toml")
            && path.file_name().unwrap() != "stocks.toml"
        {
            stocks.push(FilmStock::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap());
        }
    }
    stocks.sort_by(|a, b| a.id.cmp(&b.id));
    let mut seen = Vec::new();
    for stock in stocks.iter().filter(|s| s.kind.is_camera_film()) {
        let weight = stock.spatial.expect("相机胶片有空间参数").halation_weight[0];
        let g = |h: f64| halation_gain(h, weight);
        assert_eq!(g(0.0), 0.0);
        assert!(
            (g(100.0) - spatial::HALATION_MAX_GAIN).abs() < 1e-12,
            "{}",
            stock.id
        );
        let mut last = 0.0;
        for h in 1..=100 {
            let v = g(f64::from(h));
            assert!(v > last, "{} 在 {h} 不递增", stock.id);
            last = v;
        }
        let g25 = g(25.0);
        let expected = match stock.kind {
            crate::film::StockKind::Negative if weight > 0.02 => {
                (0.144 - 1e-12..=0.18 + 1e-12).contains(&g25)
            }
            crate::film::StockKind::Negative => (g25 - 0.018).abs() < 1e-12,
            crate::film::StockKind::Reversal if weight < 0.005 => (g25 - 0.018).abs() < 1e-12,
            _ => (g25 - 0.045).abs() < 1e-12,
        };
        assert!(expected, "{}：g(25) = {g25}", stock.id);
        // u₀ = 0.25 处 C¹ 连续（无分段折点）。
        let eps = 1e-4;
        let left = (g(25.0) - g(25.0 - eps)) / eps;
        let right = (g(25.0 + eps) - g(25.0)) / eps;
        assert!(
            (right - left).abs() <= 1e-4 * right.abs().max(1e-6),
            "{} 在 h=25 处导数不连续：左 {left} 右 {right}",
            stock.id
        );
        seen.push((stock.id.clone(), g25, g(50.0), g(75.0)));
    }
    for (id, g25, g50, g75) in &seen {
        eprintln!("{id}：g(25) {g25:.4}，g(50) {g50:.3}，g(75) {g75:.3}");
    }
    assert_eq!(seen.len(), 21, "{}", seen.len());
    // 权重为 0 时恒关闭。
    assert_eq!(halation_gain(100.0, 0.0), 0.0);
}

/// `negative.wgsl` 里 ψ 的两个常数和 `spatial.rs` 逐位相同（f32）。
#[test]
fn halation_wgsl_constants_match_reference() {
    let source = crate::film::gpu::NEGATIVE_SHADER_SOURCE;
    for (name, value) in [
        ("HALATION_THRESHOLD", spatial::HALATION_THRESHOLD),
        ("HALATION_SCALE", spatial::HALATION_SCALE),
    ] {
        let decl = format!("const {name}: f32 = ");
        let start = source
            .find(&decl)
            .unwrap_or_else(|| panic!("找不到 {name}"))
            + decl.len();
        let end = start + source[start..].find(';').unwrap();
        let parsed: f32 = source[start..end].trim().parse().unwrap();
        assert_eq!(parsed.to_bits(), (value as f32).to_bits(), "{name}");
    }
}

/// 代表几条路径的模型。
fn models() -> Vec<(&'static str, FilmModel)> {
    let vision = FilmModel::build(data::vision3_500t(), data::vision_2383()).unwrap();
    vec![
        ("Portra 400 → Portra Endura", data::default_pair().clone()),
        (
            "Portra 400 底片直扫",
            data::portra_direct_scan_standard().clone(),
        ),
        ("VISION3 500T → 2383", vision),
        ("Velvia 50", data::velvia50_model().clone()),
        ("Tri-X → MG V RC", data::tri_x_rc_model().clone()),
    ]
}

/// 规格 19.2 精度表“平场不变”：任意均匀色块（截顶白 1.0、0.9、过曝 2 档的肤色与中灰、饱和色）在任意光晕下的
/// f64 输出和光晕 0 相同（< 1e-12）——只加溢出，大面积均匀区 H = ψ。
#[test]
fn flat_fields_are_unchanged_by_halation() {
    let size = Size::new(96, 64);
    let skin = [0.45, 0.32, 0.25];
    let patches: [(&str, [f64; 3], f64); 6] = [
        ("截顶白 1.0", [1.0; 3], 0.0),
        ("白墙 0.9", [0.9; 3], 0.0),
        ("浅肤色 +2 档", skin, 2.0),
        ("中灰 +2 档", [MIDDLE_GRAY; 3], 2.0),
        ("饱和红", [1.5, 0.05, 0.03], 0.0),
        ("亮天空 +1 档", [0.35, 0.55, 0.9], 1.0),
    ];
    let mut worst = 0.0f64;
    for (label, model) in models() {
        for (name, color, exposure) in patches {
            let pixels = vec![color; size.pixels() as usize];
            let base = FilmParams {
                exposure,
                halation: 0.0,
                grain: crate::film::Grain::off(),
                ..FilmParams::default()
            };
            let off = reference::apply_image(&model, &base, size, &pixels);
            for halation in [25.0, 50.0, 100.0] {
                let on = reference::apply_image(
                    &model,
                    &FilmParams {
                        halation,
                        ..base.clone()
                    },
                    size,
                    &pixels,
                );
                let diff = on
                    .iter()
                    .zip(&off)
                    .flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs()))
                    .fold(0.0, f64::max);
                worst = worst.max(diff);
                assert!(
                    diff < MAX_FLAT_FIELD_ERROR,
                    "{label} {name} 光晕 {halation}：差 {diff:e}"
                );
            }
        }
    }
    eprintln!("平场不变：均匀色块加光晕前后最大差 {worst:.2e}（阈值 {MAX_FLAT_FIELD_ERROR:.0e}）");
}

/// 亮点周围一圈（距中心 `ring` px）的红通道输出抬高多少（光晕 `halation` 对 0），输出是工作空间线性 RGB。
fn glow(model: &FilmModel, halation: f64, ring: u32) -> f64 {
    let size = Size::new(160, 120);
    let (cx, cy) = (80i64, 60i64);
    let pixels: Vec<[f64; 3]> = (0..size.pixels())
        .map(|i| {
            let (x, y) = ((i % 160) as i64, (i / 160) as i64);
            if (x - cx).pow(2) + (y - cy).pow(2) <= 16 {
                [2.0; 3]
            } else {
                [0.02; 3]
            }
        })
        .collect();
    let base = FilmParams {
        halation: 0.0,
        grain: crate::film::Grain::off(),
        ..FilmParams::default()
    };
    let off = reference::apply_image(model, &base, size, &pixels);
    let on = reference::apply_image(model, &FilmParams { halation, ..base }, size, &pixels);
    let index = (cy as u32 * size.width + cx as u32 + ring) as usize;
    on[index][0] - off[index][0]
}

/// 规格 19.2 精度表“发射源与强度”：h = 0 时完全关闭；h = 25 时 VISION3 极弱而 C-41 克制可见；h = 75~100 时
/// VISION3 与 C-41 都明显出晕，且暖（红多于蓝）；黑白严格 R = G = B。
#[test]
fn halation_strength_follows_backing() {
    let portra = data::default_pair();
    let vision = FilmModel::build(data::vision3_500t(), data::vision_2383()).unwrap();
    let ring = 6;
    let (p25, p75, p100) = (
        glow(portra, 25.0, ring),
        glow(portra, 75.0, ring),
        glow(portra, 100.0, ring),
    );
    let (v25, v75, v100) = (
        glow(&vision, 25.0, ring),
        glow(&vision, 75.0, ring),
        glow(&vision, 100.0, ring),
    );
    eprintln!(
        "亮点外 {ring} px 的红通道抬高：Portra 400 25 / 75 / 100 = {p25:.4} / {p75:.4} / {p100:.4}；VISION3 500T = {v25:.4} / {v75:.4} / {v100:.4}"
    );
    // h = 0：增益全是 0，负片环节不算光晕源、低频图全是 0。
    let zero = FilmParams {
        halation: 0.0,
        ..FilmParams::default()
    };
    assert_eq!(reference::halation_gain(portra, &zero), [0.0; 3]);
    let spot_image: Vec<[f64; 3]> = (0..64 * 48)
        .map(|i| {
            if i == 24 * 64 + 32 {
                [4.0; 3]
            } else {
                [0.02; 3]
            }
        })
        .collect();
    let trace = reference::trace_negative_image(portra, &zero, Size::new(64, 48), &spot_image);
    assert!(
        trace
            .halation_source
            .iter()
            .chain(&trace.halation_e)
            .all(|s| *s == [0.0; 3]),
        "光晕 0 时不该算光晕源"
    );
    assert!(p25 > 0.0 && v25 > 0.0);
    assert!(v25 < 0.25 * p25, "默认档 VISION3 应明显比 C-41 弱");
    assert!(v75 > 4.0 * v25 && p75 > 2.0 * p25, "拉高后都应明显变强");
    assert!(v100 > 0.5 * p100, "拉满时全库都能拉出明显光晕");
    // 暖：红多于蓝（c_ref 的蓝层为 0）。
    let size = Size::new(160, 120);
    let pixels: Vec<[f64; 3]> = (0..size.pixels())
        .map(|i| {
            let (x, y) = ((i % 160) as i64 - 80, (i / 160) as i64 - 60);
            if x * x + y * y <= 16 {
                [2.0; 3]
            } else {
                [0.02; 3]
            }
        })
        .collect();
    let p = FilmParams {
        halation: 80.0,
        grain: crate::film::Grain::off(),
        ..FilmParams::default()
    };
    let base = FilmParams {
        halation: 0.0,
        ..p.clone()
    };
    let on = reference::apply_image(portra, &p, size, &pixels);
    let off = reference::apply_image(portra, &base, size, &pixels);
    let i = (60 * 160 + 86) as usize;
    assert!(on[i][0] - off[i][0] > on[i][2] - off[i][2], "光晕应偏暖");
    // 黑白：单色光晕，逐位 R = G = B。
    let bw = data::tri_x_rc_model();
    for rgb in reference::apply_image(bw, &p, size, &pixels) {
        assert!(rgb[0] == rgb[1] && rgb[1] == rgb[2]);
    }
}

/// `halation_input_of` 复用输入转换面积平均：≤ 512 px 原样通过，> 512 px 缩到 `halation_size` 且全图均值守恒。
#[test]
fn halation_input_downsamples_with_exact_mean() {
    let size = Size::new(700, 420);
    let pixels: Vec<[f64; 3]> = (0..size.pixels() as u32)
        .map(|i| {
            let x = (i % size.width) as f64 / f64::from(size.width);
            let y = (i / size.width) as f64 / f64::from(size.height);
            [x * 2.0, y * 1.2, 0.3 + 0.5 * x * y]
        })
        .collect();
    let (grid, down) = halation_input_of(size, &pixels);
    assert_eq!(grid, Size::new(512, 307));
    assert_eq!(down.len() as u64, grid.pixels());
    for k in 0..3 {
        let src_mean = pixels.iter().map(|p| p[k]).sum::<f64>() / pixels.len() as f64;
        let dst_mean = down.iter().map(|p| p[k]).sum::<f64>() / down.len() as f64;
        assert!(
            (src_mean - dst_mean).abs() < 1e-12,
            "通道 {k} 均值不守恒：{src_mean} vs {dst_mean}"
        );
    }
}
