//! 黑白负片与黑白相纸的胶片包（格式第 3 版，`docs/specs/film-data.md` 第 3.2 节；胶片模型规格第 22 节）。
//!
//! 黑白负片在 [`Pack`] 里按“三层相同”放：光谱感光度、特性曲线、MTF、颗粒度三层写同一条，DIR 矩阵
//! 只有对角（层间项 0），这样 MTF 拟合、邻接系数的拟合和彩色负片用同一套代码；写成文本时按黑白的布局
//! 只写一份。

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, bail};
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{SpatialParams, StockKind};

use super::{
    Curve, HalationWeight, Pack, PackGranularity, Sheet, StockEntry, at, curve_array,
    log_sensitivity, render_header, spatial, spectrum_array, string,
};

/// 镜头滤镜的四个键，按胶片包 `[filters]` 的顺序（胶片模型规格第 22.2 节）。
const FILTER_KEYS: [&str; 4] = ["yellow", "orange", "red", "green"];
/// 滤镜曲线出了图顶的波段按多大的漫射密度算（第 22.2 节）。
const FILTER_OFF_CHART: f64 = 3.0;
/// 颗粒度折线的点数（同第 21.4 节：32 点平方加密）。
const GRAIN_POINTS: usize = 32;
/// 号数的名字 → 数（00 号是 −1，第 22.7 节）。
const GRADES: [(&str, f64); 7] = [
    ("00", -1.0),
    ("0", 0.0),
    ("1", 1.0),
    ("2", 2.0),
    ("3", 3.0),
    ("4", 4.0),
    ("5", 5.0),
];

/// 滤镜曲线（几段）重采样到网格：哪一段画到了就取那一段，都没画到（出了图顶，或在图外）取 3.0。
/// 返回网格和取 3.0 的波长个数。
fn filter_spectrum(sheet: &Sheet) -> Result<(Spectrum, usize)> {
    let pieces = sheet
        .figures
        .get("spectral_density")
        .with_context(|| format!("{} 没有 spectral_density", sheet.recipe.source.id))?;
    let mut off_chart = 0;
    let values = std::array::from_fn(|i| {
        let lambda = spectral::lambda(i);
        match pieces
            .iter()
            .find(|(_, p)| p[0][0] <= lambda && lambda <= p[p.len() - 1][0])
        {
            Some((_, points)) => at(points, lambda).clamp(0.0, FILTER_OFF_CHART),
            None => {
                off_chart += 1;
                FILTER_OFF_CHART
            }
        }
    });
    Ok((values, off_chart))
}

/// 第 22.2 节：滤镜曲线出了图顶、按 [`FILTER_OFF_CHART`] 取的那几段，在中灰挂镜后的曝光
/// `Σ W τ S` 里占多少。真透过率在 0 和 10^(−3.0) 之间，所以这是任何颜色多算的曝光的上界。
fn off_chart_share(light: &Spectrum, log_sensitivity: &Spectrum, density: &Spectrum) -> f64 {
    let (mut all, mut off) = (0.0, 0.0);
    for i in 0..COUNT {
        let w = light[i] * 10f64.powf(log_sensitivity[i]) * 10f64.powf(-density[i]);
        all += w;
        if density[i] >= FILTER_OFF_CHART {
            off += w;
        }
    }
    off / all
}

/// 黑白负片（`kind = "bw_negative"`）。
pub(super) fn build_negative(datasheets: &Path, entry: &StockEntry) -> Result<Pack> {
    let sheet = Sheet::load(datasheets, &entry.datasheet)?;
    let source = &sheet.recipe.source;
    let curve_name = entry.curve.as_deref().context("黑白负片要写 curve")?;
    let sensitivity_name = entry
        .sensitivity
        .as_deref()
        .context("黑白负片要写 sensitivity")?;
    let characteristic = sheet.curve("characteristic", curve_name)?.clone();
    let x_quantity = sheet
        .recipe
        .figure
        .iter()
        .find(|f| f.id == "characteristic")
        .map(|f| f.x.quantity.as_str());
    if x_quantity != Some("log_exposure") {
        bail!("黑白负片的特性曲线横轴要是绝对的 lg(lx·s)");
    }
    let sensitivity = log_sensitivity(sheet.curve("spectral_sensitivity", sensitivity_name)?);
    let illuminant = entry
        .illuminant
        .clone()
        .context("黑白负片要写 illuminant")?;
    let log_h_ref = match &entry.log_h_ref {
        Some(super::LogHRefSpec::Explicit(v)) => *v,
        _ => bail!("黑白负片的 log_h_ref 写数值（lg(8.125/ISO)，胶片模型规格第 22.3 节）"),
    };
    let iso_speed = sheet.recipe.check.as_ref().and_then(|c| c.speed);
    let mut notes = Vec::new();
    let mut sources = vec![(
        source.clone(),
        vec![
            "characteristic",
            "spectral_sensitivity",
            "mtf",
            "granularity",
        ],
    )];
    notes.push(format!(
        "特性曲线（胶片模型规格第 22.4 节）：手册特性曲线图里的 {curve_name}（读出的折线原样，ISO 5-3 漫射视觉密度），引擎减去最低点得净银密度；显影条件见出处手册的配方说明（D-39 补充：D-76、最接近手册推荐起点时间的已印曲线）。"
    ));
    notes.push(format!(
        "光谱感光度（第 22.2 节）：{sensitivity_name}（灰雾以上 1.0 的判据），只用形状；外推按第 16.1 节。"
    ));
    let speed_text = iso_speed.map_or(String::new(), |iso| {
        format!(
            "，手册 ISO {iso:.0}：lg(8.125/{iso:.0}) = {:.4}",
            (8.125 / iso).log10()
        )
    });
    notes.push(format!(
        "正常曝光点（第 22.3 节）：lg H_ref = lg(qK/S) = lg(8.125/ISO)（ISO 2720 的 q = 0.65、K = 12.5，转引）{speed_text}；标定光源 {illuminant}。"
    ));

    // 镜头滤镜（第 22.2 节）。
    let light = match illuminant.as_str() {
        "D55" => spectral::d55(),
        other => bail!("黑白负片的标定光源只支持 D55，实际 {other}"),
    };
    let filter_ids = entry.filters.as_ref().context("黑白负片要写 filters")?;
    let mut filters = [[0.0; COUNT]; 4];
    for (slot, key) in filters.iter_mut().zip(FILTER_KEYS) {
        let id = filter_ids
            .get(key)
            .with_context(|| format!("filters 少了 {key}"))?;
        let filter = Sheet::load(datasheets, id)?;
        let (values, off_chart) = filter_spectrum(&filter)?;
        *slot = values;
        let share = off_chart_share(&light, &sensitivity, &values);
        notes.push(format!(
            "镜头滤镜 {key}：{}（{}），漫射密度重采样到 380–780 nm 每 5 nm；出了图顶（密度 > 3.0）的 {off_chart} 个波长按 3.0，这几段在中灰挂镜后的曝光里占 {:.2}%：任何颜色（反射率 ≤ 1）的曝光因此最多多算中灰曝光的这么多，真值只会更暗。",
            filter.recipe.source.title,
            filter.recipe.source.url,
            share * 100.0
        ));
        sources.push((filter.recipe.source.clone(), vec!["lens_filter"]));
    }
    if filter_ids.len() != FILTER_KEYS.len() {
        bail!("filters 只写 yellow、orange、red、green 四个键");
    }

    // 空间效果（第 22.5 节）：单条视觉 MTF，三层同一条；层间项 0，对角由 calibrate_dir 拟合。
    let visual = sheet.curve("mtf", "visual")?.clone();
    let mtf_target = [visual.clone(), visual.clone(), visual];
    let fit = spatial::fit_mtf(&mtf_target)?;
    let channel = &fit.channels[0];
    let halation_radius_um = entry
        .halation_radius_um
        .context("黑白负片要写 halation_radius_um")?;
    let halation_weight = match entry.halation_weight {
        Some(HalationWeight::Mono(w)) => w,
        Some(HalationWeight::Layers(_)) => bail!("黑白负片的 halation_weight 写一个数"),
        None => bail!("黑白负片要写 halation_weight"),
    };
    if entry.dir_interlayer.is_some()
        || entry.dir_kappa.is_some()
        || entry.dir_gamma.is_some()
        || entry.donor.is_some()
        || entry.dyes.is_some()
        || entry.mtf_template.is_some()
        || entry.recommended_paper.is_some()
    {
        bail!(
            "黑白负片不写 dir_interlayer、dir_kappa、dir_gamma、donor、dyes、mtf_template、recommended_paper"
        );
    }
    notes.push(format!(
        "空间效果（第 22.5 节，D-35）：由手册单条 MTF（漫射视觉）拟合 Frieser 指数散射半径 {:.2} μm、Nelson 高斯化学扩散 {:.1} μm 与增益 {:.3}（拟合 RMSE {:.2}%）{}；片基反射光晕半径 {halation_radius_um} μm、权重 {halation_weight} 是手定的（三款 135 都有防光晕层，照第 21.4 节 E-6 的做法）。",
        channel.scatter_um,
        channel.dir_sigma_um,
        channel.a_dir,
        channel.rmse,
        if channel.sigma_lower_bound_only {
            "（σ 手册只给出下限，取均方根不超过最优值 0.1 个百分点的最小 σ）"
        } else {
            ""
        },
    ));

    // 颗粒（第 22.6 节）：σ_d = k √d，k = RMS / 1000（手册写净漫射密度 1.0）。
    let gcfg = entry
        .granularity
        .as_ref()
        .context("黑白负片要写 granularity")?;
    let rms = gcfg
        .rms_at_1
        .context("黑白负片颗粒度要写 rms_at_1（48 μm 净漫射密度 1.0 的 Diffuse rms × 1000）")?;
    if gcfg.rms_basis.as_deref() != Some("net") {
        bail!("黑白负片颗粒度的 rms_basis 写 \"net\"（三份柯达手册都是 net diffuse density 1.0）");
    }
    if gcfg.template.is_some() || gcfg.pgi.is_some() {
        bail!("黑白负片颗粒度不用模板和 PGI");
    }
    let base = characteristic.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
    let top = characteristic.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
    let d_max = top - base;
    let k = rms / 1000.0;
    let grain: Curve = (0..GRAIN_POINTS)
        .map(|i| {
            let d = d_max * (i as f64 / (GRAIN_POINTS - 1) as f64).powi(2);
            [round6(d), round6(k * d.sqrt())]
        })
        .collect();
    notes.push(format!(
        "颗粒（第 22.6 节）：Nutting / Siedentopf 随机点模型 σ_d = k √d，手册 Diffuse rms Granularity {rms:.0}（净漫射密度 1.0，48 μm）→ k = {k:.3}；在 [0, {d_max:.4}] 上按平方加密写 {GRAIN_POINTS} 点；染料云（银颗粒团）直径 {} μm 是手定的。",
        gcfg.cloud_diameter_um
    ));

    Ok(Pack {
        id: entry.id.clone(),
        kind: StockKind::BwNegative,
        name: entry.name.clone(),
        recommended_paper: None,
        notes,
        sources,
        exposure: Some((illuminant, log_h_ref)),
        layer_shift: None,
        auto_log_h_ref: false,
        iso_speed,
        sensitivity: [sensitivity; 3],
        donor_sensitivity: None,
        dye: [[1.0; COUNT]; 3],
        dmin: None,
        densitometry: "visual",
        characteristic: [
            characteristic.clone(),
            characteristic.clone(),
            characteristic,
        ],
        characteristic_smoothed: false,
        spatial: Some(SpatialParams {
            scatter_um: [channel.scatter_um; 3],
            halation_radius_um,
            halation_weight: [halation_weight; 3],
            dir_sigma_um: [channel.dir_sigma_um; 3],
            dir_matrix: [[0.0; 3]; 3],
            dir_kappa: [1.0; 3],
            dir_gamma: 1.0,
            donor: None,
        }),
        granularity: Some(PackGranularity {
            aperture_um: gcfg.aperture_um,
            cloud_diameter_um: gcfg.cloud_diameter_um,
            curves: [grain.clone(), grain.clone(), grain],
        }),
        visual_rms: None,
        reversal_rms: None,
        mtf_target: Some(mtf_target),
        filters: Some(filters),
        grades: Vec::new(),
    })
}

/// `calibrate_dir` 拟合出的三行应当一样（三层相同），对角就是标量邻接系数。
pub(super) fn check_dir_rows(pack: &Pack) -> Result<()> {
    let sp = pack.spatial.as_ref().context("黑白负片没有空间参数")?;
    let a = sp.dir_matrix[0][0];
    for (j, row) in sp.dir_matrix.iter().enumerate() {
        for (i, &v) in row.iter().enumerate() {
            let expected = if i == j { a } else { 0.0 };
            if (v - expected).abs() > 1e-12 {
                bail!("黑白负片的邻接矩阵不是标量乘单位阵：第 {j} 行 {row:?}");
            }
        }
    }
    Ok(())
}

/// 黑白相纸（`kind = "bw_paper"`）：读 `grades_*` 图里的 `grade_*` 曲线。
pub(super) fn build_paper(datasheets: &Path, entry: &StockEntry) -> Result<Pack> {
    let sheet = Sheet::load(datasheets, &entry.datasheet)?;
    if entry.illuminant.is_some()
        || entry.log_h_ref.is_some()
        || entry.halation_radius_um.is_some()
        || entry.halation_weight.is_some()
        || entry.dir_kappa.is_some()
        || entry.dir_gamma.is_some()
        || entry.donor.is_some()
        || entry.granularity.is_some()
        || entry.filters.is_some()
        || entry.curve.is_some()
        || entry.recommended_paper.is_some()
    {
        bail!("黑白相纸只写 datasheet");
    }
    let mut grades = Vec::new();
    for (name, value) in GRADES {
        let curve_name = format!("grade_{name}");
        let curve = sheet
            .figures
            .iter()
            .filter(|(id, _)| id.starts_with("grades_"))
            .flat_map(|(_, curves)| curves.iter())
            .find(|(n, _)| *n == curve_name)
            .map(|(_, p)| p.clone())
            .with_context(|| format!("{} 没有 {curve_name}", sheet.recipe.source.id))?;
        grades.push((value, curve));
    }
    let source = sheet.recipe.source.clone();
    let notes = vec![
        "号数曲线（胶片模型规格第 22.7 节）：手册滤镜 00、0、1、2、3、4、5 的七条特性曲线（横轴相对 lg 曝光，纵轴按反射漫射视觉密度理解），读出的折线原样；00 号记作 −1。引擎减去各条自己的最低点（纸基），按中灰（纸基以上 0.744727）对齐后在相邻两条之间按号数线性插值。".to_string(),
        "影调：手册没有纸基或银像的光谱、色度数字，按中性输出（R = G = B，D-39 补充）。".to_string(),
    ];
    Ok(Pack {
        id: entry.id.clone(),
        kind: StockKind::BwPaper,
        name: entry.name.clone(),
        recommended_paper: None,
        notes,
        sources: vec![(source, vec!["characteristic"])],
        exposure: None,
        layer_shift: None,
        auto_log_h_ref: false,
        iso_speed: None,
        sensitivity: [[0.0; COUNT]; 3],
        donor_sensitivity: None,
        dye: [[1.0; COUNT]; 3],
        dmin: None,
        densitometry: "visual",
        characteristic: [Vec::new(), Vec::new(), Vec::new()],
        characteristic_smoothed: false,
        spatial: None,
        granularity: None,
        visual_rms: None,
        reversal_rms: None,
        mtf_target: None,
        filters: None,
        grades,
    })
}

fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// 黑白胶片包写成文本（film-data.md 第 3.2 节）。
pub(super) fn render(pack: &Pack, data_version: &str) -> String {
    let mut out = String::new();
    render_header(&mut out, pack, data_version);
    match pack.kind {
        StockKind::BwNegative => render_negative(&mut out, pack),
        _ => render_paper(&mut out, pack),
    }
    out
}

fn render_negative(out: &mut String, pack: &Pack) {
    if let Some((illuminant, log_h_ref)) = &pack.exposure {
        let _ = writeln!(out, "\n[exposure]");
        let _ = writeln!(out, "illuminant = {}", string(illuminant));
        let _ = writeln!(out, "log_h_ref = {log_h_ref}");
    }
    let _ = writeln!(
        out,
        "\n[spectral]  # {}–{} nm，每 {} nm，{COUNT} 个",
        spectral::LAMBDA_MIN,
        spectral::lambda(COUNT - 1),
        spectral::STEP
    );
    let _ = writeln!(out, "start = {}", spectral::LAMBDA_MIN);
    let _ = writeln!(out, "step = {}", spectral::STEP);
    let _ = writeln!(
        out,
        "\n[spectral.sensitivity]  # lg(cm²/erg)，全色光谱感光度（胶片模型规格第 22.2 节）"
    );
    let _ = writeln!(out, "mono = {}", spectrum_array(&pack.sensitivity[0]));
    if let Some(filters) = &pack.filters {
        let _ = writeln!(
            out,
            "\n[filters]  # 镜头滤镜的漫射光谱密度（Kodak WRATTEN 2：黄 No. 8、橙 No. 21、红 No. 25、绿 No. 58）"
        );
        for (key, values) in FILTER_KEYS.iter().zip(filters) {
            let _ = writeln!(out, "{key} = {}", spectrum_array(values));
        }
    }
    let _ = writeln!(
        out,
        "\n[characteristic]  # 特性曲线，读出的折线原样：[lg H（lx·s）, ISO 5-3 漫射视觉密度]"
    );
    let _ = writeln!(out, "densitometry = {}", string(pack.densitometry));
    let _ = writeln!(out, "mono = {}", curve_array(&pack.characteristic[0]));
    if let Some(sp) = &pack.spatial {
        let _ = writeln!(
            out,
            "\n[spatial]  # 乳剂散射、片基反射光晕与邻接效应（标量，胶片模型规格第 22.5 节）"
        );
        let _ = writeln!(out, "scatter_um = {}", sp.scatter_um[0]);
        let _ = writeln!(out, "halation_radius_um = {}", sp.halation_radius_um);
        let _ = writeln!(out, "halation_weight = {}", sp.halation_weight[0]);
        let _ = writeln!(out, "dir_sigma_um = {}", sp.dir_sigma_um[0]);
        let _ = writeln!(out, "dir_self = {}", sp.dir_matrix[0][0]);
    }
    if let Some(gr) = &pack.granularity {
        let _ = writeln!(
            out,
            "\n[granularity]  # 物理颗粒度：[净银密度, 净银密度的 sigma_aperture]（第 22.6 节）"
        );
        let _ = writeln!(out, "aperture_um = {}", gr.aperture_um);
        let _ = writeln!(out, "cloud_diameter_um = {}", gr.cloud_diameter_um);
        let _ = writeln!(out, "mono = {}", curve_array(&gr.curves[0]));
    }
}

fn render_paper(out: &mut String, pack: &Pack) {
    let _ = writeln!(
        out,
        "\n[characteristic]  # 号数曲线，读出的折线原样：[相对 lg H, 反射漫射视觉密度]（胶片模型规格第 22.7 节）"
    );
    let _ = writeln!(out, "densitometry = {}", string(pack.densitometry));
    for (grade, curve) in &pack.grades {
        let _ = writeln!(out, "\n[[characteristic.grade]]");
        let _ = writeln!(out, "grade = {}", number_grade(*grade));
        let _ = writeln!(out, "curve = {}", curve_array(curve));
    }
}

/// 号数写成 `-1.0`、`2.0` 的样子。
fn number_grade(value: f64) -> String {
    format!("{value:.1}")
}
