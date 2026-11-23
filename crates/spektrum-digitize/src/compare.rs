//! 和另一版手册的位图对照（需求第 8 节第一层“叠图比对”，用于 VISION3 250D：2015 年版的图是矢量，
//! kodak.com 上 2022 年版的同一批图是位图）。
//!
//! 1. 取出位图（只收 FlateDecode 的 8 位灰度或 RGB）。
//! 2. 找位图里的坐标框：最长的深色横线、竖线所在的行列（框和网格线），取最外面的。
//! 3. 假定两版的坐标框是同一个数据范围，把读出的曲线（本版的页面坐标）按框换到位图的像素上。
//! 4. 沿曲线每隔半个像素取一点，量到最近的深色像素的距离；统计中位数、95% 分位、最大值。
//!    交叉处、网格线附近会量到别的线，所以只会偏小；要配合叠图看。

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::Engine as _;

use crate::figure::FigureResult;
use crate::geom::Pt;
use crate::output::{PALETTE, escape};
use crate::pdf::content::interpret_page;
use crate::pdf::{Document, Object};
use crate::recipe::CompareRecipe;

/// 深色像素：亮度（0–255）低于它。
const DARK: f64 = 128.0;
/// 找最近深色像素的半径（像素）。
const SEARCH: i64 = 8;

/// 一条曲线的对照结果。
#[derive(Clone, Debug)]
pub struct Comparison {
    pub figure: String,
    pub curve: String,
    /// 对照的是另一款胶片时它的名字（配方的 `product`）。
    pub product: Option<String>,
    pub edition: String,
    pub sha256: String,
    pub samples: usize,
    pub missing: usize,
    pub median_px: f64,
    pub p95_px: f64,
    pub max_px: f64,
    pub pt_per_px: f64,
}

struct Bitmap {
    width: usize,
    height: usize,
    /// 亮度，按行。
    luma: Vec<f64>,
    rgb: Vec<u8>,
}

impl Bitmap {
    fn dark(&self, x: i64, y: i64) -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < self.width
            && (y as usize) < self.height
            && self.luma[y as usize * self.width + x as usize] < DARK
    }
}

fn load_image(document: &Document, number: u32) -> Result<Bitmap> {
    let dict = document
        .object(number)
        .and_then(Object::as_dict)
        .context("图片对象不是字典")?;
    let int = |key: &str| {
        document
            .get(dict, key)
            .and_then(Object::as_i64)
            .unwrap_or(0)
    };
    let (width, height, bits) = (
        int("Width") as usize,
        int("Height") as usize,
        int("BitsPerComponent"),
    );
    if bits != 8 {
        bail!("图片每分量 {bits} 位，只收 8 位");
    }
    let components = match document.get(dict, "ColorSpace") {
        Some(Object::Name(name)) if name == "DeviceRGB" => 3,
        Some(Object::Name(name)) if name == "DeviceGray" => 1,
        Some(Object::Array(items))
            if items.first().and_then(Object::as_name) == Some("ICCBased") =>
        {
            items
                .get(1)
                .map(|o| document.resolve(o))
                .and_then(Object::as_dict)
                .and_then(|d| document.get(d, "N"))
                .and_then(Object::as_i64)
                .unwrap_or(3) as usize
        }
        other => bail!("图片的色彩空间 {other:?} 不支持"),
    };
    if components != 1 && components != 3 {
        bail!("图片有 {components} 个分量");
    }
    let data = document.stream(number)?;
    if data.len() < width * height * components {
        bail!(
            "图片数据 {} 字节，应有 {}",
            data.len(),
            width * height * components
        );
    }
    let mut rgb = Vec::with_capacity(width * height * 3);
    let mut luma = Vec::with_capacity(width * height);
    for pixel in data.chunks_exact(components).take(width * height) {
        let [r, g, b] = if components == 3 {
            [pixel[0], pixel[1], pixel[2]]
        } else {
            [pixel[0]; 3]
        };
        rgb.extend([r, g, b]);
        luma.push(0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b));
    }
    Ok(Bitmap {
        width,
        height,
        luma,
        rgb,
    })
}

/// 每行（列）最长的连续深色像素段的长度。
fn longest_runs(bitmap: &Bitmap, rows: bool) -> Vec<usize> {
    let (outer, inner) = if rows {
        (bitmap.height, bitmap.width)
    } else {
        (bitmap.width, bitmap.height)
    };
    (0..outer)
        .map(|o| {
            let (mut best, mut run) = (0, 0);
            for i in 0..inner {
                let (x, y) = if rows { (i, o) } else { (o, i) };
                if bitmap.dark(x as i64, y as i64) {
                    run += 1;
                    best = best.max(run);
                } else {
                    run = 0;
                }
            }
            best
        })
        .collect()
}

/// 坐标框的两条边：长段至少是最长段的 90% 的行（列）里，最外面的两组，各取中心。
fn box_edges(runs: &[usize]) -> Result<(f64, f64)> {
    let longest = runs.iter().copied().max().unwrap_or(0);
    if longest < 20 {
        bail!("位图里找不到坐标框的线");
    }
    let lines: Vec<usize> = (0..runs.len())
        .filter(|&i| runs[i] as f64 >= 0.9 * longest as f64)
        .collect();
    let group_center = |start: usize, step: isize| {
        let mut members = vec![lines[start]];
        let mut i = start as isize;
        loop {
            i += step;
            if i < 0 || i as usize >= lines.len() {
                break;
            }
            let candidate = lines[i as usize];
            if candidate.abs_diff(*members.last().unwrap()) == 1 {
                members.push(candidate);
            } else {
                break;
            }
        }
        members.iter().sum::<usize>() as f64 / members.len() as f64
    };
    // 像素 i 的中心在 i + 0.5。
    let first = group_center(0, 1) + 0.5;
    let last = group_center(lines.len() - 1, -1) + 0.5;
    if last - first < 20.0 {
        bail!("位图里的坐标框太小");
    }
    Ok((first, last))
}

pub fn compare(
    other: &Document,
    figure: &FigureResult,
    recipe: &CompareRecipe,
    check: &Path,
) -> Result<Vec<Comparison>> {
    let pages = other.pages()?;
    let page = pages
        .get(recipe.page.wrapping_sub(1))
        .with_context(|| format!("另一版只有 {} 页", pages.len()))?;
    let content = interpret_page(other, page)?;
    let image = content
        .images
        .get(recipe.image)
        .with_context(|| format!("第 {} 页只有 {} 张图片", recipe.page, content.images.len()))?;
    let bitmap = load_image(other, image.object)?;
    // 像素中心 (i + 0.5, j + 0.5)；行从上往下。
    let (left, right) = box_edges(&longest_runs(&bitmap, false))?;
    let (top, bottom) = box_edges(&longest_runs(&bitmap, true))?;
    let plot = figure.plot_box;
    let to_pixel = |p: Pt| {
        Pt::new(
            left + (p.x - plot.x0) / plot.width() * (right - left),
            top + (plot.y1 - p.y) / plot.height() * (bottom - top),
        )
    };
    let pt_per_px = plot.width() / (right - left);

    let mut results = Vec::new();
    let mut overlay = String::new();
    for (index, curve) in figure.curves.iter().enumerate() {
        let pixels: Vec<Pt> = curve.page_points.iter().map(|&p| to_pixel(p)).collect();
        // 每半个像素取一点。
        let mut samples = Vec::new();
        for w in pixels.windows(2) {
            let steps = (w[0].distance(w[1]) / 0.5).ceil().max(1.0) as usize;
            for k in 0..steps {
                samples.push(w[0].lerp(w[1], k as f64 / steps as f64));
            }
        }
        if let Some(&last) = pixels.last() {
            samples.push(last);
        }
        let mut distances = Vec::new();
        let mut missing = 0;
        for p in &samples {
            // 像素 (i, j) 的中心是 (i + 0.5, j + 0.5)。
            let (ci, cj) = (p.x.floor() as i64, p.y.floor() as i64);
            let mut best = f64::INFINITY;
            for dj in -SEARCH..=SEARCH {
                for di in -SEARCH..=SEARCH {
                    if bitmap.dark(ci + di, cj + dj) {
                        let center = Pt::new((ci + di) as f64 + 0.5, (cj + dj) as f64 + 0.5);
                        best = best.min(center.distance(*p));
                    }
                }
            }
            if best.is_finite() {
                distances.push(best);
            } else {
                missing += 1;
            }
        }
        distances.sort_by(f64::total_cmp);
        let quantile = |q: f64| {
            if distances.is_empty() {
                f64::NAN
            } else {
                distances[((distances.len() - 1) as f64 * q).round() as usize]
            }
        };
        results.push(Comparison {
            figure: figure.recipe.id.clone(),
            curve: curve.name.clone(),
            product: recipe.product.clone(),
            edition: recipe.edition.clone(),
            sha256: recipe.sha256.clone(),
            samples: samples.len(),
            missing,
            median_px: quantile(0.5),
            p95_px: quantile(0.95),
            max_px: distances.last().copied().unwrap_or(f64::NAN),
            pt_per_px,
        });
        let points: String = pixels
            .iter()
            .map(|p| format!("{:.2},{:.2} ", p.x, p.y))
            .collect();
        writeln!(
            overlay,
            r#"<polyline points="{points}" fill="none" stroke="{}" stroke-width="0.6" opacity="0.85"/>"#,
            PALETTE[index % PALETTE.len()]
        )?;
    }

    // 叠图：位图放底下，读出的曲线画在上面。
    let mut png_bytes = Vec::new();
    {
        let mut encoder =
            png::Encoder::new(&mut png_bytes, bitmap.width as u32, bitmap.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bitmap.rgb)?;
    }
    let scale = 3.0;
    let mut svg = String::new();
    writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {bw} {bh}">"#,
        w = bitmap.width as f64 * scale,
        h = bitmap.height as f64 * scale,
        bw = bitmap.width,
        bh = bitmap.height
    )?;
    writeln!(
        svg,
        r#"<image width="{}" height="{}" image-rendering="pixelated" href="data:image/png;base64,{}"/>"#,
        bitmap.width,
        bitmap.height,
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    )?;
    writeln!(
        svg,
        r##"<rect x="{left:.2}" y="{top:.2}" width="{:.2}" height="{:.2}" fill="none" stroke="#4a90d9" stroke-width="0.4" stroke-dasharray="3 2"/>"##,
        right - left,
        bottom - top
    )?;
    svg.push_str(&overlay);
    writeln!(
        svg,
        r##"<text x="4" y="12" font-family="Helvetica, Arial, sans-serif" font-size="10" fill="#d62728">{}</text>"##,
        escape(&match &recipe.product {
            None => format!(
                "{}：本版的曲线叠在 {} 版的位图上",
                figure.recipe.id, recipe.edition
            ),
            Some(product) => format!(
                "{}：本款的曲线叠在 {product} {} 版的位图上",
                figure.recipe.id, recipe.edition
            ),
        })
    )?;
    svg.push_str("</svg>\n");
    // 文件名：同一款的另一版用版本日期；另一款再加上它名字里的字母数字。
    let other_name = match &recipe.product {
        None => recipe.edition.clone(),
        Some(product) => {
            let slug: String = product
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            let slug = slug
                .split('-')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            format!("{}-{}", slug.join("-"), recipe.edition)
        }
    };
    let path = check.join(format!("{}-vs-{other_name}.svg", figure.recipe.id));
    std::fs::write(&path, svg).with_context(|| format!("写 {}", path.display()))?;
    Ok(results)
}
