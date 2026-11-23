//! spektrum-digitize：从厂商数据手册的 PDF 里读出胶片曲线（SIM-05、D-10）。开发工具，不进发行版。
//!
//! 用法：
//!
//! - `spektrum-digitize extract <配方.toml> <手册.pdf> --check <目录>`：按配方读出各图的曲线，
//!   数据和清单写在配方旁边（进仓库），叠图核对用的 SVG 写到 `--check` 指定的目录（不进仓库：
//!   里面有手册原图的线条）。
//!   配方里有 `[[compare]]` 时，用 `--compare <手册.pdf>`（可以给几次）给对照的手册：把读出的曲线
//!   叠到它的位图上逐点量偏差（VISION3 250D：2015 年版是矢量，2022 年版是位图；也可以是同系列的
//!   另一款，第二层校验）。
//! - `spektrum-digitize check <data/datasheets 目录>`：第二层校验（需求第 8 节）：每份手册自身的
//!   一致性检查和同系列互相核对，结果写进目录里的 `checks.toml`，有不通过的就报错退出。
//! - `spektrum-digitize chain-check <data/films 目录> <data/validation 目录>`：第三层校验（需求第 8 节）：
//!   用胶片包建引擎的模型，看整条链路的灰阶和颜色（CIE 色样），结果写进 `data/validation/chain.toml`，
//!   有不通过的就报错退出。
//! - `spektrum-digitize pack <data/datasheets 目录> <data/films 目录>`：按 `data/films/stocks.toml`
//!   生成胶片包 `data/films/<编号>.toml`（`docs/specs/film-data.md`）：重采样、外推、拆分染料。
//! - `spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]`：列出某页（某个区域里）的文字和路径，
//!   写配方时用。
//!
//! 坐标一律是 PDF 页面坐标（点，原点在左下角）。

mod chain;
mod check;
mod compare;
mod figure;
mod geom;
mod output;
mod pack;
mod pdf;
mod recipe;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use geom::{Pt, Rect};
use pdf::Document;
use pdf::content::{self, PageContent, Paint};
use recipe::Recipe;

const USAGE: &str = "用法：\n  spektrum-digitize extract <配方.toml> <手册.pdf> --check <目录> [--compare <对照的手册.pdf> ...]\n  spektrum-digitize check <data/datasheets 目录>\n  spektrum-digitize chain-check <data/films 目录> <data/validation 目录>\n  spektrum-digitize pack <data/datasheets 目录> <data/films 目录>\n  spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("extract") => extract(&args[1..]),
        Some("dump") => dump(&args[1..]),
        Some("check") => check_command(&args[1..]),
        Some("chain-check") => match &args[1..] {
            [films, validation] => chain::command(Path::new(films), Path::new(validation)),
            _ => bail!("{USAGE}"),
        },
        Some("pack") => pack_command(&args[1..]),
        _ => bail!("{USAGE}"),
    }
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 按配方读出各图，写数据、清单和叠图。
fn extract(args: &[String]) -> Result<()> {
    let mut positional = Vec::new();
    let mut check = None;
    let mut others = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--check" => check = Some(PathBuf::from(iter.next().context("--check 后面要目录")?)),
            "--compare" => others.push(iter.next().context("--compare 后面要 PDF")?.clone()),
            _ => positional.push(arg.clone()),
        }
    }
    let ([recipe_path, pdf_path], Some(check)) = (positional.as_slice(), check) else {
        bail!("{USAGE}");
    };
    let recipe_path = Path::new(recipe_path);
    let recipe: Recipe = toml::from_str(
        &std::fs::read_to_string(recipe_path)
            .with_context(|| format!("读 {}", recipe_path.display()))?,
    )
    .with_context(|| format!("解析 {}", recipe_path.display()))?;
    let data = std::fs::read(pdf_path).with_context(|| format!("读 {pdf_path}"))?;
    let hash = sha256_hex(&data);
    if hash != recipe.source.sha256 {
        bail!(
            "{pdf_path} 的 SHA-256 是 {hash}，配方要的是 {}：不是同一份手册",
            recipe.source.sha256
        );
    }
    let document = Document::parse(&data).with_context(|| format!("解析 {pdf_path}"))?;
    let check = check.join(&recipe.source.id);
    std::fs::create_dir_all(&check).with_context(|| format!("建 {}", check.display()))?;

    let results = run_recipe(&document, &recipe, Some(&check))?;
    let mut comparisons = Vec::new();
    // 对照用的手册（可以有几份），按 SHA-256 配给 [[compare]]。
    let mut other_documents = Vec::new();
    for other in &others {
        let other_data = std::fs::read(other).with_context(|| format!("读 {other}"))?;
        let other_hash = sha256_hex(&other_data);
        if !recipe.compare.iter().any(|cmp| cmp.sha256 == other_hash) {
            bail!("{other} 的 SHA-256 是 {other_hash}，配方的 [[compare]] 里没有这一份");
        }
        let document = Document::parse(&other_data).with_context(|| format!("解析 {other}"))?;
        other_documents.push((other_hash, document));
    }
    if !recipe.compare.is_empty() {
        for cmp in &recipe.compare {
            let Some((_, other_document)) = other_documents.iter().find(|(h, _)| *h == cmp.sha256)
            else {
                bail!(
                    "配方的 [[compare]] 要 SHA-256 为 {} 的手册（{}），用 --compare 给它",
                    cmp.sha256,
                    cmp.url
                );
            };
            let figure = results
                .iter()
                .find(|f| f.recipe.id == cmp.figure)
                .with_context(|| format!("对照的图 {} 不在配方里", cmp.figure))?;
            comparisons.extend(compare::compare(other_document, figure, cmp, &check)?);
        }
    }
    let dir = recipe_path.parent().unwrap_or(Path::new("."));
    output::write_data(dir, &recipe.source, &results, &comparisons)?;

    for figure in &results {
        println!("图 {}（第 {} 页）", figure.recipe.id, figure.recipe.page);
        for axis in [Some(&figure.x), Some(&figure.y), figure.y2.as_ref()]
            .into_iter()
            .flatten()
        {
            println!(
                "  {} 轴：{} 个刻度，最大残差 {:.4} 点",
                axis.recipe.quantity,
                axis.ticks.len(),
                axis.max_residual
            );
        }
        for curve in &figure.curves {
            println!(
                "  曲线 {}：{} 点，{}，距离 {:.2} 点",
                curve.name,
                curve.data.len(),
                curve.matched_by,
                curve.match_distance
            );
        }
        for warning in &figure.warnings {
            println!("  注意：{warning}");
        }
    }
    for cmp in &comparisons {
        let other = match &cmp.product {
            Some(product) => format!("{product} {} 版", cmp.edition),
            None => format!("{} 版", cmp.edition),
        };
        println!(
            "对照 {}/{}（{other}）：{} 点，中位 {:.2} 像素，95% {:.2}，最大 {:.2}，找不到 {}（1 像素 = {:.3} 点）",
            cmp.figure,
            cmp.curve,
            cmp.samples,
            cmp.median_px,
            cmp.p95_px,
            cmp.max_px,
            cmp.missing,
            cmp.pt_per_px
        );
    }
    println!("数据写在 {}，叠图在 {}", dir.display(), check.display());
    Ok(())
}

/// 跑配方里的每张图；`check` 给了就写叠图。
fn run_recipe(
    document: &Document,
    recipe: &Recipe,
    check: Option<&Path>,
) -> Result<Vec<figure::FigureResult>> {
    let pages = document.pages()?;
    let mut cache: HashMap<usize, (PageContent, Vec<Word>)> = HashMap::new();
    let mut results = Vec::new();
    for figure_recipe in &recipe.figure {
        let number = figure_recipe.page;
        let (content, words) = match cache.entry(number) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let page = pages.get(number.wrapping_sub(1)).with_context(|| {
                    format!("图 {}：手册只有 {} 页", figure_recipe.id, pages.len())
                })?;
                let content = content::interpret_page(document, page)?;
                let words = figure_words(&content.glyphs);
                entry.insert((content, words))
            }
        };
        let (content, words) = (&*content, &*words);
        let page_text: String = words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if !squash(&page_text).contains(&squash(&figure_recipe.title)) {
            bail!("第 {number} 页上找不到图的标题 “{}”", figure_recipe.title);
        }
        let result = figure::extract(content, words, figure_recipe)?;
        if let Some(check) = check {
            output::write_overlay(
                &check.join(format!("{}.svg", figure_recipe.id)),
                content,
                words,
                &result,
            )?;
        }
        results.push(result);
    }
    Ok(results)
}

/// 生成胶片包，写进 films 目录；数字没变的文件保持原样。
fn pack_command(args: &[String]) -> Result<()> {
    let [datasheets, films] = args else {
        bail!("{USAGE}");
    };
    let packs = pack::generate(Path::new(datasheets), Path::new(films), &pack::today())?;
    for (path, text) in &packs {
        let unchanged = std::fs::read_to_string(path).is_ok_and(|old| old == *text);
        if !unchanged {
            std::fs::write(path, text).with_context(|| format!("写 {}", path.display()))?;
        }
        println!(
            "{}：{}",
            path.display(),
            if unchanged { "没变" } else { "已更新" }
        );
    }
    Ok(())
}

/// 第二层校验：读目录下每份手册的配方、清单和 CSV，检查，写 `checks.toml`。
fn check_command(args: &[String]) -> Result<()> {
    let [dir] = args else {
        bail!("{USAGE}");
    };
    let dir = Path::new(dir);
    let sheets = check::load(dir)?;
    let outcomes = check::run(&sheets);
    std::fs::write(dir.join("checks.toml"), check::render(&outcomes)?)
        .with_context(|| format!("写 {}", dir.join("checks.toml").display()))?;
    let mut failed = 0;
    for o in &outcomes {
        if !o.passed {
            failed += 1;
        }
        let measured: Vec<String> = o.measured.iter().map(|(k, v)| format!("{k} {v}")).collect();
        println!(
            "{} {} / {}：{}（{}）",
            if o.passed { "通过" } else { "不通过" },
            o.subject,
            o.check,
            measured.join("，"),
            o.limit
        );
    }
    println!(
        "{} 份手册，{} 项检查，{failed} 项不通过；结果写在 {}",
        sheets.len(),
        outcomes.len(),
        dir.join("checks.toml").display()
    );
    if failed > 0 {
        bail!("第二层校验有 {failed} 项不通过");
    }
    Ok(())
}

fn read_pdf(path: &str) -> Result<Document> {
    let data = std::fs::read(PathBuf::from(path)).with_context(|| format!("读 {path}"))?;
    Document::parse(&data).with_context(|| format!("解析 {path}"))
}

/// 列出一页（一个区域里）的文字（按行拼好）和路径。
fn dump(args: &[String]) -> Result<()> {
    let (Some(path), Some(page)) = (args.first(), args.get(1)) else {
        bail!("用法：spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1]");
    };
    let page: usize = page.parse().context("页号")?;
    let region = match &args[2..] {
        [] => None,
        [x0, y0, x1, y1] => Some(Rect::new(
            x0.parse()?,
            y0.parse()?,
            x1.parse()?,
            y1.parse()?,
        )),
        _ => bail!("区域要 4 个数：x0 y0 x1 y1"),
    };
    let document = read_pdf(path)?;
    let pages = document.pages()?;
    let page = pages
        .get(page.wrapping_sub(1))
        .with_context(|| format!("只有 {} 页", pages.len()))?;
    let content = content::interpret_page(&document, page)?;
    let inside = |p: Pt| region.is_none_or(|r| r.contains(p, 0.0));
    println!(
        "页面 {:?}，路径 {}，字 {}，图片 {}",
        content.media_box,
        content.paths.len(),
        content.glyphs.len(),
        content.images.len()
    );
    println!("--- 文字（原点 x、y，字号，上方向）");
    for word in figure_words(&content.glyphs)
        .iter()
        .filter(|w| inside(w.origin))
    {
        println!(
            "{:8.2} {:8.2}  {:5.2}  ({:+.2}, {:+.2})  {}",
            word.origin.x, word.origin.y, word.size, word.up.x, word.up.y, word.text
        );
    }
    println!("--- 路径（种类、线宽、虚线、颜色、子路径数、点数、范围）");
    for item in &content.paths {
        let Some(bounds) = item.bounds() else {
            continue;
        };
        if !(inside(Pt::new(bounds.x0, bounds.y0)) && inside(Pt::new(bounds.x1, bounds.y1))) {
            continue;
        }
        let kind = match item.paint {
            Paint::Stroke => "描边",
            Paint::Fill => "填充",
            Paint::FillStroke => "填充描边",
        };
        let points: usize = item.subpaths.iter().map(|s| s.segments.len() + 1).sum();
        let aligned = item.subpaths.iter().all(|s| s.is_axis_aligned(0.05));
        println!(
            "{kind} {:.2} {:?} {:?} 子路径 {} 点 {} {}[{:.2}, {:.2}]–[{:.2}, {:.2}]",
            item.line_width,
            item.dash,
            if item.strokes() {
                &item.stroke
            } else {
                &item.fill
            },
            item.subpaths.len(),
            points,
            if aligned { "横竖 " } else { "" },
            bounds.x0,
            bounds.y0,
            bounds.x1,
            bounds.y1
        );
    }
    for image in &content.images {
        println!("图片 对象 {} 矩阵 {:?}", image.object, image.matrix.0);
    }
    Ok(())
}

/// 一个词：相邻、同一基线、同一方向的字拼起来。
#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub origin: Pt,
    /// 词尾（最后一个字的原点加字宽）。
    pub end: Pt,
    pub size: f64,
    pub up: Pt,
}

/// 把字拼成词：同方向、同基线、前一个字的尾巴和下一个字的原点相距不到 0.15 个字号。空格断词。
pub fn figure_words(glyphs: &[content::Glyph]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for glyph in glyphs {
        if glyph.text.trim().is_empty() {
            words.push(Word {
                text: String::new(),
                origin: glyph.origin,
                end: glyph.origin,
                size: glyph.size,
                up: glyph.up,
            });
            continue;
        }
        let end = Pt::new(
            glyph.origin.x + glyph.advance.x,
            glyph.origin.y + glyph.advance.y,
        );
        if let Some(last) = words.last_mut()
            && !last.text.is_empty()
            && last.up.distance(glyph.up) < 0.01
            && (last.size - glyph.size).abs() < 0.05 * glyph.size
            && last.end.distance(glyph.origin) < 0.15 * glyph.size
        {
            last.text.push_str(&glyph.text);
            last.end = end;
            continue;
        }
        words.push(Word {
            text: glyph.text.clone(),
            origin: glyph.origin,
            end,
            size: glyph.size,
            up: glyph.up,
        });
    }
    words.retain(|w| !w.text.is_empty());
    words
}
