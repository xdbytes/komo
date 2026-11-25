//! 无损 JPEG 解码的测试：两种编码器造码流，解出来和原样本逐位相同。
//!
//! - rawler 的编码器（`rawler::ljpeg92`）：独立的实现，最优霍夫曼表，不写重启标记。
//! - 这里的 [`encode`]：固定的霍夫曼表（类别 0–16 都是 5 位码），能写重启间隔、点变换和
//!   DNG 1.1 以前的 16 位差值。预测照 T.81 H.1.2.1 另写一遍，不用解码器的代码。

use rawler::ljpeg92::LjpegCompressor;

use super::{Decoded, decode};

/// 编码参数。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Encoding {
    pub precision: u32,
    pub predictor: u8,
    pub point_transform: u32,
    /// 每个重启间隔几行；0 是不分间隔。
    pub restart_rows: usize,
    pub old_16bit: bool,
}

impl Encoding {
    pub(crate) fn new(precision: u32, predictor: u8) -> Self {
        Self {
            precision,
            predictor,
            point_transform: 0,
            restart_rows: 0,
            old_16bit: false,
        }
    }
}

/// 高位在前写位，0xFF 后面填 0x00。
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl BitWriter {
    fn put(&mut self, value: u32, bits: u32) {
        if bits == 0 {
            return;
        }
        self.buffer = self.buffer << bits | u64::from(value & ((1u32 << bits) - 1));
        self.count += bits;
        while self.count >= 8 {
            self.count -= 8;
            self.push((self.buffer >> self.count) as u8);
        }
    }

    fn push(&mut self, byte: u8) {
        self.bytes.push(byte);
        if byte == 0xFF {
            self.bytes.push(0x00);
        }
    }

    /// 用 1 补满最后一个字节（T.81 F.1.2.3），交出字节。
    fn finish(&mut self) -> Vec<u8> {
        if self.count > 0 {
            let pad = 8 - self.count;
            self.put((1 << pad) - 1, pad);
        }
        std::mem::take(&mut self.bytes)
    }
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend([0xFF, marker]);
    out.extend(((body.len() + 2) as u16).to_be_bytes());
    out.extend(body);
}

/// 编码一帧：`samples` 是 `width × height` 个像素、每像素 `components` 个，行优先、分量交错。
pub(crate) fn encode(
    samples: &[u16],
    width: usize,
    height: usize,
    components: usize,
    encoding: Encoding,
) -> Vec<u8> {
    let Encoding {
        precision,
        predictor,
        point_transform,
        restart_rows,
        old_16bit,
    } = encoding;
    assert_eq!(samples.len(), width * height * components);
    let mut out = vec![0xFF, 0xD8];
    let mut frame = vec![precision as u8];
    frame.extend((height as u16).to_be_bytes());
    frame.extend((width as u16).to_be_bytes());
    frame.push(components as u8);
    for c in 0..components {
        frame.extend([c as u8 + 1, 0x11, 0]);
    }
    segment(&mut out, 0xC3, &frame);
    let mut table = vec![0x00];
    let mut counts = [0u8; 16];
    counts[4] = 17;
    table.extend(counts);
    table.extend(0..=16u8);
    segment(&mut out, 0xC4, &table);
    if restart_rows > 0 {
        segment(
            &mut out,
            0xDD,
            &((restart_rows * width) as u16).to_be_bytes(),
        );
    }
    let mut scan = vec![components as u8];
    for c in 0..components {
        scan.extend([c as u8 + 1, 0x00]);
    }
    scan.extend([predictor, 0, point_transform as u8]);
    segment(&mut out, 0xDA, &scan);

    let px = |x: usize, y: usize, c: usize| {
        i32::from(samples[(y * width + x) * components + c] >> point_transform)
    };
    let initial = 1i32 << (precision - point_transform - 1);
    let mut bits = BitWriter::default();
    for y in 0..height {
        let starts_interval = match restart_rows {
            0 => y == 0,
            rows => y % rows == 0,
        };
        if starts_interval && y > 0 {
            out.extend(bits.finish());
            out.extend([0xFF, 0xD0 + ((y / restart_rows - 1) % 8) as u8]);
        }
        for x in 0..width {
            for c in 0..components {
                let prediction = if starts_interval {
                    if x == 0 { initial } else { px(x - 1, y, c) }
                } else if x == 0 {
                    px(x, y - 1, c)
                } else {
                    let (a, b, d) = (px(x - 1, y, c), px(x, y - 1, c), px(x - 1, y - 1, c));
                    match predictor {
                        1 => a,
                        2 => b,
                        3 => d,
                        4 => a + b - d,
                        5 => a + ((b - d) >> 1),
                        6 => b + ((a - d) >> 1),
                        _ => (a + b) >> 1,
                    }
                };
                // 差值按模 2^16，取 [−32768, 32767]（H.1.2.2）。
                let mut difference = (px(x, y, c) - prediction).rem_euclid(65_536);
                if difference >= 32_768 {
                    difference -= 65_536;
                }
                let category = match difference {
                    0 => 0,
                    -32_768 => 16,
                    d => 32 - d.unsigned_abs().leading_zeros(),
                };
                bits.put(category, 5);
                match category {
                    0 => {}
                    16 => {
                        if old_16bit {
                            bits.put((difference + 65_535) as u32, 16);
                        }
                    }
                    s if difference > 0 => bits.put(difference as u32, s),
                    s => bits.put((difference + (1 << s) - 1) as u32, s),
                }
            }
        }
    }
    out.extend(bits.finish());
    out.extend([0xFF, 0xD9]);
    out
}

/// 确定的伪随机样本：一半平滑（差值小）、一半跳变（差值大），值在 `precision` 位以内。
pub(crate) fn samples(count: usize, precision: u32, seed: u32) -> Vec<u16> {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let max = (1u32 << precision) - 1;
    let mut value = max / 2;
    (0..count)
        .map(|i| {
            let r = next();
            value = if i % 64 < 32 {
                (value as i64 + (r % 41) as i64 - 20).clamp(0, max as i64) as u32
            } else {
                r & max
            };
            value as u16
        })
        .collect()
}

fn decoded(bytes: &[u8], old_16bit: bool) -> Decoded {
    decode(bytes, old_16bit).unwrap_or_else(|error| panic!("解码失败：{error}"))
}

#[test]
fn decodes_rawler_streams() {
    // rawler 的编码器只在 1 个分量时可靠（它的注释如此），多分量由 `restart_intervals` 等测。
    let (width, height) = (37, 11);
    for precision in [8, 12, 14, 16] {
        for predictor in 1..=7u8 {
            let data = samples(width * height, precision, u32::from(predictor) + precision);
            let bytes =
                LjpegCompressor::new(&data, width, height, 1, precision as u8, predictor, 0, 0)
                    .and_then(|encoder| encoder.encode())
                    .expect("rawler 编码");
            let out = decoded(&bytes, false);
            assert_eq!((out.width, out.height, out.components), (width, height, 1));
            assert!(
                out.samples == data,
                "精度 {precision}、预测器 {predictor}：解出的样本不同"
            );
        }
    }
}

#[test]
fn all_predictors_and_components() {
    let (width, height) = (23, 9);
    for components in 1..=4 {
        for precision in [10, 16] {
            for predictor in 1..=7u8 {
                let data = samples(width * height * components, precision, predictor as u32 * 7);
                let bytes = encode(
                    &data,
                    width,
                    height,
                    components,
                    Encoding::new(precision, predictor),
                );
                let out = decoded(&bytes, false);
                assert_eq!(out.components, components);
                assert!(
                    out.samples == data,
                    "{components} 个分量、精度 {precision}、预测器 {predictor}"
                );
            }
        }
    }
}

#[test]
fn restart_intervals() {
    // 7 行按 1、2、3 行一个间隔（最后一个间隔不满），各预测器；重启标记的序号超过 7 要回绕。
    let (width, height, components) = (19, 7, 3);
    let data = samples(width * height * components, 12, 3);
    for rows in [1, 2, 3, 7, 20] {
        for predictor in 1..=7u8 {
            let encoding = Encoding {
                restart_rows: rows,
                ..Encoding::new(12, predictor)
            };
            let out = decoded(&encode(&data, width, height, components, encoding), false);
            assert!(out.samples == data, "每 {rows} 行重启、预测器 {predictor}");
        }
    }
    let tall = samples(4 * 20, 16, 9);
    let encoding = Encoding {
        restart_rows: 1,
        ..Encoding::new(16, 4)
    };
    assert!(decoded(&encode(&tall, 4, 20, 1, encoding), false).samples == tall);
}

#[test]
fn point_transform() {
    let (width, height, components) = (17, 5, 2);
    let data = samples(width * height * components, 14, 5);
    for predictor in [1, 4, 6] {
        let encoding = Encoding {
            point_transform: 3,
            restart_rows: 2,
            ..Encoding::new(14, predictor)
        };
        let out = decoded(&encode(&data, width, height, components, encoding), false);
        let expected: Vec<u16> = data.iter().map(|v| v >> 3 << 3).collect();
        assert!(out.samples == expected, "预测器 {predictor}");
    }
}

#[test]
fn difference_of_32768() {
    // 16 位：第一个样本预测 32768、值 0；第二个预测 0（左边）、值 32768。两个差值都是 −32768，
    // 类别 16。DNG 1.1 以后不跟位，以前跟 16 位（DNG 规范第 123 页）。
    let data = [0u16, 32_768, 65_535, 0];
    for old in [false, true] {
        let encoding = Encoding {
            old_16bit: old,
            ..Encoding::new(16, 1)
        };
        let bytes = encode(&data, 4, 1, 1, encoding);
        assert_eq!(decoded(&bytes, old).samples, data, "old_16bit = {old}");
    }
}

#[test]
fn rejects_bad_streams() {
    let data = samples(16 * 8, 12, 1);
    let encoding = Encoding {
        restart_rows: 2,
        ..Encoding::new(12, 1)
    };
    let good = encode(&data, 16, 8, 1, encoding);
    let error = |bytes: &[u8]| decode(bytes, false).expect_err("应报错");

    // 截短：数据不够。
    let cut = &good[..good.len() - 40];
    assert!(
        error(cut).contains("不够") || error(cut).contains("重启"),
        "{}",
        error(cut)
    );

    // 去掉一个重启标记。
    let rst = good
        .windows(2)
        .position(|w| w == [0xFF, 0xD0])
        .expect("有 RST0");
    let mut missing = good.clone();
    missing.drain(rst..rst + 2);
    assert!(decode(&missing, false).is_err());

    // 重启间隔不是整行的倍数。
    let mut odd = good.clone();
    let dri = odd
        .windows(2)
        .position(|w| w == [0xFF, 0xDD])
        .expect("有 DRI");
    odd[dri + 4..dri + 6].copy_from_slice(&24u16.to_be_bytes());
    assert!(error(&odd).contains("整行"), "{}", error(&odd));

    // DCT 帧头。
    let mut dct = good.clone();
    let sof = dct
        .windows(2)
        .position(|w| w == [0xFF, 0xC3])
        .expect("有 SOF3");
    dct[sof + 1] = 0xC0;
    assert!(error(&dct).contains("SOF0"), "{}", error(&dct));

    // 采样因子不是 1×1。
    let mut sampling = good.clone();
    sampling[sof + 2 + 2 + 6 + 1] = 0x21;
    assert!(
        error(&sampling).contains("采样因子"),
        "{}",
        error(&sampling)
    );

    assert!(decode(&[0xFF, 0xD8, 0xFF, 0xD9], false).is_err());
    assert!(decode(&[], false).is_err());
}

/// 真 DNG 对照 rawler：目录 `SPEKTRUM_DNG_DIR`（含子目录）里每张压缩方式 7、没有重启间隔的原始图，
/// 两边解出的样本逐位相同；有重启间隔的只查能解开（rawler 解不对）。文件不进仓库，手动跑：
/// `SPEKTRUM_DNG_DIR=… cargo test -p spektrum-raw --release -- --ignored real_files`。
#[test]
#[ignore = "要真 DNG：设 SPEKTRUM_DNG_DIR"]
fn real_files_match_rawler() {
    use rawler::formats::tiff::{GenericTiffReader, reader::TiffReader};
    use rawler::rawsource::RawSource;
    use std::path::{Path, PathBuf};

    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("读目录").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dng"))
            {
                found.push(path);
            }
        }
    }
    let dir = std::env::var("SPEKTRUM_DNG_DIR").expect("设 SPEKTRUM_DNG_DIR");
    let mut files = Vec::new();
    walk(Path::new(&dir), &mut files);
    files.sort();
    let mut compared = 0;
    for path in &files {
        let source = RawSource::new(path).expect("读文件");
        let tiff = GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[]).expect("TIFF");
        let root = tiff.root_ifd();
        let ifd = crate::find_raw_ifd(root).expect("主图");
        let layout = crate::tags::Layout::read(ifd).expect("布局");
        if layout.compression != crate::tags::COMPRESSION_JPEG {
            println!("{}：压缩方式 {}，跳过", path.display(), layout.compression);
            continue;
        }
        let ours = super::decode_ifd(ifd, &source, &layout, crate::tags::old_16bit_ljpeg(root))
            .unwrap_or_else(|error| panic!("{}：{error}", path.display()));
        let first = crate::tags::numbers_of(ifd, crate::tags::TILE_OFFSETS)
            .or_else(|| crate::tags::numbers_of(ifd, crate::tags::STRIP_OFFSETS))
            .expect("有块")[0] as u64;
        let head = source.subview_until_eof(first).expect("块");
        let scan = head
            .windows(2)
            .position(|w| w == [0xFF, 0xDA])
            .expect("有 SOS");
        if head[..scan].windows(2).any(|w| w == [0xFF, 0xDD]) {
            println!("{}：有重启间隔，rawler 解不对，只查能解开", path.display());
            continue;
        }
        let theirs = crate::decompress_rawler(ifd, &source, &layout).expect("rawler 解码");
        assert!(ours == theirs, "{}：和 rawler 解出的不同", path.display());
        println!("{}：{} 个样本和 rawler 相同", path.display(), ours.len());
        compared += 1;
    }
    assert!(compared > 0, "{dir} 里没有可对照的文件");
}
