//! 成片域双尺度结构颗粒的第三层校验（D-50、D-56、D-57，规格第 19.4 节）与胶片包颗粒元数据的跨品牌锚点检查。
//!
//! - [`post_print_grain`]：每款相机胶片印在推荐介质上，量均匀灰块的颗粒强弱（48 μm 圆孔径），和从胶片包的
//!   底片颗粒度直接推出来的比：暗部、中灰、亮部的强弱，三档的倍率，以及缩小一致性；
//! - [`cross_brand_granularity`]：胶片包 `granularity` 元数据的跨品牌一致性。

use std::collections::BTreeMap;

use komo_core::film::grain::{
    GrainConfig, GrainTone, apply_grain, luma_to_t, rec2020_luma, t_to_luma,
};
use komo_core::film::reference::{
    FilmParams, curve_lookup, granularity_lookup, negative_exposure, print_offsets, print_pixel,
};
use komo_core::film::spectral::COUNT;
use komo_core::film::{FilmStock, Grain, GrainRoughness, MIDDLE_GRAY, spectral_density};
use komo_core::pipeline::Size;

use super::{Outcome, Pair, measured};
use crate::pack::grain::{Dyes, at_visual_density, visual_product};

fn std_dev(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt()
}

fn lstar(rgb: [f64; 3]) -> f64 {
    100.0 * luma_to_t(rec2020_luma(rgb))
}

/// 均匀灰块边长（像素）。
const PATCH: usize = 384;

/// 明度 `l` 的均匀灰块加颗粒以后的 L*，`um` 是一个像素在底片上的大小（μm）。
fn grainy_patch(
    tone: &GrainTone,
    l: f64,
    um: f64,
    side: usize,
    roughness: GrainRoughness,
) -> Vec<f64> {
    let long = (36_000.0 / um).round() as u32;
    let out = apply_grain(
        &vec![[t_to_luma(l / 100.0); 3]; side * side],
        Size::new(long, long * 2 / 3),
        [0, 0],
        Size::new(side as u32, side as u32),
        Grain { roughness },
        tone,
        &GrainConfig::default(),
        0,
    );
    out.into_iter().map(lstar).collect()
}

/// 用 48 μm 圆孔径扫一遍（6 μm 一像素，圆的直径 8 像素），读数的标准差。
fn aperture_48(patch: &[f64]) -> f64 {
    let disk: Vec<(usize, f64)> = (0..64)
        .map(|i| {
            let (x, y) = ((i % 8) as f64, (i / 8) as f64);
            let inside = (0..256)
                .filter(|s| {
                    let dx = x + (f64::from(s % 16) + 0.5) / 16.0 - 4.0;
                    let dy = y + (f64::from(s / 16) + 0.5) / 16.0 - 4.0;
                    dx * dx + dy * dy <= 16.0
                })
                .count();
            (i / 8 * PATCH + i % 8, inside as f64)
        })
        .collect();
    let area: f64 = disk.iter().map(|(_, w)| w).sum();
    let mut reads = Vec::new();
    for y in (0..=PATCH - 8).step_by(4) {
        for x in (0..=PATCH - 8).step_by(4) {
            let sum: f64 = disk.iter().map(|(d, w)| w * patch[y * PATCH + x + d]).sum();
            reads.push(sum / area);
        }
    }
    std_dev(&reads)
}

/// 每个 `factor`×`factor` 的方块取平均。
fn box_downsample(src: &[f64], side: usize, factor: usize) -> Vec<f64> {
    let out = side / factor;
    (0..out * out)
        .map(|i| {
            let (x, y) = (i % out * factor, i / out * factor);
            (0..factor * factor)
                .map(|d| src[(y + d / factor) * side + x + d % factor])
                .sum::<f64>()
                / (factor * factor) as f64
        })
        .collect()
}

/// 规格第 19.4 节：一款相机胶片印在推荐介质上，成片颗粒的强弱、影调和缩小一致性（默认参数）。
///
/// 期望值不用引擎的斜率公式：底片三层染料量各自做正态起伏，逐点印出来，取 L* 的标准差（每层 5 点
/// 高斯-埃尔米特求积）。起伏取 48 μm 颗粒度的 3 倍再除回来：颗粒是逐像素加的，45 MP 一个像素的起伏约是
/// 48 μm 孔径的 3 倍，要看这个幅度里曲线的平均斜率。
pub fn post_print_grain(pair: &Pair) -> Outcome {
    /// 暗部、中灰、亮部的强弱和期望值的相对差。
    const MAX_STRENGTH: f64 = 0.08;
    /// 弱、中、强的强弱是底片颗粒度推出来的几倍（放大 √2、2、2√2 倍，48 μm 孔径里的颗粒变少）。
    const WEAK: f64 = 1.33;
    const ENLARGED: [(GrainRoughness, f64); 2] = [
        (GrainRoughness::Medium, 1.71),
        (GrainRoughness::Strong, 2.12),
    ];
    const MAX_ENLARGED: f64 = 0.05;
    const MAX_UX06: f64 = 0.04;
    /// 45 MP 一个像素的起伏是 48 μm 孔径的几倍。
    const PIXEL_SWING: f64 = 3.0;
    /// 黑白整体乘 0.7（D-56）。
    const MONO_GAIN: f64 = 0.7;
    /// 5 点高斯-埃尔米特求积：标准正态的节点和权重。
    const HERMITE: [(f64, f64); 5] = [
        (-2.856_970_013_872_806, 0.011_257_411_327_720_7),
        (-1.355_626_179_974_266, 0.222_075_922_005_612_6),
        (0.0, 0.533_333_333_333_333_3),
        (1.355_626_179_974_266, 0.222_075_922_005_612_6),
        (2.856_970_013_872_806, 0.011_257_411_327_720_7),
    ];

    let model = &pair.model;
    let params = FilmParams::default();
    let offsets = print_offsets(model, &params);
    let printed = |c: [f64; 3]| lstar(print_pixel(model, offsets, c));
    let dyes_at = |ev: f64| {
        curve_lookup(
            &model.negative_curve,
            negative_exposure(model, ev, [MIDDLE_GRAY; 3]),
        )
    };
    let expected = |c: [f64; 3]| {
        let sigma = granularity_lookup(&model.granularity, c);
        let (mut mean, mut square) = (0.0, 0.0);
        for i in 0..125 {
            // 黑白只有一层银，三个通道一起动。
            let pick = if model.mono {
                [i % 5; 3]
            } else {
                [i % 5, i / 5 % 5, i / 25]
            };
            let weight = if model.mono {
                HERMITE[pick[0]].1 / 25.0
            } else {
                pick.iter().map(|&k| HERMITE[k].1).product()
            };
            let l = printed(std::array::from_fn(|k| {
                (c[k] + PIXEL_SWING * sigma[k] * HERMITE[pick[k]].0).max(0.0)
            }));
            mean += weight * l;
            square += weight * l * l;
        }
        let gain = if model.mono { MONO_GAIN } else { 1.0 };
        gain / PIXEL_SWING * (square - mean * mean).max(0.0).sqrt()
    };

    let tone = GrainTone::build(model, &params, &GrainConfig::default());
    let strength = |l: f64, roughness| aperture_48(&grainy_patch(&tone, l, 6.0, PATCH, roughness));
    let mut values: Vec<(String, f64)> = Vec::new();
    let mut worst_strength = 0.0f64;
    let mut middle = 0.0;
    for (name, l) in [
        ("shadow_20", 20.0),
        ("middle_gray", 49.5),
        ("high_80", 80.0),
    ] {
        // 灰阶单调，二分找到印成这个明度的曝光。
        let (mut lo, mut hi) = (-10.0, 8.0);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if printed(dyes_at(mid)) < l {
                lo = mid
            } else {
                hi = mid
            }
        }
        let (got, want) = (
            strength(l, GrainRoughness::Weak),
            WEAK * expected(dyes_at(lo)),
        );
        if name == "middle_gray" {
            middle = got;
        }
        worst_strength = worst_strength.max((got / want - 1.0).abs());
        values.push((format!("{name}_std_lstar"), got));
        values.push((format!("{name}_expected"), want));
    }
    let mut worst_enlarged = 0.0f64;
    for (roughness, want) in ENLARGED {
        let ratio = strength(49.5, roughness) / middle;
        worst_enlarged = worst_enlarged.max((ratio * WEAK / want - 1.0).abs());
        values.push((format!("{}_over_weak", roughness.id()), ratio));
    }
    // UX-06：45 MP 的颗粒缩小 2、4 倍，和直接在小尺寸渲染的比。
    let mut worst_ux06 = 0.0f64;
    let full = grainy_patch(&tone, 49.5, 36_000.0 / 8192.0, 512, GrainRoughness::Weak);
    for factor in [2, 4] {
        let small = grainy_patch(
            &tone,
            49.5,
            36_000.0 / 8192.0 * factor as f64,
            512 / factor,
            GrainRoughness::Weak,
        );
        let ratio = std_dev(&box_downsample(&full, 512, factor)) / std_dev(&small);
        worst_ux06 = worst_ux06.max((ratio - 1.0).abs());
    }
    values.push(("strength_max_rel_diff".into(), worst_strength));
    values.push(("ux06_max_rel_diff".into(), worst_ux06));

    let refs: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    Outcome {
        check: "post_print_grain",
        subject: pair.subject(),
        title: "成片颗粒：各卷的强弱和影调、三档的倍率、缩小一致性（D-56、D-57，规格第 19.4 节）"
            .into(),
        passed: worst_strength <= MAX_STRENGTH
            && worst_enlarged <= MAX_ENLARGED
            && worst_ux06 <= MAX_UX06,
        limit: format!(
            "L*20、中灰、L*80 的 弱档 48 μm 强弱和底片颗粒度推出来的 1.33 倍相差 ≤ {:.0}%，中、强 = 推出来的 1.71、2.12 倍（按和弱的比值查）±{:.0}%，UX-06 相对差 ≤ {:.0}%",
            100.0 * MAX_STRENGTH,
            100.0 * MAX_ENLARGED,
            100.0 * MAX_UX06
        ),
        measured: measured(&refs),
        notes: Vec::new(),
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

    let within = |r: f64| (0.65..=1.45).contains(&r);
    let monotonic = get("kodak-ektar-100") < get("kodak-portra-160")
        && get("kodak-portra-160") < get("kodak-portra-400")
        && get("kodak-gold-200") < get("kodak-ultramax-400")
        && get("fujifilm-eterna-vivid-160") < get("fujifilm-reala-500d");

    let passed = within(portra400_over_pro400h) && within(ultramax400_over_superia400) && monotonic;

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
    let refs: Vec<(&str, f64)> = entries.iter().map(|(k, v)| (k.as_str(), *v)).collect();

    Outcome {
        check: "cross_brand_granularity",
        subject: "all-color-negatives".into(),
        title: "跨品牌颗粒锚点一致性：12 款彩色负片净视觉密度 1.0 等效 48 μm 视觉 RMS（×1000）与同速跨品牌比值（规格第 25.3 节，D-35 补充）".into(),
        passed,
        limit: "同速跨品牌比值 ∈ [0.65, 1.45] 且各系列随标称感光度单调递增".into(),
        measured: measured(&refs),
        notes: vec![
            "胶片包 template_pgi = 34.0 的元数据锚点防回归；D-56 起成片颗粒的强弱由这份颗粒度算出。".into(),
        ],
    }
}
