//! 胶片边框模块的单元测试与 GPU vs f64 参考逐像素误差校验（规格 `docs/specs/border.md` 第 7 节）。

use super::*;
use crate::film::StockKind;
use crate::pipeline::{Gpu, Size};
use crate::testing::gpu::{self, TestGpu};

fn upload_rgba32f(gpu: &TestGpu, size: Size, pixels: &[[f32; 4]]) -> wgpu::Texture {
    let mut bytes = Vec::with_capacity(pixels.len() * 16);
    for p in pixels {
        for c in p {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    gpu.upload_texture(
        wgpu::TextureFormat::Rgba32Float,
        size.width,
        size.height,
        &bytes,
    )
}

/// GPU 与 f64 参考在线性 Rec.2020 域的最大通道绝对误差阈值（规格第 7 节）。
const MAX_LINEAR_ERR: f64 = 2.0e-3;
/// 整幅 GPU 与分块 GPU 的最大通道绝对误差阈值（规格第 7 节）。
const MAX_TILE_ERR: f64 = 1.0e-5;

#[test]
fn layout_preserves_image_and_rotates_for_portrait() {
    let land = Size::new(600, 400);
    let port = Size::new(400, 600);

    let none = compute_layout(land, &Border::default());
    assert_eq!(none.canvas_size, land);
    assert_eq!(none.image_offset, [0, 0]);

    let strip135 = Border {
        style: BorderStyle::Strip135,
        ..Border::default()
    };
    let s_land = compute_layout(land, &strip135);
    let s_port = compute_layout(port, &strip135);
    // 横图齿孔带在上下，竖图自动旋转到左右且比例完全对称
    assert!(s_land.image_offset[1] > s_land.image_offset[0]);
    assert_eq!(s_land.image_offset[0], s_port.image_offset[1]);
    assert_eq!(s_land.image_offset[1], s_port.image_offset[0]);

    // Super 16 横图左侧单排齿孔 > 右侧，竖图顶部单排齿孔 > 底部
    let strip_s16 = Border {
        style: BorderStyle::StripSuper16,
        ..Border::default()
    };
    let s16_land = compute_layout(land, &strip_s16);
    let s16_port = compute_layout(port, &strip_s16);
    let right_land =
        s16_land.canvas_size.width - s16_land.image_size.width - s16_land.image_offset[0];
    assert!(s16_land.image_offset[0] > right_land * 3);
    let bot_port =
        s16_port.canvas_size.height - s16_port.image_size.height - s16_port.image_offset[1];
    assert!(s16_port.image_offset[1] > bot_port * 3);
}

#[test]
fn fingerprint_is_deterministic_and_content_sensitive() {
    let size = Size::new(3000, 2000);
    let a = vec![42u8; 4096];
    let mut b = a.clone();
    b[1024] = 99;
    assert_eq!(
        photo_fingerprint_u8(size, &a),
        photo_fingerprint_u8(size, &a)
    );
    assert_ne!(
        photo_fingerprint_u8(size, &a),
        photo_fingerprint_u8(size, &b)
    );
    assert_ne!(
        photo_fingerprint_size(Size::new(3000, 2000)),
        photo_fingerprint_size(Size::new(2000, 3000))
    );
}

#[test]
fn glyph_atlas_has_valid_interior_and_exterior() {
    let atlas = glyphs::atlas_bytes();
    assert_eq!(atlas.len(), (glyphs::ATLAS_W * glyphs::ATLAS_H) as usize);
    for g in 0..glyphs::GLYPH_COUNT {
        let mut min_d = f64::INFINITY;
        let mut max_d = f64::NEG_INFINITY;
        for y in 0..glyphs::GLYPH_H {
            for x in 0..glyphs::GLYPH_W {
                let d = glyphs::sample_glyph_sdf(
                    atlas,
                    g,
                    f64::from(x) / f64::from(glyphs::GLYPH_W - 1),
                    f64::from(y) / f64::from(glyphs::GLYPH_H - 1),
                );
                min_d = min_d.min(d);
                max_d = max_d.max(d);
            }
        }
        assert!(min_d < 0.0, "字形 {g} 缺少内部区域");
        assert!(max_d > 0.0, "字形 {g} 缺少外部区域");
    }
}

#[test]
fn markings_cover_built_in_stocks_and_fallback() {
    let p400 = stock_markings("kodak-portra-400", "Kodak Portra 400", StockKind::Negative);
    assert_eq!(p400.primary, "KODAK PORTRA 400");
    assert!(p400.warm_base);

    let tx = stock_markings("kodak-tri-x-400", "Kodak Tri-X 400", StockKind::BwNegative);
    assert_eq!(tx.primary, "KODAK 400TX");
    assert!(!tx.warm_base);

    let custom = stock_markings("custom-film-99", "Custom Film 99", StockKind::Reversal);
    assert_eq!(custom.primary, "CUSTOM FILM 99");
    assert_eq!(custom.slide_process, "E-6 PROCESS");
}

#[test]
fn markings_never_overlap_or_clip_across_aspect_ratios_and_stocks() {
    let sizes = [
        Size::new(1000, 1000), // 1:1 中画幅 6x6
        Size::new(1200, 900),  // 4:3
        Size::new(1500, 1000), // 3:2
        Size::new(1920, 1080), // 16:9
        Size::new(2390, 1000), // 2.39:1 宽银幕电影
        Size::new(2708, 1000), // 65:24 XPan
        Size::new(900, 1200),  // 3:4 竖图
        Size::new(1080, 1920), // 9:16 竖图
        Size::new(1000, 2390), // 9:21 超长竖图
    ];
    let stocks = [
        ("kodak-portra-400", "Kodak Portra 400", StockKind::Negative),
        (
            "fujifilm-reala-500d",
            "Fujifilm Reala 500D",
            StockKind::Negative,
        ),
        (
            "kodak-vision3-500t",
            "Kodak VISION3 500T",
            StockKind::Negative,
        ),
        (
            "fujichrome-provia-100f",
            "Fujichrome Provia 100F",
            StockKind::Reversal,
        ),
        (
            "kodak-ektachrome-e100",
            "Kodak Ektachrome E100",
            StockKind::Reversal,
        ),
        ("kodak-tri-x-400", "Kodak Tri-X 400", StockKind::BwNegative),
        (
            "custom-ultra-long",
            "Experimental Ultra Wide Cinema Film 800T",
            StockKind::Negative,
        ),
    ];
    let styles = [
        BorderStyle::Strip135,
        BorderStyle::Strip120,
        BorderStyle::StripSuper16,
        BorderStyle::Slide,
    ];

    for &style in &styles {
        let border = Border {
            style,
            ..Border::default()
        };
        for &size in &sizes {
            for &(id, name, kind) in &stocks {
                let markings = stock_markings(id, name, kind);
                let plan = BorderRenderPlan::build(size, &border, &markings, 0x1357_9BDF);
                let cw = f64::from(plan.layout.canvas_size.width);
                let ch = f64::from(plan.layout.canvas_size.height);

                // 收集全部边码元素的轴对齐包围盒 (x0, y0, x1, y1, label)
                let mut boxes: Vec<(f64, f64, f64, f64, String)> = Vec::new();
                for (i, run) in plan.text_runs[..plan.text_run_count].iter().enumerate() {
                    let half_u = 0.5 * ((run.len.saturating_sub(1) as f64) * run.step + run.char_w);
                    let half_v = 0.5 * (run.char_w * 1.5);
                    let half_x = half_u * run.dir_x.abs() + half_v * run.dir_y.abs();
                    let half_y = half_u * run.dir_y.abs() + half_v * run.dir_x.abs();
                    boxes.push((
                        run.center_x - half_x,
                        run.center_y - half_y,
                        run.center_x + half_x,
                        run.center_y + half_y,
                        format!("text#{i}"),
                    ));
                }
                for (i, bar) in plan.dx_bars[..plan.dx_bar_count].iter().enumerate() {
                    let half_u = 0.5 * bar.length;
                    let half_v = 0.5 * bar.thickness;
                    let half_x = half_u * bar.dir_x.abs() + half_v * bar.dir_y.abs();
                    let half_y = half_u * bar.dir_y.abs() + half_v * bar.dir_x.abs();
                    boxes.push((
                        bar.center_x - half_x,
                        bar.center_y - half_y,
                        bar.center_x + half_x,
                        bar.center_y + half_y,
                        format!("dx#{i}"),
                    ));
                }
                if plan.dots_enabled {
                    let half_u = 2.0 * plan.dots_spacing + plan.dots_radius;
                    let half_v = plan.dots_radius;
                    let half_x = half_u * plan.dots_dir_x.abs() + half_v * plan.dots_dir_y.abs();
                    let half_y = half_u * plan.dots_dir_y.abs() + half_v * plan.dots_dir_x.abs();
                    boxes.push((
                        plan.dots_center_x - half_x,
                        plan.dots_center_y - half_y,
                        plan.dots_center_x + half_x,
                        plan.dots_center_y + half_y,
                        "dots".to_string(),
                    ));
                }

                // 1. 所有边码元素必须完全落在画布内部，不越界裁切
                for (x0, y0, x1, y1, tag) in &boxes {
                    assert!(
                        *x0 >= -0.01 && *y0 >= -0.01 && *x1 <= cw + 0.01 && *y1 <= ch + 0.01,
                        "边框 {style:?} 尺寸 {size:?} 胶片 {id} 的 {tag} 越界：box=({x0:.1},{y0:.1},{x1:.1},{y1:.1}) canvas=({cw},{ch})"
                    );
                }

                // 2. 任意两个边码元素不得重叠
                for i in 0..boxes.len() {
                    for j in (i + 1)..boxes.len() {
                        let a = &boxes[i];
                        let b = &boxes[j];
                        let overlap_x = a.0 < b.2 && b.0 < a.2;
                        let overlap_y = a.1 < b.3 && b.1 < a.3;
                        assert!(
                            !(overlap_x && overlap_y),
                            "边框 {style:?} 尺寸 {size:?} 胶片 {id} 的 {} 与 {} 重叠：a=({:.1},{:.1},{:.1},{:.1}) b=({:.1},{:.1},{:.1},{:.1})",
                            a.4,
                            b.4,
                            a.0,
                            a.1,
                            a.2,
                            a.3,
                            b.0,
                            b.1,
                            b.2,
                            b.3,
                        );
                    }
                }
            }
        }
    }
}

fn synthetic_photo(size: Size) -> Vec<[f64; 3]> {
    let mut out = Vec::with_capacity((size.width * size.height) as usize);
    for y in 0..size.height {
        for x in 0..size.width {
            let u = f64::from(x) / f64::from(size.width.max(1));
            let v = f64::from(y) / f64::from(size.height.max(1));
            out.push([0.12 + 0.6 * u, 0.18 + 0.45 * v, 0.25 + 0.35 * (1.0 - u)]);
        }
    }
    out
}

#[test]
fn gpu_matches_f64_reference_for_all_six_border_variants() {
    let Some(gpu) = gpu::gpu() else {
        return;
    };
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    let composer = BorderComposer::new(&gpu.device, &gpu.queue);

    let cases: &[(&str, Size, Border, &str, &str, StockKind)] = &[
        (
            "strip_135_landscape",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Strip135,
                ..Border::default()
            },
            "kodak-portra-400",
            "Kodak Portra 400",
            StockKind::Negative,
        ),
        (
            "strip_135_portrait",
            Size::new(100, 150),
            Border {
                style: BorderStyle::Strip135,
                ..Border::default()
            },
            "kodak-portra-400",
            "Kodak Portra 400",
            StockKind::Negative,
        ),
        (
            "strip_120_bw",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Strip120,
                ..Border::default()
            },
            "kodak-tri-x-400",
            "Kodak Tri-X 400",
            StockKind::BwNegative,
        ),
        (
            "strip_super16",
            Size::new(150, 100),
            Border {
                style: BorderStyle::StripSuper16,
                ..Border::default()
            },
            "kodak-vision3-500t",
            "Kodak VISION3 500T",
            StockKind::Negative,
        ),
        (
            "carrier",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Carrier,
                width: 1.15,
                ..Border::default()
            },
            "kodak-tri-x-400",
            "Kodak Tri-X 400",
            StockKind::BwNegative,
        ),
        (
            "paper_inner_black",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Paper,
                width: 1.0,
                paper_tone: PaperBorderTone::WarmWhite,
                inner_black: true,
            },
            "kodak-portra-400",
            "Kodak Portra 400",
            StockKind::Negative,
        ),
        (
            "paper_clean_black",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Paper,
                width: 0.85,
                paper_tone: PaperBorderTone::Black,
                inner_black: false,
            },
            "kodak-portra-400",
            "Kodak Portra 400",
            StockKind::Negative,
        ),
        (
            "slide",
            Size::new(150, 100),
            Border {
                style: BorderStyle::Slide,
                width: 1.0,
                ..Border::default()
            },
            "fujichrome-velvia-50",
            "Fujichrome Velvia 50",
            StockKind::Reversal,
        ),
    ];

    for &(label, img_size, ref border, stock_id, stock_name, kind) in cases {
        let photo = synthetic_photo(img_size);
        let photo_rgba: Vec<[f32; 4]> = photo
            .iter()
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, 1.0])
            .collect();
        let photo_tex = upload_rgba32f(gpu, img_size, &photo_rgba);

        let markings = stock_markings(stock_id, stock_name, kind);
        let seed = photo_fingerprint_size(img_size) ^ 0x1234_5678;
        let plan = BorderRenderPlan::build(img_size, border, &markings, seed);
        let out_tex = BorderComposer::create_output(&gpu.device, plan.layout.canvas_size);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        composer.record(
            handles,
            &mut encoder,
            &plan,
            Some((&photo_tex, [0, 0])),
            [0, 0],
            &out_tex,
        );
        gpu.queue.submit([encoder.finish()]);

        let got = gpu.read_rgba32f(&out_tex);
        let expected = reference::apply_image(&plan, &photo, [0, 0], plan.layout.canvas_size);

        let mut max_err = 0.0f64;
        for (g, e) in got.iter().zip(expected.iter()) {
            for c in 0..3 {
                max_err = max_err.max((f64::from(g[c]) - e[c]).abs());
            }
        }
        eprintln!("border [{label}]: max_err = {max_err:.6e} (limit {MAX_LINEAR_ERR:.1e})");
        assert!(
            max_err <= MAX_LINEAR_ERR,
            "border [{label}] GPU vs f64 误差超限：{max_err} > {MAX_LINEAR_ERR}"
        );
    }
}

#[test]
fn tiled_border_matches_full_frame_without_seams() {
    let Some(gpu) = gpu::gpu() else {
        return;
    };
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    let composer = BorderComposer::new(&gpu.device, &gpu.queue);
    let img_size = Size::new(150, 100);
    let photo = synthetic_photo(img_size);
    let photo_rgba: Vec<[f32; 4]> = photo
        .iter()
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, 1.0])
        .collect();
    let full_photo_tex = upload_rgba32f(gpu, img_size, &photo_rgba);

    let border = Border {
        style: BorderStyle::Strip135,
        ..Border::default()
    };
    let markings = stock_markings("kodak-portra-400", "Kodak Portra 400", StockKind::Negative);
    let plan = BorderRenderPlan::build(img_size, &border, &markings, 0xCAFE_BABE);
    let canvas = plan.layout.canvas_size;

    let full_out = BorderComposer::create_output(&gpu.device, canvas);
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    composer.record(
        handles,
        &mut enc,
        &plan,
        Some((&full_photo_tex, [0, 0])),
        [0, 0],
        &full_out,
    );
    gpu.queue.submit([enc.finish()]);
    let full_pixels = gpu.read_rgba32f(&full_out);

    // 按 64×64 分块（包含纯边框块和跨照片边界块）逐块渲染比对
    let tile_step = 64u32;
    let mut max_diff = 0.0f64;
    let mut pure_border_tiles = 0usize;
    let mut y = 0u32;
    while y < canvas.height {
        let th = tile_step.min(canvas.height - y);
        let mut x = 0u32;
        while x < canvas.width {
            let tw = tile_step.min(canvas.width - x);
            let tile_size = Size::new(tw, th);
            let tile_out = BorderComposer::create_output(&gpu.device, tile_size);

            let sub_photo_tex;
            let photo_arg = match plan.layout.intersect_photo([x, y], tile_size) {
                Some((p_org, p_sz)) => {
                    let mut sub = Vec::with_capacity((p_sz.width * p_sz.height) as usize);
                    for sy in 0..p_sz.height {
                        for sx in 0..p_sz.width {
                            let idx = ((p_org[1] + sy) * img_size.width + (p_org[0] + sx)) as usize;
                            sub.push(photo_rgba[idx]);
                        }
                    }
                    sub_photo_tex = upload_rgba32f(gpu, p_sz, &sub);
                    Some((&sub_photo_tex, p_org))
                }
                None => {
                    pure_border_tiles += 1;
                    None
                }
            };

            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            composer.record(handles, &mut enc, &plan, photo_arg, [x, y], &tile_out);
            gpu.queue.submit([enc.finish()]);
            let got = gpu.read_rgba32f(&tile_out);

            for ly in 0..th {
                for lx in 0..tw {
                    let g = got[(ly * tw + lx) as usize];
                    let f = full_pixels[((y + ly) * canvas.width + (x + lx)) as usize];
                    for c in 0..3 {
                        max_diff = max_diff.max((f64::from(g[c]) - f64::from(f[c])).abs());
                    }
                }
            }
            x += tw;
        }
        y += th;
    }
    assert!(pure_border_tiles > 0, "测试应覆盖纯边框图块");
    eprintln!(
        "border tiled vs full: max_diff = {max_diff:.6e}, pure_border_tiles = {pure_border_tiles}"
    );
    assert!(max_diff <= MAX_TILE_ERR, "分块有接缝：{max_diff}");
}

#[test]
fn scheduler_border_full_region_tiled_original_and_histogram_agree() {
    use std::sync::Arc;

    use crate::chain;
    use crate::display_encode::{ChannelOrder, DisplaySpace};
    use crate::edit::EditState;
    use crate::export_encode::{ExportBitDepth, ExportSpace};
    use crate::film::{FilmLibrary, FilmStock};
    use crate::histogram::{GpuHistogram, HISTOGRAM_BUFFER_SIZE, HistogramRaw};
    use crate::input_transform::SourceColorSpace;
    use crate::schedule::{Phase, RenderRegion, RenderRequest, RequestClock};

    let Some(gpu) = gpu::gpu() else {
        return;
    };
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    // 加载默认胶片库（Portra 400 + Portra Endura）
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for id in ["kodak-portra-400", "kodak-portra-endura"] {
        let text = std::fs::read_to_string(data_dir.join(format!("{id}.toml"))).unwrap();
        stocks.push(FilmStock::from_toml(&text).unwrap());
    }
    let library = Arc::new(FilmLibrary::new(stocks).unwrap());

    let src_size = Size::new(180, 120);
    let mut raw_u16 = Vec::with_capacity((src_size.width * src_size.height * 4) as usize);
    for y in 0..src_size.height {
        for x in 0..src_size.width {
            let r = ((x * 50000) / src_size.width) as u16;
            let g = ((y * 50000) / src_size.height) as u16;
            let b = 22000u16;
            raw_u16.extend_from_slice(&[r, g, b, 65535]);
        }
    }
    let mut bytes = Vec::with_capacity(raw_u16.len() * 2);
    for v in &raw_u16 {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let seed = photo_fingerprint_u16(src_size, &raw_u16);
    let photo_tex = gpu.upload_texture(
        wgpu::TextureFormat::Rgba16Uint,
        src_size.width,
        src_size.height,
        &bytes,
    );

    let state = EditState {
        border: Border {
            style: BorderStyle::Paper,
            width: 1.0,
            paper_tone: PaperBorderTone::WarmWhite,
            inner_black: true,
        },
        ..EditState::default()
    };
    let expected_layout = compute_layout(src_size, &state.border);

    let mut sched = chain::scheduler(
        &gpu.device,
        library.clone(),
        DisplaySpace::Srgb,
        ChannelOrder::Rgba,
    );
    sched.set_photo(handles, photo_tex.clone(), &SourceColorSpace::srgb());
    sched.set_photo_seed(seed);
    assert_eq!(sched.canvas_layout(&state), Some(expected_layout));

    let clock = RequestClock::new();
    let seq = clock.issue();
    let full = sched
        .render(
            handles,
            RenderRequest {
                seq,
                phase: Phase::Settled,
                state: state.clone(),
                display: expected_layout.canvas_size,
            },
            &clock,
        )
        .expect("整幅带边框渲染成功");
    assert_eq!(full.geometry.output_size(), expected_layout.canvas_size);
    assert_eq!(full.image_rect, expected_layout.image_rect());
    let full_rgba = gpu.read_rgba8(&full.texture);

    // 100% 局部视口跨越白边 + 内黑边 + 照片左上角，应与整幅逐像素一致
    let reg = RenderRegion {
        origin: [0, 0],
        size: Size::new(80, 70),
    };
    let seq2 = clock.issue();
    let region_out = sched
        .render_region(
            handles,
            seq2,
            Phase::Settled,
            &state,
            expected_layout.canvas_size,
            reg,
            &clock,
        )
        .expect("局部视口带边框渲染成功");
    let reg_rgba = gpu.read_rgba8(&region_out.texture);
    for y in 0..reg.size.height {
        for x in 0..reg.size.width {
            let g = reg_rgba[(y * reg.size.width + x) as usize];
            let f = full_rgba[(y * expected_layout.canvas_size.width + x) as usize];
            assert_eq!(g, f, "100% 视口 ({x}, {y}) 与整幅不一致");
        }
    }

    // 介于适应和 100% 之间：和按同样大小渲染整幅再截取一致
    for scale in [0.5, 0.63, 0.87] {
        let c = expected_layout.canvas_size;
        let display = Size::new(
            (f64::from(c.width) * scale).round() as u32,
            (f64::from(c.height) * scale).round() as u32,
        );
        let whole = sched
            .render(
                handles,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: state.clone(),
                    display,
                },
                &clock,
            )
            .expect("缩小的整幅");
        let whole_size = whole.geometry.output_size();
        let whole_rgba = gpu.read_rgba8(&whole.texture);
        let part = sched
            .render_region(
                handles,
                clock.issue(),
                Phase::Settled,
                &state,
                display,
                RenderRegion {
                    origin: [7, 5],
                    size: Size::new(60, 40),
                },
                &clock,
            )
            .expect("中间倍率的局部");
        assert_eq!(part.geometry.size, whole_size, "倍率 {scale}");
        let [ox, oy] = part.geometry.tile_origin;
        let size = part.geometry.output_size();
        let part_rgba = gpu.read_rgba8(&part.texture);
        for y in 0..size.height {
            for x in 0..size.width {
                let g = part_rgba[(y * size.width + x) as usize];
                let f = whole_rgba[((y + oy) * whole_size.width + x + ox) as usize];
                assert_eq!(g, f, "倍率 {scale} ({x}, {y}) 与整幅不一致");
            }
        }
    }

    // 原图对比（按住 `\`）：外扩尺寸与照片位置完全不变，仅框内像素切换为原图
    let seq3 = clock.issue();
    let orig = sched
        .render_original(
            handles,
            seq3,
            Phase::Settled,
            &state,
            &SourceColorSpace::srgb(),
            expected_layout.canvas_size,
            None,
        )
        .expect("带边框原图对比渲染成功");
    assert_eq!(orig.geometry.output_size(), expected_layout.canvas_size);
    assert_eq!(orig.image_rect, expected_layout.image_rect());

    // 直方图按 image_rect 裁剪统计：即使外围是高亮暖白相纸，也不应触发高光溢出误报
    let hist = GpuHistogram::new(&gpu.device);
    let read_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hist-read"),
        size: HISTOGRAM_BUFFER_SIZE,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    hist.record_in_rect(
        handles,
        &mut enc,
        &full.texture,
        ChannelOrder::Rgba,
        Some(full.image_rect),
    );
    enc.copy_buffer_to_buffer(hist.output_buffer(), 0, &read_buf, 0, HISTOGRAM_BUFFER_SIZE);
    gpu.queue.submit([enc.finish()]);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let slice = read_buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let raw = HistogramRaw::from_bytes(&slice.get_mapped_range().unwrap());
    let data = raw.normalize();
    assert!(!data.highlight_clip, "相纸白边不应污染照片直方图高光溢出");

    // 分块导出（export_scheduler + render_tiled）与整幅尺寸一致且覆盖所有像素
    let mut exp = chain::export_scheduler(
        &gpu.device,
        library,
        ExportSpace::Srgb,
        ExportBitDepth::Bit8,
    );
    exp.set_photo(handles, photo_tex, &SourceColorSpace::srgb());
    exp.set_photo_seed(seed);
    let mut covered = 0u64;
    let ok = exp.render_tiled(
        handles,
        clock.issue(),
        &state,
        expected_layout.canvas_size,
        64,
        &clock,
        |tile| {
            covered += tile.core_size.pixels();
        },
    );
    assert!(ok);
    assert_eq!(covered, expected_layout.canvas_size.pixels());
}

#[test]
fn scheduler_border_resolves_retired_reversal_and_bw_stock_kinds() {
    use std::sync::Arc;

    use crate::chain;
    use crate::display_encode::{ChannelOrder, DisplaySpace};
    use crate::edit::EditState;
    use crate::film::{FilmLibrary, FilmStock};
    use crate::input_transform::SourceColorSpace;
    use crate::schedule::{Phase, RenderRequest, RequestClock};

    let Some(gpu) = gpu::gpu() else {
        return;
    };
    let handles = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut stocks = Vec::new();
    for id in [
        "kodak-portra-400",
        "kodak-ektachrome-e100",
        "kodak-tri-x-400",
        "kodak-portra-endura",
        "ilford-multigrade-v-rc",
    ] {
        let text = std::fs::read_to_string(data_dir.join(format!("{id}.toml"))).unwrap();
        stocks.push(FilmStock::from_toml(&text).unwrap());
    }
    let library = Arc::new(FilmLibrary::new(stocks).unwrap());

    let src_size = Size::new(120, 80);
    let bytes = vec![128u8; (src_size.width * src_size.height * 4) as usize];
    let photo_tex = gpu.upload_texture(
        wgpu::TextureFormat::Rgba8Uint,
        src_size.width,
        src_size.height,
        &bytes,
    );

    let mut sched = chain::scheduler(&gpu.device, library, DisplaySpace::Srgb, ChannelOrder::Rgba);
    sched.set_photo(handles, photo_tex, &SourceColorSpace::srgb());
    sched.set_photo_seed(0x00C0_FFEE);

    let clock = RequestClock::new();
    for (retired, canonical, style) in [
        (
            "kodak-ektachrome-e100vs",
            "kodak-ektachrome-e100",
            BorderStyle::Slide,
        ),
        (
            "kodak-double-x-5222",
            "kodak-tri-x-400",
            BorderStyle::Strip135,
        ),
    ] {
        let make_state = |stock_id: &str| {
            let mut st = EditState::default();
            st.film.stock = stock_id.into();
            st.border.style = style;
            st
        };
        let canonical_state = make_state(canonical);
        let retired_state = make_state(retired);
        let canvas = compute_layout(src_size, &canonical_state.border).canvas_size;

        let canonical_frame = sched
            .render(
                handles,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: canonical_state,
                    display: canvas,
                },
                &clock,
            )
            .expect("保留款带边框渲染成功");
        let canonical_rgba = gpu.read_rgba8(&canonical_frame.texture);

        let retired_frame = sched
            .render(
                handles,
                RenderRequest {
                    seq: clock.issue(),
                    phase: Phase::Settled,
                    state: retired_state,
                    display: canvas,
                },
                &clock,
            )
            .expect("历史编号带边框渲染成功");
        let retired_rgba = gpu.read_rgba8(&retired_frame.texture);

        assert_eq!(
            retired_rgba, canonical_rgba,
            "历史编号 {retired} 的边框渲染应与 {canonical} 逐像素一致（含正确 StockKind 工艺与片基配色）"
        );
    }
}
