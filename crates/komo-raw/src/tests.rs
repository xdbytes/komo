//! 用 rawler 的 TIFF 写入器合成 DNG 来测：第 5 章的数、第 7 章各个操作的公式、整条解码流程、
//! 色彩标签的读法、不支持的写法。数都是按规范手算的，不依赖别的 DNG 读取程序。

use std::io::Cursor;

use komo_core::input_transform::Illuminant;
use rawler::formats::tiff::{DirectoryWriter, SRational, TiffWriter, Value};
use rawler::rawsource::RawSource;

use super::ljpeg::tests::{Encoding, encode, samples};
use super::opcode::{self, SkipReason, Stage, id};
use super::planes::Planes;
use super::tags::{self, Layout};
use super::{RawError, Unsupported, decode};

// ---------------------------------------------------------------------------
// 合成 DNG
// ---------------------------------------------------------------------------

/// 一张合成的 DNG：一个 IFD，就是主图。
struct Dng {
    width: usize,
    height: usize,
    /// `Some` 是拜耳阵列（CFAPattern 的四个值），`None` 是 LinearRaw。
    cfa: Option<[u8; 4]>,
    /// 原始值，按行存，LinearRaw 每像素三个。不压缩时用。
    data: Vec<u16>,
    tags: Vec<(u16, Value)>,
    storage: Storage,
}

/// 原始图怎么存。
enum Storage {
    /// 不压缩，一个条带，存 `data`。
    Plain,
    /// 压缩方式 7 的条带，每条 `rows` 行。
    Strips { rows: usize, blocks: Vec<Vec<u8>> },
    /// 压缩方式 7 的瓦片。
    Tiles {
        width: usize,
        height: usize,
        blocks: Vec<Vec<u8>>,
    },
}

impl Dng {
    fn bayer(width: usize, height: usize, data: Vec<u16>) -> Self {
        Self {
            width,
            height,
            cfa: Some([0, 1, 1, 2]),
            data,
            tags: Vec::new(),
            storage: Storage::Plain,
        }
    }

    fn linear(width: usize, height: usize, data: Vec<u16>) -> Self {
        Self {
            width,
            height,
            cfa: None,
            data,
            tags: Vec::new(),
            storage: Storage::Plain,
        }
    }

    fn tag(mut self, tag: u16, value: impl Into<Value>) -> Self {
        self.tags.retain(|(t, _)| *t != tag);
        self.tags.push((tag, value.into()));
        self
    }

    fn opcodes(self, list: usize, bytes: Vec<u8>) -> Self {
        self.tag(tags::OPCODE_LIST[list - 1], Value::Undefined(bytes))
    }

    fn build(&self) -> Vec<u8> {
        let mut buffer = Cursor::new(Vec::new());
        let mut tiff = TiffWriter::new(&mut buffer).unwrap();
        let samples = if self.cfa.is_some() { 1u16 } else { 3 };
        let mut ifd = DirectoryWriter::new();
        ifd.add_tag(tags::NEW_SUBFILE_TYPE, 0u32);
        ifd.add_tag(tags::IMAGE_WIDTH, self.width as u32);
        ifd.add_tag(tags::IMAGE_LENGTH, self.height as u32);
        ifd.add_tag(
            tags::BITS_PER_SAMPLE,
            vec![16u16; samples as usize].as_slice(),
        );
        let mut write_blocks = |blocks: &[Vec<u8>]| {
            let offsets: Vec<u32> = blocks
                .iter()
                .map(|block| tiff.write_data(block).unwrap())
                .collect();
            let counts: Vec<u32> = blocks.iter().map(|block| block.len() as u32).collect();
            (offsets, counts)
        };
        match &self.storage {
            Storage::Plain => {
                let offset = tiff.write_data_u16_le(&self.data).unwrap();
                ifd.add_tag(tags::COMPRESSION, 1u16);
                ifd.add_tag(tags::STRIP_OFFSETS, offset);
                ifd.add_tag(tags::ROWS_PER_STRIP, self.height as u32);
                ifd.add_tag(tags::STRIP_BYTE_COUNTS, (self.data.len() * 2) as u32);
            }
            Storage::Strips { rows, blocks } => {
                let (offsets, counts) = write_blocks(blocks);
                ifd.add_tag(tags::COMPRESSION, 7u16);
                ifd.add_tag(tags::STRIP_OFFSETS, offsets.as_slice());
                ifd.add_tag(tags::ROWS_PER_STRIP, *rows as u32);
                ifd.add_tag(tags::STRIP_BYTE_COUNTS, counts.as_slice());
            }
            Storage::Tiles {
                width,
                height,
                blocks,
            } => {
                let (offsets, counts) = write_blocks(blocks);
                ifd.add_tag(tags::COMPRESSION, 7u16);
                ifd.add_tag(tags::TILE_WIDTH, *width as u32);
                ifd.add_tag(tags::TILE_LENGTH, *height as u32);
                ifd.add_tag(tags::TILE_OFFSETS, offsets.as_slice());
                ifd.add_tag(tags::TILE_BYTE_COUNTS, counts.as_slice());
            }
        }
        ifd.add_tag(tags::SAMPLES_PER_PIXEL, samples);
        ifd.add_tag(tags::PLANAR_CONFIGURATION, 1u16);
        ifd.add_tag(tags::DNG_VERSION, [1u8, 4, 0, 0]);
        ifd.add_tag(tags::COLOR_MATRIX[0], srationals(&IDENTITY9));
        match self.cfa {
            Some(pattern) => {
                ifd.add_tag(tags::PHOTOMETRIC, tags::PHOTOMETRIC_CFA as u16);
                ifd.add_tag(tags::CFA_REPEAT_PATTERN_DIM, [2u16, 2]);
                ifd.add_tag(tags::CFA_PATTERN, pattern);
            }
            None => ifd.add_tag(tags::PHOTOMETRIC, tags::PHOTOMETRIC_LINEAR_RAW as u16),
        }
        for (tag, value) in &self.tags {
            ifd.add_value(*tag, value.clone());
        }
        tiff.build(ifd).unwrap();
        buffer.into_inner()
    }

    fn decode(&self) -> Result<super::RawPhoto, RawError> {
        decode(&RawSource::new_from_slice(&self.build()), 16_384)
    }
}

const IDENTITY9: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

fn srationals(values: &[f64]) -> Value {
    Value::SRational(
        values
            .iter()
            .map(|v| SRational::new((v * 10_000.0).round() as i32, 10_000))
            .collect(),
    )
}

/// 拼一个 OpcodeList（大端，第 105 页）：每项是（ID、可选、参数）。
fn opcode_list(items: &[(u32, bool, Vec<u8>)]) -> Vec<u8> {
    opcode_list_versioned(
        &items
            .iter()
            .map(|(id, optional, params)| (*id, 0x0103_0000, *optional, params.clone()))
            .collect::<Vec<_>>(),
    )
}

fn opcode_list_versioned(items: &[(u32, u32, bool, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = (items.len() as u32).to_be_bytes().to_vec();
    for (id, version, optional, params) in items {
        bytes.extend(id.to_be_bytes());
        bytes.extend(version.to_be_bytes());
        bytes.extend(u32::from(*optional).to_be_bytes());
        bytes.extend((params.len() as u32).to_be_bytes());
        bytes.extend(params);
    }
    bytes
}

/// 参数的大端字节。
#[derive(Default)]
struct Params(Vec<u8>);

impl Params {
    fn u32(mut self, value: u32) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }
    fn u16(mut self, value: u16) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }
    fn f32(mut self, value: f32) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }
    fn f64(mut self, value: f64) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }
    /// 区域：上、左、下、右、起始平面、平面数、行距、列距。
    fn area(self, area: [u32; 8]) -> Self {
        area.into_iter().fold(self, Params::u32)
    }
}

/// 一张合成的平面图：值是 f(x, y, 平面)。
fn planes(
    width: usize,
    height: usize,
    count: usize,
    f: impl Fn(usize, usize, usize) -> f32,
) -> Planes {
    let mut image = Planes::new(width, height, count);
    for y in 0..height {
        for x in 0..width {
            for p in 0..count {
                let index = image.index(x, y, p);
                image.data[index] = f(x, y, p);
            }
        }
    }
    image
}

fn run(image: &mut Planes, stage: Stage, items: &[(u32, bool, Vec<u8>)]) -> Vec<opcode::Skipped> {
    let mut skipped = Vec::new();
    let mut trim = [0, 0];
    opcode::apply_list(image, &opcode_list(items), stage, &mut trim, &mut skipped).unwrap();
    skipped
}

fn close(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

/// 从输出的 RGBA 16 位字节里取像素 (x, y)。
fn pixel(photo: &super::RawPhoto, x: usize, y: usize) -> [u16; 3] {
    let at = (y * photo.width as usize + x) * 8;
    [0, 1, 2].map(|k| u16::from_ne_bytes([photo.pixels[at + 2 * k], photo.pixels[at + 2 * k + 1]]))
}

// ---------------------------------------------------------------------------
// 识别 DNG
// ---------------------------------------------------------------------------

#[test]
fn sniffs_dng() {
    let dng = Dng::linear(8, 8, vec![0; 8 * 8 * 3]).build();
    assert!(super::sniff_dng(&mut Cursor::new(&dng)).unwrap());

    // 同样的 TIFF 去掉 DNGVersion 就不是 DNG。
    let mut tiff = Cursor::new(Vec::new());
    let writer = TiffWriter::new(&mut tiff).unwrap();
    let mut ifd = DirectoryWriter::new();
    ifd.add_tag(tags::IMAGE_WIDTH, 1u32);
    writer.build(ifd).unwrap();
    assert!(!super::sniff_dng(&mut Cursor::new(tiff.into_inner())).unwrap());
    assert!(!super::sniff_dng(&mut Cursor::new(b"\x89PNG\r\n\x1a\n....".to_vec())).unwrap());
}

// ---------------------------------------------------------------------------
// 第 5 章
// ---------------------------------------------------------------------------

/// 线性化表（超出表长取最后一项）、2×2 的黑电平图案、ΔH、ΔV、白电平，缩放用最大黑电平
/// （第 99 页）。
#[test]
fn chapter5_linearization() {
    let (width, height) = (6, 4);
    let raw: Vec<u16> = (0..width * height).map(|k| (k * 37 % 50) as u16).collect();
    let table: Vec<u16> = (0..40).map(|k| k * 100).collect();
    let black = [64.0, 66.0, 65.0, 63.0];
    let delta_h = [0.0, 1.0, 2.0, 0.5, 0.0, 0.0];
    let delta_v = [0.0, 0.0, 3.0, 1.0];
    let dng = Dng::bayer(width, height, raw.clone())
        .tag(tags::LINEARIZATION_TABLE, table.as_slice())
        .tag(tags::BLACK_LEVEL_REPEAT_DIM, [2u16, 2])
        .tag(tags::BLACK_LEVEL, black.map(|b| b as u16))
        .tag(tags::BLACK_LEVEL_DELTA_H, srationals(&delta_h))
        .tag(tags::BLACK_LEVEL_DELTA_V, srationals(&delta_v))
        .tag(tags::WHITE_LEVEL, 3500u16)
        .build();
    let source = RawSource::new_from_slice(&dng);
    let tiff = rawler::formats::tiff::GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[])
        .unwrap();
    use rawler::formats::tiff::reader::TiffReader;
    let layout = Layout::read(tiff.root_ifd()).unwrap();
    let stage1 = planes(width, height, 1, |x, y, _| f32::from(raw[y * width + x]));
    let linear = super::linearize::linearize(&stage1, &layout).unwrap();

    // 最大黑电平：图案每一格加上落在这一格的行、列里最大的 ΔV、ΔH。
    let mut max_black = f64::NEG_INFINITY;
    for pr in 0..2 {
        for pc in 0..2 {
            let dv = (pr..height)
                .step_by(2)
                .map(|r| delta_v[r])
                .fold(f64::NEG_INFINITY, f64::max);
            let dh = (pc..width)
                .step_by(2)
                .map(|c| delta_h[c])
                .fold(f64::NEG_INFINITY, f64::max);
            max_black = max_black.max(black[pr * 2 + pc] + dv + dh);
        }
    }
    // 第 0 行第 1 列那一格最大：66 + ΔV（第 0、2 行）最大 3 + ΔH（第 1、3、5 列）最大 1。
    assert_eq!(max_black, 70.0);
    for y in 0..height {
        for x in 0..width {
            let code = usize::from(raw[y * width + x]);
            let value = f64::from(table[code.min(table.len() - 1)]);
            let level = black[(y % 2) * 2 + x % 2] + delta_h[x] + delta_v[y];
            let expected = ((value - level) / (3500.0 - max_black)).min(1.0);
            let actual = f64::from(linear.get(x, y, 0));
            assert!(
                close(actual, expected, 1e-6),
                "({x}, {y}): {actual} vs {expected}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 整条解码
// ---------------------------------------------------------------------------

/// LinearRaw：有效区、默认裁切、白电平，量化成 round(65535 · v)。
#[test]
fn linear_raw_crop_and_scale() {
    let (width, height) = (12, 10);
    let value = |x: usize, y: usize, p: usize| ((x * 300 + y * 20 + p * 7) % 4096) as u16;
    let data: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| (0..3).map(move |p| value(x, y, p))))
        .collect();
    let photo = Dng::linear(width, height, data)
        .tag(tags::WHITE_LEVEL, [4095u16, 4095, 4095])
        .tag(tags::ACTIVE_AREA, [1u16, 2, 10, 12])
        .tag(tags::DEFAULT_CROP_ORIGIN, [1u16, 2])
        .tag(tags::DEFAULT_CROP_SIZE, [8u16, 6])
        .decode()
        .unwrap();
    assert_eq!((photo.width, photo.height), (8, 6));
    for y in 0..6 {
        for x in 0..8 {
            // 输出 (x, y) 是原图 (2 + 1 + x, 1 + 2 + y)。
            let expected = [0, 1, 2].map(|p| {
                let v = f64::from(value(3 + x, 3 + y, p)) / 4095.0;
                (v.min(1.0) * 65_535.0).round() as u16
            });
            assert_eq!(pixel(&photo, x, y), expected, "({x}, {y})");
        }
    }
}

/// 方向 6（顺时针转 90°）：输出的宽高互换，左上角是存储的左下角。
#[test]
fn orientation_rotates() {
    let (width, height) = (8, 8);
    let data: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [x as u16 * 1000, y as u16 * 1000, 0]))
        .collect();
    let photo = Dng::linear(width, height, data)
        .tag(tags::DEFAULT_CROP_SIZE, [8u16, 5])
        .tag(tags::ORIENTATION, 6u16)
        .decode()
        .unwrap();
    assert_eq!((photo.width, photo.height), (5, 8));
    // 方向 6：存储的第 0 行在右边，第 0 列在上边。输出 (x, y) = 存储 (y, h − 1 − x)。
    for y in 0..8 {
        for x in 0..5 {
            let [r, g, _] = pixel(&photo, x, y);
            let (sx, sy) = (y, 4 - x);
            assert_eq!((r, g), (sx as u16 * 1000, sy as u16 * 1000), "({x}, {y})");
        }
    }
}

/// 拜耳阵列：每种颜色的格子值都一样时，去马赛克以后整幅图就是这个颜色（常数场上精确）。
#[test]
fn bayer_constant_field() {
    let (width, height) = (24, 16);
    let rgb = [20_000u16, 40_000, 10_000];
    // 图案 GRBG（CFAPattern 1, 0, 2, 1）。
    let pattern = [[1usize, 0], [2, 1]];
    let data: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).map(move |x| rgb[pattern[y % 2][x % 2]]))
        .collect();
    let mut dng = Dng::bayer(width, height, data);
    dng.cfa = Some([1, 0, 2, 1]);
    let photo = dng.decode().unwrap();
    assert_eq!((photo.width, photo.height), (24, 16));
    for y in 0..16 {
        for x in 0..24 {
            let expected = rgb.map(|v| (f64::from(v) / 65_535.0 * 65_535.0).round() as u16);
            assert_eq!(pixel(&photo, x, y), expected, "({x}, {y})");
        }
    }
}

/// 有效区不从偶数行列开始时，CFA 图案的原点是有效区的左上角（第 20 页）。
#[test]
fn cfa_origin_is_active_area() {
    let (width, height) = (25, 17);
    let rgb = [30_000u16, 50_000, 5_000];
    let pattern = [[0usize, 1], [1, 2]];
    let (top, left) = (1, 1);
    let data: Vec<u16> = (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                if y < top || x < left {
                    0
                } else {
                    rgb[pattern[(y - top) % 2][(x - left) % 2]]
                }
            })
        })
        .collect();
    let photo = Dng::bayer(width, height, data)
        .tag(
            tags::ACTIVE_AREA,
            [top as u16, left as u16, height as u16, width as u16],
        )
        .decode()
        .unwrap();
    assert_eq!((photo.width, photo.height), (24, 16));
    assert_eq!(pixel(&photo, 10, 7), rgb);
}

// ---------------------------------------------------------------------------
// 第 7 章：解析和执行规则
// ---------------------------------------------------------------------------

/// 不认识的可选操作跳过并记下；必需的报不支持；版本比 1.7.1 新的当不认识。
#[test]
fn unknown_opcodes() {
    let mut image = planes(4, 4, 1, |_, _, _| 0.5);
    let skipped = run(&mut image, Stage::Two, &[(99, true, vec![1, 2, 3])]);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].reason, SkipReason::Unsupported);

    let mut skipped = Vec::new();
    let error = opcode::apply_list(
        &mut image,
        &opcode_list(&[(99, false, vec![])]),
        Stage::Two,
        &mut [0, 0],
        &mut skipped,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        RawError::Unsupported(Unsupported::RequiredOpcode { list: 2, id: 99 })
    ));

    // 版本 1.8 的 ScalePerRow：可选就跳过，不执行。
    let scale = Params::default()
        .area([0, 0, 4, 4, 0, 1, 1, 1])
        .u32(4)
        .f32(2.0)
        .f32(2.0)
        .f32(2.0)
        .f32(2.0)
        .0;
    opcode::apply_list(
        &mut image,
        &opcode_list_versioned(&[(id::SCALE_PER_ROW, 0x0108_0000, true, scale)]),
        Stage::Two,
        &mut [0, 0],
        &mut skipped,
    )
    .unwrap();
    assert_eq!(image.get(1, 1, 0), 0.5);
}

/// 可选的 WarpRectilinear2 后面紧跟的 WarpRectilinear 跳过；隔了一个的不跳（第 121–122 页）。
#[test]
fn warp_skip_rule() {
    let identity2 = warp2_params(&[1.0], [0.0, 0.0], [0.0, 1.0], false);
    let identity1 = warp1_params(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let gain = Params::default()
        .area([0, 0, 0, 0, 0, 1, 1, 1])
        .u32(1)
        .u32(1)
        .f64(1.0)
        .f64(1.0)
        .f64(0.0)
        .f64(0.0)
        .u32(1)
        .f32(1.0)
        .0;
    let mut image = planes(8, 8, 3, |x, _, _| x as f32 / 8.0);
    let skipped = run(
        &mut image,
        Stage::Three,
        &[
            (id::WARP_RECTILINEAR_2, true, identity2.clone()),
            (id::WARP_RECTILINEAR, false, identity1.clone()),
            (id::GAIN_MAP, false, gain),
            (id::WARP_RECTILINEAR, false, identity1.clone()),
        ],
    );
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].id, id::WARP_RECTILINEAR);
    assert_eq!(skipped[0].reason, SkipReason::FollowsWarpRectilinear2);

    // 不是可选的 WarpRectilinear2 后面的照常执行。
    let mut image = planes(8, 8, 3, |x, _, _| x as f32 / 8.0);
    let skipped = run(
        &mut image,
        Stage::Three,
        &[
            (id::WARP_RECTILINEAR_2, false, identity2),
            (
                id::WARP_FISHEYE,
                false,
                fisheye_params(&[1.0, 0.0, 0.0, 0.0]),
            ),
        ],
    );
    assert!(skipped.is_empty());
}

// ---------------------------------------------------------------------------
// 第 7 章：逐像素的操作
// ---------------------------------------------------------------------------

/// GainMap：像素中心的相对坐标、双线性插值、图外取边上的值；行距、列距 2 只动一种颜色的格子
/// （安卓手机的 DNG 就这样每种颜色一张增益图）。
#[test]
fn gain_map() {
    let (width, height) = (8, 6);
    // 2 × 3 个点：纵向原点 0.25、间隔 0.5；横向原点 0、间隔 0.5。
    let gains = [[1.0f32, 2.0, 3.0], [2.0, 4.0, 8.0]];
    let mut params = Params::default()
        .area([1, 0, height as u32, width as u32, 0, 1, 2, 2])
        .u32(2)
        .u32(3)
        .f64(0.5)
        .f64(0.5)
        .f64(0.25)
        .f64(0.0)
        .u32(1);
    for row in gains {
        for gain in row {
            params = params.f32(gain);
        }
    }
    let mut image = planes(width, height, 1, |_, _, _| 0.1);
    run(&mut image, Stage::Two, &[(id::GAIN_MAP, false, params.0)]);
    for y in 0..height {
        for x in 0..width {
            let value = f64::from(image.get(x, y, 0));
            if y % 2 == 0 || x % 2 == 1 {
                assert_eq!(value, f64::from(0.1f32), "({x}, {y}) 不该动");
                continue;
            }
            let (rv, rh) = ((y as f64 + 0.5) / 6.0, (x as f64 + 0.5) / 8.0);
            let iv = ((rv - 0.25) / 0.5).clamp(0.0, 1.0);
            let ih = (rh / 0.5).clamp(0.0, 2.0);
            let (h1, fh) = ((ih.floor() as usize).min(1), ih - (ih.floor()).min(1.0));
            let at = |v: usize, h: usize| f64::from(gains[v][h]);
            let top = at(0, h1) * (1.0 - fh) + at(0, h1 + 1) * fh;
            let bottom = at(1, h1) * (1.0 - fh) + at(1, h1 + 1) * fh;
            let gain = top * (1.0 - iv) + bottom * iv;
            let expected = (f64::from(0.1f32) * gain).min(1.0);
            assert!(
                close(value, expected, 1e-6),
                "({x}, {y}): {value} vs {expected}"
            );
        }
    }
}

/// MapPolynomial：第 2 阶段按 0–1，第 1 阶段按原始整数（照 SDK），都裁到逻辑范围。
#[test]
fn map_polynomial() {
    let params = Params::default()
        .area([0, 0, 0, 0, 0, 1, 1, 1])
        .u32(2)
        .f64(0.01)
        .f64(0.5)
        .f64(1.0)
        .0;
    let mut image = planes(4, 1, 1, |x, _, _| [0.0, 0.2, 0.6, 1.0][x]);
    run(
        &mut image,
        Stage::Two,
        &[(id::MAP_POLYNOMIAL, false, params.clone())],
    );
    for (x, input) in [0.0f64, 0.2, 0.6, 1.0].into_iter().enumerate() {
        let x32 = f64::from(input as f32);
        let expected = (0.01 + 0.5 * x32 + x32 * x32).min(1.0);
        assert!(close(f64::from(image.get(x, 0, 0)), expected, 1e-6));
    }
    let mut image = planes(3, 1, 1, |x, _, _| [10.0, 100.0, 300.0][x]);
    run(
        &mut image,
        Stage::One,
        &[(id::MAP_POLYNOMIAL, false, params)],
    );
    // 10 → 0.01 + 5 + 100 = 105.01 → 105；100 → 10050.01 → 10050；300 → 90150 → 裁到 65535。
    assert_eq!(
        [0, 1, 2].map(|x| image.get(x, 0, 0)),
        [105.0, 10_050.0, 65_535.0]
    );
}

/// MapTable：第 1 阶段直接查，第 2 阶段先换成 16 位码值；超出表长取最后一项。
#[test]
fn map_table() {
    let mut params = Params::default().area([0, 0, 0, 0, 0, 1, 1, 1]).u32(4);
    for entry in [0u16, 1000, 2000, 60_000] {
        params = params.u16(entry);
    }
    let mut image = planes(5, 1, 1, |x, _, _| x as f32);
    run(
        &mut image,
        Stage::One,
        &[(id::MAP_TABLE, false, params.0.clone())],
    );
    assert_eq!(
        [0, 1, 2, 3, 4].map(|x| image.get(x, 0, 0)),
        [0.0, 1000.0, 2000.0, 60_000.0, 60_000.0]
    );
    let mut image = planes(2, 1, 1, |x, _, _| x as f32 * 2.0 / 65_535.0);
    run(&mut image, Stage::Two, &[(id::MAP_TABLE, false, params.0)]);
    assert_eq!(image.get(1, 0, 0), 2000.0 / 65_535.0);
}

/// DeltaPerRow、ScalePerColumn：第 k 个值给区域里第 k 个受影响的行（列）；第 1 阶段的 Δ 按原始整数。
#[test]
fn per_row_and_column() {
    let delta = Params::default()
        .area([1, 0, 5, 4, 0, 1, 2, 1])
        .u32(2)
        .f32(0.25)
        .f32(-0.5)
        .0;
    let mut image = planes(4, 5, 1, |_, _, _| 0.5);
    run(
        &mut image,
        Stage::Two,
        &[(id::DELTA_PER_ROW, false, delta.clone())],
    );
    let column: Vec<f32> = (0..5).map(|y| image.get(2, y, 0)).collect();
    assert_eq!(column, [0.5, 0.75, 0.5, 0.0, 0.5]);

    let mut image = planes(4, 5, 1, |_, _, _| 1000.0);
    run(&mut image, Stage::One, &[(id::DELTA_PER_ROW, false, delta)]);
    // Δ 按原始整数单位：1000 − 0.5 = 999.5，第 1 阶段取整（远离 0）回到 1000。
    assert_eq!(image.get(0, 3, 0), 1000.0);

    let scale = Params::default()
        .area([0, 1, 5, 4, 0, 1, 1, 1])
        .u32(3)
        .f32(2.0)
        .f32(0.5)
        .f32(10.0)
        .0;
    let mut image = planes(4, 5, 1, |_, _, _| 0.3);
    run(
        &mut image,
        Stage::Two,
        &[(id::SCALE_PER_COLUMN, false, scale)],
    );
    let row: Vec<f32> = (0..4).map(|x| image.get(x, 2, 0)).collect();
    assert_eq!(row, [0.3, 0.6, 0.15, 1.0]);
}

/// Count 比受影响的行少：文件写错了。
#[test]
fn per_row_count_must_cover_area() {
    let delta = Params::default()
        .area([0, 0, 4, 4, 0, 1, 1, 1])
        .u32(2)
        .f32(0.1)
        .f32(0.1)
        .0;
    let mut image = planes(4, 4, 1, |_, _, _| 0.5);
    let result = opcode::apply_list(
        &mut image,
        &opcode_list(&[(id::DELTA_PER_ROW, false, delta)]),
        Stage::Two,
        &mut [0, 0],
        &mut Vec::new(),
    );
    assert!(matches!(result, Err(RawError::Malformed(_))));
}

/// FixVignetteRadial：中心增益 1，最远的角是 1 + Σk。
#[test]
fn vignette() {
    let k = [0.1, 0.05, 0.0, 0.0, 0.01];
    let mut params = Params::default();
    for value in k {
        params = params.f64(value);
    }
    let params = params.f64(0.5).f64(0.5).0;
    let mut image = planes(9, 7, 3, |_, _, _| 0.4);
    run(
        &mut image,
        Stage::Three,
        &[(id::FIX_VIGNETTE_RADIAL, false, params)],
    );
    assert!(close(
        f64::from(image.get(4, 3, 1)),
        f64::from(0.4f32),
        1e-7
    ));
    let corner = f64::from(0.4f32) * (1.0 + k.iter().sum::<f64>());
    assert!(close(f64::from(image.get(0, 0, 0)), corner, 1e-6));
    assert!(close(f64::from(image.get(8, 6, 2)), corner, 1e-6));
}

/// 坏点：列出的点和矩形换成同色好邻居的平均；等于常数的像素也是坏点。
#[test]
fn bad_pixels() {
    // RGGB（相位 0），每种颜色一个常数，坏点处写个怪值。
    let rgb = [100.0f32, 200.0, 300.0];
    let color = |x: usize, y: usize| match (y % 2, x % 2) {
        (0, 0) => 0,
        (1, 1) => 2,
        _ => 1,
    };
    let mut image = planes(10, 10, 1, |x, y, _| rgb[color(x, y)]);
    for &(x, y) in &[(4usize, 4usize), (5, 4), (2, 7)] {
        let index = image.index(x, y, 0);
        image.data[index] = 9999.0;
    }
    let list = Params::default()
        .u32(0)
        .u32(1)
        .u32(1)
        .u32(7)
        .u32(2) // 点（行 7、列 2）
        .u32(4)
        .u32(4)
        .u32(5)
        .u32(6) // 矩形 [4, 4, 5, 6)
        .0;
    run(
        &mut image,
        Stage::One,
        &[(id::FIX_BAD_PIXELS_LIST, false, list)],
    );
    for &(x, y) in &[(4usize, 4usize), (5, 4), (2, 7)] {
        assert_eq!(image.get(x, y, 0), rgb[color(x, y)], "({x}, {y})");
    }

    let mut image = planes(10, 10, 1, |x, y, _| rgb[color(x, y)]);
    let index = image.index(3, 3, 0);
    image.data[index] = 0.0;
    let constant = Params::default().u32(0).u32(0).0;
    run(
        &mut image,
        Stage::One,
        &[(id::FIX_BAD_PIXELS_CONSTANT, false, constant)],
    );
    assert_eq!(image.get(3, 3, 0), rgb[2]);
}

// ---------------------------------------------------------------------------
// 第 7 章：畸变校正（按规范的公式另算一遍）
// ---------------------------------------------------------------------------

fn warp1_params(k: &[f64; 6]) -> Vec<u8> {
    let mut params = Params::default().u32(1);
    for value in k {
        params = params.f64(*value);
    }
    params.f64(0.5).f64(0.5).0
}

fn warp2_params(
    radial: &[f64],
    tangential: [f64; 2],
    range: [f64; 2],
    reciprocal: bool,
) -> Vec<u8> {
    let mut params = Params::default().u32(1);
    for p in 0..15 {
        params = params.f64(radial.get(p).copied().unwrap_or(0.0));
    }
    params = params
        .f64(tangential[0])
        .f64(tangential[1])
        .f64(range[0])
        .f64(range[1]);
    params.f64(0.4).f64(0.6).u32(u32::from(reciprocal)).0
}

fn fisheye_params(k: &[f64; 4]) -> Vec<u8> {
    let mut params = Params::default().u32(1);
    for value in k {
        params = params.f64(*value);
    }
    params.f64(0.5).f64(0.5).0
}

/// 斜坡图 v = a x + b y + c：三次卷积对线性函数精确，所以校正后的像素就等于 a x′ + b y′ + c，
/// x′、y′ 按规范的公式在测试里另算。
const RAMP: [f64; 3] = [0.004, 0.003, 0.1];

fn ramp_image(width: usize, height: usize) -> Planes {
    planes(width, height, 3, |x, y, _| {
        (RAMP[0] * x as f64 + RAMP[1] * y as f64 + RAMP[2]) as f32
    })
}

fn check_warp(image: &Planes, map: impl Fn(f64, f64) -> (f64, f64)) {
    let mut worst = 0.0f64;
    for y in 2..image.height - 2 {
        for x in 2..image.width - 2 {
            let (sx, sy) = map(x as f64, y as f64);
            assert!(
                sx >= 1.0
                    && sy >= 1.0
                    && sx <= (image.width - 2) as f64
                    && sy <= (image.height - 2) as f64,
                "测试的系数让 ({x}, {y}) 映射到了边上 ({sx}, {sy})"
            );
            let expected = RAMP[0] * sx + RAMP[1] * sy + RAMP[2];
            for p in 0..3 {
                worst = worst.max((f64::from(image.get(x, y, p)) - expected).abs());
            }
        }
    }
    assert!(worst < 2e-6, "最大差 {worst}");
}

#[test]
fn warp_rectilinear_formula() {
    let (width, height) = (60, 40);
    let k = [0.92, 0.03, -0.01, 0.002, 0.004, -0.003];
    let mut image = ramp_image(width, height);
    run(
        &mut image,
        Stage::Three,
        &[(id::WARP_RECTILINEAR, false, warp1_params(&k))],
    );
    let (cx, cy): (f64, f64) = (0.5 * 59.0, 0.5 * 39.0);
    let m = (cx * cx + cy * cy).sqrt();
    check_warp(&image, |x, y| {
        let (dx, dy) = ((x - cx) / m, (y - cy) / m);
        let r2 = dx * dx + dy * dy;
        let f = k[0] + k[1] * r2 + k[2] * r2 * r2 + k[3] * r2 * r2 * r2;
        let tx = k[4] * 2.0 * dx * dy + k[5] * (r2 + 2.0 * dx * dx);
        let ty = k[5] * 2.0 * dx * dy + k[4] * (r2 + 2.0 * dy * dy);
        (cx + m * (f * dx + tx), cy + m * (f * dy + ty))
    });
}

#[test]
fn warp_rectilinear_2_formula() {
    let (width, height) = (60, 40);
    let radial = [0.9, 0.02, 0.05, -0.03];
    let tangential = [0.002, 0.001];
    for (reciprocal, range) in [(false, [0.0, 1.0]), (true, [0.1, 0.8])] {
        let mut image = ramp_image(width, height);
        let radial_used: Vec<f64> = if reciprocal {
            vec![1.1, 0.0, -0.05, 0.03]
        } else {
            radial.to_vec()
        };
        run(
            &mut image,
            Stage::Three,
            &[(
                id::WARP_RECTILINEAR_2,
                false,
                warp2_params(&radial_used, tangential, range, reciprocal),
            )],
        );
        let (cx, cy): (f64, f64) = (0.4 * 59.0, 0.6 * 39.0);
        let mx = cx.max(59.0 - cx);
        let my = cy.max(39.0 - cy);
        let m = (mx * mx + my * my).sqrt();
        check_warp(&image, |x, y| {
            let (dx, dy) = ((x - cx) / m, (y - cy) / m);
            let r2 = dx * dx + dy * dy;
            let r = r2.sqrt().clamp(range[0], range[1]);
            let f: f64 = radial_used
                .iter()
                .enumerate()
                .map(|(p, k)| k * r.powi(p as i32))
                .sum();
            let ratio = if reciprocal { 1.0 / f } else { f };
            let tx = tangential[0] * 2.0 * dx * dy + tangential[1] * (r2 + 2.0 * dx * dx);
            let ty = tangential[1] * 2.0 * dx * dy + tangential[0] * (r2 + 2.0 * dy * dy);
            (cx + m * (ratio * dx + tx), cy + m * (ratio * dy + ty))
        });
    }
}

#[test]
fn warp_fisheye_formula() {
    let (width, height) = (60, 40);
    let k = [0.9, -0.05, 0.01, 0.0];
    let mut image = ramp_image(width, height);
    run(
        &mut image,
        Stage::Three,
        &[(id::WARP_FISHEYE, false, fisheye_params(&k))],
    );
    let (cx, cy): (f64, f64) = (29.5, 19.5);
    let m = (cx * cx + cy * cy).sqrt();
    check_warp(&image, |x, y| {
        let (dx, dy) = ((x - cx) / m, (y - cy) / m);
        let r = (dx * dx + dy * dy).sqrt();
        let f = if r == 0.0 {
            k[0]
        } else {
            let t = r.atan();
            (k[0] * t + k[1] * t.powi(3) + k[2] * t.powi(5) + k[3] * t.powi(7)) / r
        };
        (cx + m * f * dx, cy + m * f * dy)
    });
}

/// 恒等的畸变校正（k_r0 = 1，其余 0）不改变图：三次核在整数位置上的权重是 (0, 1, 0, 0)。
#[test]
fn identity_warp_keeps_image() {
    let original = planes(16, 12, 3, |x, y, p| {
        ((x * 7 + y * 13 + p * 3) % 17) as f32 / 17.0
    });
    let mut image = original.clone();
    run(
        &mut image,
        Stage::Three,
        &[(
            id::WARP_RECTILINEAR,
            false,
            warp1_params(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        )],
    );
    assert_eq!(image, original);
}

// ---------------------------------------------------------------------------
// 整条流程里的 OpcodeList
// ---------------------------------------------------------------------------

/// 手机 DNG 的典型写法：OpcodeList2 里每种颜色一张增益图，OpcodeList3 里一个畸变校正。
/// 增益图把暗角补回来以后，常数场还是常数场。
#[test]
fn phone_style_opcodes() {
    let (width, height) = (32, 24);
    let level = 20_000.0f64;
    // 暗角：每个像素按到中心的距离衰减，增益图正好补回来。
    let falloff = |x: f64, y: f64| {
        let (dx, dy) = (
            (x + 0.5) / width as f64 - 0.5,
            (y + 0.5) / height as f64 - 0.5,
        );
        1.0 / (1.0 + dx * dx + dy * dy)
    };
    let data: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (level * falloff(x as f64, y as f64)).round() as u16))
        .collect();
    // 增益图点很密（每个像素一个点），双线性插值在点上精确。
    let mut lists = Vec::new();
    for (top, left) in [(0u32, 0u32), (0, 1), (1, 0), (1, 1)] {
        let mut params = Params::default()
            .area([top, left, height as u32, width as u32, 0, 1, 2, 2])
            .u32(height as u32)
            .u32(width as u32)
            .f64(1.0 / height as f64)
            .f64(1.0 / width as f64)
            .f64(0.5 / height as f64)
            .f64(0.5 / width as f64)
            .u32(1);
        for y in 0..height {
            for x in 0..width {
                params = params.f32((1.0 / falloff(x as f64, y as f64)) as f32);
            }
        }
        lists.push((id::GAIN_MAP, true, params.0));
    }
    let photo = Dng::bayer(width, height, data)
        .opcodes(2, opcode_list(&lists))
        .opcodes(
            3,
            opcode_list(&[(
                id::WARP_RECTILINEAR,
                true,
                warp1_params(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            )]),
        )
        .decode()
        .unwrap();
    assert!(photo.skipped.is_empty());
    let expected = (level / 65_535.0 * 65_535.0).round();
    for y in 0..height {
        for x in 0..width {
            for v in pixel(&photo, x, y) {
                assert!(close(f64::from(v), expected, 2.0), "({x}, {y}): {v}");
            }
        }
    }
}

/// OpcodeList3 的 TrimBounds 之后，默认裁切按有效区的坐标扣掉裁掉的边。
#[test]
fn trim_bounds_shifts_default_crop() {
    let (width, height) = (12, 10);
    let data: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [x as u16 * 1000, y as u16 * 1000, 7]))
        .collect();
    let trim = Params::default().u32(1).u32(2).u32(9).u32(11).0;
    let photo = Dng::linear(width, height, data)
        .tag(tags::DEFAULT_CROP_ORIGIN, [3u16, 2])
        .tag(tags::DEFAULT_CROP_SIZE, [6u16, 5])
        .opcodes(3, opcode_list(&[(id::TRIM_BOUNDS, false, trim)]))
        .decode()
        .unwrap();
    assert_eq!((photo.width, photo.height), (6, 5));
    let [r, g, _] = pixel(&photo, 0, 0);
    assert_eq!((r, g), (3000, 2000));
}

// ---------------------------------------------------------------------------
// 色彩标签
// ---------------------------------------------------------------------------

#[test]
fn reads_camera_color_tags() {
    let cm1 = [0.8, -0.2, -0.05, -0.4, 1.2, 0.2, -0.05, 0.15, 0.6];
    let fm2 = [0.6, 0.25, 0.1, 0.3, 0.75, -0.05, 0.0, -0.1, 0.9];
    // IlluminantData2：类型 0（xy），两个 RATIONAL，按文件的字节序（小端）。
    let mut data = 0u16.to_le_bytes().to_vec();
    for (n, d) in [(3127u32, 10_000u32), (3290, 10_000)] {
        data.extend(n.to_le_bytes());
        data.extend(d.to_le_bytes());
    }
    let dng = Dng::linear(8, 8, vec![0; 8 * 8 * 3])
        .tag(tags::COLOR_MATRIX[0], srationals(&cm1))
        .tag(tags::COLOR_MATRIX[1], srationals(&cm1))
        .tag(tags::FORWARD_MATRIX[1], srationals(&fm2))
        .tag(tags::CALIBRATION_ILLUMINANT[0], 17u16)
        .tag(tags::CALIBRATION_ILLUMINANT[1], 255u16)
        .tag(tags::ILLUMINANT_DATA[1], Value::Undefined(data))
        .tag(
            tags::AS_SHOT_NEUTRAL,
            Value::Rational(vec![
                rawler::formats::tiff::Rational::new(47, 100),
                rawler::formats::tiff::Rational::new(1, 1),
                rawler::formats::tiff::Rational::new(63, 100),
            ]),
        )
        .tag(tags::BASELINE_EXPOSURE, srationals(&[0.35]))
        .tag(tags::BASELINE_EXPOSURE_OFFSET, srationals(&[-0.5]))
        .tag(tags::CAMERA_CALIBRATION_SIGNATURE, "com.example");
    let photo = dng.decode().unwrap();
    let camera = &photo.camera;
    let as_matrix = |v: &[f64]| [0, 1, 2].map(|r| [0, 1, 2].map(|c| v[r * 3 + c]));
    assert_eq!(camera.color_matrix[0], Some(as_matrix(&cm1)));
    assert_eq!(camera.forward_matrix, [None, Some(as_matrix(&fm2))]);
    assert_eq!(
        camera.calibration_illuminant,
        [
            Some(Illuminant::LightSource(17)),
            Some(Illuminant::Xy([0.3127, 0.3290]))
        ]
    );
    assert_eq!(camera.as_shot_neutral, Some([0.47, 1.0, 0.63]));
    assert_eq!(camera.baseline_exposure, 0.35);
    assert_eq!(camera.baseline_exposure_offset, -0.5);
    assert_eq!(
        camera.camera_calibration_signature.as_deref(),
        Some("com.example")
    );
    assert_eq!(camera.profile_calibration_signature, None);
}

/// Lightroom 等导出的 DNG 含非单位 ProfileHueSatMap / ProfileLookTable 时，跳过与之耦合的
/// ForwardMatrix，回退走 ColorMatrix1/2；只有全单位表项（或无表）时保留原厂独立的 ForwardMatrix。
#[test]
fn skips_forward_matrix_when_dng_has_non_identity_profile_hsv_tables() {
    let cm1 = [0.8, -0.2, -0.05, -0.4, 1.2, 0.2, -0.05, 0.15, 0.6];
    let fm1 = [0.6, 0.25, 0.1, 0.3, 0.75, -0.05, 0.0, -0.1, 0.9];
    let as_matrix = |v: &[f64]| [0, 1, 2].map(|r| [0, 1, 2].map(|c| v[r * 3 + c]));

    // 1. 含非单位 ProfileHueSatMapData1（典型 Lr Adobe Color / 相机匹配配置）：清除 ForwardMatrix。
    let with_hsm = Dng::linear(8, 8, vec![1000; 8 * 8 * 3])
        .tag(tags::COLOR_MATRIX[0], srationals(&cm1))
        .tag(tags::FORWARD_MATRIX[0], srationals(&fm1))
        .tag(
            tags::PROFILE_HUE_SAT_MAP_DATA[0],
            Value::Float(vec![0.0, 1.0, 1.0, 4.5, 1.18, 1.0]),
        )
        .decode()
        .unwrap();
    assert_eq!(with_hsm.camera.color_matrix[0], Some(as_matrix(&cm1)));
    assert_eq!(with_hsm.camera.forward_matrix, [None, None]);

    // 2. 含非单位 ProfileLookTableData：同样回退 ColorMatrix。
    let with_look = Dng::linear(8, 8, vec![1000; 8 * 8 * 3])
        .tag(tags::COLOR_MATRIX[0], srationals(&cm1))
        .tag(tags::FORWARD_MATRIX[0], srationals(&fm1))
        .tag(
            tags::PROFILE_LOOK_TABLE_DATA,
            Value::Float(vec![0.0, 1.25, 0.98]),
        )
        .decode()
        .unwrap();
    assert_eq!(with_look.camera.forward_matrix, [None, None]);

    // 3. 仅有全单位表 (0, 1, 1)：保留独立的 ForwardMatrix。
    let with_identity_hsm = Dng::linear(8, 8, vec![1000; 8 * 8 * 3])
        .tag(tags::COLOR_MATRIX[0], srationals(&cm1))
        .tag(tags::FORWARD_MATRIX[0], srationals(&fm1))
        .tag(
            tags::PROFILE_HUE_SAT_MAP_DATA[0],
            Value::Float(vec![0.0, 1.0, 1.0, 0.0, 1.0, 1.0]),
        )
        .decode()
        .unwrap();
    assert_eq!(
        with_identity_hsm.camera.forward_matrix,
        [Some(as_matrix(&fm1)), None]
    );
}

/// 基准曝光写成 0/0（小蚁 M1）当作没有；AsShotNeutral 写成 0/0 不放过。
#[test]
fn zero_denominator_exposure_is_ignored() {
    use komo_core::input_transform::SourceColorSpace;

    let zero = || Value::SRational(vec![SRational::new(0, 0)]);
    let photo = Dng::linear(8, 8, vec![1000; 8 * 8 * 3])
        .tag(tags::BASELINE_EXPOSURE, zero())
        .tag(tags::BASELINE_EXPOSURE_OFFSET, zero())
        .decode()
        .unwrap();
    assert_eq!(photo.camera.baseline_exposure, 0.0);
    assert_eq!(photo.camera.baseline_exposure_offset, 0.0);
    SourceColorSpace::from_camera(&photo.camera).expect("引擎应接受");

    let photo = Dng::linear(8, 8, vec![1000; 8 * 8 * 3])
        .tag(
            tags::AS_SHOT_NEUTRAL,
            Value::SRational(vec![SRational::new(0, 0); 3]),
        )
        .decode()
        .unwrap();
    SourceColorSpace::from_camera(&photo.camera).expect_err("白平衡是 0/0 应当报错");
}

/// 不压缩的条带，StripByteCounts 写小了但数据完整（大疆 Mavic 3）：按实际大小读，和标签正确的逐位
/// 相同；文件里字节不够的照旧打不开。
#[test]
fn short_strip_byte_counts() {
    let (width, height) = (16, 12);
    let data = samples(width * height, 16, 7);
    let dng = || Dng::bayer(width, height, data.clone());
    let plain = dng().decode().unwrap();

    // 按 14 列算的字节数。
    let short = dng().tag(tags::STRIP_BYTE_COUNTS, (14 * height * 2) as u32);
    assert!(short.decode().unwrap().pixels == plain.pixels);

    // 两条，各 6 行，字节数都写小：第 1 条的数据一直到第 2 条开头。
    let strip_offset = {
        let source = RawSource::new_from_slice(&dng().build());
        use rawler::formats::tiff::reader::TiffReader;
        let tiff =
            rawler::formats::tiff::GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[])
                .unwrap();
        tags::uint(tiff.root_ifd(), tags::STRIP_OFFSETS).unwrap() as u32
    };
    let half = (width * 6 * 2) as u32;
    let two = |second: u32| {
        dng()
            .tag(tags::ROWS_PER_STRIP, 6u32)
            .tag(tags::STRIP_OFFSETS, [strip_offset, second].as_slice())
            .tag(tags::STRIP_BYTE_COUNTS, [half - 8, half - 8].as_slice())
    };
    assert!(two(strip_offset + half).decode().unwrap().pixels == plain.pixels);

    // 第 2 条紧接在标称的字节数后面：补足会和它重叠，不补。
    assert!(matches!(
        two(strip_offset + half - 8).decode(),
        Err(RawError::Malformed(_))
    ));

    // 高度写大，文件里没有那么多字节。
    let truncated = dng()
        .tag(tags::IMAGE_LENGTH, 4000u32)
        .tag(tags::ROWS_PER_STRIP, 4000u32);
    assert!(matches!(truncated.decode(), Err(RawError::Malformed(_))));
}

// ---------------------------------------------------------------------------
// 不支持的写法
// ---------------------------------------------------------------------------

/// 压缩方式 7（第 20–21 页）：条带和瓦片解出来，和不压缩的同一张图逐位相同。
#[test]
fn lossless_jpeg_strips_and_tiles() {
    // LinearRaw 13×10，每条 4 行（最后一条 2 行），三条用不同的预测器，第二条每行一个重启间隔。
    let (width, height) = (13, 10);
    let data = samples(width * height * 3, 16, 11);
    let plain = Dng::linear(width, height, data.clone()).decode().unwrap();
    let strips = (0..height)
        .step_by(4)
        .enumerate()
        .map(|(i, top)| {
            let rows = 4.min(height - top);
            let part = &data[top * width * 3..(top + rows) * width * 3];
            let encoding = Encoding {
                restart_rows: usize::from(i == 1),
                ..Encoding::new(16, 1 + i as u8)
            };
            encode(part, width, rows, 3, encoding)
        })
        .collect();
    let mut dng = Dng::linear(width, height, Vec::new());
    dng.storage = Storage::Strips {
        rows: 4,
        blocks: strips,
    };
    let strips = dng.decode().unwrap();
    assert!(strips.pixels == plain.pixels, "条带");

    // 拜耳阵列 40×20，瓦片 16×8：右边、下边的瓦片超出图，超出的部分随便填。每块按两个分量、
    // 半宽编码（同色像素做预测），样本总数和瓦片一样。
    let (width, height, tile_width, tile_height) = (40, 20, 16, 8);
    let data = samples(width * height, 14, 4);
    let plain = Dng::bayer(width, height, data.clone()).decode().unwrap();
    let mut blocks = Vec::new();
    for tile_y in 0..height.div_ceil(tile_height) {
        for tile_x in 0..width.div_ceil(tile_width) {
            let tile: Vec<u16> = (0..tile_height)
                .flat_map(|row| (0..tile_width).map(move |column| (row, column)))
                .map(|(row, column)| {
                    let (x, y) = (tile_x * tile_width + column, tile_y * tile_height + row);
                    if x < width && y < height {
                        data[y * width + x]
                    } else {
                        0x1234
                    }
                })
                .collect();
            blocks.push(encode(
                &tile,
                tile_width / 2,
                tile_height,
                2,
                Encoding::new(14, 6),
            ));
        }
    }
    let mut dng = Dng::bayer(width, height, Vec::new());
    dng.storage = Storage::Tiles {
        width: tile_width,
        height: tile_height,
        blocks,
    };
    let tiles = dng.decode().unwrap();
    assert!(tiles.pixels == plain.pixels, "瓦片");

    // 块数对不上。
    let mut short = Dng::bayer(width, height, Vec::new());
    short.storage = Storage::Tiles {
        width: tile_width,
        height: tile_height,
        blocks: vec![encode(&[0; 128], 8, 8, 2, Encoding::new(14, 1))],
    };
    assert!(matches!(short.decode(), Err(RawError::Malformed(_))));
}

#[test]
fn rejects_unsupported() {
    let base = || Dng::bayer(16, 16, vec![0; 256]);
    let unsupported = |dng: Dng| match dng.decode() {
        Err(RawError::Unsupported(what)) => what,
        Err(other) => panic!("报错不对：{other}"),
        Ok(_) => panic!("应当打不开"),
    };
    assert_eq!(
        unsupported(base().tag(tags::SAMPLE_FORMAT, 3u16)),
        Unsupported::FloatingPoint
    );
    let mut four_color = base();
    four_color.cfa = Some([0, 1, 3, 2]);
    assert!(matches!(
        unsupported(four_color),
        Unsupported::CfaPattern(_)
    ));
    assert_eq!(
        unsupported(base().tag(
            tags::DEFAULT_SCALE,
            Value::Rational(vec![
                rawler::formats::tiff::Rational::new(2, 1),
                rawler::formats::tiff::Rational::new(1, 1),
            ])
        )),
        Unsupported::NonSquarePixels
    );
    assert_eq!(
        unsupported(base().tag(tags::CFA_LAYOUT, 2u16)),
        Unsupported::CfaLayout(2)
    );

    // 分块、交错存放。
    assert_eq!(
        unsupported(base().tag(tags::SUB_TILE_BLOCK_SIZE, [2u16, 2])),
        Unsupported::Interleaved
    );
    assert_eq!(
        unsupported(base().tag(tags::ROW_INTERLEAVE_FACTOR, 2u16)),
        Unsupported::Interleaved
    );
    let mut interleaved_jpeg = base()
        .tag(tags::ROW_INTERLEAVE_FACTOR, 2u16)
        .tag(tags::COLUMN_INTERLEAVE_FACTOR, 2u16);
    interleaved_jpeg.storage = Storage::Strips {
        rows: 16,
        blocks: vec![encode(&[0; 256], 16, 16, 1, Encoding::new(16, 1))],
    };
    assert_eq!(unsupported(interleaved_jpeg), Unsupported::Interleaved);

    let too_large = decode(&RawSource::new_from_slice(&base().build()), 8);
    assert!(matches!(too_large, Err(RawError::TooLarge { max: 8, .. })));

    let mut no_dng = base().build();
    // 把 DNGVersion 的标签号改掉（50706 = 0xC612，小端写在 IFD 条目里）。
    let at = no_dng
        .windows(2)
        .position(|w| w == [0x12, 0xC6])
        .expect("找得到 DNGVersion");
    no_dng[at] = 0x13;
    assert!(matches!(
        decode(&RawSource::new_from_slice(&no_dng), 16_384),
        Err(RawError::NotDng)
    ));
}

#[test]
fn vendor_bayer_converts_linearizes_rotates_and_builds_camera_color() {
    use std::collections::HashMap;

    use komo_core::input_transform::SourceColorSpace;
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::decoders::Camera;
    use rawler::imgop::xyz::Illuminant as RIllu;
    use rawler::imgop::{Dim2, Point, Rect};
    use rawler::rawimage::{
        BlackLevel, CFAConfig, RawImage, RawImageData, RawPhotometricInterpretation, WhiteLevel,
    };

    let mut cam = Camera::new();
    cam.make = "Canon".into();
    cam.model = "EOS R5".into();
    cam.clean_make = "Canon".into();
    cam.clean_model = "EOS R5".into();
    cam.real_bps = 14;
    cam.cfa = CFA::new("RGGB");
    let mut cm = HashMap::new();
    cm.insert(
        RIllu::A,
        vec![0.81, -0.25, -0.08, -0.45, 1.24, 0.23, -0.07, 0.16, 0.69],
    );
    cm.insert(
        RIllu::D65,
        vec![0.73, -0.21, -0.06, -0.49, 1.27, 0.25, -0.09, 0.18, 0.66],
    );
    cam.color_matrix = cm;

    // 20×16 原始图，有效区从 (2, 2) 起 16×12，黑电平 512，白电平 16383，中性灰填充。
    let (w, h) = (20usize, 16usize);
    let data = vec![8448u16; w * h];
    let cfa_cfg = CFAConfig::new(&CFA::new("RGGB"), &PlaneColor::new("RGB"));
    let mut raw = RawImage::new_with_data(
        cam,
        RawImageData::Integer(data),
        w,
        h,
        1,
        [2.0, 1.0, 1.5, 0.0],
        RawPhotometricInterpretation::Cfa(cfa_cfg),
        Some(BlackLevel::new(&[512u16; 4], 2, 2, 1)),
        Some(WhiteLevel::new(vec![16_383])),
        false,
    );
    raw.active_area = Some(Rect::new(Point::new(2, 2), Dim2::new(16, 12)));
    raw.crop_area = Some(Rect::new(Point::new(4, 2), Dim2::new(14, 12)));

    let exif = super::RawExif {
        make: Some("Canon".into()),
        model: Some("EOS R5".into()),
        iso_speed_ratings: Some(400),
        ..super::RawExif::default()
    };

    // Orientation 6（顺时针 90°）：14×12 应变为 12×14。
    let photo = super::vendor::convert_raw_image(raw, Some(6), exif.clone(), 16_384)
        .and_then(super::Prepared::develop)
        .unwrap();
    assert_eq!((photo.width, photo.height), (12, 14));
    assert_eq!(photo.camera_name, "Canon EOS R5");
    assert_eq!(photo.exif, exif);
    // wb_coeffs [2, 1, 1.5] → AsShotNeutral [0.5, 1.0, 2/3]。
    let neutral = photo.camera.as_shot_neutral.expect("应有白平衡");
    assert!((neutral[0] - 0.5).abs() < 1e-6);
    assert!((neutral[1] - 1.0).abs() < 1e-6);
    assert!((neutral[2] - 1.0 / 1.5).abs() < 1e-6);
    assert!(photo.camera.color_matrix[0].is_some());
    assert!(photo.camera.color_matrix[1].is_some());
    // 组装出的 CameraColor 必须能通过引擎 DNG 第 6 章校验。
    SourceColorSpace::from_camera(&photo.camera).expect("引擎应接受 6 品牌 RAW 的 CameraColor");
}

/// 佳能 EOS 1000D（Digital Rebel XS、Kiss F）是 12 位，饱和在 4095，rawler 却给 16383：按 4095 线性化。
/// 用同一版 ColorData 的 450D 是 14 位，不动。
#[test]
fn vendor_fixes_canon_1000d_white_level() {
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::decoders::Camera;
    use rawler::imgop::xyz::Illuminant;
    use rawler::rawimage::{
        BlackLevel, CFAConfig, RawImage, RawImageData, RawPhotometricInterpretation, WhiteLevel,
    };

    let (w, h) = (16usize, 16usize);
    let decode = |model: &str, value: u16| {
        let mut cam = Camera::new();
        cam.clean_make = "Canon".into();
        cam.clean_model = model.into();
        cam.cfa = CFA::new("RGGB");
        cam.color_matrix.insert(
            Illuminant::D65,
            vec![0.68, -0.01, -0.10, -0.78, 1.51, 0.29, -0.12, 0.14, 0.75],
        );
        let raw = RawImage::new_with_data(
            cam,
            RawImageData::Integer(vec![value; w * h]),
            w,
            h,
            1,
            [1.0, 1.0, 1.0, 0.0],
            RawPhotometricInterpretation::Cfa(CFAConfig::new(
                &CFA::new("RGGB"),
                &PlaneColor::new("RGB"),
            )),
            Some(BlackLevel::new(&[255u16; 4], 2, 2, 1)),
            Some(WhiteLevel::new(vec![16_383])),
            false,
        );
        let photo = super::vendor::convert_raw_image(raw, None, super::RawExif::default(), 16_384)
            .and_then(|prepared| prepared.develop_with(false))
            .unwrap();
        pixel(&photo, 8, 8)
    };
    let code = |value: f64, white: f64| ((value - 255.0) / (white - 255.0) * 65535.0).round();
    for model in ["EOS 1000D", "EOS Digital Rebel XS", "EOS Kiss F"] {
        assert_eq!(decode(model, 4095), [65535; 3], "{model}");
        for c in decode(model, 1200) {
            assert!(
                close(f64::from(c), code(1200.0, 4095.0), 1.0),
                "{model}：{c}"
            );
        }
    }
    for c in decode("EOS 450D", 4095) {
        assert!(
            close(f64::from(c), code(4095.0, 16_383.0), 1.0),
            "450D：{c}"
        );
    }
}

/// 机内缩小的 RAW（rawler 给 3 通道 LinearRaw）和非方形像素的都拒收；方形像素的放行。
#[test]
fn vendor_rejects_reduced_raw_and_non_square_pixels() {
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::decoders::Camera;
    use rawler::rawimage::{
        BlackLevel, CFAConfig, RawImage, RawImageData, RawPhotometricInterpretation, WhiteLevel,
    };

    let camera = |scale: [[u32; 2]; 2]| {
        let mut camera = Camera::new();
        camera.clean_make = "Nikon".into();
        camera.clean_model = "D1X".into();
        camera.real_bps = 12;
        camera.cfa = CFA::new("RGGB");
        camera.default_scale.0 = scale;
        camera
    };
    let convert = |raw| {
        super::vendor::convert_raw_image(raw, None, super::RawExif::default(), 16_384)
            .err()
            .expect("应被拒绝")
    };

    let reduced = RawImage::new_with_data(
        camera([[1, 1], [1, 1]]),
        RawImageData::Integer(vec![1000u16; 16 * 16 * 3]),
        16,
        16,
        3,
        [2.0, 1.0, 1.5, f32::NAN],
        RawPhotometricInterpretation::LinearRaw,
        Some(BlackLevel::new(&[2047u16; 3], 1, 1, 3)),
        Some(WhiteLevel::new(vec![30_000; 3])),
        false,
    );
    assert!(matches!(
        convert(reduced),
        RawError::Unsupported(Unsupported::ReducedRaw { ref camera }) if camera == "Nikon D1X"
    ));

    let bayer = |scale| {
        RawImage::new_with_data(
            camera(scale),
            RawImageData::Integer(vec![1000u16; 16 * 16]),
            16,
            16,
            1,
            [2.0, 1.0, 1.5, f32::NAN],
            RawPhotometricInterpretation::Cfa(CFAConfig::new(
                &CFA::new("RGGB"),
                &PlaneColor::new("RGB"),
            )),
            Some(BlackLevel::zero(1, 1, 1)),
            Some(WhiteLevel::new(vec![4095])),
            false,
        )
    };
    assert!(matches!(
        convert(bayer([[3, 4], [3, 2]])),
        RawError::Unsupported(Unsupported::NonSquarePixels)
    ));
    // 2/2 也是 1：不因为比例拒收（这张没有色彩矩阵，报的是另一个错）。
    assert!(matches!(
        convert(bayer([[2, 2], [1, 1]])),
        RawError::Malformed(_)
    ));
}

/// 尼康 HE / HE* 报成子格式不支持，不说文件损坏；别的解码失败原样。
#[test]
fn vendor_reports_nikon_high_efficiency_as_unsupported() {
    let refine = |text: &str| {
        super::vendor::refine_decode_error(RawError::Malformed(text.to_string()), None)
    };
    for (text, expected) in [
        ("NEF compression Some(HighEfficency) is not supported", "HE"),
        (
            "NEF compression Some(HighEfficencyStar) is not supported",
            "HE*",
        ),
    ] {
        assert!(
            matches!(
                refine(text),
                RawError::Unsupported(Unsupported::CameraSubformat { ref detail, .. })
                    if detail == expected
            ),
            "{text}"
        );
    }
    assert!(matches!(
        refine("NEF: some other failure"),
        RawError::Malformed(_)
    ));
}

/// 富士 6×6 X-Trans 与原生 `.raf` 接入：合法 X-Trans（含 6×6 黑电平）正常解码，非法 CFA / SuperCCD /
/// 未知厂商格式分别返回清晰错误。
#[test]
fn vendor_supports_xtrans_and_rejects_invalid_cfa_or_superccd() {
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::decoders::Camera;
    use rawler::imgop::xyz::Illuminant as RawlerIlluminant;
    use rawler::rawimage::{
        BlackLevel, CFAConfig, RawImage, RawImageData, RawPhotometricInterpretation, WhiteLevel,
    };

    // 1. 合法 6×6 X-Trans（与真实富士传感器一致，附 D65 色彩矩阵与 6×6 黑电平）正常解码。
    let mut cam = Camera::new();
    cam.real_bps = 14;
    cam.clean_make = "Fujifilm".into();
    cam.clean_model = "X-T5".into();
    let xtrans = CFA::new("GGBGGRBRGRBGGBBGGRGGRGGBRBGBRGGRRGGB");
    let _ = xtrans;
    // 使用标准移位 [0, 5]（与 DSCF2281.dng 阵列一致）：
    let xtrans = CFA::new("GGBGGRBRGRBGGGBGGRGGRGGBRBGBRGGGRGGB");
    cam.cfa = xtrans.clone();
    cam.color_matrix.insert(
        RawlerIlluminant::D65,
        vec![
            1.1809, -0.5358, -0.1141, -0.4248, 1.2164, 0.2343, -0.0514, 0.1097, 0.5848,
        ],
    );
    let cfg = CFAConfig::new(&xtrans, &PlaneColor::new("RGB"));
    let (w, h) = (36, 36);
    let mut pixels = vec![0u16; w * h];
    let vals = [4000u16, 6000u16, 5000u16];
    for y in 0..h {
        for x in 0..w {
            pixels[y * w + x] = 1024 + vals[xtrans.color_at(y, x)];
        }
    }
    let raw = RawImage::new_with_data(
        cam.clone(),
        RawImageData::Integer(pixels),
        w,
        h,
        1,
        [2.0, 1.0, 1.5, f32::NAN],
        RawPhotometricInterpretation::Cfa(cfg),
        Some(BlackLevel::new(&[1024u16; 36], 6, 6, 1)),
        Some(WhiteLevel::new(vec![16_383])),
        false,
    );
    let photo = super::vendor::convert_raw_image(raw, None, super::RawExif::default(), 16_384)
        .expect("合法 X-Trans 应成功准备")
        .develop()
        .expect("合法 X-Trans 应成功去马赛克");
    assert_eq!((photo.width, photo.height), (w as u32, h as u32));
    assert!(komo_core::input_transform::SourceColorSpace::from_camera(&photo.camera).is_ok());

    // 2. SuperCCD 45° 旋转阵列应清晰拒绝为 CameraSubformat。
    let mut super_raw = RawImage::new_with_data(
        cam.clone(),
        RawImageData::Integer(vec![2000u16; 24 * 24]),
        24,
        24,
        1,
        [1.0; 4],
        RawPhotometricInterpretation::Cfa(CFAConfig::new(&xtrans, &PlaneColor::new("RGB"))),
        Some(BlackLevel::zero(1, 1, 1)),
        Some(WhiteLevel::new(vec![16_383])),
        false,
    );
    super_raw.fuji_rotation_width = Some(24);
    let super_err =
        super::vendor::convert_raw_image(super_raw, None, super::RawExif::default(), 16_384)
            .err()
            .expect("SuperCCD 应被拒绝");
    assert!(matches!(
        super_err,
        RawError::Unsupported(Unsupported::CameraSubformat { .. })
    ));

    // 3. 非法 6×6 阵列仍应拒收为 CfaPattern。
    let bad_cfa = CFA::new("GGRGGBGGRGGBGGRGGBGGRGGBGGRGGBGGRGGB");
    let bad_raw = RawImage::new_with_data(
        cam,
        RawImageData::Integer(vec![2000u16; 24 * 24]),
        24,
        24,
        1,
        [1.0; 4],
        RawPhotometricInterpretation::Cfa(CFAConfig::new(&bad_cfa, &PlaneColor::new("RGB"))),
        Some(BlackLevel::zero(1, 1, 1)),
        Some(WhiteLevel::new(vec![16_383])),
        false,
    );
    let bad_err =
        super::vendor::convert_raw_image(bad_raw, None, super::RawExif::default(), 16_384)
            .err()
            .expect("非法 6×6 CFA 应被拒绝");
    assert!(matches!(
        bad_err,
        RawError::Unsupported(Unsupported::CfaPattern(_))
    ));

    // 4. 尚未支持的扩展名（如 .X3F）仍应返回 CameraFormat("X3F")。
    let x3f_err = super::vendor::prepare_vendor_raw(
        std::path::Path::new("test.X3F"),
        &RawSource::new_from_slice(&[0u8; 64]),
        16_384,
    )
    .err()
    .expect("X3F 应被拒绝");
    assert!(matches!(
        x3f_err,
        RawError::Unsupported(Unsupported::CameraFormat(ref fmt)) if fmt == "X3F"
    ));
}

/// 富士 6×6 X-Trans DNG 端到端测试（含 DSCF2281.dng 同款阵列、Lightroom HSV 配置表回退、
/// 多带并行逐位等价、Orientation / TrimBounds / 暗角校正，以及按 6×6 块合并缩略图）。
#[test]
fn xtrans_dng_and_banded_develop_match_whole_image() {
    // DSCF2281.dng 的 6×6 X-Trans 阵列（0=R, 1=G, 2=B）。
    const PAT: [u8; 36] = [
        1, 1, 2, 1, 1, 0, 2, 0, 1, 0, 2, 1, 1, 1, 2, 1, 1, 0, 1, 1, 0, 1, 1, 2, 0, 2, 1, 2, 0, 1,
        1, 1, 0, 1, 1, 2,
    ];
    let (w, h) = (84, 150);
    let mut raw = vec![0u16; w * h];
    let scale = [45_000.0, 52_000.0, 48_000.0];
    for y in 0..h {
        for x in 0..w {
            let c = usize::from(PAT[(y % 6) * 6 + (x % 6)]);
            let grad = 0.25 + 0.45 * (x as f64 / w as f64) + 0.2 * (y as f64 / h as f64);
            let stripe = 0.08 * ((0.4 * x as f64 + 0.25 * y as f64).sin());
            let v = ((grad + stripe).clamp(0.05, 0.98) * scale[c]).round() as u16;
            raw[y * w + x] = v;
        }
    }
    let trim = Params::default()
        .u32(3)
        .u32(5)
        .u32((h - 2) as u32)
        .u32((w - 4) as u32)
        .0;
    let vignette = [0.25, 0.08, 0.0, 0.0, 0.0, 0.5, 0.5]
        .into_iter()
        .fold(Params::default(), Params::f64)
        .0;
    let dng = Dng::bayer(w, h, raw)
        .tag(tags::CFA_REPEAT_PATTERN_DIM, [6u16, 6])
        .tag(tags::CFA_PATTERN, PAT.as_slice())
        .tag(tags::ORIENTATION, 6u16)
        .tag(tags::DEFAULT_CROP_ORIGIN, srationals(&[3.0, 5.0]))
        .tag(tags::DEFAULT_CROP_SIZE, srationals(&[68.0, 127.0]))
        .tag(tags::AS_SHOT_NEUTRAL, srationals(&[0.5, 1.0, 2.0 / 3.0]))
        .tag(
            tags::FORWARD_MATRIX[0],
            srationals(&[0.5, 0.2, 0.1, 0.1, 0.7, 0.1, 0.05, 0.1, 0.6]),
        )
        .tag(
            tags::PROFILE_HUE_SAT_MAP_DATA[0],
            Value::Float(vec![0.0, 1.35, 1.0]),
        )
        .opcodes(2, opcode_list(&[(id::TRIM_BOUNDS, false, trim)]))
        .opcodes(
            3,
            opcode_list(&[(id::FIX_VIGNETTE_RADIAL, false, vignette)]),
        );

    let bytes = dng.build();
    let prepared = match super::prepare_bytes(&bytes, "DSCF2281.dng", 16_384).unwrap() {
        super::Prepared::Bayer(p) => p,
        super::Prepared::Finished(_) => panic!("带暗角的 X-Trans DNG 应可分带"),
    };
    // 验证 Lightroom 非恒等 ProfileHueSatMapData1 触发 ForwardMatrix 清空回退。
    assert_eq!(prepared.info().camera.forward_matrix, [None, None]);
    assert!(prepared.info().camera.color_matrix[0].is_some());

    let crop_h = prepared.crop_rows();
    // 故意构造非 6 倍数切点验证分带逐位等价。
    let cores = vec![0..41, 41..89, 89..crop_h];
    let banded = prepared.develop_in_bands(&cores).unwrap();
    let whole = super::decode_bytes(&bytes, "DSCF2281.dng", 16_384).unwrap();
    assert_eq!((banded.width, banded.height), (whole.width, whole.height));
    assert_eq!(
        banded.pixels, whole.pixels,
        "X-Trans 分带与整图输出应逐位相同"
    );

    // 验证无内嵌预览时缩略图按 6×6 周期块合并正常出图。
    let thumb = super::thumbnail_bytes(&bytes, "DSCF2281.dng", 32).unwrap();
    assert!(thumb.width > 0 && thumb.height > 0);
}

#[test]
fn dng_extracts_basic_exif() {
    let dng = Dng::bayer(16, 16, vec![1000u16; 16 * 16])
        .tag(tags::MAKE, "TestMake")
        .tag(tags::MODEL, "TestModel");
    let photo = dng.decode().unwrap();
    assert_eq!(photo.exif.make.as_deref(), Some("TestMake"));
    assert_eq!(photo.exif.model.as_deref(), Some("TestModel"));
}

#[test]
fn decode_bytes_matches_decode_file_bitwise() {
    let mut raw = Vec::with_capacity(24 * 16);
    for y in 0..16u16 {
        for x in 0..24u16 {
            raw.push(512 + x * 80 + y * 95);
        }
    }
    let bytes = Dng::bayer(24, 16, raw)
        .tag(tags::MAKE, "KomoCam")
        .tag(tags::MODEL, "MemTest 1")
        .build();

    assert!(super::is_dng_bytes(&bytes));
    assert!(super::is_raw_bytes(&bytes, "sample.dng"));
    assert!(super::is_raw_bytes(&[0u8; 16], "IMG_0001.CR3"));
    assert!(super::is_raw_bytes(&[0u8; 16], "DSCF0001.RAF"));
    assert!(!super::is_raw_bytes(&[0u8; 16], "photo.jpg"));

    let path =
        std::env::temp_dir().join(format!("komo-raw-mem-vs-file-{}.dng", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let from_file = super::decode_file(&path, 16_384).unwrap();
    let _ = std::fs::remove_file(&path);
    let from_bytes = super::decode_bytes(&bytes, "sample.dng", 16_384).unwrap();

    assert_eq!(from_bytes.width, from_file.width);
    assert_eq!(from_bytes.height, from_file.height);
    assert_eq!(from_bytes.pixels, from_file.pixels);
    assert_eq!(from_bytes.camera, from_file.camera);
    assert_eq!(from_bytes.camera_name, from_file.camera_name);
    assert_eq!(from_bytes.exif, from_file.exif);

    // 内存入口同样通过扩展名拒收不支持的相机格式（如 X3F）。
    let x3f_err = super::decode_bytes(&[0u8; 64], "SDIM0001.X3F", 16_384)
        .err()
        .expect("X3F 应被拒绝");
    assert!(matches!(
        x3f_err,
        RawError::Unsupported(Unsupported::CameraFormat(ref fmt)) if fmt == "X3F"
    ));
}

// ---------------------------------------------------------------------------
// 分带（D-42 补充三，设计稿第 8.1 节）
// ---------------------------------------------------------------------------

/// 准备好的拜耳 DNG（做到去马赛克之前）。
fn prepared(dng: &Dng) -> super::PreparedBayer {
    match super::prepare_dng(&RawSource::new_from_slice(&dng.build()), 16_384).unwrap() {
        super::Prepared::Bayer(bayer) => bayer,
        super::Prepared::Finished(_) => panic!("应能分带"),
    }
}

/// 高光恢复参数的全部位。
fn highlight_bits(photo: &super::RawPhoto) -> Option<Vec<u64>> {
    photo.highlights.as_ref().map(|r| {
        let mut bits: Vec<u64> = r.saturation.iter().map(|v| v.to_bits()).collect();
        bits.extend(r.coefficients.iter().flatten().map(|v| v.to_bits()));
        bits.extend([r.white.to_bits(), r.pixels]);
        bits
    })
}

/// 合成的拜耳图：噪声纹理，`bright` 时右下有一大片冲过白电平（绿先饱和）。
fn band_test_data(width: usize, height: usize, cfa: [u8; 4], bright: bool) -> Vec<u16> {
    let gain = [0.55, 1.0, 0.7];
    (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                let color = usize::from(cfa[(y % 2) * 2 + x % 2]);
                // 哈希噪声：高频、不规则，余量差一行都能看出来。
                let hash =
                    (x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663);
                let texture =
                    0.1 + 0.4 * f64::from(hash.wrapping_mul(2_654_435_761) >> 16) / 65_536.0;
                let ramp = if bright {
                    2.4 * (x + y) as f64 / (width + height) as f64
                } else {
                    0.0
                };
                ((texture + ramp) * gain[color] * 65_535.0).min(65_535.0) as u16
            })
        })
        .collect()
}

/// 设计稿第 8.1 节：分带拼出来的结果（像素、尺寸、高光恢复的参数）和整图路径逐位相同。覆盖 4 种 CFA 相位、
/// 8 种方向、OpcodeList2 的 TrimBounds 加奇数的默认裁切原点、带数 1/2/3/7（切点含奇数行、相邻切点）、高光
/// 恢复触发与不触发。
#[test]
fn bands_match_whole_image() {
    let (width, height) = (46, 84);
    let phases = [[0u8, 1, 1, 2], [1, 0, 2, 1], [1, 2, 0, 1], [2, 1, 1, 0]];
    let mut triggered = 0;
    for cfa in phases {
        for orientation in 1..=8u16 {
            for trimmed in [false, true] {
                for bright in [false, true] {
                    let mut dng =
                        Dng::bayer(width, height, band_test_data(width, height, cfa, bright))
                            .tag(tags::ORIENTATION, orientation)
                            .tag(tags::AS_SHOT_NEUTRAL, srationals(&[0.5, 1.0, 0.7]));
                    dng.cfa = Some(cfa);
                    if trimmed {
                        // TrimBounds：上 3、左 1、下 83、右 45（上边是奇数，CFA 相位跟着变）。
                        let trim = Params::default().u32(3).u32(1).u32(83).u32(45).0;
                        dng = dng
                            .opcodes(2, opcode_list(&[(id::TRIM_BOUNDS, false, trim)]))
                            .tag(tags::DEFAULT_CROP_ORIGIN, [3u16, 5])
                            .tag(tags::DEFAULT_CROP_SIZE, [38u16, 71]);
                    }
                    let bayer = prepared(&dng);
                    let rows = bayer.crop_rows();
                    let whole = prepared(&dng).develop_all().unwrap();
                    if whole.highlights.is_some() {
                        triggered += 1;
                    }
                    assert_eq!(
                        whole.highlights.is_some(),
                        bright,
                        "CFA {cfa:?}，方向 {orientation}"
                    );
                    let cut_sets: [Vec<usize>; 4] = [
                        vec![],
                        vec![1],
                        vec![17, 18],
                        vec![3, 4, 21, 36, 37, rows - 2],
                    ];
                    for cuts in cut_sets {
                        let edges: Vec<usize> = [0]
                            .into_iter()
                            .chain(cuts.iter().copied())
                            .chain([rows])
                            .collect();
                        let cores: Vec<_> = edges.windows(2).map(|e| e[0]..e[1]).collect();
                        let banded = bayer.develop_in_bands(&cores).unwrap();
                        let what = format!(
                            "CFA {cfa:?}，方向 {orientation}，裁边 {trimmed}，高光 {bright}，切点 {cuts:?}"
                        );
                        assert_eq!(
                            (banded.width, banded.height),
                            (whole.width, whole.height),
                            "{what}"
                        );
                        assert_eq!(highlight_bits(&banded), highlight_bits(&whole), "{what}");
                        assert!(banded.pixels == whole.pixels, "{what}");
                    }
                }
            }
        }
    }
    assert_eq!(triggered, 4 * 8 * 2);
}

/// 噪声参数在切带之前算，分带和整图是同一份（D-55）。
#[test]
fn bands_carry_the_same_noise() {
    let (width, height) = (640, 512);
    let dng = Dng::bayer(
        width,
        height,
        band_test_data(width, height, [0, 1, 1, 2], false),
    )
    .tag(tags::AS_SHOT_NEUTRAL, srationals(&[0.5, 1.0, 0.7]));
    let bayer = prepared(&dng);
    let banded = bayer.develop_in_bands(&[0..200, 200..512]).unwrap();
    let whole = prepared(&dng).develop_all().unwrap();
    assert!(whole.noise.is_some());
    assert_eq!(banded.noise, whole.noise);
}

/// 切带：每带至少 384 行、切点对齐 64 行、首尾相接盖满；行数不够时少切。
#[test]
fn plan_bands_covers_rows() {
    let (width, height) = (16, 2000);
    let bayer = prepared(&Dng::bayer(width, height, vec![1000; width * height]));
    assert_eq!(bayer.crop_rows(), 2000);
    for bands in [1, 2, 3, 5, 6, 7, 100] {
        let cores = bayer.plan_bands(bands);
        assert_eq!(
            cores.len(),
            bands.min(2000 / super::MIN_BAND_ROWS),
            "{bands} 带"
        );
        assert_eq!(cores[0].start, 0);
        assert_eq!(cores.last().unwrap().end, 2000);
        for pair in cores.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
            assert_eq!(pair[0].end % 64, 0);
        }
        assert!(
            cores.iter().all(|c| c.len() >= super::MIN_BAND_ROWS - 64),
            "{cores:?}"
        );
    }
}

/// FixVignetteRadial 的参数：k₀…k₄、光学中心。
fn vignette_params(k: [f64; 5], center: [f64; 2]) -> Vec<u8> {
    let mut params = Params::default();
    for value in k.into_iter().chain(center) {
        params = params.f64(value);
    }
    params.0
}

/// OpcodeList3 只有暗角校正（或是空列表）时也分带（D-42 补充三第 4 条，2026-12-04 修订）：分带和整图逐位
/// 相同，整图又和老路径（去马赛克 → 整幅执行 OpcodeList3 → 裁切量化 → 高光恢复 → 转向）逐位相同。覆盖 2 种
/// CFA 相位、8 种方向、TrimBounds 与奇数裁切原点、高光恢复触发与不触发、空列表 / 一个 / 两个暗角校正。
#[test]
fn bands_match_whole_image_with_vignette() {
    let (width, height) = (46, 84);
    let lists = [
        opcode_list(&[]),
        opcode_list(&[(
            id::FIX_VIGNETTE_RADIAL,
            false,
            vignette_params([0.3, -0.1, 0.05, 0.0, 0.02], [0.37, 0.62]),
        )]),
        opcode_list(&[
            (
                id::FIX_VIGNETTE_RADIAL,
                true,
                vignette_params([0.2, 0.0, 0.0, 0.0, 0.0], [0.5, 0.5]),
            ),
            (
                id::FIX_VIGNETTE_RADIAL,
                false,
                vignette_params([0.0, 0.4, 0.0, 0.1, 0.0], [0.0, 1.0]),
            ),
        ]),
    ];
    for cfa in [[0u8, 1, 1, 2], [1, 2, 0, 1]] {
        for orientation in 1..=8u16 {
            for trimmed in [false, true] {
                for bright in [false, true] {
                    for (n, list) in lists.iter().enumerate() {
                        let mut dng =
                            Dng::bayer(width, height, band_test_data(width, height, cfa, bright))
                                .tag(tags::ORIENTATION, orientation)
                                .tag(tags::AS_SHOT_NEUTRAL, srationals(&[0.5, 1.0, 0.7]))
                                .opcodes(3, list.clone());
                        dng.cfa = Some(cfa);
                        if trimmed {
                            let trim = Params::default().u32(3).u32(1).u32(83).u32(45).0;
                            dng = dng
                                .opcodes(2, opcode_list(&[(id::TRIM_BOUNDS, false, trim)]))
                                .tag(tags::DEFAULT_CROP_ORIGIN, [3u16, 5])
                                .tag(tags::DEFAULT_CROP_SIZE, [38u16, 71]);
                        }
                        let what = format!(
                            "CFA {cfa:?}，方向 {orientation}，裁边 {trimmed}，高光 {bright}，列表 {n}"
                        );
                        let bayer = prepared(&dng);
                        assert_eq!(bayer.stage3.len(), n, "{what}");

                        // 老路径：整幅去马赛克，照 apply_list 执行 OpcodeList3，再裁切量化 → 恢复 → 转向。
                        let old = {
                            let bayer = prepared(&dng);
                            let white = super::develop::demosaic_white(
                                super::develop::camera_white(&bayer.info.camera),
                            );
                            let mut image = super::demosaic::demosaic(
                                bayer.cfa,
                                bayer.pattern,
                                bayer.trim,
                                white,
                            )
                            .unwrap();
                            let mut trim = bayer.trim;
                            let mut skipped = Vec::new();
                            opcode::apply_list(
                                &mut image,
                                list,
                                Stage::Three,
                                &mut trim,
                                &mut skipped,
                            )
                            .unwrap();
                            super::develop::develop_image(
                                image,
                                bayer.crop,
                                bayer.orientation,
                                bayer.info,
                                true,
                            )
                        };
                        let whole = prepared(&dng).develop_all().unwrap();
                        assert_eq!(highlight_bits(&whole), highlight_bits(&old), "{what}");
                        assert!(whole.pixels == old.pixels, "{what}");
                        if n > 0 && !bright {
                            let plain = {
                                let mut bayer = prepared(&dng);
                                bayer.stage3.clear();
                                bayer.develop_all().unwrap()
                            };
                            assert!(plain.pixels != whole.pixels, "暗角校正没起作用：{what}");
                        }

                        let rows = bayer.crop_rows();
                        for cuts in [vec![], vec![1], vec![3, 4, 21, 36, 37, rows - 2]] {
                            let edges: Vec<usize> = [0]
                                .into_iter()
                                .chain(cuts.iter().copied())
                                .chain([rows])
                                .collect();
                            let cores: Vec<_> = edges.windows(2).map(|e| e[0]..e[1]).collect();
                            let banded = bayer.develop_in_bands(&cores).unwrap();
                            let what = format!("{what}，切点 {cuts:?}");
                            assert_eq!(highlight_bits(&banded), highlight_bits(&whole), "{what}");
                            assert!(banded.pixels == whole.pixels, "{what}");
                        }
                    }
                }
            }
        }
    }
}

/// OpcodeList3 里有几何校正（会挪像素）的照旧整图解完，不分带。
#[test]
fn warp_in_stage3_is_not_banded() {
    let (width, height) = (24, 40);
    let mut warp = Params::default().u32(1);
    for value in [1.0, 0.01, 0.0, 0.0, 0.0, 0.0, 0.5, 0.5] {
        warp = warp.f64(value);
    }
    let dng = Dng::bayer(width, height, vec![1000; width * height]).opcodes(
        3,
        opcode_list(&[
            (
                id::FIX_VIGNETTE_RADIAL,
                false,
                vignette_params([0.1, 0.0, 0.0, 0.0, 0.0], [0.5, 0.5]),
            ),
            (id::WARP_RECTILINEAR, false, warp.0),
        ]),
    );
    let prepared = super::prepare_dng(&RawSource::new_from_slice(&dng.build()), 16_384).unwrap();
    assert!(matches!(prepared, super::Prepared::Finished(_)));
}

/// 索尼 A7M5（ILCE-7M5）与 ARW 6.0（Compression = 32766）回归：相机在 rawler 中已识别且不因
/// 缺失 `"arw6"` 模式被拒，并真正进入 ARW6 解码器（不再命中旧版 `unimplemented!()`）。
#[test]
fn sony_a7m5_arw6_reaches_decoder() {
    let mut buffer = Cursor::new(Vec::new());
    let mut tiff = TiffWriter::new(&mut buffer).unwrap();

    // 写入最小合法的索尼 MakerNote（1 个空项 IFD，按绝对偏移挂载于 ExifIFD）。
    let mut mn = DirectoryWriter::new();
    mn.add_tag(0x0001u16, 0u16);
    let mut mn_bytes = Vec::new();
    mn_bytes.extend_from_slice(&1u16.to_le_bytes());
    mn_bytes.extend_from_slice(&0x0001u16.to_le_bytes());
    mn_bytes.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    mn_bytes.extend_from_slice(&1u32.to_le_bytes());
    mn_bytes.extend_from_slice(&0u32.to_le_bytes());
    mn_bytes.extend_from_slice(&0u32.to_le_bytes());
    let _ = mn;

    let mut exif = DirectoryWriter::new();
    exif.add_tag(0x927Cu16, Value::Undefined(mn_bytes));
    let exif_offset = exif.build(&mut tiff).unwrap();

    let strip_offset = tiff.write_data(&[0u8; 8]).unwrap();
    let mut root = DirectoryWriter::new();
    root.add_tag(tags::MAKE, "SONY");
    root.add_tag(tags::MODEL, "ILCE-7M5");
    root.add_tag(tags::IMAGE_WIDTH, 64u32);
    root.add_tag(tags::IMAGE_LENGTH, 64u32);
    root.add_tag(tags::BITS_PER_SAMPLE, 16u16);
    root.add_tag(tags::COMPRESSION, 32766u16);
    root.add_tag(tags::STRIP_OFFSETS, strip_offset);
    root.add_tag(tags::STRIP_BYTE_COUNTS, 8u32);
    root.add_tag(0x8769u16, exif_offset);
    tiff.build(root).unwrap();

    let bytes = buffer.into_inner();
    let source = RawSource::new_from_slice(&bytes);
    let decoder = rawler::get_decoder(&source).expect("SONY ILCE-7M5 + ARW6 应能建立 ArwDecoder");
    assert!(decoder.raw_metadata(&source, &Default::default()).is_ok());

    // 走完整解码入口时不会因 mode="arw6" 报不支持，且截断码流不会触发 unimplemented!() panic。
    let err = super::decode_bytes(&bytes, "DSC00001.ARW", 16_384)
        .err()
        .expect("截断的合成 ARW6 码流应返回错误");
    assert!(
        !matches!(err, RawError::Unsupported(_)),
        "A7M5 ARW6 不应报不支持相机/子格式，实际：{err}"
    );
    let msg = err.to_string();
    assert!(
        !msg.contains("not implemented"),
        "ARW6 不应再命中 unimplemented!()，实际：{msg}"
    );
}

/// 分带输入坏了（截断、改了标记）时报错，不 panic。
#[test]
fn band_input_is_checked() {
    let (width, height) = (24, 40);
    let bayer = prepared(&Dng::bayer(width, height, vec![1000; width * height]));
    let input = bayer.band_input(0..20);
    assert!(super::develop_band(&input).is_ok());
    assert!(super::develop_band(&input[..input.len() - 4]).is_err());
    let mut tampered = input.clone();
    tampered[0] ^= 1;
    assert!(super::develop_band(&tampered).is_err());
    assert!(super::develop_band(&[]).is_err());
}

/// 本地样张（不进仓库）：分带和整图逐位相同。`KOMO_RAW_SAMPLES` 是一个文本文件，每行一个 RAW 的路径。
/// `cargo test -p komo-raw --release -- --ignored bands_match_whole_on_local_samples --nocapture`
#[test]
#[ignore]
fn bands_match_whole_on_local_samples() {
    let list = std::env::var("KOMO_RAW_SAMPLES").expect("设 KOMO_RAW_SAMPLES");
    let list = std::fs::read_to_string(list).unwrap();
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let path = std::path::Path::new(line);
        let bayer = match super::prepare_file(path, 16_384) {
            Ok(super::Prepared::Bayer(bayer)) => bayer,
            Ok(super::Prepared::Finished(_)) => {
                eprintln!("跳过（整图路径）：{line}");
                continue;
            }
            Err(error) => {
                eprintln!("跳过（{error}）：{line}");
                continue;
            }
        };
        for bands in [6, 4] {
            let cores = bayer.plan_bands(bands);
            let banded = bayer.develop_in_bands(&cores).unwrap();
            let whole = super::decode_file(path, 16_384).unwrap();
            eprintln!(
                "{}×{}，{} 带，恢复 {:?} 个像素：{line}",
                whole.width,
                whole.height,
                cores.len(),
                whole.highlights.as_ref().map(|h| h.pixels)
            );
            assert_eq!(
                (banded.width, banded.height),
                (whole.width, whole.height),
                "{line}"
            );
            assert_eq!(highlight_bits(&banded), highlight_bits(&whole), "{line}");
            assert!(banded.pixels == whole.pixels, "{line}");
        }
    }
}

/// 本地样张（不进仓库）：打印整图解码像素的 SHA-256，改动解码路径前后对比输出是否逐位不变。
/// `KOMO_RAW_SAMPLES=list.txt cargo test -p komo-raw --release -- --ignored decode_hashes_on_local_samples --nocapture`
#[test]
#[ignore]
fn decode_hashes_on_local_samples() {
    use sha2::{Digest, Sha256};
    let list = std::env::var("KOMO_RAW_SAMPLES").expect("设 KOMO_RAW_SAMPLES");
    let list = std::fs::read_to_string(list).unwrap();
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let photo = super::decode_file(std::path::Path::new(line), 16_384).unwrap();
        let digest = Sha256::digest(&photo.pixels);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        println!("{hex} {}×{} {line}", photo.width, photo.height);
    }
}
