//! 第二层校验的黑白部分（胶片模型规格第 22 节，D-39）：
//!
//! - 黑白负片：光谱感光度在 D55 下积分出的 lg H 和所选特性曲线上同一判据的位置对得上；
//! - 黑白负片：由光谱感光度和 Kodak WRATTEN 2 的滤镜曲线算出的日光滤镜因数和手册的滤镜因数对得上
//!   （胶片模型规格第 22.2 节的 TTL 等效：被约掉的就是这个比值）；
//! - 黑白相纸：每条号数曲线随曝光不下降；由曲线算出的 ISO 范围 R 和手册的 R 对得上、随号数单调下降。

use std::collections::BTreeMap;

use super::{
    Datasheet, LIMITS, Outcome, light_power, log_exposure_for_criterion, max_y, min_y, outcome,
};
use crate::check::crossing;
use crate::recipe::{Light, SensitivityCriterion};

/// 两条判据间距的阈值（lg）：三款实测 0.07–0.09；取 0.15（判据 0.3 和 1.0 之间约 1.0 lg 的 15%），
/// 认反一条线（Tri-X 的图例）会差 2 倍以上的间距。
pub const BW_SPACING: f64 = 0.15;
/// 滤镜因数的阈值（档）：手册的因数是取整的实用值（1.5、1.6、2、4、6、8，间隔约 1/3–1/2 档），
/// 是按整条特性曲线、实际拍摄定的，光谱感光度图是单色曝光到一个判据密度；三款 × 2–3 片实测
/// 最大 0.62 档（T-Max 100 的 No. 8）。取 0.75 档：大于实测，又远小于认错滤镜（No. 8 对 No. 25 差 2 档）。
pub const FILTER_FACTOR_STOPS: f64 = 0.75;
/// ISO 范围 R 的阈值（lg 单位 × 100）：手册的 R 取整到 10；ISO 6846 的原文没有读到，R 的端点
/// （纸基 + 0.04 到最大密度的 0.9）是转引；两款 × 7 条实测最大差 22（FB Warmtone 的 0 号）。取 25：
/// 相邻号数的 R 差 10–30，认错号数靠“R 随号数单调下降”抓。
pub const ISO_RANGE: f64 = 25.0;
/// 滤镜曲线在图上画不到的波段（出了图顶）按多大的密度算（胶片模型规格第 22.2 节）。
const FILTER_OFF_CHART: f64 = 3.0;

pub fn sensitivity_vs_characteristic(sheet: &Datasheet) -> Option<Outcome> {
    let facts = sheet.facts.as_ref()?;
    let curve_name = facts.bw_curve.as_ref()?;
    let sensitivity_name = facts.bw_sensitivity.as_ref()?;
    let light = facts.light?;
    let characteristic = sheet.figure("characteristic")?.curve(curve_name)?;
    let sensitivity = sheet.figure("spectral_sensitivity")?;
    let base = min_y(characteristic);
    let criterion = match facts.sensitivity_criterion {
        Some(SensitivityCriterion::AboveDmin(delta)) => delta,
        _ => 1.0,
    };
    let mut measured = Vec::new();
    // 两条判据（灰雾以上 0.3 和胶片包用的那条）各自在特性曲线上和由感光度积分出的 lg H。
    let mut positions = Vec::new();
    for (name, delta) in [("d_0_3", 0.3), (sensitivity_name.as_str(), criterion)] {
        let points = sensitivity.curve(name)?;
        let from_curve = crossing(characteristic, base + delta)?;
        let from_sensitivity = log_exposure_for_criterion(points, light);
        measured.push((format!("{name}_characteristic"), from_curve));
        measured.push((format!("{name}_sensitivity"), from_sensitivity));
        measured.push((format!("{name}_difference"), from_sensitivity - from_curve));
        positions.push((from_curve, from_sensitivity));
    }
    // 两条判据之间的间距：感光度两条线的上下差应当等于特性曲线上 0.3 到判据密度的横向距离。
    let spacing_curve = positions[1].0 - positions[0].0;
    let spacing_sensitivity = positions[1].1 - positions[0].1;
    let spacing_diff = spacing_sensitivity - spacing_curve;
    measured.push(("spacing_characteristic".to_string(), spacing_curve));
    measured.push(("spacing_sensitivity".to_string(), spacing_sensitivity));
    measured.push(("spacing_difference".to_string(), spacing_diff));
    let mut out = outcome(
        "bw_sensitivity_vs_characteristic",
        &sheet.id,
        format!(
            "黑白负片：光谱感光度两条判据（灰雾以上 0.3、{criterion}）之间的间距和特性曲线 {curve_name} 上的间距对得上"
        ),
        spacing_diff.abs() <= BW_SPACING,
        format!("间距差 ≤ {BW_SPACING}（lg）；绝对位置只记录"),
        measured,
    );
    out.notes.push(
        "绝对位置（*_difference）只记录：三份柯达手册里 T-Max 100 差 0.1–0.2 lg，Tri-X、T-Max 400 差 −0.8 到 −1.3 lg，两条判据一致地偏，是手册光谱感光度图的纵轴和特性曲线对不上，不是读数的问题；引擎只用光谱感光度的形状（胶片模型规格第 22.2 节，分母约掉绝对值），正常曝光点按 lg(8.125/ISO)（第 22.3 节），所以不影响渲染（2026-11-26 报项目所有者）"
            .to_string(),
    );
    if let Some(text) = &facts.light_text {
        out.notes.push(format!("光源：{text}"));
    }
    Some(out)
}

/// 滤镜曲线（`kodak-wratten-2-no-<编号>` 的 `spectral_density` 图，几段）在 λ 的漫射密度；画不到的按 3.0。
fn filter_density(pieces: &[(String, Vec<[f64; 2]>)], lambda: f64) -> f64 {
    pieces
        .iter()
        .find_map(|(_, points)| super::value_at(points, lambda))
        .unwrap_or(FILTER_OFF_CHART)
}

pub fn filter_factors(sheet: &Datasheet, sheets: &[Datasheet]) -> Option<Outcome> {
    let facts = sheet.facts.as_ref()?;
    if facts.filter_factors.is_empty() {
        return None;
    }
    let sensitivity = sheet
        .figure("spectral_sensitivity")?
        .curve(facts.bw_sensitivity.as_ref()?)?;
    let light = facts.light.unwrap_or(Light::D55);
    let mut measured = Vec::new();
    let mut notes = Vec::new();
    let mut passed = true;
    for (number, stated) in &facts.filter_factors {
        let id = format!("kodak-wratten-2-no-{number}");
        let Some(filter) = sheets
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.figure("spectral_density"))
        else {
            notes.push(format!(
                "No. {number}（手册的因数 {stated}）没有 Kodak 公开的光谱曲线，不比（D-39 补充）"
            ));
            continue;
        };
        let (mut open, mut filtered) = (0.0, 0.0);
        for l in super::LAMBDA_FROM..=super::LAMBDA_TO {
            let lambda = f64::from(l);
            let Some(s) = super::value_at(sensitivity, lambda) else {
                continue;
            };
            let w = light_power(light, lambda) * 10f64.powf(s);
            open += w;
            filtered += w * 10f64.powf(-filter_density(&filter.curves, lambda));
        }
        let factor = open / filtered;
        let stops = (factor / stated).log2();
        passed &= stops.abs() <= FILTER_FACTOR_STOPS;
        measured.push((format!("no_{number}_factor"), factor));
        measured.push((format!("no_{number}_stated"), *stated));
        measured.push((format!("no_{number}_stops"), stops));
    }
    if measured.is_empty() {
        return None;
    }
    let mut out = outcome(
        "bw_filter_factors",
        &sheet.id,
        "黑白负片：光谱感光度 × D55 × Kodak WRATTEN 2 滤镜曲线算出的滤镜因数和手册的日光滤镜因数对得上",
        passed,
        format!("差 ≤ {FILTER_FACTOR_STOPS} 档"),
        measured,
    );
    out.notes = notes;
    if let Some(text) = &facts.filter_factors_text {
        out.notes.push(format!("手册：{text}"));
    }
    out.notes.push(
        "滤镜曲线出了图顶的波段按漫射密度 3.0 算（胶片模型规格第 22.2 节）；光谱感光度没画到的波长按 0 算"
            .to_string(),
    );
    Some(out)
}

/// 黑白相纸的号数曲线（`grades_*` 图里的 `grade_*`）。
fn grade_curves(sheet: &Datasheet) -> Vec<(&str, &[[f64; 2]])> {
    sheet
        .figures
        .iter()
        .filter(|f| f.id.starts_with("grades_"))
        .flat_map(|f| f.curves.iter())
        .filter_map(|(name, points)| Some((name.strip_prefix("grade_")?, points.as_slice())))
        .collect()
}

pub fn paper_grades_rise(sheet: &Datasheet) -> Option<Outcome> {
    let curves = grade_curves(sheet);
    if curves.is_empty() {
        return None;
    }
    let mut measured = Vec::new();
    let mut passed = true;
    for (name, points) in &curves {
        let mut drop = 0.0f64;
        let mut high = f64::NEG_INFINITY;
        for p in *points {
            drop = drop.max(high - p[1]);
            high = high.max(p[1]);
        }
        passed &= drop <= LIMITS.density_drop;
        measured.push((format!("grade_{name}_drop"), drop));
    }
    Some(outcome(
        "bw_paper_grades_rise",
        &sheet.id,
        "黑白相纸：每条号数曲线随曝光不下降",
        passed,
        format!("下降 ≤ {}", LIMITS.density_drop),
        measured,
    ))
}

/// ISO 6846 的范围 R：纸基 + 0.04 到最大密度（纸基以上）的 0.9 之间的 lg 曝光差 × 100。
pub fn iso_range(points: &[[f64; 2]]) -> Option<f64> {
    let base = min_y(points);
    let top = max_y(points);
    let lo = crossing(points, base + 0.04)?;
    let hi = crossing(points, base + 0.9 * (top - base))?;
    Some(100.0 * (hi - lo))
}

pub fn paper_iso_range(sheet: &Datasheet) -> Option<Outcome> {
    let facts = sheet.facts.as_ref()?;
    if facts.iso_range.is_empty() {
        return None;
    }
    let curves: BTreeMap<String, &[[f64; 2]]> = grade_curves(sheet)
        .into_iter()
        .map(|(n, p)| (n.to_string(), p))
        .collect();
    let order = ["00", "0", "1", "2", "3", "4", "5"];
    let mut measured = Vec::new();
    let mut passed = true;
    let mut previous: Option<f64> = None;
    for name in order {
        let (Some(stated), Some(points)) = (facts.iso_range.get(name), curves.get(name)) else {
            continue;
        };
        let r = iso_range(points)?;
        passed &= (r - stated).abs() <= ISO_RANGE;
        if let Some(prev) = previous {
            passed &= r < prev;
        }
        previous = Some(r);
        measured.push((format!("grade_{name}_range"), r));
        measured.push((format!("grade_{name}_stated"), *stated));
    }
    let mut out = outcome(
        "bw_paper_iso_range",
        &sheet.id,
        "黑白相纸：由号数曲线算出的 ISO 范围 R 和手册的 R 对得上，并随号数单调下降",
        passed,
        format!("|R − 手册| ≤ {ISO_RANGE}，号数越高 R 越小"),
        measured,
    );
    out.notes.push(
        "R = 100 ×（最大密度的 0.9 处的 lg H − 纸基 + 0.04 处的 lg H），纸基和最大密度都按这条曲线自己的；ISO 6846 的原文没有读到，端点的定义是转引"
            .to_string(),
    );
    if let Some(text) = &facts.iso_range_text {
        out.notes.push(format!("手册：{text}"));
    }
    Some(out)
}
