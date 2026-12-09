//! 无损 JPEG 解码：ITU-T T.81 附录 H 的无损过程（霍夫曼编码），DNG 压缩方式 7 的无损变体
//! （DNG 规范 1.7.1 第 20–21 页）。
//!
//! rawler 0.8.0 的无损 JPEG 解码器不认重启间隔（DRI 段、RSTm 标记），三星等手机写的 DNG 从第一个
//! 重启点起就解坏了，所以压缩方式 7 由这里解，rawler 只管别的压缩方式。
//!
//! 支持的写法：精度 2–16 位；1–4 个分量，采样因子都是 1×1，一次扫描包含全部分量；预测器 1–7；点变换；
//! 重启间隔（必须是整行的倍数）；DNG 1.1 以前的 16 位差值写法（规范第 123 页，兼容问题 2）。
//! 别的（DCT、算术编码、分级、多次扫描、高度写在 DNL 里）报错。

use rawler::formats::tiff::IFD;
use rawler::rawsource::RawSource;
use rayon::prelude::*;

use crate::RawError;
use crate::tags::{self, Layout};

#[cfg(test)]
pub(crate) mod tests;

// ---------------------------------------------------------------------------
// DNG 的条带和瓦片
// ---------------------------------------------------------------------------

/// 条带或瓦片：在原始图里的位置、名义尺寸（瓦片在右边、下边会超出图，超出的部分丢掉）和压缩数据。
struct Block<'a> {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    bytes: &'a [u8],
}

/// 压缩方式 7 的原始图：逐块解无损 JPEG（瓦片并行），样本按顺序铺进块里。规范只要求样本总数对得上
/// （第 21 页）：CFA 图常按两个分量、半宽来编码，好让预测器在同色像素之间做。返回行优先、样本交错的
/// `宽 × 高 × 每像素样本数` 个值。`old_16bit` 是 DNGVersion 早于 1.1.0.0 的文件。
pub(crate) fn decode_ifd(
    ifd: &IFD,
    source: &RawSource,
    layout: &Layout,
    old_16bit: bool,
) -> Result<Vec<u16>, RawError> {
    let (width, height, samples) = (layout.width, layout.height, layout.samples);
    let blocks = blocks(ifd, source, width, height)?;
    let decoded: Vec<Result<Decoded, String>> = blocks
        .par_iter()
        .map(|block| decode(block.bytes, old_16bit))
        .collect();
    let mut out = vec![0u16; width * height * samples];
    for (index, (block, decoded)) in blocks.iter().zip(decoded).enumerate() {
        let decoded = decoded
            .map_err(|error| RawError::Malformed(format!("第 {index} 块无损 JPEG：{error}")))?;
        let row_len = block.width * samples;
        if decoded.samples.len() < row_len * block.height {
            return Err(RawError::Malformed(format!(
                "第 {index} 块无损 JPEG 解出 {} 个样本（{}×{}，{} 个分量），块要 {}",
                decoded.samples.len(),
                decoded.width,
                decoded.height,
                decoded.components,
                row_len * block.height
            )));
        }
        let rows = block.height.min(height - block.y);
        let copy = block.width.min(width - block.x) * samples;
        for (row, line) in decoded.samples.chunks_exact(row_len).take(rows).enumerate() {
            let start = ((block.y + row) * width + block.x) * samples;
            out[start..start + copy].copy_from_slice(&line[..copy]);
        }
    }
    Ok(out)
}

/// 按 TileOffsets（有就是瓦片）或 StripOffsets 列出各块。
fn blocks<'a>(
    ifd: &IFD,
    source: &'a RawSource,
    width: usize,
    height: usize,
) -> Result<Vec<Block<'a>>, RawError> {
    let malformed = |text: String| RawError::Malformed(text);
    let list = |tag: u16, name: &str| {
        tags::numbers_of(ifd, tag)
            .map(|values| values.into_iter().map(|v| v as u64).collect::<Vec<_>>())
            .ok_or_else(|| malformed(format!("压缩的原始图缺少 {name}")))
    };
    let tiled = ifd.entries.contains_key(&tags::TILE_OFFSETS);
    let (offsets, counts) = if tiled {
        (
            list(tags::TILE_OFFSETS, "TileOffsets")?,
            list(tags::TILE_BYTE_COUNTS, "TileByteCounts")?,
        )
    } else {
        (
            list(tags::STRIP_OFFSETS, "StripOffsets")?,
            list(tags::STRIP_BYTE_COUNTS, "StripByteCounts")?,
        )
    };
    // 块的网格：瓦片按 TileWidth × TileLength，条带是整行宽、RowsPerStrip 行（默认整幅）。
    let (block_width, block_height) = if tiled {
        let size = |tag: u16, name: &str| match tags::uint(ifd, tag) {
            Some(value) if value > 0 => Ok(value as usize),
            _ => Err(malformed(format!("瓦片缺少 {name}"))),
        };
        (
            size(tags::TILE_WIDTH, "TileWidth")?,
            size(tags::TILE_LENGTH, "TileLength")?,
        )
    } else {
        let rows = tags::uint(ifd, tags::ROWS_PER_STRIP)
            .map(|rows| rows as usize)
            .filter(|&rows| rows > 0)
            .unwrap_or(height);
        (width, rows.min(height))
    };
    let across = width.div_ceil(block_width);
    let down = height.div_ceil(block_height);
    if offsets.len() != across * down || counts.len() != offsets.len() {
        return Err(malformed(format!(
            "{} 块的位置、{} 个长度，图要 {across}×{down} 块",
            offsets.len(),
            counts.len()
        )));
    }
    let mut blocks = Vec::with_capacity(offsets.len());
    for (index, (&offset, &count)) in offsets.iter().zip(&counts).enumerate() {
        let (column, row) = (index % across, index / across);
        let y = row * block_height;
        let bytes = source.subview(offset, count).map_err(|_| {
            malformed(format!(
                "第 {index} 块超出文件（位置 {offset}，{count} 字节）"
            ))
        })?;
        blocks.push(Block {
            x: column * block_width,
            y,
            width: block_width,
            // 条带的最后一块只到图的底边。
            height: if tiled {
                block_height
            } else {
                block_height.min(height - y)
            },
            bytes,
        });
    }
    Ok(blocks)
}

// ---------------------------------------------------------------------------
// 码流结构（T.81 附录 B）
// ---------------------------------------------------------------------------

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOF3: u8 = 0xC3;
const DHT: u8 = 0xC4;
const DAC: u8 = 0xCC;
const SOS: u8 = 0xDA;
const DRI: u8 = 0xDD;
const RST0: u8 = 0xD0;
const RST7: u8 = 0xD7;

/// 一帧解出来的样本：`width × height` 个像素，每像素 `components` 个样本，行优先、分量交错
/// （按帧头里分量的顺序）。
#[derive(Debug)]
pub(crate) struct Decoded {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub samples: Vec<u16>,
}

/// 帧头（SOF3，T.81 B.2.2）。
struct Frame {
    precision: u32,
    width: usize,
    height: usize,
    /// 各分量的标识符。
    components: Vec<u8>,
}

/// 扫描头（SOS，T.81 B.2.3）。
struct Scan {
    /// 按帧里分量的顺序，各分量用的霍夫曼表号。
    tables: Vec<usize>,
    /// 预测器 1–7（Ss）。
    predictor: u8,
    /// 点变换 Pt（Al）。
    point_transform: u32,
}

/// 按字节读标记和段。
struct Segments<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Segments<'a> {
    /// 读一个标记：0xFF，前面可以有任意多个填充的 0xFF（T.81 B.1.1.2）。
    fn marker(&mut self) -> Result<u8, String> {
        if self.data.get(self.pos) != Some(&0xFF) {
            return Err(format!("第 {} 字节应是标记", self.pos));
        }
        while self.data.get(self.pos) == Some(&0xFF) {
            self.pos += 1;
        }
        let marker = *self.data.get(self.pos).ok_or("码流在标记中间结束")?;
        self.pos += 1;
        Ok(marker)
    }

    /// 读一个段的内容（长度字段之后）。
    fn segment(&mut self) -> Result<&'a [u8], String> {
        let length = match self.data.get(self.pos..self.pos + 2) {
            Some(bytes) => usize::from(u16::from_be_bytes([bytes[0], bytes[1]])),
            None => return Err("码流在段长度中间结束".into()),
        };
        if length < 2 {
            return Err(format!("段长度是 {length}"));
        }
        let body = self
            .data
            .get(self.pos + 2..self.pos + length)
            .ok_or("码流在段中间结束")?;
        self.pos += length;
        Ok(body)
    }
}

/// 解一个无损 JPEG 码流（一帧、一次扫描）。`old_16bit`：差值类别 16 后面跟 16 位（DNG 1.1 以前）。
pub(crate) fn decode(data: &[u8], old_16bit: bool) -> Result<Decoded, String> {
    let mut segments = Segments { data, pos: 0 };
    if segments.marker()? != SOI {
        return Err("不是 JPEG（缺 SOI）".into());
    }
    let mut frame = None;
    let mut tables: [Option<Huffman>; 4] = Default::default();
    let mut restart_interval = 0;
    loop {
        match segments.marker()? {
            SOF3 => {
                if frame.is_some() {
                    return Err("有不止一个帧头".into());
                }
                frame = Some(read_frame(segments.segment()?)?);
            }
            marker @ (0xC0..=0xC2 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) => {
                return Err(format!("不是无损霍夫曼 JPEG（帧头 SOF{}）", marker - 0xC0));
            }
            DAC => return Err("算术编码的 JPEG".into()),
            DHT => read_tables(segments.segment()?, &mut tables)?,
            DRI => {
                let body = segments.segment()?;
                if body.len() != 2 {
                    return Err(format!("DRI 段长 {}", body.len()));
                }
                restart_interval = usize::from(u16::from_be_bytes([body[0], body[1]]));
            }
            SOS => {
                let frame = frame.as_ref().ok_or("扫描头在帧头之前")?;
                let scan = read_scan(segments.segment()?, frame)?;
                let tables = scan
                    .tables
                    .iter()
                    .map(|&id| tables[id].as_ref().ok_or(format!("缺第 {id} 号霍夫曼表")))
                    .collect::<Result<Vec<_>, _>>()?;
                let samples = decode_scan(
                    &data[segments.pos..],
                    frame,
                    &scan,
                    &tables,
                    restart_interval,
                    old_16bit,
                )?;
                return Ok(Decoded {
                    width: frame.width,
                    height: frame.height,
                    components: frame.components.len(),
                    samples,
                });
            }
            EOI => return Err("码流里没有扫描".into()),
            // APPn、COM、DQT、DNL 等：跳过。
            _ => {
                segments.segment()?;
            }
        }
    }
}

fn read_frame(body: &[u8]) -> Result<Frame, String> {
    if body.len() < 6 {
        return Err("帧头太短".into());
    }
    let precision = u32::from(body[0]);
    let height = usize::from(u16::from_be_bytes([body[1], body[2]]));
    let width = usize::from(u16::from_be_bytes([body[3], body[4]]));
    let count = usize::from(body[5]);
    if !(2..=16).contains(&precision) {
        return Err(format!("精度 {precision} 位"));
    }
    if height == 0 {
        return Err("高度写在 DNL 里，不支持".into());
    }
    if width == 0 {
        return Err("宽度是 0".into());
    }
    if !(1..=4).contains(&count) || body.len() != 6 + 3 * count {
        return Err(format!("帧有 {count} 个分量，帧头长 {}", body.len()));
    }
    let mut components = Vec::with_capacity(count);
    for spec in body[6..].as_chunks::<3>().0 {
        if spec[1] != 0x11 {
            return Err(format!(
                "分量 {} 的采样因子是 {}×{}，只支持 1×1",
                spec[0],
                spec[1] >> 4,
                spec[1] & 0x0F
            ));
        }
        if components.contains(&spec[0]) {
            return Err(format!("分量标识符 {} 重复", spec[0]));
        }
        components.push(spec[0]);
    }
    Ok(Frame {
        precision,
        width,
        height,
        components,
    })
}

fn read_scan(body: &[u8], frame: &Frame) -> Result<Scan, String> {
    let count = usize::from(*body.first().ok_or("扫描头是空的")?);
    if body.len() != 4 + 2 * count {
        return Err(format!("扫描头长 {}，有 {count} 个分量", body.len()));
    }
    if count != frame.components.len() {
        return Err(format!(
            "扫描有 {count} 个分量，帧有 {} 个：只支持一次扫描包含全部分量",
            frame.components.len()
        ));
    }
    let mut tables = vec![usize::MAX; count];
    for spec in body[1..1 + 2 * count].as_chunks::<2>().0 {
        let index = frame
            .components
            .iter()
            .position(|&id| id == spec[0])
            .ok_or(format!("扫描里的分量 {} 不在帧里", spec[0]))?;
        if tables[index] != usize::MAX {
            return Err(format!("扫描里分量 {} 重复", spec[0]));
        }
        let table = usize::from(spec[1] >> 4);
        if table > 3 {
            return Err(format!("霍夫曼表号 {table}"));
        }
        tables[index] = table;
    }
    let predictor = body[1 + 2 * count];
    let point_transform = u32::from(body[3 + 2 * count] & 0x0F);
    if !(1..=7).contains(&predictor) {
        return Err(format!("预测器 {predictor}"));
    }
    if point_transform >= frame.precision {
        return Err(format!(
            "点变换 {point_transform} 不小于精度 {}",
            frame.precision
        ));
    }
    Ok(Scan {
        tables,
        predictor,
        point_transform,
    })
}

// ---------------------------------------------------------------------------
// 霍夫曼表（T.81 附录 C、F.2.2.3）
// ---------------------------------------------------------------------------

/// 查表一次看的位数。
const FAST_BITS: u32 = 9;

struct Huffman {
    /// 前 `FAST_BITS` 位直接查：高 8 位是码长（0 表示码更长，走慢路），低 8 位是值。
    fast: Vec<u16>,
    /// 各码长的最大码、最小码、在 `values` 里的起点（F.2.2.3 的 MAXCODE、MINCODE、VALPTR）。
    max_code: [i32; 17],
    min_code: [i32; 17],
    value_index: [usize; 17],
    values: Vec<u8>,
}

fn read_tables(mut body: &[u8], tables: &mut [Option<Huffman>; 4]) -> Result<(), String> {
    // 一个 DHT 段里可以有几张表。
    while !body.is_empty() {
        if body.len() < 17 {
            return Err("霍夫曼表段太短".into());
        }
        let (class, id) = (body[0] >> 4, usize::from(body[0] & 0x0F));
        if class != 0 || id > 3 {
            return Err(format!(
                "霍夫曼表类 {class}、号 {id}（无损只用 0 类、0–3 号）"
            ));
        }
        let counts: [u8; 16] = body[1..17].try_into().expect("16 字节");
        let total: usize = counts.iter().map(|&n| usize::from(n)).sum();
        let values = body.get(17..17 + total).ok_or("霍夫曼表段太短")?;
        tables[id] = Some(Huffman::new(&counts, values)?);
        body = &body[17 + total..];
    }
    Ok(())
}

impl Huffman {
    /// 由各码长的码数（BITS）和值（HUFFVAL）造表：规范码，同长的码连续递增（C.2）。
    fn new(counts: &[u8; 16], values: &[u8]) -> Result<Self, String> {
        let mut fast = vec![0u16; 1 << FAST_BITS];
        let mut max_code = [-1i32; 17];
        let mut min_code = [0i32; 17];
        let mut value_index = [0usize; 17];
        let mut code = 0i32;
        let mut index = 0usize;
        for length in 1..=16u32 {
            let count = usize::from(counts[length as usize - 1]);
            if count > 0 {
                value_index[length as usize] = index;
                min_code[length as usize] = code;
                for _ in 0..count {
                    if code >= 1 << length {
                        return Err(format!("霍夫曼表的 {length} 位码溢出"));
                    }
                    if length <= FAST_BITS {
                        let shift = FAST_BITS - length;
                        let entry = (length as u16) << 8 | u16::from(values[index]);
                        let start = (code as usize) << shift;
                        fast[start..start + (1 << shift)].fill(entry);
                    }
                    code += 1;
                    index += 1;
                }
                max_code[length as usize] = code - 1;
            }
            code <<= 1;
        }
        Ok(Self {
            fast,
            max_code,
            min_code,
            value_index,
            values: values.to_vec(),
        })
    }

    /// 解一个值（F.2.2.3 的 DECODE）。调用前 `bits` 里至少有 16 位。
    fn decode(&self, bits: &mut BitReader<'_>) -> Result<u8, String> {
        let peek = bits.peek16();
        let entry = self.fast[(peek >> (16 - FAST_BITS)) as usize];
        if entry >> 8 != 0 {
            bits.consume(u32::from(entry >> 8));
            return Ok(entry as u8);
        }
        for length in FAST_BITS + 1..=16 {
            let code = (peek >> (16 - length)) as i32;
            if code <= self.max_code[length as usize] {
                bits.consume(length);
                let offset = (code - self.min_code[length as usize]) as usize;
                return Ok(self.values[self.value_index[length as usize] + offset]);
            }
        }
        Err("霍夫曼码无效".into())
    }
}

// ---------------------------------------------------------------------------
// 熵编码数据（T.81 F.2.2.5、B.1.1.5）
// ---------------------------------------------------------------------------

/// 读熵编码数据的位：去掉 0xFF 后面填的 0x00；碰到标记或数据结束时补 0，补了多少记下来，
/// 用来查数据是否不够。
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    /// 高位在前的位缓冲，`count` 位有效。
    buffer: u64,
    count: u32,
    /// 缓冲末尾补的 0 有多少位。
    padding: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buffer: 0,
            count: 0,
            padding: 0,
        }
    }

    /// 补满到 57 位以上：一个霍夫曼码加差值最多 32 位。
    fn fill(&mut self) {
        while self.count <= 56 {
            let byte = match self.data.get(self.pos) {
                Some(&0xFF) if self.data.get(self.pos + 1) == Some(&0x00) => {
                    self.pos += 2;
                    0xFF
                }
                // 标记（多半是 RSTm 或 EOI）或数据结束：不往前走，补 0。
                Some(&0xFF) | None => {
                    self.padding += 8;
                    0
                }
                Some(&byte) => {
                    self.pos += 1;
                    byte
                }
            };
            self.buffer |= u64::from(byte) << (56 - self.count);
            self.count += 8;
        }
    }

    fn peek16(&self) -> u32 {
        (self.buffer >> 48) as u32
    }

    fn consume(&mut self, n: u32) {
        self.buffer <<= n;
        self.count -= n;
    }

    /// 读 `n`（1–16）位。
    fn bits(&mut self, n: u32) -> u32 {
        let value = (self.buffer >> (64 - n)) as u32;
        self.consume(n);
        value
    }

    /// 用到了补的 0：数据不够。
    fn overrun(&self) -> bool {
        self.count < self.padding
    }

    /// 第 `index` 个重启间隔结束：丢掉缓冲里剩下的位（最后一个字节的填充位），跳过 RSTm 标记，
    /// m 按 0–7 循环（B.2.1、F.2.2.5）。
    fn restart(&mut self, index: usize) -> Result<(), String> {
        if self.overrun() {
            return Err("重启间隔里的数据不够".into());
        }
        // 往后找标记，跳过中间的 0xFF 00。
        loop {
            match self.data.get(self.pos..self.pos + 2) {
                Some([0xFF, 0x00]) => self.pos += 2,
                Some([0xFF, 0xFF]) => self.pos += 1,
                Some(&[0xFF, marker]) if (RST0..=RST7).contains(&marker) => {
                    let expected = RST0 + (index % 8) as u8;
                    if marker != expected {
                        return Err(format!(
                            "重启标记是 RST{}，应是 RST{}",
                            marker - RST0,
                            expected - RST0
                        ));
                    }
                    self.pos += 2;
                    break;
                }
                Some(&[0xFF, marker]) => {
                    return Err(format!("该有重启标记的地方是标记 0x{marker:02X}"));
                }
                Some(_) => self.pos += 1,
                None => return Err("缺重启标记".into()),
            }
        }
        self.buffer = 0;
        self.count = 0;
        self.padding = 0;
        Ok(())
    }
}

/// 解一个差值（H.1.2.2、F.2.2.1）：类别 SSSS 之后跟 SSSS 位。类别 16 是 32768，不跟位；
/// DNG 1.1 以前的文件跟 16 位（DNG 规范第 123 页）。
fn decode_difference(
    table: &Huffman,
    bits: &mut BitReader<'_>,
    old_16bit: bool,
) -> Result<i32, String> {
    let category = u32::from(table.decode(bits)?);
    Ok(match category {
        0 => 0,
        16 if !old_16bit => 32768,
        1..=16 => {
            let value = bits.bits(category) as i32;
            if value < 1 << (category - 1) {
                value - (1 << category) + 1
            } else {
                value
            }
        }
        _ => return Err(format!("差值类别 {category}")),
    })
}

/// 解扫描：样本按行优先、分量交错写出，乘回 2^Pt（H.1.2）。
fn decode_scan(
    data: &[u8],
    frame: &Frame,
    scan: &Scan,
    tables: &[&Huffman],
    restart_interval: usize,
    old_16bit: bool,
) -> Result<Vec<u16>, String> {
    let (width, height) = (frame.width, frame.height);
    let components = frame.components.len();
    let row_len = width * components;
    // T.81 要求无损的重启间隔是整行的倍数（H.1.2.1 的预测在每个间隔开头重新起步，按行算）。
    let rows_per_interval = match restart_interval {
        0 => height,
        interval if interval % width == 0 => interval / width,
        interval => {
            return Err(format!(
                "重启间隔 {interval} 不是整行（{width} 个像素）的倍数"
            ));
        }
    };
    let initial = 1i32 << (frame.precision - scan.point_transform - 1);
    let mut out = vec![0u16; row_len * height];
    let mut bits = BitReader::new(data);
    for y in 0..height {
        // 扫描和每个重启间隔的第一行：第一个样本用 2^(P − Pt − 1) 预测，其余用左边的（H.1.2.1）。
        let first_line = y % rows_per_interval == 0;
        if first_line && y > 0 {
            bits.restart(y / rows_per_interval - 1)?;
        }
        let (done, rest) = out.split_at_mut(y * row_len);
        let above = if y > 0 {
            &done[(y - 1) * row_len..]
        } else {
            &[][..]
        };
        let row = &mut rest[..row_len];
        for x in 0..width {
            for (c, table) in tables.iter().enumerate() {
                bits.fill();
                let difference = decode_difference(table, &mut bits, old_16bit)?;
                let i = x * components + c;
                let prediction = if first_line {
                    if x == 0 {
                        initial
                    } else {
                        i32::from(row[i - components])
                    }
                } else if x == 0 {
                    i32::from(above[i])
                } else {
                    let ra = i32::from(row[i - components]);
                    let rb = i32::from(above[i]);
                    let rc = i32::from(above[i - components]);
                    match scan.predictor {
                        1 => ra,
                        2 => rb,
                        3 => rc,
                        4 => ra + rb - rc,
                        5 => ra + ((rb - rc) >> 1),
                        6 => rb + ((ra - rc) >> 1),
                        _ => (ra + rb) >> 1,
                    }
                };
                // 按模 2^16 加（H.1.2.1）。
                row[i] = prediction.wrapping_add(difference) as u16;
            }
        }
    }
    if bits.overrun() {
        return Err("扫描的数据不够".into());
    }
    if scan.point_transform > 0 {
        for value in &mut out {
            *value <<= scan.point_transform;
        }
    }
    Ok(out)
}
