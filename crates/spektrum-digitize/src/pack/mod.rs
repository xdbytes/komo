//! 胶片包（`docs/specs/film-data.md`，D-32）：按手写的 `data/films/stocks.toml`，从
//! `data/datasheets/` 里数字化的手册数据生成 `data/films/<编号>.toml`。
//!
//! 做的事都是“把手册的数据补齐成模型要的格子”：重采样到 380–780 nm 每 5 nm（胶片模型规格第 2 节）、
//! 超出手册所画范围的外推（第 16.1 节）、只有中灰的手册拆染料（第 12.1 节）、染料峰值归一
//! （第 11.1 节）。特性曲线按读出的折线原样放。生成的文本交给引擎的 `FilmStock::from_toml` 校验。

mod split;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use spektrum_core::film::spectral::{self, COUNT, Spectrum};
use spektrum_core::film::{FilmStock, StockKind};

use crate::check::read_csv;
use crate::recipe::{Recipe, Source};

/// 读出的一条曲线：[x, y] 的折线，横坐标递增。
pub type Curve = Vec<[f64; 2]>;

/// 胶片包的格式版本（film-data.md 第 3 节）。
const FORMAT: u32 = 1;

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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DyeSource {
    /// 只有中灰：按规格第 12 节拆，模板取这份手册的三条染料。
    split: String,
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

    /// 特性曲线的图（Kodak Professional 叫 characteristic，VISION3 叫 sensitometry）和它的纵轴单位。
    fn characteristic(&self) -> Result<(&str, &str)> {
        for id in ["characteristic", "sensitometry"] {
            if let Some(figure) = self.recipe.figure.iter().find(|f| f.id == id) {
                return Ok((id, figure.y.unit.as_str()));
            }
        }
        bail!("{} 没有特性曲线", self.recipe.source.id)
    }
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
    let mut out = Vec::new();
    for entry in &list.stock {
        let pack = build(datasheets, entry).with_context(|| format!("胶片包 {}", entry.id))?;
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
        other => bail!("认不得 kind = “{other}”"),
    };
    let (characteristic_id, unit) = sheet.characteristic()?;
    let densitometry = match unit {
        "Status M" => "status-m",
        "Status A" => "status-a",
        other => bail!("特性曲线的纵轴是 “{other}”，不是 Status M 或 Status A"),
    };
    let characteristic = [
        sheet.curve(characteristic_id, "red")?.clone(),
        sheet.curve(characteristic_id, "green")?.clone(),
        sheet.curve(characteristic_id, "blue")?.clone(),
    ];
    let sensitivity = [
        log_sensitivity(sheet.curve("spectral_sensitivity", "cyan_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "magenta_forming")?),
        log_sensitivity(sheet.curve("spectral_sensitivity", "yellow_forming")?),
    ];

    let used_for = vec![
        "characteristic",
        "spectral_sensitivity",
        "spectral_dye_density",
    ];
    let mut sources = Vec::new();
    let mut notes = Vec::new();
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
    };
    let exposure = match kind {
        StockKind::Negative => Some((
            entry.illuminant.clone().context("负片要写 illuminant")?,
            entry.log_h_ref.context("负片要写 log_h_ref")?,
        )),
        StockKind::Paper => {
            if entry.illuminant.is_some() || entry.log_h_ref.is_some() {
                bail!("相纸不写 illuminant、log_h_ref");
            }
            None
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
