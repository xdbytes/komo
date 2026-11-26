//! 用合成的 PDF 测整条流程：定标、认曲线、接线规则、对数轴、表单 XObject、TJ 的字距、位图对照。
//! 数都是按构造算出来的，不依赖厂商的手册。

use std::fmt::Write as _;
use std::io::Write as _;

use crate::figure::{self, FigureResult};
use crate::geom::Pt;
use crate::pdf::Document;
use crate::pdf::content::interpret_page;
use crate::recipe::{AxisRecipe, CurveRecipe, FigureRecipe, Scale, Side};
use crate::{figure_words, run_recipe};

// ---------------------------------------------------------------------------
// 测试用的 PDF 生成器
// ---------------------------------------------------------------------------

/// 一个一个加对象，最后拼成文件（有交叉引用表，虽然读的时候不用）。
pub(crate) struct PdfBuilder {
    objects: Vec<Vec<u8>>,
}

impl PdfBuilder {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    /// 预留一个对象号，之后用 `set` 填。
    pub fn reserve(&mut self) -> u32 {
        self.objects.push(Vec::new());
        self.objects.len() as u32
    }

    pub fn set(&mut self, number: u32, body: &[u8]) {
        self.objects[number as usize - 1] = body.to_vec();
    }

    pub fn add(&mut self, body: &str) -> u32 {
        let number = self.reserve();
        self.set(number, body.as_bytes());
        number
    }

    /// 流对象；`compress` 为真时用 FlateDecode。
    pub fn add_stream(&mut self, dict: &str, data: &[u8], compress: bool) -> u32 {
        let (data, filter) = if compress {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(data).unwrap();
            (encoder.finish().unwrap(), " /Filter /FlateDecode")
        } else {
            (data.to_vec(), "")
        };
        let mut body =
            format!("<< {dict} /Length {}{filter} >>\nstream\n", data.len()).into_bytes();
        body.extend(&data);
        body.extend(b"\nendstream");
        let number = self.reserve();
        self.set(number, &body);
        number
    }

    pub fn finish(self, root: u32) -> Vec<u8> {
        self.finish_with_trailer(root, "")
    }

    /// 文件尾的字典里再加几项（加密的测试要 `/Encrypt`、`/ID`）。
    pub fn finish_with_trailer(self, root: u32, extra: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in self.objects.iter().enumerate() {
            offsets.push(out.len());
            writeln!(out, "{} 0 obj", i + 1).unwrap();
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        write!(out, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).unwrap();
        for offset in offsets {
            writeln!(out, "{offset:010} 00000 n ").unwrap();
        }
        write!(
            out,
            "trailer\n<< /Size {} /Root {root} 0 R {extra}>>\nstartxref\n{xref}\n%%EOF\n",
            self.objects.len() + 1
        )
        .unwrap();
        out
    }
}

/// 测试字体的字宽（千分之一字号）：数字 556、点 278、减号 333、空格 278，其余 600。
pub(crate) fn test_width(c: char) -> f64 {
    match c {
        '0'..='9' => 556.0,
        '.' | ' ' => 278.0,
        '-' => 333.0,
        _ => 600.0,
    }
}

/// Type1 字体字典（32–126 的字宽表）。
pub(crate) fn font_dict(builder: &mut PdfBuilder) -> u32 {
    let widths: Vec<String> = (32u8..=126)
        .map(|c| format!("{}", test_width(c as char)))
        .collect();
    builder.add(&format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 126 /Widths [{}] >>",
        widths.join(" ")
    ))
}

/// 一页的 PDF：内容流 `content`，资源里有字体 /F1 和额外的 XObject。
pub(crate) fn one_page_pdf(content: &str, xobjects: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut builder = PdfBuilder::new();
    let font = font_dict(&mut builder);
    let mut xobject_entries = String::new();
    for (name, dict, data) in xobjects {
        let number = builder.add_stream(
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 {font} 0 R >> >> {dict}"),
            data.as_bytes(),
            true,
        );
        write!(xobject_entries, "/{name} {number} 0 R ").unwrap();
    }
    let contents = builder.add_stream("", content.as_bytes(), true);
    let pages = builder.reserve();
    let page = builder.add(&format!(
        "<< /Type /Page /Parent {pages} 0 R /Contents {contents} 0 R /Resources << /Font << /F1 {font} 0 R >> /XObject << {xobject_entries} >> >> >>"
    ));
    builder.set(
        pages,
        format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
            .as_bytes(),
    );
    let catalog = builder.add(&format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    builder.finish(catalog)
}

/// 字符串在测试字体里的宽度（点）。
fn text_width(text: &str, size: f64) -> f64 {
    text.chars().map(test_width).sum::<f64>() / 1000.0 * size
}

/// 以 (x, y) 为中心横排一段字（BT … ET）。
fn centered(text: &str, x: f64, y: f64, size: f64) -> String {
    format!(
        "BT /F1 {size} Tf 1 0 0 1 {:.3} {y:.3} Tm ({text}) Tj ET\n",
        x - text_width(text, size) / 2.0
    )
}

/// 右对齐到 x 的一段字，基线在 y。
fn right_aligned(text: &str, x: f64, y: f64, size: f64) -> String {
    format!(
        "BT /F1 {size} Tf {:.3} {y:.3} Td ({text}) Tj ET\n",
        x - text_width(text, size)
    )
}

// ---------------------------------------------------------------------------
// 合成的图
// ---------------------------------------------------------------------------

/// 第一张图：坐标框 (100, 100)–(400, 300)。横轴 0–10（每 30 点 1），刻度数字 0、2、…、10 写在
/// 一个 TJ 里、靠字距隔开，中心比刻度线偏右 1 点（模拟手册里的偏移）；纵轴 0–2（每 100 点 1），
/// 刻度数字右对齐在框左边 5 点处。
const X0: f64 = 100.0;
const Y0: f64 = 100.0;
const PX: f64 = 30.0;
const PY: f64 = 100.0;

fn page_x(v: f64) -> f64 {
    X0 + PX * v
}

fn page_y(v: f64) -> f64 {
    Y0 + PY * v
}

fn line_curve(v: f64) -> f64 {
    0.2 + 0.15 * v
}

fn bump_curve(v: f64) -> f64 {
    1.5 * (-(v - 5.0).powi(2) / 8.0).exp()
}

fn dashed_curve(v: f64) -> f64 {
    1.0 + 0.3 * (v / 2.0).sin()
}

/// 折线的 PDF 路径：从 a 到 b 取 n 段。
fn polyline(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> String {
    let mut path = String::new();
    for i in 0..=n {
        let v = a + (b - a) * i as f64 / n as f64;
        write!(
            path,
            "{:.4} {:.4} {} ",
            page_x(v),
            page_y(f(v)),
            if i == 0 { "m" } else { "l" }
        )
        .unwrap();
    }
    path
}

fn figure_content() -> String {
    let mut c = String::new();
    // 框和刻度线。
    writeln!(c, "0 0 0 RG 1 w {X0} {Y0} 300 200 re S").unwrap();
    for v in (0..=10).step_by(2) {
        writeln!(
            c,
            "{x} {Y0} m {x} {} l S",
            Y0 + 5.0,
            x = page_x(f64::from(v))
        )
        .unwrap();
    }
    for v in [0.5, 1.0, 1.5] {
        writeln!(c, "{X0} {y} m {} {y} l S", X0 + 5.0, y = page_y(v)).unwrap();
    }
    // 横轴的数字：一个 TJ，靠字距移到各自的位置。
    let size = 8.0;
    let mut tj = String::new();
    let mut cursor = 0.0;
    let first_origin = page_x(0.0) + 1.0 - text_width("0", size) / 2.0;
    for v in (0..=10).step_by(2) {
        let text = v.to_string();
        let origin = page_x(f64::from(v)) + 1.0 - text_width(&text, size) / 2.0 - first_origin;
        let gap = origin - cursor;
        if gap.abs() > 1e-9 {
            write!(tj, "{:.3} ", -gap * 1000.0 / size).unwrap();
        }
        write!(tj, "({text}) ").unwrap();
        cursor = origin + text_width(&text, size);
    }
    writeln!(
        c,
        "BT /F1 {size} Tf {first_origin:.3} {:.3} Td [{tj}] TJ ET",
        Y0 - 12.0
    )
    .unwrap();
    for v in [0.0, 0.5, 1.0, 1.5, 2.0] {
        c.push_str(&right_aligned(
            &format!("{v:.1}"),
            X0 - 5.0,
            page_y(v) - 0.36 * 8.0,
            8.0,
        ));
    }
    // 曲线：直线分成首尾相接的两段（要接起来）；钟形曲线一段；虚线一段。
    writeln!(c, "0.96 w {} S", polyline(line_curve, 0.5, 5.0, 9)).unwrap();
    writeln!(c, "{} S", polyline(line_curve, 5.0, 9.5, 9)).unwrap();
    writeln!(c, "{} S", polyline(bump_curve, 0.0, 10.0, 40)).unwrap();
    writeln!(
        c,
        "[3 2] 0 d {} S [] 0 d",
        polyline(dashed_curve, 0.0, 10.0, 40)
    )
    .unwrap();
    // 标注 “A” 在直线右端上方。
    c.push_str(&centered(
        "A",
        page_x(9.5),
        page_y(line_curve(9.5)) + 6.0,
        8.0,
    ));
    c
}

fn axis(quantity: &str, scale: Scale, side: Option<Side>) -> AxisRecipe {
    AxisRecipe {
        quantity: quantity.into(),
        unit: String::new(),
        scale,
        side,
        misprints: Vec::new(),
        exclude: Vec::new(),
        bounds: None,
    }
}

fn curve(
    name: &str,
    label: Option<&str>,
    near: Option<[f64; 2]>,
    dashed: Option<bool>,
) -> CurveRecipe {
    CurveRecipe {
        name: name.into(),
        label: label.map(str::to_string),
        near,
        dashed,
        axis: None,
        base: None,
    }
}

fn first_recipe() -> FigureRecipe {
    FigureRecipe {
        id: "test".into(),
        title: "Test Figure".into(),
        title_unreadable: false,
        page: 1,
        region: [60.0, 80.0, 420.0, 310.0],
        x: axis("x", Scale::Linear, None),
        y: axis("y", Scale::Linear, None),
        y2: None,
        join_by_draw_order: false,
        rotate: None,
        line_width_tolerance: None,
        curves: vec![
            curve("line", Some("A"), None, None),
            curve("bump", None, Some([5.0, 1.5]), Some(false)),
            curve("wave", None, Some([3.0, 1.3]), Some(true)),
        ],
        notes: Vec::new(),
    }
}

fn extract(pdf: &[u8], recipe: &FigureRecipe) -> anyhow::Result<FigureResult> {
    let document = Document::parse(pdf)?;
    let pages = document.pages()?;
    let content = interpret_page(&document, &pages[0])?;
    let words = figure_words(&content.glyphs);
    figure::extract(&content, &words, recipe)
}

/// 曲线上每个点都在真函数上（误差来自路径坐标的 4 位小数）。
fn assert_on(result: &FigureResult, name: &str, f: impl Fn(f64) -> f64, tolerance: f64) {
    let curve = result
        .curves
        .iter()
        .find(|c| c.name == name)
        .expect("有这条曲线");
    assert!(
        curve.data.len() > 5,
        "{name} 只有 {} 个点",
        curve.data.len()
    );
    for [x, y] in &curve.data {
        assert!(
            (y - f(*x)).abs() < tolerance,
            "{name} 在 x = {x}：{y}，应是 {}",
            f(*x)
        );
    }
    assert!(
        curve.data.windows(2).all(|w| w[0][0] <= w[1][0]),
        "{name} 的横坐标要从小到大"
    );
}

#[test]
fn reads_synthetic_figure() {
    let pdf = one_page_pdf(&figure_content(), &[]);
    let result = extract(&pdf, &first_recipe()).unwrap();
    // 定标：刻度线位置正好对上（标注的 1 点偏移被吸收）。
    assert_eq!(result.x.ticks.len(), 6);
    assert_eq!(result.y.ticks.len(), 5);
    assert!(result.x.max_residual < 1e-6, "{}", result.x.max_residual);
    assert!(result.y.max_residual < 1e-6, "{}", result.y.max_residual);
    assert!((result.x.to_data(page_x(7.3)) - 7.3).abs() < 1e-9);
    assert!((result.y.to_data(page_y(1.23)) - 1.23).abs() < 1e-9);
    // 直线由两段接成一条，从 0.5 到 9.5。
    let line = &result.curves[0];
    assert!(
        (line.data[0][0] - 0.5).abs() < 1e-3 && (line.data.last().unwrap()[0] - 9.5).abs() < 1e-3
    );
    assert_on(&result, "line", line_curve, 1e-4);
    assert_on(&result, "bump", bump_curve, 1e-4);
    assert_on(&result, "wave", dashed_curve, 1e-4);
    assert!(result.curves[2].dashed && !result.curves[1].dashed);
    assert!(result.curves.iter().all(|c| c.roundtrip_max < 1e-9));
    assert!(result.unused.is_empty(), "{:?}", result.unused.len());
}

#[test]
fn form_xobject_and_transform() {
    // 整张图画在表单 XObject 里，表单矩阵放大 2 倍、页面上再平移：数据坐标不变。
    let pdf = one_page_pdf(
        "q 1 0 0 1 -50 -40 cm /Fig Do Q",
        &[("Fig", "/Matrix [2 0 0 2 0 0]", &figure_content())],
    );
    let mut recipe = first_recipe();
    recipe.region = [70.0, 120.0, 790.0, 580.0];
    let result = extract(&pdf, &recipe).unwrap();
    assert!((result.plot_box.x0 - (2.0 * X0 - 50.0)).abs() < 1e-9);
    assert!((result.plot_box.y1 - (2.0 * 300.0 - 40.0)).abs() < 1e-9);
    assert_on(&result, "line", line_curve, 1e-4);
    assert_on(&result, "bump", bump_curve, 1e-4);
}

#[test]
fn curves_from_one_point_are_not_joined() {
    // 三条线从差不多同一点出发（MTF 那样，相距 0.4 点），一条从另一条的起点反向出发：都不能接。
    let mut c = String::new();
    writeln!(c, "1 w {X0} {Y0} 300 200 re S").unwrap();
    writeln!(
        c,
        "{x} {Y0} m {x} {} l S {X0} {y} m {} {y} l S",
        Y0 + 5.0,
        X0 + 5.0,
        x = page_x(5.0),
        y = page_y(1.0)
    )
    .unwrap();
    for v in [0.0, 5.0, 10.0] {
        c.push_str(&centered(&format!("{v:.0}"), page_x(v), Y0 - 12.0, 8.0));
    }
    for v in [0.0, 1.0, 2.0] {
        c.push_str(&right_aligned(
            &format!("{v:.1}"),
            X0 - 5.0,
            page_y(v) - 2.88,
            8.0,
        ));
    }
    for (i, slope) in [0.05, 0.1, 0.15].iter().enumerate() {
        let start = 1.0 + 0.004 * i as f64;
        writeln!(
            c,
            "{} S",
            polyline(|v| start + slope * (v - 2.0), 2.0, 8.0, 6)
        )
        .unwrap();
    }
    writeln!(c, "{} S", polyline(|v| 1.0 - 0.1 * (2.0 - v), 0.5, 2.0, 3)).unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let mut recipe = first_recipe();
    recipe.curves = vec![
        curve("a", None, Some([8.0, 1.3]), None),
        curve("b", None, Some([8.0, 1.6]), None),
        curve("c", None, Some([8.0, 1.9]), None),
        curve("d", None, Some([1.0, 0.9]), None),
    ];
    let result = extract(&pdf, &recipe).unwrap();
    for curve in &result.curves {
        let span = curve.data.last().unwrap()[0] - curve.data[0][0];
        assert!(span < 6.1, "{} 被接长了：{span}", curve.name);
    }
}

#[test]
fn log_axes_on_top_and_right() {
    // 横轴刻度在上边（0–10），纵轴是右边的对数轴 1–100：y = 10^(0.2 x)。
    let mut c = String::new();
    writeln!(c, "1 w {X0} {Y0} 300 200 re S").unwrap();
    for v in (0..=10).step_by(5) {
        writeln!(c, "{x} 300 m {x} 295 l S", x = page_x(f64::from(v))).unwrap();
        c.push_str(&centered(&v.to_string(), page_x(f64::from(v)), 305.0, 8.0));
    }
    // 右轴：lg y 从 0 到 2 占 200 点。
    let log_y = |value: f64| Y0 + 100.0 * value.log10();
    for value in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0] {
        writeln!(c, "400 {y:.4} m 396 {y:.4} l S", y = log_y(value)).unwrap();
        writeln!(
            c,
            "BT /F1 8 Tf 404 {:.4} Td ({value}) Tj ET",
            log_y(value) - 2.88
        )
        .unwrap();
    }
    let mut path = String::new();
    for i in 0..=30 {
        let v = 10.0 * f64::from(i) / 30.0;
        write!(
            path,
            "{:.4} {:.4} {} ",
            page_x(v),
            log_y(10f64.powf(0.2 * v)),
            if i == 0 { "m" } else { "l" }
        )
        .unwrap();
    }
    writeln!(c, "{path} S").unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let recipe = FigureRecipe {
        region: [80.0, 90.0, 440.0, 320.0],
        x: axis("x", Scale::Linear, Some(Side::Top)),
        y: axis("y", Scale::Log10, Some(Side::Right)),
        curves: vec![curve("exp", None, Some([5.0, 10.0]), None)],
        ..first_recipe()
    };
    let result = extract(&pdf, &recipe).unwrap();
    assert_eq!(result.y.ticks.len(), 7);
    assert!(result.y.max_residual < 1e-3);
    let exp = &result.curves[0];
    for [x, y] in &exp.data {
        let truth = 10f64.powf(0.2 * x);
        assert!((y / truth - 1.0).abs() < 1e-4, "x = {x}：{y}，应是 {truth}");
    }
}

#[test]
fn calibration_errors() {
    // 刻度数字配不上刻度线（数字在两条刻度线中间）：报错。
    let mut c = String::new();
    writeln!(c, "1 w {X0} {Y0} 300 200 re S").unwrap();
    for v in [0.0, 5.0, 10.0] {
        c.push_str(&centered(&format!("{v:.0}"), page_x(v), Y0 - 12.0, 8.0));
    }
    c.push_str(&centered("7", page_x(7.5), Y0 - 12.0, 8.0));
    for v in [0.0, 2.0] {
        c.push_str(&right_aligned(
            &format!("{v:.1}"),
            X0 - 5.0,
            page_y(v) - 2.88,
            8.0,
        ));
    }
    writeln!(c, "{} S", polyline(line_curve, 1.0, 9.0, 8)).unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let mut recipe = first_recipe();
    recipe.curves = vec![curve("line", None, Some([5.0, 1.0]), None)];
    let error = format!("{:#}", extract(&pdf, &recipe).unwrap_err());
    assert!(error.contains("刻度"), "{error}");

    // 标注找不到；标注出现两次。
    let pdf = one_page_pdf(&figure_content(), &[]);
    let mut recipe = first_recipe();
    recipe.curves = vec![curve("x", Some("Z"), None, None)];
    assert!(format!("{:#}", extract(&pdf, &recipe).unwrap_err()).contains("找不到标注"));
    let twice = format!(
        "{}{}",
        figure_content(),
        centered("A", page_x(2.0), page_y(1.8), 8.0)
    );
    let pdf = one_page_pdf(&twice, &[]);
    assert!(format!("{:#}", extract(&pdf, &first_recipe()).unwrap_err()).contains("出现了 2 次"));
    // 曲线不够分。
    let pdf = one_page_pdf(&figure_content(), &[]);
    let mut recipe = first_recipe();
    recipe
        .curves
        .push(curve("extra", None, Some([1.0, 1.0]), Some(true)));
    assert!(format!("{:#}", extract(&pdf, &recipe).unwrap_err()).contains("没有可选的线"));
}

/// 手册印错的刻度数字（第二层校验）：定标时查出来，指出去掉哪个（哪两个）其余就对得上；
/// 配方用 misprints 更正、用 exclude 去掉以后照常定标；配方写的数字这一边没有时报错。
#[test]
fn misprinted_and_excluded_ticks() {
    // 纵轴的 1.5 印成了 15（像 Portra 160 把 2.0 印成 20）。
    let content = figure_content().replace("(1.5) Tj", "(15) Tj");
    let pdf = one_page_pdf(&content, &[]);
    let error = format!("{:#}", extract(&pdf, &first_recipe()).unwrap_err());
    assert!(error.contains("去掉数字 15 其余就对得上"), "{error}");
    let mut recipe = first_recipe();
    recipe.y.misprints = vec![[15.0, 1.5]];
    let result = extract(&pdf, &recipe).unwrap();
    assert!(result.y.ticks.iter().any(|t| t.value == 1.5));
    assert!(result.y.max_residual < 0.05, "{}", result.y.max_residual);
    // 也可以不用它定标。
    let mut recipe = first_recipe();
    recipe.y.exclude = vec![15.0];
    let result = extract(&pdf, &recipe).unwrap();
    assert_eq!(result.y.ticks.len(), 4);
    assert!((result.y.to_data(page_y(1.23)) - 1.23).abs() < 1e-9);

    // 横轴的 4、6 印反了（像 Portra 800）：去掉一个对不上，去掉两个才对得上。
    let content = figure_content()
        .replace("(4) ", "(@) ")
        .replace("(6) ", "(4) ")
        .replace("(@) ", "(6) ");
    let pdf = one_page_pdf(&content, &[]);
    let error = format!("{:#}", extract(&pdf, &first_recipe()).unwrap_err());
    assert!(error.contains("去掉数字 6 和 4 其余就对得上"), "{error}");
    let mut recipe = first_recipe();
    recipe.x.misprints = vec![[4.0, 6.0], [6.0, 4.0]];
    let result = extract(&pdf, &recipe).unwrap();
    assert!((result.x.to_data(page_x(7.3)) - 7.3).abs() < 1e-9);

    // 配方写的数字这一边没有。
    let pdf = one_page_pdf(&figure_content(), &[]);
    let mut recipe = first_recipe();
    recipe.y.misprints = vec![[3.0, 4.0]];
    let error = format!("{:#}", extract(&pdf, &recipe).unwrap_err());
    assert!(error.contains("没有数字 3"), "{error}");
    let mut recipe = first_recipe();
    recipe.x.exclude = vec![7.0];
    let error = format!("{:#}", extract(&pdf, &recipe).unwrap_err());
    assert!(error.contains("没有这个数字"), "{error}");
}

#[test]
fn recipe_checks_title_and_page() {
    let pdf = one_page_pdf(
        &format!(
            "{}{}",
            figure_content(),
            centered("Test Figure", 250.0, 320.0, 9.0)
        ),
        &[],
    );
    let document = Document::parse(&pdf).unwrap();
    let recipe = crate::recipe::Recipe {
        source: toml::from_str(
            r#"id = "t"
title = "t"
publisher = "p"
publication = "x"
edition = "2000-01"
url = "u"
sha256 = "0"
retrieved = "2000-01-01"
copyright = "c"
data_license = "d""#,
        )
        .unwrap(),
        figure: vec![first_recipe()],
        compare: Vec::new(),
        check: None,
    };
    assert_eq!(run_recipe(&document, &recipe, None).unwrap().len(), 1);
    let mut wrong = recipe.clone();
    wrong.figure[0].title = "Other Figure".into();
    assert!(
        format!("{:#}", run_recipe(&document, &wrong, None).unwrap_err())
            .contains("找不到图的标题")
    );
    let mut wrong = recipe;
    wrong.figure[0].page = 2;
    assert!(run_recipe(&document, &wrong, None).is_err());
}

#[test]
fn compares_with_bitmap() {
    // 把第一张图画成位图（每点 2 像素，框线和曲线都是黑的，画点时取整），放进另一份 PDF：读出的
    // 曲线应落在位图的黑线上（偏差不到 1.5 像素）；位图里的曲线挪了 6 像素，偏差就大了。
    let vector = one_page_pdf(&figure_content(), &[]);
    let result = extract(&vector, &first_recipe()).unwrap();
    let scale = 2.0;
    let (width, height) = (340usize * 2, 240usize * 2);
    let origin = Pt::new(80.0, 80.0);
    let render = |shift: f64| {
        let mut pixels = vec![255u8; width * height * 3];
        let mut dot = |p: Pt| {
            let (i, j) = (
                ((p.x - origin.x) * scale) as i64,
                (height as f64 - (p.y - origin.y) * scale) as i64,
            );
            if i >= 0 && j >= 0 && (i as usize) < width && (j as usize) < height {
                let k = (j as usize * width + i as usize) * 3;
                pixels[k..k + 3].fill(0);
            }
        };
        let plot = result.plot_box;
        for k in 0..=3000 {
            let t = f64::from(k) / 3000.0;
            for p in [
                Pt::new(plot.x0 + t * plot.width(), plot.y0),
                Pt::new(plot.x0 + t * plot.width(), plot.y1),
                Pt::new(plot.x0, plot.y0 + t * plot.height()),
                Pt::new(plot.x1, plot.y0 + t * plot.height()),
            ] {
                dot(p);
            }
        }
        for curve in &result.curves {
            for w in curve.page_points.windows(2) {
                for k in 0..=20 {
                    let p = w[0].lerp(w[1], f64::from(k) / 20.0);
                    dot(Pt::new(p.x, p.y + shift / scale));
                }
            }
        }
        pixels
    };
    let bitmap_pdf = |pixels: &[u8]| {
        let mut builder = PdfBuilder::new();
        let image = builder.add_stream(
            &format!("/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8"),
            pixels,
            true,
        );
        let contents = builder.add_stream(
            "",
            format!(
                "q {} 0 0 {} {} {} cm /Im0 Do Q",
                width as f64 / scale,
                height as f64 / scale,
                origin.x,
                origin.y
            )
            .as_bytes(),
            true,
        );
        let pages = builder.reserve();
        let page = builder.add(&format!(
            "<< /Type /Page /Parent {pages} 0 R /Contents {contents} 0 R /Resources << /XObject << /Im0 {image} 0 R >> >> >>"
        ));
        builder.set(
            pages,
            format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
                .as_bytes(),
        );
        let catalog = builder.add(&format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
        builder.finish(catalog)
    };
    let check = std::env::temp_dir().join(format!("spektrum-digitize-test-{}", std::process::id()));
    std::fs::create_dir_all(&check).unwrap();
    let cmp = crate::recipe::CompareRecipe {
        figure: "test".into(),
        product: None,
        edition: "bitmap".into(),
        url: String::new(),
        sha256: String::new(),
        page: 1,
        image: 0,
    };
    let same = Document::parse(&bitmap_pdf(&render(0.0))).unwrap();
    let results = crate::compare::compare(&same, &result, &cmp, &check).unwrap();
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(
            r.max_px <= 1.5 && r.median_px < 0.8 && r.missing == 0,
            "{}：中位 {}、最大 {} 像素，找不到 {}",
            r.curve,
            r.median_px,
            r.max_px,
            r.missing
        );
        assert!((r.pt_per_px - 0.5).abs() < 0.01, "{}", r.pt_per_px);
    }
    let shifted = Document::parse(&bitmap_pdf(&render(6.0))).unwrap();
    let results = crate::compare::compare(&shifted, &result, &cmp, &check).unwrap();
    assert!(
        results.iter().any(|r| r.median_px > 3.0),
        "{:?}",
        results.iter().map(|r| r.median_px).collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(&check).ok();
}

/// 按绘图顺序拼接（`join_by_draw_order`）：曲线平的那几段是水平线，首尾接上的要并进曲线（Supra
/// Endura 特性曲线的趾部）；没接上的横线（刻度、网格那种）不算曲线。
#[test]
fn draw_order_keeps_flat_pieces() {
    fn toe(x: f64) -> f64 {
        if x < 3.0 { 0.3 } else { 0.3 + 0.15 * (x - 3.0) }
    }
    let mut c = figure_content();
    // 先画一段没接上的横线，再画曲线：0.5–3.0 是三段水平线，之后是斜线，一段一个子路径。
    writeln!(c, "{} S", polyline(|_| 1.9, 0.1, 0.4, 1)).unwrap();
    let knots = [0.5, 1.0, 2.0, 3.0, 4.5, 6.0, 7.5, 9.5];
    for pair in knots.windows(2) {
        writeln!(c, "{} S", polyline(toe, pair[0], pair[1], 1)).unwrap();
    }
    // 曲线后面又一段横线（往回跳）。
    writeln!(c, "{} S", polyline(|_| 1.8, 6.0, 7.0, 1)).unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let mut recipe = first_recipe();
    recipe.join_by_draw_order = true;
    recipe.curves = vec![curve("toe", None, Some([6.0, toe(6.0)]), Some(false))];
    let result = extract(&pdf, &recipe).unwrap();
    let toe_curve = &result.curves[0];
    assert!(
        (toe_curve.data[0][0] - 0.5).abs() < 1e-3,
        "趾部的水平线要并进来，从 0.5 起，读出的从 {} 起",
        toe_curve.data[0][0]
    );
    assert!((toe_curve.data.last().unwrap()[0] - 9.5).abs() < 1e-3);
    assert_on(&result, "toe", toe, 1e-4);
}

/// 只有框、刻度线和刻度数字（照抄 [`figure_content`] 的，不带曲线）。
fn frame_and_labels() -> String {
    let mut c = String::new();
    writeln!(c, "0 0 0 RG 1 w {X0} {Y0} 300 200 re S").unwrap();
    for v in (0..=10).step_by(2) {
        writeln!(
            c,
            "{x} {Y0} m {x} {} l S",
            Y0 + 5.0,
            x = page_x(f64::from(v))
        )
        .unwrap();
    }
    for v in [0.5, 1.0, 1.5] {
        writeln!(c, "{X0} {y} m {} {y} l S", X0 + 5.0, y = page_y(v)).unwrap();
    }
    let labels: String = figure_content()
        .lines()
        .filter(|l| l.contains("BT"))
        .map(|l| format!("{l}\n"))
        .collect();
    c.push_str(&labels);
    c
}

/// `line_width_tolerance`：同一条曲线拆成线宽 0.96、1.00 两段（E-4020 的黄感层），缺省的 0.01 不接，
/// 放宽到 0.05 才接成一条。
#[test]
fn joins_pieces_with_slightly_different_widths() {
    let mut c = frame_and_labels();
    writeln!(c, "0.96 w {} S", polyline(bump_curve, 0.5, 5.0, 20)).unwrap();
    writeln!(c, "1.00 w {} S", polyline(bump_curve, 5.0, 9.5, 20)).unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let mut recipe = first_recipe();
    recipe.curves = vec![curve(
        "split",
        None,
        Some([2.0, bump_curve(2.0)]),
        Some(false),
    )];
    let strict = extract(&pdf, &recipe).unwrap();
    let last = strict.curves[0].data.last().unwrap()[0];
    assert!(last < 5.5, "缺省不该接上线宽不同的一段，读到 {last}");
    recipe.line_width_tolerance = Some(0.05);
    let loose = extract(&pdf, &recipe).unwrap();
    assert!((loose.curves[0].data.last().unwrap()[0] - 9.5).abs() < 1e-3);
    assert_on(&loose, "split", bump_curve, 1e-4);
}

/// 曲线 `base`：几条线重合的部分只画了一条（Ever-Beauty 的 G、B 只画了肩部），这条在分岔处接上共用线，
/// 另一头是自己的终点，不接回共用线。
#[test]
fn partial_curve_takes_the_shared_part_from_its_base() {
    fn shared(x: f64) -> f64 {
        0.2 + 0.15 * x
    }
    fn branch(x: f64) -> f64 {
        shared(x) - 0.02 * (x - 6.0) * (x - 6.0)
    }
    let mut c = frame_and_labels();
    writeln!(c, "{} S", polyline(shared, 0.5, 9.5, 18)).unwrap();
    writeln!(c, "[3 2] 0 d {} S [] 0 d", polyline(branch, 6.0, 9.5, 14)).unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let mut recipe = first_recipe();
    let mut b = curve("branch", None, Some([9.0, branch(9.0)]), Some(true));
    b.base = Some("shared".into());
    recipe.curves = vec![
        curve("shared", None, Some([2.0, shared(2.0)]), Some(false)),
        b,
    ];
    let result = extract(&pdf, &recipe).unwrap();
    let branch_curve = &result.curves[1];
    assert!(
        (branch_curve.data[0][0] - 0.5).abs() < 1e-3,
        "分岔以前接共用线"
    );
    assert!((branch_curve.data.last().unwrap()[0] - 9.5).abs() < 1e-3);
    assert_on(
        &result,
        "branch",
        |x| if x < 6.0 { shared(x) } else { branch(x) },
        1e-3,
    );
}
