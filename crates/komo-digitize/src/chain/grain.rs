//! 成片域双尺度结构颗粒校验（D-50，规格第 19.4 节，v2 定稿）与 v4 胶片包颗粒元数据跨品牌锚点检查。
//!
//! 颗粒已由 L2 负片染料域迁至 `PrintStage` 末尾的线性 Rec.2020 成片域（全局统一 `Kodak VISION3 250D`
//! @ 135 基准）。本模块验证：
//! - [`post_print_grain`]：18% 中灰基准量级、纯黑/纯白零颗粒、HDR 保护、三区影调分布、双尺度相关系数顺序、
//!   UX-06 降采样一致性与黑白严格单色；
//! - [`cross_brand_granularity`]：保留 v4 胶片包 `granularity` 元数据的跨品牌一致性防回归检查。

use std::collections::BTreeMap;

use komo_core::film::grain::{
    self, Grain, GrainConfig, GrainRoughness, GrainSize, apply_grain, luma_to_t, rec2020_luma,
};
use komo_core::film::spectral::COUNT;
use komo_core::film::{FilmStock, spectral_density};
use komo_core::pipeline::Size;

use super::{Outcome, Pair, measured};
use crate::pack::grain::{Dyes, at_visual_density, visual_product};

fn mean_std(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
    (mean, variance.sqrt())
}

fn corr(a: &[f64], b: &[f64]) -> f64 {
    let (ma, sa) = mean_std(a);
    let (mb, sb) = mean_std(b);
    if sa == 0.0 || sb == 0.0 {
        return 0.0;
    }
    let cov = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (x - ma) * (y - mb))
        .sum::<f64>()
        / a.len() as f64;
    cov / (sa * sb)
}

fn box_downsample_2d(src: &[f64], w: usize, h: usize, factor: usize) -> Vec<f64> {
    let ow = w / factor;
    let oh = h / factor;
    let inv = 1.0 / (factor * factor) as f64;
    let mut out = vec![0.0; ow * oh];
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = 0.0;
            for dy in 0..factor {
                for dx in 0..factor {
                    sum += src[(oy * factor + dy) * w + (ox * factor + dx)];
                }
            }
            out[oy * ow + ox] = sum * inv;
        }
    }
    out
}

/// D-50 成片域双尺度结构颗粒第三层校验（全局统一模型）。
pub fn post_print_grain() -> Outcome {
    let cfg = GrainConfig::default();
    let full_size = Size::new(8256, 5504);
    let tile = Size::new(512, 64);
    let grain = Grain::default(); // Weak + Small

    let patch = |lstar: f64| -> (f64, f64, f64) {
        let y = grain::t_to_luma(lstar / 100.0);
        let src = vec![[y; 3]; tile.pixels() as usize];
        let out = apply_grain(&src, full_size, [100, 100], tile, grain, false, &cfg, 0);
        let l: Vec<f64> = out
            .iter()
            .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
            .collect();
        let (mean, std) = mean_std(&l);
        let w = tile.width as usize;
        let h = tile.height as usize;
        let mut a = Vec::with_capacity((w - 1) * h);
        let mut b = Vec::with_capacity((w - 1) * h);
        for row in 0..h {
            for col in 0..w - 1 {
                a.push(l[row * w + col]);
                b.push(l[row * w + col + 1]);
            }
        }
        (mean, std, corr(&a, &b))
    };

    let (_, s_blk, _) = patch(0.0);
    let (_, s_sh, r1_sh) = patch(20.0);
    let (_, s_mid, r1_mid) = patch(50.0);
    let (_, s_hi, r1_hi) = patch(85.0);
    let (_, s_wht, _) = patch(100.0);

    // 18% 中灰（L* ≈ 49.5）基准量级：对照阶段 0 定稿（45 MP Weak + Small 约 1.4–1.6 L*）
    let (mid_y_mean, mid_y_std, _) = patch(luma_to_t(0.18) * 100.0);
    let mid_expected_shift = (mid_y_mean - luma_to_t(0.18) * 100.0).abs();

    // HDR > 1.0 原样保留
    let hdr = vec![[1.4, 1.2, 1.1]; 16];
    let hdr_out = apply_grain(
        &hdr,
        full_size,
        [0, 0],
        Size::new(4, 4),
        grain,
        false,
        &cfg,
        0,
    );
    let hdr_exact = hdr_out == hdr;

    // 黑白严格单色
    let mono_src = vec![[0.18; 3]; 64 * 32];
    let mono_out = apply_grain(
        &mono_src,
        full_size,
        [0, 0],
        Size::new(64, 32),
        Grain {
            roughness: GrainRoughness::Strong,
            size: GrainSize::Large,
        },
        true,
        &cfg,
        0,
    );
    let mono_exact = mono_out.iter().all(|p| p[0] == p[1] && p[1] == p[2]);

    // UX-06 降采样一致性（Small / Medium / Large × factor 2 / 4）
    let mut worst_ux06_rel = 0.0f64;
    for grain_size in GrainSize::ALL {
        let g = Grain {
            roughness: GrainRoughness::Medium,
            size: grain_size,
        };
        for full_w in [8192u32, 4032u32] {
            for factor in [2usize, 4usize] {
                let f_tile = Size::new(512, 128);
                let f_size = Size::new(full_w, full_w * 2 / 3);
                let s_tile = Size::new(f_tile.width / factor as u32, f_tile.height / factor as u32);
                let s_size = Size::new(full_w / factor as u32, f_size.height / factor as u32);

                let f_out = apply_grain(
                    &vec![[0.18; 3]; f_tile.pixels() as usize],
                    f_size,
                    [0, 0],
                    f_tile,
                    g,
                    false,
                    &cfg,
                    0,
                );
                let f_l: Vec<f64> = f_out
                    .iter()
                    .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
                    .collect();
                let down =
                    box_downsample_2d(&f_l, f_tile.width as usize, f_tile.height as usize, factor);
                let s_out = apply_grain(
                    &vec![[0.18; 3]; s_tile.pixels() as usize],
                    s_size,
                    [0, 0],
                    s_tile,
                    g,
                    false,
                    &cfg,
                    0,
                );
                let s_l: Vec<f64> = s_out
                    .iter()
                    .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
                    .collect();
                let (_, sd) = mean_std(&down);
                let (_, ss) = mean_std(&s_l);
                worst_ux06_rel = worst_ux06_rel.max((sd / ss - 1.0).abs());
            }
        }
    }

    let passed = s_blk == 0.0
        && s_wht == 0.0
        && hdr_exact
        && mono_exact
        && (1.1..=1.9).contains(&mid_y_std)
        && mid_expected_shift <= 0.1
        && s_sh > s_mid
        && s_mid > s_hi * 2.0
        && r1_sh > r1_mid
        && r1_mid > r1_hi
        && worst_ux06_rel <= 0.04;

    Outcome {
        check: "post_print_grain",
        subject: "global-v2".into(),
        title: "成片域双尺度结构颗粒：45 MP Weak+Small 基准、三区影调分布、双尺度相关系数与 UX-06 缩放一致性（D-50，规格第 19.4 节）".into(),
        passed,
        limit: "纯黑/纯白 σ=0、HDR 原样、黑白 R=G=B、18% 中灰 σ_L*∈[1.1,1.9]、阴影>中灰>2×高光、r1 阴影>中灰>高光、UX-06 相对差 ≤ 4%".into(),
        measured: measured(&[
            ("black_std_lstar", s_blk),
            ("white_std_lstar", s_wht),
            ("shadow_20_std_lstar", s_sh),
            ("mid_50_std_lstar", s_mid),
            ("high_85_std_lstar", s_hi),
            ("mid_18pct_std_lstar", mid_y_std),
            ("mid_18pct_mean_shift", mid_expected_shift),
            ("r1_shadow_20", r1_sh),
            ("r1_mid_50", r1_mid),
            ("r1_high_85", r1_hi),
            ("ux06_max_rel_diff", worst_ux06_rel),
            ("hdr_exact", if hdr_exact { 1.0 } else { 0.0 }),
            ("mono_exact", if mono_exact { 1.0 } else { 0.0 }),
        ]),
        notes: vec![
            "D-50 起颗粒迁至 PrintStage 末尾线性 Rec.2020 成片域并全局统一（不再按胶片型号区分颗粒强弱与尺寸）。".into(),
        ],
    }
}

fn dyes(stock: &FilmStock) -> Dyes {
    if stock.kind.is_bw_negative() {
        return Dyes {
            dye: [[1.0; COUNT], [0.0; COUNT], [0.0; COUNT]],
            dmin: [0.0; COUNT],
        };
    }
    Dyes {
        dye: stock.dye,
        dmin: stock.dmin.unwrap_or([0.0; COUNT]),
    }
}

/// 规格第 25.3 节（Phase 3 / D-35 补充，方案 3B）：全库 16 款彩色负片 v4 胶片包在净视觉密度 1.0 处的
/// 等效 48 μm 视觉 RMS（×1000）跨品牌一致性检查（保留元数据防回归）。
pub fn cross_brand_granularity(pairs: &[Pair]) -> Outcome {
    use komo_core::film::reference::granularity_lookup;

    let vis_w = visual_product();
    let mut seen = BTreeMap::<String, f64>::new();
    for pair in pairs {
        if pair.negative.kind != komo_core::film::StockKind::Negative {
            continue;
        }
        if seen.contains_key(&pair.negative.id) {
            continue;
        }
        let d = dyes(&pair.negative);
        let Some(c0) = at_visual_density(&d, pair.model.negative_curve.values.iter(), 1.0) else {
            continue;
        };
        let spec = spectral_density(&d.dmin, &d.dye, c0);
        let den: f64 = (0..COUNT).map(|i| vis_w[i] * 10f64.powf(-spec[i])).sum();
        let grad: [f64; 3] = std::array::from_fn(|j| {
            (0..COUNT)
                .map(|i| vis_w[i] * 10f64.powf(-spec[i]) * d.dye[j][i])
                .sum::<f64>()
                / den
        });
        let sig = granularity_lookup(&pair.model.granularity, c0);
        let vis_rms = (0..3)
            .map(|j| (grad[j] * sig[j]).powi(2))
            .sum::<f64>()
            .sqrt()
            * 1000.0;
        seen.insert(pair.negative.id.clone(), vis_rms);
    }

    let get = |id: &str| seen.get(id).copied().unwrap_or(f64::NAN);
    let portra400_over_pro400h = get("kodak-portra-400") / get("fujicolor-pro-400h");
    let ultramax400_over_superia400 = get("kodak-ultramax-400") / get("fujicolor-superia-xtra-400");
    let portra160_over_pro160s = get("kodak-portra-160") / get("fujicolor-pro-160s");

    let within = |r: f64| (0.65..=1.45).contains(&r);
    let monotonic = get("kodak-ektar-100") < get("kodak-portra-160")
        && get("kodak-portra-160") < get("kodak-portra-400")
        && get("kodak-portra-400") < get("kodak-portra-800")
        && get("kodak-gold-200") < get("kodak-ultramax-400")
        && get("fujicolor-pro-160s") < get("fujicolor-pro-400h")
        && get("kodak-vision3-50d") < get("kodak-vision3-250d")
        && get("kodak-vision3-250d") < get("kodak-vision3-500t");

    let passed = within(portra400_over_pro400h)
        && within(ultramax400_over_superia400)
        && within(portra160_over_pro160s)
        && monotonic;

    let mut entries: Vec<(String, f64)> = seen
        .iter()
        .map(|(k, v)| (format!("vis_rms_{}", k.replace('-', "_")), *v))
        .collect();
    entries.push((
        "ratio_portra400_over_pro400h".into(),
        portra400_over_pro400h,
    ));
    entries.push((
        "ratio_ultramax400_over_superia400".into(),
        ultramax400_over_superia400,
    ));
    entries.push((
        "ratio_portra160_over_pro160s".into(),
        portra160_over_pro160s,
    ));
    let refs: Vec<(&str, f64)> = entries.iter().map(|(k, v)| (k.as_str(), *v)).collect();

    Outcome {
        check: "cross_brand_granularity",
        subject: "all-color-negatives".into(),
        title: "跨品牌颗粒锚点一致性：16 款彩色负片净视觉密度 1.0 等效 48 μm 视觉 RMS（×1000）与同速跨品牌比值（规格第 25.3 节，D-35 补充）".into(),
        passed,
        limit: "同速跨品牌比值 ∈ [0.65, 1.45] 且各系列随标称感光度单调递增".into(),
        measured: measured(&refs),
        notes: vec![
            "维持 v4 胶片包 template_pgi = 34.0 元数据锚点防回归（实际渲染自 D-50 起已改为成片域统一双尺度结构颗粒）。".into(),
        ],
    }
}
