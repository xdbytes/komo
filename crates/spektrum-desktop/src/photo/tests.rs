//! TIFF 导入的测试：测试用的 TIFF 都由 tiff 库的编码器在内存里生成，不用外部文件。

use std::io::Cursor;
use std::sync::{OnceLock, mpsc};

use ::tiff::encoder::{Compression, DeflateLevel, TiffEncoder, colortype};
use ::tiff::tags::{Predictor, Tag};
use spektrum_core::input_transform::{Curve, SourceColorSpace};
use spektrum_core::pipeline::Size;

use super::decode::decode_from;
use super::{
    BYTES_PER_PIXEL, ColorModel, ColorSource, ExifData, ImportError, Photo, PixelFormat,
    SampleKind, Unsupported, upload_in_chunks,
};

/// 测试里不限纹理尺寸。
const NO_LIMIT: u32 = u32::MAX;

/// 伪随机的 16 位码值，`width × height × channels` 个。
fn codes(width: u32, height: u32, channels: usize, seed: u32) -> Vec<u16> {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    (0..width as usize * height as usize * channels)
        .map(|_| {
            // xorshift32
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u16
        })
        .collect()
}

/// 解码结果里第 `index` 个像素的 R、G、B、A。
fn pixel(pixels: &[u8], index: usize) -> [u16; 4] {
    let bytes = &pixels[index * BYTES_PER_PIXEL..(index + 1) * BYTES_PER_PIXEL];
    [0, 1, 2, 3].map(|channel| u16::from_ne_bytes([bytes[channel * 2], bytes[channel * 2 + 1]]))
}

/// 一张交错存放的 16 位 RGB TIFF，可以加 ICC 配置和方向标签，可以压缩。
fn rgb16_tiff(
    width: u32,
    height: u32,
    data: &[u16],
    icc: Option<&[u8]>,
    orientation: Option<u16>,
    compression: Compression,
) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let mut tiff = TiffEncoder::new(&mut bytes)
        .unwrap()
        .with_compression(compression)
        .with_predictor(if compression == Compression::Uncompressed {
            Predictor::None
        } else {
            Predictor::Horizontal
        });
    let mut image = tiff.new_image::<colortype::RGB16>(width, height).unwrap();
    if let Some(icc) = icc {
        image.encoder().write_tag(Tag::IccProfile, icc).unwrap();
    }
    if let Some(orientation) = orientation {
        image
            .encoder()
            .write_tag(Tag::Orientation, orientation)
            .unwrap();
    }
    image.write_data(data).unwrap();
    bytes.into_inner()
}

/// 手写目录项的 TIFF：只有一个条带（分通道时每个通道一个条带），不压缩。
/// 用来造编码器不直接支持的写法：分通道存放、有符号整数、16 位浮点。
struct RawTiff {
    width: u32,
    height: u32,
    photometric: u16,
    bits: u16,
    sample_format: u16,
    samples: u16,
    planar: bool,
}

impl RawTiff {
    fn rgb16() -> Self {
        Self {
            width: 5,
            height: 3,
            photometric: 2,
            bits: 16,
            sample_format: 1,
            samples: 3,
            planar: false,
        }
    }

    /// `data` 交错时按像素排，分通道时依次是各通道的整幅平面。
    fn encode(&self, data: &[u16]) -> Vec<u8> {
        let samples = usize::from(self.samples);
        let plane = (self.width * self.height) as usize;
        assert_eq!(data.len(), plane * samples);
        let mut bytes = Cursor::new(Vec::new());
        let mut tiff = TiffEncoder::new(&mut bytes).unwrap();
        let mut directory = tiff.image_directory().unwrap();
        let strips: Vec<&[u16]> = if self.planar {
            data.chunks(plane).collect()
        } else {
            vec![data]
        };
        let mut offsets = Vec::new();
        let mut counts = Vec::new();
        for strip in strips {
            offsets.push(u32::try_from(directory.write_data(strip).unwrap()).unwrap());
            counts.push(u32::try_from(strip.len() * 2).unwrap());
        }
        directory.write_tag(Tag::ImageWidth, self.width).unwrap();
        directory.write_tag(Tag::ImageLength, self.height).unwrap();
        directory
            .write_tag(Tag::BitsPerSample, &vec![self.bits; samples][..])
            .unwrap();
        directory.write_tag(Tag::Compression, 1u16).unwrap();
        directory
            .write_tag(Tag::PhotometricInterpretation, self.photometric)
            .unwrap();
        directory
            .write_tag(Tag::StripOffsets, &offsets[..])
            .unwrap();
        directory
            .write_tag(Tag::SamplesPerPixel, self.samples)
            .unwrap();
        directory.write_tag(Tag::RowsPerStrip, self.height).unwrap();
        directory
            .write_tag(Tag::StripByteCounts, &counts[..])
            .unwrap();
        directory
            .write_tag(
                Tag::PlanarConfiguration,
                if self.planar { 2u16 } else { 1u16 },
            )
            .unwrap();
        directory
            .write_tag(Tag::SampleFormat, &vec![self.sample_format; samples][..])
            .unwrap();
        directory.finish().unwrap();
        bytes.into_inner()
    }
}

fn decode(bytes: Vec<u8>) -> Result<super::decode::Decoded, ImportError> {
    decode_from(Cursor::new(bytes), NO_LIMIT)
}

/// 解码出来的每个像素都是原来的 R、G、B，A 是 65535。`data` 每像素 `channels` 个采样。
fn assert_same_rgb(pixels: &[u8], data: &[u16], channels: usize) {
    let count = data.len() / channels;
    assert_eq!(pixels.len(), count * BYTES_PER_PIXEL);
    for index in 0..count {
        let base = index * channels;
        let expected = [data[base], data[base + 1], data[base + 2], u16::MAX];
        assert_eq!(pixel(pixels, index), expected, "第 {index} 个像素");
    }
}

#[test]
fn decodes_interleaved_rgb16() {
    let (width, height) = (7, 5);
    let data = codes(width, height, 3, 1);
    let decoded = decode(rgb16_tiff(
        width,
        height,
        &data,
        None,
        None,
        Compression::Uncompressed,
    ))
    .unwrap();
    assert_eq!(decoded.size, Size::new(width, height));
    assert!(decoded.icc.is_none());
    assert_same_rgb(&decoded.pixels, &data, 3);
}

#[test]
fn decodes_lzw_and_deflate_with_predictor() {
    let (width, height) = (33, 17);
    let data = codes(width, height, 3, 2);
    for compression in [
        Compression::Lzw,
        Compression::Deflate(DeflateLevel::default()),
        Compression::Packbits,
    ] {
        let decoded = decode(rgb16_tiff(width, height, &data, None, None, compression)).unwrap();
        assert_same_rgb(&decoded.pixels, &data, 3);
    }
}

#[test]
fn ignores_alpha() {
    let (width, height) = (6, 4);
    let data = codes(width, height, 4, 3);
    let mut bytes = Cursor::new(Vec::new());
    TiffEncoder::new(&mut bytes)
        .unwrap()
        .write_image::<colortype::RGBA16>(width, height, &data)
        .unwrap();
    let decoded = decode(bytes.into_inner()).unwrap();
    assert_same_rgb(&decoded.pixels, &data, 4);
}

#[test]
fn decodes_planar_rgb16() {
    let raw = RawTiff {
        planar: true,
        ..RawTiff::rgb16()
    };
    let planes = codes(raw.width, raw.height, 3, 4);
    let decoded = decode(raw.encode(&planes)).unwrap();
    let plane = (raw.width * raw.height) as usize;
    let interleaved: Vec<u16> = (0..plane)
        .flat_map(|at| [planes[at], planes[plane + at], planes[2 * plane + at]])
        .collect();
    assert_same_rgb(&decoded.pixels, &interleaved, 3);
}

/// 存储的 3×2 图是
///
/// ```text
/// a b c
/// d e f
/// ```
///
/// 每种方向转正以后应该是什么样（TIFF 6.0 第 8 部分 Orientation：第 0 行、第 0 列在画面的哪一边）。
#[test]
fn applies_orientation() {
    let (a, b, c, d, e, f) = (1, 2, 3, 4, 5, 6);
    let stored = [a, b, c, d, e, f];
    let cases: [(u16, (u32, u32), [u16; 6]); 8] = [
        (1, (3, 2), [a, b, c, d, e, f]),
        (2, (3, 2), [c, b, a, f, e, d]),
        (3, (3, 2), [f, e, d, c, b, a]),
        (4, (3, 2), [d, e, f, a, b, c]),
        (5, (2, 3), [a, d, b, e, c, f]),
        // 6：顺时针转 90°。
        (6, (2, 3), [d, a, e, b, f, c]),
        (7, (2, 3), [f, c, e, b, d, a]),
        // 8：逆时针转 90°。
        (8, (2, 3), [c, f, b, e, a, d]),
    ];
    for (orientation, (width, height), expected) in cases {
        // 每个像素的 R、G、B 都填同一个标记值。
        let data: Vec<u16> = stored.iter().flat_map(|&v| [v, v, v]).collect();
        let decoded = decode(rgb16_tiff(
            3,
            2,
            &data,
            None,
            Some(orientation),
            Compression::Uncompressed,
        ))
        .unwrap();
        assert_eq!(decoded.size, Size::new(width, height), "方向 {orientation}");
        let got: Vec<u16> = (0..6).map(|i| pixel(&decoded.pixels, i)[0]).collect();
        assert_eq!(got, expected, "方向 {orientation}");
    }
}

/// 最小的矩阵/TRC 模型 ICC 配置（ICC.1:2022 第 7 节）：三个原色列和三条 γ 曲线（共用一段数据）。
fn matrix_trc_icc(gamma_u8_fixed8: u16) -> Vec<u8> {
    let s15 = |value: f64| ((value * 65536.0).round() as i32).to_be_bytes();
    let xyz = |column: [f64; 3]| {
        let mut data = b"XYZ \0\0\0\0".to_vec();
        for value in column {
            data.extend_from_slice(&s15(value));
        }
        data
    };
    let mut curve = b"curv\0\0\0\0".to_vec();
    curve.extend_from_slice(&1u32.to_be_bytes());
    curve.extend_from_slice(&gamma_u8_fixed8.to_be_bytes());
    curve.extend_from_slice(&[0, 0]);

    // Adobe RGB 的原色列（适应到 D50 以后，取四位小数）。
    let columns = [
        [0.6097, 0.3111, 0.0195],
        [0.2053, 0.6257, 0.0609],
        [0.1492, 0.0632, 0.7446],
    ];
    let tags: [(&[u8; 4], usize); 6] = [
        (b"rXYZ", 0),
        (b"gXYZ", 1),
        (b"bXYZ", 2),
        (b"rTRC", 3),
        (b"gTRC", 3),
        (b"bTRC", 3),
    ];
    let blocks = [xyz(columns[0]), xyz(columns[1]), xyz(columns[2]), curve];
    let table_end = 128 + 4 + tags.len() * 12;
    let mut offsets = Vec::new();
    let mut offset = table_end;
    for block in &blocks {
        offsets.push(offset);
        offset += block.len();
    }

    let mut icc = vec![0u8; 128];
    icc[0..4].copy_from_slice(&(offset as u32).to_be_bytes());
    icc[8] = 2;
    icc[12..16].copy_from_slice(b"mntr");
    icc[16..20].copy_from_slice(b"RGB ");
    icc[20..24].copy_from_slice(b"XYZ ");
    icc[36..40].copy_from_slice(b"acsp");
    icc.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    for (signature, block) in tags {
        icc.extend_from_slice(signature);
        icc.extend_from_slice(&(offsets[block] as u32).to_be_bytes());
        icc.extend_from_slice(&(blocks[block].len() as u32).to_be_bytes());
    }
    for block in &blocks {
        icc.extend_from_slice(block);
    }
    icc
}

/// 写进文件的临时 TIFF，测完删掉。
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let path =
            std::env::temp_dir().join(format!("spektrum-test-{}-{name}.tif", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn embedded_icc_goes_to_the_engine_unchanged() {
    let icc = matrix_trc_icc(563); // γ = 563/256，Adobe RGB 的写法
    let data = codes(4, 3, 3, 5);
    let file = TempFile::new(
        "icc",
        &rgb16_tiff(4, 3, &data, Some(&icc), None, Compression::Uncompressed),
    );
    let photo = Photo::open(&file.0, NO_LIMIT).unwrap();
    assert_eq!(photo.color_source, ColorSource::Embedded);
    assert_eq!(photo.color_space, SourceColorSpace::from_icc(&icc).unwrap());
    assert_eq!(photo.color_space.curves()[0], Curve::Gamma(563.0 / 256.0));
    assert_eq!(photo.path, file.0);
    assert_eq!(photo.size, Size::new(4, 3));
}

#[test]
fn without_icc_assumes_srgb() {
    let data = codes(4, 3, 3, 6);
    let file = TempFile::new(
        "no-icc",
        &rgb16_tiff(4, 3, &data, None, None, Compression::Uncompressed),
    );
    let photo = Photo::open(&file.0, NO_LIMIT).unwrap();
    assert_eq!(photo.color_source, ColorSource::AssumedSrgb);
    assert_eq!(photo.color_space, SourceColorSpace::srgb());
}

#[test]
fn unusable_icc_is_an_error() {
    let mut icc = matrix_trc_icc(563);
    icc[16..20].copy_from_slice(b"GRAY");
    let data = codes(4, 3, 3, 7);
    let file = TempFile::new(
        "bad-icc",
        &rgb16_tiff(4, 3, &data, Some(&icc), None, Compression::Uncompressed),
    );
    let error = Photo::open(&file.0, NO_LIMIT).err().unwrap();
    assert!(matches!(error, ImportError::Icc(_)), "{error:?}");
}

#[test]
fn rejects_other_pixel_formats() {
    let unsupported = |bytes: Vec<u8>| match decode(bytes) {
        Err(ImportError::Unsupported(what)) => what,
        other => panic!("应该打不开，结果是 {:?}", other.map(|d| d.size)),
    };

    // 8 位无符号整数 RGB TIFF 现在已支持（IN-03），验证能正常解码为 Rgba8。
    let mut bytes8 = Cursor::new(Vec::new());
    TiffEncoder::new(&mut bytes8)
        .unwrap()
        .write_image::<colortype::RGB8>(2, 2, &[10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120])
        .unwrap();
    let decoded8 = decode(bytes8.into_inner()).unwrap();
    assert_eq!(decoded8.size, Size::new(2, 2));
    assert_eq!(decoded8.pixel_format, PixelFormat::Rgba8);
    assert_eq!(&decoded8.pixels[..4], &[10, 20, 30, 255]);

    let mut bytes = Cursor::new(Vec::new());
    TiffEncoder::new(&mut bytes)
        .unwrap()
        .write_image::<colortype::Gray16>(2, 2, &[0u16; 4])
        .unwrap();
    assert_eq!(
        unsupported(bytes.into_inner()),
        Unsupported::ColorModel(ColorModel::Gray)
    );

    let mut bytes = Cursor::new(Vec::new());
    TiffEncoder::new(&mut bytes)
        .unwrap()
        .write_image::<colortype::CMYK16>(2, 2, &[0u16; 16])
        .unwrap();
    assert_eq!(
        unsupported(bytes.into_inner()),
        Unsupported::ColorModel(ColorModel::Cmyk)
    );

    let mut bytes = Cursor::new(Vec::new());
    TiffEncoder::new(&mut bytes)
        .unwrap()
        .write_image::<colortype::RGB32Float>(2, 2, &[0f32; 12])
        .unwrap();
    assert_eq!(unsupported(bytes.into_inner()), Unsupported::BitDepth(32));

    for (format, kind) in [(2, SampleKind::SignedInteger), (3, SampleKind::Float)] {
        let raw = RawTiff {
            sample_format: format,
            ..RawTiff::rgb16()
        };
        let data = codes(raw.width, raw.height, 3, 8);
        assert_eq!(
            unsupported(raw.encode(&data)),
            Unsupported::SampleFormat(kind)
        );
    }
}

#[test]
fn rejects_photos_larger_than_the_gpu_allows() {
    let data = codes(5, 3, 3, 9);
    let bytes = rgb16_tiff(5, 3, &data, None, None, Compression::Uncompressed);
    assert!(decode_from(Cursor::new(bytes.clone()), 5).is_ok());
    match decode_from(Cursor::new(bytes), 4) {
        Err(ImportError::TooLarge { size, max }) => {
            assert_eq!((size, max), (Size::new(5, 3), 4));
        }
        other => panic!("应该太大，结果是 {:?}", other.map(|d| d.size)),
    }
}

#[test]
fn rejects_non_tiff_and_truncated_files() {
    assert!(matches!(
        decode(b"not a tiff at all".to_vec()),
        Err(ImportError::NotTiff)
    ));

    let data = codes(16, 16, 3, 10);
    let bytes = rgb16_tiff(16, 16, &data, None, None, Compression::Uncompressed);
    // 编码器先写像素，目录在最后；截掉开头以后的大部分，目录就读不到了。
    let truncated = bytes[..bytes.len() / 2].to_vec();
    assert!(matches!(
        decode(truncated),
        Err(ImportError::Malformed(_) | ImportError::Io(_))
    ));
}

/// 测试用的 GPU：按 wgpu 的环境变量挑（`WGPU_BACKEND`、`WGPU_ADAPTER_NAME`）。没有 GPU 时跳过，
/// 设 `SPEKTRUM_REQUIRE_GPU=1` 改为失败（和引擎的测试同一个约定，见 AGENTS.md）。
fn test_gpu() -> Option<&'static (wgpu::Device, wgpu::Queue)> {
    static GPU: OnceLock<Result<(wgpu::Device, wgpu::Queue), String>> = OnceLock::new();
    let gpu = GPU.get_or_init(|| {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
            &instance, None,
        ))
        .map_err(|error| format!("没有可用的 GPU 适配器：{error}"))?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|error| format!("创建设备失败：{error}"))
    });
    match gpu {
        Ok(gpu) => Some(gpu),
        Err(error) if std::env::var_os("SPEKTRUM_REQUIRE_GPU").is_some_and(|v| v == "1") => {
            panic!("SPEKTRUM_REQUIRE_GPU=1，但拿不到 GPU：{error}")
        }
        Err(error) => {
            eprintln!("跳过 GPU 测试：{error}");
            None
        }
    }
}

/// 分段上传以后读回来，逐字节和原来的像素相同；最后一段不满也对。
#[test]
fn upload_in_chunks_round_trips() {
    let Some((device, queue)) = test_gpu() else {
        return;
    };
    // 每行 37 × 8 = 296 字节；每段 3 行，11 行分 4 段，最后一段 2 行。
    let (width, height) = (37u32, 11u32);
    let data = codes(width, height, 3, 11);
    let photo = Photo {
        path: "upload-test.tif".into(),
        size: Size::new(width, height),
        pixels: decode(rgb16_tiff(
            width,
            height,
            &data,
            None,
            None,
            Compression::Uncompressed,
        ))
        .unwrap()
        .pixels,
        pixel_format: PixelFormat::Rgba16,
        is_8bit: false,
        color_space: SourceColorSpace::srgb(),
        color_source: ColorSource::AssumedSrgb,
        exif: ExifData::default(),
    };
    let row_bytes = width as usize * BYTES_PER_PIXEL;
    let texture = upload_in_chunks(device, queue, &photo, 3 * row_bytes);
    assert_eq!(
        texture.format(),
        spektrum_core::input_transform::INPUT_FORMAT
    );

    let padded = (row_bytes as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("upload-test-readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    let (sender, receiver) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        sender.send(result).unwrap();
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receiver.recv().unwrap().unwrap();
    let mapped = buffer.get_mapped_range(..).unwrap();
    for (row, padded_row) in mapped.chunks(padded as usize).enumerate() {
        assert_eq!(
            &padded_row[..row_bytes],
            &photo.pixels[row * row_bytes..(row + 1) * row_bytes],
            "第 {row} 行"
        );
    }
}

/// 8 位照片分段上传使用 `Rgba8Uint`，读回逐字节一致。
#[test]
fn upload_in_chunks_8bit_round_trips() {
    let Some((device, queue)) = test_gpu() else {
        return;
    };
    let (width, height) = (37u32, 11u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for i in 0..(width * height) {
        pixels.push((i % 256) as u8);
        pixels.push(((i * 3) % 256) as u8);
        pixels.push(((i * 7) % 256) as u8);
        pixels.push(255);
    }
    let photo = Photo {
        path: "upload-8bit.jpg".into(),
        size: Size::new(width, height),
        pixels,
        pixel_format: PixelFormat::Rgba8,
        is_8bit: true,
        color_space: SourceColorSpace::srgb(),
        color_source: ColorSource::AssumedSrgb,
        exif: ExifData::default(),
    };
    let row_bytes = width as usize * PixelFormat::Rgba8.bytes_per_pixel();
    let texture = upload_in_chunks(device, queue, &photo, 3 * row_bytes);
    assert_eq!(
        texture.format(),
        spektrum_core::input_transform::INPUT_FORMAT_8
    );

    let padded = (row_bytes as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("upload-8bit-readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    let (sender, receiver) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        sender.send(result).unwrap();
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receiver.recv().unwrap().unwrap();
    let mapped = buffer.get_mapped_range(..).unwrap();
    for (row, padded_row) in mapped.chunks(padded as usize).enumerate() {
        assert_eq!(
            &padded_row[..row_bytes],
            &photo.pixels[row * row_bytes..(row + 1) * row_bytes],
            "第 {row} 行"
        );
    }
}

#[test]
fn decodes_jpeg_with_icc_exif_and_orientation() {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    use spektrum_core::export_encode::ExportSpace;

    let icc = spektrum_core::export_encode::icc_profile(ExportSpace::DisplayP3);
    // 构造一个 Orientation = 6 且带 Make="Sony" 的 EXIF TIFF 块。
    let mut exif_bytes = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut exif_bytes).unwrap();
        let mut dir = tiff.image_directory().unwrap();
        dir.write_tag(Tag::Make, "Sony").unwrap();
        dir.write_tag(Tag::Orientation, 6u16).unwrap();
        dir.finish().unwrap();
    }

    let mut jpg = Vec::new();
    {
        let mut enc = JpegEncoder::new_with_quality(&mut jpg, 95);
        enc.set_icc_profile(icc.clone()).unwrap();
        enc.set_exif_metadata(exif_bytes.into_inner()).unwrap();
        let rgb = vec![120u8; 6 * 4 * 3];
        enc.write_image(&rgb, 6, 4, ExtendedColorType::Rgb8)
            .unwrap();
    }

    let path = std::env::temp_dir().join(format!("spektrum-test-{}-rot.jpg", std::process::id()));
    std::fs::write(&path, &jpg).unwrap();
    let photo = Photo::open(&path, NO_LIMIT).unwrap();
    let _ = std::fs::remove_file(&path);

    // Orientation = 6 顺时针旋转 90°，6×4 变为 4×6。
    assert_eq!(photo.size, Size::new(4, 6));
    assert_eq!(photo.pixel_format, PixelFormat::Rgba8);
    assert!(photo.is_8bit);
    assert_eq!(photo.color_source, ColorSource::Embedded);
    assert_eq!(photo.color_space, SourceColorSpace::from_icc(&icc).unwrap());
    assert_eq!(photo.exif.make.as_deref(), Some("Sony"));
}

#[test]
fn decodes_png_8bit_and_16bit_with_iccp_and_exif() {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    use spektrum_core::export_encode::ExportSpace;

    // 1. 8 位 RGBA PNG，带压缩 iCCP（Display P3）和 eXIf 块。
    let icc = spektrum_core::export_encode::icc_profile(ExportSpace::DisplayP3);
    let exif_block = super::exif::build_exif_tiff_block(
        &ExifData {
            make: Some("Fujifilm".into()),
            iso_speed_ratings: Some(800),
            ..ExifData::default()
        },
        "Test",
        "Desc",
    );
    let mut png8 = Vec::new();
    {
        let mut enc = PngEncoder::new(&mut png8);
        enc.set_icc_profile(icc.clone()).unwrap();
        enc.set_exif_metadata(exif_block).unwrap();
        let rgba: Vec<u8> = (0..6u8)
            .flat_map(|i| [i * 10, i * 20, i * 30, 128])
            .collect();
        enc.write_image(&rgba, 3, 2, ExtendedColorType::Rgba8)
            .unwrap();
    }
    let path8 = std::env::temp_dir().join(format!("spektrum-test-{}-8.png", std::process::id()));
    std::fs::write(&path8, &png8).unwrap();
    let photo8 = Photo::open(&path8, NO_LIMIT).unwrap();
    let _ = std::fs::remove_file(&path8);

    assert_eq!(photo8.size, Size::new(3, 2));
    assert_eq!(photo8.pixel_format, PixelFormat::Rgba8);
    assert!(photo8.is_8bit);
    assert_eq!(photo8.color_source, ColorSource::Embedded);
    assert_eq!(
        photo8.color_space,
        SourceColorSpace::from_icc(&icc).unwrap()
    );
    assert_eq!(photo8.exif.make.as_deref(), Some("Fujifilm"));
    assert_eq!(photo8.exif.iso_speed_ratings, Some(800));
    assert_eq!(&photo8.pixels[4..8], &[10, 20, 30, 255]);

    // 2. 16 位 RGB PNG，无 ICC（回退 sRGB，保持 16 位精度）。
    let samples16: [u16; 12] = [
        0, 1000, 65535, 12345, 23456, 34567, 1, 2, 3, 50000, 40000, 30000,
    ];
    let mut png16 = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png16, 2, 2);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Sixteen);
        let mut writer = enc.write_header().unwrap();
        let be: Vec<u8> = samples16.iter().flat_map(|v| v.to_be_bytes()).collect();
        writer.write_image_data(&be).unwrap();
    }
    let path16 = std::env::temp_dir().join(format!("spektrum-test-{}-16.png", std::process::id()));
    std::fs::write(&path16, &png16).unwrap();
    let photo16 = Photo::open(&path16, NO_LIMIT).unwrap();
    let _ = std::fs::remove_file(&path16);

    assert_eq!(photo16.size, Size::new(2, 2));
    assert_eq!(photo16.pixel_format, PixelFormat::Rgba16);
    assert!(!photo16.is_8bit);
    assert_eq!(photo16.color_source, ColorSource::AssumedSrgb);
    assert_same_rgb(&photo16.pixels, &samples16, 3);
}
