//! 成品导出链路（OUT-01，D-36 第 7 条及补充三）：
//! - 调用引擎 `chain::export_scheduler` + `Scheduler::render_tiled`（`1024×1024` 分块，块间检查取消）；
//! - 写出 JPEG 8 位（质量 50–100 可调、默认 95；支持 sRGB / Display P3）或 TIFF 16 位（无损 Deflate + 水平预测；
//!   支持 sRGB / Display P3 / Adobe RGB）；
//! - 嵌入引擎自生成的 ICC.1:2022 Matrix-TRC ICC 配置文件；
//! - 保留原图 EXIF（含 GPS，导出像素已转正故固定 `Orientation = 1`），写入 `Software` 与所用胶片/相纸名。

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use anyhow::{Context as _, Result, bail};
use komo_core::border;
use komo_core::chain::{self, EXPORT_TILE_SIZE};
use komo_core::date_stamp::CaptureDateTime;
use komo_core::edit::EditState;
use komo_core::export_encode::ExportSpace;
use komo_core::film::FilmLibrary;
use komo_core::input_transform::SourceColorSpace;
use komo_core::pipeline::{Gpu, Size};
use komo_core::schedule::{RequestClock, TiledTile};

use komo_photo::ExifData;
pub use komo_photo::ExportFormat;

/// 一次成品导出请求。
#[derive(Clone, Debug)]
pub struct ExportRequest {
    pub format: ExportFormat,
    pub space: ExportSpace,
    /// JPEG 8 位导出质量（50–100，默认 95；TIFF 16 位无损时忽略）。
    pub jpeg_quality: u8,
    pub output_path: PathBuf,
    pub state: EditState,
    pub film_name: String,
    /// 印放介质名称；彩色正片（反转片）直扫时为 `None`，EXIF 不写印放字段。
    pub paper_name: Option<String>,
    pub exif: ExifData,
    /// 照片像素指纹（用于胶片边框帧号、DX 码与手锉毛边全自动确定性生成）。
    pub photo_seed: u32,
}

/// 导出进度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportProgress {
    pub completed_tiles: u32,
    pub total_tiles: u32,
}

/// 导出结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportOutcome {
    Completed,
    Cancelled,
}

/// 校验导出请求合法性并执行分块 GPU 渲染与写文件（默认块大小 `EXPORT_TILE_SIZE = 1024`）。
#[allow(clippy::too_many_arguments)]
pub fn export_photo(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    library: Arc<FilmLibrary>,
    photo_texture: wgpu::Texture,
    color_space: &SourceColorSpace,
    request: &ExportRequest,
    cancel_clock: &RequestClock,
    on_progress: impl FnMut(ExportProgress),
) -> Result<ExportOutcome> {
    export_photo_with_tile_size(
        device,
        queue,
        library,
        photo_texture,
        color_space,
        request,
        EXPORT_TILE_SIZE,
        cancel_clock,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_photo_with_tile_size(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    library: Arc<FilmLibrary>,
    photo_texture: wgpu::Texture,
    color_space: &SourceColorSpace,
    request: &ExportRequest,
    tile_size: u32,
    cancel_clock: &RequestClock,
    mut on_progress: impl FnMut(ExportProgress),
) -> Result<ExportOutcome> {
    if !request.format.supports_space(request.space) {
        bail!(
            "{:?} 导出不支持 {:?} 色彩空间",
            request.format,
            request.space
        );
    }

    let photo_size = Size::new(photo_texture.width(), photo_texture.height());
    let effective_size = request.state.composition.effective_size(photo_size);
    let full_size = border::compute_layout(effective_size, &request.state.border).canvas_size;
    let depth = request.format.bit_depth();
    let mut scheduler = chain::export_scheduler(device, library, request.space, depth);
    let gpu = Gpu { device, queue };
    scheduler.set_photo(gpu, photo_texture, color_space);
    scheduler.set_photo_seed(request.photo_seed);
    scheduler.set_capture_time(CaptureDateTime::from_exif_fields(
        request.exif.date_time_original.as_deref(),
        request.exif.offset_time_original.as_deref(),
    ));

    let seq = cancel_clock.issue();
    let total_tiles = full_size.width.div_ceil(tile_size) * full_size.height.div_ceil(tile_size);
    let mut completed_tiles = 0u32;

    match request.format {
        ExportFormat::Jpeg8 => {
            let mut rgb = vec![0u8; full_size.width as usize * full_size.height as usize * 3];
            let finished = scheduler.render_tiled(
                gpu,
                seq,
                &request.state,
                full_size,
                tile_size,
                cancel_clock,
                |tile| {
                    read_tile_rgb8(device, queue, tile, full_size.width, &mut rgb);
                    completed_tiles += 1;
                    on_progress(ExportProgress {
                        completed_tiles,
                        total_tiles,
                    });
                },
            );
            if !finished {
                return Ok(ExportOutcome::Cancelled);
            }
            write_jpeg_file(
                &request.output_path,
                full_size,
                &rgb,
                request.space,
                request.jpeg_quality,
                &request.exif,
                &request.film_name,
                request.paper_name.as_deref(),
            )?;
        }
        ExportFormat::Tiff16 => {
            let mut rgb = vec![0u16; full_size.width as usize * full_size.height as usize * 3];
            let finished = scheduler.render_tiled(
                gpu,
                seq,
                &request.state,
                full_size,
                tile_size,
                cancel_clock,
                |tile| {
                    read_tile_rgb16(device, queue, tile, full_size.width, &mut rgb);
                    completed_tiles += 1;
                    on_progress(ExportProgress {
                        completed_tiles,
                        total_tiles,
                    });
                },
            );
            if !finished {
                return Ok(ExportOutcome::Cancelled);
            }
            write_tiff16_file(
                &request.output_path,
                full_size,
                &rgb,
                request.space,
                &request.exif,
                &request.film_name,
                request.paper_name.as_deref(),
            )?;
        }
    }

    Ok(ExportOutcome::Completed)
}

fn read_tile_bytes(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tile: &TiledTile,
    bytes_per_pixel: u32,
) -> (Vec<u8>, usize, usize) {
    let w = tile.core_size.width;
    let h = tile.core_size.height;
    let tight_row = (w * bytes_per_pixel) as usize;
    let padded_row = (w * bytes_per_pixel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("export-tile-readback"),
        size: u64::from(padded_row) * u64::from(h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("export-tile-copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tile.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: tile.core_offset[0],
                y: tile.core_offset[1],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let sub = queue.submit([encoder.finish()]);
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: Some(sub),
        timeout: None,
    });

    let (tx, rx) = mpsc::channel();
    staging.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("导出读回回调未触发")
        .expect("导出读回缓冲映射失败");
    let bytes = staging
        .slice(..)
        .get_mapped_range()
        .expect("读取导出映射内存失败")
        .to_vec();
    staging.unmap();
    (bytes, padded_row as usize, tight_row)
}

fn read_tile_rgb8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tile: &TiledTile,
    full_width: u32,
    dst: &mut [u8],
) {
    let (bytes, padded_row, _) = read_tile_bytes(device, queue, tile, 4);
    komo_photo::unpack_rgba8_tile_to_rgb8(
        &bytes,
        padded_row,
        tile.origin,
        tile.core_size,
        full_width,
        dst,
    );
}

fn read_tile_rgb16(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tile: &TiledTile,
    full_width: u32,
    dst: &mut [u16],
) {
    let (bytes, padded_row, _) = read_tile_bytes(device, queue, tile, 8);
    komo_photo::unpack_rgba16_tile_to_rgb16(
        &bytes,
        padded_row,
        tile.origin,
        tile.core_size,
        full_width,
        dst,
    );
}

/// 写出 JPEG 8 位（质量 50–100，默认 95），嵌入生成 ICC 与合并 EXIF（先写临时文件再原子改名）。
#[allow(clippy::too_many_arguments)]
pub fn write_jpeg_file(
    path: &Path,
    size: Size,
    rgb8: &[u8],
    space: ExportSpace,
    quality: u8,
    exif: &ExifData,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<()> {
    write_atomic(path, |file| {
        let writer = BufWriter::new(file);
        komo_photo::encode_jpeg_to_writer(
            writer,
            size,
            rgb8,
            space,
            quality,
            exif,
            env!("CARGO_PKG_VERSION"),
            film_name,
            paper_name,
        )
        .map_err(anyhow::Error::from)
    })
}

/// 写出 TIFF 16 位（无损 Deflate + 水平预测），嵌入生成 ICC 与合并 EXIF（先写临时文件再原子改名）。
pub fn write_tiff16_file(
    path: &Path,
    size: Size,
    rgb16: &[u16],
    space: ExportSpace,
    exif: &ExifData,
    film_name: &str,
    paper_name: Option<&str>,
) -> Result<()> {
    write_atomic(path, |file| {
        let writer = BufWriter::new(file);
        komo_photo::encode_tiff16_to_writer(
            writer,
            size,
            rgb16,
            space,
            exif,
            env!("CARGO_PKG_VERSION"),
            film_name,
            paper_name,
        )
        .map_err(anyhow::Error::from)
    })
}

fn write_atomic(path: &Path, write_fn: impl FnOnce(File) -> Result<()>) -> Result<()> {
    let tmp = path.with_extension(format!(
        "{}.komo-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("out")
    ));
    let file =
        File::create(&tmp).with_context(|| format!("创建临时文件失败：{}", tmp.display()))?;
    if let Err(error) = write_fn(file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存导出文件失败：{}", path.display())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use komo_core::export_encode::ExportSpace;
    use komo_core::input_transform::SourceColorSpace;
    use komo_core::pipeline::Size;

    use super::{ExportFormat, write_jpeg_file, write_tiff16_file};
    use crate::photo::exif::{ExifData, ExifGps};
    use crate::photo::{ColorSource, Photo, PixelFormat};

    fn sample_exif() -> ExifData {
        ExifData {
            make: Some("Canon".into()),
            model: Some("EOS 5D Mark III".into()),
            artist: Some("Tester".into()),
            date_time_original: Some("2026:11:24 12:34:56".into()),
            exposure_time: Some((1, 500)),
            f_number: Some((20, 10)),
            iso_speed_ratings: Some(200),
            focal_length: Some((35, 1)),
            gps: Some(ExifGps {
                version_id: Some([2, 3, 0, 0]),
                latitude_ref: Some("N".into()),
                latitude: Some([(31, 1), (13, 1), (4900, 100)]),
                longitude_ref: Some("E".into()),
                longitude: Some([(121, 1), (28, 1), (2500, 100)]),
                ..ExifGps::default()
            }),
            ..ExifData::default()
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("komo-export-{}-{name}", std::process::id()))
    }

    #[test]
    fn jpeg_export_round_trips_icc_and_exif() {
        let path = temp_path("p3.jpg");
        let size = Size::new(32, 24);
        let rgb8: Vec<u8> = (0..(size.width * size.height * 3) as usize)
            .map(|i| ((i * 7) % 256) as u8)
            .collect();
        let exif = sample_exif();
        write_jpeg_file(
            &path,
            size,
            &rgb8,
            ExportSpace::DisplayP3,
            komo_photo::JPEG_QUALITY,
            &exif,
            "Kodak Portra 400",
            Some("Kodak Portra Endura"),
        )
        .unwrap();

        let opened = Photo::open(&path, 16_384).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(opened.size, size);
        assert_eq!(opened.pixel_format, PixelFormat::Rgba8);
        assert!(opened.is_8bit);
        assert_eq!(opened.color_source, ColorSource::Embedded);
        assert_eq!(
            opened.color_space,
            SourceColorSpace::from_icc(&komo_core::export_encode::icc_profile(
                ExportSpace::DisplayP3
            ))
            .unwrap()
        );
        assert_eq!(opened.exif.make, exif.make);
        assert_eq!(opened.exif.model, exif.model);
        assert_eq!(opened.exif.iso_speed_ratings, exif.iso_speed_ratings);
        assert_eq!(opened.exif.gps, exif.gps);
    }

    #[test]
    fn tiff16_export_round_trips_losslessly_with_icc_and_exif() {
        let path = temp_path("adobe.tif");
        let size = Size::new(24, 16);
        let rgb16: Vec<u16> = (0..(size.width * size.height * 3) as usize)
            .map(|i| ((i * 257) % 65_536) as u16)
            .collect();
        let exif = sample_exif();
        write_tiff16_file(
            &path,
            size,
            &rgb16,
            ExportSpace::AdobeRgb,
            &exif,
            "Kodak VISION3 250D",
            Some("Kodak VISION 2383"),
        )
        .unwrap();

        let opened = Photo::open(&path, 16_384).unwrap();
        let mut dec = ::tiff::decoder::Decoder::new(std::fs::File::open(&path).unwrap()).unwrap();
        let sw = dec
            .get_tag_ascii_string(::tiff::tags::Tag::Software)
            .unwrap();
        let desc = dec
            .get_tag_ascii_string(::tiff::tags::Tag::ImageDescription)
            .unwrap();
        let _ = std::fs::remove_file(&path);

        // 验证彩色正片（paper_name = None）导出仅写入 Film 字段，不写 Print。
        let rev_path = temp_path("reversal-srgb.tif");
        write_tiff16_file(
            &rev_path,
            size,
            &rgb16,
            ExportSpace::Srgb,
            &exif,
            "Fujichrome Velvia 50",
            None,
        )
        .unwrap();
        let mut rev_dec =
            ::tiff::decoder::Decoder::new(std::fs::File::open(&rev_path).unwrap()).unwrap();
        let rev_desc = rev_dec
            .get_tag_ascii_string(::tiff::tags::Tag::ImageDescription)
            .unwrap();
        let _ = std::fs::remove_file(&rev_path);
        assert_eq!(rev_desc, "Film: Fujichrome Velvia 50");

        assert_eq!(opened.size, size);
        assert_eq!(opened.pixel_format, PixelFormat::Rgba16);
        assert!(!opened.is_8bit);
        assert_eq!(opened.color_source, ColorSource::Embedded);
        assert_eq!(
            opened.color_space,
            SourceColorSpace::from_icc(&komo_core::export_encode::icc_profile(
                ExportSpace::AdobeRgb
            ))
            .unwrap()
        );
        assert_eq!(opened.exif.make, exif.make);
        assert_eq!(opened.exif.model, exif.model);
        assert_eq!(opened.exif.exposure_time, exif.exposure_time);
        assert_eq!(opened.exif.gps, exif.gps);
        assert!(sw.starts_with("Komo "));
        assert_eq!(desc, "Film: Kodak VISION3 250D | Print: Kodak VISION 2383");

        // 无损验证：每个 16 位 R/G/B 像素逐位一致。
        for (px_idx, chunk) in opened.pixels.as_chunks::<8>().0.iter().enumerate() {
            for ch in 0..3 {
                let got = u16::from_ne_bytes([chunk[ch * 2], chunk[ch * 2 + 1]]);
                assert_eq!(got, rgb16[px_idx * 3 + ch]);
            }
        }
    }

    #[test]
    fn jpeg_rejects_adobe_rgb() {
        assert!(!ExportFormat::Jpeg8.supports_space(ExportSpace::AdobeRgb));
        assert!(ExportFormat::Tiff16.supports_space(ExportSpace::AdobeRgb));
    }

    fn test_gpu() -> Option<&'static (wgpu::Device, wgpu::Queue)> {
        static GPU: std::sync::OnceLock<Result<(wgpu::Device, wgpu::Queue), String>> =
            std::sync::OnceLock::new();
        let gpu = GPU.get_or_init(|| {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            );
            let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
                &instance, None,
            ))
            .map_err(|error| format!("没有可用的 GPU 适配器：{error}"))?;
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|error| format!("创建设备失败：{error}"))
        });
        match gpu {
            Ok(gpu) => Some(gpu),
            Err(error) if std::env::var_os("KOMO_REQUIRE_GPU").is_some_and(|v| v == "1") => {
                panic!("KOMO_REQUIRE_GPU=1，但拿不到 GPU：{error}")
            }
            Err(error) => {
                eprintln!("跳过 GPU 导出测试：{error}");
                None
            }
        }
    }

    #[test]
    fn tiled_gpu_export_jpeg_tiff16_and_cancellation() {
        let Some((device, queue)) = test_gpu() else {
            return;
        };
        let library = std::sync::Arc::new(crate::films::load().unwrap());
        let (width, height) = (40u32, 30u32);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.push(((x * 6) % 256) as u8);
                pixels.push(((y * 8) % 256) as u8);
                pixels.push((((x + y) * 3) % 256) as u8);
                pixels.push(255);
            }
        }
        let photo = Photo {
            path: "tiled-test.png".into(),
            size: Size::new(width, height),
            pixels,
            pixel_format: PixelFormat::Rgba8,
            is_8bit: true,
            color_space: SourceColorSpace::srgb(),
            color_source: ColorSource::AssumedSrgb,
            exif: sample_exif(),
            fingerprint: 0,
        };

        // 1. 分块 JPEG 8 位（Display P3），tile_size=16 → 3×2 = 6 块。
        let jpg_path = temp_path("tiled-p3.jpg");
        let tex_jpg = crate::photo::upload(device, queue, &photo);
        let clock = komo_core::schedule::RequestClock::new();
        let req_jpg = super::ExportRequest {
            format: ExportFormat::Jpeg8,
            space: ExportSpace::DisplayP3,
            jpeg_quality: komo_photo::JPEG_QUALITY,
            output_path: jpg_path.clone(),
            state: komo_core::edit::EditState::default(),
            film_name: "Kodak Portra 400".into(),
            paper_name: Some("Kodak Portra Endura".into()),
            exif: photo.exif.clone(),
            photo_seed: photo.fingerprint,
        };
        let mut last = None;
        let outcome = super::export_photo_with_tile_size(
            device,
            queue,
            std::sync::Arc::clone(&library),
            tex_jpg,
            &photo.color_space,
            &req_jpg,
            16,
            &clock,
            |p| last = Some(p),
        )
        .unwrap();
        assert_eq!(outcome, super::ExportOutcome::Completed);
        assert_eq!(
            last,
            Some(super::ExportProgress {
                completed_tiles: 6,
                total_tiles: 6
            })
        );
        let opened_jpg = Photo::open(&jpg_path, 16_384).unwrap();
        let _ = std::fs::remove_file(&jpg_path);
        assert_eq!(opened_jpg.size, Size::new(width, height));
        assert_eq!(opened_jpg.color_source, ColorSource::Embedded);
        assert_eq!(opened_jpg.exif.make, photo.exif.make);

        // 2. 分块 TIFF 16 位（Adobe RGB），tile_size=16 → 6 块。
        let tif_path = temp_path("tiled-adobe.tif");
        let tex_tif = crate::photo::upload(device, queue, &photo);
        let req_tif = super::ExportRequest {
            format: ExportFormat::Tiff16,
            space: ExportSpace::AdobeRgb,
            jpeg_quality: komo_photo::JPEG_QUALITY,
            output_path: tif_path.clone(),
            state: komo_core::edit::EditState::default(),
            film_name: "Kodak Portra 400".into(),
            paper_name: Some("Kodak Portra Endura".into()),
            exif: photo.exif.clone(),
            photo_seed: photo.fingerprint,
        };
        let outcome = super::export_photo_with_tile_size(
            device,
            queue,
            std::sync::Arc::clone(&library),
            tex_tif,
            &photo.color_space,
            &req_tif,
            16,
            &clock,
            |_| {},
        )
        .unwrap();
        assert_eq!(outcome, super::ExportOutcome::Completed);
        let opened_tif = Photo::open(&tif_path, 16_384).unwrap();
        let _ = std::fs::remove_file(&tif_path);
        assert_eq!(opened_tif.size, Size::new(width, height));
        assert_eq!(opened_tif.pixel_format, PixelFormat::Rgba16);
        assert_eq!(opened_tif.color_source, ColorSource::Embedded);

        // 3. 块间取消：完成第 1 块后推进 clock，剩余块跳过且不写文件。
        let cancel_path = temp_path("tiled-cancel.tif");
        let _ = std::fs::remove_file(&cancel_path);
        let tex_cancel = crate::photo::upload(device, queue, &photo);
        let req_cancel = super::ExportRequest {
            output_path: cancel_path.clone(),
            ..req_tif
        };
        let mut seen = 0u32;
        let outcome = super::export_photo_with_tile_size(
            device,
            queue,
            library,
            tex_cancel,
            &photo.color_space,
            &req_cancel,
            16,
            &clock,
            |_| {
                seen += 1;
                let _ = clock.issue();
            },
        )
        .unwrap();
        assert_eq!(outcome, super::ExportOutcome::Cancelled);
        assert_eq!(seen, 1);
        assert!(!cancel_path.exists());
    }

    #[test]
    fn composed_and_bordered_export_dimensions_exif_and_icc() {
        let Some((device, queue)) = test_gpu() else {
            return;
        };
        let library = std::sync::Arc::new(crate::films::load().unwrap());
        let (width, height) = (120u32, 80u32);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.push(((x * 2 + 20) % 256) as u8);
                pixels.push(((y * 3 + 15) % 256) as u8);
                pixels.push((((x + y) * 2 + 30) % 256) as u8);
                pixels.push(255);
            }
        }
        let photo = Photo {
            path: "composed-export.png".into(),
            size: Size::new(width, height),
            pixels,
            pixel_format: PixelFormat::Rgba8,
            is_8bit: true,
            color_space: SourceColorSpace::srgb(),
            color_source: ColorSource::AssumedSrgb,
            exif: sample_exif(),
            fingerprint: 0x1234_5678,
        };

        // 组合：裁剪 + 90° 顺时针旋转 + 水平镜像 + 水平校正 + 相纸边框
        let state = komo_core::edit::EditState {
            composition: komo_core::composition::Composition {
                crop: [0.1, 0.125, 0.85, 0.875],
                aspect: Some(Size::new(1, 1)),
                quarter_turns: 1,
                mirror_x: true,
                straighten_degrees: 11.5,
            },
            border: komo_core::edit::Border {
                style: komo_core::edit::BorderStyle::Paper,
                width: 0.08,
                ..Default::default()
            },
            ..Default::default()
        };

        let effective = state.composition.effective_size(photo.size);
        let expected_size = komo_core::border::compute_layout(effective, &state.border).canvas_size;
        let clock = komo_core::schedule::RequestClock::new();

        // JPEG 8 位（Display P3）
        let jpg_path = temp_path("composed-border.jpg");
        let tex_jpg = crate::photo::upload(device, queue, &photo);
        let req_jpg = super::ExportRequest {
            format: ExportFormat::Jpeg8,
            space: ExportSpace::DisplayP3,
            jpeg_quality: komo_photo::JPEG_QUALITY,
            output_path: jpg_path.clone(),
            state: state.clone(),
            film_name: "Kodak Portra 400".into(),
            paper_name: Some("Kodak Portra Endura".into()),
            exif: photo.exif.clone(),
            photo_seed: photo.fingerprint,
        };
        let out_jpg = super::export_photo_with_tile_size(
            device,
            queue,
            std::sync::Arc::clone(&library),
            tex_jpg,
            &photo.color_space,
            &req_jpg,
            32,
            &clock,
            |_| {},
        )
        .unwrap();
        assert_eq!(out_jpg, super::ExportOutcome::Completed);
        let opened_jpg = Photo::open(&jpg_path, 16_384).unwrap();
        let _ = std::fs::remove_file(&jpg_path);
        assert_eq!(opened_jpg.size, expected_size);
        assert_eq!(opened_jpg.color_source, ColorSource::Embedded);
        assert_eq!(opened_jpg.exif.make, photo.exif.make);

        // TIFF 16 位（Adobe RGB），同时确认 Orientation = 1（导出像素已转正）
        let tif_path = temp_path("composed-border.tif");
        let tex_tif = crate::photo::upload(device, queue, &photo);
        let req_tif = super::ExportRequest {
            format: ExportFormat::Tiff16,
            space: ExportSpace::AdobeRgb,
            jpeg_quality: komo_photo::JPEG_QUALITY,
            output_path: tif_path.clone(),
            state,
            film_name: "Kodak Portra 400".into(),
            paper_name: Some("Kodak Portra Endura".into()),
            exif: photo.exif.clone(),
            photo_seed: photo.fingerprint,
        };
        let out_tif = super::export_photo_with_tile_size(
            device,
            queue,
            library,
            tex_tif,
            &photo.color_space,
            &req_tif,
            32,
            &clock,
            |_| {},
        )
        .unwrap();
        assert_eq!(out_tif, super::ExportOutcome::Completed);
        let mut dec =
            ::tiff::decoder::Decoder::new(std::fs::File::open(&tif_path).unwrap()).unwrap();
        let orientation = dec.get_tag_u32(::tiff::tags::Tag::Orientation).unwrap_or(1);
        assert_eq!(orientation, 1);
        let opened_tif = Photo::open(&tif_path, 16_384).unwrap();
        let _ = std::fs::remove_file(&tif_path);
        assert_eq!(opened_tif.size, expected_size);
        assert_eq!(opened_tif.pixel_format, PixelFormat::Rgba16);
        assert_eq!(opened_tif.color_source, ColorSource::Embedded);
    }

    #[test]
    fn full_workflow_exif_oriented_tiff_sidecar_reopen_and_export() {
        let Some((device, queue)) = test_gpu() else {
            return;
        };
        let library = std::sync::Arc::new(crate::films::load().unwrap());
        let src_dir = std::env::temp_dir().join(format!("komo-e2e-crop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&src_dir);
        std::fs::create_dir_all(&src_dir).unwrap();

        // 1. 生成两张带真实 EXIF 方向标签的原片：
        //    - Orientation = 6（存储 80×120，顺时针转正后 120×80 横图）
        //    - Orientation = 2（存储 100×80，水平镜像转正后 100×80）
        for (name, stored_w, stored_h, orientation, expected_oriented) in [
            ("orient6.tif", 80u32, 120u32, 6u16, Size::new(120, 80)),
            ("orient2.tif", 100u32, 80u32, 2u16, Size::new(100, 80)),
        ] {
            let src_path = src_dir.join(name);
            let mut rgb16 = vec![0u16; (stored_w * stored_h * 3) as usize];
            for y in 0..stored_h {
                for x in 0..stored_w {
                    let i = ((y * stored_w + x) * 3) as usize;
                    rgb16[i] = ((x * 500) % 65535) as u16;
                    rgb16[i + 1] = ((y * 400) % 65535) as u16;
                    rgb16[i + 2] = (((x + y) * 200) % 65535) as u16;
                }
            }
            {
                let file = std::fs::File::create(&src_path).unwrap();
                let mut enc = ::tiff::encoder::TiffEncoder::new(file).unwrap();
                let mut img = enc
                    .new_image::<::tiff::encoder::colortype::RGB16>(stored_w, stored_h)
                    .unwrap();
                img.encoder()
                    .write_tag(::tiff::tags::Tag::Orientation, orientation)
                    .unwrap();
                img.write_data(&rgb16).unwrap();
            }
            let original_bytes = std::fs::read(&src_path).unwrap();

            // 2. 导入（按 EXIF 转正一次）
            let photo = Photo::open(&src_path, 16_384).unwrap();
            assert_eq!(photo.size, expected_oriented, "{name} 转正尺寸不符");

            // 3. 调色 + 构图（固定 3:2 比例 + 逆时针 90° + 水平镜像 + 水平校正 + 相纸边框）
            let ratio = komo_core::composition::AspectPreset::Ratio3x2.ratio_for(photo.size, false);
            let mut comp =
                komo_core::composition::Composition::default().with_aspect(photo.size, ratio);
            comp.rotate_counterclockwise();
            comp.flip_horizontal();
            comp.straighten_degrees = -6.5;
            let state = komo_core::edit::EditState {
                film: komo_core::edit::Film {
                    exposure: 0.35,
                    ..Default::default()
                },
                tone: komo_core::edit::Tone {
                    contrast: 12.0,
                    ..Default::default()
                },
                composition: comp,
                border: komo_core::edit::Border {
                    style: komo_core::edit::BorderStyle::Paper,
                    ..Default::default()
                },
                ..Default::default()
            };

            // 4. .komo v13 附属文件保存并重新打开验证逐字段一致
            let mut sidecar = crate::sidecar::Sidecar::new(&src_path, None);
            sidecar.save(&state).unwrap();
            let mut sidecar_reopen = crate::sidecar::Sidecar::new(&src_path, None);
            let reloaded = sidecar_reopen
                .load()
                .unwrap()
                .expect("必须读回刚存的 .komo");
            assert_eq!(reloaded, state);

            // 5. 全分辨率分块导出 JPEG 8 位与 TIFF 16 位
            let effective = reloaded.composition.effective_size(photo.size);
            let expected_canvas =
                komo_core::border::compute_layout(effective, &reloaded.border).canvas_size;
            let clock = komo_core::schedule::RequestClock::new();

            let out_tif = src_dir.join(format!("{name}-out.tif"));
            let tex = crate::photo::upload(device, queue, &photo);
            let req = super::ExportRequest {
                format: ExportFormat::Tiff16,
                space: ExportSpace::Srgb,
                jpeg_quality: komo_photo::JPEG_QUALITY,
                output_path: out_tif.clone(),
                state: reloaded,
                film_name: "Kodak Portra 400".into(),
                paper_name: Some("Kodak Supra Endura".into()),
                exif: photo.exif.clone(),
                photo_seed: photo.fingerprint,
            };
            let outcome = super::export_photo_with_tile_size(
                device,
                queue,
                std::sync::Arc::clone(&library),
                tex,
                &photo.color_space,
                &req,
                64,
                &clock,
                |_| {},
            )
            .unwrap();
            assert_eq!(outcome, super::ExportOutcome::Completed);

            // 验证原片文件字节 100% 保持不变
            assert_eq!(std::fs::read(&src_path).unwrap(), original_bytes);

            // 验证导出成片尺寸与 EXIF Orientation = 1
            let mut dec =
                ::tiff::decoder::Decoder::new(std::fs::File::open(&out_tif).unwrap()).unwrap();
            assert_eq!(
                dec.get_tag_u32(::tiff::tags::Tag::Orientation).unwrap_or(1),
                1
            );
            let reopened = Photo::open(&out_tif, 16_384).unwrap();
            assert_eq!(reopened.size, expected_canvas);
            assert_eq!(reopened.color_source, ColorSource::Embedded);
        }

        let _ = std::fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn export_date_stamp_respects_exif_capture_time_and_missing_time() {
        let Some((device, queue)) = test_gpu() else {
            return;
        };
        let library = std::sync::Arc::new(crate::films::load().unwrap());
        let dir = std::env::temp_dir().join(format!(
            "komo-date-stamp-export-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let size = Size::new(240, 160);
        let dark_pixels = vec![24u8; size.pixels() as usize * 4];
        let tex = komo_photo::upload_pixels(
            device,
            queue,
            size,
            crate::photo::PixelFormat::Rgba8,
            &dark_pixels,
        );
        let cs = komo_core::input_transform::SourceColorSpace::srgb();
        let clock = komo_core::schedule::RequestClock::new();

        let state_off = komo_core::edit::EditState {
            film: komo_core::edit::Film {
                grain: 0.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut state_on = state_off.clone();
        state_on.date_stamp.mode = komo_core::edit::DateStampMode::Date;

        // 1. 缺失 EXIF DateTimeOriginal 时：开启日期印记导出 TIFF16 与关闭模式像素逐位一致
        let p_off = dir.join("off.tif");
        let p_missing = dir.join("missing.tif");
        for (path, st) in [(&p_off, &state_off), (&p_missing, &state_on)] {
            let req = super::ExportRequest {
                format: ExportFormat::Tiff16,
                space: ExportSpace::Srgb,
                jpeg_quality: komo_photo::JPEG_QUALITY,
                output_path: path.clone(),
                state: st.clone(),
                film_name: "Kodak Portra 400".into(),
                paper_name: Some("Kodak Supra Endura".into()),
                exif: ExifData::default(),
                photo_seed: 123,
            };
            let outcome = super::export_photo_with_tile_size(
                device,
                queue,
                std::sync::Arc::clone(&library),
                tex.clone(),
                &cs,
                &req,
                64,
                &clock,
                |_| {},
            )
            .unwrap();
            assert_eq!(outcome, super::ExportOutcome::Completed);
        }
        let img_off = Photo::open(&p_off, 16_384).unwrap();
        let img_missing = Photo::open(&p_missing, 16_384).unwrap();
        assert_eq!(
            img_off.pixels, img_missing.pixels,
            "缺失拍摄时间时开启日期印记不得改动导出像素"
        );

        // 2. 具有有效 EXIF DateTimeOriginal 时：右下角出现明显琥珀橙印记，且 JPEG/TIFF 均成功写出
        let exif_with_time = ExifData {
            date_time_original: Some("2026:12:13 16:28:00".into()),
            offset_time_original: Some("+08:00".into()),
            ..Default::default()
        };
        let p_stamped_tif = dir.join("stamped.tif");
        let p_stamped_jpg = dir.join("stamped.jpg");
        for (path, fmt) in [
            (&p_stamped_tif, ExportFormat::Tiff16),
            (&p_stamped_jpg, ExportFormat::Jpeg8),
        ] {
            let req = super::ExportRequest {
                format: fmt,
                space: ExportSpace::Srgb,
                jpeg_quality: komo_photo::JPEG_QUALITY,
                output_path: path.clone(),
                state: state_on.clone(),
                film_name: "Kodak Portra 400".into(),
                paper_name: Some("Kodak Supra Endura".into()),
                exif: exif_with_time.clone(),
                photo_seed: 123,
            };
            let outcome = super::export_photo_with_tile_size(
                device,
                queue,
                std::sync::Arc::clone(&library),
                tex.clone(),
                &cs,
                &req,
                64,
                &clock,
                |_| {},
            )
            .unwrap();
            assert_eq!(outcome, super::ExportOutcome::Completed);
        }
        let img_stamped = Photo::open(&p_stamped_tif, 16_384).unwrap();
        assert_ne!(
            img_off.pixels, img_stamped.pixels,
            "具备可信 EXIF 拍摄时间时导出的成片应包含日期印记"
        );
        assert!(p_stamped_jpg.metadata().unwrap().len() > 500);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
