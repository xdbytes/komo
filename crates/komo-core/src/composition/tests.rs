use super::{
    AspectPreset, Composition, CompositionComposer, CompositionDispatch, CropHandle, reference,
};
use crate::border;
use crate::chain;
use crate::display_encode::{ChannelOrder, DisplaySpace};
use crate::edit::{Border, BorderStyle, EditState};
use crate::export_encode::{ExportBitDepth, ExportSpace};
use crate::film::tests::gpu::{handles, library as load_test_library};
use crate::film::{Frame, NegativeStage, PrintStage};
use crate::histogram::{GpuHistogram, HistogramRaw};
use crate::input_transform::SourceColorSpace;
use crate::pipeline::{Pipeline, RenderGeometry, Size};
use crate::schedule::{Phase, RenderRegion, RenderRequest, RequestClock, Scheduler};
use crate::testing::gpu::{self as test_gpu, TestGpu};

const EPS: f64 = 1e-8;

#[test]
fn reset_and_four_turns_preserve_the_upright_source() {
    let mut state = Composition::default();
    let size = Size::new(5, 3);
    let expected = [[0.5, 0.5], [0.5, 2.5], [4.5, 2.5], [4.5, 0.5]];
    for (q, corner) in expected.into_iter().enumerate() {
        let layout = state.layout(size).unwrap();
        assert_eq!(
            layout.image_size,
            if q % 2 == 0 { size } else { Size::new(3, 5) }
        );
        assert_eq!(layout.image_to_source([0.5, 0.5]), corner);
        assert_eq!(layout.source_to_image(corner), [0.5, 0.5]);
        state.rotate_clockwise();
    }
    assert_eq!(state, Composition::default());
}

#[test]
fn asymmetric_crop_has_no_half_pixel_shift_or_extra_rotation() {
    let mut state = Composition {
        crop: [0.1, 0.25, 0.8, 0.75],
        aspect: Some(Size::new(1, 1)),
        ..Default::default()
    };
    for _ in 0..4 {
        let size = Size::new(10, 8);
        let normal = state.layout(size).unwrap();
        assert_eq!(normal.image_size, Size::new(4, 4));
        assert_eq!(normal.image_to_source([2.0, 2.0]), [4.0, 4.0]);
        state.flip_horizontal();
        let flipped = state.layout(size).unwrap();
        assert_eq!(
            flipped.image_to_source([0.5, 1.5]),
            normal.image_to_source([3.5, 1.5])
        );
        state.flip_horizontal();
        assert_eq!(state.layout(size).unwrap(), normal);
        state.rotate_clockwise();
    }
}

#[test]
fn ratios_and_portrait_toggle_use_the_output_axes() {
    for (rw, rh) in [(1, 1), (3, 2), (4, 3), (4, 5), (16, 9), (65, 24)] {
        let mut state = Composition {
            aspect: Some(Size::new(rw, rh)),
            ..Default::default()
        };
        let source = Size::new(8064, 6048);
        let image = state.layout(source).unwrap().image_size;
        assert!(image.width == source.width || image.height == source.height);
        assert!((image.width * rh).abs_diff(image.height * rw) < rw.max(rh));
        state.rotate_clockwise();
        assert_eq!(
            state.layout(source).unwrap().image_size,
            Size::new(image.height, image.width)
        );
    }
}

#[test]
fn tilted_corners_stay_in_crop_and_mapping_round_trips() {
    for angle in [-45.0, -11.2, 0.0, 0.01, 32.0, 45.0] {
        let mut state = Composition {
            crop: [0.25, 0.125, 0.75, 0.875],
            aspect: Some(Size::new(65, 24)),
            straighten_degrees: angle,
            ..Default::default()
        };
        let start = state;
        let source = Size::new(6048, 8064);
        for _ in 0..4 {
            let layout = state.layout(source).unwrap();
            let w = f64::from(layout.image_size.width);
            let h = f64::from(layout.image_size.height);
            state.flip_horizontal();
            let flipped = state.layout(source).unwrap();
            assert_eq!(flipped.image_size, layout.image_size);
            for p in [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h], [0.5, 0.5]] {
                let [x, y] = layout.image_to_source(p);
                assert!((1512.0 - EPS..=4536.0 + EPS).contains(&x));
                assert!((1008.0 - EPS..=7056.0 + EPS).contains(&y));
                let mirror = flipped.image_to_source([w - p[0], p[1]]);
                let back = layout.source_to_image([x, y]);
                for i in 0..2 {
                    assert!((back[i] - p[i]).abs() < EPS);
                    assert!((mirror[i] - [x, y][i]).abs() < EPS);
                }
            }
            state.flip_horizontal();
            state.rotate_clockwise();
        }
        assert_eq!(state, start);
    }
}

#[test]
fn border_and_scaled_region_refer_to_the_same_source_point() {
    let layout = Composition {
        quarter_turns: 1,
        ..Default::default()
    }
    .layout(Size::new(4000, 3000))
    .unwrap();
    let frame = border::compute_layout(
        layout.image_size,
        &Border {
            style: BorderStyle::StripSuper16,
            ..Default::default()
        },
    );
    assert_eq!(frame.intersect_photo([0, 0], Size::new(1, 1)), None);
    let [x, y] = frame.image_offset;
    let (point, _) = frame
        .intersect_photo([x + 200, y + 400], Size::new(512, 512))
        .unwrap();
    let preview = RenderGeometry {
        source: layout.image_size,
        size: Size::new(1500, 2000),
        tile_origin: [100, 200],
        tile_size: Some(Size::new(256, 256)),
    };
    let [px, py, ..] = preview.source_rect();
    assert_eq!(point.map(f64::from), [px, py]);
    assert_eq!(layout.image_to_source([px, py]), [400.0, 2800.0]);
}

#[test]
fn invalid_geometry_cannot_create_empty_or_out_of_bounds_output() {
    let full = Composition::default();
    assert!(full.layout(Size::new(0, 1)).is_none());
    for state in [
        Composition {
            crop: [0.2, 0.0, 0.1, 1.0],
            ..full
        },
        Composition {
            crop: [0.0, 0.0, 1.0, 1.1],
            ..full
        },
        Composition {
            crop: [0.0, f64::NAN, 1.0, 1.0],
            ..full
        },
        Composition {
            crop: [0.0, 0.0, 0.001, 1.0],
            ..full
        },
        Composition {
            quarter_turns: 4,
            ..full
        },
        Composition {
            straighten_degrees: f64::INFINITY,
            ..full
        },
        Composition {
            aspect: Some(Size::new(1, 0)),
            ..full
        },
        Composition {
            aspect: Some(Size::new(65, 1)),
            ..full
        },
    ] {
        assert!(state.layout(Size::new(10, 10)).is_none());
    }
}

#[test]
fn presets_orientation_toggle_and_stage_drag_behave_consistently() {
    let source = Size::new(6000, 4000);
    // 全部固定比例预设均可解析并反推识别。
    for preset in AspectPreset::ALL {
        let ratio = preset.ratio_for(source, false);
        let comp = Composition::default().with_aspect(source, ratio);
        let layout = comp.layout(source).expect("预设构图必须可解");
        assert!(layout.image_size.width >= 1 && layout.image_size.height >= 1);
        if preset != AspectPreset::Original {
            assert_eq!(AspectPreset::detect(comp.aspect, source), Some(preset));
        }
    }
    // 非标准原图比例识别为 Original。
    let non_std = Size::new(6048, 4024);
    let orig_ratio = AspectPreset::Original.ratio_for(non_std, false);
    assert_eq!(
        AspectPreset::detect(orig_ratio, non_std),
        Some(AspectPreset::Original)
    );

    // 顺逆时针互逆。
    let mut c = Composition {
        crop: [0.1, 0.2, 0.85, 0.9],
        aspect: Some(Size::new(16, 9)),
        ..Default::default()
    };
    let start = c;
    c.rotate_clockwise();
    assert_eq!(c.aspect, Some(Size::new(9, 16)));
    c.rotate_counterclockwise();
    assert_eq!(c, start);

    // 横竖比例切换。
    let toggled = c.toggle_orientation(source);
    assert_eq!(toggled.aspect, Some(Size::new(9, 16)));
    let toggled_back = toggled.toggle_orientation(source);
    assert_eq!(toggled_back.aspect, Some(Size::new(16, 9)));

    // 固定 1:1 比例切换后应自动收紧 crop，允许立即横向平移。
    let sq = Composition::default().with_aspect(source, Some(Size::new(1, 1)));
    assert_eq!(sq.effective_size(source), Size::new(4000, 4000));
    let moved = sq.apply_stage_drag(source, CropHandle::Move, [-0.1, 0.0]);
    assert_eq!(moved.effective_size(source), Size::new(4000, 4000));
    assert!(moved.crop[0] < sq.crop[0] - 0.05);

    // 固定 16:9 拖动四角保持比例严格不漂移。
    let wide = Composition::default().with_aspect(source, Some(Size::new(16, 9)));
    let shrunk = wide.apply_stage_drag(source, CropHandle::BottomRight, [-0.25, -0.25]);
    let shrunk_sz = shrunk.effective_size(source);
    assert!(shrunk_sz.width < wide.effective_size(source).width);
    assert!((shrunk_sz.width * 9).abs_diff(shrunk_sz.height * 16) <= 16);

    // 水平校正舞台：旋转全图包含裁剪框且拖动移动不越界、保持有效尺寸稳定。
    let tilted = Composition {
        crop: [0.1, 0.1, 0.9, 0.9],
        straighten_degrees: 12.5,
        aspect: Some(Size::new(3, 2)),
        ..Default::default()
    };
    let stage = tilted.crop_stage_layout(source);
    assert!(stage.crop_rect[0] > 0.0 && stage.crop_rect[2] < 1.0);
    assert!(stage.crop_rect[1] > 0.0 && stage.crop_rect[3] < 1.0);
    let moved_tilted = tilted.apply_stage_drag(source, CropHandle::Move, [0.05, -0.04]);
    assert_eq!(
        moved_tilted.effective_size(source),
        tilted.effective_size(source)
    );
}

fn upload_rgba32f(tgpu: &TestGpu, size: Size, pixels: &[[f64; 3]]) -> wgpu::Texture {
    let mut bytes = Vec::with_capacity(pixels.len() * 16);
    for px in pixels {
        for v in [px[0] as f32, px[1] as f32, px[2] as f32, 1.0f32] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    tgpu.upload_texture(
        wgpu::TextureFormat::Rgba32Float,
        size.width,
        size.height,
        &bytes,
    )
}

fn synthetic_linear(size: Size) -> Vec<[f64; 3]> {
    let mut out = Vec::with_capacity(size.pixels() as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let fx = f64::from(x) / f64::from(size.width.max(1));
            let fy = f64::from(y) / f64::from(size.height.max(1));
            // 含平滑斜坡、高频网格与局部亮斑，覆盖细节、边缘与锯齿检查。
            let wave = 0.08 * ((f64::from(x) * 0.7 + f64::from(y) * 0.4).sin());
            let spot = if (x as i32 - 36).pow(2) + (y as i32 - 22).pow(2) <= 9 {
                0.75
            } else {
                0.0
            };
            out.push([
                (0.15 + 0.65 * fx + wave + spot).max(0.0),
                (0.12 + 0.60 * fy - 0.5 * wave + spot * 0.6).max(0.0),
                (0.10 + 0.50 * (1.0 - fx) * fy + 0.3 * wave).max(0.0),
            ]);
        }
    }
    out
}

fn synthetic_u16_texture(tgpu: &TestGpu, size: Size) -> wgpu::Texture {
    let mut bytes = Vec::with_capacity((size.pixels() * 8) as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let fx = f64::from(x) / f64::from(size.width.max(1));
            let fy = f64::from(y) / f64::from(size.height.max(1));
            // 在裁剪框外部放一个强高光光源（x < 20, y < 20），检验光晕/散射跨裁剪边不变性。
            let outside_light = if x < 20 && y < 20 { 1.0 } else { 0.0 };
            let r = ((0.18 + 0.55 * fx + outside_light).min(1.0) * 65535.0).round() as u16;
            let g = ((0.16 + 0.50 * fy + outside_light * 0.9).min(1.0) * 65535.0).round() as u16;
            let b = ((0.20 + 0.45 * (1.0 - fx) + outside_light * 0.8).min(1.0) * 65535.0).round()
                as u16;
            for v in [r, g, b, 65535u16] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    tgpu.upload_texture(
        wgpu::TextureFormat::Rgba16Uint,
        size.width,
        size.height,
        &bytes,
    )
}

/// D-05 逐级对比：GPU `CompositionComposer` 与 CPU f64 参考在精确直通（纯裁剪/90°/镜像）与 Lanczos-3（±45° 水平校正）下严格吻合。
#[test]
fn gpu_composition_matches_f64_reference_exact_and_lanczos3() {
    let Some(tgpu) = test_gpu::gpu() else {
        return;
    };
    let gpu = handles(tgpu);
    let composer = CompositionComposer::new(&tgpu.device);
    let source = Size::new(96, 72);
    // 将源像素先量化到 f32 精度（与上传至 rgba32float 纹理的输入完全一致），以便精确验证直通 0.0 误差。
    let src_pixels: Vec<[f64; 3]> = synthetic_linear(source)
        .into_iter()
        .map(|p| p.map(|v| f64::from(v as f32)))
        .collect();
    let src_tex = upload_rgba32f(tgpu, source, &src_pixels);

    let cases = [
        // 纯裁剪（精确整数直通：要求误差 0.0）
        (
            Composition {
                crop: [0.125, 0.125, 0.875, 0.875],
                ..Default::default()
            },
            0.0,
        ),
        // 90° 旋转 + 水平镜像（精确整数直通：要求误差 0.0）
        (
            Composition {
                crop: [0.1, 0.2, 0.85, 0.9],
                mirror_x: true,
                quarter_turns: 1,
                ..Default::default()
            },
            0.0,
        ),
        // 270° 旋转（精确整数直通：要求误差 0.0）
        (
            Composition {
                quarter_turns: 3,
                ..Default::default()
            },
            0.0,
        ),
        // 正向水平校正 + 16:9（Lanczos-3：≤ 1e-5）
        (
            Composition {
                crop: [0.05, 0.05, 0.95, 0.95],
                straighten_degrees: 14.3,
                aspect: Some(Size::new(16, 9)),
                ..Default::default()
            },
            1e-5,
        ),
        // 负向极端校正 -37.5° + 镜像 + 90° + 65:24（Lanczos-3：≤ 1e-5）
        (
            Composition {
                crop: [0.0, 0.0, 1.0, 1.0],
                mirror_x: true,
                quarter_turns: 1,
                straighten_degrees: -37.5,
                aspect: Some(Size::new(65, 24)),
            },
            1e-5,
        ),
    ];

    for (comp, threshold) in cases {
        let layout = comp.layout(source).unwrap();
        let out_size = layout.image_size;
        let expected = reference::compose_image(&src_pixels, source, layout, out_size);
        let plan = layout.sample_plan(source, source, out_size, [0, 0], out_size);
        let dispatch = CompositionDispatch::from_sample_plan(&plan, [0, 0]);
        let dst = CompositionComposer::create_output(&tgpu.device, out_size);
        let mut encoder = tgpu.device.create_command_encoder(&Default::default());
        composer.record(gpu, &mut encoder, &dispatch, &src_tex, &dst);
        tgpu.submit_and_wait(encoder);
        let got = tgpu.read_rgba32f(&dst);

        let mut max_err = 0.0f64;
        for (g, e) in got.iter().zip(&expected) {
            for ch in 0..3 {
                let err = (f64::from(g[ch]) - e[ch]).abs();
                max_err = max_err.max(err);
            }
        }
        eprintln!(
            "composition GPU vs f64 ({comp:?}): max_err={max_err:.2e}, threshold={threshold:.2e}"
        );
        assert!(
            max_err <= threshold,
            "构图 GPU 与 f64 参考偏差超阈值：max_err={max_err:.2e} > {threshold:.2e} ({comp:?})"
        );
    }
}

/// 验收条件 4 & 5.5：等价成像条件下，纯裁剪 1:1 整链线性输出（含颗粒、光晕、散射、DIR）
/// 与完整未裁成片对应子区域逐像素一致（画幅、颗粒坐标、光晕尺度与跨边界邻域均严格不变）。
#[test]
fn pure_crop_film_output_matches_uncropped_subregion_with_grain_and_halation() {
    let Some(tgpu) = test_gpu::gpu() else {
        return;
    };
    let gpu = handles(tgpu);
    let library = load_test_library();
    let source = Size::new(160, 120);
    let photo = synthetic_u16_texture(tgpu, source);
    let cs = SourceColorSpace::srgb();

    let film_pipeline = Pipeline::new(vec![
        Box::new(NegativeStage::new(&tgpu.device, library.clone())),
        Box::new(PrintStage::new(&tgpu.device, library)),
    ])
    .unwrap();
    let mut scheduler = Scheduler::new(film_pipeline).unwrap();
    scheduler.set_photo(gpu, photo, &cs);
    let clock = RequestClock::new();

    let mut base_state = EditState::default();
    base_state.film.frame = Frame::F135;
    base_state.film.halation = 60.0;
    base_state.film.grain = 1.5;

    // 1. 完整未裁成片（线性 Rec.2020）
    let full_rendered = scheduler
        .render(
            gpu,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: base_state.clone(),
                display: source,
            },
            &clock,
        )
        .unwrap();
    let full_px = tgpu.read_rgba32f(&full_rendered.texture);

    // 2. 纯裁剪子区域 [0.2, 0.25, 0.85, 0.85] → x ∈ [32, 136), y ∈ [30, 102)
    let mut cropped_state = base_state;
    cropped_state.composition = Composition {
        crop: [0.2, 0.25, 0.85, 0.85],
        ..Default::default()
    };
    let layout = cropped_state.composition.layout(source).unwrap();
    assert_eq!(layout.origin, [32.0, 30.0]);
    assert_eq!(layout.image_size, Size::new(104, 72));

    let cropped_rendered = scheduler
        .render(
            gpu,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: cropped_state,
                display: layout.image_size,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(cropped_rendered.geometry.output_size(), layout.image_size);
    let cropped_px = tgpu.read_rgba32f(&cropped_rendered.texture);

    let mut max_diff = 0.0f32;
    for y in 0..layout.image_size.height {
        for x in 0..layout.image_size.width {
            let c = cropped_px[(y * layout.image_size.width + x) as usize];
            let f = full_px[((y + 30) * source.width + (x + 32)) as usize];
            for ch in 0..3 {
                max_diff = max_diff.max((c[ch] - f[ch]).abs());
            }
        }
    }
    eprintln!("纯裁剪 1:1 整链线性输出 vs 完整未裁对应子区域最大误差：{max_diff:.2e}");
    assert!(
        max_diff <= 1e-6,
        "纯裁剪与完整成片对应子区域出现偏差：{max_diff:.2e}（说明颗粒/光晕/邻域未保持原片坐标不变）"
    );
}

/// 验收条件 5–8：含水平校正、旋转、镜像、全部边框、分块导出零接缝、原图对比与直方图有效区统计。
#[test]
fn tiled_export_borders_histogram_original_and_crop_preview_work_end_to_end() {
    let Some(tgpu) = test_gpu::gpu() else {
        return;
    };
    let gpu = handles(tgpu);
    let library = load_test_library();
    let source = Size::new(144, 108);
    let cs = SourceColorSpace::srgb();
    let clock = RequestClock::new();

    // 1. 分块 16 位导出 vs 整幅导出零接缝（含水平校正 + 旋转 + 镜像 + 边框）
    let state = EditState {
        composition: Composition {
            crop: [0.05, 0.08, 0.92, 0.94],
            mirror_x: true,
            quarter_turns: 1,
            straighten_degrees: 11.5,
            aspect: Some(Size::new(4, 3)),
        },
        border: Border {
            style: BorderStyle::Strip135,
            ..Default::default()
        },
        ..Default::default()
    };

    let photo_full = synthetic_u16_texture(tgpu, source);
    let mut exp_sched = chain::export_scheduler(
        &tgpu.device,
        library.clone(),
        ExportSpace::Srgb,
        ExportBitDepth::Bit16,
    );
    exp_sched.set_photo(gpu, photo_full, &cs);
    exp_sched.set_photo_seed(42);
    let canvas_layout = exp_sched.canvas_layout(&state).unwrap();
    let eff = state.composition.effective_size(source);
    assert_eq!(canvas_layout.image_size, eff);
    assert!(canvas_layout.canvas_size.width > eff.width);
    assert!(canvas_layout.canvas_size.height > eff.height);

    // 整幅（超大 tile_size）vs 分块（tile_size = 32）逐像素比对
    let full_canvas = canvas_layout.canvas_size;
    let mut single_buf = vec![[0u16; 4]; full_canvas.pixels() as usize];
    assert!(exp_sched.render_tiled(
        gpu,
        clock.issue(),
        &state,
        full_canvas,
        512,
        &clock,
        |tile| {
            let data = tgpu.read_rgba16u(&tile.texture);
            let tw = tile.texture.width() as usize;
            for dy in 0..tile.core_size.height as usize {
                for dx in 0..tile.core_size.width as usize {
                    let src_idx = (tile.core_offset[1] as usize + dy) * tw
                        + (tile.core_offset[0] as usize + dx);
                    let dst_idx = (tile.origin[1] as usize + dy) * full_canvas.width as usize
                        + (tile.origin[0] as usize + dx);
                    single_buf[dst_idx] = data[src_idx];
                }
            }
        }
    ));

    let mut tiled_buf = vec![[0u16; 4]; full_canvas.pixels() as usize];
    assert!(exp_sched.render_tiled(
        gpu,
        clock.issue(),
        &state,
        full_canvas,
        32,
        &clock,
        |tile| {
            let data = tgpu.read_rgba16u(&tile.texture);
            let tw = tile.texture.width() as usize;
            for dy in 0..tile.core_size.height as usize {
                for dx in 0..tile.core_size.width as usize {
                    let src_idx = (tile.core_offset[1] as usize + dy) * tw
                        + (tile.core_offset[0] as usize + dx);
                    let dst_idx = (tile.origin[1] as usize + dy) * full_canvas.width as usize
                        + (tile.origin[0] as usize + dx);
                    tiled_buf[dst_idx] = data[src_idx];
                }
            }
        }
    ));

    let max_lsb = single_buf
        .iter()
        .zip(&tiled_buf)
        .flat_map(|(a, b)| (0..3).map(move |c| a[c].abs_diff(b[c])))
        .max()
        .unwrap_or(0);
    eprintln!("含水平校正 + 135 边框 16 位分块 vs 整幅最大差：{max_lsb} LSB");
    assert!(max_lsb <= 1, "分块与整幅存在接缝或精度偏差：{max_lsb} LSB");

    // 2. 全部 6 种边框样式在构图后均可正确渲染且 image_rect 严格对应有效画面
    let photo_prev = synthetic_u16_texture(tgpu, source);
    let mut prev_sched = chain::scheduler(
        &tgpu.device,
        library,
        DisplaySpace::Srgb,
        ChannelOrder::Rgba,
    );
    prev_sched.set_photo(gpu, photo_prev, &cs);
    prev_sched.set_photo_seed(42);
    let hist = GpuHistogram::new(&tgpu.device);

    for style in BorderStyle::ALL {
        let mut s = state.clone();
        s.border.style = style;
        let rendered = prev_sched
            .render(
                gpu,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: s.clone(),
                    display: Size::new(200, 200),
                },
                &clock,
            )
            .unwrap();
        let expected_layout = border::compute_layout(eff, &s.border);
        assert_eq!(rendered.geometry.source, expected_layout.canvas_size);

        // 原图对比必须具备完全相同的画布与有效区几何，避免对比跳变。
        let orig = prev_sched
            .render_original(
                gpu,
                clock.issue(),
                Phase::Settled,
                &s,
                &cs,
                Size::new(200, 200),
                None,
            )
            .unwrap();
        assert_eq!(orig.geometry, rendered.geometry);
        assert_eq!(orig.image_rect, rendered.image_rect);

        // 直方图仅统计 image_rect 有效画面区域。
        let mut enc = tgpu.device.create_command_encoder(&Default::default());
        hist.record_in_rect(
            gpu,
            &mut enc,
            &rendered.texture,
            ChannelOrder::Rgba,
            Some(rendered.image_rect),
        );
        tgpu.submit_and_wait(enc);
        let words: Vec<u32> = tgpu
            .read_vec4_u32(hist.output_buffer())
            .into_iter()
            .flatten()
            .collect();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let raw = HistogramRaw::from_bytes(&bytes);
        assert!(raw.samples > 0);
    }

    // 3. 100% 局部视口（含边框）与裁剪舞台预览均正常渲染。
    let region_rendered = prev_sched
        .render_region(
            gpu,
            clock.issue(),
            Phase::Settled,
            &state,
            full_canvas,
            RenderRegion {
                origin: [10, 12],
                size: Size::new(48, 40),
            },
            &clock,
        )
        .unwrap();
    assert_eq!(region_rendered.geometry.output_size(), Size::new(48, 40));

    let crop_stage_rendered = prev_sched
        .render_crop_preview(
            gpu,
            clock.issue(),
            Phase::Settled,
            &state,
            Size::new(200, 200),
            [0.02, 0.02, 0.02],
            &clock,
        )
        .unwrap();
    assert!(crop_stage_rendered.geometry.output_size().pixels() > 0);
}
