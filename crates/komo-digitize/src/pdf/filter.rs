//! 流的解码过滤器（第 7.4 节）：FlateDecode、LZWDecode（都含 PNG、TIFF 预测器）、ASCII85Decode、
//! ASCIIHexDecode。厂商手册里多是 FlateDecode，富士的旧手册有 LZWDecode；图片的 DCTDecode 等不解，
//! 报错。`Crypt` 过滤器什么也不做：解密在读文件时已经做了（`crypt`）。

use std::io::Read;

use anyhow::{Result, anyhow, bail};

use super::{Dict, Document, Object};

/// 按流字典里的 Filter、DecodeParms 依次解码。
pub fn decode(document: &Document, dict: &Dict, raw: &[u8]) -> Result<Vec<u8>> {
    let filters: Vec<String> = match document.get(dict, "Filter") {
        None => Vec::new(),
        Some(Object::Name(name)) => vec![name.clone()],
        Some(Object::Array(items)) => items
            .iter()
            .map(|o| document.resolve(o).as_name().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| anyhow!("Filter 数组里有不是名字的"))?,
        Some(other) => bail!("Filter 是 {other:?}"),
    };
    let params: Vec<Option<&Dict>> = match document.get(dict, "DecodeParms") {
        Some(Object::Array(items)) => items
            .iter()
            .map(|o| document.resolve(o).as_dict())
            .collect(),
        Some(Object::Dict(params)) => vec![Some(params)],
        _ => Vec::new(),
    };
    let mut data = raw.to_vec();
    for (index, filter) in filters.iter().enumerate() {
        let params = params.get(index).copied().flatten();
        data = match filter.as_str() {
            "FlateDecode" | "Fl" => predict(document, params, inflate(&data)?)?,
            "LZWDecode" | "LZW" => {
                let early = params
                    .and_then(|p| document.get(p, "EarlyChange"))
                    .and_then(Object::as_i64)
                    .unwrap_or(1);
                predict(document, params, lzw(&data, early != 0)?)?
            }
            "Crypt" => data,
            "ASCII85Decode" | "A85" => ascii85(&data)?,
            "ASCIIHexDecode" | "AHx" => ascii_hex(&data)?,
            other => bail!("不支持的过滤器 {other}"),
        };
    }
    Ok(data)
}

/// zlib 解压。数据后面多出垃圾、或者截短了的，保留已解出的部分（很多文件这样）。
pub fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    match flate2::read::ZlibDecoder::new(data).read_to_end(&mut out) {
        Ok(_) => Ok(out),
        Err(_) if !out.is_empty() => Ok(out),
        Err(error) => Err(anyhow!("FlateDecode 失败：{error}")),
    }
}

/// LZW 解压（第 7.4.4 节）：高位在前，8 位符号，256 清表、257 结束。`early_change` 为真（缺省）时
/// 码长提前一个码加长，和 TIFF 一样。缺结束码、后面多出垃圾的，保留已解出的部分。
pub fn lzw(data: &[u8], early_change: bool) -> Result<Vec<u8>> {
    use weezl::{BitOrder, decode::Decoder};
    let mut decoder = if early_change {
        Decoder::with_tiff_size_switch(BitOrder::Msb, 8)
    } else {
        Decoder::new(BitOrder::Msb, 8)
    };
    let mut out = Vec::new();
    let status = decoder.into_vec(&mut out).decode(data).status;
    match status {
        Ok(_) => Ok(out),
        Err(_) if !out.is_empty() => Ok(out),
        Err(error) => Err(anyhow!("LZWDecode 失败：{error}")),
    }
}

/// 预测器（第 7.4.4.4 节）：2 是 TIFF，10–15 是 PNG（每行前面一个字节标明用哪种）。
fn predict(document: &Document, params: Option<&Dict>, data: Vec<u8>) -> Result<Vec<u8>> {
    let Some(params) = params else {
        return Ok(data);
    };
    let int = |key: &str, default: i64| {
        document
            .get(params, key)
            .and_then(Object::as_i64)
            .unwrap_or(default)
    };
    let predictor = int("Predictor", 1);
    if predictor == 1 {
        return Ok(data);
    }
    let colors = int("Colors", 1).max(1) as usize;
    let bits = int("BitsPerComponent", 8).max(1) as usize;
    let columns = int("Columns", 1).max(1) as usize;
    let bpp = (colors * bits).div_ceil(8);
    let row_len = (colors * bits * columns).div_ceil(8);
    if predictor == 2 {
        if bits != 8 {
            bail!("TIFF 预测器只支持 8 位");
        }
        let mut out = data;
        for row in out.chunks_mut(row_len) {
            for i in bpp..row.len() {
                row[i] = row[i].wrapping_add(row[i - bpp]);
            }
        }
        return Ok(out);
    }
    if predictor < 10 {
        bail!("预测器 {predictor}");
    }
    let mut out = Vec::with_capacity(data.len());
    let mut previous = vec![0u8; row_len];
    for chunk in data.chunks(row_len + 1) {
        if chunk.len() < 2 {
            break;
        }
        let kind = chunk[0];
        let mut row = chunk[1..].to_vec();
        row.resize(row_len, 0);
        for i in 0..row_len {
            let left = if i >= bpp { row[i - bpp] } else { 0 };
            let up = previous[i];
            let up_left = if i >= bpp { previous[i - bpp] } else { 0 };
            row[i] = row[i].wrapping_add(match kind {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, up_left),
                other => bail!("PNG 预测的类型 {other}"),
            });
        }
        out.extend_from_slice(&row);
        previous = row;
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// ASCII85（第 7.4.3 节）：`z` 代表 4 个 0，`~>` 结束。
fn ascii85(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut count = 0;
    let mut bytes = data.iter().copied();
    if data.starts_with(b"<~") {
        bytes.nth(1);
    }
    for byte in bytes {
        match byte {
            b'~' => break,
            b'z' if count == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group[count] = u32::from(byte - b'!');
                count += 1;
                if count == 5 {
                    let value = group.iter().fold(0u64, |acc, &d| acc * 85 + u64::from(d));
                    out.extend((value as u32).to_be_bytes());
                    count = 0;
                }
            }
            b if super::is_white(b) => {}
            other => bail!("ASCII85 里有 {:?}", other as char),
        }
    }
    if count > 0 {
        if count == 1 {
            bail!("ASCII85 的最后一组只有 1 个字符");
        }
        for slot in group.iter_mut().skip(count) {
            *slot = 84;
        }
        let value = group.iter().fold(0u64, |acc, &d| acc * 85 + u64::from(d));
        out.extend(&(value as u32).to_be_bytes()[..count - 1]);
    }
    Ok(out)
}

fn ascii_hex(data: &[u8]) -> Result<Vec<u8>> {
    let mut digits = Vec::new();
    for &byte in data {
        match byte {
            b'>' => break,
            b if super::is_white(b) => {}
            b if b.is_ascii_hexdigit() => digits.push((b as char).to_digit(16).unwrap() as u8),
            other => bail!("ASCIIHex 里有 {:?}", other as char),
        }
    }
    if digits.len() % 2 == 1 {
        digits.push(0);
    }
    Ok(digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect())
}

#[cfg(test)]
pub(crate) fn ascii85_for_test(data: &[u8]) -> Result<Vec<u8>> {
    ascii85(data)
}
