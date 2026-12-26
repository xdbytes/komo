//! 胶片日期印记单元测试与 GPU/CPU 逐像素验证（CAM-04 / D-48）。

use super::{CaptureDateTime, DateStampComposer, DateStampMode, DateStampPlan, reference};
use crate::pipeline::{Gpu, Size};
use crate::testing::gpu::{self, TestGpu};

fn upload_rgba32f(gpu: &TestGpu, size: Size, pixels: &[f32]) -> wgpu::Texture {
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    for &c in pixels {
        bytes.extend_from_slice(&c.to_le_bytes());
    }
    gpu.upload_texture(
        wgpu::TextureFormat::Rgba32Float,
        size.width,
        size.height,
        &bytes,
    )
}

// ---------------------------------------------------------------------------
// 1. 日期时间边界与解析校验
// ---------------------------------------------------------------------------

#[test]
fn capture_date_time_calendar_boundaries() {
    // 月初与月末
    assert!(CaptureDateTime::new(2026, 1, 1, 0, 0, 0).is_some());
    assert!(CaptureDateTime::new(2026, 1, 31, 23, 59, 59).is_some());
    assert!(CaptureDateTime::new(2026, 4, 30, 12, 0, 0).is_some());
    assert!(CaptureDateTime::new(2026, 4, 31, 12, 0, 0).is_none());

    // 年末与跨年
    let nye = CaptureDateTime::new(2025, 12, 31, 23, 59, 59).unwrap();
    let nyd = CaptureDateTime::new(2026, 1, 1, 0, 0, 0).unwrap();
    assert_eq!(
        nye.format_stamp(DateStampMode::Date).as_deref(),
        Some("'25 12 31")
    );
    assert_eq!(
        nye.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'25 12 31  23:59")
    );
    assert_eq!(
        nyd.format_stamp(DateStampMode::Date).as_deref(),
        Some("'26 01 01")
    );
    assert_eq!(
        nyd.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'26 01 01  00:00")
    );

    // 世纪年与普通闰年 / 非闰年
    assert!(CaptureDateTime::new(2000, 2, 29, 8, 30, 0).is_some());
    assert!(CaptureDateTime::new(2024, 2, 29, 8, 30, 0).is_some());
    assert!(CaptureDateTime::new(1900, 2, 29, 8, 30, 0).is_none());
    assert!(CaptureDateTime::new(2025, 2, 29, 8, 30, 0).is_none());
    assert!(CaptureDateTime::new(2100, 2, 29, 8, 30, 0).is_none());

    // 2000 年与 1999 年两位年份格式化
    let y2000 = CaptureDateTime::new(2000, 2, 29, 0, 5, 0).unwrap();
    assert_eq!(
        y2000.format_stamp(DateStampMode::Date).as_deref(),
        Some("'00 02 29")
    );
    assert_eq!(
        y2000.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'00 02 29  00:05")
    );
    let y1999 = CaptureDateTime::new(1999, 12, 31, 23, 59, 0).unwrap();
    assert_eq!(
        y1999.format_stamp(DateStampMode::Date).as_deref(),
        Some("'99 12 31")
    );

    // 关闭模式永不输出文本
    assert_eq!(nyd.format_stamp(DateStampMode::Off), None);

    // 越界时间
    assert!(CaptureDateTime::new(2026, 12, 13, 24, 0, 0).is_none());
    assert!(CaptureDateTime::new(2026, 12, 13, 12, 60, 0).is_none());
    assert!(CaptureDateTime::new(2026, 12, 13, 12, 0, 60).is_none());
    assert!(CaptureDateTime::new(1899, 12, 31, 12, 0, 0).is_none());
    assert!(CaptureDateTime::new(2026, 0, 1, 0, 0, 0).is_none());
    assert!(CaptureDateTime::new(2026, 13, 1, 0, 0, 0).is_none());
}

#[test]
fn exif_parsing_preserves_local_wall_clock_and_rejects_invalid() {
    // 1. 标准无时区 EXIF
    let dt = CaptureDateTime::parse_exif("2026:12:13 16:28:09").unwrap();
    assert_eq!(dt, CaptureDateTime::new(2026, 12, 13, 16, 28, 9).unwrap());
    assert_eq!(
        dt.format_stamp(DateStampMode::Date).as_deref(),
        Some("'26 12 13")
    );
    assert_eq!(
        dt.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'26 12 13  16:28")
    );

    // 2. 带 OffsetTimeOriginal 时，保持拍摄地当地墙钟时间（绝不因时区漂移跨天）
    let jp_night =
        CaptureDateTime::from_exif_fields(Some("2026:12:31 23:45:00"), Some("+09:00")).unwrap();
    let us_morning =
        CaptureDateTime::from_exif_fields(Some("2026:12:31 23:45:00"), Some("-05:00")).unwrap();
    assert_eq!(jp_night, us_morning);
    assert_eq!(
        jp_night.format_stamp(DateStampMode::Date).as_deref(),
        Some("'26 12 31")
    );
    assert_eq!(
        jp_night.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'26 12 31  23:45")
    );

    // 3. ISO 8601 带时区后缀与小数秒（同样按原始当地墙钟解释）
    let iso_plus = CaptureDateTime::parse_exif("2026-01-01T00:05:12.345+08:00").unwrap();
    let iso_minus = CaptureDateTime::parse_exif("2026-01-01T00:05:12-0800").unwrap();
    let iso_z = CaptureDateTime::parse_exif("2026-01-01T00:05:12Z").unwrap();
    assert_eq!(iso_plus, iso_minus);
    assert_eq!(iso_plus, iso_z);
    assert_eq!(
        iso_plus.format_stamp(DateStampMode::Date).as_deref(),
        Some("'26 01 01")
    );
    assert_eq!(
        iso_plus.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'26 01 01  00:05")
    );

    // 4. 缺失或非法时间一律返回 None
    assert_eq!(
        CaptureDateTime::from_exif_fields(None, Some("+08:00")),
        None
    );
    for invalid in [
        "",
        "   ",
        "0000:00:00 00:00:00",
        "    :  :     :  :  ",
        "2026:12:13",
        "2026:12:13 16:28",
        "2025:02:29 12:00:00",
        "2026:04:31 12:00:00",
        "2026:12:13 24:00:00",
        "2026:12:13 12:60:00",
        "2026:12-13 12:00:00",
        "2026-12-13T16:28:00+25:00",
        "2026-12-13T16:28:00.abc",
        "2026:12:13 16:28:00 GARBAGE",
    ] {
        assert_eq!(
            CaptureDateTime::parse_exif(invalid),
            None,
            "非法时间应被拒绝：{invalid:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. 全画幅比例与分辨率自适应布局
// ---------------------------------------------------------------------------

#[test]
fn layout_stays_inside_effective_image_across_aspects_and_sizes() {
    let dt = CaptureDateTime::new(2026, 12, 13, 16, 28, 0).unwrap();
    let cases = [
        ("1:1", Size::new(4000, 4000)),
        ("4:5", Size::new(3200, 4000)),
        ("3:2", Size::new(6000, 4000)),
        ("2:3", Size::new(4000, 6000)),
        ("16:9", Size::new(3840, 2160)),
        ("65:24", Size::new(6500, 2400)),
        ("48MP", Size::new(8064, 6048)),
        ("极小裁剪横", Size::new(160, 90)),
        ("极小裁剪竖", Size::new(90, 240)),
        ("极窄竖条", Size::new(80, 1000)),
        ("极扁宽条", Size::new(1000, 60)),
    ];

    for (name, size) in cases {
        for mode in [DateStampMode::Date, DateStampMode::DateTime] {
            let plan = DateStampPlan::build(size, mode, dt)
                .unwrap_or_else(|| panic!("{name} / {mode:?} 应生成布局"));
            let [bx, by, bw, bh] = plan.bbox;
            assert!(bw > 0 && bh > 0, "{name}/{mode:?} 包围盒不应为空");
            assert!(
                bx + bw <= size.width && by + bh <= size.height,
                "{name}/{mode:?} 包围盒越界：bbox={:?} size={:?}",
                plan.bbox,
                size
            );
            // 位于右下象限
            let center_x = plan.text_origin[0] + plan.text_size[0] * 0.5;
            let center_y = plan.text_origin[1] + plan.text_size[1] * 0.5;
            assert!(
                center_x > f64::from(size.width) * 0.45,
                "{name}/{mode:?} 文本中心 X 应在右半区：{center_x} / {}",
                size.width
            );
            assert!(
                center_y > f64::from(size.height) * 0.50,
                "{name}/{mode:?} 文本中心 Y 应在下半区：{center_y} / {}",
                size.height
            );
            // 文本本身严格在画面内部
            assert!(plan.text_origin[0] >= 0.0);
            assert!(plan.text_origin[1] >= 0.0);
            assert!(plan.text_origin[0] + plan.text_size[0] <= f64::from(size.width) + 1e-6);
            assert!(plan.text_origin[1] + plan.text_size[1] <= f64::from(size.height) + 1e-6);
        }
    }
}

// ---------------------------------------------------------------------------
// 3. CPU f64 参考与 GPU WGSL 逐像素验证 & 分块无缝验证（QA-01 / QA-02）
// ---------------------------------------------------------------------------

#[test]
fn gpu_matches_cpu_reference_and_tiled_rendering_is_seamless() {
    let Some(gpu) = gpu::gpu() else {
        return;
    };
    let size = Size::new(320, 240);
    let dt = CaptureDateTime::new(2026, 12, 13, 16, 28, 0).unwrap();

    // 构造从纯黑暗景到明亮纯白渐变背景（覆盖暗部发光、中调与高光压缩）
    let mut src_f64 = Vec::with_capacity(size.pixels() as usize);
    let mut src_f32 = Vec::with_capacity(size.pixels() as usize * 4);
    for y in 0..size.height {
        let ty = f64::from(y) / f64::from(size.height - 1);
        for x in 0..size.width {
            let tx = f64::from(x) / f64::from(size.width - 1);
            let r = (0.02 + 0.95 * tx * ty) as f32;
            let g = (0.02 + 0.92 * ty) as f32;
            let b = (0.03 + 0.88 * (1.0 - tx) * ty) as f32;
            src_f64.push([f64::from(r), f64::from(g), f64::from(b), 1.0]);
            src_f32.extend_from_slice(&[r, g, b, 1.0]);
        }
    }

    let src_tex = upload_rgba32f(gpu, size, &src_f32);
    let composer = DateStampComposer::new(&gpu.device);
    let g = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };

    for mode in [DateStampMode::Date, DateStampMode::DateTime] {
        let plan = DateStampPlan::build(size, mode, dt).unwrap();

        // CPU 参考
        let cpu_out = reference::composite_image(
            &plan,
            &src_f64,
            [0, 0],
            [size.width, size.height],
            [0, 0],
            size.width,
        );

        // GPU 整幅
        let full_tex = DateStampComposer::create_output(&gpu.device, size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("date-stamp-test-full"),
            });
        composer.record(g, &mut encoder, &plan, &src_tex, [0, 0], [0, 0], &full_tex);
        gpu.submit_and_wait(encoder);
        let gpu_full = gpu.read_rgba32f(&full_tex);

        let mut max_err = 0.0f64;
        let mut changed_pixels = 0usize;
        for i in 0..cpu_out.len() {
            for ch in 0..3 {
                let err = (cpu_out[i][ch] - f64::from(gpu_full[i][ch])).abs();
                if err > max_err {
                    max_err = err;
                }
            }
            if (cpu_out[i][0] - src_f64[i][0]).abs() > 1e-4 {
                changed_pixels += 1;
            }
        }
        println!(
            "date_stamp {:?}: max_abs_err = {:.3e} (阈值 1.0e-4), 受影响像素 = {}",
            mode, max_err, changed_pixels
        );
        assert!(changed_pixels > 80, "{mode:?} 应有清晰可见的印记像素");
        assert!(
            max_err <= 1.0e-4,
            "{mode:?} GPU 与 CPU f64 偏差超阈值：{max_err:.3e}"
        );

        // GPU 分块渲染：故意选 64×64 使分块线横竖切穿右下角印记字形与光晕
        let tile_sz = 64u32;
        let mut stitched = vec![[0.0f32; 4]; size.pixels() as usize];
        let mut y = 0u32;
        while y < size.height {
            let th = tile_sz.min(size.height - y);
            let mut x = 0u32;
            while x < size.width {
                let tw = tile_sz.min(size.width - x);
                let tsize = Size::new(tw, th);
                let tile_tex = DateStampComposer::create_output(&gpu.device, tsize);
                let mut enc = gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("date-stamp-test-tile"),
                    });
                composer.record(g, &mut enc, &plan, &src_tex, [0, 0], [x, y], &tile_tex);
                gpu.submit_and_wait(enc);
                let tile_pixels = gpu.read_rgba32f(&tile_tex);
                for ty in 0..th {
                    let dst_row = ((y + ty) * size.width + x) as usize;
                    let src_row = (ty * tw) as usize;
                    stitched[dst_row..dst_row + tw as usize]
                        .copy_from_slice(&tile_pixels[src_row..src_row + tw as usize]);
                }
                x += tw;
            }
            y += th;
        }

        let mut max_seam_err = 0.0f32;
        for (a, b) in gpu_full.iter().zip(stitched.iter()) {
            for ch in 0..4 {
                max_seam_err = max_seam_err.max((a[ch] - b[ch]).abs());
            }
        }
        assert!(
            max_seam_err <= 1.0e-5,
            "{mode:?} 分块与整幅接缝误差超限：{max_seam_err:.3e}"
        );
    }
}

/// 移动端公开接入契约固定参考测试向量（对应 `docs/specs/date-stamp-integration.md`）。
#[test]
fn integration_contract_reference_vectors() {
    let dt =
        CaptureDateTime::from_exif_fields(Some("2026:12:13 16:28:09"), Some("+08:00")).unwrap();
    assert_eq!(
        dt.format_stamp(DateStampMode::Date).as_deref(),
        Some("'26 12 13")
    );
    assert_eq!(
        dt.format_stamp(DateStampMode::DateTime).as_deref(),
        Some("'26 12 13  16:28")
    );

    // 3:2 标准画幅（6000×4000）：0.034 * 4000 = 136.0 px
    let p_date = DateStampPlan::build(Size::new(6000, 4000), DateStampMode::Date, dt).unwrap();
    assert!((p_date.digit_height - 136.0).abs() < 1e-6);
    assert_eq!(p_date.text, "'26 12 13");
    assert_eq!(p_date.glyphs.len(), 7); // 撇号 + 6 个数字

    let p_dt = DateStampPlan::build(Size::new(6000, 4000), DateStampMode::DateTime, dt).unwrap();
    assert!((p_dt.digit_height - 136.0).abs() < 1e-6);
    assert_eq!(p_dt.text, "'26 12 13  16:28");
    assert_eq!(p_dt.glyphs.len(), 12); // 撇号 + 10 个数字 + 冒号

    // 65:24 宽幅（6500×2400）：字高由短边 2400 驱动（0.034 * 2400 = 81.6 px）
    let p_xpan = DateStampPlan::build(Size::new(6500, 2400), DateStampMode::Date, dt).unwrap();
    assert!((p_xpan.digit_height - 81.6).abs() < 1e-6);
    assert!(p_xpan.bbox[0] + p_xpan.bbox[2] <= 6500);
    assert!(p_xpan.bbox[1] + p_xpan.bbox[3] <= 2400);

    // 与边框组合时，有效照片包围盒经 image_offset 平移后严格留在 image_rect 内
    let border_layout = crate::border::compute_layout(
        Size::new(6000, 4000),
        &crate::edit::Border {
            style: crate::edit::BorderStyle::Paper,
            ..Default::default()
        },
    );
    let canvas_bbox = p_date.bbox_in_canvas(border_layout.image_offset);
    let [ix, iy, iw, ih] = border_layout.image_rect();
    assert!(canvas_bbox[0] >= ix);
    assert!(canvas_bbox[1] >= iy);
    assert!(canvas_bbox[0] + canvas_bbox[2] <= ix + iw);
    assert!(canvas_bbox[1] + canvas_bbox[3] <= iy + ih);
}

// ---------------------------------------------------------------------------
// 4. 全链路 Scheduler 端到端集成验证（预览 / 局部视口 / 分块导出 / 构图 / 边框 / 原图对比 / 裁剪 / 直方图）
// ---------------------------------------------------------------------------

#[test]
fn scheduler_end_to_end_date_stamp_with_composition_border_histogram_and_tiling() {
    let Some(test_gpu) = gpu::gpu() else {
        return;
    };
    use std::sync::Arc;

    use crate::chain;
    use crate::composition::Composition;
    use crate::display_encode::{ChannelOrder, DisplaySpace};
    use crate::edit::{Border, BorderStyle, DateStamp, EditState};
    use crate::film::{FilmLibrary, FilmStock};
    use crate::histogram::{GpuHistogram, HISTOGRAM_BUFFER_SIZE, HistogramRaw};
    use crate::input_transform::SourceColorSpace;
    use crate::schedule::{Phase, RenderRegion, RenderRequest, RequestClock};

    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for id in ["kodak-portra-400", "kodak-portra-endura"] {
        let text = std::fs::read_to_string(data_dir.join(format!("{id}.toml"))).unwrap();
        stocks.push(FilmStock::from_toml(&text).unwrap());
    }
    let library = Arc::new(FilmLibrary::new(stocks).expect("胶片库可加载"));
    let g = Gpu {
        device: &test_gpu.device,
        queue: &test_gpu.queue,
    };

    // 构造 320×240 暗中调渐变 8 位测试图（暗景最容易检验发光效果与直方图高光误报防线）
    let src_size = Size::new(320, 240);
    let mut src_rgba8 = Vec::with_capacity(src_size.pixels() as usize * 4);
    for y in 0..src_size.height {
        for x in 0..src_size.width {
            let r = (22 + (x * 40 / src_size.width)) as u8;
            let g_ch = (28 + (y * 36 / src_size.height)) as u8;
            let b = (34 + ((x + y) * 20 / (src_size.width + src_size.height))) as u8;
            src_rgba8.extend_from_slice(&[r, g_ch, b, 255]);
        }
    }
    let photo_tex = test_gpu.upload_texture(
        wgpu::TextureFormat::Rgba8Uint,
        src_size.width,
        src_size.height,
        &src_rgba8,
    );
    let color_space = SourceColorSpace::srgb();
    let clock = RequestClock::new();

    let mut sched = chain::scheduler(
        &test_gpu.device,
        library.clone(),
        DisplaySpace::Srgb,
        ChannelOrder::Rgba,
    );
    sched.set_photo(g, photo_tex.clone(), &color_space);
    assert_eq!(sched.capture_time(), None);

    // 1. 日期印记关闭与缺失拍摄时间：输出与基础状态逐位完全一致
    let base_state = EditState {
        grain: crate::film::Grain::off(), // 关闭颗粒便于精确比对像素
        ..Default::default()
    };
    let off_frame = sched
        .render(
            g,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: base_state.clone(),
                display: src_size,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(off_frame.date_stamp_rect, None);
    let off_px = test_gpu.read_rgba8(&off_frame.texture);

    let mut missing_time_state = base_state.clone();
    missing_time_state.date_stamp = DateStamp {
        mode: DateStampMode::Date,
    };
    let missing_frame = sched
        .render(
            g,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: missing_time_state.clone(),
                display: src_size,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(missing_frame.date_stamp_rect, None);
    assert_eq!(
        off_px,
        test_gpu.read_rgba8(&missing_frame.texture),
        "缺少拍摄时间时开启日期印记必须逐位等价关闭态"
    );

    let mut vignetted = missing_time_state.clone();
    vignetted.vignette = crate::edit::Vignette::Strong;
    let frame = sched
        .render(
            g,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: vignetted,
                display: src_size,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(frame.date_stamp_rect, None);
    assert_ne!(test_gpu.read_rgba8(&frame.texture), off_px);
    // 2. 注入拍摄时间，开启经典日期模式：右下角出现明显琥珀橙印记，左上角逐位不变
    let dt = CaptureDateTime::new(2026, 12, 13, 16, 28, 0).unwrap();
    sched.set_capture_time(Some(dt));
    let stamped_frame = sched
        .render(
            g,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: missing_time_state.clone(),
                display: src_size,
            },
            &clock,
        )
        .unwrap();
    let ds_rect = stamped_frame
        .date_stamp_rect
        .expect("开启后应返回印记包围盒");
    let stamped_px = test_gpu.read_rgba8(&stamped_frame.texture);
    // 左上角 100×100 逐位不变
    for y in 0..100 {
        for x in 0..100 {
            let idx = (y * src_size.width + x) as usize;
            assert_eq!(off_px[idx], stamped_px[idx]);
        }
    }
    // 右下角包围盒内确有高亮琥珀橙像素（R 显著高于 B）
    let mut orange_pixels = 0usize;
    for y in ds_rect[1]..(ds_rect[1] + ds_rect[3]) {
        for x in ds_rect[0]..(ds_rect[0] + ds_rect[2]) {
            let idx = (y * src_size.width + x) as usize;
            if stamped_px[idx][0] > off_px[idx][0].saturating_add(40)
                && stamped_px[idx][0] > stamped_px[idx][2].saturating_add(30)
            {
                orange_pixels += 1;
            }
        }
    }
    assert!(
        orange_pixels > 40,
        "暗景右下角应清晰呈现琥珀橙印记，实得 {orange_pixels}"
    );

    // 3. GpuHistogram 使用 date_stamp_rect 排除印记后，暗景不会误触发高光溢出告警
    let hist = GpuHistogram::new(&test_gpu.device);
    let read_hist = |tex: &wgpu::Texture, rect: Option<[u32; 4]>, excl: Option<[u32; 4]>| {
        let mut enc = test_gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("date-stamp-hist-test"),
            });
        hist.record_in_rect_excluding(g, &mut enc, tex, ChannelOrder::Rgba, rect, excl);
        let staging = test_gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hist-staging"),
            size: HISTOGRAM_BUFFER_SIZE,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_buffer_to_buffer(hist.output_buffer(), 0, &staging, 0, HISTOGRAM_BUFFER_SIZE);
        test_gpu.submit_and_wait(enc);
        let (tx, rx) = std::sync::mpsc::channel();
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        let _ = test_gpu.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let bytes = staging.slice(..).get_mapped_range().unwrap().to_vec();
        staging.unmap();
        HistogramRaw::from_bytes(&bytes).normalize()
    };
    let h_stamped = read_hist(
        &stamped_frame.texture,
        Some(stamped_frame.image_rect),
        stamped_frame.date_stamp_rect,
    );
    assert!(
        !h_stamped.highlight_clip,
        "排除日期印记包围盒后，暗景不应因琥珀橙数字误报高光溢出"
    );

    // 4. 原图对比与裁剪预览均隐藏日期印记
    let orig_frame = sched
        .render_original(
            g,
            clock.issue(),
            Phase::Settled,
            &missing_time_state,
            &color_space,
            src_size,
            None,
        )
        .unwrap();
    assert_eq!(orig_frame.date_stamp_rect, None);

    let crop_frame = sched
        .render_crop_preview(
            g,
            clock.issue(),
            Phase::Settled,
            &missing_time_state,
            src_size,
            [0.02, 0.02, 0.02],
            &clock,
        )
        .unwrap();
    assert_eq!(crop_frame.date_stamp_rect, None);

    // 5. 复杂组合（裁剪 + 90° 旋转 + 水平镜像 + 水平校正 + 相纸边框 + 日期加时间）：
    //    验证整幅、局部视口与 64×64 分块导出逐像素一致且边框区零溢出
    let mut complex = base_state.clone();
    complex.composition = Composition {
        crop: [0.1, 0.1, 0.9, 0.9],
        mirror_x: true,
        quarter_turns: 1,
        straighten_degrees: 3.5,
        aspect: None,
    };
    complex.border = Border {
        style: BorderStyle::Paper,
        ..Default::default()
    };
    complex.vignette = crate::edit::Vignette::Medium;
    complex.date_stamp = DateStamp {
        mode: DateStampMode::DateTime,
    };

    let full_layout = sched.canvas_layout(&complex).unwrap();
    let full_canvas = full_layout.canvas_size;
    let [ix, iy, iw, ih] = full_layout.image_rect();

    // 整幅（无边框对照，验证分块 vs 整幅完全一致）
    let full_rendered = sched
        .render(
            g,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: complex.clone(),
                display: full_canvas,
            },
            &clock,
        )
        .unwrap();
    let ds_canvas_rect = full_rendered
        .date_stamp_rect
        .expect("含边框时应返回平移后的画布包围盒");
    // 印记严格落在有效照片 image_rect 内部，绝不越入边框区
    assert!(ds_canvas_rect[0] >= ix);
    assert!(ds_canvas_rect[1] >= iy);
    assert!(ds_canvas_rect[0] + ds_canvas_rect[2] <= ix + iw);
    assert!(ds_canvas_rect[1] + ds_canvas_rect[3] <= iy + ih);
    let full_px = test_gpu.read_rgba8(&full_rendered.texture);

    // 64×64 分块渲染（横竖切穿印记与边框交界）
    let mut stitched = vec![[0u8; 4]; full_canvas.pixels() as usize];
    let ok = sched.render_tiled(
        g,
        clock.issue(),
        &complex,
        full_canvas,
        64,
        &clock,
        |tile| {
            let tpx = test_gpu.read_rgba8(&tile.texture);
            let tw = tile.texture.width() as usize;
            for ty in 0..tile.core_size.height as usize {
                let sy = tile.core_offset[1] as usize + ty;
                let sx = tile.core_offset[0] as usize;
                let dy = tile.origin[1] as usize + ty;
                let dx = tile.origin[0] as usize;
                let n = tile.core_size.width as usize;
                stitched[dy * full_canvas.width as usize + dx
                    ..dy * full_canvas.width as usize + dx + n]
                    .copy_from_slice(&tpx[sy * tw + sx..sy * tw + sx + n]);
            }
        },
    );
    assert!(ok);

    let mut max_diff = 0u8;
    for (a, b) in full_px.iter().zip(stitched.iter()) {
        for ch in 0..4 {
            max_diff = max_diff.max(a[ch].abs_diff(b[ch]));
        }
    }
    assert!(
        max_diff <= 1,
        "含构图+边框+日期印记的分块渲染与整幅最大码值差应 ≤ 1，实得 {max_diff}"
    );

    // 局部视口（切在日期印记正中区域）与整幅一致
    let sub_origin = [
        ds_canvas_rect[0].saturating_sub(12),
        ds_canvas_rect[1].saturating_sub(12),
    ];
    let sub_size = Size::new(
        (ds_canvas_rect[2] + 24).min(full_canvas.width - sub_origin[0]),
        (ds_canvas_rect[3] + 24).min(full_canvas.height - sub_origin[1]),
    );
    let region_frame = sched
        .render_region(
            g,
            clock.issue(),
            Phase::Settled,
            &complex,
            full_canvas,
            RenderRegion {
                origin: sub_origin,
                size: sub_size,
            },
            &clock,
        )
        .unwrap();
    let region_px = test_gpu.read_rgba8(&region_frame.texture);
    let mut region_max_diff = 0u8;
    for ry in 0..sub_size.height as usize {
        for rx in 0..sub_size.width as usize {
            let fy = sub_origin[1] as usize + ry;
            let fx = sub_origin[0] as usize + rx;
            let a = full_px[fy * full_canvas.width as usize + fx];
            let b = region_px[ry * sub_size.width as usize + rx];
            for ch in 0..4 {
                region_max_diff = region_max_diff.max(a[ch].abs_diff(b[ch]));
            }
        }
    }
    assert!(
        region_max_diff <= 1,
        "局部视口与整幅最大码值差应 ≤ 1，实得 {region_max_diff}"
    );

    // 6. 换照片自动清零 capture_time，绝不串入上一张照片时间
    sched.set_photo(g, photo_tex, &color_space);
    assert_eq!(sched.capture_time(), None);
}

/// 视觉验收辅助测试：在多场景（暗景/夜景霓虹/室内/高亮白背景/黑白片/135 边框/65:24 宽幅）
/// 下跑完整 GPU 胶片 + 日期印记 + 边框管线并输出高清验收图与局部特写到环境变量 `KOMO_STAMP_OUT`。
#[test]
#[ignore = "人工视觉验收辅助，设 KOMO_STAMP_OUT=/path/to/out.png 运行"]
fn render_visual_inspection_sheet() {
    let out_path = match std::env::var("KOMO_STAMP_OUT") {
        Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => return,
    };
    let Some(test_gpu) = gpu::gpu() else {
        return;
    };
    use std::sync::Arc;

    use crate::chain;
    use crate::composition::{AspectPreset, Composition};
    use crate::display_encode::{ChannelOrder, DisplaySpace};
    use crate::edit::{Border, BorderStyle, DateStamp, EditState};
    use crate::film::{FilmLibrary, FilmStock};
    use crate::input_transform::SourceColorSpace;
    use crate::schedule::{Phase, RenderRequest, RequestClock};

    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for entry in std::fs::read_dir(&data_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml")
            && path.file_name().and_then(|n| n.to_str()) != Some("stocks.toml")
        {
            let text = std::fs::read_to_string(&path).unwrap();
            stocks.push(FilmStock::from_toml(&text).unwrap());
        }
    }
    let library = Arc::new(FilmLibrary::new(stocks).unwrap());
    let g = Gpu {
        device: &test_gpu.device,
        queue: &test_gpu.queue,
    };
    let clock = RequestClock::new();
    let mut sched = chain::scheduler(
        &test_gpu.device,
        library,
        DisplaySpace::Srgb,
        ChannelOrder::Rgba,
    );
    let dt = CaptureDateTime::new(2026, 12, 13, 16, 28, 9).unwrap();

    // 生成 6 种典型亮度与色彩场景的 900×600 测试照片
    let w = 900u32;
    let h = 600u32;
    let make_scene = |kind: usize| -> Vec<u8> {
        let mut buf = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let v = f64::from(y) / f64::from(h);
            for x in 0..w {
                let u = f64::from(x) / f64::from(w);
                let (r, g_c, b) = match kind {
                    // 0: 夜景与远处霓虹灯（右下角暗沥青路面）
                    0 => {
                        let glow = ((-(u - 0.35).powi(2) - (v - 0.35).powi(2)) * 28.0).exp();
                        let neon = ((-(u - 0.72).powi(2) - (v - 0.25).powi(2)) * 45.0).exp();
                        (
                            0.04 + 0.05 * (1.0 - v) + 0.75 * glow + 0.25 * neon,
                            0.045 + 0.04 * (1.0 - v) + 0.30 * glow + 0.65 * neon,
                            0.065 + 0.08 * (1.0 - v) + 0.15 * glow + 0.85 * neon,
                        )
                    }
                    // 1: 日间高亮白雪/晴空（右下角高亮纯白 0.92）
                    1 => (
                        0.72 + 0.22 * v + 0.04 * u,
                        0.76 + 0.18 * v + 0.04 * u,
                        0.82 + 0.12 * v + 0.04 * u,
                    ),
                    // 2: 室内暖光中调
                    2 => (
                        0.32 + 0.25 * (1.0 - v) + 0.12 * u,
                        0.26 + 0.20 * (1.0 - v) + 0.08 * u,
                        0.20 + 0.14 * (1.0 - v) + 0.05 * u,
                    ),
                    // 3: 高反差日间街景（右下角从暗影跨到亮地砖）
                    _ => {
                        let stripe = if ((u * 8.0) as i32 + (v * 6.0) as i32) % 2 == 0 {
                            0.72
                        } else {
                            0.14
                        };
                        (stripe * 0.95, stripe * 0.92, stripe * 0.88)
                    }
                };
                buf.push((r.clamp(0.0, 1.0) * 255.0).round() as u8);
                buf.push((g_c.clamp(0.0, 1.0) * 255.0).round() as u8);
                buf.push((b.clamp(0.0, 1.0) * 255.0).round() as u8);
                buf.push(255);
            }
        }
        buf
    };

    let render_case = |sched: &mut crate::schedule::Scheduler,
                       scene_kind: usize,
                       state: &EditState|
     -> (u32, u32, Vec<[u8; 4]>) {
        let pixels = make_scene(scene_kind);
        let tex = test_gpu.upload_texture(wgpu::TextureFormat::Rgba8Uint, w, h, &pixels);
        sched.set_photo(g, tex, &SourceColorSpace::srgb());
        sched.set_capture_time(Some(dt));
        let full = sched.canvas_layout(state).unwrap().canvas_size;
        let rendered = sched
            .render(
                g,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: state.clone(),
                    display: full,
                },
                &clock,
            )
            .unwrap();
        let sz = rendered.geometry.output_size();
        (sz.width, sz.height, test_gpu.read_rgba8(&rendered.texture))
    };

    let s_night = EditState {
        date_stamp: DateStamp {
            mode: DateStampMode::Date,
        },
        ..Default::default()
    };

    let s_bright = EditState {
        date_stamp: DateStamp {
            mode: DateStampMode::DateTime,
        },
        ..Default::default()
    };

    let mut s_bw = EditState::default();
    s_bw.film.stock = "kodak-tri-x-400".into();
    s_bw.date_stamp = DateStamp {
        mode: DateStampMode::Date,
    };

    let mut s_border = EditState::default();
    s_border.film.stock = "fujichrome-velvia-50".into();
    s_border.border = Border {
        style: BorderStyle::Strip135,
        ..Default::default()
    };
    s_border.date_stamp = DateStamp {
        mode: DateStampMode::DateTime,
    };

    let mut s_xpan = EditState::default();
    let ratio = AspectPreset::Ratio65x24.ratio_for(Size::new(w, h), false);
    s_xpan.composition = Composition::default().with_aspect(Size::new(w, h), ratio);
    s_xpan.border = Border {
        style: BorderStyle::Paper,
        ..Default::default()
    };
    s_xpan.date_stamp = DateStamp {
        mode: DateStampMode::Date,
    };

    let s_contrast = EditState {
        date_stamp: DateStamp {
            mode: DateStampMode::DateTime,
        },
        ..Default::default()
    };

    let cases = [
        render_case(&mut sched, 0, &s_night),
        render_case(&mut sched, 1, &s_bright),
        render_case(&mut sched, 2, &s_bw),
        render_case(&mut sched, 2, &s_border),
        render_case(&mut sched, 0, &s_xpan),
        render_case(&mut sched, 3, &s_contrast),
    ];

    // 拼成 2 列 × 3 行（每格最大 960×760），并在底部追加两张 3× 局部放大特写（暗景 Date & 亮景 DateTime）
    let cell_w = 960u32;
    let cell_h = 680u32;
    let zoom_h = 340u32;
    let out_w = cell_w * 2;
    let out_h = cell_h * 3 + zoom_h;
    let mut canvas = vec![24u8; (out_w * out_h * 4) as usize];
    for px in canvas.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }

    for (idx, (cw, ch, px)) in cases.iter().enumerate() {
        let col = (idx % 2) as u32;
        let row = (idx / 2) as u32;
        let scale = (f64::from(cell_w - 24) / f64::from(*cw))
            .min(f64::from(cell_h - 24) / f64::from(*ch))
            .min(1.0);
        let dw = (f64::from(*cw) * scale).round() as u32;
        let dh = (f64::from(*ch) * scale).round() as u32;
        let ox = col * cell_w + (cell_w - dw) / 2;
        let oy = row * cell_h + (cell_h - dh) / 2;
        for dy in 0..dh {
            let sy = ((f64::from(dy) / scale).floor() as u32).min(ch - 1);
            for dx in 0..dw {
                let sx = ((f64::from(dx) / scale).floor() as u32).min(cw - 1);
                let src = px[(sy * cw + sx) as usize];
                let dst = ((oy + dy) * out_w + (ox + dx)) as usize * 4;
                canvas[dst..dst + 4].copy_from_slice(&src);
            }
        }
    }

    // 底部 3× 特写：左为夜景 Date 右下角，右为亮景 DateTime 右下角
    for (slot, case_idx) in [(0u32, 0usize), (1u32, 1usize)] {
        let (cw, ch, px) = &cases[case_idx];
        let crop_w = 280u32.min(*cw);
        let crop_h = 100u32.min(*ch);
        let cx0 = cw - crop_w;
        let cy0 = ch - crop_h;
        let ox = slot * cell_w + (cell_w - crop_w * 3) / 2;
        let oy = cell_h * 3 + (zoom_h - crop_h * 3) / 2;
        for dy in 0..(crop_h * 3) {
            let sy = cy0 + dy / 3;
            for dx in 0..(crop_w * 3) {
                let sx = cx0 + dx / 3;
                let src = px[(sy * cw + sx) as usize];
                let dst = ((oy + dy) * out_w + (ox + dx)) as usize * 4;
                canvas[dst..dst + 4].copy_from_slice(&src);
            }
        }
    }

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let file = std::fs::File::create(&out_path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), out_w, out_h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&canvas).unwrap();
    println!("视觉验收拼版图已写出：{}", out_path.display());
}

/// 性能对照基准（需 --release 与真实 Metal GPU）：
/// 对比关闭、经典日期、日期+时间在 2560×1600 预览与 12/24/48 MP 分块导出下的真实耗时。
#[test]
#[ignore = "性能测量，使用 --release --ignored --nocapture 运行"]
fn bench_date_stamp_preview_and_export() {
    let Some(test_gpu) = gpu::gpu() else {
        return;
    };
    use std::sync::Arc;
    use std::time::Instant;

    use crate::chain::{self, EXPORT_TILE_SIZE};
    use crate::display_encode::{ChannelOrder, DisplaySpace};
    use crate::edit::{DateStamp, EditState};
    use crate::export_encode::{ExportBitDepth, ExportSpace};
    use crate::film::{FilmLibrary, FilmStock};
    use crate::input_transform::SourceColorSpace;
    use crate::schedule::{Phase, RenderRequest, RequestClock};

    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for id in ["kodak-portra-400", "kodak-portra-endura"] {
        let text = std::fs::read_to_string(data_dir.join(format!("{id}.toml"))).unwrap();
        stocks.push(FilmStock::from_toml(&text).unwrap());
    }
    let library = Arc::new(FilmLibrary::new(stocks).unwrap());
    let g = Gpu {
        device: &test_gpu.device,
        queue: &test_gpu.queue,
    };
    let clock = RequestClock::new();
    let dt = CaptureDateTime::new(2026, 12, 13, 16, 28, 9).unwrap();

    // 1. 2560×1600 预览帧时对比（命中负片缓存拖印放曝光 + 切换日期印记模式命中 FilmedFrameCache）
    let prev_src = Size::new(3840, 2400);
    let prev_pixels = vec![64u8; prev_src.pixels() as usize * 4];
    let prev_tex = test_gpu.upload_texture(
        wgpu::TextureFormat::Rgba8Uint,
        prev_src.width,
        prev_src.height,
        &prev_pixels,
    );
    let mut sched = chain::scheduler(
        &test_gpu.device,
        library.clone(),
        DisplaySpace::DisplayP3,
        ChannelOrder::Bgra,
    );
    sched.set_photo(g, prev_tex, &SourceColorSpace::srgb());
    sched.set_capture_time(Some(dt));

    let measure_preview =
        |sched: &mut crate::schedule::Scheduler, mode: DateStampMode| -> (f64, f64) {
            let mut st = EditState {
                date_stamp: DateStamp { mode },
                ..Default::default()
            };
            // 预热
            for _ in 0..3 {
                let r = sched
                    .render(
                        g,
                        RenderRequest {
                            seq: clock.issue(),
                            phase: Phase::Settled,
                            state: st.clone(),
                            display: Size::new(2560, 1600),
                        },
                        &clock,
                    )
                    .unwrap();
                let _ = test_gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: Some(r.submission),
                    timeout: None,
                });
            }
            let mut times = Vec::with_capacity(20);
            for i in 0..20 {
                st.print.exposure = -0.5 + 0.05 * f64::from(i);
                let t0 = Instant::now();
                let r = sched
                    .render(
                        g,
                        RenderRequest {
                            seq: clock.issue(),
                            phase: Phase::Interactive,
                            state: st.clone(),
                            display: Size::new(2560, 1600),
                        },
                        &clock,
                    )
                    .unwrap();
                let _ = test_gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: Some(r.submission),
                    timeout: None,
                });
                times.push(t0.elapsed().as_secs_f64() * 1e3);
            }
            times.sort_by(|a, b| a.total_cmp(b));
            (times[times.len() / 2], times[(times.len() * 95) / 100])
        };

    let (off_p50, off_p95) = measure_preview(&mut sched, DateStampMode::Off);
    let (date_p50, date_p95) = measure_preview(&mut sched, DateStampMode::Date);
    let (dt_p50, dt_p95) = measure_preview(&mut sched, DateStampMode::DateTime);
    println!(
        "2560×1600 预览（拖印放曝光）: Off p50={off_p50:.2}ms p95={off_p95:.2}ms | Date p50={date_p50:.2}ms p95={date_p95:.2}ms | DateTime p50={dt_p50:.2}ms p95={dt_p95:.2}ms"
    );

    // 切换日期模式命中 FilmedFrameCache
    let mut toggle_times = Vec::with_capacity(12);
    for i in 0..12 {
        let mode = if i % 2 == 0 {
            DateStampMode::Date
        } else {
            DateStampMode::DateTime
        };
        let st = EditState {
            date_stamp: DateStamp { mode },
            ..Default::default()
        };
        let t0 = Instant::now();
        let r = sched
            .render(
                g,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: st,
                    display: Size::new(2560, 1600),
                },
                &clock,
            )
            .unwrap();
        let _ = test_gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(r.submission),
            timeout: None,
        });
        toggle_times.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    toggle_times.sort_by(|a, b| a.total_cmp(b));
    println!(
        "2560×1600 切换日期模式（命中 FilmedFrameCache）: p50={:.2}ms p95={:.2}ms",
        toggle_times[toggle_times.len() / 2],
        toggle_times[(toggle_times.len() * 95) / 100]
    );

    // 2. 12 MP / 24 MP / 48 MP 全分辨率分块导出对比（Off vs DateTime）
    for (label, size) in [
        ("12MP", Size::new(4000, 3000)),
        ("24MP", Size::new(6000, 4000)),
        ("48MP", Size::new(8064, 6048)),
    ] {
        let pixels = vec![80u8; size.pixels() as usize * 4];
        let tex = test_gpu.upload_texture(
            wgpu::TextureFormat::Rgba8Uint,
            size.width,
            size.height,
            &pixels,
        );
        let mut exp = chain::export_scheduler(
            &test_gpu.device,
            library.clone(),
            ExportSpace::DisplayP3,
            ExportBitDepth::Bit8,
        );
        exp.set_photo(g, tex, &SourceColorSpace::srgb());
        exp.set_capture_time(Some(dt));

        let run_export = |exp: &mut crate::schedule::Scheduler, mode: DateStampMode| -> f64 {
            let st = EditState {
                date_stamp: DateStamp { mode },
                ..Default::default()
            };
            let t0 = Instant::now();
            let mut last_sub = None;
            let ok = exp.render_tiled(
                g,
                clock.issue(),
                &st,
                size,
                EXPORT_TILE_SIZE,
                &clock,
                |tile| {
                    last_sub = Some(tile.submission.clone());
                },
            );
            assert!(ok);
            if let Some(sub) = last_sub {
                let _ = test_gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: Some(sub),
                    timeout: None,
                });
            }
            t0.elapsed().as_secs_f64() * 1e3
        };
        // 预热一次
        let _ = run_export(&mut exp, DateStampMode::Off);
        let ms_off = run_export(&mut exp, DateStampMode::Off);
        let ms_on = run_export(&mut exp, DateStampMode::DateTime);
        println!(
            "{label} ({}×{}) 分块导出 (tile=1024): Off={ms_off:.1}ms | DateTime={ms_on:.1}ms (Δ={:+.1}ms)",
            size.width,
            size.height,
            ms_on - ms_off
        );
    }
}

#[test]
fn vignette_preserves_corner_gray_order() {
    let size = Size::new(3024, 4032);
    for level in crate::edit::Vignette::ALL {
        let mut prev = 0.0;
        // 角点衰减最大，密采样穿过暗部保护的整个过渡区。
        for i in 1..=5000 {
            let y = f64::from(i) / 100_000.0;
            let out = reference::vignette_pixel(level, size, 0, 0, [y; 3])[0];
            assert!(out > prev, "{level:?} Y={y}: {prev} → {out}");
            prev = out;
        }
    }
}

#[test]
fn vignette_reference_and_global_patch_match_all_levels() {
    use crate::edit::Vignette;
    let size = Size::new(101, 75);
    let eval = |level, x, y, c| reference::vignette_pixel(level, size, x, y, [c; 3])[0];
    for (level, ev) in Vignette::ALL.into_iter().zip([0.0_f64, 0.45, 1.25, 2.20]) {
        assert_eq!(eval(level, 50, 37, 0.18), 0.18);
        let mid = eval(level, 0, 0, 0.18);
        assert_eq!(mid, eval(level, 100, 74, 0.18));
        let corner = -ev * 15476.0 / 15826.0;
        assert!((mid - 0.18 * corner.exp2()).abs() < 1e-12);
        assert!((eval(level, 0, 0, 1.0) - (0.15 * corner).exp2()).abs() < 1e-12);
        // 极暗部保护：Y <= 0.002 无衰减，0.002..0.045 平滑过渡防边角阴影踩死黑。
        assert!((eval(level, 0, 0, 0.001) - 0.001).abs() < 1e-12);
        if ev > 0.0 {
            let shadow_ratio = eval(level, 0, 0, 0.015) / 0.015;
            assert!(shadow_ratio > corner.exp2() && shadow_ratio < 1.0);
        }
    }
    let Some(gpu) = gpu::gpu() else { return };
    let g = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    let composer = DateStampComposer::new(&gpu.device);
    let patch = Size::new(38, 23);
    let data: Vec<_> = (0..patch.pixels())
        .flat_map(|i| {
            // 最下行靠近右下角，覆盖最容易出现反转的暗部灰阶。
            let v = if i / 38 == 22 {
                0.045 - (i % 38) as f32 * 0.0005
            } else {
                (i % 38) as f32 / 37.0
            };
            [v, v * 0.95, v * 0.8, 0.5]
        })
        .collect();
    let src = upload_rgba32f(gpu, patch, &data);
    let dst = DateStampComposer::create_output(&gpu.device, Size::new(36, 20));
    for level in Vignette::ALL {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        composer.record_finish(
            g,
            &mut enc,
            size,
            level,
            None,
            &src,
            [63, 52],
            [65, 55],
            &dst,
        );
        gpu.submit_and_wait(enc);
        let mut err = 0.0_f64;
        for (i, p) in gpu.read_rgba32f(&dst).iter().enumerate() {
            let x = i % 36;
            // 目标图块相对源纹理的偏移为 (65 - 63, 55 - 52)。
            let j = ((i / 36 + 3) * 38 + x + 2) * 4;
            let rgb = [data[j], data[j + 1], data[j + 2]].map(f64::from);
            let expected =
                reference::vignette_pixel(level, size, 65 + x as u32, 55 + (i / 36) as u32, rgb);
            assert_eq!(p[3], 0.5);
            for ch in 0..3 {
                err = err.max((expected[ch] - f64::from(p[ch])).abs());
            }
        }
        eprintln!("{level:?} 暗角最大绝对误差 {err:e}（上限 1e-5）");
        assert!(err <= 1e-5);
    }
}
