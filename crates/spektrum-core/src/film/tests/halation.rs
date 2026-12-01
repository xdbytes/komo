//! 片基反射光晕（胶片模型规格第 19.2 节，D-43）的 f64 参考检查：高光软阈值 ψ、跨卷增益 g(u)、平场不变、
//! 小亮点保留（两组统计）、强度的跨卷行为。GPU 的逐级对比在 `gpu.rs`（`spatial_dir_grain_stages_match_reference`
//! 等），缓存与分块零接缝在 `chain/tests.rs`。

use super::data;
use crate::display_encode::reference::uniform01;
use crate::film::reference::{self, FilmParams, halation_stats_of};
use crate::film::spatial::{self, halation_gain, halation_source};
use crate::film::{FilmModel, FilmStock, MIDDLE_GRAY};
use crate::input_transform::reference::{HalationStats, halation_stats};
use crate::pipeline::Size;

/// 规格 19.2 的精度表：任意均匀色块在任意光晕下的输出和光晕 0 的差。
const MAX_FLAT_FIELD_ERROR: f64 = 1e-12;

#[test]
fn halation_source_values_and_smoothness() {
    // 阈值以下恒为 0。
    for v in [-1.0, 0.0, 0.18, 0.45, 0.48] {
        assert_eq!(halation_source(v), 0.0, "{v}");
    }
    // 规格的典型数值。
    for (v, expected) in [(0.65, 0.045), (1.0, 0.632), (1.8, 2.575)] {
        let psi = halation_source(v);
        eprintln!("ψ({v}) = {psi:.4}（规格 {expected}）");
        assert!((psi - expected).abs() < 1e-3, "{v}: {psi}");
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
    // 严格递增。
    let mut last = 0.0;
    for n in 1..=4000 {
        let v = t + f64::from(n) * 1e-3;
        let psi = halation_source(v);
        assert!(psi > last, "{v}");
        last = psi;
    }
}

/// 规格 19.2：跨卷增益 g(u)——0 关闭，默认 25 区分背层（C-41 0.144–0.18、E-6 与黑白 0.045、VISION3 与
/// Kodachrome 0.018），100 时全库都到 g_max = 1.3；随滑块单调递增。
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
        seen.push((stock.id.clone(), g25, g(50.0), g(75.0)));
    }
    for (id, g25, g50, g75) in &seen {
        eprintln!("{id}：g(25) {g25:.4}，g(50) {g50:.3}，g(75) {g75:.3}");
    }
    assert!(seen.len() >= 25, "{}", seen.len());
}

/// `negative.wgsl` 里 ψ 的三个常数和 `spatial.rs` 逐位相同（f32）。
#[test]
fn halation_wgsl_constants_match_reference() {
    let source = crate::film::gpu::NEGATIVE_SHADER_SOURCE;
    for (name, value) in [
        ("HALATION_THRESHOLD", spatial::HALATION_THRESHOLD),
        ("HALATION_KNEE", spatial::HALATION_KNEE),
        ("HALATION_COMPENSATION", spatial::HALATION_COMPENSATION),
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
        ("Portra 400 → Supra Endura", data::default_pair().clone()),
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
                grain: 0.0,
                ..FilmParams::default()
            };
            let off = reference::apply_image(&model, &base, size, &pixels);
            for halation in [25.0, 50.0, 100.0] {
                let on =
                    reference::apply_image(&model, &FilmParams { halation, ..base }, size, &pixels);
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

/// 一块 3 × 3 格（每格 `cell` 像素）的原图，返回光晕统计得到的 ψ 总量对“原图逐像素取 ψ 再平均”的比例。
/// 颜色是中性的，ψ 直接作用在值上（光晕源的定义里 E_R 对中性色就是这个值的倍数）。
fn retained_fraction(cell: u32, pixels: &[f64]) -> f64 {
    let source = Size::new(3 * cell, 3 * cell);
    let grid = Size::new(3, 3);
    let rgb: Vec<[f64; 3]> = pixels.iter().map(|&v| [v; 3]).collect();
    let stats: HalationStats = halation_stats(
        &rgb,
        &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        source,
        grid,
    );
    let from_stats: f64 = stats
        .hi
        .iter()
        .zip(&stats.lo)
        .map(|(hi, lo)| hi[3] * halation_source(hi[0]) + (1.0 - hi[3]) * halation_source(lo[0]))
        .sum();
    let per_pixel: f64 =
        pixels.iter().map(|&v| halation_source(v)).sum::<f64>() / f64::from(cell * cell);
    from_stats / per_pixel
}

/// 圆形亮点（直径 `diameter` px，中心 `(cx, cy)`）。`samples` = 1 时像素中心落在圆里就是亮点的值（硬边、截顶），
/// 大于 1 时按 `samples²` 超采样的覆盖率混进背景（软边）。
fn spot(
    cell: u32,
    diameter: f64,
    (cx, cy): (f64, f64),
    value: f64,
    background: f64,
    samples: u32,
) -> Vec<f64> {
    let n = 3 * cell;
    let r2 = diameter * diameter / 4.0;
    let m = f64::from(samples);
    (0..n * n)
        .map(|i| {
            let (x, y) = (f64::from(i % n), f64::from(i / n));
            let mut hit = 0;
            for sy in 0..samples {
                for sx in 0..samples {
                    let px = x + (f64::from(sx) + 0.5) / m - cx;
                    let py = y + (f64::from(sy) + 0.5) / m - cy;
                    if px * px + py * py <= r2 {
                        hit += 1;
                    }
                }
            }
            let coverage = f64::from(hit) / (m * m);
            background + (value - background) * coverage
        })
        .collect()
}

/// 规格 19.2 精度表“小亮点保留”（审计第 1 条）：24 MP 尺度（一格 12 px）上直径 3 / 6 / 12 px 的截顶亮点
/// （背景 0.02，3 × 3 格里随机落点 40 次），光晕统计得到的 ψ 总量对“原图逐像素取 ψ 再平均”不低于
/// 0.65 / 0.80 / 0.90；直边、格内渐变、纹理亮区在 0.85–1.10 之间。
#[test]
fn small_highlights_keep_their_halation_source() {
    const CELL: u32 = 12;
    let place = |n: u32, salt: u32| {
        // 亮点整个落在 3 × 3 格里。
        let span = f64::from(3 * CELL);
        (
            4.0 + (span - 8.0) * uniform01(n * 2 + salt),
            4.0 + (span - 8.0) * uniform01(n * 2 + 1 + salt),
        )
    };
    for (diameter, value, minimum, label) in [
        (3.0, 1.0, 0.65, "JPEG 截顶 3 px"),
        (6.0, 1.0, 0.80, "JPEG 截顶 6 px"),
        (12.0, 1.0, 0.90, "JPEG 截顶 12 px"),
        (3.0, 4.0, 0.60, "RAW 4.0 3 px"),
        (6.0, 4.0, 0.85, "RAW 4.0 6 px"),
    ] {
        // 软边（按 16 × 16 超采样的面积覆盖率）：硬边的亮点每格只有两种值，两组统计正好是 1。
        let (mut worst, mut sum) = (f64::INFINITY, 0.0);
        for n in 0..40 {
            let at = place(n, (diameter * 100.0) as u32 + (value * 10.0) as u32);
            let ratio = retained_fraction(CELL, &spot(CELL, diameter, at, value, 0.02, 16));
            worst = worst.min(ratio);
            sum += ratio;
        }
        eprintln!(
            "小亮点保留（{label}）：最差 {worst:.3}，平均 {:.3}，下限 {minimum}",
            sum / 40.0
        );
        assert!(worst >= minimum, "{label}: {worst}");
    }
    // 直边 1.0 / 0.2（随机角度）。
    let n = 3 * CELL;
    let mut worst_edge = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..40u32 {
        let angle = std::f64::consts::TAU * uniform01(k + 900);
        let (nx, ny) = (angle.cos(), angle.sin());
        let offset = f64::from(n) * (0.35 + 0.3 * uniform01(k + 950));
        let pixels: Vec<f64> = (0..n * n)
            .map(|i| {
                let (x, y) = (f64::from(i % n) + 0.5, f64::from(i / n) + 0.5);
                let d = (x - f64::from(n) / 2.0) * nx
                    + (y - f64::from(n) / 2.0) * ny
                    + f64::from(n) / 2.0;
                if d < offset { 1.0 } else { 0.2 }
            })
            .collect();
        let r = retained_fraction(CELL, &pixels);
        worst_edge = (worst_edge.0.min(r), worst_edge.1.max(r));
    }
    // 格内渐变 0.3 → 1.0、纹理亮区（每像素均匀随机）。
    let ramp: Vec<f64> = (0..n * n)
        .map(|i| 0.3 + 0.7 * (f64::from(i % CELL) + 0.5) / f64::from(CELL))
        .collect();
    let texture = |lo: f64, hi: f64, salt: u32| -> Vec<f64> {
        (0..n * n)
            .map(|i| lo + (hi - lo) * uniform01(i + salt))
            .collect()
    };
    let cases = [
        ("直边 1.0 / 0.2（最差）", worst_edge.0),
        ("直边 1.0 / 0.2（最高）", worst_edge.1),
        ("格内渐变 0.3 → 1.0", retained_fraction(CELL, &ramp)),
        (
            "纹理 0.4–0.9",
            retained_fraction(CELL, &texture(0.4, 0.9, 7_000)),
        ),
        (
            "纹理 0.7–1.0",
            retained_fraction(CELL, &texture(0.7, 1.0, 8_000)),
        ),
        (
            "均匀 0.9",
            retained_fraction(CELL, &vec![0.9; (n * n) as usize]),
        ),
    ];
    for (label, ratio) in cases {
        eprintln!("光晕源保留（{label}）：{ratio:.3}（要求 0.85–1.10）");
        assert!((0.85..=1.10).contains(&ratio), "{label}: {ratio}");
    }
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
        grain: 0.0,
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
    assert_eq!(glow(portra, 0.0, ring), 0.0);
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
        grain: 0.0,
        ..FilmParams::default()
    };
    let base = FilmParams { halation: 0.0, ..p };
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

/// 光晕统计按原图算：原图比渲染尺寸大时，`trace_negative_image_with_stats` 用的统计和 `halation_stats_of`（把渲染
/// 尺寸的像素当原图）不同，但两者的网格一样大。
#[test]
fn stats_grid_follows_render_size() {
    let size = Size::new(700, 420);
    let pixels = vec![[0.5; 3]; size.pixels() as usize];
    let stats = halation_stats_of(size, &pixels);
    assert_eq!(stats.size, spatial::halation_size(size));
    assert_eq!(stats.size, Size::new(512, 307));
}
