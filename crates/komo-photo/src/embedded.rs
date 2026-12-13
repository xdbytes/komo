//! 从照片文件或内存字节流里取出内嵌的预览图（供照片条缩略图与 Web 端 `< 50 ms` RAW 首屏先显，D-42）。
//!
//! 按文件结构找，不解码主 RAW 像素：
//! - TIFF 结构的文件（DNG、TIFF、CR2、NEF、ARW、PEF、ORF、RW2）遍历 IFD、SubIFD 和 IFD 链，收集 JPEG
//!   预览和不压缩的 8 位 RGB 预览。预览可能有好几 MB（Galaxy S23 的是 2.7 MB），也可能在文件末尾
//!   （理光 GR 的在 30 MB 处）。
//! - 结构里找不到的（CR3 不是 TIFF；ORF、PEF 的预览记在厂商私有标签里），在文件开头的
//!   [`SCAN_BYTES`] 里找完整的 JPEG 段。

use std::collections::HashSet;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use image::{DynamicImage, ImageFormat, RgbImage};

use crate::exif::parse_exif_tiff;

/// 缩略图预览的长边至少要这么大才算够用；都不够时取最大的。
const ENOUGH_SIDE: u32 = 320;
/// 主舞台首屏秒显预览的理想最小长边：优先挑不小于此值中最小的一张（常见 1600–2560 px，约 40–60 ms），
/// 避免直接解码 24–45 MP 全尺寸内嵌 JPEG 耗去 200–500 ms；若都不够此值则退回最大张。
const STAGE_PREVIEW_MIN_SIDE: u32 = 1600;
/// 单个预览的字节数上限。
const MAX_PREVIEW_BYTES: u64 = 64 << 20;
/// 结构里找不到预览时，在文件开头多少字节里扫描 JPEG 段。
const SCAN_BYTES: u64 = 8 << 20;
/// 最多看多少个 IFD、每个 IFD 最多多少项（防止坏文件里的环和超大计数）。
const MAX_IFDS: usize = 64;
const MAX_ENTRIES: usize = 1024;

mod tag {
    pub const JPG_FROM_RAW: u16 = 0x002E;
    pub const NEW_SUBFILE_TYPE: u16 = 254;
    pub const WIDTH: u16 = 256;
    pub const HEIGHT: u16 = 257;
    pub const BITS: u16 = 258;
    pub const COMPRESSION: u16 = 259;
    pub const PHOTOMETRIC: u16 = 262;
    pub const STRIP_OFFSETS: u16 = 273;
    pub const ORIENTATION: u16 = 274;
    pub const SAMPLES: u16 = 277;
    pub const STRIP_BYTES: u16 = 279;
    pub const PLANAR: u16 = 284;
    pub const SUB_IFDS: u16 = 330;
    pub const JPEG_OFFSET: u16 = 513;
    pub const JPEG_BYTES: u16 = 514;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Rgb8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Candidate {
    kind: Kind,
    offset: u64,
    bytes: u64,
    width: u32,
    height: u32,
}

/// 内嵌预览挑选策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewPreference {
    /// 照片条缩略图优先：够用（长边 ≥ 320 px）里最小的，解码最快。
    Thumbnail,
    /// 主舞台首屏秒显优先：优先长边 ≥ 1600 px 中最小的一张（避免误解 24–45 MP 全尺寸内嵌图），
    /// 若均不足 1600 px 则退回最大张（Web 端 `< 50 ms` RAW 秒显，D-42）。
    StagePreview,
    /// 取分辨率最大的内嵌预览。
    Largest,
}

/// 取出文件内嵌预览（缩略图优先），按文件的方向转正。没有可用的预览时返回 `None`。
pub fn embedded_preview(path: &Path) -> Option<DynamicImage> {
    let mut file = File::open(path).ok()?;
    read_preview(&mut file, PreviewPreference::Thumbnail)
}

/// 从内存字节流取出内嵌预览（缩略图优先），按文件方向转正。
pub fn embedded_preview_from_bytes(bytes: &[u8]) -> Option<DynamicImage> {
    read_preview(&mut Cursor::new(bytes), PreviewPreference::Thumbnail)
}

/// 从内存字节流取出适合主舞台首屏秒显的内嵌预览（优先 ≥ 1600 px 中最小张，D-42），按文件方向转正。
pub fn embedded_preview_stage_from_bytes(bytes: &[u8]) -> Option<DynamicImage> {
    read_preview(&mut Cursor::new(bytes), PreviewPreference::StagePreview)
}

/// 从内存字节流取出分辨率最大的内嵌预览，按文件方向转正。
pub fn embedded_preview_largest_from_bytes(bytes: &[u8]) -> Option<DynamicImage> {
    read_preview(&mut Cursor::new(bytes), PreviewPreference::Largest)
}

/// 从任意 `Read + Seek` 取出内嵌预览。
pub fn read_preview<R: Read + Seek>(
    reader: &mut R,
    preference: PreviewPreference,
) -> Option<DynamicImage> {
    if let Some(mut raf) = raf_candidates(reader)
        && let Some(image) = decode_best(reader, &mut raf, 1, preference)
    {
        return Some(image);
    }
    let (mut candidates, orientation) = tiff_candidates(reader).unwrap_or_default();
    if let Some(image) = decode_best(reader, &mut candidates, orientation, preference) {
        return Some(image);
    }
    let mut candidates = scan_candidates(reader).unwrap_or_default();
    decode_best(reader, &mut candidates, orientation, preference)
}

/// 富士 `.RAF` 文件头直达内嵌 JPEG 预览：魔数 `"FUJIFILMCCD-RAW "`，大端 u32 偏移位于 `0x54`、长度位于 `0x58`。
/// 避免扫描前 8 MiB，即使 40 MP 机型的内嵌 JPEG 超过扫描上限也能 O(1) 秒提。
fn raf_candidates<R: Read + Seek>(reader: &mut R) -> Option<Vec<Candidate>> {
    const MAGIC: &[u8; 16] = b"FUJIFILMCCD-RAW ";
    let header = read_at(reader, 0, 92)?;
    if &header[..16] != MAGIC {
        return None;
    }
    let offset = u64::from(u32::from_be_bytes([
        header[84], header[85], header[86], header[87],
    ]));
    let bytes = u64::from(u32::from_be_bytes([
        header[88], header[89], header[90], header[91],
    ]));
    if offset < 92 || !(4..=MAX_PREVIEW_BYTES).contains(&bytes) {
        return None;
    }
    Some(vec![Candidate {
        kind: Kind::Jpeg,
        offset,
        bytes,
        width: 0,
        height: 0,
    }])
}

fn decode_best<R: Read + Seek>(
    reader: &mut R,
    candidates: &mut [Candidate],
    orientation: u16,
    preference: PreviewPreference,
) -> Option<DynamicImage> {
    match preference {
        PreviewPreference::Thumbnail => {
            // 先试够用的里面最小的，再按从大到小试其余的；解不开就换下一个。
            candidates.sort_by_key(|c| {
                let side = c.width.max(c.height);
                if side >= ENOUGH_SIDE {
                    (0, side)
                } else {
                    (1, u32::MAX - side)
                }
            });
        }
        PreviewPreference::StagePreview => {
            candidates.sort_by_key(|c| {
                let side = c.width.max(c.height);
                if side >= STAGE_PREVIEW_MIN_SIDE {
                    (0, side)
                } else {
                    (1, u32::MAX - side)
                }
            });
        }
        PreviewPreference::Largest => {
            candidates.sort_by_key(|c| {
                let area = u64::from(c.width) * u64::from(c.height);
                std::cmp::Reverse(area)
            });
        }
    }
    candidates.iter().find_map(|candidate| {
        let bytes = read_at(reader, candidate.offset, candidate.bytes)?;
        match candidate.kind {
            Kind::Jpeg => {
                let image = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).ok()?;
                // 预览自己带方向时以它为准，否则用文件的。
                let own = jpeg_orientation(&bytes).filter(|&own| own != 1);
                Some(apply_orientation(image, own.unwrap_or(orientation)))
            }
            Kind::Rgb8 => {
                let image = RgbImage::from_raw(candidate.width, candidate.height, bytes)?;
                Some(apply_orientation(image.into(), orientation))
            }
        }
    })
}

fn read_at<R: Read + Seek>(reader: &mut R, offset: u64, bytes: u64) -> Option<Vec<u8>> {
    if bytes == 0 || bytes > MAX_PREVIEW_BYTES {
        return None;
    }
    reader.seek(SeekFrom::Start(offset)).ok()?;
    let mut buffer = Vec::new();
    reader.take(bytes).read_to_end(&mut buffer).ok()?;
    (buffer.len() as u64 == bytes).then_some(buffer)
}

// ---------------------------------------------------------------------------
// TIFF 结构
// ---------------------------------------------------------------------------

struct Entry {
    tag: u16,
    kind: u16,
    count: u64,
    /// 值或值的偏移所在的 4 个字节。
    inline: [u8; 4],
}

struct Tiff<'a, R> {
    reader: &'a mut R,
    big: bool,
}

impl<R: Read + Seek> Tiff<'_, R> {
    fn u16(&self, bytes: &[u8]) -> u16 {
        let bytes = [bytes[0], bytes[1]];
        if self.big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        }
    }

    fn u32(&self, bytes: &[u8]) -> u32 {
        let bytes = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if self.big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    }

    /// 一个 IFD 的各项，以及下一个 IFD 的偏移（0 表示没有）。
    fn ifd(&mut self, offset: u64) -> Option<(Vec<Entry>, u64)> {
        let head = read_at(self.reader, offset, 2)?;
        let count = usize::from(self.u16(&head));
        if count == 0 || count > MAX_ENTRIES {
            return None;
        }
        let body = read_at(self.reader, offset + 2, count as u64 * 12)?;
        let entries = body
            .as_chunks::<12>()
            .0
            .iter()
            .map(|e| Entry {
                tag: self.u16(&e[0..]),
                kind: self.u16(&e[2..]),
                count: u64::from(self.u32(&e[4..])),
                inline: [e[8], e[9], e[10], e[11]],
            })
            .collect();
        let next = read_at(self.reader, offset + 2 + count as u64 * 12, 4)
            .map_or(0, |bytes| u64::from(self.u32(&bytes)));
        Some((entries, next))
    }

    /// SHORT、LONG 或 IFD 类型的一串值。
    fn values(&mut self, entry: &Entry) -> Option<Vec<u64>> {
        let width = match entry.kind {
            3 => 2,
            4 | 13 => 4,
            _ => return None,
        };
        if entry.count == 0 || entry.count > 1 << 16 {
            return None;
        }
        let bytes = entry.count * width;
        let data = if bytes <= 4 {
            entry.inline[..bytes as usize].to_vec()
        } else {
            read_at(self.reader, u64::from(self.u32(&entry.inline)), bytes)?
        };
        Some(
            data.chunks_exact(width as usize)
                .map(|chunk| match width {
                    2 => u64::from(self.u16(chunk)),
                    _ => u64::from(self.u32(chunk)),
                })
                .collect(),
        )
    }
}

/// 遍历 TIFF 结构，返回预览和 IFD 0 的方向。不是 TIFF 结构时返回 `None`。
fn tiff_candidates<R: Read + Seek>(reader: &mut R) -> Option<(Vec<Candidate>, u16)> {
    let head = read_at(reader, 0, 8)?;
    // 除了标准的 42，奥林巴斯写 "RO"/"RS"，松下写 0x55。
    let big = match &head[..4] {
        [b'I', b'I', 42, 0] | [b'I', b'I', b'R', b'O' | b'S'] | [b'I', b'I', 0x55, 0] => false,
        [b'M', b'M', 0, 42] | [b'M', b'M', b'O', b'R'] => true,
        _ => return None,
    };
    let mut tiff = Tiff { reader, big };
    let first = u64::from(tiff.u32(&head[4..]));
    let mut queue = vec![first];
    let mut seen = HashSet::new();
    let mut orientation = 1u16;
    let mut found = Vec::new();

    while let Some(offset) = queue.pop() {
        if offset == 0 || seen.len() >= MAX_IFDS || !seen.insert(offset) {
            continue;
        }
        let Some((entries, next)) = tiff.ifd(offset) else {
            continue;
        };
        queue.push(next);

        let mut values = |wanted: u16| {
            entries
                .iter()
                .find(|entry| entry.tag == wanted)
                .and_then(|entry| tiff.values(entry))
        };
        let first_of = |list: Option<Vec<u64>>| list.and_then(|list| list.first().copied());

        if offset == first
            && let Some(code) = first_of(values(tag::ORIENTATION))
        {
            orientation = code as u16;
        }
        if let Some(children) = values(tag::SUB_IFDS) {
            queue.extend(children);
        }

        let compression = first_of(values(tag::COMPRESSION)).unwrap_or(1);
        let photometric = first_of(values(tag::PHOTOMETRIC));
        // CFA 和 LinearRaw 是原始数据，不是预览。
        let is_raw = matches!(photometric, Some(32803 | 34892));
        let width = first_of(values(tag::WIDTH)).unwrap_or(0) as u32;
        let height = first_of(values(tag::HEIGHT)).unwrap_or(0) as u32;

        let mut jpegs: Vec<(u64, u64)> = Vec::new();
        if let (Some(offset), Some(bytes)) = (
            first_of(values(tag::JPEG_OFFSET)),
            first_of(values(tag::JPEG_BYTES)),
        ) {
            jpegs.push((offset, bytes));
        }
        let strips = values(tag::STRIP_OFFSETS).zip(values(tag::STRIP_BYTES));
        if let Some((offsets, sizes)) = strips
            && !is_raw
            && offsets.len() == sizes.len()
        {
            let contiguous =
                (1..offsets.len()).all(|i| offsets[i] == offsets[i - 1] + sizes[i - 1]);
            let total: u64 = sizes.iter().sum();
            if matches!(compression, 6 | 7) && offsets.len() == 1 {
                jpegs.push((offsets[0], total));
            }
            let rgb8 = compression == 1
                && photometric == Some(2)
                && first_of(values(tag::SAMPLES)) == Some(3)
                && first_of(values(tag::PLANAR)).unwrap_or(1) == 1
                && values(tag::BITS).is_some_and(|bits| bits.iter().all(|&b| b == 8));
            // 普通 TIFF 的主图不是预览，交给调用方按 TIFF 解码。
            let reduced = first_of(values(tag::NEW_SUBFILE_TYPE)).unwrap_or(0) & 1 == 1;
            if rgb8 && reduced && contiguous && total == u64::from(width) * u64::from(height) * 3 {
                found.push(Candidate {
                    kind: Kind::Rgb8,
                    offset: offsets[0],
                    bytes: total,
                    width,
                    height,
                });
            }
        }
        if let Some(entry) = entries
            .iter()
            .find(|entry| entry.tag == tag::JPG_FROM_RAW && entry.count > 4)
        {
            jpegs.push((u64::from(tiff.u32(&entry.inline)), entry.count));
        }
        for (offset, bytes) in jpegs {
            if let Some((width, height)) = jpeg_size_at(tiff.reader, offset, bytes) {
                found.push(Candidate {
                    kind: Kind::Jpeg,
                    offset,
                    bytes,
                    width,
                    height,
                });
            }
        }
    }
    Some((found, orientation))
}

// ---------------------------------------------------------------------------
// 扫描 JPEG 段
// ---------------------------------------------------------------------------

fn scan_candidates<R: Read + Seek>(reader: &mut R) -> Option<Vec<Candidate>> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut head = Vec::new();
    reader.take(SCAN_BYTES).read_to_end(&mut head).ok()?;
    let mut found = Vec::new();
    let mut at = 0;
    while at + 3 < head.len() {
        if head[at..].starts_with(&[0xFF, 0xD8, 0xFF])
            && let Some(jpeg) = parse_jpeg(&head[at..])
        {
            found.push(Candidate {
                kind: Kind::Jpeg,
                offset: at as u64,
                bytes: jpeg.bytes as u64,
                width: jpeg.width,
                height: jpeg.height,
            });
            at += jpeg.bytes;
        } else {
            at += 1;
        }
    }
    Some(found)
}

struct JpegSpan {
    width: u32,
    height: u32,
    bytes: usize,
}

/// 按段走一遍，找到有损 JPEG 的尺寸和结尾。EXIF 段里可能套着另一张小 JPEG，所以不能直接搜 `FF D9`。
fn parse_jpeg(bytes: &[u8]) -> Option<JpegSpan> {
    let mut size = None;
    let mut at = 2;
    loop {
        let marker = *bytes.get(at + 1)?;
        if bytes[at] != 0xFF {
            return None;
        }
        match marker {
            0xFF => {
                at += 1;
                continue;
            }
            0xD9 => {
                let (width, height) = size?;
                return Some(JpegSpan {
                    width,
                    height,
                    bytes: at + 2,
                });
            }
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([
            *bytes.get(at + 2)?,
            *bytes.get(at + 3)?,
        ]));
        if length < 2 {
            return None;
        }
        if let Some(parsed) = frame_size(marker, bytes.get(at + 4..at + 9)?)? {
            size = Some(parsed);
        }
        at += 2 + length;
        if marker == 0xDA {
            // 熵编码数据：跳过补的 0 和重启标记，停在下一个真正的标记上。
            while matches!(
                (bytes.get(at)?, bytes.get(at + 1)?),
                (0..0xFF, _) | (0xFF, 0x00 | 0xD0..=0xD7)
            ) {
                at += 1;
            }
        }
    }
}

/// 只读各段的头，取 JPEG 的尺寸；不是有损 JPEG 时返回 `None`。
fn jpeg_size_at<R: Read + Seek>(reader: &mut R, offset: u64, bytes: u64) -> Option<(u32, u32)> {
    if read_at(reader, offset, 2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    while at + 9 <= bytes {
        let head = read_at(reader, offset + at, 9)?;
        if head[0] != 0xFF {
            return None;
        }
        if head[1] == 0xFF {
            at += 1;
            continue;
        }
        if let Some(size) = frame_size(head[1], &head[4..9])? {
            return Some(size);
        }
        let length = u64::from(u16::from_be_bytes([head[2], head[3]]));
        if length < 2 || head[1] == 0xDA {
            return None;
        }
        at += 2 + length;
    }
    None
}

/// 帧头（SOF）里的尺寸。`None`：解不了的编码（SOF3 是无损 JPEG，即原始数据）；
/// `Some(None)`：不是帧头。
#[allow(clippy::option_option)]
fn frame_size(marker: u8, body: &[u8]) -> Option<Option<(u32, u32)>> {
    match marker {
        0xC0..=0xC2 => {
            let height = u32::from(u16::from_be_bytes([body[1], body[2]]));
            let width = u32::from(u16::from_be_bytes([body[3], body[4]]));
            (width > 0 && height > 0).then_some(Some((width, height)))
        }
        0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => None,
        _ => Some(None),
    }
}

/// 读取 JPEG APP1 Exif 段中的 Orientation 标签（1–8）。
pub fn jpeg_orientation(bytes: &[u8]) -> Option<u16> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2usize;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if matches!(marker, 0xDA | 0xD9) {
            break;
        }
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if length < 2 || at + 2 + length > bytes.len() {
            break;
        }
        let payload = &bytes[at + 4..at + 2 + length];
        if marker == 0xE1 && payload.starts_with(b"Exif\0\0") {
            return Some(parse_exif_tiff(payload).1);
        }
        at += 2 + length;
    }
    None
}

/// 按 TIFF / EXIF 的方向把图转正。
pub fn apply_orientation(image: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => image.fliph(),
        3 => image.rotate180(),
        4 => image.flipv(),
        5 => image.rotate90().fliph(),
        6 => image.rotate90(),
        7 => image.rotate270().fliph(),
        8 => image.rotate270(),
        _ => image,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, RgbImage};

    use super::{PreviewPreference, read_preview};

    fn jpeg(width: u32, height: u32, seed: u32) -> Vec<u8> {
        // 噪声图，压缩后体积大。
        let mut state = seed | 1;
        let image = RgbImage::from_fn(width, height, |_, _| {
            let mut next = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 8) as u8
            };
            image::Rgb([next(), next(), next()])
        });
        let mut out = Cursor::new(Vec::new());
        DynamicImage::from(image)
            .write_to(&mut out, ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    /// 在 SOI 后面插一个 APP1 段，里面套一张完整的小 JPEG。
    fn with_nested_thumbnail(outer: &[u8], inner: &[u8]) -> Vec<u8> {
        let mut out = outer[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend((inner.len() as u16 + 2).to_be_bytes());
        out.extend(inner);
        out.extend(&outer[2..]);
        out
    }

    fn entry(tag: u16, kind: u16, count: u32, value: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        if kind == 3 && count == 1 {
            out.extend((value as u16).to_le_bytes());
            out.extend([0, 0]);
        } else {
            out.extend(value.to_le_bytes());
        }
        out
    }

    fn ifd(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = (entries.len() as u16).to_le_bytes().to_vec();
        out.extend(entries.concat());
        out.extend(0u32.to_le_bytes());
        out
    }

    /// IFD 0 是原始数据，SubIFD 是 JPEG 预览，中间隔着 `gap` 字节。
    fn dng(preview: &[u8], orientation: u32, gap: usize) -> Vec<u8> {
        let root_bytes = 2 + 4 * 12 + 4;
        let sub_at = 8 + root_bytes as u32;
        let sub_bytes = 2 + 5 * 12 + 4;
        let jpeg_at = sub_at + sub_bytes as u32 + gap as u32;
        let mut out = b"II\x2a\x00".to_vec();
        out.extend(8u32.to_le_bytes());
        out.extend(ifd(&[
            entry(259, 3, 1, 7),
            entry(262, 3, 1, 34892),
            entry(274, 3, 1, orientation),
            entry(330, 4, 1, sub_at),
        ]));
        out.extend(ifd(&[
            entry(254, 4, 1, 1),
            entry(259, 3, 1, 7),
            entry(262, 3, 1, 6),
            entry(273, 4, 1, jpeg_at),
            entry(279, 4, 1, preview.len() as u32),
        ]));
        out.resize(out.len() + gap, 0);
        out.extend(preview);
        out
    }

    #[test]
    fn reads_a_preview_larger_than_the_old_scan_limit() {
        let preview = jpeg(2400, 1350, 7);
        assert!(preview.len() > 1536 * 1024, "{} 字节", preview.len());
        let image = read_preview(
            &mut Cursor::new(dng(&preview, 1, 0)),
            PreviewPreference::Thumbnail,
        )
        .unwrap();
        assert_eq!((image.width(), image.height()), (2400, 1350));
    }

    #[test]
    fn reads_fujifilm_raf_embedded_jpeg_preview() {
        let preview = jpeg(640, 480, 19);
        let jpeg_offset = 148u32;
        let mut raf = vec![0u8; jpeg_offset as usize];
        raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        raf[84..88].copy_from_slice(&jpeg_offset.to_be_bytes());
        raf[88..92].copy_from_slice(&(preview.len() as u32).to_be_bytes());
        raf.extend_from_slice(&preview);
        let image = read_preview(&mut Cursor::new(raf), PreviewPreference::StagePreview).unwrap();
        assert_eq!((image.width(), image.height()), (640, 480));
    }

    #[test]
    fn reads_a_preview_at_the_end_of_the_file_and_applies_orientation() {
        let preview = jpeg(640, 480, 3);
        let image = read_preview(
            &mut Cursor::new(dng(&preview, 6, 9 << 20)),
            PreviewPreference::Largest,
        )
        .unwrap();
        assert_eq!((image.width(), image.height()), (480, 640));
    }

    #[test]
    fn scans_files_that_are_not_tiff_and_skips_nested_thumbnails() {
        let outer = with_nested_thumbnail(&jpeg(800, 600, 5), &jpeg(160, 120, 9));
        let mut file = b"not a tiff header".to_vec();
        file.extend(outer);
        file.extend([0x55; 64]);
        let image = read_preview(&mut Cursor::new(file), PreviewPreference::Thumbnail).unwrap();
        assert_eq!((image.width(), image.height()), (800, 600));
    }

    #[test]
    fn stage_preview_prefers_smallest_candidate_above_1600px() {
        let small = jpeg(320, 240, 1);
        let medium = jpeg(1600, 1066, 2);
        let huge = jpeg(2200, 1466, 3);
        let mut file = b"not a tiff header".to_vec();
        file.extend(&small);
        file.extend([0x11; 32]);
        file.extend(&huge);
        file.extend([0x22; 32]);
        file.extend(&medium);
        assert!(
            file.len() < super::SCAN_BYTES as usize,
            "{} 字节",
            file.len()
        );

        let thumb = read_preview(&mut Cursor::new(&file), PreviewPreference::Thumbnail).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (320, 240));

        let stage = read_preview(&mut Cursor::new(&file), PreviewPreference::StagePreview).unwrap();
        assert_eq!((stage.width(), stage.height()), (1600, 1066));

        let largest = read_preview(&mut Cursor::new(&file), PreviewPreference::Largest).unwrap();
        assert_eq!((largest.width(), largest.height()), (2200, 1466));
    }

    #[test]
    fn broken_files_have_no_preview() {
        for bytes in [
            Vec::new(),
            b"II\x2a\x00\xff\xff\xff\xff".to_vec(),
            vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00],
            dng(&[0xFF, 0xD8, 0xFF, 0xDA], 1, 0),
        ] {
            assert!(read_preview(&mut Cursor::new(bytes), PreviewPreference::Thumbnail).is_none());
        }
        // IFD 链指回自己。
        let mut looped = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        looped.extend(ifd(&[entry(259, 3, 1, 7)]));
        let end = looped.len();
        looped[end - 4..].copy_from_slice(&8u32.to_le_bytes());
        assert!(read_preview(&mut Cursor::new(looped), PreviewPreference::Thumbnail).is_none());
    }

    /// 对照真文件：`KOMO_DNG_DIR=… cargo test -p komo-photo -- --ignored real_previews`。
    #[test]
    #[ignore = "要真 DNG：设 KOMO_DNG_DIR"]
    fn real_previews() {
        let dir = std::env::var("KOMO_DNG_DIR").expect("设 KOMO_DNG_DIR");
        for sub in std::fs::read_dir(dir).unwrap() {
            let sub = sub.unwrap().path();
            if !sub.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(sub).unwrap() {
                let path = file.unwrap().path();
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dng"))
                {
                    let start = std::time::Instant::now();
                    let image = super::embedded_preview(&path)
                        .unwrap_or_else(|| panic!("{} 没有缩略图", path.display()));
                    println!(
                        "{}：{}×{}，{:.1} ms",
                        path.file_name().unwrap().display(),
                        image.width(),
                        image.height(),
                        start.elapsed().as_secs_f64() * 1e3
                    );
                }
            }
        }
    }
}
