//! 解释页面的内容流（第 8、9 章的子集），得到页面坐标里画了什么：描边、填充的路径（带颜色、
//! 线宽、虚线），每个字的位置、大小和方向，放了哪些图片。表单 XObject 递归进去。
//! 剪切、阴影、透明度一概不管：数字化只要几何和文字。

use std::collections::HashMap;

use anyhow::{Result, bail};

use super::font::Font;
use super::{Dict, Document, Lexer, Object, Page, Token, object_from};
use crate::geom::{Matrix, Pt, Rect, Segment, Subpath};

/// 颜色，按设定时的色彩空间记。
#[derive(Clone, Debug, PartialEq)]
pub enum Color {
    Gray(f64),
    Rgb([f64; 3]),
    Cmyk([f64; 4]),
    /// 其他色彩空间（Separation、DeviceN、Pattern……）的分量。
    Other(Vec<f64>),
}

impl Color {
    /// 大致的 sRGB（0–1），核对用的 SVG 用。
    pub fn approx_rgb(&self) -> [f64; 3] {
        match self {
            Color::Gray(g) => [*g; 3],
            Color::Rgb(rgb) => *rgb,
            Color::Cmyk([c, m, y, k]) => [
                (1.0 - c) * (1.0 - k),
                (1.0 - m) * (1.0 - k),
                (1.0 - y) * (1.0 - k),
            ],
            // Separation 一类：分量是着色量，1 是满色。按黑灰估。
            Color::Other(v) => [1.0 - v.first().copied().unwrap_or(1.0).clamp(0.0, 1.0); 3],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Stroke,
    Fill,
    FillStroke,
}

/// 画出来的一条路径。
#[derive(Clone, Debug)]
pub struct PathItem {
    pub paint: Paint,
    pub stroke: Color,
    pub fill: Color,
    /// 页面坐标里的线宽（按 CTM 缩放）。
    pub line_width: f64,
    /// 虚线的段长（页面坐标）；实线是空的。
    pub dash: Vec<f64>,
    pub subpaths: Vec<Subpath>,
}

impl PathItem {
    pub fn bounds(&self) -> Option<Rect> {
        Rect::bounding(self.subpaths.iter().flat_map(|s| s.points()))
    }

    pub fn strokes(&self) -> bool {
        matches!(self.paint, Paint::Stroke | Paint::FillStroke)
    }
}

/// 一个字。
#[derive(Clone, Debug)]
pub struct Glyph {
    pub text: String,
    /// 字的原点（基线左端），页面坐标。
    pub origin: Pt,
    /// 原点到下一个字原点的位移（不含字距、词距）。
    pub advance: Pt,
    /// 字号：文字空间的 1 个单位竖直方向在页面上多长。
    pub size: f64,
    /// 字的“上”方向（单位向量）。横排的字是 (0, 1)。
    pub up: Pt,
}

/// 放在页面上的图片：对象号和 CTM（图片的单位正方形映射到页面）。
#[derive(Clone, Debug)]
pub struct ImageItem {
    pub object: u32,
    pub matrix: Matrix,
}

/// 一页画了什么。
#[derive(Clone, Debug, Default)]
pub struct PageContent {
    pub paths: Vec<PathItem>,
    pub glyphs: Vec<Glyph>,
    pub images: Vec<ImageItem>,
    pub media_box: Option<Rect>,
}

#[derive(Clone)]
struct GraphicsState {
    ctm: Matrix,
    stroke: Color,
    fill: Color,
    stroke_space: Space,
    fill_space: Space,
    line_width: f64,
    dash: Vec<f64>,
    // 文字状态（第 9.3 节），随 q/Q 保存。
    char_spacing: f64,
    word_spacing: f64,
    horizontal_scale: f64,
    leading: f64,
    rise: f64,
    font: Option<usize>,
    font_size: f64,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            ctm: Matrix::IDENTITY,
            stroke: Color::Gray(0.0),
            fill: Color::Gray(0.0),
            stroke_space: Space::Gray,
            fill_space: Space::Gray,
            line_width: 1.0,
            dash: Vec::new(),
            char_spacing: 0.0,
            word_spacing: 0.0,
            horizontal_scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            font: None,
            font_size: 0.0,
        }
    }
}

/// 解释一页。
pub fn interpret_page(document: &Document, page: &Page) -> Result<PageContent> {
    let mut out = PageContent {
        media_box: document
            .get(&page.dict, "MediaBox")
            .and_then(Object::as_array)
            .and_then(|a| {
                let v: Vec<f64> = a
                    .iter()
                    .filter_map(|o| document.resolve(o).as_f64())
                    .collect();
                (v.len() == 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
            }),
        ..Default::default()
    };
    let content = match page.dict.get("Contents") {
        Some(object) => document.contents(object)?,
        None => Vec::new(),
    };
    let resources = document
        .get(&page.dict, "Resources")
        .and_then(Object::as_dict)
        .cloned()
        .unwrap_or_default();
    let mut interpreter = Interpreter {
        document,
        fonts: Vec::new(),
        font_cache: HashMap::new(),
        out: &mut out,
    };
    interpreter.run(&content, &resources, GraphicsState::default(), 0)?;
    Ok(out)
}

struct Interpreter<'a> {
    document: &'a Document,
    fonts: Vec<Font>,
    /// 字体字典的对象号（直接写在资源里的用名字的哈希）→ `fonts` 的下标。
    font_cache: HashMap<String, usize>,
    out: &'a mut PageContent,
}

impl Interpreter<'_> {
    fn run(
        &mut self,
        content: &[u8],
        resources: &Dict,
        state: GraphicsState,
        depth: usize,
    ) -> Result<()> {
        if depth > 16 {
            bail!("表单 XObject 嵌套太深");
        }
        let document = self.document;
        let mut stack = vec![state];
        let mut operands: Vec<Object> = Vec::new();
        let mut subpaths: Vec<Subpath> = Vec::new();
        let mut current: Option<Subpath> = None;
        let mut text_matrix = Matrix::IDENTITY;
        let mut line_matrix = Matrix::IDENTITY;
        let mut lexer = Lexer::new(content, 0);
        let resource = |kind: &str, name: &str| -> Option<&Object> {
            let dict = document.get(resources, kind)?.as_dict()?;
            dict.get(name)
        };

        while let Some(token) = lexer.next_token()? {
            let op: &[u8] = match token {
                Token::Keyword(word) if !matches!(word, b"true" | b"false" | b"null") => word,
                other => {
                    operands.push(object_from(other, &mut lexer, false)?);
                    continue;
                }
            };
            let num = |i: usize| -> f64 {
                operands
                    .len()
                    .checked_sub(i)
                    .and_then(|k| operands.get(k))
                    .and_then(Object::as_f64)
                    .unwrap_or(0.0)
            };
            let gs = stack.last_mut().expect("栈底的状态不弹");
            let to_page = |gs: &GraphicsState, x: f64, y: f64| gs.ctm.apply(Pt::new(x, y));
            match op {
                b"q" => {
                    let copy = gs.clone();
                    stack.push(copy);
                }
                b"Q" => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                b"cm" => {
                    let m = Matrix([num(6), num(5), num(4), num(3), num(2), num(1)]);
                    gs.ctm = m.then(gs.ctm);
                }
                b"w" => gs.line_width = num(1),
                b"d" => {
                    let pattern = operands
                        .len()
                        .checked_sub(2)
                        .and_then(|i| operands[i].as_array())
                        .map(|a| a.iter().filter_map(Object::as_f64).collect())
                        .unwrap_or_default();
                    gs.dash = pattern;
                }
                b"gs" => {
                    if let Some(name) = operands.last().and_then(Object::as_name)
                        && let Some(ext) = resource("ExtGState", name)
                            .map(|o| document.resolve(o))
                            .and_then(Object::as_dict)
                    {
                        if let Some(width) = document.get(ext, "LW").and_then(Object::as_f64) {
                            gs.line_width = width;
                        }
                        if let Some(dash) = document.get(ext, "D").and_then(Object::as_array)
                            && let Some(pattern) =
                                dash.first().and_then(|o| document.resolve(o).as_array())
                        {
                            gs.dash = pattern
                                .iter()
                                .filter_map(|o| document.resolve(o).as_f64())
                                .collect();
                        }
                    }
                }
                b"CS" | b"cs" => {
                    let space = operands
                        .last()
                        .and_then(Object::as_name)
                        .map_or(Space::Gray, |name| color_space(document, resources, name));
                    let initial = initial_color(space);
                    if op == b"CS" {
                        gs.stroke_space = space;
                        gs.stroke = initial;
                    } else {
                        gs.fill_space = space;
                        gs.fill = initial;
                    }
                }
                b"SC" | b"SCN" | b"sc" | b"scn" => {
                    let values: Vec<f64> = operands.iter().filter_map(Object::as_f64).collect();
                    let stroke = op[0] == b'S';
                    let space = if stroke {
                        gs.stroke_space
                    } else {
                        gs.fill_space
                    };
                    let color = color_from(&values, space);
                    if stroke {
                        gs.stroke = color;
                    } else {
                        gs.fill = color;
                    }
                }
                b"G" | b"g" | b"RG" | b"rg" | b"K" | b"k" => {
                    let (color, space) = match op {
                        b"G" | b"g" => (Color::Gray(num(1)), Space::Gray),
                        b"RG" | b"rg" => (Color::Rgb([num(3), num(2), num(1)]), Space::Rgb),
                        _ => (Color::Cmyk([num(4), num(3), num(2), num(1)]), Space::Cmyk),
                    };
                    if op[0].is_ascii_uppercase() {
                        gs.stroke = color;
                        gs.stroke_space = space;
                    } else {
                        gs.fill = color;
                        gs.fill_space = space;
                    }
                }
                // 路径（第 8.5.2 节）。
                b"m" => {
                    if let Some(done) = current.take() {
                        subpaths.push(done);
                    }
                    current = Some(Subpath {
                        start: to_page(gs, num(2), num(1)),
                        segments: Vec::new(),
                        closed: false,
                    });
                }
                b"l" | b"c" | b"v" | b"y" => {
                    if let Some(path) = current.as_mut() {
                        let from = path.segments.last().map_or(path.start, |s| s.end());
                        let segment = match op {
                            b"l" => Segment::Line(to_page(gs, num(2), num(1))),
                            b"c" => Segment::Cubic(
                                to_page(gs, num(6), num(5)),
                                to_page(gs, num(4), num(3)),
                                to_page(gs, num(2), num(1)),
                            ),
                            b"v" => Segment::Cubic(
                                from,
                                to_page(gs, num(4), num(3)),
                                to_page(gs, num(2), num(1)),
                            ),
                            _ => {
                                let end = to_page(gs, num(2), num(1));
                                Segment::Cubic(to_page(gs, num(4), num(3)), end, end)
                            }
                        };
                        path.segments.push(segment);
                    }
                }
                b"h" => {
                    if let Some(path) = current.as_mut() {
                        path.closed = true;
                    }
                }
                b"re" => {
                    if let Some(done) = current.take() {
                        subpaths.push(done);
                    }
                    let (x, y, w, h) = (num(4), num(3), num(2), num(1));
                    subpaths.push(Subpath {
                        start: to_page(gs, x, y),
                        segments: vec![
                            Segment::Line(to_page(gs, x + w, y)),
                            Segment::Line(to_page(gs, x + w, y + h)),
                            Segment::Line(to_page(gs, x, y + h)),
                        ],
                        closed: true,
                    });
                }
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    if let Some(mut done) = current.take() {
                        if matches!(op, b"s" | b"b" | b"b*") {
                            done.closed = true;
                        }
                        subpaths.push(done);
                    }
                    let paint = match op {
                        b"S" | b"s" => Some(Paint::Stroke),
                        b"f" | b"F" | b"f*" => Some(Paint::Fill),
                        b"n" => None,
                        _ => Some(Paint::FillStroke),
                    };
                    let taken = std::mem::take(&mut subpaths);
                    if let Some(paint) = paint
                        && !taken.is_empty()
                    {
                        let scale = gs.ctm.scale();
                        self.out.paths.push(PathItem {
                            paint,
                            stroke: gs.stroke.clone(),
                            fill: gs.fill.clone(),
                            // 线宽 0 是设备上最细的线，按 0 记。
                            line_width: gs.line_width * scale,
                            dash: gs.dash.iter().map(|d| d * scale).collect(),
                            subpaths: taken,
                        });
                    }
                }
                b"W" | b"W*" => {}
                // 文字（第 9 章）。
                b"BT" => {
                    text_matrix = Matrix::IDENTITY;
                    line_matrix = Matrix::IDENTITY;
                }
                b"ET" => {}
                b"Tc" => gs.char_spacing = num(1),
                b"Tw" => gs.word_spacing = num(1),
                b"Tz" => gs.horizontal_scale = num(1) / 100.0,
                b"TL" => gs.leading = num(1),
                b"Ts" => gs.rise = num(1),
                b"Tr" => {}
                b"Tf" => {
                    gs.font_size = num(1);
                    let name = operands
                        .len()
                        .checked_sub(2)
                        .and_then(|i| operands[i].as_name())
                        .map(str::to_string);
                    gs.font = match name {
                        Some(name) => resource("Font", &name).map(|object| {
                            let key = match object {
                                Object::Ref(number) => format!("#{number}"),
                                _ => format!("{depth}/{name}"),
                            };
                            *self.font_cache.entry(key).or_insert_with(|| {
                                let dict = document
                                    .resolve(object)
                                    .as_dict()
                                    .cloned()
                                    .unwrap_or_default();
                                self.fonts.push(Font::load(document, &dict));
                                self.fonts.len() - 1
                            })
                        }),
                        None => None,
                    };
                }
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        gs.leading = -num(1);
                    }
                    line_matrix = Matrix::translate(num(2), num(1)).then(line_matrix);
                    text_matrix = line_matrix;
                }
                b"Tm" => {
                    line_matrix = Matrix([num(6), num(5), num(4), num(3), num(2), num(1)]);
                    text_matrix = line_matrix;
                }
                b"T*" => {
                    line_matrix = Matrix::translate(0.0, -gs.leading).then(line_matrix);
                    text_matrix = line_matrix;
                }
                b"Tj" | b"'" | b"\"" | b"TJ" => {
                    if op == b"\"" {
                        gs.word_spacing = num(3);
                        gs.char_spacing = num(2);
                    }
                    if op == b"'" || op == b"\"" {
                        line_matrix = Matrix::translate(0.0, -gs.leading).then(line_matrix);
                        text_matrix = line_matrix;
                    }
                    let gs = gs.clone();
                    let pieces: Vec<Object> = match (op, operands.last()) {
                        (b"TJ", Some(Object::Array(items))) => items.clone(),
                        (_, Some(object @ Object::Str(_))) => vec![object.clone()],
                        _ => Vec::new(),
                    };
                    for piece in pieces {
                        match piece {
                            Object::Str(bytes) => self.show(&bytes, &gs, &mut text_matrix),
                            other => {
                                if let Some(adjust) = other.as_f64() {
                                    let tx = -adjust / 1000.0 * gs.font_size * gs.horizontal_scale;
                                    text_matrix = Matrix::translate(tx, 0.0).then(text_matrix);
                                }
                            }
                        }
                    }
                }
                b"Do" => {
                    if let Some(name) = operands.last().and_then(Object::as_name)
                        && let Some(Object::Ref(number)) = resource("XObject", name)
                    {
                        let number = *number;
                        let gs = gs.clone();
                        self.xobject(number, &gs, resources, depth)?;
                    }
                }
                b"BI" => {
                    // 内嵌图片：跳到 EI。
                    match super::find(content, b"EI", lexer.pos) {
                        Some(end) => lexer.pos = end + 2,
                        None => bail!("内嵌图片没有 EI"),
                    }
                }
                _ => {}
            }
            operands.clear();
        }
        Ok(())
    }

    /// 显示一个字符串（第 9.4.4 节）：记下每个字，文字矩阵往前移。
    fn show(&mut self, bytes: &[u8], gs: &GraphicsState, text_matrix: &mut Matrix) {
        let Some(font) = gs.font.and_then(|i| self.fonts.get(i)) else {
            return;
        };
        for code in font.codes(bytes) {
            // 文字渲染矩阵 Trm = [Tfs·Th 0 0 Tfs 0 Trise] × Tm × CTM。
            let render = Matrix([
                gs.font_size * gs.horizontal_scale,
                0.0,
                0.0,
                gs.font_size,
                0.0,
                gs.rise,
            ])
            .then(*text_matrix)
            .then(gs.ctm);
            let width = font.width(code);
            let up_vector = render.apply_vector(Pt::new(0.0, 1.0));
            let size = up_vector.x.hypot(up_vector.y);
            let advance = render.apply_vector(Pt::new(width, 0.0));
            self.out.glyphs.push(Glyph {
                text: font.text(code),
                origin: render.apply(Pt::new(0.0, 0.0)),
                advance,
                size,
                up: if size > 0.0 {
                    Pt::new(up_vector.x / size, up_vector.y / size)
                } else {
                    Pt::new(0.0, 1.0)
                },
            });
            let spacing = gs.char_spacing
                + if font.is_space(code) {
                    gs.word_spacing
                } else {
                    0.0
                };
            let tx = (width * gs.font_size + spacing) * gs.horizontal_scale;
            *text_matrix = Matrix::translate(tx, 0.0).then(*text_matrix);
        }
    }

    fn xobject(
        &mut self,
        number: u32,
        gs: &GraphicsState,
        resources: &Dict,
        depth: usize,
    ) -> Result<()> {
        let document = self.document;
        let Some(dict) = document.object(number).and_then(Object::as_dict) else {
            return Ok(());
        };
        match document.get(dict, "Subtype").and_then(Object::as_name) {
            Some("Image") => self.out.images.push(ImageItem {
                object: number,
                matrix: gs.ctm,
            }),
            Some("Form") => {
                let matrix = document
                    .get(dict, "Matrix")
                    .and_then(Object::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|o| document.resolve(o).as_f64())
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| v.len() == 6)
                    .map_or(Matrix::IDENTITY, |v| {
                        Matrix([v[0], v[1], v[2], v[3], v[4], v[5]])
                    });
                let content = document.stream(number)?;
                let inner_resources = document
                    .get(dict, "Resources")
                    .and_then(Object::as_dict)
                    .cloned()
                    .unwrap_or_else(|| resources.clone());
                let mut state = gs.clone();
                state.ctm = matrix.then(gs.ctm);
                self.run(&content, &inner_resources, state, depth + 1)?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// 色彩空间的种类：设备灰、RGB、CMYK（ICCBased 按分量数归进去），其余（专色、DeviceN、索引、
/// 图案、Lab）不换算，原样记分量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Other,
}

fn color_space(document: &Document, resources: &Dict, name: &str) -> Space {
    match name {
        "DeviceGray" | "G" | "CalGray" => return Space::Gray,
        "DeviceRGB" | "RGB" | "CalRGB" => return Space::Rgb,
        "DeviceCMYK" | "CMYK" => return Space::Cmyk,
        "Pattern" => return Space::Other,
        _ => {}
    }
    let Some(space) = document
        .get(resources, "ColorSpace")
        .and_then(Object::as_dict)
        .and_then(|d| d.get(name))
        .map(|o| document.resolve(o))
    else {
        return Space::Other;
    };
    let items = match space {
        Object::Array(items) => items.as_slice(),
        Object::Name(n) => return color_space(document, &Dict::new(), n),
        _ => return Space::Other,
    };
    match items.first().and_then(Object::as_name) {
        Some("ICCBased") => {
            let n = items
                .get(1)
                .and_then(|o| match o {
                    Object::Ref(n) => document.object(*n).and_then(Object::as_dict),
                    _ => None,
                })
                .and_then(|d| document.get(d, "N"))
                .and_then(Object::as_i64);
            match n {
                Some(1) => Space::Gray,
                Some(4) => Space::Cmyk,
                _ => Space::Rgb,
            }
        }
        Some("CalGray") => Space::Gray,
        Some("CalRGB") => Space::Rgb,
        _ => Space::Other,
    }
}

/// 设色彩空间后的初始颜色（第 8.6.5 节：黑；专色是满色 1）。
fn initial_color(space: Space) -> Color {
    match space {
        Space::Gray => Color::Gray(0.0),
        Space::Rgb => Color::Rgb([0.0; 3]),
        Space::Cmyk => Color::Cmyk([0.0, 0.0, 0.0, 1.0]),
        Space::Other => Color::Other(vec![1.0]),
    }
}

/// SC/SCN 的分量：按当前色彩空间解释，分量数对不上的原样记。
fn color_from(values: &[f64], space: Space) -> Color {
    match (space, values) {
        (Space::Gray, [g]) => Color::Gray(*g),
        (Space::Rgb, [r, g, b]) => Color::Rgb([*r, *g, *b]),
        (Space::Cmyk, [c, m, y, k]) => Color::Cmyk([*c, *m, *y, *k]),
        _ => Color::Other(values.to_vec()),
    }
}
