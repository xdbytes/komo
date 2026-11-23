//! 字体：字符码怎么变成文字、每个字多宽（第 9.6–9.10 节）。只为认刻度数字和图里的标注，
//! 不画字形。
//!
//! - 文字：先查 ToUnicode；没有就按编码（基础编码 + Differences 的字形名）。
//! - 字宽：简单字体的 Widths（千分之一个字号）；Type0 的 W、DW；Type3 按 FontMatrix 换算。
//!   没有字宽表的（标准 14 种字体）按常见数字字体估：数字 0.556，点 0.278，其余 0.5。
//!   字宽只用来定每个字的位置、把连在一起的刻度数字拆开，估得粗一点不要紧。

use std::collections::HashMap;

use super::{Dict, Document, Lexer, Object, Token};

#[derive(Clone, Debug)]
pub struct Font {
    /// Type0：两字节一个字符码。
    two_byte: bool,
    first_char: u32,
    widths: Vec<f64>,
    cid_widths: HashMap<u32, f64>,
    default_width: Option<f64>,
    /// 字宽单位换到文字空间：一般是 1/1000，Type3 是 FontMatrix 的 a。
    scale: f64,
    to_unicode: HashMap<u32, String>,
    encoding: HashMap<u32, String>,
}

impl Font {
    pub fn load(document: &Document, dict: &Dict) -> Self {
        let subtype = document
            .get(dict, "Subtype")
            .and_then(Object::as_name)
            .unwrap_or("");
        let two_byte = subtype == "Type0";
        let numbers = |object: Option<&Object>| -> Vec<f64> {
            object
                .and_then(Object::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|o| document.resolve(o).as_f64())
                        .collect()
                })
                .unwrap_or_default()
        };
        let scale = if subtype == "Type3" {
            numbers(document.get(dict, "FontMatrix"))
                .first()
                .copied()
                .unwrap_or(0.001)
        } else {
            0.001
        };
        let first_char = document
            .get(dict, "FirstChar")
            .and_then(Object::as_i64)
            .unwrap_or(0)
            .max(0) as u32;
        let widths = numbers(document.get(dict, "Widths"));
        let descriptor = document
            .get(dict, "FontDescriptor")
            .and_then(Object::as_dict);
        let mut default_width = descriptor
            .and_then(|d| document.get(d, "MissingWidth"))
            .and_then(Object::as_f64)
            .filter(|&w| w > 0.0);
        let mut cid_widths = HashMap::new();
        if two_byte
            && let Some(descendant) = document
                .get(dict, "DescendantFonts")
                .and_then(Object::as_array)
                .and_then(|a| a.first())
                .and_then(|o| document.resolve(o).as_dict())
        {
            default_width = Some(
                document
                    .get(descendant, "DW")
                    .and_then(Object::as_f64)
                    .unwrap_or(1000.0),
            );
            if let Some(w) = document.get(descendant, "W").and_then(Object::as_array) {
                read_cid_widths(document, w, &mut cid_widths);
            }
        }
        let to_unicode = document
            .get(dict, "ToUnicode")
            .and_then(|_| match dict.get("ToUnicode") {
                Some(Object::Ref(number)) => document.stream(*number).ok(),
                _ => None,
            })
            .map(|cmap| parse_to_unicode(&cmap))
            .unwrap_or_default();
        let encoding = if two_byte {
            HashMap::new()
        } else {
            simple_encoding(document, dict)
        };
        Self {
            two_byte,
            first_char,
            widths,
            cid_widths,
            default_width,
            scale,
            to_unicode,
            encoding,
        }
    }

    /// 把字符串拆成字符码。
    pub fn codes(&self, bytes: &[u8]) -> Vec<u32> {
        if self.two_byte {
            bytes
                .chunks(2)
                .map(|c| u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0)))
                .collect()
        } else {
            bytes.iter().map(|&b| u32::from(b)).collect()
        }
    }

    /// 单字节的 32 是空格，字间距 Tw 只加在它上面（第 9.3.3 节）。
    pub fn is_space(&self, code: u32) -> bool {
        !self.two_byte && code == 32
    }

    /// 字符码对应的文字。认不出的是 U+FFFD。
    pub fn text(&self, code: u32) -> String {
        if let Some(text) = self.to_unicode.get(&code) {
            return text.clone();
        }
        if let Some(text) = self.encoding.get(&code) {
            return text.clone();
        }
        if !self.two_byte && (32..127).contains(&code) {
            return char::from(code as u8).to_string();
        }
        "\u{FFFD}".into()
    }

    /// 字宽，单位是文字空间（乘字号就是长度）。
    pub fn width(&self, code: u32) -> f64 {
        let glyph = if self.two_byte {
            self.cid_widths.get(&code).copied().or(self.default_width)
        } else {
            code.checked_sub(self.first_char)
                .and_then(|i| self.widths.get(i as usize).copied())
                .or(self.default_width)
        };
        match glyph {
            Some(width) => width * self.scale,
            None => fallback_width(&self.text(code)),
        }
    }
}

fn fallback_width(text: &str) -> f64 {
    match text.chars().next() {
        Some('0'..='9') => 0.556,
        Some('.' | ',' | ' ') => 0.278,
        Some('-') => 0.333,
        _ => 0.5,
    }
}

/// W 数组（第 9.7.4.3 节）：`c [w1 w2 …]` 或 `c_first c_last w`。
fn read_cid_widths(document: &Document, items: &[Object], out: &mut HashMap<u32, f64>) {
    let mut i = 0;
    while i < items.len() {
        let Some(first) = document.resolve(&items[i]).as_i64() else {
            return;
        };
        match items.get(i + 1).map(|o| document.resolve(o)) {
            Some(Object::Array(list)) => {
                for (k, w) in list.iter().enumerate() {
                    if let Some(w) = document.resolve(w).as_f64() {
                        out.insert(first as u32 + k as u32, w);
                    }
                }
                i += 2;
            }
            Some(last) => {
                let (Some(last), Some(w)) = (
                    last.as_i64(),
                    items.get(i + 2).and_then(|o| document.resolve(o).as_f64()),
                ) else {
                    return;
                };
                for code in first..=last.min(first + 65_535) {
                    out.insert(code as u32, w);
                }
                i += 3;
            }
            None => return,
        }
    }
}

/// 简单字体的编码：基础编码的 ASCII 部分 + WinAnsi 的几个常见高位字符 + Differences。
fn simple_encoding(document: &Document, dict: &Dict) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let encoding = document.get(dict, "Encoding");
    let base = match encoding {
        Some(Object::Name(name)) => name.as_str(),
        Some(Object::Dict(d)) => document
            .get(d, "BaseEncoding")
            .and_then(Object::as_name)
            .unwrap_or("StandardEncoding"),
        _ => "StandardEncoding",
    };
    if base == "WinAnsiEncoding" {
        for (code, text) in [
            (0x91, "‘"),
            (0x92, "’"),
            (0x93, "“"),
            (0x94, "”"),
            (0x95, "•"),
            (0x96, "–"),
            (0x97, "—"),
            (0xA0, " "),
            (0xB0, "°"),
            (0xB1, "±"),
            (0xB5, "µ"),
            (0xD7, "×"),
        ] {
            map.insert(code, text.to_string());
        }
    }
    if let Some(Object::Dict(d)) = encoding
        && let Some(differences) = document.get(d, "Differences").and_then(Object::as_array)
    {
        let mut code = 0u32;
        for item in differences {
            match document.resolve(item) {
                Object::Int(value) => code = (*value).max(0) as u32,
                Object::Name(name) => {
                    map.insert(code, glyph_text(name));
                    code += 1;
                }
                _ => {}
            }
        }
    }
    map
}

/// 字形名换成文字：常见的名字、`uniXXXX`、单个字母。
pub fn glyph_text(name: &str) -> String {
    let known = match name {
        "space" | "nbspace" | "nonbreakingspace" => " ",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "period" => ".",
        "comma" => ",",
        "hyphen" => "-",
        "minus" => "−",
        "endash" => "–",
        "emdash" => "—",
        "plus" => "+",
        "percent" => "%",
        "parenleft" => "(",
        "parenright" => ")",
        "bracketleft" => "[",
        "bracketright" => "]",
        "slash" => "/",
        "colon" => ":",
        "semicolon" => ";",
        "equal" => "=",
        "less" => "<",
        "greater" => ">",
        "asterisk" => "*",
        "degree" => "°",
        "mu" | "uni00B5" => "µ",
        "multiply" => "×",
        "quoteright" => "’",
        "quoteleft" => "‘",
        "quotedbl" => "\"",
        "quotesingle" => "'",
        "bullet" => "•",
        "fi" => "fi",
        "fl" => "fl",
        "ampersand" => "&",
        "numbersign" => "#",
        "at" => "@",
        "underscore" => "_",
        "twosuperior" => "²",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    if let Some(hex) = name.strip_prefix("uni")
        && hex.len() == 4
        && let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
    {
        return c.to_string();
    }
    if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphabetic()) {
        return name.to_string();
    }
    "\u{FFFD}".into()
}

/// ToUnicode CMap（第 9.10.3 节）：bfchar、bfrange 两种写法。
pub fn parse_to_unicode(data: &[u8]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let mut lexer = Lexer::new(data, 0);
    let mut tokens = Vec::new();
    while let Ok(Some(token)) = lexer.next_token() {
        tokens.push(token);
    }
    let code = |bytes: &[u8]| bytes.iter().fold(0u32, |acc, &b| acc << 8 | u32::from(b));
    let utf16 = |bytes: &[u8]| {
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from(c[0]) << 8 | u16::from(*c.get(1).unwrap_or(&0)))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Token::Keyword(b"beginbfchar") => {
                i += 1;
                while i + 1 < tokens.len() {
                    match (&tokens[i], &tokens[i + 1]) {
                        (Token::Str(src), Token::Str(dst)) => {
                            map.insert(code(src), utf16(dst));
                            i += 2;
                        }
                        _ => break,
                    }
                }
            }
            Token::Keyword(b"beginbfrange") => {
                i += 1;
                while i + 2 < tokens.len() {
                    let (Token::Str(lo), Token::Str(hi)) = (&tokens[i], &tokens[i + 1]) else {
                        break;
                    };
                    let (lo, hi) = (code(lo), code(hi));
                    match &tokens[i + 2] {
                        Token::Str(dst) => {
                            let mut units: Vec<u16> = dst
                                .chunks(2)
                                .map(|c| u16::from(c[0]) << 8 | u16::from(*c.get(1).unwrap_or(&0)))
                                .collect();
                            for c in lo..=hi.min(lo + 65_535) {
                                map.insert(c, String::from_utf16_lossy(&units));
                                if let Some(last) = units.last_mut() {
                                    *last = last.wrapping_add(1);
                                }
                            }
                            i += 3;
                        }
                        Token::ArrayStart => {
                            let mut c = lo;
                            i += 3;
                            while i < tokens.len() {
                                match &tokens[i] {
                                    Token::Str(dst) => {
                                        map.insert(c, utf16(dst));
                                        c += 1;
                                        i += 1;
                                    }
                                    Token::ArrayEnd => {
                                        i += 1;
                                        break;
                                    }
                                    _ => i += 1,
                                }
                            }
                        }
                        _ => break,
                    }
                }
            }
            _ => i += 1,
        }
    }
    map
}
