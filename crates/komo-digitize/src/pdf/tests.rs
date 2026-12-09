//! PDF 读取层的测试：词法、对象、文件扫描（对象流、间接的 Length、增量保存）、过滤器、字体、
//! 内容流的解释。

use std::fmt::Write as _;

use super::content::{Color, Paint, interpret_page};
use super::filter::ascii85_for_test;
use super::font::{Font, glyph_text, parse_to_unicode};
use super::{Dict, Document, Lexer, Object, Token, parse_object};
use crate::geom::{Pt, Segment};
use crate::tests::{PdfBuilder, one_page_pdf};

fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut lexer = Lexer::new(text.as_bytes(), 0);
    let mut out = Vec::new();
    while let Some(token) = lexer.next_token().unwrap() {
        out.push(token);
    }
    out
}

#[test]
fn numbers() {
    assert_eq!(
        tokens("4. .5 -.002 +3 -7 1.25 0.0 1e5 --2"),
        vec![
            Token::Real(4.0),
            Token::Real(0.5),
            Token::Real(-0.002),
            Token::Int(3),
            Token::Int(-7),
            Token::Real(1.25),
            Token::Real(0.0),
            Token::Keyword(b"1e5"),
            Token::Keyword(b"--2"),
        ]
    );
}

#[test]
fn strings_and_names() {
    let t = tokens(
        r"(a (nested) \(x\) \n\101\0603 end\
continued) <48 65 6c6C 6> /A#20B /Font %注释
/Next",
    );
    assert_eq!(
        t[0],
        Token::Str(b"a (nested) (x) \nA03 endcontinued".to_vec())
    );
    assert_eq!(t[1], Token::Str(vec![0x48, 0x65, 0x6c, 0x6c, 0x60]));
    assert_eq!(t[2], Token::Name("A B".into()));
    assert_eq!(t[3], Token::Name("Font".into()));
    assert_eq!(t[4], Token::Name("Next".into()));
    // 字符串里的 CR LF 当一个 LF。
    assert_eq!(tokens("(a\r\nb)")[0], Token::Str(b"a\nb".to_vec()));
}

#[test]
fn objects_and_references() {
    let mut lexer = Lexer::new(
        b"<< /A 1 0 R /B [1 2 0 R 3] /C << /D true /E null >> /F (s) >>",
        0,
    );
    let object = parse_object(&mut lexer, true).unwrap();
    let dict = object.as_dict().unwrap();
    assert_eq!(dict["A"], Object::Ref(1));
    assert_eq!(
        dict["B"],
        Object::Array(vec![Object::Int(1), Object::Ref(2), Object::Int(3)])
    );
    assert_eq!(dict["C"].as_dict().unwrap()["D"], Object::Bool(true));
    // 内容流里不认引用：1 2 0 R 是三个数和一个关键字。
    let mut lexer = Lexer::new(b"[1 2 0 R]", 0);
    assert!(parse_object(&mut lexer, false).is_err());
}

/// 对象流、间接的 Length、增量保存（同一个号出现两次取后面的）。
#[test]
fn file_structure() {
    let mut builder = PdfBuilder::new();
    // 1：对象流，里面有 2（页面树）和 3（一个会被后面覆盖的字典）。
    let inner = "<< /Type /Pages /Kids [6 0 R] /Count 1 /MediaBox [0 0 100 100] >> << /Old true >>";
    let first = inner.find("<< /Old").unwrap();
    let header = format!("2 0 3 {first} ");
    let data = format!("{header}{inner}");
    let objstm = builder.add_stream(
        &format!("/Type /ObjStm /N 2 /First {}", header.len()),
        data.as_bytes(),
        true,
    );
    assert_eq!(objstm, 1);
    builder.reserve(); // 2、3 在对象流里，这里占位
    builder.set(2, b"null");
    builder.reserve();
    builder.set(3, b"null");
    // 4：Length 是间接对象的内容流；5：它的长度。
    let content = b"0 0 m 10 10 l S";
    let mut body = b"<< /Length 5 0 R >>\nstream\n".to_vec();
    body.extend(content);
    body.extend(b"\nendstream");
    let contents = builder.reserve();
    builder.set(contents, &body);
    let length = builder.add(&content.len().to_string());
    assert_eq!((contents, length), (4, 5));
    let page = builder.add("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>");
    assert_eq!(page, 6);
    let catalog = builder.add("<< /Type /Catalog /Pages 2 0 R >>");
    let mut pdf = builder.finish(catalog);
    // 占位的 2、3（null）不能留在文件里（直接定义的优先于对象流里的）：按字节删掉。
    for needle in [
        &b"2 0 obj\nnull\nendobj\n"[..],
        &b"3 0 obj\nnull\nendobj\n"[..],
    ] {
        let at = pdf.windows(needle.len()).position(|w| w == needle).unwrap();
        pdf.drain(at..at + needle.len());
    }
    // 增量保存：在文件末尾重新定义 3。
    pdf.extend(b"3 0 obj\n<< /New true >>\nendobj\n");

    let document = Document::parse(&pdf).unwrap();
    assert_eq!(
        document
            .object(3)
            .and_then(Object::as_dict)
            .and_then(|d| d.get("New")),
        Some(&Object::Bool(true))
    );
    let pages = document.pages().unwrap();
    assert_eq!(pages.len(), 1);
    // 页面继承了 MediaBox。
    assert!(pages[0].dict.contains_key("MediaBox"));
    assert_eq!(document.stream(4).unwrap(), content);
    let page = interpret_page(&document, &pages[0]).unwrap();
    assert_eq!(page.paths.len(), 1);
}

#[test]
fn filters() {
    assert_eq!(
        ascii85_for_test(b"87cURD]i,\"Ebo7~>").unwrap(),
        b"Hello World"
    );
    assert_eq!(ascii85_for_test(b"<~z@:E^~>").unwrap(), b"\0\0\0\0abc");
    // PNG 预测（Up）：两行，第二行每字节加上一行。
    let rows = [0u8, 1, 2, 3, 2, 1, 1, 1];
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &rows).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut builder = PdfBuilder::new();
    let mut body = format!(
        "<< /Length {} /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 3 >> >>\nstream\n",
        compressed.len()
    )
    .into_bytes();
    body.extend(&compressed);
    body.extend(b"\nendstream");
    let stream = builder.reserve();
    builder.set(stream, &body);
    let catalog = builder.add("<< /Type /Catalog /Pages 3 0 R >>");
    builder.add("<< /Type /Pages /Kids [] /Count 0 >>");
    let document = Document::parse(&builder.finish(catalog)).unwrap();
    assert_eq!(document.stream(stream).unwrap(), vec![1, 2, 3, 2, 3, 4]);
}

#[test]
fn fonts() {
    let cmap =
        b"/CIDInit /ProcSet findresource begin 2 beginbfchar <03> <0031> <04> <2212> endbfchar
1 beginbfrange <10> <12> <0041> endbfrange 1 beginbfrange <20> <21> [<0078> <0079>] endbfrange end";
    let map = parse_to_unicode(cmap);
    assert_eq!(map[&3], "1");
    assert_eq!(map[&4], "−");
    assert_eq!((map[&0x10].as_str(), map[&0x12].as_str()), ("A", "C"));
    assert_eq!((map[&0x20].as_str(), map[&0x21].as_str()), ("x", "y"));
    assert_eq!(glyph_text("minus"), "−");
    assert_eq!(glyph_text("uni00B5"), "µ");
    assert_eq!(glyph_text("Q"), "Q");

    // Differences 和字宽。
    let mut builder = PdfBuilder::new();
    let font = builder.add(
        "<< /Type /Font /Subtype /Type1 /FirstChar 40 /LastChar 42 /Widths [500 600 700] /Encoding << /Differences [40 /five /period /minus] >> >>",
    );
    let catalog = builder.add("<< /Type /Catalog /Pages 3 0 R >>");
    builder.add("<< /Type /Pages /Kids [] /Count 0 >>");
    let document = Document::parse(&builder.finish(catalog)).unwrap();
    let dict: Dict = document.object(font).unwrap().as_dict().unwrap().clone();
    let font = Font::load(&document, &dict);
    let codes = font.codes(b"()*");
    let text: String = codes.iter().map(|&c| font.text(c)).collect();
    assert_eq!(text, "5.−");
    for (&code, expected) in codes.iter().zip([0.5, 0.6, 0.7]) {
        assert!((font.width(code) - expected).abs() < 1e-12);
    }
}

#[test]
fn content_stream() {
    // q/Q、cm、颜色、re、贝塞尔（c、v、y）、虚线、Tc、Tz、TJ 的字距。
    let mut c = String::new();
    writeln!(
        c,
        "q 2 0 0 2 10 20 cm 0.5 w 1 0 0 RG [2 1] 0 d 0 0 m 10 0 l S Q"
    )
    .unwrap();
    writeln!(c, "0 0 1 rg 5 5 10 10 re f").unwrap();
    writeln!(
        c,
        "0 0 0 1 K 0 0 m 1 2 3 4 5 6 c 7 8 9 10 v 11 12 13 14 y S"
    )
    .unwrap();
    writeln!(
        c,
        "BT /F1 10 Tf 100 200 Td 1 Tc 50 Tz (12) Tj [(3) -1000 (4)] TJ ET"
    )
    .unwrap();
    let pdf = one_page_pdf(&c, &[]);
    let document = Document::parse(&pdf).unwrap();
    let page = interpret_page(&document, &document.pages().unwrap()[0]).unwrap();
    assert_eq!(page.paths.len(), 3);
    let first = &page.paths[0];
    assert_eq!(first.paint, Paint::Stroke);
    assert_eq!(first.stroke, Color::Rgb([1.0, 0.0, 0.0]));
    assert!((first.line_width - 1.0).abs() < 1e-12 && first.dash == vec![4.0, 2.0]);
    assert_eq!(first.subpaths[0].start, Pt::new(10.0, 20.0));
    assert_eq!(
        first.subpaths[0].segments,
        vec![Segment::Line(Pt::new(30.0, 20.0))]
    );
    let second = &page.paths[1];
    assert_eq!(
        (second.paint, &second.fill),
        (Paint::Fill, &Color::Rgb([0.0, 0.0, 1.0]))
    );
    assert!(second.subpaths[0].closed && second.subpaths[0].segments.len() == 3);
    // Q 之后线宽回到 1、实线。
    let third = &page.paths[2];
    assert!(third.dash.is_empty() && (third.line_width - 1.0).abs() < 1e-12);
    assert_eq!(third.stroke, Color::Cmyk([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(
        third.subpaths[0].segments,
        vec![
            Segment::Cubic(Pt::new(1.0, 2.0), Pt::new(3.0, 4.0), Pt::new(5.0, 6.0)),
            Segment::Cubic(Pt::new(5.0, 6.0), Pt::new(7.0, 8.0), Pt::new(9.0, 10.0)),
            Segment::Cubic(
                Pt::new(11.0, 12.0),
                Pt::new(13.0, 14.0),
                Pt::new(13.0, 14.0)
            ),
        ]
    );
    // 字：每个字前进 (字宽 × 字号 + 字距) × 水平缩放；TJ 的 −1000 往右挪 1 个字号 × 缩放。
    let xs: Vec<f64> = page.glyphs.iter().map(|g| g.origin.x).collect();
    let step = (5.56 + 1.0) * 0.5;
    let expected = [
        100.0,
        100.0 + step,
        100.0 + 2.0 * step,
        100.0 + 3.0 * step + 10.0 * 0.5,
    ];
    for (x, e) in xs.iter().zip(expected) {
        assert!((x - e).abs() < 1e-9, "{xs:?} 应是 {expected:?}");
    }
    assert_eq!(
        page.glyphs
            .iter()
            .map(|g| g.text.as_str())
            .collect::<String>(),
        "1234"
    );
    assert!(
        page.glyphs
            .iter()
            .all(|g| (g.size - 10.0).abs() < 1e-9 && g.up == Pt::new(0.0, 1.0))
    );
}

#[test]
fn rotated_text_direction() {
    let pdf = one_page_pdf("BT /F1 8 Tf 0 1 -1 0 50 60 Tm (AB) Tj ET", &[]);
    let document = Document::parse(&pdf).unwrap();
    let page = interpret_page(&document, &document.pages().unwrap()[0]).unwrap();
    assert_eq!(page.glyphs[0].up, Pt::new(-1.0, 0.0));
    assert!((page.glyphs[1].origin.y - (60.0 + 0.6 * 8.0)).abs() < 1e-9);
}

// ---------------------------------------------------------------------------
// 加密（标准安全处理器，空用户密码）和 LZWDecode
// ---------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// RC4 的公开测试向量。
#[test]
fn rc4_vectors() {
    use super::crypt::rc4;
    assert_eq!(hex(&rc4(b"Key", b"Plaintext")), "bbf316e8d940af0ad3");
    assert_eq!(hex(&rc4(b"Wiki", b"pedia")), "1021bf0420");
    assert_eq!(
        hex(&rc4(b"Secret", b"Attack at dawn")),
        "45a01f645fc35b383552544b9bf5"
    );
}

/// AES-128-CBC：NIST SP 800-38A F.2.2 的前两块；再试 PKCS#5 填充的去掉、不满一块的尾巴、只有 IV。
#[test]
fn aes_cbc_vectors() {
    use super::crypt::aes_cbc;
    let key = unhex("2b7e151628aed2a6abf7158809cf4f3c");
    let data = unhex(concat!(
        "000102030405060708090a0b0c0d0e0f",
        "7649abac8119b246cee98e9b12e9197d",
        "5086cb9b507219ee95db113a917678b2",
    ));
    assert_eq!(
        hex(&aes_cbc(&key, &data)),
        "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51"
    );
    let sealed = aes_encrypt(&key, &[7; 16], b"hello");
    assert_eq!(sealed.len(), 32);
    assert_eq!(aes_cbc(&key, &sealed), b"hello");
    let mut ragged = sealed.clone();
    ragged.extend([1, 2, 3]);
    assert_eq!(aes_cbc(&key, &ragged), b"hello");
    assert!(aes_cbc(&key, &sealed[..16]).is_empty());
}

/// 测试用的 AES-128-CBC 加密：IV 放前面，PKCS#5 填充。
fn aes_encrypt(key: &[u8], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    use aes::Aes128;
    use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let pad = 16 - data.len() % 16;
    let mut plain = data.to_vec();
    plain.extend(std::iter::repeat_n(pad as u8, pad));
    let mut out = iv.to_vec();
    let mut previous = *iv;
    for chunk in plain.as_chunks::<16>().0 {
        let mut block = GenericArray::clone_from_slice(chunk);
        for (b, p) in block.iter_mut().zip(previous) {
            *b ^= p;
        }
        cipher.encrypt_block(&mut block);
        previous.copy_from_slice(&block);
        out.extend(block);
    }
    out
}

/// 一种加密方式：V、R、密钥位数、用 AES 还是 RC4、元数据加不加密。
#[derive(Clone, Copy)]
struct Sealing {
    version: i64,
    revision: i64,
    bits: usize,
    aes: bool,
    encrypt_metadata: bool,
}

/// 加密的一页文件：内容流画一条线（FlateDecode 后再加密）；对象流里有一个带字符串的字典；一个
/// 带字符串的普通字典；一个元数据流。`tamper` 为真时把 U 改坏（就是要密码的文件）。
fn sealed_pdf(sealing: Sealing, tamper: bool) -> Vec<u8> {
    use super::crypt::{file_key, object_key, rc4, user_entry};
    use std::io::Write as _;
    let owner = [0x5a; 32];
    let permissions = -1340;
    let id0 = b"0123456789abcdef";
    let length = sealing.bits / 8;
    let key = file_key(
        &owner,
        permissions,
        id0,
        sealing.revision,
        length,
        sealing.encrypt_metadata,
    );
    let mut user = user_entry(&key, sealing.revision, id0);
    if tamper {
        user[0] ^= 1;
    }
    let seal = |number: u32, data: &[u8]| -> Vec<u8> {
        let object = object_key(&key, number, 0, sealing.aes);
        if sealing.aes {
            aes_encrypt(&object, &[number as u8; 16], data)
        } else {
            rc4(&object, data)
        }
    };
    let mut builder = PdfBuilder::new();
    let stream = |builder: &mut PdfBuilder, dict: &str, data: &[u8], sealed: bool| -> u32 {
        let number = builder.reserve();
        let data = if sealed {
            seal(number, data)
        } else {
            data.to_vec()
        };
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend(&data);
        body.extend(b"\nendstream");
        builder.set(number, &body);
        number
    };
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"0 0 m 10 10 l S").unwrap();
    let contents = stream(
        &mut builder,
        "/Filter /FlateDecode",
        &encoder.finish().unwrap(),
        true,
    );
    // 对象流里的字符串不单独加密，跟着对象流一起解。`note` 先占个号（文件里的占位最后删掉）。
    let objstm = builder.reserve();
    let note = builder.reserve();
    builder.set(note, b"null");
    let header = format!("{note} 0 ");
    let sealed = seal(objstm, format!("{header}<< /Note (inner) >>").as_bytes());
    let mut body = format!(
        "<< /Type /ObjStm /N 1 /First {} /Length {} >>\nstream\n",
        header.len(),
        sealed.len()
    )
    .into_bytes();
    body.extend(&sealed);
    body.extend(b"\nendstream");
    builder.set(objstm, &body);
    let info = builder.reserve();
    builder.set(
        info,
        format!("<< /Title <{}> >>", hex(&seal(info, b"secret"))).as_bytes(),
    );
    let metadata = stream(
        &mut builder,
        "/Type /Metadata /Subtype /XML",
        b"xmp",
        sealing.encrypt_metadata,
    );
    let pages = builder.reserve();
    let page = builder.add(&format!(
        "<< /Type /Page /Parent {pages} 0 R /Contents {contents} 0 R >>"
    ));
    builder.set(
        pages,
        format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 /MediaBox [0 0 100 100] >>")
            .as_bytes(),
    );
    let filters = if sealing.version == 4 {
        format!(
            "/CF << /StdCF << /CFM /{} /AuthEvent /DocOpen /Length 16 >> >> /StmF /StdCF /StrF /StdCF",
            if sealing.aes { "AESV2" } else { "V2" }
        )
    } else {
        String::new()
    };
    let encrypt = builder.add(&format!(
        "<< /Filter /Standard /V {} /R {} /Length {} /O <{}> /U <{}> /P {permissions} {filters} {} >>",
        sealing.version,
        sealing.revision,
        sealing.bits,
        hex(&owner),
        hex(&user),
        if sealing.encrypt_metadata {
            ""
        } else {
            "/EncryptMetadata false"
        }
    ));
    let catalog = builder.add(&format!(
        "<< /Type /Catalog /Pages {pages} 0 R /Metadata {metadata} 0 R >>"
    ));
    let mut pdf = builder.finish_with_trailer(
        catalog,
        &format!(
            "/Info {info} 0 R /Encrypt {encrypt} 0 R /ID [<{}> <{}>] ",
            hex(id0),
            hex(id0)
        ),
    );
    // 对象流里的号不能在文件里另有定义（直接定义的优先）：删掉占位的那个。
    let needle = format!("{note} 0 obj\nnull\nendobj\n");
    let at = pdf
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .unwrap();
    pdf.drain(at..at + needle.len());
    pdf
}

#[test]
fn decrypts_standard_security_handler() {
    let cases = [
        // RC4 40 位（Provia 100F、Astia 100F 的那种）。
        Sealing {
            version: 1,
            revision: 2,
            bits: 40,
            aes: false,
            encrypt_metadata: true,
        },
        // RC4 128 位。
        Sealing {
            version: 2,
            revision: 3,
            bits: 128,
            aes: false,
            encrypt_metadata: true,
        },
        // AES-128（C200 的那种）。
        Sealing {
            version: 4,
            revision: 4,
            bits: 128,
            aes: true,
            encrypt_metadata: true,
        },
        // V4 的 RC4，元数据不加密。
        Sealing {
            version: 4,
            revision: 4,
            bits: 128,
            aes: false,
            encrypt_metadata: false,
        },
    ];
    for sealing in cases {
        let label = format!(
            "V{} R{} AES {}",
            sealing.version, sealing.revision, sealing.aes
        );
        let document = Document::parse(&sealed_pdf(sealing, false)).expect(&label);
        let pages = document.pages().unwrap();
        let page = interpret_page(&document, &pages[0]).unwrap();
        assert_eq!(page.paths.len(), 1, "{label}");
        let find = |key: &str| {
            (1..32)
                .filter_map(|n| document.object(n).and_then(Object::as_dict))
                .find_map(|d| d.get(key).cloned())
        };
        assert_eq!(
            find("Title"),
            Some(Object::Str(b"secret".to_vec())),
            "{label}"
        );
        assert_eq!(
            find("Note"),
            Some(Object::Str(b"inner".to_vec())),
            "{label}"
        );
        let metadata = (1..32)
            .find(|&n| {
                document
                    .object(n)
                    .and_then(Object::as_dict)
                    .and_then(|d| d.get("Type"))
                    .and_then(Object::as_name)
                    == Some("Metadata")
            })
            .unwrap();
        assert_eq!(document.stream(metadata).unwrap(), b"xmp", "{label}");
    }
    // U 对不上：要密码，不能当成没加密往下读。
    let error = Document::parse(&sealed_pdf(cases[2], true))
        .err()
        .expect("U 改坏了应报错");
    assert!(format!("{error:#}").contains("密码"), "{error:#}");
}

/// LZWDecode：ISO 32000-1 第 7.4.4.2 节的例子（EarlyChange 缺省为 1），和不提前加长码长的写法。
#[test]
fn lzw_decode() {
    use super::filter::lzw;
    let example = [0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01];
    assert_eq!(lzw(&example, true).unwrap(), b"-----A---B");
    let seed = b"komo film ";
    let text: Vec<u8> = (0..4000u32)
        .map(|i| seed[i as usize % seed.len()] ^ (i / 700) as u8)
        .collect();
    for early in [true, false] {
        let encoded = if early {
            weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8)
                .encode(&text)
                .unwrap()
        } else {
            weezl::encode::Encoder::new(weezl::BitOrder::Msb, 8)
                .encode(&text)
                .unwrap()
        };
        assert_eq!(lzw(&encoded, early).unwrap(), text, "EarlyChange {early}");
    }
    // 流字典里写 LZWDecode 和 EarlyChange。
    let encoded = weezl::encode::Encoder::new(weezl::BitOrder::Msb, 8)
        .encode(b"0 0 m 10 10 l S")
        .unwrap();
    let mut builder = PdfBuilder::new();
    let contents = builder.reserve();
    let mut body = format!(
        "<< /Length {} /Filter [/LZWDecode] /DecodeParms [<< /EarlyChange 0 >>] >>\nstream\n",
        encoded.len()
    )
    .into_bytes();
    body.extend(&encoded);
    body.extend(b"\nendstream");
    builder.set(contents, &body);
    let pages = builder.reserve();
    let page = builder.add(&format!(
        "<< /Type /Page /Parent {pages} 0 R /Contents {contents} 0 R >>"
    ));
    builder.set(
        pages,
        format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 /MediaBox [0 0 100 100] >>")
            .as_bytes(),
    );
    let catalog = builder.add(&format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let document = Document::parse(&builder.finish(catalog)).unwrap();
    assert_eq!(document.stream(contents).unwrap(), b"0 0 m 10 10 l S");
}
