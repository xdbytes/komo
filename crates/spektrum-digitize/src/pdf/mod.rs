//! 读 PDF：只做数字化要用的部分（ISO 32000-1）。对象和词法（第 7.2、7.3 节）、文件里的间接对象和
//! 对象流（第 7.5 节）、页面树（第 7.7.3 节）；内容流的解释在 `content`，字体在 `font`。
//!
//! 文件结构不靠交叉引用表：顺序扫描 `n g obj … endobj`，再展开对象流。厂商手册多是增量保存的，
//! 同一个对象号出现多次时取文件里靠后的那个（对象流里的只补没出现过的号）。加密的文件（第 7.6 节，
//! 用户密码为空的标准安全处理器）在展开对象流之前解密，见 `crypt`。

pub mod content;
pub mod crypt;
pub mod filter;
pub mod font;

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result, anyhow, bail};

/// PDF 的对象（第 7.3 节）。名字按 UTF-8 存（`#xx` 转义已解开）。
#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    Array(Vec<Object>),
    Dict(Dict),
    /// 间接引用，只记对象号（代号不用）。
    Ref(u32),
}

pub type Dict = BTreeMap<String, Object>;

impl Object {
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Object::Int(v) => Some(v as f64),
            Object::Real(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Object::Int(v) => Some(v),
            Object::Real(v) if v.fract() == 0.0 => Some(v as i64),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            Object::Name(name) => Some(name),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(items) => Some(items),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// 词法（第 7.2 节）
// ---------------------------------------------------------------------------

pub(crate) fn is_white(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

pub(crate) fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_regular(byte: u8) -> bool {
    !is_white(byte) && !is_delimiter(byte)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token<'a> {
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
    /// 关键字和内容流的操作符：true、obj、stream、cm、Tj……
    Keyword(&'a [u8]),
}

pub(crate) struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// 跳过空白和注释。
    pub fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            if is_white(byte) {
                self.pos += 1;
            } else if byte == b'%' {
                while let Some(byte) = self.peek() {
                    if byte == b'\n' || byte == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// 下一个记号；数据结束时是 `None`。
    pub fn next_token(&mut self) -> Result<Option<Token<'a>>> {
        self.skip_space();
        let Some(byte) = self.peek() else {
            return Ok(None);
        };
        let token = match byte {
            b'[' => {
                self.pos += 1;
                Token::ArrayStart
            }
            b']' => {
                self.pos += 1;
                Token::ArrayEnd
            }
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Token::DictStart
            }
            b'>' if self.data.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Token::DictEnd
            }
            b'<' => Token::Str(self.hex_string()?),
            b'(' => Token::Str(self.literal_string()?),
            b'/' => Token::Name(self.name()),
            b'{' | b'}' => {
                // PostScript 计算函数里才有，这里当关键字。
                self.pos += 1;
                Token::Keyword(&self.data[self.pos - 1..self.pos])
            }
            b')' | b'>' => bail!("第 {} 字节：多余的 {:?}", self.pos, byte as char),
            _ => {
                let start = self.pos;
                while self.peek().is_some_and(is_regular) {
                    self.pos += 1;
                }
                let word = &self.data[start..self.pos];
                number(word).unwrap_or(Token::Keyword(word))
            }
        };
        Ok(Some(token))
    }

    fn name(&mut self) -> String {
        self.pos += 1;
        let mut bytes = Vec::new();
        while let Some(byte) = self.peek().filter(|&b| is_regular(b)) {
            self.pos += 1;
            if byte == b'#'
                && let Some(hex) = self.data.get(self.pos..self.pos + 2)
                && let Ok(value) = u8::from_str_radix(std::str::from_utf8(hex).unwrap_or("zz"), 16)
            {
                bytes.push(value);
                self.pos += 2;
                continue;
            }
            bytes.push(byte);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn hex_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1;
        let mut digits = Vec::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| anyhow!("十六进制字符串没有结束"))?;
            self.pos += 1;
            match byte {
                b'>' => break,
                b if is_white(b) => {}
                b if b.is_ascii_hexdigit() => digits.push((b as char).to_digit(16).unwrap() as u8),
                b => bail!("十六进制字符串里有 {:?}", b as char),
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(0);
        }
        Ok(digits
            .chunks(2)
            .map(|pair| pair[0] << 4 | pair[1])
            .collect())
    }

    fn literal_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        loop {
            let byte = self.peek().ok_or_else(|| anyhow!("字符串没有结束"))?;
            self.pos += 1;
            match byte {
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(byte);
                }
                b'\\' => {
                    let escaped = self.peek().ok_or_else(|| anyhow!("字符串没有结束"))?;
                    self.pos += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut value = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(value as u8);
                        }
                        // 反斜杠加换行：续行，什么也不加。
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                // 字符串里的换行一律当 LF（第 7.3.4.2 节）。
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(byte),
            }
        }
        Ok(out)
    }
}

/// 数：整数或实数（第 7.3.3 节）。`4.`、`.5`、`-.002` 都合法。
fn number(word: &[u8]) -> Option<Token<'_>> {
    let text = std::str::from_utf8(word).ok()?;
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    if body.bytes().filter(|&b| b == b'.').count() > 1 || body == "." {
        return None;
    }
    if body.contains('.') {
        let value: f64 = if body.ends_with('.') {
            text.trim_end_matches('.').parse().ok()?
        } else if body.starts_with('.') {
            let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
            sign * format!("0{body}").parse::<f64>().ok()?
        } else {
            text.parse().ok()?
        };
        Some(Token::Real(value))
    } else {
        // 太长的整数（有的文件写得很离谱）当实数。
        match text.parse::<i64>() {
            Ok(value) => Some(Token::Int(value)),
            Err(_) => text.parse::<f64>().ok().map(Token::Real),
        }
    }
}

/// 读一个对象。`refs` 为真时认 `n g R`（文件里的对象），内容流里不认。
pub(crate) fn parse_object(lexer: &mut Lexer<'_>, refs: bool) -> Result<Object> {
    let token = lexer
        .next_token()?
        .ok_or_else(|| anyhow!("数据在对象前结束"))?;
    object_from(token, lexer, refs)
}

pub(crate) fn object_from(token: Token<'_>, lexer: &mut Lexer<'_>, refs: bool) -> Result<Object> {
    Ok(match token {
        Token::Int(value) => {
            if refs && value >= 0 {
                let save = lexer.pos;
                if let Ok(Some(Token::Int(_))) = lexer.next_token()
                    && let Ok(Some(Token::Keyword(b"R"))) = lexer.next_token()
                {
                    return Ok(Object::Ref(value as u32));
                }
                lexer.pos = save;
            }
            Object::Int(value)
        }
        Token::Real(value) => Object::Real(value),
        Token::Name(name) => Object::Name(name),
        Token::Str(bytes) => Object::Str(bytes),
        Token::ArrayStart => {
            let mut items = Vec::new();
            loop {
                match lexer.next_token()? {
                    Some(Token::ArrayEnd) => break,
                    Some(token) => items.push(object_from(token, lexer, refs)?),
                    None => bail!("数组没有结束"),
                }
            }
            Object::Array(items)
        }
        Token::DictStart => {
            let mut dict = Dict::new();
            loop {
                match lexer.next_token()? {
                    Some(Token::DictEnd) => break,
                    Some(Token::Name(key)) => {
                        let token = lexer.next_token()?.ok_or_else(|| anyhow!("字典没有结束"))?;
                        if token == Token::DictEnd {
                            // 键后面缺值：当 null，字典到此结束。
                            dict.insert(key, Object::Null);
                            break;
                        }
                        let value = object_from(token, lexer, refs)?;
                        dict.insert(key, value);
                    }
                    Some(other) => bail!("字典的键应是名字，是 {other:?}"),
                    None => bail!("字典没有结束"),
                }
            }
            Object::Dict(dict)
        }
        Token::Keyword(b"true") => Object::Bool(true),
        Token::Keyword(b"false") => Object::Bool(false),
        Token::Keyword(b"null") => Object::Null,
        Token::Keyword(word) => bail!("对象位置是关键字 {}", String::from_utf8_lossy(word)),
        Token::ArrayEnd | Token::DictEnd => bail!("多余的结束符"),
    })
}

// ---------------------------------------------------------------------------
// 文件（第 7.5 节）
// ---------------------------------------------------------------------------

struct Indirect {
    object: Object,
    /// 流的原始字节（已解密，还没解码）。
    stream: Option<Vec<u8>>,
    /// 代号：解密时算对象的密钥要用（第 7.6.2 节）。对象流里的对象是 0。
    generation: u16,
}

/// 一个 PDF 文件里的全部间接对象。
pub struct Document {
    objects: HashMap<u32, Indirect>,
    catalog: Option<u32>,
}

/// 一页：页面字典（已并入从页面树继承的 Resources、MediaBox）。
pub struct Page {
    pub dict: Dict,
}

impl Document {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut objects = HashMap::new();
        let mut order = Vec::new();
        let mut pending_lengths = Vec::new();
        // 文件尾的字典（`trailer` 后面的，或交叉引用流的）：[位置, 字典]，找加密字典和文件标识用。
        let mut trailers = Vec::new();
        let mut pos = 0;
        while let Some((number, generation, body)) = find_object(data, pos) {
            let mut lexer = Lexer::new(data, body);
            let Ok(object) = parse_object(&mut lexer, true) else {
                pos = body;
                continue;
            };
            let after = lexer.pos;
            let mut stream = None;
            pos = after;
            if let Ok(Some(Token::Keyword(b"stream"))) = lexer.next_token() {
                let mut start = lexer.pos;
                if data.get(start) == Some(&b'\r') {
                    start += 1;
                }
                if data.get(start) == Some(&b'\n') {
                    start += 1;
                }
                let length = object.as_dict().and_then(|d| d.get("Length"));
                let exact = length
                    .and_then(Object::as_i64)
                    .map(|n| start + n.max(0) as usize)
                    .filter(|&end| end <= data.len() && endstream_at(data, end));
                let end = match exact {
                    Some(end) => end,
                    None => {
                        let found = find(data, b"endstream", start)
                            .ok_or_else(|| anyhow!("对象 {number} 的流没有 endstream"))?;
                        if let Some(Object::Ref(length_ref)) = length {
                            pending_lengths.push((number, *length_ref, start, found));
                        }
                        trim_eol(data, start, found)
                    }
                };
                stream = Some(data[start..end].to_vec());
                pos = find(data, b"endstream", end).map_or(end, |p| p + 9);
                if let Some(dict) = object.as_dict()
                    && dict.get("Type").and_then(Object::as_name) == Some("XRef")
                {
                    trailers.push((body, dict.clone()));
                }
            }
            if objects
                .insert(
                    number,
                    Indirect {
                        object,
                        stream,
                        generation,
                    },
                )
                .is_some()
            {
                order.retain(|&n| n != number);
            }
            order.push(number);
        }
        // Length 是间接对象的流：按真长度截。
        for (number, length_ref, start, found) in pending_lengths {
            let length = objects
                .get(&length_ref)
                .and_then(|o| o.object.as_i64())
                .map(|n| n.max(0) as usize);
            if let (Some(length), Some(entry)) = (length, objects.get_mut(&number))
                && start + length <= found
            {
                entry.stream = Some(data[start..start + length].to_vec());
            }
        }
        let mut from = 0;
        while let Some(at) = find(data, b"trailer", from) {
            from = at + 7;
            let mut lexer = Lexer::new(data, from);
            if let Ok(Object::Dict(dict)) = parse_object(&mut lexer, true) {
                trailers.push((at, dict));
            }
        }
        trailers.sort_by_key(|(at, _)| *at);
        let trailers: Vec<Dict> = trailers.into_iter().map(|(_, dict)| dict).collect();
        let mut document = Self {
            objects,
            catalog: None,
        };
        document.decrypt(&trailers)?;
        document.expand_object_streams()?;
        document.catalog = order
            .iter()
            .rev()
            .copied()
            .chain(document.objects.keys().copied())
            .find(|n| {
                document.objects[n]
                    .object
                    .as_dict()
                    .and_then(|d| d.get("Type"))
                    .and_then(Object::as_name)
                    == Some("Catalog")
            });
        if document.catalog.is_none() {
            bail!("找不到文档目录（Type /Catalog）");
        }
        Ok(document)
    }

    /// 加密的文件（文件尾有 `Encrypt`）：把各对象的字符串和流解开（第 7.6 节）。
    fn decrypt(&mut self, trailers: &[Dict]) -> Result<()> {
        let Some(trailer) = trailers.iter().rev().find(|t| t.contains_key("Encrypt")) else {
            return Ok(());
        };
        let (encrypt, encrypt_number) = match &trailer["Encrypt"] {
            Object::Ref(number) => (
                self.object(*number)
                    .and_then(Object::as_dict)
                    .cloned()
                    .ok_or_else(|| anyhow!("加密字典（对象 {number}）找不到"))?,
                Some(*number),
            ),
            Object::Dict(dict) => (dict.clone(), None),
            other => bail!("文件尾的 Encrypt 是 {other:?}"),
        };
        // 文件标识：ID 的第一个字符串（不加密）。
        let id0 = trailers
            .iter()
            .rev()
            .find_map(|t| match self.resolve(t.get("ID")?) {
                Object::Array(items) => match items.first().map(|o| self.resolve(o)) {
                    Some(Object::Str(id)) => Some(id.clone()),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_default();
        let crypt = crypt::Decryptor::new(self, &encrypt, &id0).context("解密")?;
        for (&number, entry) in &mut self.objects {
            if Some(number) == encrypt_number {
                continue;
            }
            let kind = entry
                .object
                .as_dict()
                .and_then(|d| d.get("Type"))
                .and_then(Object::as_name);
            // 交叉引用流不加密（第 7.5.8.4 节）。
            if kind == Some("XRef") {
                continue;
            }
            let stream_method = match entry.object.as_dict() {
                Some(_) if kind == Some("Metadata") && !crypt.encrypt_metadata => {
                    crypt::Method::Identity
                }
                Some(dict) => match crypt_filter_name(dict) {
                    Some(name) => crypt.named(name.as_deref()),
                    None => crypt.streams(),
                },
                None => crypt.streams(),
            };
            let generation = entry.generation;
            let strings = crypt.strings();
            crypt::decrypt_strings(&mut entry.object, &|s| {
                crypt.decrypt(strings, number, generation, s)
            });
            if let Some(raw) = &mut entry.stream {
                *raw = crypt.decrypt(stream_method, number, generation, raw);
            }
        }
        Ok(())
    }

    /// 对象流（第 7.5.7 节）：里面的对象只补没出现过的号。
    fn expand_object_streams(&mut self) -> Result<()> {
        let mut numbers: Vec<u32> = self
            .objects
            .iter()
            .filter(|(_, o)| {
                o.stream.is_some()
                    && o.object
                        .as_dict()
                        .and_then(|d| d.get("Type"))
                        .and_then(Object::as_name)
                        == Some("ObjStm")
            })
            .map(|(&n, _)| n)
            .collect();
        numbers.sort_unstable();
        for number in numbers {
            let data = self
                .stream(number)
                .with_context(|| format!("对象流 {number}"))?;
            let dict = self.objects[&number]
                .object
                .as_dict()
                .expect("上面查过")
                .clone();
            let count = dict.get("N").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
            let first = dict
                .get("First")
                .and_then(Object::as_i64)
                .unwrap_or(0)
                .max(0) as usize;
            let mut header = Lexer::new(&data, 0);
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                match (header.next_token()?, header.next_token()?) {
                    (Some(Token::Int(n)), Some(Token::Int(offset))) => {
                        entries.push((n as u32, offset.max(0) as usize))
                    }
                    _ => bail!("对象流 {number} 的头不对"),
                }
            }
            for (inner, offset) in entries {
                if self.objects.contains_key(&inner) {
                    continue;
                }
                let mut lexer = Lexer::new(&data, first + offset);
                if let Ok(object) = parse_object(&mut lexer, true) {
                    self.objects.insert(
                        inner,
                        Indirect {
                            object,
                            stream: None,
                            generation: 0,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    /// 解开间接引用（多层也行）。没有这个对象时是 `Null`。
    pub fn resolve<'a>(&'a self, object: &'a Object) -> &'a Object {
        let mut current = object;
        for _ in 0..32 {
            match current {
                Object::Ref(number) => match self.objects.get(number) {
                    Some(entry) => current = &entry.object,
                    None => return &Object::Null,
                },
                _ => return current,
            }
        }
        &Object::Null
    }

    pub fn get<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Object> {
        dict.get(key)
            .map(|o| self.resolve(o))
            .filter(|o| **o != Object::Null)
    }

    pub fn object(&self, number: u32) -> Option<&Object> {
        self.objects.get(&number).map(|o| &o.object)
    }

    /// 流对象 `number` 解码后的数据。
    pub fn stream(&self, number: u32) -> Result<Vec<u8>> {
        let dict = self
            .objects
            .get(&number)
            .and_then(|entry| entry.object.as_dict())
            .ok_or_else(|| anyhow!("对象 {number} 的流没有字典"))?;
        self.stream_with(number, dict)
    }

    /// 流对象 `number` 按给定的字典（Filter、DecodeParms）解码：存原样的 JPEG 时去掉 DCTDecode 用。
    pub fn stream_with(&self, number: u32, dict: &Dict) -> Result<Vec<u8>> {
        let entry = self
            .objects
            .get(&number)
            .ok_or_else(|| anyhow!("没有对象 {number}"))?;
        let raw = entry
            .stream
            .as_ref()
            .ok_or_else(|| anyhow!("对象 {number} 不是流"))?;
        filter::decode(self, dict, raw)
    }

    /// 内容流：一个流或流的数组，按顺序接起来（中间加换行）。
    pub fn contents(&self, object: &Object) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let refs: Vec<u32> = match object {
            Object::Ref(number) => match self.object(*number) {
                Some(Object::Array(items)) => items
                    .iter()
                    .filter_map(|o| match o {
                        Object::Ref(n) => Some(*n),
                        _ => None,
                    })
                    .collect(),
                _ => vec![*number],
            },
            Object::Array(items) => items
                .iter()
                .filter_map(|o| match o {
                    Object::Ref(n) => Some(*n),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for number in refs {
            out.extend(self.stream(number)?);
            out.push(b'\n');
        }
        Ok(out)
    }

    /// 按页面树的顺序列出各页（第 7.7.3 节），继承的 Resources、MediaBox、CropBox 并进页面字典。
    pub fn pages(&self) -> Result<Vec<Page>> {
        let catalog = self
            .object(self.catalog.expect("parse 时查过"))
            .and_then(Object::as_dict)
            .ok_or_else(|| anyhow!("文档目录不是字典"))?;
        let root = catalog
            .get("Pages")
            .ok_or_else(|| anyhow!("文档目录没有 Pages"))?;
        let mut pages = Vec::new();
        self.walk_pages(root, &Dict::new(), &mut pages, 0)?;
        Ok(pages)
    }

    fn walk_pages(
        &self,
        node: &Object,
        inherited: &Dict,
        pages: &mut Vec<Page>,
        depth: usize,
    ) -> Result<()> {
        if depth > 64 {
            bail!("页面树太深");
        }
        let dict = self
            .resolve(node)
            .as_dict()
            .ok_or_else(|| anyhow!("页面树的节点不是字典"))?;
        let mut merged = inherited.clone();
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(value) = dict.get(key) {
                merged.insert(key.to_string(), value.clone());
            }
        }
        if self.get(dict, "Type").and_then(Object::as_name) == Some("Pages") {
            if let Some(kids) = self.get(dict, "Kids").and_then(Object::as_array) {
                for kid in kids {
                    self.walk_pages(kid, &merged, pages, depth + 1)?;
                }
            }
        } else {
            let mut page = dict.clone();
            for (key, value) in merged {
                page.entry(key).or_insert(value);
            }
            pages.push(Page { dict: page });
        }
        Ok(())
    }
}

impl crypt::Lookup for Document {
    fn lookup<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Object> {
        self.get(dict, key)
    }
}

/// 流的过滤器里有 `/Crypt` 时（第 7.4.10 节）：它的 `DecodeParms` 里 `Name` 指的加密过滤器
/// （没写是 `Identity`）。没有 `/Crypt` 是 `None`。只看直接写在字典里的。
fn crypt_filter_name(dict: &Dict) -> Option<Option<String>> {
    let filters: Vec<&str> = match dict.get("Filter")? {
        Object::Name(name) => vec![name.as_str()],
        Object::Array(items) => items.iter().filter_map(Object::as_name).collect(),
        _ => return None,
    };
    let index = filters.iter().position(|&f| f == "Crypt")?;
    let params = match dict.get("DecodeParms") {
        Some(Object::Array(items)) => items.get(index).and_then(Object::as_dict),
        Some(Object::Dict(params)) if index == 0 => Some(params),
        _ => None,
    };
    Some(
        params
            .and_then(|p| p.get("Name"))
            .and_then(Object::as_name)
            .map(str::to_string),
    )
}

/// 从 `pos` 起找下一个 `n g obj`，返回对象号、代号和 `obj` 之后的位置。
fn find_object(data: &[u8], mut pos: usize) -> Option<(u32, u16, usize)> {
    while let Some(at) = find(data, b"obj", pos) {
        pos = at + 3;
        if data.get(at + 3).is_some_and(|&b| is_regular(b)) {
            continue;
        }
        // 往回：空白、代号、空白、对象号。
        let mut i = at;
        let skip_white = |i: &mut usize| {
            let start = *i;
            while *i > 0 && is_white(data[*i - 1]) {
                *i -= 1;
            }
            *i < start
        };
        let digits = |i: &mut usize| {
            let end = *i;
            while *i > 0 && data[*i - 1].is_ascii_digit() {
                *i -= 1;
            }
            (*i < end).then(|| {
                std::str::from_utf8(&data[*i..end])
                    .ok()?
                    .parse::<u64>()
                    .ok()
            })?
        };
        if !skip_white(&mut i) {
            continue;
        }
        let Some(generation) = digits(&mut i) else {
            continue;
        };
        if !skip_white(&mut i) {
            continue;
        }
        let Some(number) = digits(&mut i) else {
            continue;
        };
        if i > 0 && is_regular(data[i - 1]) {
            continue;
        }
        if let (Ok(number), Ok(generation)) = (u32::try_from(number), u16::try_from(generation)) {
            return Some((number, generation, at + 3));
        }
    }
    None
}

pub(crate) fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= data.len() {
        return None;
    }
    data[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn endstream_at(data: &[u8], mut pos: usize) -> bool {
    while pos < data.len() && is_white(data[pos]) {
        pos += 1;
    }
    data[pos..].starts_with(b"endstream")
}

/// `endstream` 前面的一个换行不属于数据（第 7.3.8.1 节）。
fn trim_eol(data: &[u8], start: usize, mut end: usize) -> usize {
    if end > start && data[end - 1] == b'\n' {
        end -= 1;
    }
    if end > start && data[end - 1] == b'\r' {
        end -= 1;
    }
    end
}

#[cfg(test)]
mod tests;
