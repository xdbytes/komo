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
//! - `spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1] [--lines] [--images <目录>]`：列出某页
//!   （某个区域里）的文字、路径和嵌入图片（像素数、编码），写配方时用；`--lines` 再把横线、竖线逐条
//!   列出（网格画成一条多子路径的路径时，按网格线算刻度不印数字的图的 `bounds` 用）；`--images` 把
//!   这一页的图片存出来（解得开的存 PNG，DCTDecode 存原样的 JPEG），给只有位图的手册半手工描线用
//!   （D-36 A2）。加密的手册（用户密码为空）照样能读，见 `pdf::crypt`。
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

const USAGE: &str = "用法：\n  spektrum-digitize extract <配方.toml> <手册.pdf> --check <目录> [--compare <对照的手册.pdf> ...]\n  spektrum-digitize check <data/datasheets 目录>\n  spektrum-digitize chain-check <data/films 目录> <data/validation 目录>\n  spektrum-digitize pack <data/datasheets 目录> <data/films 目录>\n  spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1] [--lines] [--images <目录>]";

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
        if !figure_recipe.title_unreadable
            && !squash(&page_text).contains(&squash(&figure_recipe.title))
        {
            bail!("第 {number} 页上找不到图的标题 “{}”", figure_recipe.title);
        }
        // 转了 90° 的图（recipe 的 rotate）：内容、字和区域一起转回来再读。
        let rotated;
        let (content, words, figure_recipe) = match figure_recipe.rotate {
            None => (content, &words[..], figure_recipe),
            Some(90) => {
                rotated = rotate_figure(content, figure_recipe);
                (&rotated.0, &rotated.1[..], &rotated.2)
            }
            Some(other) => bail!(
                "图 {}：rotate 只认 90，配方写的是 {other}",
                figure_recipe.id
            ),
        };
        let mut result = figure::extract(content, words, figure_recipe)?;
        if figure_recipe.title_unreadable {
            result.warnings.push(format!(
                "第 {number} 页的字读不出，没核对标题 “{}”（配方 title_unreadable），页号靠叠图核对",
                figure_recipe.title
            ));
        }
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

/// 把一页的内容转 90°：(x, y) → (y, −x)（横轴沿页面 y 向上、纵轴沿页面 x 向左的图转正），区域照转。
fn rotate_figure(
    content: &PageContent,
    recipe: &recipe::FigureRecipe,
) -> (PageContent, Vec<Word>, recipe::FigureRecipe) {
    use geom::{Segment, Subpath};
    let point = |p: Pt| Pt::new(p.y, -p.x);
    let mut out = content.clone();
    for path in &mut out.paths {
        for sub in &mut path.subpaths {
            *sub = Subpath {
                start: point(sub.start),
                segments: sub
                    .segments
                    .iter()
                    .map(|s| match *s {
                        Segment::Line(p) => Segment::Line(point(p)),
                        Segment::Cubic(a, b, p) => Segment::Cubic(point(a), point(b), point(p)),
                    })
                    .collect(),
                closed: sub.closed,
            };
        }
    }
    for glyph in &mut out.glyphs {
        glyph.origin = point(glyph.origin);
        glyph.advance = point(glyph.advance);
        glyph.up = point(glyph.up);
    }
    out.media_box = content
        .media_box
        .map(|r| Rect::new(r.y0, -r.x1, r.y1, -r.x0));
    let words = figure_words(&out.glyphs);
    let mut recipe = recipe.clone();
    let [x0, y0, x1, y1] = recipe.region;
    recipe.region = [y0, -x1, y1, -x0];
    recipe.rotate = None;
    (out, words, recipe)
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

/// 列出一页（一个区域里）的文字（按行拼好）、路径和图片；`--images` 时把图片存出来。
fn dump(args: &[String]) -> Result<()> {
    let mut positional = Vec::new();
    let mut images_dir = None;
    let mut lines = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--lines" => lines = true,
            "--images" => {
                images_dir = Some(PathBuf::from(iter.next().context("--images 后面要目录")?))
            }
            _ => positional.push(arg.clone()),
        }
    }
    let (Some(path), Some(page)) = (positional.first(), positional.get(1)) else {
        bail!(
            "用法：spektrum-digitize dump <手册.pdf> <页号> [x0 y0 x1 y1] [--lines] [--images <目录>]"
        );
    };
    let page: usize = page.parse().context("页号")?;
    let region = match &positional[2..] {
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
    if lines {
        println!("--- 横线、竖线（逐条子路径：横线 y [x0, x1]，竖线 x [y0, y1]，线宽）");
        let mut found: Vec<(bool, f64, f64, f64, f64)> = Vec::new();
        for item in content.paths.iter().filter(|p| p.strokes()) {
            for subpath in &item.subpaths {
                let points: Vec<Pt> = subpath.points().collect();
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if !(inside(a) && inside(b)) || !subpath.is_axis_aligned(0.05) {
                        continue;
                    }
                    if (a.y - b.y).abs() <= 0.05 && (a.x - b.x).abs() > 0.05 {
                        found.push((false, a.y, a.x.min(b.x), a.x.max(b.x), item.line_width));
                    } else if (a.x - b.x).abs() <= 0.05 && (a.y - b.y).abs() > 0.05 {
                        found.push((true, a.x, a.y.min(b.y), a.y.max(b.y), item.line_width));
                    }
                }
            }
        }
        found.sort_by(|p, q| p.0.cmp(&q.0).then(p.1.total_cmp(&q.1)));
        for (vertical, at, lo, hi, width) in found {
            println!(
                "{} {at:8.3} [{lo:.2}, {hi:.2}] {width:.2}",
                if vertical { "竖线" } else { "横线" }
            );
        }
    }
    if let Some(dir) = &images_dir {
        std::fs::create_dir_all(dir).with_context(|| format!("建 {}", dir.display()))?;
    }
    let mut saved = std::collections::HashSet::new();
    for image in &content.images {
        println!(
            "图片 对象 {} 矩阵 {:?} {}",
            image.object,
            image.matrix.0,
            image_info(&document, image.object)
        );
        if let Some(dir) = &images_dir
            && saved.insert(image.object)
        {
            match save_image(&document, image.object, dir) {
                Ok(file) => println!("  存为 {}", file.display()),
                Err(error) => println!("  存不了：{error:#}"),
            }
        }
    }
    Ok(())
}

/// 图片的像素数、每分量位数、色彩空间和过滤器。
fn image_info(document: &Document, number: u32) -> String {
    let Some(dict) = document.object(number).and_then(pdf::Object::as_dict) else {
        return String::new();
    };
    let get = |key: &str| document.get(dict, key);
    let int = |key: &str| get(key).and_then(pdf::Object::as_i64).unwrap_or(0);
    let filters = image_filters(document, dict);
    let extras: String = ["SMask", "Mask", "Decode", "ImageMask"]
        .iter()
        .filter_map(|k| {
            Some(match dict.get(*k)? {
                pdf::Object::Ref(n) => format!("，{k} 是对象 {n}"),
                other => format!("，{k} = {:?}", document.resolve(other)),
            })
        })
        .collect();
    format!(
        "{}×{} 像素，{} 位，{}，{}{extras}",
        int("Width"),
        int("Height"),
        int("BitsPerComponent"),
        match get("ColorSpace") {
            Some(pdf::Object::Name(name)) => name.clone(),
            Some(pdf::Object::Array(items)) => {
                let base = |o: &pdf::Object| -> String {
                    match document.resolve(o) {
                        pdf::Object::Name(n) => n.clone(),
                        pdf::Object::Array(inner) => format!(
                            "{}{}",
                            inner.first().and_then(pdf::Object::as_name).unwrap_or("?"),
                            inner
                                .get(1)
                                .map(|o| document.resolve(o))
                                .and_then(pdf::Object::as_dict)
                                .and_then(|d| document.get(d, "N"))
                                .and_then(pdf::Object::as_i64)
                                .map(|n| format!(" N={n}"))
                                .unwrap_or_default()
                        ),
                        _ => "?".to_string(),
                    }
                };
                match items.first().and_then(pdf::Object::as_name) {
                    Some("Indexed") => format!(
                        "Indexed（基础 {}，最大索引 {}）",
                        items.get(1).map(base).unwrap_or_default(),
                        items.get(2).and_then(pdf::Object::as_i64).unwrap_or(-1)
                    ),
                    Some(name) => name.to_string(),
                    None => "?".to_string(),
                }
            }
            _ if get("ImageMask").is_some() => "ImageMask".to_string(),
            _ => "?".to_string(),
        },
        if filters.is_empty() {
            "不压缩".to_string()
        } else {
            filters.join(" + ")
        }
    )
}

fn image_filters(document: &Document, dict: &pdf::Dict) -> Vec<String> {
    match document.get(dict, "Filter") {
        Some(pdf::Object::Name(name)) => vec![name.clone()],
        Some(pdf::Object::Array(items)) => items
            .iter()
            .filter_map(|o| document.resolve(o).as_name().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// 存一张图片：最后一个过滤器是 DCTDecode 的存原样的 JPEG（前面的过滤器解开）；其余解码后存 8 位
/// 灰度或 RGB 的 PNG（索引色按调色板展开，第 8.6.6.3 节）。有颜色键遮罩（`Mask` 是数组，第 8.9.6.4 节）
/// 或显式遮罩（`Mask` 是 1 位的流，第 8.9.6.3 节）的，遮掉的像素存成白色（页面底色）：富士 C200
/// 手册的图背景是用显式遮罩遮掉的花纹。
fn save_image(document: &Document, number: u32, dir: &Path) -> Result<PathBuf> {
    let dict = document
        .object(number)
        .and_then(pdf::Object::as_dict)
        .context("图片对象不是字典")?;
    let filters = image_filters(document, dict);
    if filters
        .last()
        .is_some_and(|f| f == "DCTDecode" || f == "DCT")
    {
        let mut trimmed = dict.clone();
        match filters.len() {
            1 => {
                trimmed.remove("Filter");
            }
            _ => {
                trimmed.insert(
                    "Filter".into(),
                    pdf::Object::Array(
                        filters[..filters.len() - 1]
                            .iter()
                            .map(|f| pdf::Object::Name(f.clone()))
                            .collect(),
                    ),
                );
            }
        }
        let data = document.stream_with(number, &trimmed)?;
        let file = dir.join(format!("{number}.jpg"));
        std::fs::write(&file, data).with_context(|| format!("写 {}", file.display()))?;
        return Ok(file);
    }
    let int = |key: &str| {
        document
            .get(dict, key)
            .and_then(pdf::Object::as_i64)
            .unwrap_or(0)
    };
    let (width, height, bits) = (
        int("Width") as usize,
        int("Height") as usize,
        int("BitsPerComponent") as usize,
    );
    // 色彩空间：分量数；索引色另给调色板（基础空间的分量数、表）。
    let components = |space: &pdf::Object| -> Result<usize> {
        Ok(match document.resolve(space) {
            pdf::Object::Name(name) if name == "DeviceGray" || name == "CalGray" => 1,
            pdf::Object::Name(name) if name == "DeviceRGB" || name == "CalRGB" => 3,
            pdf::Object::Array(items)
                if items.first().and_then(pdf::Object::as_name) == Some("ICCBased") =>
            {
                items
                    .get(1)
                    .map(|o| document.resolve(o))
                    .and_then(pdf::Object::as_dict)
                    .and_then(|d| document.get(d, "N"))
                    .and_then(pdf::Object::as_i64)
                    .unwrap_or(3) as usize
            }
            other => bail!("色彩空间 {other:?} 不支持"),
        })
    };
    let space = document
        .get(dict, "ColorSpace")
        .context("图片没有 ColorSpace")?;
    let (channels, palette) = match space {
        pdf::Object::Array(items)
            if items.first().and_then(pdf::Object::as_name) == Some("Indexed") =>
        {
            let base = components(items.get(1).context("Indexed 缺基础空间")?)?;
            let table = match items.get(3).map(|o| (o, document.resolve(o))) {
                Some((_, pdf::Object::Str(bytes))) => bytes.clone(),
                Some((pdf::Object::Ref(n), _)) => document.stream(*n)?,
                _ => bail!("Indexed 缺调色板"),
            };
            (base, Some(table))
        }
        other => (components(other)?, None),
    };
    if channels != 1 && channels != 3 {
        bail!("图片有 {channels} 个分量，只存灰度和 RGB");
    }
    let per_pixel = if palette.is_some() { 1 } else { channels };
    if palette.is_none() && bits != 8 || !matches!(bits, 1 | 2 | 4 | 8) {
        bail!("每分量 {bits} 位不支持");
    }
    // 颜色键遮罩：每个分量一对 [最小, 最大]（按原始样本值，索引色就是索引）。
    let color_key: Option<Vec<i64>> = match document.get(dict, "Mask") {
        Some(pdf::Object::Array(items)) => items
            .iter()
            .map(|o| document.resolve(o).as_i64())
            .collect::<Option<Vec<_>>>()
            .filter(|v| v.len() == 2 * per_pixel),
        _ => None,
    };
    // 显式遮罩：1 位的图，样本 1（Decode 缺省 [0 1]）是遮掉、不画；尺寸不同时按最近邻对应。
    let stencil: Option<(usize, usize, Vec<u8>, bool)> = match dict.get("Mask") {
        Some(pdf::Object::Ref(mask)) => {
            let mask_dict = document
                .object(*mask)
                .and_then(pdf::Object::as_dict)
                .context("Mask 不是字典")?;
            let int = |key: &str| {
                document
                    .get(mask_dict, key)
                    .and_then(pdf::Object::as_i64)
                    .unwrap_or(0) as usize
            };
            let inverted = matches!(
                document.get(mask_dict, "Decode").and_then(pdf::Object::as_array),
                Some([first, ..]) if first.as_f64() == Some(1.0)
            );
            match document.stream(*mask) {
                Ok(bits_data) => Some((int("Width"), int("Height"), bits_data, inverted)),
                Err(error) => {
                    // C200 的遮罩是 CCITTFaxDecode，工具不解：照样存，深色的线不受影响。
                    println!("  遮罩（对象 {mask}）解不开（{error:#}），存的图没遮");
                    None
                }
            }
        }
        _ => None,
    };
    let stencil_masked = |x: usize, y: usize| -> bool {
        let Some((mw, mh, bits_data, inverted)) = &stencil else {
            return false;
        };
        if *mw == 0 || *mh == 0 {
            return false;
        }
        let (mx, my) = (x * mw / width, y * mh / height);
        let row = mw.div_ceil(8);
        let byte = bits_data.get(my * row + mx / 8).copied().unwrap_or(0);
        let bit = (byte >> (7 - mx % 8)) & 1 == 1;
        bit != *inverted
    };
    let data = document.stream(number)?;
    let row_bytes = (width * per_pixel * bits).div_ceil(8);
    if data.len() < row_bytes * height {
        bail!("图片数据 {} 字节，不够 {width}×{height}", data.len());
    }
    let mut pixels = Vec::with_capacity(width * height * channels);
    for (y, row) in data.chunks_exact(row_bytes).take(height).enumerate() {
        let sample = |i: usize| -> usize {
            match bits {
                8 => usize::from(row[i]),
                _ => {
                    let bit = i * bits;
                    usize::from(row[bit / 8] >> (8 - bits - bit % 8)) & ((1 << bits) - 1)
                }
            }
        };
        for x in 0..width {
            let samples: Vec<usize> = (0..per_pixel).map(|c| sample(x * per_pixel + c)).collect();
            let masked = color_key.as_ref().is_some_and(|key| {
                samples
                    .iter()
                    .enumerate()
                    .all(|(c, &v)| key[2 * c] <= v as i64 && v as i64 <= key[2 * c + 1])
            });
            if masked || stencil_masked(x, y) {
                pixels.extend(std::iter::repeat_n(255u8, channels));
                continue;
            }
            match &palette {
                Some(table) => {
                    let at = samples[0] * channels;
                    pixels.extend((0..channels).map(|c| table.get(at + c).copied().unwrap_or(0)));
                }
                None => pixels.extend(samples.iter().map(|&v| v as u8)),
            }
        }
    }
    let color = if channels == 3 {
        png::ColorType::Rgb
    } else {
        png::ColorType::Grayscale
    };
    let file = dir.join(format!("{number}.png"));
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    std::fs::write(&file, out).with_context(|| format!("写 {}", file.display()))?;
    Ok(file)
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
