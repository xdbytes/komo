//! 胶片包（`docs/specs/film-data.md`，D-32）：按手写的 `data/films/stocks.toml`，从
//! `data/datasheets/` 里数字化的手册数据生成 `data/films/<编号>.toml`。
//!
//! 做的事都是“把手册的数据补齐成模型要的格子”：重采样到 380–780 nm 每 5 nm（胶片模型规格第 2 节）、
//! 超出手册所画范围的外推（第 16.1 节）、只有中灰的手册拆染料（第 12.1 节）、染料峰值归一
//! （第 11.1 节）。特性曲线按读出的折线原样放。生成的文本交给引擎的 `FilmStock::from_toml` 校验。

pub mod grain;
mod spatial;
mod split;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use spektrum_core::film::reference::curve_lookup;
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{FilmModel, FilmStock, SpatialParams, StockKind};

use crate::check::read_csv;
use crate::recipe::{Recipe, Source};

/// 读出的一条曲线：[x, y] 的折线，横坐标递增。
pub type Curve = Vec<[f64; 2]>;

/// 胶片包的格式版本（film-data.md 第 3、3.1 节）。
const FORMAT: u32 = 2;

/// 感光度外推时看端点多宽的一段（nm，第 16.1 节）。
const SENSITIVITY_SLOPE_WINDOW: f64 = 20.0;

/// 胶片包里光谱数值的小数位数：数字化本身只有约 0.005 的精度，六位足够，也让各平台生成的文本一样。
const DECIMALS: usize = 6;

/// 许可（D-27）。
const LICENSE: &str = "保留所有权利：数值由 Spektrum 的作者从厂商手册数字化，并按胶片模型规格补齐、拆分；不授权他人使用，不随代码的 GPL 授权（决定记录 D-27）。手册本身的版权归各自的厂商";

/// `stocks.toml`（film-data.md 第 2 节）。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StockList {
    stock: Vec<StockEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StockEntry {
    id: String,
    name: String,
    kind: String,
    datasheet: String,
    log_h_ref: Option<f64>,
    illuminant: Option<String>,
    dyes: Option<DyeSource>,
    /// 手册未附 MTF 曲线时（如 Gold 200 / UltraMax 400），指定同系列模板手册的 MTF。
    mtf_template: Option<String>,
    halation_radius_um: Option<f64>,
    halation_weight: Option<[f64; 3]>,
    /// DIR 抑制矩阵的层间（非对角）项，对角写 0：对角项由手册 MTF 拟合（[`calibrate_dir`]）。
    dir_interlayer: Option<[[f64; 3]; 3]>,
    granularity: Option<GranularityConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DyeSource {
    /// 只有中灰：按规格第 12 节拆，模板取这份手册的三条染料。
    split: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GranularityConfig {
    /// 缺省直接从本手册 `granularity.csv` 读；给出模板手册编号时按 PGI 步长或富士 48 μm RMS 标称值缩放模板曲线。
    template: Option<String>,
    /// 手册给的 Print Grain Index（135 底片，印片尺寸见 `pgi_print`）。
    pgi: Option<f64>,
    /// `pgi` 是哪个印片尺寸的（`4x6`、`8x10`、`16x20`，缺省 `4x6`）。
    pgi_print: Option<String>,
    /// 模板胶片当作 135 底片 4×6 印片的 PGI（手定，D-35 补充）。
    template_pgi: Option<f64>,
    /// 手册给出的 48 μm 孔径 Diffuse RMS Granularity 标称值（乘 1000 后的整数，如富士 Pro 400H = 4，Pro 160S = 3），
    /// 净密度 1.0 处，按视觉密度理解（推断，胶片模型规格第 19.4 节、D-35 补充）。
    rms_at_1: Option<f64>,
    aperture_um: f64,
    cloud_diameter_um: f64,
}

/// 一份手册：配方和读出的各图。
struct Sheet {
    recipe: Recipe,
    figures: BTreeMap<String, Vec<(String, Curve)>>,
}

impl Sheet {
    fn load(datasheets: &Path, id: &str) -> Result<Self> {
        let dir = datasheets.join(id);
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name))
                .with_context(|| format!("读 {}", dir.join(name).display()))
        };
        let recipe: Recipe = toml::from_str(&read("recipe.toml")?)
            .with_context(|| format!("解析 {}/recipe.toml", dir.display()))?;
        let mut figures = BTreeMap::new();
        for figure in &recipe.figure {
            if let Ok(text) = read(&format!("{}.csv", figure.id)) {
                let curves = read_csv(&text).with_context(|| format!("{id}/{}.csv", figure.id))?;
                figures.insert(figure.id.clone(), curves);
            }
        }
        Ok(Self { recipe, figures })
    }

    fn curve(&self, figure: &str, name: &str) -> Result<&Curve> {
        self.figures
            .get(figure)
            .and_then(|curves| curves.iter().find(|(n, _)| n == name))
            .map(|(_, points)| points)
            .with_context(|| format!("{} 没有 {figure}/{name}", self.recipe.source.id))
    }

    /// 特性曲线的图（Kodak Professional / Fuji 叫 characteristic，VISION3 叫 sensitometry）、
    /// 它的横轴量名和纵轴单位。
    fn characteristic(&self) -> Result<(&str, &str, &str)> {
        for id in ["characteristic", "sensitometry"] {
            if let Some(figure) = self.recipe.figure.iter().find(|f| f.id == id) {
                return Ok((id, figure.x.quantity.as_str(), figure.y.unit.as_str()));
            }
        }
        bail!("{} 没有特性曲线", self.recipe.source.id)
    }
}

struct PackGranularity {
    aperture_um: f64,
    cloud_diameter_um: f64,
    curves: [Curve; 3],
}

/// 只给一个视觉密度颗粒度的负片（富士）：模板的曲线还没乘倍数，要等引擎建好这款负片的中灰曲线才能定
/// （[`calibrate_visual_rms`]）。
struct VisualRms {
    /// 手册的数（×1000）。
    rms: f64,
    /// 模板胶片沿中灰的染料量和 σ_c、它的染料。
    template_neutral: Vec<grain::Neutral>,
    template_dyes: grain::Dyes,
    /// 写进说明的模板名。
    template: String,
}

/// 一个胶片包的内容（还没写成文本）。
struct Pack {
    id: String,
    kind: StockKind,
    name: String,
    notes: Vec<String>,
    sources: Vec<(Source, Vec<&'static str>)>,
    exposure: Option<(String, f64)>,
    sensitivity: [Spectrum; 3],
    dye: [Spectrum; 3],
    dmin: Option<Spectrum>,
    densitometry: &'static str,
    characteristic: [Curve; 3],
    spatial: Option<SpatialParams>,
    granularity: Option<PackGranularity>,
    /// 负片：颗粒度的倍数要按单个视觉密度颗粒度定的。
    visual_rms: Option<VisualRms>,
    /// 负片：拟合 DIR 对角项要贴合的三层 MTF（手册的，或借用的模板手册的；单条 visual 时三层同一条）。
    mtf_target: Option<[Curve; 3]>,
}

/// 生成全部胶片包：返回（路径，文本）。`data_version` 照 film-data.md 第 3 节：数字和原来的文件一样
/// 时沿用原来的日期，变了才换成 `today`。
pub fn generate(datasheets: &Path, films: &Path, today: &str) -> Result<Vec<(PathBuf, String)>> {
    let list_path = films.join("stocks.toml");
    let list: StockList = toml::from_str(
        &std::fs::read_to_string(&list_path)
            .with_context(|| format!("读 {}", list_path.display()))?,
    )
    .with_context(|| format!("解析 {}", list_path.display()))?;
    let mut packs = Vec::new();
    for entry in &list.stock {
        packs.push(build(datasheets, entry).with_context(|| format!("胶片包 {}", entry.id))?);
    }
    // 拟合 DIR 对角项要用负片中灰处染料量曲线的斜率，由引擎按胶片包建表算（和相纸无关，任取一款相纸）。
    let paper = packs
        .iter()
        .find(|p| p.kind == StockKind::Paper)
        .context("stocks.toml 里没有相纸")?;
    let paper = FilmStock::from_toml(&render(paper, "provisional"))
        .with_context(|| format!("胶片包 {}", paper.id))?;
    for pack in packs.iter_mut().filter(|p| p.kind == StockKind::Negative) {
        let stock = FilmStock::from_toml(&render(pack, "provisional"))
            .with_context(|| format!("对角为 0 的胶片包 {} 通不过引擎的校验", pack.id))?;
        let model = FilmModel::build(&stock, &paper)
            .map_err(|e| anyhow::anyhow!("建 {} 的表：{e:?}", pack.id))?;
        calibrate_dir(pack, &model).with_context(|| format!("胶片包 {} 的 DIR", pack.id))?;
        calibrate_visual_rms(pack, &model)
            .with_context(|| format!("胶片包 {} 的颗粒度", pack.id))?;
    }
    let mut out = Vec::new();
    for (entry, pack) in list.stock.iter().zip(packs) {
        let path = films.join(format!("{}.toml", entry.id));
        let existing = std::fs::read_to_string(&path).ok();
        let previous_version = existing.as_deref().and_then(|text| {
            text.parse::<toml::Table>()
                .ok()?
                .get("data_version")?
                .as_str()
                .map(str::to_string)
        });
        let text = match (&existing, previous_version) {
            (Some(existing), Some(version)) if render(&pack, &version) == *existing => {
                existing.clone()
            }
            _ => render(&pack, today),
        };
        FilmStock::from_toml(&text)
            .with_context(|| format!("生成的胶片包 {} 通不过引擎的校验", entry.id))?;
        out.push((path, text));
    }
    Ok(out)
}

fn build(datasheets: &Path, entry: &StockEntry) -> Result<Pack> {
    let sheet = Sheet::load(datasheets, &entry.datasheet)?;
    let kind = match entry.kind.as_str() {
        "negative" => StockKind::Negative,
        "paper" => StockKind::Paper,
        "print_film" => StockKind::PrintFilm,
        other => bail!("认不得 kind = “{other}”"),
    };
    let (characteristic_id, x_quantity, unit) = sheet.characteristic()?;
    let densitometry = match unit {
        "Status M" => "status-m",
        "Status A" => "status-a",
        other => bail!("特性曲线的纵轴是 “{other}”，不是 Status M 或 Status A"),
    };
    let mut characteristic = [
        sheet.curve(characteristic_id, "red")?.clone(),
        sheet.curve(characteristic_id, "green")?.clone(),
        sheet.curve(characteristic_id, "blue")?.clone(),
    ];
    let mut notes = Vec::new();
    if x_quantity == "camera_stops" {
        let log_h_ref = entry
            .log_h_ref
            .context("按相机挡数换算特性曲线要写 log_h_ref")?;
        let stop_to_log10 = 2.0_f64.log10();
        for curve in &mut characteristic {
            for point in curve {
                point[0] = point[0] * stop_to_log10 + log_h_ref;
            }
        }
        notes.push(format!(
            "特性曲线：手册横轴为相机挡数（camera_stops），按 1 挡 = lg 2 换算为相对 lg(lx·s) 并以 0 挡对齐 log_h_ref = {log_h_ref}。"
        ));
    }
    let sensitivity = [
        log_sensitivity(sheet.curve("spectral_sensitivity", "cyan_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "magenta_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "yellow_forming")?),
    ];

    let mut used_for = vec![
        "characteristic",
        "spectral_sensitivity",
        "spectral_dye_density",
    ];
    let mut sources: Vec<(Source, Vec<&'static str>)> = Vec::new();
    let dye = match &entry.dyes {
        None => {
            notes.push(
                "染料：手册给了青、品、黄三条，重采样后峰值归一（胶片模型规格第 11.1 节）。"
                    .to_string(),
            );
            [
                clamped(sheet.curve("spectral_dye_density", "cyan")?),
                clamped(sheet.curve("spectral_dye_density", "magenta")?),
                clamped(sheet.curve("spectral_dye_density", "yellow")?),
            ]
            .map(normalize_peak)
        }
        Some(DyeSource { split: template_id }) => {
            let template = Sheet::load(datasheets, template_id)?;
            let templates = [
                template.curve("spectral_dye_density", "cyan")?.clone(),
                template.curve("spectral_dye_density", "magenta")?.clone(),
                template.curve("spectral_dye_density", "yellow")?.clone(),
            ];
            let result = split::split(
                sheet.curve("spectral_dye_density", "midscale_neutral")?,
                sheet.curve("spectral_dye_density", "minimum_density")?,
                &templates,
            )?;
            notes.push(split_note(&result, &templates, &template.recipe.source));
            sources.push((template.recipe.source.clone(), vec!["dye_template"]));
            result.dyes.map(normalize_peak)
        }
    };
    let dmin = match kind {
        StockKind::Negative => Some(clamped(
            sheet.curve("spectral_dye_density", "minimum_density")?,
        )),
        StockKind::Paper => None,
        StockKind::PrintFilm => sheet
            .curve("spectral_dye_density", "minimum_density")
            .ok()
            .map(clamped),
    };
    let exposure = match kind {
        StockKind::Negative => Some((
            entry.illuminant.clone().context("负片要写 illuminant")?,
            entry.log_h_ref.context("负片要写 log_h_ref")?,
        )),
        StockKind::Paper | StockKind::PrintFilm => {
            if entry.illuminant.is_some() || entry.log_h_ref.is_some() {
                bail!("相纸和电影正片不写 illuminant、log_h_ref");
            }
            None
        }
    };

    let mut mtf_target = None;
    let mut visual_rms = None;
    let (spatial, granularity) = match kind {
        StockKind::Negative => {
            let (mtf_curves, mtf_source_note) = if let Some(tmpl_id) = &entry.mtf_template {
                let tmpl = Sheet::load(datasheets, tmpl_id)?;
                if let Some((_, used)) = sources
                    .iter_mut()
                    .find(|(s, _)| s.id == tmpl.recipe.source.id)
                {
                    used.push("mtf_template");
                } else {
                    sources.push((tmpl.recipe.source.clone(), vec!["mtf_template"]));
                }
                let curves = [
                    tmpl.curve("mtf", "red")?.clone(),
                    tmpl.curve("mtf", "green")?.clone(),
                    tmpl.curve("mtf", "blue")?.clone(),
                ];
                (
                    curves,
                    format!(
                        "本手册未附 MTF，借用同厂 {}（{} {}）MTF",
                        tmpl.recipe.source.id,
                        tmpl.recipe.source.publication,
                        tmpl.recipe.source.edition
                    ),
                )
            } else if let Ok(visual) = sheet.curve("mtf", "visual") {
                used_for.push("mtf");
                (
                    [visual.clone(), visual.clone(), visual.clone()],
                    "由本手册单条全色 MTF 拟合（三层共用基线）".to_string(),
                )
            } else {
                used_for.push("mtf");
                (
                    [
                        sheet.curve("mtf", "red")?.clone(),
                        sheet.curve("mtf", "green")?.clone(),
                        sheet.curve("mtf", "blue")?.clone(),
                    ],
                    "由手册 MTF 离线拟合".to_string(),
                )
            };
            let fit = spatial::fit_mtf(&mtf_curves)?;
            let scatter_um = fit.channels.map(|c| c.scatter_um);
            let dir_sigma_um = fit.channels.map(|c| c.dir_sigma_um);
            let halation_radius_um = entry
                .halation_radius_um
                .context("负片要写 halation_radius_um")?;
            let halation_weight = entry.halation_weight.context("负片要写 halation_weight")?;
            let interlayer = entry.dir_interlayer.context("负片要写 dir_interlayer")?;
            for (j, row) in interlayer.iter().enumerate() {
                if row[j] != 0.0 || row.iter().any(|&v| v.is_nan() || v < 0.0) {
                    bail!("dir_interlayer 第 {j} 行：对角写 0（由 MTF 拟合），非对角 ≥ 0");
                }
            }
            let lower_bound: Vec<&str> = ["红", "绿", "蓝"]
                .iter()
                .zip(&fit.channels)
                .filter(|(_, c)| c.sigma_lower_bound_only)
                .map(|(name, _)| *name)
                .collect();
            let lower_bound_note = if lower_bound.is_empty() {
                String::new()
            } else {
                format!(
                    "{}层的 σ 手册只给出下限（σ 再大拟合也不变好），取均方根不超过最优值 0.1 个百分点的最小 σ。",
                    lower_bound.join("、")
                )
            };
            notes.push(format!(
                "空间效果（胶片模型规格第 19.2–19.3 节，D-35）：{mtf_source_note} Frieser 指数散射半径 [{:.2}, {:.2}, {:.2}] μm、Nelson 高斯化学扩散 [{:.1}, {:.1}, {:.1}] μm 与增益 [{:.3}, {:.3}, {:.3}]（拟合 RMSE 红 {:.2}%、绿 {:.2}%、蓝 {:.2}%）。{lower_bound_note}",
                scatter_um[0],
                scatter_um[1],
                scatter_um[2],
                dir_sigma_um[0],
                dir_sigma_um[1],
                dir_sigma_um[2],
                fit.channels[0].a_dir,
                fit.channels[1].a_dir,
                fit.channels[2].a_dir,
                fit.channels[0].rmse,
                fit.channels[1].rmse,
                fit.channels[2].rmse,
            ));
            mtf_target = Some(mtf_curves.clone());

            let gcfg = entry.granularity.as_ref().context("负片要写 granularity")?;
            let dyes = grain::Dyes {
                dye,
                dmin: dmin.context("负片没有最小密度")?,
            };
            let curves = match &gcfg.template {
                None => {
                    used_for.push("granularity");
                    let (dens, sig) = granularity_figure(&sheet)?;
                    notes.push(format!(
                        "颗粒度（胶片模型规格第 19.4 节，D-35）：取自手册 {:.0} μm 孔径 Diffuse rms Granularity 曲线（Status M），沿中灰反解染料量、按三层独立换成染料量的颗粒度。",
                        gcfg.aperture_um
                    ));
                    grain::curves(&grain::neutral(&dyes, &dens, &sig)?, 1.0)?
                }
                Some(template_id) => {
                    let tmpl = Sheet::load(datasheets, template_id)?;
                    let (dens, sig) = granularity_figure(&tmpl)?;
                    let template_dyes = sheet_dyes(&tmpl)?;
                    let template_neutral = grain::neutral(&template_dyes, &dens, &sig)?;
                    let template = format!(
                        "{}（{} {}）",
                        tmpl.recipe.source.id,
                        tmpl.recipe.source.publication,
                        tmpl.recipe.source.edition
                    );
                    if let Some((_, used)) = sources
                        .iter_mut()
                        .find(|(s, _)| s.id == tmpl.recipe.source.id)
                    {
                        used.push("granularity_template");
                    } else {
                        sources.push((tmpl.recipe.source.clone(), vec!["granularity_template"]));
                    }
                    if let Some(rms) = gcfg.rms_at_1 {
                        // 倍数等引擎建好这款负片的中灰曲线再定（calibrate_visual_rms）。
                        let curves = grain::curves(&template_neutral, 1.0)?;
                        visual_rms = Some(VisualRms {
                            rms,
                            template_neutral,
                            template_dyes,
                            template,
                        });
                        curves
                    } else {
                        let pgi = gcfg.pgi.context("使用颗粒度模板时要写 pgi 或 rms_at_1")?;
                        let template_pgi = gcfg
                            .template_pgi
                            .context("使用 PGI 模板时要写 template_pgi")?;
                        let print = gcfg.pgi_print.as_deref().unwrap_or("4x6");
                        let curve = spatial::PgiCurve::fit();
                        let scale = curve.ratio(pgi, print, template_pgi, "4x6")?;
                        notes.push(format!(
                            "颗粒度（胶片模型规格第 19.4 节，D-35）：本手册仅给出 Print Grain Index = {pgi:.0}（135 底片 {print} 印片），以 {template}（当作 4×6 印片 PGI {template_pgi:.0}，手定）的 {:.0} μm RMS 曲线（Status M，按它自己的染料换成染料量的颗粒度）为形状模板，按柯达 E-58（2000-07）、E-182（1997-02）放大倍率表拟合的 PGI–颗粒度曲线（均方根残差 {:.2} PGI；这一段颗粒度每翻一倍约 {:.1} PGI）缩放 ×{scale:.4}。",
                            gcfg.aperture_um,
                            curve.rms,
                            curve.pgi_per_doubling(pgi),
                        ));
                        grain::curves(&template_neutral, scale)?
                    }
                }
            };
            (
                Some(SpatialParams {
                    scatter_um,
                    halation_radius_um,
                    halation_weight,
                    dir_sigma_um,
                    // 对角项先是 0，生成全部胶片包后由 calibrate_dir 按 MTF 拟合。
                    dir_matrix: interlayer,
                }),
                Some(PackGranularity {
                    aperture_um: gcfg.aperture_um,
                    cloud_diameter_um: gcfg.cloud_diameter_um,
                    curves,
                }),
            )
        }
        StockKind::Paper | StockKind::PrintFilm => {
            if entry.halation_radius_um.is_some()
                || entry.halation_weight.is_some()
                || entry.dir_interlayer.is_some()
                || entry.granularity.is_some()
            {
                bail!("相纸和电影正片不写空间效果和颗粒度参数");
            }
            (None, None)
        }
    };

    notes.push(match &entry.dyes {
        Some(_) => "外推（胶片模型规格第 16.1 节）：光谱感光度按端点 20 nm 内的对数斜率往外降（往外是升的就取端点值）；最小密度取端点值；拆分出的染料短波一侧取端点值，长波一侧用平移后的模板尾巴。".to_string(),
        None => "外推（胶片模型规格第 16.1 节）：光谱感光度按端点 20 nm 内的对数斜率往外降（往外是升的就取端点值）；染料、最小密度取端点值。".to_string(),
    });
    sources.insert(0, (sheet.recipe.source.clone(), used_for));

    Ok(Pack {
        id: entry.id.clone(),
        kind,
        name: entry.name.clone(),
        notes,
        sources,
        exposure,
        sensitivity,
        dye,
        dmin,
        densitometry,
        characteristic,
        spatial,
        granularity,
        visual_rms,
        mtf_target,
    })
}

/// DIR 抑制矩阵的对角项由手册 MTF 拟合（D-35；胶片模型规格第 19.3 节）：`model` 是引擎按胶片包（对角
/// 为 0）建的表，取中灰正常曝光点处染料量对 lg H 的斜率 γ（DIR 不改中灰曲线，所以和对角项无关），
/// 再逐行最小二乘拟合对角项，使引擎 DIR 模型的 MTF（[`spatial::engine_mtf`]）贴合手册的 MTF；
/// 层间项（非对角）是 `stocks.toml` 手写的，单独就超过手册允许的增益时对角取 0、层间项整体缩小。
fn calibrate_dir(pack: &mut Pack, model: &FilmModel) -> Result<()> {
    let target = pack.mtf_target.clone().context("负片没有 MTF")?;
    const STEP: f64 = 0.005;
    let x = model.log_h_ref;
    let hi = curve_lookup(&model.negative_curve, [x + STEP; 3]);
    let lo = curve_lookup(&model.negative_curve, [x - STEP; 3]);
    let gamma: [f64; 3] = std::array::from_fn(|k| (hi[k] - lo[k]) / (2.0 * STEP));
    let sp = pack.spatial.as_mut().context("负片没有空间参数")?;
    let interlayer = sp.dir_matrix;
    let mut rows = [[0.0; 3]; 3];
    let mut rmse = [0.0; 3];
    let mut scaled = Vec::new();
    for j in 0..3 {
        let fit = spatial::fit_dir_row(
            &target[j],
            j,
            sp.scatter_um,
            interlayer[j],
            gamma,
            sp.dir_sigma_um,
        )?;
        rows[j] = fit.row;
        rmse[j] = fit.rmse;
        if fit.interlayer_scale < 1.0 {
            scaled.push(format!(
                "{}层的层间项单独就超过手册 MTF 允许的增益，对角取 0、层间项缩到 {:.4} 倍",
                ["红", "绿", "蓝"][j],
                fit.interlayer_scale
            ));
        }
    }
    sp.dir_matrix = rows;
    pack.notes.push(format!(
        "DIR 抑制矩阵（胶片模型规格第 19.3 节，D-35）：层间（非对角）项按 stocks.toml；对角项由 MTF 拟合：取中灰正常曝光点处染料量对 lg H 的斜率 γ = [{:.4}, {:.4}, {:.4}]，逐行最小二乘使引擎 DIR 模型的 MTF (m_opt,j(f) − Σ A γ G(f) m_opt(f))/(1 − Σ A γ) 贴合手册的 MTF，得对角 [{}, {}, {}]（均方根 红 {:.2}%、绿 {:.2}%、蓝 {:.2}%）{}。",
        gamma[0],
        gamma[1],
        gamma[2],
        rows[0][0],
        rows[1][1],
        rows[2][2],
        rmse[0],
        rmse[1],
        rmse[2],
        if scaled.is_empty() {
            String::new()
        } else {
            format!("；{}", scaled.join("；"))
        },
    ));
    Ok(())
}

/// 只给一个视觉密度颗粒度的负片（富士，胶片模型规格第 19.4 节，D-35 补充）：沿这款负片自己的中灰（引擎的
/// L2 反解，`model`），在视觉净密度 1.0 处令视觉密度的 σ 等于手册的数，反求模板 σ_c 曲线的倍数。
fn calibrate_visual_rms(pack: &mut Pack, model: &FilmModel) -> Result<()> {
    let Some(target) = pack.visual_rms.take() else {
        return Ok(());
    };
    let dyes = grain::Dyes {
        dye: pack.dye,
        dmin: pack.dmin.context("负片没有最小密度")?,
    };
    let granularity = pack.granularity.as_mut().context("负片没有颗粒度")?;
    let c = grain::at_visual_density(&dyes, model.negative_curve.values.iter(), 1.0)
        .context("中灰到不了视觉净密度 1.0")?;
    let sigma = grain::visual_sigma(&dyes, c, grain::sigma_at(&granularity.curves, c));
    let scale = target.rms / 1000.0 / sigma;
    // 对照：按模板自己的染料和中灰算，倍数是多少。
    let template_c = grain::at_visual_density(
        &target.template_dyes,
        target.template_neutral.iter().map(|n| &n.c),
        1.0,
    )
    .context("模板的中灰到不了视觉净密度 1.0")?;
    let template_sigma = grain::visual_sigma(
        &target.template_dyes,
        template_c,
        grain::sigma_at(&granularity.curves, template_c),
    );
    let template_scale = target.rms / 1000.0 / template_sigma;
    granularity.curves = grain::curves(&target.template_neutral, scale)?;
    pack.notes.push(format!(
        "颗粒度（胶片模型规格第 19.4 节，D-35 补充）：本手册给出 {:.0} μm Diffuse RMS = {:.0}（净密度 1.0，没写滤镜）。按视觉密度（ISO 5-3：2856 K 黑体 × CIE 1931 ȳ）理解，这是推断：柯达同类手册（EXR 100T H-1-7248、EXR 50D H-1-5245，1999-03）的单个数脚注写明按净视觉密度 1.0、48 μm 读。以 {} 的曲线（Status M，按它自己的染料换成染料量的颗粒度）为形状模板，沿本款中灰在视觉净密度 1.0（染料量 {:.3}、{:.3}、{:.3}）处令视觉 σ = {:.0} × 10⁻³，缩放 ×{scale:.4}（按模板自己的染料和中灰算是 ×{template_scale:.4}）。",
        granularity.aperture_um,
        target.rms,
        target.template,
        c[0],
        c[1],
        c[2],
        target.rms,
    ));
    Ok(())
}

/// 手册颗粒度图的三条密度和三条 σD。
fn granularity_figure(sheet: &Sheet) -> Result<([Curve; 3], [Curve; 3])> {
    let three = |prefix: &str| -> Result<[Curve; 3]> {
        Ok([
            sheet
                .curve("granularity", &format!("{prefix}_red"))?
                .clone(),
            sheet
                .curve("granularity", &format!("{prefix}_green"))?
                .clone(),
            sheet
                .curve("granularity", &format!("{prefix}_blue"))?
                .clone(),
        ])
    };
    Ok((three("density")?, three("granularity")?))
}

/// 手册给了三条染料的（VISION3）：重采样、峰值归一的染料和最小密度，同 [`build`]。
fn sheet_dyes(sheet: &Sheet) -> Result<grain::Dyes> {
    let dye = |name| -> Result<Spectrum> {
        Ok(normalize_peak(clamped(
            sheet.curve("spectral_dye_density", name)?,
        )))
    };
    Ok(grain::Dyes {
        dye: [dye("cyan")?, dye("magenta")?, dye("yellow")?],
        dmin: clamped(sheet.curve("spectral_dye_density", "minimum_density")?),
    })
}

fn split_note(result: &split::Split, templates: &[Curve; 3], template: &Source) -> String {
    let mut shifts = Vec::new();
    for (j, name) in ["青", "品", "黄"].iter().enumerate() {
        // 模板峰的波长平移到哪里（第 12.4 节的“青 +21.5 nm”）。
        let peak = templates[j]
            .iter()
            .max_by(|a, b| a[1].total_cmp(&b[1]))
            .expect("模板不是空的")[0];
        let moved = 1000.0 / (1000.0 / peak + result.params[j][1]);
        shifts.push(format!("{name} {:+.1} nm", moved - peak));
    }
    let [lo, hi] = result.range;
    format!(
        "染料：手册只有中灰和最小密度，按胶片模型规格第 12.1 节拆分（D-31）：模板 {}（{} {}）的三条在波数上平移，{}；中灰 − 最小密度在 {:.0}–{:.0} nm 的拟合均方根 {:.3}，残差按比例分配（{:.0} nm 处的分配系数 青 {:.3}、品 {:.3}、黄 {:.3}）；之后峰值归一。",
        template.id,
        template.publication,
        template.edition,
        shifts.join("、"),
        spectral::lambda(lo),
        spectral::lambda(hi),
        result.rms,
        spectral::lambda(hi),
        result.ratio_at_end[0],
        result.ratio_at_end[1],
        result.ratio_at_end[2],
    )
}

/// 折线在 `x` 上的值：线性插值，范围外取端点值。
pub fn at(curve: &Curve, x: f64) -> f64 {
    let last = curve.len() - 1;
    if x <= curve[0][0] {
        return curve[0][1];
    }
    if x >= curve[last][0] {
        return curve[last][1];
    }
    let i = curve.partition_point(|p| p[0] <= x).clamp(1, last);
    let (a, b) = (curve[i - 1], curve[i]);
    a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1])
}

/// 重采样到网格，范围外取端点值（第 16.1 节：染料、最小密度）。
fn clamped(curve: &Curve) -> Spectrum {
    std::array::from_fn(|i| at(curve, spectral::lambda(i)))
}

/// 光谱感光度（lg）重采样到网格；范围外按端点 20 nm 内的对数斜率往外降，往外是升的就取端点值
/// （第 16.1 节）。
fn log_sensitivity(curve: &Curve) -> Spectrum {
    let lo = curve[0][0];
    let hi = curve[curve.len() - 1][0];
    let w = SENSITIVITY_SLOPE_WINDOW;
    let slope_lo = ((at(curve, lo + w) - at(curve, lo)) / w).max(0.0);
    let slope_hi = ((at(curve, hi) - at(curve, hi - w)) / w).min(0.0);
    std::array::from_fn(|i| {
        let lambda = spectral::lambda(i);
        if lambda < lo {
            at(curve, lo) - slope_lo * (lo - lambda)
        } else if lambda > hi {
            at(curve, hi) + slope_hi * (lambda - hi)
        } else {
            at(curve, lambda)
        }
    })
}

/// 峰值归一：网格上的最大值为 1（第 11.1 节）。先按写出的小数位数取整，取整后最大值正好是 1。
fn normalize_peak(curve: Spectrum) -> Spectrum {
    let peak = curve.iter().copied().fold(f64::MIN, f64::max);
    curve.map(|v| v / peak)
}

/// 定点小数；不写 “-0.000000”。
fn number(value: f64) -> String {
    let text = format!("{value:.DECIMALS$}");
    if text
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        text.trim_start_matches('-').to_string()
    } else {
        text
    }
}

fn string(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

/// 81 个数，每行 9 个，行尾注明波长。
fn spectrum_array(values: &Spectrum) -> String {
    let mut out = String::from("[\n");
    for (row, chunk) in values.chunks(9).enumerate() {
        let first = spectral::lambda(row * 9);
        let last = spectral::lambda(row * 9 + chunk.len() - 1);
        let line: Vec<String> = chunk.iter().map(|&v| number(v)).collect();
        let _ = writeln!(out, "    {},  # {first:.0}–{last:.0} nm", line.join(", "));
    }
    out.push(']');
    out
}

fn curve_array(points: &Curve) -> String {
    let mut out = String::from("[\n");
    for p in points {
        let _ = writeln!(out, "    [{}, {}],", p[0], p[1]);
    }
    out.push(']');
    out
}

/// 写成胶片包的文本（film-data.md 第 3 节）。
fn render(pack: &Pack, data_version: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# 由 spektrum-digitize pack 按 data/films/stocks.toml 生成，不要手改。格式见 docs/specs/film-data.md。"
    );
    let _ = writeln!(out, "format = {FORMAT}");
    let _ = writeln!(out, "id = {}", string(&pack.id));
    let _ = writeln!(out, "kind = {}", string(pack.kind.as_str()));
    let _ = writeln!(out, "name = {}", string(&pack.name));
    let _ = writeln!(out, "data_version = {}", string(data_version));
    let _ = writeln!(
        out,
        "generated_by = {}",
        string(&format!("spektrum-digitize {}", env!("CARGO_PKG_VERSION")))
    );
    let _ = writeln!(out, "license = {}", string(LICENSE));
    let _ = writeln!(out, "notes = [");
    for note in &pack.notes {
        let _ = writeln!(out, "    {},", string(note));
    }
    let _ = writeln!(out, "]");
    for (source, used_for) in &pack.sources {
        let _ = writeln!(out, "\n[[source]]");
        let _ = writeln!(out, "publisher = {}", string(&source.publisher));
        let _ = writeln!(out, "publication = {}", string(&source.publication));
        let _ = writeln!(out, "title = {}", string(&source.title));
        let _ = writeln!(out, "edition = {}", string(&source.edition));
        let _ = writeln!(out, "url = {}", string(&source.url));
        let _ = writeln!(out, "sha256 = {}", string(&source.sha256));
        let _ = writeln!(out, "copyright = {}", string(&source.copyright));
        let list: Vec<String> = used_for.iter().map(|u| string(u)).collect();
        let _ = writeln!(out, "used_for = [{}]", list.join(", "));
    }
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
    if let Some(dmin) = &pack.dmin {
        let _ = writeln!(out, "dmin = {}", spectrum_array(dmin));
    }
    let _ = writeln!(
        out,
        "\n[spectral.sensitivity]  # lg(cm²/erg)，按感光层：红感（青染料形成）、绿感、蓝感"
    );
    for (name, values) in ["red", "green", "blue"].iter().zip(&pack.sensitivity) {
        let _ = writeln!(out, "{name} = {}", spectrum_array(values));
    }
    let _ = writeln!(out, "\n[spectral.dye]  # 光谱密度，峰值归一");
    for (name, values) in ["cyan", "magenta", "yellow"].iter().zip(&pack.dye) {
        let _ = writeln!(out, "{name} = {}", spectrum_array(values));
    }
    let _ = writeln!(
        out,
        "\n[characteristic]  # 中灰的特性曲线，读出的折线原样：[lg H（lx·s）, 积分密度]"
    );
    let _ = writeln!(out, "densitometry = {}", string(pack.densitometry));
    for (name, points) in ["red", "green", "blue"].iter().zip(&pack.characteristic) {
        let _ = writeln!(out, "{name} = {}", curve_array(points));
    }
    if let Some(sp) = &pack.spatial {
        let _ = writeln!(
            out,
            "\n[spatial]  # 乳剂散射、片基反射光晕与 DIR 化学扩散（film-data.md 第 3.1 节，D-35）"
        );
        let _ = writeln!(
            out,
            "scatter_um = [{}, {}, {}]",
            sp.scatter_um[0], sp.scatter_um[1], sp.scatter_um[2]
        );
        let _ = writeln!(out, "halation_radius_um = {}", sp.halation_radius_um);
        let _ = writeln!(
            out,
            "halation_weight = [{}, {}, {}]",
            sp.halation_weight[0], sp.halation_weight[1], sp.halation_weight[2]
        );
        let _ = writeln!(
            out,
            "dir_sigma_um = [{}, {}, {}]",
            sp.dir_sigma_um[0], sp.dir_sigma_um[1], sp.dir_sigma_um[2]
        );
        let _ = writeln!(out, "dir_matrix = [");
        for row in &sp.dir_matrix {
            let _ = writeln!(out, "    [{}, {}, {}],", row[0], row[1], row[2]);
        }
        let _ = writeln!(out, "]");
    }
    if let Some(gr) = &pack.granularity {
        let _ = writeln!(
            out,
            "\n[granularity]  # 物理颗粒度：[染料量, 染料量的 sigma_aperture]（film-data.md 第 3.1 节，D-35）"
        );
        let _ = writeln!(out, "aperture_um = {}", gr.aperture_um);
        let _ = writeln!(out, "cloud_diameter_um = {}", gr.cloud_diameter_um);
        for (name, points) in ["red", "green", "blue"].iter().zip(&gr.curves) {
            let _ = writeln!(out, "{name} = {}", curve_array(points));
        }
    }
    out
}

/// 今天的日期（UTC），YYYY-MM-DD。
pub fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    civil_date(i64::try_from(seconds / 86_400).unwrap_or(0))
}

/// 1970-01-01 起的天数 → 公历日期（Howard Hinnant 的 civil_from_days）。
fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
