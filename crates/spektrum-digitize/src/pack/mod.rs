//! 胶片包（`docs/specs/film-data.md`，D-32）：按手写的 `data/films/stocks.toml`，从
//! `data/datasheets/` 里数字化的手册数据生成 `data/films/<编号>.toml`。
//!
//! 做的事都是“把手册的数据补齐成模型要的格子”：重采样到 380–780 nm 每 5 nm（胶片模型规格第 2 节）、
//! 超出手册所画范围的外推（第 16.1 节）、只有中灰的手册拆染料（第 12.1 节）、染料峰值归一
//! （第 11.1 节）。特性曲线按读出的折线原样放；`stocks.toml` 写了 `characteristic_smoothing` 的，只把指定的一段
//! 判为画图痕迹的局部修平（[`smooth_segment`]，film-data.md 第 2 节，D-10 补充）。生成的文本交给引擎的
//! `FilmStock::from_toml` 校验。

mod bw;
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
use spektrum_core::densitometry::STATUS_A;
use spektrum_core::film::reference::{curve_lookup, luminance, negative_exposure, scan};
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{
    DonorSpatial, FilmModel, FilmStock, MIDDLE_GRAY, SpatialParams, StockKind, hill_release,
    integral_densities, spectral_density,
};

use crate::chain::color::{delta_e00, lab};
use crate::check::read_csv;
use crate::recipe::{Recipe, Source};

/// 读出的一条曲线：[x, y] 的折线，横坐标递增。
pub type Curve = Vec<[f64; 2]>;

/// 胶片包的格式版本（film-data.md 第 3、3.1–3.4 节）：Phase 2 起统一写第 4 版。
const FORMAT: u32 = 4;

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

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum LogHRefSpec {
    Explicit(f64),
    Auto(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StockEntry {
    id: String,
    name: String,
    kind: String,
    /// 彩色负片推荐默认印放介质编号（film-data.md 第 3.3 节，修订 D-34）；仅 `kind = "negative"` 可写。
    recommended_paper: Option<String>,
    datasheet: String,
    log_h_ref: Option<LogHRefSpec>,
    illuminant: Option<String>,
    dyes: Option<DyeSource>,
    /// 手册未附 MTF 曲线时（如 Gold 200 / UltraMax 400），指定同系列模板手册的 MTF。
    mtf_template: Option<String>,
    halation_radius_um: Option<f64>,
    /// 彩色写三层 `[红, 绿, 蓝]`，黑白负片写一个数（胶片模型规格第 22.5 节）。
    halation_weight: Option<HalationWeight>,
    /// DIR 抑制矩阵的层间（非对角）项，对角写 0：对角项由手册 MTF 拟合（[`calibrate_dir`]）。
    dir_interlayer: Option<[[f64; 3]; 3]>,
    /// 非线性竞争释放半饱和常数 `[κ_R, κ_G, κ_B] ∈ (0, 1]`（格式第 4 版，规格第 24.2 节）。
    dir_kappa: Option<[f64; 3]>,
    /// 非线性竞争释放 Hill 指数 `γ_r > 0`（格式第 4 版，规格第 24.2 节）。
    dir_gamma: Option<f64>,
    /// 富士第 4 青感层（CL 捐助层）空间耦合配置（格式第 4 版，规格第 24.3 节）。
    donor: Option<DonorConfig>,
    /// 附加进胶片包 `notes` 的人工说明（例如明确某款富士胶片手册无第 4 青感层）。
    note: Option<String>,
    /// 手册特性曲线上判为画图痕迹的局部修平（film-data.md 第 2 节，D-10 补充）；只有彩色胶片、相纸能写。
    characteristic_smoothing: Option<Vec<SmoothingSpec>>,
    granularity: Option<GranularityConfig>,
    /// 黑白负片：胶片包用手册特性曲线图里的哪一条（例如 D-76 8 min，胶片模型规格第 22.4 节）。
    curve: Option<String>,
    /// 黑白负片：用光谱感光度图里的哪一条判据（`d_1_0`，第 22.2 节）。
    sensitivity: Option<String>,
    /// 黑白负片：镜头滤镜 `yellow`、`orange`、`red`、`green` 各用 `data/datasheets/` 里哪一份滤镜曲线。
    filters: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
enum HalationWeight {
    Mono(f64),
    Layers([f64; 3]),
}

/// 特性曲线的一段局部修平（film-data.md 第 2 节，D-10 补充）。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SmoothingSpec {
    /// `red`、`green` 或 `blue`。
    layer: String,
    /// 换掉的一段 `[a, b]`（lg H）：这段里的点改成拟合值。
    window: [f64; 2],
    /// 拟合范围 `[lo, hi]`（lg H，含 `window`）：范围内、`window` 以外的点做三次最小二乘。
    fit: [f64; 2],
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct DonorConfig {
    /// 第 4 青感捐助层对红/绿/蓝三层的抑制权重 `[B_R, B_G, B_B]`（单位 lg H）。
    weights: [f64; 3],
    /// 第 4 层竞争释放半饱和常数 `κ_CL ∈ (0, 1]`。
    kappa: f64,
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
    /// 手册给出的 48 μm 孔径 Diffuse RMS Granularity 标称值（乘 1000 后的整数，如富士 Pro 400H = 4，Velvia 50 = 9）。
    rms_at_1: Option<f64>,
    /// 反转片 `rms_at_1` 的密度 1.0 口径（规格第 21.4 节，D-39）：`"gross"`（总视觉密度 1.0，扣绿层 D-min）或 `"net"`（高于最小密度 1.0）。
    rms_basis: Option<String>,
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

/// 反转片单数 48 μm 视觉 RMS 标定参数（Siedentopf 平方根模型，规格第 21.4 节，D-39）。
#[derive(Clone, Copy, Debug)]
struct ReversalRms {
    /// 手册标称值（×1000）。
    rms: f64,
    /// `true` 表示总视觉密度 1.0（需扣绿层 D-min）；`false` 表示高于最小密度 1.0（净密度 1.0）。
    gross: bool,
}

/// 一个胶片包的内容（还没写成文本）。
struct Pack {
    id: String,
    kind: StockKind,
    name: String,
    recommended_paper: Option<String>,
    notes: Vec<String>,
    sources: Vec<(Source, Vec<&'static str>)>,
    exposure: Option<(String, f64)>,
    /// 反转片三层锚点相对 `log_h_ref` 的平移（film-data.md 第 3.5 节）；`None` 时不写。
    layer_shift: Option<[f64; 3]>,
    /// 反转片：`log_h_ref = "auto_neutral"`，建表后按 0 档 18% 灰在 D65 观看下中性、亮度 0.18 反求三层锚点
    /// （胶片模型规格第 21.1 节，2026-12-04 修订 D-39）。
    auto_log_h_ref: bool,
    /// 手册标称 ISO（若有，供反转片曝光锚点对照记录）。
    iso_speed: Option<f64>,
    sensitivity: [Spectrum; 3],
    /// 富士第 4 青感层（CL 捐助层）光谱感光度（格式第 4 版，规格第 24.3 节）。
    donor_sensitivity: Option<Spectrum>,
    dye: [Spectrum; 3],
    dmin: Option<Spectrum>,
    densitometry: &'static str,
    characteristic: [Curve; 3],
    /// 特性曲线有没有按 `characteristic_smoothing` 局部修平过（决定胶片包里那一节的注释）。
    characteristic_smoothed: bool,
    spatial: Option<SpatialParams>,
    granularity: Option<PackGranularity>,
    /// 负片：颗粒度的倍数要按单个视觉密度颗粒度定的。
    visual_rms: Option<VisualRms>,
    /// 反转片：Siedentopf 平方根颗粒度标定。
    reversal_rms: Option<ReversalRms>,
    /// 相机胶片：拟合 DIR 对角项要贴合的三层 MTF（手册的，或借用的模板手册的；单条 visual 时三层同一条）。
    mtf_target: Option<[Curve; 3]>,
    /// 黑白负片：镜头滤镜的漫射光谱密度，黄、橙、红、绿（格式第 3 版，胶片模型规格第 22.2 节）。
    filters: Option<[Spectrum; 4]>,
    /// 黑白相纸：（号数，特性曲线），号数严格递增（格式第 3 版，第 22.7 节）。
    grades: Vec<(f64, Curve)>,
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
        if entry.characteristic_smoothing.is_some()
            && matches!(entry.kind.as_str(), "bw_negative" | "bw_paper")
        {
            bail!("胶片包 {}：黑白不支持 characteristic_smoothing", entry.id);
        }
        let pack = match entry.kind.as_str() {
            "bw_negative" => bw::build_negative(datasheets, entry),
            "bw_paper" => bw::build_paper(datasheets, entry),
            _ => build(datasheets, entry),
        };
        packs.push(pack.with_context(|| format!("胶片包 {}", entry.id))?);
    }
    // 校验每款彩色负片的 recommended_paper 指向真实存在的印放介质或内置直扫配置。
    for pack in &packs {
        if let Some(paper_id) = &pack.recommended_paper {
            let valid_media = packs
                .iter()
                .any(|p| p.id == *paper_id && p.kind.is_print_media())
                || spektrum_core::film::is_direct_scan_id(paper_id);
            if !valid_media {
                bail!(
                    "胶片包 {} 的 recommended_paper = “{paper_id}” 不是已知的彩色印放介质或内置直扫配置",
                    pack.id
                );
            }
        }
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
    // 黑白负片（第 22.5 节）：配一款黑白相纸建表，按手册 MTF 拟合邻接效应的标量对角项。
    if let Some(bw_paper) = packs.iter().find(|p| p.kind == StockKind::BwPaper) {
        let bw_paper = FilmStock::from_toml(&render(bw_paper, "provisional"))
            .with_context(|| format!("胶片包 {}", bw_paper.id))?;
        for pack in packs.iter_mut().filter(|p| p.kind == StockKind::BwNegative) {
            let stock = FilmStock::from_toml(&render(pack, "provisional"))
                .with_context(|| format!("邻接系数为 0 的胶片包 {} 通不过引擎的校验", pack.id))?;
            let model = FilmModel::build(&stock, &bw_paper)
                .map_err(|e| anyhow::anyhow!("建 {} 的表：{e:?}", pack.id))?;
            calibrate_dir(pack, &model)
                .with_context(|| format!("胶片包 {} 的邻接效应", pack.id))?;
            bw::check_dir_rows(pack)?;
        }
    } else if packs.iter().any(|p| p.kind == StockKind::BwNegative) {
        bail!("stocks.toml 里有黑白负片，却没有黑白相纸");
    }
    // 彩色正片（反转片，D-39）：单卷直扫建表，依次自动求解三层锚点（若为 auto_neutral）、拟合 DIR 对角项与 Siedentopf 颗粒度。
    for pack in packs.iter_mut().filter(|p| p.kind == StockKind::Reversal) {
        let stock = FilmStock::from_toml(&render(pack, "provisional"))
            .with_context(|| format!("临时胶片包 {} 通不过引擎的校验", pack.id))?;
        let mut model = FilmModel::build_reversal(&stock)
            .map_err(|e| anyhow::anyhow!("建反转片 {} 的表：{e:?}", pack.id))?;
        if pack.auto_log_h_ref {
            calibrate_reversal_anchors(pack, &mut model)
                .with_context(|| format!("胶片包 {} 的曝光锚定", pack.id))?;
        }
        calibrate_dir(pack, &model).with_context(|| format!("胶片包 {} 的 DIR", pack.id))?;
        calibrate_reversal_grain(pack, &model)
            .with_context(|| format!("胶片包 {} 的颗粒度", pack.id))?;
        // 最终自检：确认带拟合 DIR 对角项与颗粒度的胶片包能通过引擎完整建表。
        let final_stock = FilmStock::from_toml(&render(pack, "provisional"))
            .with_context(|| format!("拟合后的反转片 {} 通不过引擎校验", pack.id))?;
        FilmModel::build_reversal(&final_stock)
            .map_err(|e| anyhow::anyhow!("拟合后的反转片 {} 建表失败：{e:?}", pack.id))?;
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
        // 格式由第 3 版升到第 4 版且数据未变时（如相纸、黑白相纸），只改 `format` 行并沿用原来的 data_version。
        let upgraded = existing
            .as_deref()
            .map(|text| text.replacen("\nformat = 3\n", "\nformat = 4\n", 1));
        let text = match (&upgraded, previous_version) {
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
        "reversal" => StockKind::Reversal,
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
        let log_h_ref = match &entry.log_h_ref {
            Some(LogHRefSpec::Explicit(v)) => *v,
            _ => bail!("按相机挡数换算特性曲线要写显式数值 log_h_ref"),
        };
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
    let characteristic_smoothed = match &entry.characteristic_smoothing {
        Some(specs) => {
            if specs.is_empty() {
                bail!("characteristic_smoothing 不能是空表");
            }
            for spec in specs {
                let (k, layer_name) = match spec.layer.as_str() {
                    "red" => (0, "红"),
                    "green" => (1, "绿"),
                    "blue" => (2, "蓝"),
                    other => bail!(
                        "characteristic_smoothing 的 layer = “{other}”，只能是 red、green、blue"
                    ),
                };
                let s = smooth_segment(&mut characteristic[k], spec.window, spec.fit)
                    .with_context(|| format!("修平{layer_name}层特性曲线"))?;
                notes.push(format!(
                    "特性曲线局部修平（film-data.md 第 2 节，D-10 补充）：{layer_name}层 lg H {}…{} 的手册读数判为画图痕迹，换成 [{}, {}] 内窗口外 {} 个点的三次最小二乘，两端残差线性接上（和原折线连续）；最大改动 {:+.4}（lg H {:.3}），窗口外拟合残差最大 {:.4}。原始读数不动，仍在 data/datasheets/{}/。",
                    spec.window[0],
                    spec.window[1],
                    spec.fit[0],
                    spec.fit[1],
                    s.fit_points,
                    s.max_change,
                    s.max_change_at,
                    s.max_residual,
                    entry.datasheet,
                ));
            }
            true
        }
        None => false,
    };
    let sensitivity = [
        log_sensitivity(sheet.curve("spectral_sensitivity", "cyan_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "magenta_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "yellow_forming")?),
    ];
    let donor_sensitivity = match &entry.donor {
        Some(donor_cfg) => {
            if kind != StockKind::Negative {
                bail!("donor（第 4 青感捐助层）只允许写在彩色负片上");
            }
            let raw_cl = sheet.curve("spectral_sensitivity", "cyan_sensitive")?;
            let spec = log_sensitivity(raw_cl);
            let peak_nm = raw_cl
                .iter()
                .max_by(|a, b| a[1].total_cmp(&b[1]))
                .map_or(0.0, |p| p[0]);
            notes.push(format!(
                "第 4 青感捐助层（胶片模型规格第 24.3 节）：从手册光谱感光度图提取 cyan_sensitive 虚线（峰 {peak_nm:.1} nm，按第 16.1 节端点 20 nm 对数斜率外推），L2 抑制权重 {:?} lg H，竞争释放 κ_CL = {}。",
                donor_cfg.weights, donor_cfg.kappa
            ));
            Some(spec)
        }
        None => None,
    };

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
        StockKind::PrintFilm | StockKind::Reversal => sheet
            .curve("spectral_dye_density", "minimum_density")
            .ok()
            .map(clamped),
        StockKind::BwNegative | StockKind::BwPaper => unreachable!("黑白在 build 开头分走"),
    };
    let mut auto_log_h_ref = false;
    let exposure = match kind {
        StockKind::Negative => {
            let illuminant = entry.illuminant.clone().context("负片要写 illuminant")?;
            let log_h_ref = match &entry.log_h_ref {
                Some(LogHRefSpec::Explicit(v)) => *v,
                Some(LogHRefSpec::Auto(s)) => bail!("负片不支持 log_h_ref = “{s}”"),
                None => bail!("负片要写 log_h_ref"),
            };
            Some((illuminant, log_h_ref))
        }
        StockKind::Reversal => {
            let illuminant = entry.illuminant.clone().context("反转片要写 illuminant")?;
            let log_h_ref = match &entry.log_h_ref {
                Some(LogHRefSpec::Explicit(v)) => *v,
                Some(LogHRefSpec::Auto(s)) if s == "auto_neutral" => {
                    auto_log_h_ref = true;
                    let x0 = characteristic
                        .iter()
                        .map(|c| c[0][0])
                        .fold(f64::MIN, f64::max);
                    let x1 = characteristic
                        .iter()
                        .map(|c| c[c.len() - 1][0])
                        .fold(f64::MAX, f64::min);
                    0.5 * (x0 + x1)
                }
                Some(LogHRefSpec::Auto(s)) => {
                    bail!("反转片不认得 log_h_ref = “{s}”（仅支持数值或 \"auto_neutral\"）")
                }
                None => bail!("反转片要写 log_h_ref（数值或 \"auto_neutral\"）"),
            };
            Some((illuminant, log_h_ref))
        }
        StockKind::Paper | StockKind::PrintFilm => {
            if entry.illuminant.is_some() || entry.log_h_ref.is_some() {
                bail!("相纸和电影正片不写 illuminant、log_h_ref");
            }
            None
        }
        StockKind::BwNegative | StockKind::BwPaper => unreachable!("黑白在 build 开头分走"),
    };

    let mut mtf_target = None;
    let mut visual_rms = None;
    let mut reversal_rms = None;
    let (spatial, granularity) = match kind {
        StockKind::Negative | StockKind::Reversal => {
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
            let fit = if kind == StockKind::Reversal {
                spatial::fit_mtf_reversal(&mtf_curves)?
            } else {
                spatial::fit_mtf(&mtf_curves)?
            };
            let scatter_um = fit.channels.map(|c| c.scatter_um);
            let dir_sigma_um = fit.channels.map(|c| c.dir_sigma_um);
            let halation_radius_um = entry
                .halation_radius_um
                .context("相机胶片要写 halation_radius_um")?;
            let halation_weight = match entry.halation_weight {
                Some(HalationWeight::Layers(w)) => w,
                Some(HalationWeight::Mono(_)) => bail!("彩色胶片的 halation_weight 写三层"),
                None => bail!("相机胶片要写 halation_weight"),
            };
            let interlayer = entry
                .dir_interlayer
                .context("相机胶片要写 dir_interlayer")?;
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

            let gcfg = entry
                .granularity
                .as_ref()
                .context("相机胶片要写 granularity")?;
            let curves = if kind == StockKind::Reversal && gcfg.template.is_none() {
                let rms = gcfg.rms_at_1.context(
                    "反转片颗粒度要写 rms_at_1（48 μm 视觉密度 1.0 Diffuse RMS × 1000）",
                )?;
                let gross = match gcfg.rms_basis.as_deref() {
                    Some("gross") => true,
                    Some("net") => false,
                    Some(other) => {
                        bail!(
                            "反转片 granularity.rms_basis 认不得 “{other}”（仅支持 \"gross\" 或 \"net\"）"
                        )
                    }
                    None => bail!("反转片 granularity 要写 rms_basis（\"gross\" 或 \"net\"）"),
                };
                reversal_rms = Some(ReversalRms { rms, gross });
                // 占位折线，建表后由 calibrate_reversal_grain 按 Siedentopf 模型填满。
                [
                    vec![[0.0, 0.0], [1.0, 0.001]],
                    vec![[0.0, 0.0], [1.0, 0.001]],
                    vec![[0.0, 0.0], [1.0, 0.001]],
                ]
            } else {
                let dyes = grain::Dyes {
                    dye,
                    dmin: dmin.context("负片没有最小密度")?,
                };
                match &gcfg.template {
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
                            sources
                                .push((tmpl.recipe.source.clone(), vec!["granularity_template"]));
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
                    dir_kappa: entry.dir_kappa.unwrap_or([1.0; 3]),
                    dir_gamma: entry.dir_gamma.unwrap_or(1.0),
                    donor: entry.donor.map(|d| DonorSpatial {
                        weights: d.weights,
                        kappa: d.kappa,
                    }),
                }),
                Some(PackGranularity {
                    aperture_um: gcfg.aperture_um,
                    cloud_diameter_um: gcfg.cloud_diameter_um,
                    curves,
                }),
            )
        }
        StockKind::BwNegative | StockKind::BwPaper => unreachable!("黑白在 build 开头分走"),
        StockKind::Paper | StockKind::PrintFilm => {
            if entry.halation_radius_um.is_some()
                || entry.halation_weight.is_some()
                || entry.dir_interlayer.is_some()
                || entry.dir_kappa.is_some()
                || entry.dir_gamma.is_some()
                || entry.donor.is_some()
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
    if entry.recommended_paper.is_some() && kind != StockKind::Negative {
        bail!("recommended_paper 只允许写在彩色负片（kind = \"negative\"）上");
    }
    if let Some(extra) = &entry.note {
        notes.push(extra.clone());
    }
    let iso_speed = sheet.recipe.check.as_ref().and_then(|c| c.speed);
    sources.insert(0, (sheet.recipe.source.clone(), used_for));

    Ok(Pack {
        id: entry.id.clone(),
        kind,
        name: entry.name.clone(),
        recommended_paper: entry.recommended_paper.clone(),
        notes,
        sources,
        exposure,
        layer_shift: None,
        auto_log_h_ref,
        iso_speed,
        sensitivity,
        donor_sensitivity,
        dye,
        dmin,
        densitometry,
        characteristic,
        characteristic_smoothed,
        spatial,
        granularity,
        visual_rms,
        reversal_rms,
        mtf_target,
        filters: None,
        grades: Vec::new(),
    })
}

/// 反转片三层锚点（规格第 21.1 节，2026-12-04 修订 D-39；审计 2026-12-03 第 2 条方案丙）：
///
/// 1. 手册字面的单一锚点 `x_lit`：三层同一个 lg H，0 档 18% 灰输出 Rec.2020 亮度 0.18（修订前的做法），
///    单调二分，只用来记下原厂中灰的偏色和牛顿法的初值；
/// 2. 三层锚点 `x_k`：0 档 18% 灰在第 k 层落在 `x_k`，查染料量曲线后透射扫描，输出 `(0.18, 0.18, 0.18)`——
///    片基白归一的 D65 观看下视觉中性、亮度 0.18。按胶片包自己的染料光谱算，牛顿法（中心差分雅可比）解到
///    `max |lg rgb_k − lg 0.18| < 10⁻¹³`。大面积中灰上 DIR 和沿错开的中灰建的前向中性补偿严格抵消
///    （第 24.2 节），所以不用走 DIR；
/// 3. 写进胶片包：`log_h_ref = x_G`，`layer_shift = [x_R − x_G, 0, x_B − x_G]`（各取 6 位小数）。
///
/// 曲线形状、Dmin、Dmax 都不动：只在曝光轴上逐层平移，相当于镜头前加一片 CC 滤镜。
fn calibrate_reversal_anchors(pack: &mut Pack, model: &mut FilmModel) -> Result<()> {
    // 0 档中灰的 lg E_k（曝光表对平坦光谱的值，约为 lg 0.18）：锚点只是 lg H 上的加数，
    // `lg H_k = e_k − lg 0.18 + x_k`（第 4.4 节）。
    model.log_h_ref = 0.0;
    model.layer_shift = [0.0; 3];
    let e_log: [f64; 3] = {
        let base = negative_exposure(model, 0.0, [MIDDLE_GRAY; 3]);
        std::array::from_fn(|k| base[k] + MIDDLE_GRAY.log10())
    };
    let gray_rgb = |anchors: [f64; 3]| -> [f64; 3] {
        let log_h: [f64; 3] = std::array::from_fn(|k| e_log[k] - MIDDLE_GRAY.log10() + anchors[k]);
        scan(model, curve_lookup(&model.negative_curve, log_h)).rgb
    };

    // 手册字面：三层同一个锚点，亮度 0.18，单调二分。
    let [x0, x1] = model.negative_curve.range;
    let y_at = |x: f64| luminance(gray_rgb([x; 3]));
    let y_lo = y_at(x0);
    let y_hi = y_at(x1);
    if !(y_lo < MIDDLE_GRAY && MIDDLE_GRAY < y_hi) {
        bail!(
            "反转片 {} 亮度范围 [{y_lo:.5}, {y_hi:.5}] 不包含 {MIDDLE_GRAY}",
            pack.id
        );
    }
    let (mut lo, mut hi) = (x0, x1);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if y_at(mid) < MIDDLE_GRAY {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let literal = 0.5 * (lo + hi);

    // 三层锚点：输出 (0.18, 0.18, 0.18)。
    let residual = |anchors: [f64; 3]| -> Result<[f64; 3]> {
        let rgb = gray_rgb(anchors);
        if !rgb.iter().all(|&v| v.is_finite() && v > 0.0) {
            bail!("反转片 {} 的中灰输出 {rgb:?} 不是有限正数", pack.id);
        }
        Ok(rgb.map(|v| v.log10() - MIDDLE_GRAY.log10()))
    };
    const STEP: f64 = 1e-6;
    let mut x = [literal; 3];
    let mut f = residual(x)?;
    let mut iterations = 0;
    while f.iter().fold(0.0f64, |m, v| m.max(v.abs())) >= 1e-13 {
        iterations += 1;
        if iterations > 50 {
            bail!(
                "反转片 {} 的三层锚点 50 次迭代没有收敛（残差 {f:?}）",
                pack.id
            );
        }
        let mut jacobian = [[0.0; 3]; 3];
        for j in 0..3 {
            let mut plus = x;
            let mut minus = x;
            plus[j] += STEP;
            minus[j] -= STEP;
            let (fp, fm) = (residual(plus)?, residual(minus)?);
            for k in 0..3 {
                jacobian[k][j] = (fp[k] - fm[k]) / (2.0 * STEP);
            }
        }
        let step = crate::chain::solve3(jacobian, f.map(|v| -v))
            .with_context(|| format!("反转片 {} 的锚点雅可比奇异", pack.id))?;
        for k in 0..3 {
            x[k] += step[k];
        }
        f = residual(x)?;
    }
    let round6 = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
    let log_h_ref = round6(x[1]);
    let shift = [round6(x[0] - x[1]), 0.0, round6(x[2] - x[1])];
    if let Some((_, ref_slot)) = &mut pack.exposure {
        *ref_slot = log_h_ref;
    }
    pack.layer_shift = Some(shift);

    // 记进说明：三层锚点的中灰、手册字面的中灰（偏色、Status A 三层差）。
    let anchors: [f64; 3] = std::array::from_fn(|k| log_h_ref + shift[k]);
    let rgb = gray_rgb(anchors);
    let white = scan(model, [0.0; 3]).xyz;
    let products = spectral::products(&STATUS_A);
    let base = pack.dmin.unwrap_or([0.0; COUNT]);
    let base_density = integral_densities(&products, &base);
    let status_a = |c: [f64; 3]| -> [f64; 3] {
        let d = integral_densities(&products, &spectral_density(&base, &pack.dye, c));
        std::array::from_fn(|k| d[k] - base_density[k])
    };
    let log_h: [f64; 3] = std::array::from_fn(|k| e_log[k] - MIDDLE_GRAY.log10() + anchors[k]);
    let d_neutral = status_a(curve_lookup(&model.negative_curve, log_h));
    let c_literal = curve_lookup(
        &model.negative_curve,
        std::array::from_fn(|k| e_log[k] - MIDDLE_GRAY.log10() + literal),
    );
    let d_literal = status_a(c_literal);
    let lab_literal = lab(scan(model, c_literal).xyz, white);
    let de_literal = delta_e00(lab_literal, [lab_literal[0], 0.0, 0.0]);
    let iso_note = pack.iso_speed.map_or_else(String::new, |iso| {
        let iso_hm = (10.0 / iso).log10();
        format!(
            "；ISO 2240 经验点 lg(10/{iso:.0}) = {iso_hm:.3}，绿层锚点差 {:+.3} lg",
            log_h_ref - iso_hm
        )
    });
    pack.notes.push(format!(
        "曝光锚定（胶片模型规格第 21.1 节，2026-12-04 修订 D-39）：三层各一个锚点，由 0 档 18% 灰在 D65 观看、片基白归一下输出 (0.18, 0.18, 0.18)（视觉中性、Rec.2020 亮度 0.18）反求（牛顿法 {iterations} 次），log_h_ref = {log_h_ref}（绿层），layer_shift = [{}, 0, {}]（红、蓝层相对绿层在曝光轴上的平移，相当于镜头前一片 CC 滤镜；曲线形状、Dmin、Dmax 不变），实测 RGB = [{:.6}, {:.6}, {:.6}]；中灰的 Status A 净密度三层差 R−G {:+.3}、B−G {:+.3}（D65 视觉中性要的平衡）。手册字面（三层同一锚点 {:.6}，亮度 0.18）：Status A 三层差 R−G {:+.3}、B−G {:+.3}，CIE a* = {:+.2}、b* = {:+.2}，对中性 ΔE00 = {:.2}{iso_note}。",
        shift[0],
        shift[2],
        rgb[0],
        rgb[1],
        rgb[2],
        d_neutral[0] - d_neutral[1],
        d_neutral[2] - d_neutral[1],
        literal,
        d_literal[0] - d_literal[1],
        d_literal[2] - d_literal[1],
        lab_literal[1],
        lab_literal[2],
        de_literal,
    ));
    model.log_h_ref = log_h_ref;
    model.layer_shift = shift;
    Ok(())
}

/// DIR 抑制矩阵的对角项由手册 MTF 拟合（修订 D-35；胶片模型规格第 24.2 节）：
/// `model` 是引擎按胶片包（对角为 0）建的表，取中灰正常曝光点处各层归一化竞争释放斜率
/// `β_k = |dr_k(a_k(x))/dx|`（及可选富士第 4 青感层 `β_CL`），逐行最小二乘拟合对角自抑制项
/// `A_jj ≥ 0`，使解耦非线性 DIR 模型的 MTF（[`spatial::engine_mtf`]）贴合手册 MTF；
/// 非对角层间色彩先验矩阵与第 4 层权重原样保留 `stocks.toml`，彻底与 1D MTF 拟合解耦。
fn calibrate_dir(pack: &mut Pack, model: &FilmModel) -> Result<()> {
    let target = pack.mtf_target.clone().context("相机胶片没有 MTF")?;
    const STEP: f64 = 0.005;
    // 中灰的正常曝光点：反转片三层各一个锚点（规格第 21.1 节），别的三层相同。
    let x = model.log_h_anchors();
    let is_rev = pack.kind == StockKind::Reversal;
    let c_max = model.c_max;
    let sp = pack.spatial.as_mut().context("相机胶片没有空间参数")?;
    let dev = |c: f64, k: usize| -> f64 {
        let u = (c / c_max[k]).clamp(0.0, 1.0);
        if is_rev { 1.0 - u } else { u }
    };
    let hi = curve_lookup(&model.negative_curve, x.map(|v| v + STEP));
    let lo = curve_lookup(&model.negative_curve, x.map(|v| v - STEP));
    let beta: [f64; 3] = std::array::from_fn(|k| {
        let r_hi = hill_release(dev(hi[k], k), sp.dir_kappa[k], sp.dir_gamma);
        let r_lo = hill_release(dev(lo[k], k), sp.dir_kappa[k], sp.dir_gamma);
        ((r_hi - r_lo) / (2.0 * STEP)).abs()
    });
    let (donor_weights, beta_cl) = match sp.donor {
        Some(d) => {
            let r_hi = hill_release(dev(hi[1], 1), d.kappa, sp.dir_gamma);
            let r_lo = hill_release(dev(lo[1], 1), d.kappa, sp.dir_gamma);
            (d.weights, ((r_hi - r_lo) / (2.0 * STEP)).abs())
        }
        None => ([0.0; 3], 0.0),
    };
    let interlayer = sp.dir_matrix;
    let mut rows = [[0.0; 3]; 3];
    let mut rmse = [0.0; 3];
    for j in 0..3 {
        let fit = spatial::fit_dir_row(
            &target[j],
            j,
            sp.scatter_um,
            interlayer[j],
            beta,
            sp.dir_sigma_um,
            donor_weights[j],
            beta_cl,
        )?;
        rows[j] = fit.row;
        rmse[j] = fit.rmse;
    }
    sp.dir_matrix = rows;
    if pack.kind == StockKind::BwNegative {
        pack.notes.push(format!(
            "邻接效应（胶片模型规格第 22.5、24.2 节）：A = a·I（线性退化 κ = 1、γ_r = 1），标量 a 由手册 MTF 拟合：取正常曝光点处归一化银量释放斜率 β = {:.4}，最小二乘使 m_opt(f)·(1 + a β (1 − G(f))) 贴合手册的 MTF，得 a = {}（均方根 {:.2}%）。",
            beta[0], rows[0][0], rmse[0]
        ));
        return Ok(());
    }
    pack.notes.push(format!(
        "DIR 抑制矩阵（胶片模型规格第 24.2 节，修订 D-35）：非线性竞争释放 κ = {:?}、γ_r = {}，非对角层间色彩先验原样保留 stocks.toml；对角自抑制项由 MTF 独立拟合：取中灰正常曝光点处释放斜率 β = [{:.4}, {:.4}, {:.4}]，逐行最小二乘使解耦前向中性补偿 MTF 贴合手册，得对角 [{}, {}, {}] lg H（均方根 红 {:.2}%、绿 {:.2}%、蓝 {:.2}%）。",
        sp.dir_kappa,
        sp.dir_gamma,
        beta[0],
        beta[1],
        beta[2],
        rows[0][0],
        rows[1][1],
        rows[2][2],
        rmse[0],
        rmse[1],
        rmse[2],
    ));
    Ok(())
}

/// 反转片单数 48 μm Diffuse RMS 颗粒度标定（Siedentopf 平方根物理模型，规格第 21.4 节，D-39）。
fn calibrate_reversal_grain(pack: &mut Pack, model: &FilmModel) -> Result<()> {
    let Some(target) = pack.reversal_rms.take() else {
        return Ok(());
    };
    let dyes = grain::Dyes {
        dye: pack.dye,
        dmin: pack.dmin.unwrap_or([0.0; COUNT]),
    };
    let dmin_g = pack.characteristic[1]
        .iter()
        .map(|p| p[1])
        .fold(f64::INFINITY, f64::min);
    let (target_net, basis_note) = if target.gross {
        (
            1.0 - dmin_g,
            format!(
                "总视觉密度 1.0（扣除绿层特性曲线最低密度 D-min = {dmin_g:.3}，对应净视觉密度 {:.3}）",
                1.0 - dmin_g
            ),
        )
    } else {
        (1.0, "高于最小密度 1.0（净视觉密度 1.000）".to_string())
    };
    // 沿引擎里的中灰（三层锚点错开时三层的 lg H 也错开，规格第 21.1 节）。
    let gray = grain::gray_line(model);
    let (curves, c_star, k) =
        grain::siedentopf_reversal(&dyes, gray.iter().rev(), target_net, target.rms)?;
    let granularity = pack.granularity.as_mut().context("反转片没有颗粒度")?;
    granularity.curves = curves;
    pack.notes.push(format!(
        "颗粒度（胶片模型规格第 21.4 节，D-39）：手册给出 {:.0} μm Diffuse RMS = {:.0}（{basis_note}）。按 Siedentopf 平方根物理模型 σ_c,j(c_j) = k·√c_j（c = 0 处 σ = 0，确保高光无截断色偏），沿本款中灰在净视觉密度 {target_net:.3}（染料量 c* = [{:.3}, {:.3}, {:.3}]）处令 ISO 5-3 视觉密度 σ_V = {:.0} × 10⁻³，解得共享系数 k = {k:.6}，按 32 点平方加密网格写入。",
        granularity.aperture_um,
        target.rms,
        c_star[0],
        c_star[1],
        c_star[2],
        target.rms,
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
        "染料：手册只有中灰和最小密度，按胶片模型规格第 12.1、24.1 节带 C-41 有色成色剂（橘色色罩）副吸收抵消拆分（修订 D-31）：从 dmin 提取底雾 D_fog = {:.3} 与红橙/黄成色剂包络，联合模板 {}（{} {}）波数平移 {} 与中灰消耗系数 θ_C = {:.3}、θ_M = {:.3}；在 {:.0}–{:.0} nm 中灰拟合均方根 {:.3}，按比例分配原料并扣除消耗色罩（{:.0} nm 原料分配系数 青 {:.3}、品 {:.3}、黄 {:.3}），保证中灰严格守恒；之后峰值归一。",
        result.d_fog,
        template.id,
        template.publication,
        template.edition,
        shifts.join("、"),
        result.theta[0],
        result.theta[1],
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

/// 一段局部修平的结果（写进胶片包的说明）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Smoothed {
    /// 参与拟合的点数（拟合范围内、窗口外）。
    pub fit_points: usize,
    /// 窗口外参与拟合的点到三次式的最大残差（绝对值）。
    pub max_residual: f64,
    /// 窗口里改动最大的一点：修平后减原读数（带符号）。
    pub max_change: f64,
    /// 改动最大的那一点的横坐标。
    pub max_change_at: f64,
}

/// 窗口两侧各至少要有这么多个点参与拟合，三次式才定得住。
const SMOOTHING_MIN_POINTS_PER_SIDE: usize = 4;

/// 特性曲线局部修平（film-data.md 第 2 节，D-10 补充）：
/// 1. 拟合范围 `fit = [lo, hi]` 内、窗口 `window = [a, b]` 以外的点，对 $u = (x - m)/h$（$m$、$h$ 是拟合范围的
///    中点和半宽）做三次最小二乘 $p$；
/// 2. 原折线在 $a$、$b$ 处（线性插值）对 $p$ 的残差 $r_a$、$r_b$；
/// 3. 窗口里的点（$a \le x \le b$）的纵坐标换成 $p(x) + r_a + (r_b - r_a)(x - a)/(b - a)$，横坐标不动。
///
/// 第 3 步让修平段在 $a$、$b$ 处和原折线连续。要求 `lo < a < b < hi`，拟合范围在曲线的横坐标范围里，窗口两侧各至少
/// [`SMOOTHING_MIN_POINTS_PER_SIDE`] 个点；修平后窗口及两端相邻的点仍须和整个拟合范围同方向单调（负片升、反转片降）。
pub(crate) fn smooth_segment(
    curve: &mut Curve,
    window: [f64; 2],
    fit: [f64; 2],
) -> Result<Smoothed> {
    let [a, b] = window;
    let [lo, hi] = fit;
    if !(lo < a && a < b && b < hi) {
        bail!(
            "要求 fit[0] < window[0] < window[1] < fit[1]，现在 window = {window:?}，fit = {fit:?}"
        );
    }
    let (Some(first), Some(last)) = (curve.first(), curve.last()) else {
        bail!("曲线是空的");
    };
    if lo < first[0] || hi > last[0] {
        bail!(
            "拟合范围 {fit:?} 超出曲线的横坐标范围 [{}, {}]",
            first[0],
            last[0]
        );
    }
    let left = curve.iter().filter(|p| p[0] >= lo && p[0] < a).count();
    let right = curve.iter().filter(|p| p[0] > b && p[0] <= hi).count();
    if left < SMOOTHING_MIN_POINTS_PER_SIDE || right < SMOOTHING_MIN_POINTS_PER_SIDE {
        bail!(
            "窗口两侧参与拟合的点太少（左 {left}、右 {right}，各至少 {SMOOTHING_MIN_POINTS_PER_SIDE}）"
        );
    }
    let (m, h) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
    let basis = |x: f64| -> [f64; 4] {
        let u = (x - m) / h;
        [1.0, u, u * u, u * u * u]
    };
    let mut normal = [[0.0; 4]; 4];
    let mut rhs = [0.0; 4];
    let fit_set: Vec<[f64; 2]> = curve
        .iter()
        .copied()
        .filter(|p| p[0] >= lo && p[0] <= hi && !(p[0] >= a && p[0] <= b))
        .collect();
    for p in &fit_set {
        let v = basis(p[0]);
        for i in 0..4 {
            rhs[i] += v[i] * p[1];
            for j in 0..4 {
                normal[i][j] += v[i] * v[j];
            }
        }
    }
    let coef = solve4(normal, rhs).context("三次最小二乘的法方程奇异")?;
    let poly = |x: f64| -> f64 { basis(x).iter().zip(&coef).map(|(v, c)| v * c).sum() };
    let max_residual = fit_set
        .iter()
        .map(|p| (p[1] - poly(p[0])).abs())
        .fold(0.0, f64::max);
    let (ra, rb) = (at(curve, a) - poly(a), at(curve, b) - poly(b));
    let direction = (at(curve, hi) - at(curve, lo)).signum();
    let mut max_change = 0.0_f64;
    let mut max_change_at = a;
    for p in curve.iter_mut().filter(|p| p[0] >= a && p[0] <= b) {
        let y = poly(p[0]) + ra + (rb - ra) * (p[0] - a) / (b - a);
        if (y - p[1]).abs() > max_change.abs() {
            max_change = y - p[1];
            max_change_at = p[0];
        }
        p[1] = y;
    }
    // 窗口里的点及两端各一个相邻点：修平后仍和整个拟合范围同方向单调。
    let start = curve.partition_point(|p| p[0] < a).saturating_sub(1);
    let end = (curve.partition_point(|p| p[0] <= b) + 1).min(curve.len());
    if let Some(w) = curve[start..end]
        .windows(2)
        .find(|w| (w[1][1] - w[0][1]) * direction < 0.0)
    {
        bail!("修平后在 lg H {} 到 {} 之间不再单调", w[0][0], w[1][0]);
    }
    Ok(Smoothed {
        fit_points: fit_set.len(),
        max_residual,
        max_change,
        max_change_at,
    })
}

/// 4×4 线性方程组（列主元高斯消元）；奇异时 `None`。
fn solve4(mut m: [[f64; 4]; 4], mut b: [f64; 4]) -> Option<[f64; 4]> {
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| m[i][col].abs().total_cmp(&m[j][col].abs()))?;
        if m[pivot][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, pivot);
        b.swap(col, pivot);
        for row in 0..4 {
            if row != col {
                let f = m[row][col] / m[col][col];
                for k in col..4 {
                    m[row][k] -= f * m[col][k];
                }
                b[row] -= f * b[col];
            }
        }
    }
    Some(std::array::from_fn(|i| b[i] / m[i][i]))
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
    if matches!(pack.kind, StockKind::BwNegative | StockKind::BwPaper) {
        return bw::render(pack, data_version);
    }
    let mut out = String::new();
    render_header(&mut out, pack, data_version);
    if let Some((illuminant, log_h_ref)) = &pack.exposure {
        let _ = writeln!(out, "\n[exposure]");
        let _ = writeln!(out, "illuminant = {}", string(illuminant));
        let _ = writeln!(out, "log_h_ref = {log_h_ref}");
        if let Some(shift) = &pack.layer_shift {
            let _ = writeln!(
                out,
                "layer_shift = [{}, {}, {}]",
                shift[0], shift[1], shift[2]
            );
        }
    }
    render_body(&mut out, pack);
    out
}

/// 胶片包开头：格式版本、编号、名字、说明、出处（各种类一样）。
fn render_header(out: &mut String, pack: &Pack, data_version: &str) {
    let _ = writeln!(
        out,
        "# 由 spektrum-digitize pack 按 data/films/stocks.toml 生成，不要手改。格式见 docs/specs/film-data.md。"
    );
    let _ = writeln!(out, "format = {FORMAT}");
    let _ = writeln!(out, "id = {}", string(&pack.id));
    let _ = writeln!(out, "kind = {}", string(pack.kind.as_str()));
    let _ = writeln!(out, "name = {}", string(&pack.name));
    if let Some(paper) = &pack.recommended_paper {
        let _ = writeln!(out, "recommended_paper = {}", string(paper));
    }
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
}

/// 彩色胶片包的光谱、特性曲线、空间效果和颗粒度。
fn render_body(out: &mut String, pack: &Pack) {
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
    if let Some(donor) = &pack.donor_sensitivity {
        let _ = writeln!(
            out,
            "\n[spectral.donor]  # lg(cm²/erg)，富士第 4 青感捐助层光谱感光度（film-data.md 第 3.4 节）"
        );
        let _ = writeln!(out, "cyan_sensitive = {}", spectrum_array(donor));
    }
    let _ = writeln!(out, "\n[spectral.dye]  # 光谱密度，峰值归一");
    for (name, values) in ["cyan", "magenta", "yellow"].iter().zip(&pack.dye) {
        let _ = writeln!(out, "{name} = {}", spectrum_array(values));
    }
    let _ = writeln!(
        out,
        "\n[characteristic]  # 中灰的特性曲线，{}：[lg H（lx·s）, 积分密度]",
        if pack.characteristic_smoothed {
            "读出的折线（有一段局部修平，见 notes）"
        } else {
            "读出的折线原样"
        }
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
        let _ = writeln!(
            out,
            "dir_kappa = [{}, {}, {}]",
            sp.dir_kappa[0], sp.dir_kappa[1], sp.dir_kappa[2]
        );
        let _ = writeln!(out, "dir_gamma = {}", sp.dir_gamma);
        if let Some(donor) = sp.donor {
            let _ = writeln!(
                out,
                "\n[spatial.donor]  # 富士第 4 青感捐助层空间抑制参数（film-data.md 第 3.4 节）"
            );
            let _ = writeln!(
                out,
                "weights = [{}, {}, {}]",
                donor.weights[0], donor.weights[1], donor.weights[2]
            );
            let _ = writeln!(out, "kappa = {}", donor.kappa);
        }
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
