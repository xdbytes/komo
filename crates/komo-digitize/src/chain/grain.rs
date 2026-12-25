//! 胶片包颗粒度资料的跨品牌锚点检查（[`cross_brand_granularity`]）。
//!
//! 成片颗粒所有胶片同一套，不读这份资料（D-58，规格第 19.4 节）；它的强弱、三档倍率和缩小一致性由引擎自己的
//! 测试守着。

use std::collections::BTreeMap;

use komo_core::film::spectral::COUNT;
use komo_core::film::{FilmStock, spectral_density};

use super::{Outcome, Pair, measured};
use crate::pack::grain::{Dyes, at_visual_density, sigma_at, visual_product};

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
        let granularity = pair.negative.granularity.as_ref().expect("负片有颗粒度");
        let sig = sigma_at(&granularity.curves, c0);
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
            "胶片包 template_pgi = 34.0 的元数据锚点防回归；成片颗粒不读这份资料（D-58）。".into(),
        ],
    }
}
