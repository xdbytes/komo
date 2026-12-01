//! 胶片流水线的端到端检查：经渲染调度在 GPU 上跑整条链，和三个环节的 f64 参考接起来比（QA-02），
//! 再和金样图比。要求见胶片模型规格第 6.1、6.3 节。

use std::sync::Arc;

use super::{reference_image, reference_linear, scheduler};
use crate::display_encode::{ChannelOrder, DisplaySpace};
use crate::edit::EditState;
use crate::film::spatial;
use crate::film::tests::gpu::{code, handles, library, magnified_library, state};
use crate::film::{
    FilmLibrary, FilmModel, FilmParams, FilmStock, Frame, NegativeStage, PrintStage,
};
use crate::input_transform::tests::{CodeImage, golden_codes, random_codes};
use crate::input_transform::{InputTransform, SourceColorSpace};
use crate::pipeline::{GlobalContext, RenderGeometry, RenderParams, Size, Stage};
use crate::schedule::{Phase, Progress, RenderRegion, RenderRequest, RequestClock, Scheduler};
use crate::testing::golden::{self, Rgb8Image, Tolerance};
use crate::testing::gpu::{self as test_gpu, TestGpu};

/// 8 位输出：每个通道最多差 1 个码值，不一致的采样不超过 0.1%（同显示编码规格第 5 节第 4 级）。
pub(super) const CHAIN_TOLERANCE: Tolerance = Tolerance {
    max_abs_diff: 1,
    max_mismatch_fraction: 1e-3,
};

/// QA-02（第 6.1 节）：胶片流水线的输出（显示编码之前，`rgba32float`）和 f64 参考的差，按工作空间原色的
/// 10 位码值，不超过 1。规格第 6.3 节给输入转换 + 胶片分配 0.11。
pub(super) const MAX_QA02_CODES: f64 = 0.11;

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

pub(super) fn scheduler_for(
    gpu: &TestGpu,
    photo: &CodeImage,
    color_space: &SourceColorSpace,
) -> Scheduler {
    let mut scheduler = scheduler(
        &gpu.device,
        library(),
        DisplaySpace::Srgb,
        ChannelOrder::Rgba,
    );
    scheduler.set_photo(handles(gpu), photo.upload(gpu), color_space);
    scheduler
}

fn scheduler_with(gpu: &TestGpu, photo: &CodeImage) -> Scheduler {
    scheduler_for(gpu, photo, &SourceColorSpace::srgb())
}

/// 一直 step 到做完，返回提交了几步和读回的 8 位 RGB。
pub(super) fn render(
    gpu: &TestGpu,
    scheduler: &mut Scheduler,
    clock: &RequestClock,
    phase: Phase,
    state: EditState,
    display: Size,
) -> (usize, Rgb8Image) {
    let request = RenderRequest {
        seq: clock.issue(),
        phase,
        state,
        display,
    };
    let mut job = scheduler.start(request).expect("有照片");
    let mut steps = 1;
    let rendered = loop {
        match scheduler.step(handles(gpu), &mut job, clock) {
            Progress::Submitted => steps += 1,
            Progress::Done(rendered) => break rendered,
            Progress::Abandoned => panic!("没有更新的请求，不该放弃"),
        }
    };
    let size = rendered.geometry.size;
    let pixels = gpu
        .read_rgba8(&rendered.texture)
        .into_iter()
        .map(|[r, g, b, _]| [r, g, b])
        .collect();
    (
        steps,
        Rgb8Image {
            width: size.width,
            height: size.height,
            pixels,
        },
    )
}

pub(super) fn default_pair() -> &'static FilmModel {
    crate::film::tests::data::default_pair()
}

fn reference(photo: &CodeImage, size: Size, params: &FilmParams) -> Rgb8Image {
    reference_for(photo, &SourceColorSpace::srgb(), size, params)
}

pub(super) fn reference_for(
    photo: &CodeImage,
    color_space: &SourceColorSpace,
    size: Size,
    params: &FilmParams,
) -> Rgb8Image {
    reference_for_model(photo, color_space, size, default_pair(), params)
}

pub(super) fn reference_for_model(
    photo: &CodeImage,
    color_space: &SourceColorSpace,
    size: Size,
    model: &FilmModel,
    params: &FilmParams,
) -> Rgb8Image {
    Rgb8Image {
        width: size.width,
        height: size.height,
        pixels: reference_image(
            color_space,
            &photo.codes,
            photo.size,
            size,
            model,
            params,
            DisplaySpace::Srgb,
        ),
    }
}

/// 整条链（含显示编码）和 f64 参考比：1:1、只缩一点、缩很多，参数各不相同。
#[test]
fn matches_reference_chain() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(1027, 1021), 11);
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (size, params) in [
        (photo.size, FilmParams::default()),
        (
            Size::new(400, 333),
            FilmParams {
                exposure: 1.3,
                print_exposure: -0.5,
                filters: [10.0, 0.0, -20.0],
                ..FilmParams::default()
            },
        ),
        (
            Size::new(97, 61),
            FilmParams {
                exposure: -2.0,
                ..FilmParams::default()
            },
        ),
    ] {
        let (_, actual) = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Settled,
            state(&params),
            size,
        );
        let comparison = golden::compare(&reference(&photo, size, &params), &actual);
        eprintln!(
            "胶片流水线 {}×{} {params:?}：最大差 {}，不一致 {} / {}（{:.4}%）",
            size.width,
            size.height,
            comparison.max_abs_diff,
            comparison.mismatched,
            comparison.total,
            comparison.mismatch_fraction() * 100.0,
        );
        assert!(comparison.within(CHAIN_TOLERANCE), "{size:?} {params:?}");
    }
}

/// QA-02（D-22）：输入转换 → 胶片的输出（`rgba32float`）和 f64 参考，按第 6.1 节的量法。
#[test]
fn qa02_linear_output() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(640, 480), 23);
    let params = FilmParams {
        exposure: 0.4,
        print_exposure: 0.2,
        filters: [-5.0, 15.0, 0.0],
        ..FilmParams::default()
    };
    let worst = qa02(
        gpu,
        &photo,
        &SourceColorSpace::srgb(),
        Size::new(301, 227),
        &params,
    );
    eprintln!(
        "QA-02 输入转换 → 胶片（随机码值，{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}，QA-02 是 1",
        gpu.info.name
    );
    assert!(worst <= MAX_QA02_CODES);
}

/// 输入转换 → 负片 → 印放的输出（`rgba16float`）和 f64 参考的最大差，按第 6.1 节的量法（10 位码值）。
pub(super) fn qa02(
    gpu: &TestGpu,
    photo: &CodeImage,
    color_space: &SourceColorSpace,
    size: Size,
    params: &FilmParams,
) -> f64 {
    qa02_for_stock(
        gpu,
        photo,
        color_space,
        size,
        default_pair(),
        &state(params),
        params,
    )
}

/// 指定胶片模型与编辑状态的 QA-02 检查（兼容负片+印放与反转片直扫）。
pub(super) fn qa02_for_stock(
    gpu: &TestGpu,
    photo: &CodeImage,
    color_space: &SourceColorSpace,
    size: Size,
    model: &FilmModel,
    st: &EditState,
    params: &FilmParams,
) -> f64 {
    let input = InputTransform::new(&gpu.device, color_space);
    let lib = library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);
    let source = photo.upload(gpu);
    let linear = InputTransform::create_output(&gpu.device, size);
    let c_tex = NegativeStage::create_output(&gpu.device, size);
    let output = PrintStage::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    input.transform(&gpu.device, &mut encoder, &source, &linear);
    // 光晕源统计在原图上算，经 prepare_global 交给负片环节（和渲染调度一样，D-43）。
    let grid = spatial::halation_size(size);
    let hi = InputTransform::create_stats_output(&gpu.device, grid);
    let lo = InputTransform::create_stats_output(&gpu.device, grid);
    input.halation_stats(&gpu.device, &mut encoder, &source, &hi, &lo);
    let context = GlobalContext {
        halation_hi: &hi,
        halation_lo: &lo,
        stats_id: 1,
    };
    negative.prepare_global(handles(gpu), &mut encoder, st, &context);
    let render = RenderParams {
        state: st,
        geometry: RenderGeometry::full(photo.size, size),
    };
    negative.record(handles(gpu), &render, &mut encoder, &linear, &c_tex);
    print.apply(handles(gpu), &mut encoder, st, &c_tex, &output);
    gpu.submit_and_wait(encoder);
    let actual = gpu.read_rgba32f(&output);
    let expected = reference_linear(color_space, &photo.codes, photo.size, size, model, params);
    actual
        .iter()
        .zip(&expected)
        .flat_map(|(a, e)| (0..3).map(move |k| (code(e[k]) - code(f64::from(a[k]))).abs()))
        .fold(0.0f64, f64::max)
}

/// 拖动参数：第一帧跑输入转换（两步），拖负片曝光不命中负片缓存，拖印放参数（曝光/滤色/相纸）
/// 全部命中负片缓存跳过负片环节（D-21）。
#[test]
fn dragging_reuses_input_transform_and_negative_cache() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(300, 200), 12);
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    let display = Size::new(150, 100);
    let (steps, first) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Interactive,
        EditState::default(),
        display,
    );
    assert_eq!(steps, 2);
    assert_eq!(scheduler.pipeline_cache_hits(), 0);

    // 拖负片曝光：输入转换命中（1步），负片缓存未命中（0 次命中）。
    let neg_params = FilmParams {
        exposure: 0.5,
        ..FilmParams::default()
    };
    let (steps, actual) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Interactive,
        state(&neg_params),
        display,
    );
    assert_eq!(steps, 1, "拖参数不重跑输入转换");
    assert_eq!(
        scheduler.pipeline_cache_hits(),
        0,
        "负片参数变了，不该命中负片缓存"
    );
    assert_ne!(actual, first);

    // 接着只拖印放曝光、滤色：负片参数仍是 exposure = 0.5，每次都应命中负片缓存！
    let mut expected_hits = 0;
    for params in [
        FilmParams {
            exposure: 0.5,
            print_exposure: 1.0,
            ..FilmParams::default()
        },
        FilmParams {
            exposure: 0.5,
            filters: [0.0, 0.0, 40.0],
            ..FilmParams::default()
        },
        // `[tone]` 五项在印放环节（第 27.2、27.3 节），拖它们也 100% 命中负片缓存（D-43）。
        FilmParams {
            exposure: 0.5,
            contrast: 40.0,
            highlights: -60.0,
            shadows: 25.0,
            ..FilmParams::default()
        },
        FilmParams {
            exposure: 0.5,
            saturation: -30.0,
            color_depth: 80.0,
            ..FilmParams::default()
        },
    ] {
        let (steps, actual) = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Interactive,
            state(&params),
            display,
        );
        expected_hits += 1;
        assert_eq!(steps, 1);
        assert_eq!(
            scheduler.pipeline_cache_hits(),
            expected_hits,
            "拖印放参数必须命中负片缓存"
        );
        let comparison = golden::compare(&reference(&photo, display, &params), &actual);
        assert!(
            comparison.within(CHAIN_TOLERANCE),
            "{params:?}：{comparison:?}"
        );
    }

    // 切换相纸（负片参数不变）：也命中负片缓存，且输出变化。
    let mut premier_state = state(&neg_params);
    premier_state.print.paper = "kodak-endura-premier".into();
    let (_, premier_img) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Interactive,
        premier_state,
        display,
    );
    assert_eq!(scheduler.pipeline_cache_hits(), expected_hits + 1);
    assert_ne!(premier_img, actual);
}

/// 换胶片：编辑状态里换成 VISION3 250D，图跟着变；找不到的编号用默认的一对。
#[test]
fn switching_stocks() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(120, 80), 13);
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    let display = photo.size;
    let (_, portra) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        EditState::default(),
        display,
    );
    let mut vision3 = EditState::default();
    vision3.film.stock = "kodak-vision3-250d".into();
    let (_, other) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        vision3,
        display,
    );
    assert_ne!(portra, other);
    let mut missing = EditState::default();
    missing.film.stock = "acme-100".into();
    let (_, fallback) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        missing,
        display,
    );
    assert_eq!(fallback, portra, "找不到的胶片用默认的");
}

// ---------------------------------------------------------------------------
// 金样图
// ---------------------------------------------------------------------------

/// 两张金样图：名字、渲染尺寸、参数。输入是输入转换金样图用的合成 16 位图，第一对。
fn golden_cases() -> [(&'static str, Size, FilmParams); 2] {
    [
        (
            "film_256x128",
            Size::new(256, 128),
            FilmParams {
                exposure: 1.0,
                ..FilmParams::default()
            },
        ),
        (
            "film_151x75",
            Size::new(151, 75),
            FilmParams {
                exposure: -0.5,
                print_exposure: 0.3,
                filters: [0.0, 10.0, -15.0],
                ..FilmParams::default()
            },
        ),
    ]
}

/// 阶段 4 分块接缝一致性集成测试（D-15）：
/// 构造含强光源（触发大半径光晕）、锐利棋盘格（触发散射与 DIR）、饱和色块与中灰块（触发颗粒）的
/// 非整除尺寸测试图（647×431），分别跑单次整幅渲染与按 200×200 分块渲染（含非整除边缘块）并拼接，
/// 同时验证 `render_region`（100% 视口子区域）与整幅对应裁剪完全一致。
///
/// 默认负片在这个尺寸上 DIR 是直接卷积；再把底片放大 7、13、14、22、40 倍（DIR 走 2、4、7、8 格的低分辨率
/// 格子，图块左上角和格子不对齐），并完整覆盖全部 6 个 `Frame::ALL`（7 种物理画幅）检验物理颗粒瓦片与光晕、
/// DIR 分块零接缝。
#[test]
fn tiled_and_region_match_full_frame_without_seams() {
    let gpu = gpu_or_skip!();
    for (magnify, frame, step) in [
        (1.0, Frame::F135, 1),
        (7.0, Frame::F135, 2),
        (13.0, Frame::F135, 4),
        (1.0, Frame::F6x6, 1),
        (40.0, Frame::F6x7, 7),
        (1.0, Frame::F6x9, 1),
        (14.0, Frame::Super16, 8),
        (22.0, Frame::Half, 8),
    ] {
        let (library, model) = magnified_library(magnify);
        let px_um = spatial::pixel_um(Size::new(647, 431), frame);
        let blur = spatial::DirBlur::new(model.spatial.dir_sigma_um.map(|s| s / px_um));
        assert_eq!(blur.step, step, "{magnify} {}", frame.id());
        check_tiles(
            gpu,
            library,
            &model,
            frame,
            &format!("放大 {magnify} 倍，{}", frame.id()),
        );
    }
}

fn check_tiles(
    gpu: &TestGpu,
    library: Arc<FilmLibrary>,
    model: &FilmModel,
    frame: Frame,
    case: &str,
) {
    let size = SEAM_PHOTO;
    let photo = seam_photo();
    let mut scheduler = scheduler(&gpu.device, library, DisplaySpace::Srgb, ChannelOrder::Rgba);
    scheduler.set_photo(handles(gpu), photo.upload(gpu), &SourceColorSpace::srgb());
    let clock = RequestClock::new();
    let params = FilmParams {
        exposure: 0.4,
        temperature: -40.0,
        tint: 15.0,
        halation: 37.5,
        grain: 1.0,
        frame,
        print_exposure: -0.1,
        filters: [5.0, -5.0, 10.0],
        ..FilmParams::default()
    };
    let mut params = params;
    let mut st = state(&params);
    // 黑白（第 22 节）：红镜、3.5 号，印到模型的那款黑白相纸。
    if let Some(bw) = model.bw() {
        params.bw_filter = crate::film::BwFilter::Red;
        params.bw_grade = 3.5;
        st = state(&params);
        st.print.bw_paper = bw.paper.clone();
    } else if let Some(dns) = model.direct_neg_scan() {
        st.print.paper = dns.profile.id().into();
    }
    st.film.stock = model.negative.clone();

    // 1) 单次整幅渲染。
    let (_, full_gpu) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        st.clone(),
        size,
    );

    // 2) 全管线分块渲染（tile_size = 200，4×3 块含右/底非整除边缘块）并拼回整幅。
    let stitched_img = render_stitched(gpu, &mut scheduler, &clock, &st, size, 200);

    // 对比分块拼接与单次整幅 GPU 输出（零接缝验证）。
    let vs_full = golden::compare(&full_gpu, &stitched_img);
    eprintln!(
        "分块拼接 vs 整幅 GPU（647×431，tile=200，{case}，{}）：最大差 {}，不一致 {} / {}（{:.4}%）",
        gpu.info.name,
        vs_full.max_abs_diff,
        vs_full.mismatched,
        vs_full.total,
        vs_full.mismatch_fraction() * 100.0,
    );
    assert!(
        vs_full.within(CHAIN_TOLERANCE),
        "分块与整幅存在接缝或超容差：{vs_full:?}"
    );

    // 对比分块拼接与 f64 参考。
    let ref_img = Rgb8Image {
        width: size.width,
        height: size.height,
        pixels: reference_image(
            &SourceColorSpace::srgb(),
            &photo.codes,
            photo.size,
            size,
            model,
            &params,
            DisplaySpace::Srgb,
        ),
    };
    let vs_ref = golden::compare(&ref_img, &stitched_img);
    eprintln!(
        "分块拼接 vs f64 参考（647×431，tile=200，{case}，{}）：最大差 {}，不一致 {} / {}（{:.4}%）",
        gpu.info.name,
        vs_ref.max_abs_diff,
        vs_ref.mismatched,
        vs_ref.total,
        vs_ref.mismatch_fraction() * 100.0,
    );
    assert!(
        vs_ref.within(CHAIN_TOLERANCE),
        "分块与 f64 参考超容差：{vs_ref:?}"
    );

    // 3) 验证 `render_region`（100% 视口子区域，跨过亮点与棋盘格边界）与分块拼接精确一致。
    let region = RenderRegion {
        origin: [155, 160],
        size: Size::new(280, 140),
    };
    let seq2 = clock.issue();
    let rendered = scheduler
        .render_region(
            handles(gpu),
            seq2,
            Phase::Settled,
            &st,
            size,
            region,
            &clock,
        )
        .expect("局部渲染成功");
    let reg_img = read_rgb8(gpu, &rendered.texture);
    let vs_crop = golden::compare(&crop(&stitched_img, region), &reg_img);
    eprintln!(
        "100% 视口 render_region vs 分块拼接（{case}，{}）：最大差 {}，不一致 {} / {}",
        gpu.info.name, vs_crop.max_abs_diff, vs_crop.mismatched, vs_crop.total,
    );
    assert_eq!(
        vs_crop.mismatched, 0,
        "100% 视口局部渲染与分块渲染应逐位相同"
    );
}

/// 分块接缝测试用的照片尺寸（非整除）。
const SEAM_PHOTO: Size = Size::new(647, 431);

/// 分块接缝测试用的照片：强光源（触发大半径光晕）、锐利棋盘格（触发散射与 DIR）、饱和色块与中灰底（触发颗粒）。
fn seam_photo() -> CodeImage {
    let size = SEAM_PHOTO;
    let mut codes = vec![[30_000u16; 3]; size.pixels() as usize];
    for y in 0..size.height {
        for x in 0..size.width {
            let idx = (y * size.width + x) as usize;
            if (170..230).contains(&x) && (170..230).contains(&y) {
                // 强亮点恰好跨过 x=200、y=200 图块接缝，考验大半径光晕零接缝！
                codes[idx] = [65_535, 64_000, 60_000];
            } else if (350..460).contains(&x) && (150..260).contains(&y) {
                // 高反差棋盘格恰好跨过 x=400、y=200 图块接缝，考验散射与 DIR halo 零接缝！
                let bright = ((x / 10) + (y / 10)) % 2 == 0;
                codes[idx] = if bright { [62_000; 3] } else { [4_000; 3] };
            } else if (480..620).contains(&x) && (260..410).contains(&y) {
                codes[idx] = [58_000, 14_000, 10_000];
            }
        }
    }
    CodeImage::new(size, codes)
}

/// 按 `tile` 分块渲染整幅 `size` 并拼回整幅；顺带检查每块的读取窗口一样大。
fn render_stitched(
    gpu: &TestGpu,
    scheduler: &mut Scheduler,
    clock: &RequestClock,
    st: &EditState,
    size: Size,
    tile: u32,
) -> Rgb8Image {
    let mut stitched = vec![[0u8; 3]; size.pixels() as usize];
    let mut window = None;
    let seq = clock.issue();
    let ok = scheduler.render_tiled(handles(gpu), seq, st, size, tile, clock, |tile| {
        let tile_window = (tile.texture.width(), tile.texture.height());
        assert_eq!(
            *window.get_or_insert(tile_window),
            tile_window,
            "每块的读取窗口应一样大"
        );
        let raw = gpu.read_rgba8(&tile.texture);
        let tw = tile.texture.width() as usize;
        for ty in 0..tile.core_size.height {
            let src_y = (tile.core_offset[1] + ty) as usize;
            let dst_y = (tile.origin[1] + ty) as usize;
            for tx in 0..tile.core_size.width {
                let src_x = (tile.core_offset[0] + tx) as usize;
                let dst_x = (tile.origin[0] + tx) as usize;
                let p = raw[src_y * tw + src_x];
                stitched[dst_y * size.width as usize + dst_x] = [p[0], p[1], p[2]];
            }
        }
    });
    assert!(ok, "分块渲染不应中途取消");
    Rgb8Image {
        width: size.width,
        height: size.height,
        pixels: stitched,
    }
}

fn read_rgb8(gpu: &TestGpu, texture: &wgpu::Texture) -> Rgb8Image {
    Rgb8Image {
        width: texture.width(),
        height: texture.height(),
        pixels: gpu
            .read_rgba8(texture)
            .into_iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect(),
    }
}

/// 从整幅 `image` 裁出 `region`。
fn crop(image: &Rgb8Image, region: RenderRegion) -> Rgb8Image {
    let mut pixels = Vec::with_capacity(region.size.pixels() as usize);
    for dy in 0..region.size.height {
        let y = (region.origin[1] + dy) as usize;
        for dx in 0..region.size.width {
            pixels.push(image.pixels[y * image.width as usize + (region.origin[0] + dx) as usize]);
        }
    }
    Rgb8Image {
        width: region.size.width,
        height: region.size.height,
        pixels,
    }
}

/// 100% 视口贴着图像边缘平移（离边缘不到 halo）：读取窗口尺寸不变（流水线的中间纹理不用每帧重建），
/// 每个位置的结果都和分块拼接逐位相同；可见区域缩小（照片拖出视口一部分）时窗口沿用上次的尺寸，结果也不变。
/// 底片放大 7 倍让 DIR 走 2 格的低分辨率格子，halo 比照片宽高的一半还大。
#[test]
fn edge_regions_keep_read_window_and_match_tiles() {
    let gpu = gpu_or_skip!();
    let (library, model) = magnified_library(7.0);
    let size = SEAM_PHOTO;
    let photo = seam_photo();
    let mut scheduler = scheduler(&gpu.device, library, DisplaySpace::Srgb, ChannelOrder::Rgba);
    scheduler.set_photo(handles(gpu), photo.upload(gpu), &SourceColorSpace::srgb());
    let clock = RequestClock::new();
    let params = FilmParams {
        exposure: 0.4,
        temperature: -40.0,
        tint: 15.0,
        halation: 37.5,
        grain: 1.0,
        frame: Frame::F135,
        print_exposure: -0.1,
        filters: [5.0, -5.0, 10.0],
        ..FilmParams::default()
    };
    let mut st = state(&params);
    st.film.stock = model.negative.clone();
    let stitched = render_stitched(gpu, &mut scheduler, &clock, &st, size, 160);

    let view = Size::new(180, 120);
    let mut cases: Vec<(RenderRegion, Phase)> = Vec::new();
    // 沿左上角、上边、右边、下边贴边平移，拖动中和松手各一次。
    for (x, y) in [
        (0, 0),
        (3, 5),
        (40, 25),
        (120, 0),
        (size.width - view.width, 0),
        (size.width - view.width - 6, 9),
        (size.width - view.width, size.height - view.height),
        (0, size.height - view.height),
        (230, 150),
    ] {
        for phase in [Phase::Interactive, Phase::Settled] {
            cases.push((
                RenderRegion {
                    origin: [x, y],
                    size: view,
                },
                phase,
            ));
        }
    }
    // 照片拖出视口一部分：可见区域在右下角一点点缩小。
    for shrink in [1, 7, 30] {
        cases.push((
            RenderRegion {
                origin: [
                    size.width - view.width + shrink,
                    size.height - view.height + shrink,
                ],
                size: Size::new(view.width - shrink, view.height - shrink),
            },
            Phase::Interactive,
        ));
    }

    let count = cases.len();
    let mut window = None;
    for (region, phase) in cases {
        let rendered = scheduler
            .render_region(
                handles(gpu),
                clock.issue(),
                phase,
                &st,
                size,
                region,
                &clock,
            )
            .expect("局部渲染成功");
        let got = scheduler.region_window_size().expect("有读取窗口");
        assert_eq!(
            *window.get_or_insert(got),
            got,
            "{region:?}：读取窗口尺寸不该随贴边或可见区域略缩而变"
        );
        let diff = golden::compare(&crop(&stitched, region), &read_rgb8(gpu, &rendered.texture));
        assert_eq!(
            diff.mismatched, 0,
            "{region:?} {phase:?}：100% 视口应与分块拼接逐位相同：{diff:?}"
        );
    }
    eprintln!(
        "贴边 100% 视口（{}）：读取窗口固定为 {:?}，{count} 次渲染都与分块拼接逐位相同",
        gpu.info.name,
        window.expect("至少渲染了一次"),
    );
}

/// 100% 视口拖动中降分辨率（D-40 补充一）：负片缓存不命中（平移到新位置）时按负片交互预算缩小整幅，
/// 结果和同样缩小的整幅分块拼接逐位相同（和缩小的整幅单次渲染在整链容差内），盖住的原图矩形包住请求的区域；
/// 松手补全照旧满分辨率；只拖印放参数（负片缓存命中同一读取窗口）不降。预算调小，免得在 GPU 上跑大图。
#[test]
fn interactive_region_is_downscaled_and_matches_scaled_frame() {
    let gpu = gpu_or_skip!();
    let (library, model) = magnified_library(7.0);
    let size = SEAM_PHOTO;
    let photo = seam_photo();
    let mut scheduler = scheduler(&gpu.device, library, DisplaySpace::Srgb, ChannelOrder::Rgba);
    scheduler.set_photo(handles(gpu), photo.upload(gpu), &SourceColorSpace::srgb());
    // 180×120 = 21 600 px：在常规预算 40 000 以内，超过 100% 视口的负片预算 14 400 × 25/36 = 10 000，
    // 比例取 0.65。
    scheduler.set_budget(crate::schedule::RenderBudget::new(40_000, 14_400));
    let clock = RequestClock::new();
    let params = FilmParams {
        exposure: 0.4,
        temperature: -40.0,
        tint: 15.0,
        halation: 37.5,
        grain: 1.0,
        frame: Frame::F135,
        print_exposure: -0.1,
        filters: [5.0, -5.0, 10.0],
        ..FilmParams::default()
    };
    let mut st = state(&params);
    st.film.stock = model.negative.clone();
    let region = RenderRegion {
        origin: [301, 197],
        size: Size::new(180, 120),
    };
    let render_at = |scheduler: &mut Scheduler, phase: Phase, st: &EditState| {
        scheduler
            .render_region(handles(gpu), clock.issue(), phase, st, size, region, &clock)
            .expect("局部渲染成功")
    };

    // 1) 拖动中、负片缓存不命中：降分辨率。
    let lo = render_at(&mut scheduler, Phase::Interactive, &st);
    let lo_img = read_rgb8(gpu, &lo.texture);
    let scaled = lo.geometry.size;
    assert_eq!(
        scaled,
        Size::new(
            (f64::from(size.width) * 0.65).round() as u32,
            (f64::from(size.height) * 0.65).round() as u32
        )
    );
    let lo_region = RenderRegion {
        origin: lo.geometry.tile_origin,
        size: lo.geometry.tile_size.expect("局部渲染"),
    };
    assert_eq!(
        (lo.texture.width(), lo.texture.height()),
        (lo_region.size.width, lo_region.size.height)
    );
    let [x, y, w, h] = lo.geometry.source_rect();
    assert!(x <= f64::from(region.origin[0]) && y <= f64::from(region.origin[1]));
    assert!(x + w >= f64::from(region.origin[0] + region.size.width) - 1e-9);
    assert!(y + h >= f64::from(region.origin[1] + region.size.height) - 1e-9);

    let stitched = render_stitched(gpu, &mut scheduler, &clock, &st, scaled, 160);
    let vs_tiles = golden::compare(&crop(&stitched, lo_region), &lo_img);
    assert_eq!(
        vs_tiles.mismatched, 0,
        "降分辨率的 100% 视口应与同样缩小的整幅分块拼接逐位相同：{vs_tiles:?}"
    );
    let (_, whole) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        st.clone(),
        scaled,
    );
    let vs_whole = golden::compare(&crop(&whole, lo_region), &lo_img);
    eprintln!(
        "100% 视口拖动中降分辨率（{}）：{:?} → 整幅 {scaled:?} 里的 {lo_region:?}，对分块拼接逐位相同，对整幅单次渲染最大差 {}、不一致 {} / {}",
        gpu.info.name, region, vs_whole.max_abs_diff, vs_whole.mismatched, vs_whole.total
    );
    assert!(vs_whole.within(CHAIN_TOLERANCE), "{vs_whole:?}");

    // 2) 松手补全：满分辨率，结果就是请求的区域。
    let full = render_at(&mut scheduler, Phase::Settled, &st);
    assert_eq!(full.geometry.size, size);
    assert_eq!(full.geometry.tile_origin, region.origin);
    assert_eq!(full.geometry.tile_size, Some(region.size));
    assert_eq!(
        full.geometry.source_rect(),
        [
            f64::from(region.origin[0]),
            f64::from(region.origin[1]),
            f64::from(region.size.width),
            f64::from(region.size.height)
        ]
    );

    // 3) 只拖印放参数：负片缓存命中，按常规预算不降。
    let hits = scheduler.pipeline_cache_hits();
    let mut print_drag = st.clone();
    print_drag.print.exposure += 0.3;
    let print = render_at(&mut scheduler, Phase::Interactive, &print_drag);
    assert_eq!(print.geometry.size, size, "拖印放参数时不该降分辨率");
    assert_eq!(scheduler.pipeline_cache_hits(), hits + 1, "应命中负片缓存");
}

/// 4500 万像素真画幅的分块零接缝（规格第 19.3 节，D-15）：Super 16 上 Pro 400H 的 DIR 单侧边距最大（约 330 px）。
/// 同一张图按 1024、1536 两种块大小渲染，接缝落在不同的地方，拼出来要一样（≤ 1 个码值、不一致 ≤ 0.1%）。
/// 慢，平时不跑：`cargo test --release -p spektrum-core --lib fullres_tiles_agree -- --ignored --nocapture`。
#[test]
#[ignore = "4500 万像素，慢"]
fn fullres_tiles_agree() {
    let gpu = gpu_or_skip!();
    let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let read = |id: &str| {
        FilmStock::from_toml(&std::fs::read_to_string(films.join(format!("{id}.toml"))).unwrap())
            .unwrap()
    };
    let full = Size::new(8192, 5464);
    // 大块的明暗、细条和噪声：散射、DIR、光晕在每一处都有东西可算。
    let mut raw = vec![0u8; (full.pixels() * 8) as usize];
    for y in 0..full.height {
        for x in 0..full.width {
            let block = ((x / 700) + (y / 500)) % 2 == 0;
            let stripe = (x / 3 + y / 5) % 2 == 0;
            let base = if block { 50_000 } else { 6_000 };
            let v = base + if stripe { 4_000 } else { 0 };
            let off = (y as usize * full.width as usize + x as usize) * 8;
            for (k, c) in [v, v * 9 / 10, v * 8 / 10, 65_535u32]
                .into_iter()
                .enumerate()
            {
                raw[off + 2 * k..off + 2 * k + 2].copy_from_slice(&(c as u16).to_le_bytes());
            }
        }
    }
    let photo = gpu.upload_texture(
        crate::input_transform::INPUT_FORMAT,
        full.width,
        full.height,
        &raw,
    );
    drop(raw);
    for (stock, frame) in [
        ("fujicolor-pro-400h", Frame::Super16),
        ("kodak-portra-400", Frame::Super16),
        ("fujicolor-pro-400h", Frame::Half),
    ] {
        let mut st = EditState::default();
        st.film.stock = stock.into();
        st.film.frame = frame;
        let library = Arc::new(FilmLibrary::new([read(stock), read(&st.print.paper)]).unwrap());
        let mut scheduler = scheduler(&gpu.device, library, DisplaySpace::Srgb, ChannelOrder::Rgba);
        scheduler.set_photo(handles(gpu), photo.clone(), &SourceColorSpace::srgb());
        let clock = RequestClock::new();
        let mut render = |tile_size: u32| {
            let mut out = vec![[0u8; 3]; full.pixels() as usize];
            let seq = clock.issue();
            assert!(scheduler.render_tiled(
                handles(gpu),
                seq,
                &st,
                full,
                tile_size,
                &clock,
                |tile| {
                    let raw = gpu.read_rgba8(&tile.texture);
                    let tw = tile.texture.width() as usize;
                    for ty in 0..tile.core_size.height {
                        let src_y = (tile.core_offset[1] + ty) as usize;
                        let dst_y = (tile.origin[1] + ty) as usize;
                        for tx in 0..tile.core_size.width {
                            let p = raw[src_y * tw + (tile.core_offset[0] + tx) as usize];
                            out[dst_y * full.width as usize + (tile.origin[0] + tx) as usize] =
                                [p[0], p[1], p[2]];
                        }
                    }
                }
            ));
            Rgb8Image {
                width: full.width,
                height: full.height,
                pixels: out,
            }
        };
        let diff = golden::compare(&render(1024), &render(1536));
        eprintln!(
            "4500 万像素分块 1024 对 1536（{stock}，{}，{}）：最大差 {}，不一致 {} / {}（{:.4}%）",
            frame.id(),
            gpu.info.name,
            diff.max_abs_diff,
            diff.mismatched,
            diff.total,
            100.0 * diff.mismatch_fraction(),
        );
        assert!(diff.within(CHAIN_TOLERANCE), "{diff:?}");
    }
}

/// 反转片（D-39）分块与 100% 视口零接缝验证（覆盖直接卷积与低分辨率 DIR 格子）。
#[test]
fn reversal_tiled_and_region_match_full_frame_without_seams() {
    let gpu = gpu_or_skip!();
    for (magnify, frame) in [(1.0, Frame::F135), (13.0, Frame::F135)] {
        let mut rev = crate::film::tests::data::synthetic_reversal().clone();
        let sp = rev.spatial.as_mut().unwrap();
        sp.scatter_um = sp.scatter_um.map(|v| v * magnify);
        sp.dir_sigma_um = sp.dir_sigma_um.map(|v| v * magnify);
        let gr = rev.granularity.as_mut().unwrap();
        gr.aperture_um *= magnify;
        gr.cloud_diameter_um *= magnify;
        let model = FilmModel::build_reversal(&rev).unwrap();
        let library = Arc::new(
            FilmLibrary::new([
                crate::film::tests::data::portra().clone(),
                rev,
                crate::film::tests::data::portra_endura().clone(),
            ])
            .unwrap(),
        );
        check_tiles(
            gpu,
            library,
            &model,
            frame,
            &format!("反转片放大 {magnify} 倍，{}", frame.id()),
        );
    }
}

/// 黑白（第 22.9 节）分块与 100% 视口零接缝验证（单色颗粒、邻接效应的直接卷积与低分辨率格子、红镜）。
#[test]
fn bw_tiled_and_region_match_full_frame_without_seams() {
    let gpu = gpu_or_skip!();
    for (magnify, frame) in [(1.0, Frame::F135), (13.0, Frame::F135)] {
        let mut tri_x = crate::film::tests::data::tri_x().clone();
        let sp = tri_x.spatial.as_mut().unwrap();
        sp.scatter_um = sp.scatter_um.map(|v| v * magnify);
        sp.dir_sigma_um = sp.dir_sigma_um.map(|v| v * magnify);
        let gr = tri_x.granularity.as_mut().unwrap();
        gr.aperture_um *= magnify;
        gr.cloud_diameter_um *= magnify;
        let rc = crate::film::tests::data::multigrade_rc().clone();
        let model = FilmModel::build(&tri_x, &rc).unwrap();
        let library = Arc::new(
            FilmLibrary::new([
                crate::film::tests::data::portra().clone(),
                crate::film::tests::data::portra_endura().clone(),
                tri_x,
                rc,
            ])
            .unwrap(),
        );
        check_tiles(
            gpu,
            library,
            &model,
            frame,
            &format!("黑白放大 {magnify} 倍，{}", frame.id()),
        );
    }
}

/// 阶段 5 性能测量（`cargo test --release -p spektrum-core --lib perf03_and_checkpoint2_engine_bench -- --ignored --nocapture`）：
/// 1. PERF-03：4500 万像素（8192×5464）全分辨率按图块渲染 + CPU 读回，对比 512/1024/1536/2048 图块耗时；
/// 2. 检查点二引擎端帧时（2560×1600 视口）：拖印放参数（命中负片缓存）、拖负片曝光（全分辨率 vs 0.75× 2.3 MP）、
///    100% 缩放视口平移（在 45 MP 原图上裁 2560×1600）。
///
/// 默认用默认的一对；环境变量 `SPEKTRUM_BENCH_STOCK` 换负片（`data/films/` 里的编号，例如
/// `fujicolor-pro-400h`，它的 DIR 扩散半径最大）；`SPEKTRUM_BENCH_FRAME` 换画幅（编号，例如 `super16`）。
#[test]
#[ignore = "性能测量（阶段 5，需 --release 与真实 GPU）"]
fn perf03_and_checkpoint2_engine_bench() {
    use std::time::Instant;

    let gpu = gpu_or_skip!();
    let mut base_state = EditState::default();
    let library = match std::env::var("SPEKTRUM_BENCH_STOCK") {
        Ok(id) => {
            let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
            let read = |id: &str| {
                FilmStock::from_toml(
                    &std::fs::read_to_string(films.join(format!("{id}.toml"))).unwrap(),
                )
                .unwrap()
            };
            base_state.film.stock = id.clone();
            let negative = read(&id);
            let mut stocks = vec![negative, read(&base_state.print.paper)];
            if stocks[0].kind.is_reversal() || stocks[0].kind.is_bw_negative() {
                stocks.push(read(crate::film::DEFAULT_NEGATIVE));
            }
            if stocks[0].kind.is_bw_negative() {
                // 黑白负片印到黑白相纸（`print.bw_paper`），红镜：滤镜只换曝光表的起点，耗时和无滤镜一样。
                stocks.push(read(&base_state.print.bw_paper));
                base_state.film.bw_filter = crate::film::BwFilter::Red;
            }
            Arc::new(FilmLibrary::new(stocks).unwrap())
        }
        Err(_) => library(),
    };
    if let Ok(id) = std::env::var("SPEKTRUM_BENCH_FRAME") {
        base_state.film.frame = Frame::ALL.into_iter().find(|f| f.id() == id).unwrap();
    }
    if let Ok(paper) = std::env::var("SPEKTRUM_BENCH_PAPER") {
        base_state.print.paper = paper;
    }
    let paper = library.print_paper_id(&base_state).to_string();
    eprintln!(
        "=== 阶段 5 性能测量（{}，{} → {paper}，{}）===",
        gpu.info.name,
        base_state.film.stock,
        base_state.film.frame.id()
    );

    // 1) 构造 4500 万像素（8192×5464）合成 16 位测试图并上传。
    let full = Size::new(8192, 5464);
    let mut raw_u16 = vec![0u8; (full.pixels() * 8) as usize];
    for y in 0..full.height {
        let g_base = ((y * 50_000) / full.height) as u16;
        for x in 0..full.width {
            let r = ((x * 55_000) / full.width) as u16;
            let b = (65_535u16).saturating_sub(r / 2);
            let off = (y as usize * full.width as usize + x as usize) * 8;
            raw_u16[off..off + 2].copy_from_slice(&r.to_le_bytes());
            raw_u16[off + 2..off + 4].copy_from_slice(&g_base.to_le_bytes());
            raw_u16[off + 4..off + 6].copy_from_slice(&b.to_le_bytes());
            raw_u16[off + 6..off + 8].copy_from_slice(&65_535u16.to_le_bytes());
        }
    }
    let photo_tex = gpu.upload_texture(
        crate::input_transform::INPUT_FORMAT,
        full.width,
        full.height,
        &raw_u16,
    );
    drop(raw_u16);

    let scheduler_library = library.clone();
    let mut scheduler = scheduler(
        &gpu.device,
        library,
        DisplaySpace::DisplayP3,
        ChannelOrder::Bgra,
    );
    scheduler.set_photo(handles(gpu), photo_tex, &SourceColorSpace::srgb());
    let clock = RequestClock::new();

    // 预热模型建表。
    let warm_req = RenderRequest {
        seq: clock.issue(),
        phase: Phase::Settled,
        state: base_state.clone(),
        display: Size::new(2560, 1600),
    };
    let warm = scheduler.render(handles(gpu), warm_req, &clock).unwrap();
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(warm.submission),
        timeout: None,
    });

    // --- PERF-03: 45 MP 全分辨率按图块渲染 + CPU 读回 ---
    let mut out_rgba = vec![0u8; (full.pixels() * 4) as usize];
    for tile_size in [512u32, 1024, 1536, 2048] {
        // 复用双缓冲风格的 staging 缓冲测真实导出路径（仅拷贝有效 core 区域，不拷 halo）。
        let max_padded_row = (tile_size * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("perf03-staging"),
            size: u64::from(max_padded_row) * u64::from(tile_size),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut tiles = 0u32;
        // 换一点曝光避免复用前一次预计算光晕。
        let mut st = base_state.clone();
        st.film.exposure = 0.01 * f64::from(tile_size / 512);
        let start = Instant::now();
        let seq = clock.issue();
        let ok = scheduler.render_tiled(handles(gpu), seq, &st, full, tile_size, &clock, |tile| {
            tiles += 1;
            let cw = tile.core_size.width;
            let ch = tile.core_size.height;
            let tight = (cw * 4) as usize;
            let padded = (cw * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            enc.copy_texture_to_buffer(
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
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(ch),
                    },
                },
                wgpu::Extent3d {
                    width: cw,
                    height: ch,
                    depth_or_array_layers: 1,
                },
            );
            let copy_sub = gpu.queue.submit([enc.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            staging
                .slice(0..u64::from(padded) * u64::from(ch))
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(copy_sub),
                timeout: None,
            });
            rx.recv().unwrap().unwrap();
            {
                let view = staging
                    .slice(0..u64::from(padded) * u64::from(ch))
                    .get_mapped_range()
                    .unwrap();
                for row in 0..ch as usize {
                    let src = &view[row * padded as usize..row * padded as usize + tight];
                    let dst_off = ((tile.origin[1] as usize + row) * full.width as usize
                        + tile.origin[0] as usize)
                        * 4;
                    out_rgba[dst_off..dst_off + tight].copy_from_slice(src);
                }
            }
            staging.unmap();
        });
        let elapsed_ms = start.elapsed().as_secs_f64() * 1e3;
        assert!(ok);
        eprintln!(
            "PERF-03 45 MP (8192×5464) tile={tile_size}（{tiles} 块，含读回与拼接）：{elapsed_ms:.1} ms（目标 ≤ 2000 ms）"
        );
    }
    drop(out_rgba);

    // --- 检查点二引擎端帧时统计工具 ---
    let summarize = |label: &str, mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        let pct = |p: f64| -> f64 {
            let idx = ((samples.len() as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(samples.len() - 1);
            samples[idx]
        };
        eprintln!(
            "引擎帧时 {label}（n={}）：p50={:.2} ms，p95={:.2} ms，p99={:.2} ms，max={:.2} ms",
            samples.len(),
            pct(0.50),
            pct(0.95),
            pct(0.99),
            *samples.last().unwrap(),
        );
    };

    // `vary(状态, t)` 按进度 t ∈ [0, 1) 改拖动的那个参数。
    let bench_drag = |sched: &mut Scheduler,
                      display: Size,
                      vary: &dyn Fn(&mut EditState, f64),
                      iters: usize|
     -> Vec<f64> {
        let mut st = base_state.clone();
        // 预热缓存。
        let req = RenderRequest {
            seq: clock.issue(),
            phase: Phase::Interactive,
            state: st.clone(),
            display,
        };
        let r = sched.render(handles(gpu), req, &clock).unwrap();
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(r.submission),
            timeout: None,
        });
        let mut times = Vec::with_capacity(iters);
        for i in 0..iters {
            vary(&mut st, i as f64 / iters as f64);
            let t0 = Instant::now();
            let req = RenderRequest {
                seq: clock.issue(),
                phase: Phase::Interactive,
                state: st.clone(),
                display,
            };
            let r = sched.render(handles(gpu), req, &clock).unwrap();
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(r.submission),
                timeout: None,
            });
            times.push(t0.elapsed().as_secs_f64() * 1e3);
        }
        times
    };

    let vp_full = Size::new(2560, 1600);
    // 先跑一次 Settled 把 2560×1600 负片结果填进缓存，再测拖印放曝光（命中全分辨率负片缓存）。
    let settle_req = RenderRequest {
        seq: clock.issue(),
        phase: Phase::Settled,
        state: base_state.clone(),
        display: vp_full,
    };
    let settled = scheduler.render(handles(gpu), settle_req, &clock).unwrap();
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(settled.submission),
        timeout: None,
    });
    summarize(
        "拖印放曝光 2560×1600（命中全分辨率负片缓存）",
        bench_drag(
            &mut scheduler,
            vp_full,
            &|st, t| st.print.exposure = -1.0 + 2.0 * t,
            120,
        ),
    );
    // 基础调参（D-43）：拖影调与印放一样命中负片缓存；拖色温、光晕和负片曝光一样按 1536×960 重跑负片环节，
    // 色温（和曝光）连光晕低频图一起重算，光晕只改叠加增益、低频图命中缓存。
    summarize(
        "拖高光 2560×1600（D-43，命中全分辨率负片缓存）",
        bench_drag(
            &mut scheduler,
            vp_full,
            &|st, t| st.tone.highlights = -80.0 + 160.0 * t,
            120,
        ),
    );
    summarize(
        "拖负片曝光 2560×1600（自动触发 D-35 1536×960 交互预算）",
        bench_drag(
            &mut scheduler,
            vp_full,
            &|st, t| st.film.exposure = -1.0 + 2.0 * t,
            120,
        ),
    );
    summarize(
        "拖色温 2560×1600（D-43，1536×960，光晕低频图每帧重算）",
        bench_drag(
            &mut scheduler,
            vp_full,
            &|st, t| st.film.temperature = -80.0 + 160.0 * t,
            120,
        ),
    );
    summarize(
        "拖光晕 2560×1600（D-43，1536×960，光晕低频图命中缓存）",
        bench_drag(
            &mut scheduler,
            vp_full,
            &|st, t| st.film.halation = 5.0 + 90.0 * t,
            120,
        ),
    );
    // 同时测松手补全 2560×1600 全分辨率单帧耗时。
    let mut settled_times = Vec::with_capacity(40);
    let mut st = base_state.clone();
    for i in 0..40usize {
        st.film.exposure = -1.0 + 2.0 * (i as f64 / 40.0);
        let t0 = Instant::now();
        let req = RenderRequest {
            seq: clock.issue(),
            phase: Phase::Settled,
            state: st.clone(),
            display: vp_full,
        };
        let r = scheduler.render(handles(gpu), req, &clock).unwrap();
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(r.submission),
            timeout: None,
        });
        settled_times.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    summarize("松手补全负片 2560×1600（全分辨率 4.1 MP）", settled_times);

    // 100% 视口平移（在 8192×5464 原图上取 2560×1600 局部）。拖动中（Interactive）的帧按交互预算降分辨率
    // （D-40 补充一）；“满分辨率”一段用松手补全（Settled）的路径，对照降分辨率前的开销。
    let st = base_state.clone();
    let mut render_pan = |phase: Phase, region: RenderRegion| -> f64 {
        let t0 = Instant::now();
        let r = scheduler
            .render_region(
                handles(gpu),
                clock.issue(),
                phase,
                &st,
                full,
                region,
                &clock,
            )
            .unwrap();
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(r.submission),
            timeout: None,
        });
        t0.elapsed().as_secs_f64() * 1e3
    };
    let mut bench_pan = |phase: Phase, region_at: &dyn Fn(u32) -> RenderRegion| -> Vec<f64> {
        (0..60u32)
            .map(|i| render_pan(phase, region_at(i)))
            .collect()
    };
    let diagonal = |i: u32| RenderRegion {
        origin: [i * 40, i * 25],
        size: vp_full,
    };
    summarize(
        "100% 视口平移 2560×1600（45 MP 原图）",
        bench_pan(Phase::Interactive, &diagonal),
    );
    summarize(
        "100% 视口平移满分辨率 2560×1600（松手补全的路径）",
        bench_pan(Phase::Settled, &diagonal),
    );
    // 贴着上边平移：离上边 0–59 px 来回变（不到 halo），读取窗口在这个方向上一直碰到整幅边缘。
    let pan_times = bench_pan(Phase::Interactive, &|i| RenderRegion {
        origin: [3000 + i * 40, (i * 7) % 60],
        size: vp_full,
    });
    summarize("100% 视口贴上边平移 2560×1600（离上边 0–59 px）", pan_times);
    // 照片往左上拖出视口：右下角的可见区域每帧缩小 8 px。
    let pan_times = bench_pan(Phase::Interactive, &|i| {
        let size = Size::new(vp_full.width - 8 * i, vp_full.height - 8 * i);
        RenderRegion {
            origin: [full.width - size.width, full.height - size.height],
            size,
        }
    });
    summarize("100% 视口照片拖出视口（可见区每帧缩 8 px）", pan_times);
    // 起步和停手：松手补全一帧（满分辨率），再平移 6 帧（拖动中），再停手补全；20 轮。拖动中的第一帧和
    // 停手补全那一帧要换一套尺寸不同的中间纹理。
    let (mut first_moves, mut settles) = (Vec::new(), Vec::new());
    for round in 0..20u32 {
        let at = |i: u32| RenderRegion {
            origin: [500 + round * 150 + i * 30, 400 + round * 90 + i * 20],
            size: vp_full,
        };
        render_pan(Phase::Settled, at(0));
        first_moves.push(render_pan(Phase::Interactive, at(1)));
        for i in 2..7 {
            render_pan(Phase::Interactive, at(i));
        }
        settles.push(render_pan(Phase::Settled, at(6)));
    }
    summarize("100% 视口起步第一帧（拖动中）", first_moves);
    summarize("100% 视口停手补全帧（满分辨率）", settles);

    // release_caches（D-38）之后的第一帧：输入转换、光晕源统计、负片缓存、光晕图都按需重建（2560×1600 松手补全）。
    {
        let mut times = Vec::with_capacity(5);
        for _ in 0..5 {
            scheduler.release_caches();
            let t0 = Instant::now();
            let req = RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: base_state.clone(),
                display: vp_full,
            };
            let r = scheduler.render(handles(gpu), req, &clock).unwrap();
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(r.submission),
                timeout: None,
            });
            times.push(t0.elapsed().as_secs_f64() * 1e3);
        }
        summarize(
            "release_caches 之后第一帧 2560×1600（全部按需重建，含 45 MP 光晕源统计）",
            times,
        );
    }
    drop(scheduler);

    // 基础调参（D-43）新增的量：
    // 1. 打开照片时的光晕源统计（输入转换规格第 3.4 节，读两遍整张原图），2400 万 / 4500 万像素、16 / 8 位；
    //    对照同一张图第一次输入转换到 2560×1600 的耗时（两者在打开照片时一起提交）。
    // 2. 拖色温时每帧的光晕源（负片环节 prepare_global：两组 L1 + ψ + 三级模糊，网格 ≤ 512 px），单独提交量。
    {
        let median = |mut v: Vec<f64>| -> f64 {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let mut hal_stats_45 = None;
        for (photo_size, label) in [
            (Size::new(6000, 4000), "2400 万像素 6000×4000"),
            (full, "4500 万像素 8192×5464"),
        ] {
            for eight_bit in [false, true] {
                let (format, bytes_per_px) = if eight_bit {
                    (crate::input_transform::INPUT_FORMAT_8, 4usize)
                } else {
                    (crate::input_transform::INPUT_FORMAT, 8usize)
                };
                let (w, h) = (photo_size.width as usize, photo_size.height as usize);
                let mut bytes = vec![0u8; w * h * bytes_per_px];
                for y in 0..h {
                    for x in 0..w {
                        // 渐变加稀疏的亮点（每 97 × 89 px 一个 5 px 的截顶亮块），分组时两组都有像素。
                        let spot = x % 97 < 5 && y % 89 < 5;
                        let rgb = if spot {
                            [1.0f64; 3]
                        } else {
                            let fx = x as f64 / w as f64;
                            let fy = y as f64 / h as f64;
                            [fx * 0.8, fy * 0.7, 0.5 - 0.3 * fx * fy]
                        };
                        let off = (y * w + x) * bytes_per_px;
                        for (k, v) in rgb.into_iter().chain([1.0]).enumerate() {
                            if eight_bit {
                                bytes[off + k] = (v * 255.0).round() as u8;
                            } else {
                                let code = (v * 65535.0).round() as u16;
                                bytes[off + 2 * k..off + 2 * k + 2]
                                    .copy_from_slice(&code.to_le_bytes());
                            }
                        }
                    }
                }
                let tex = gpu.upload_texture(format, photo_size.width, photo_size.height, &bytes);
                drop(bytes);
                let input = InputTransform::new(&gpu.device, &SourceColorSpace::srgb());
                // 打开照片时的整幅预览按视口适应；网格由整幅尺寸定，长边 ≤ 512（2560×1600 → 512×320）。
                let grid = spatial::halation_size(vp_full);
                let hi = InputTransform::create_stats_output(&gpu.device, grid);
                let lo = InputTransform::create_stats_output(&gpu.device, grid);
                let out = InputTransform::create_output(&gpu.device, vp_full);
                let mut stats = Vec::new();
                let mut transform = Vec::new();
                for round in 0..11 {
                    let t0 = Instant::now();
                    let mut enc = gpu
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                    input.halation_stats(&gpu.device, &mut enc, &tex, &hi, &lo);
                    gpu.submit_and_wait(enc);
                    let stats_ms = t0.elapsed().as_secs_f64() * 1e3;
                    let t0 = Instant::now();
                    let mut enc = gpu
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                    input.transform(&gpu.device, &mut enc, &tex, &out);
                    gpu.submit_and_wait(enc);
                    let transform_ms = t0.elapsed().as_secs_f64() * 1e3;
                    // 第 0 轮含着色器管线首次提交的开销，单独打印、不进中位数。
                    if round == 0 {
                        eprintln!(
                            "光晕源统计首轮（{label}，{} 位）：{stats_ms:.2} ms；输入转换到 2560×1600 首轮 {transform_ms:.2} ms",
                            if eight_bit { 8 } else { 16 }
                        );
                    } else {
                        stats.push(stats_ms);
                        transform.push(transform_ms);
                    }
                }
                let (min_stats, max_stats) = (
                    stats.iter().copied().fold(f64::INFINITY, f64::min),
                    stats.iter().copied().fold(0.0, f64::max),
                );
                let median_stats = median(stats);
                eprintln!(
                    "光晕源统计（{label}，{} 位，网格 {}×{}，10 轮）：中位数 {median_stats:.2} ms [{min_stats:.2}–{max_stats:.2}]；输入转换到 2560×1600 中位数 {:.2} ms",
                    if eight_bit { 8 } else { 16 },
                    grid.width,
                    grid.height,
                    median(transform),
                );
                if !eight_bit && photo_size == full {
                    hal_stats_45 = Some((input, tex, hi, lo));
                }
            }
        }

        // 拖色温时的光晕源：只跑负片环节的 prepare_global（光晕低频图），每次换色温都重算。
        let (_input, _tex, hi, lo) = hal_stats_45.expect("上面建过 4500 万像素的统计");
        let mut neg = crate::film::NegativeStage::new(&gpu.device, scheduler_library.clone());
        let context = GlobalContext {
            halation_hi: &hi,
            halation_lo: &lo,
            stats_id: 1,
        };
        let mut st = base_state.clone();
        let mut times = Vec::with_capacity(120);
        for i in 0..121 {
            st.film.temperature = -80.0 + 160.0 * (i as f64 / 121.0);
            let t0 = Instant::now();
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            neg.prepare_global(handles(gpu), &mut enc, &st, &context);
            gpu.submit_and_wait(enc);
            // 第 0 次含建表和建纹理，不计。
            if i > 0 {
                times.push(t0.elapsed().as_secs_f64() * 1e3);
            }
        }
        summarize(
            &format!(
                "拖色温时光晕源单独提交（两组 L1 + ψ + 三级模糊，网格 {}×{}）",
                hi.width(),
                hi.height()
            ),
            times,
        );
        // 对照：同样单独提交、光晕低频图命中缓存（拖光晕）时的空提交开销。
        let mut times = Vec::with_capacity(120);
        for i in 0..120 {
            st.film.halation = 5.0 + 90.0 * (i as f64 / 120.0);
            let t0 = Instant::now();
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            neg.prepare_global(handles(gpu), &mut enc, &st, &context);
            gpu.submit_and_wait(enc);
            times.push(t0.elapsed().as_secs_f64() * 1e3);
        }
        summarize("对照：光晕低频图命中缓存时同样单独提交（空提交）", times);
    }

    // Phase 4A 换卷颗粒瓦片 GPU 建表与尺寸烘焙耗时（冷启动 64×64 剔除主渲染开销，目标 < 250 ms）。
    {
        use crate::film::NegativeStage;
        use crate::pipeline::{RenderGeometry, Stage};
        let tiny = Size::new(64, 64);
        let tiny_bytes: Vec<u8> = [0.18f32; 4]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .cycle()
            .take((tiny.pixels() * 16) as usize)
            .collect();
        let tiny_in = gpu.upload_texture(
            crate::film::NEGATIVE_FORMAT,
            tiny.width,
            tiny.height,
            &tiny_bytes,
        );
        let tiny_out = NegativeStage::create_output(&gpu.device, tiny);
        let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
        let read_stock = |id: &str| {
            FilmStock::from_toml(
                &std::fs::read_to_string(films.join(format!("{id}.toml"))).unwrap(),
            )
            .unwrap()
        };
        let bench_lib = Arc::new(
            FilmLibrary::new(vec![
                read_stock("kodak-portra-400"),
                read_stock("fujichrome-velvia-50"),
                read_stock("kodak-tri-x-400"),
                read_stock("kodak-supra-endura"),
                read_stock("ilford-multigrade-v-rc"),
            ])
            .unwrap(),
        );
        let mut neg = NegativeStage::new(&gpu.device, bench_lib);
        for (stock_id, label) in [
            ("kodak-portra-400", "彩负 3 通道 12.75 MiB"),
            ("fujichrome-velvia-50", "反转 3 通道 12.75 MiB"),
            ("kodak-tri-x-400", "黑白 1 通道 4.25 MiB"),
        ] {
            let mut st_cold = EditState::default();
            st_cold.film.stock = stock_id.into();
            // 只量颗粒：关掉光晕（小图块没有经 prepare_global 的全图光晕图）。
            st_cold.film.halation = 0.0;
            // 先用 grain=0 预热 CPU 表与负片缓冲，只纯测 GPU 物理瓦片建表 + 首次尺寸烘焙。
            st_cold.film.grain = 0.0;
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            neg.apply(handles(gpu), &mut enc, &st_cold, &tiny_in, &tiny_out);
            gpu.submit_and_wait(enc);

            st_cold.film.grain = 1.0;
            let t0 = Instant::now();
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            neg.apply(handles(gpu), &mut enc, &st_cold, &tiny_in, &tiny_out);
            gpu.submit_and_wait(enc);
            let cold_ms = t0.elapsed().as_secs_f64() * 1e3;

            // 用真实 1536×960（128² 网格）与 2560×1600（256² 网格）视口几何分别实测纯 Tier-2 尺寸预烘焙（命中 Tier-1 Q14 i32 SAT）。
            let bake_with_full = |neg: &mut NegativeStage, full_w: u32, full_h: u32| -> f64 {
                let geom = RenderGeometry {
                    source: Size::new(full_w, full_h),
                    size: Size::new(full_w, full_h),
                    tile_origin: [0, 0],
                    tile_size: Some(tiny),
                };
                let t = Instant::now();
                let mut enc = gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                neg.record(
                    handles(gpu),
                    &crate::pipeline::RenderParams {
                        state: &st_cold,
                        geometry: geom,
                    },
                    &mut enc,
                    &tiny_in,
                    &tiny_out,
                );
                gpu.submit_and_wait(enc);
                t.elapsed().as_secs_f64() * 1e3
            };
            let bake_128_ms = bake_with_full(&mut neg, 1536, 960);
            let bake_256_ms = bake_with_full(&mut neg, 2560, 1600);

            eprintln!(
                "Phase 4A 换卷 GPU 瓦片建表（{stock_id}，{label}）：首次建表={cold_ms:.2} ms（目标 < 250 ms），预烘焙 128²={bake_128_ms:.2} ms / 256²={bake_256_ms:.2} ms"
            );
        }
    }
}

#[test]
fn golden_cpu_reference() {
    let photo = golden_codes();
    for (name, size, params) in golden_cases() {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference(&photo, size, &params),
            CHAIN_TOLERANCE,
        );
    }
}

#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    let photo = golden_codes();
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (name, size, params) in golden_cases() {
        let (_, actual) = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Settled,
            state(&params),
            size,
        );
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    let photo = golden_codes();
    for (name, size, params) in golden_cases() {
        golden::update(name, &reference(&photo, size, &params));
    }
}

/// 反转片（D-39）金样图：真实 Velvia 50 与 Provia 100F 胶片包，独立于既有负片金样图。
fn reversal_golden_cases() -> [(&'static str, &'static FilmModel, Size, FilmParams); 2] {
    [
        (
            "film_reversal_velvia50_256x128",
            crate::film::tests::data::velvia50_model(),
            Size::new(256, 128),
            FilmParams {
                exposure: 0.5,
                ..FilmParams::default()
            },
        ),
        (
            "film_reversal_provia100f_151x75",
            crate::film::tests::data::provia100f_model(),
            Size::new(151, 75),
            FilmParams {
                exposure: -0.3,
                ..FilmParams::default()
            },
        ),
    ]
}

#[test]
fn reversal_qa02_linear_output() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(640, 480), 29);
    let params = FilmParams {
        exposure: 0.25,
        ..FilmParams::default()
    };
    let model = crate::film::tests::data::velvia50_model();
    let mut st = state(&params);
    st.film.stock = model.negative.clone();
    let worst = qa02_for_stock(
        gpu,
        &photo,
        &SourceColorSpace::srgb(),
        Size::new(301, 227),
        model,
        &st,
        &params,
    );
    eprintln!(
        "QA-02 反转片 Velvia 50（随机码值，{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}，QA-02 是 1",
        gpu.info.name
    );
    assert!(worst <= MAX_QA02_CODES);
}

#[test]
fn reversal_golden_cpu_reference() {
    let photo = golden_codes();
    for (name, model, size, params) in reversal_golden_cases() {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
            CHAIN_TOLERANCE,
        );
    }
}

#[test]
fn reversal_golden_gpu() {
    let gpu = gpu_or_skip!();
    let photo = golden_codes();
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (name, model, size, params) in reversal_golden_cases() {
        let mut st = state(&params);
        st.film.stock = model.negative.clone();
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, st, size);
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 生成/更新反转片金样图（不触碰原有负片金样图）。
#[test]
#[ignore = "只在有意改变反转片输出时运行"]
fn update_golden_reversal() {
    let photo = golden_codes();
    for (name, model, size, params) in reversal_golden_cases() {
        golden::update(
            name,
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
        );
    }
}

/// 黑白（第 22.9 节）金样图：Tri-X 400 印到 Multigrade V RC，无镜 2 号、红镜 4 号；独立于既有金样图。
fn bw_golden_cases() -> [(&'static str, &'static FilmModel, Size, FilmParams); 2] {
    use crate::film::BwFilter;
    [
        (
            "film_bw_trix400_none_g2_256x128",
            crate::film::tests::data::tri_x_rc_model(),
            Size::new(256, 128),
            FilmParams {
                exposure: 0.3,
                bw_filter: BwFilter::None,
                bw_grade: 2.0,
                ..FilmParams::default()
            },
        ),
        (
            "film_bw_trix400_red_g4_151x75",
            crate::film::tests::data::tri_x_rc_model(),
            Size::new(151, 75),
            FilmParams {
                exposure: -0.2,
                bw_filter: BwFilter::Red,
                bw_grade: 4.0,
                ..FilmParams::default()
            },
        ),
    ]
}

fn bw_state(model: &FilmModel, params: &FilmParams) -> EditState {
    let mut st = state(params);
    st.film.stock = model.negative.clone();
    st.print.bw_paper = model.bw().expect("黑白模型").paper.clone();
    st
}

#[test]
fn bw_qa02_linear_output() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(640, 480), 31);
    for (_, model, _, params) in bw_golden_cases() {
        let st = bw_state(model, &params);
        let worst = qa02_for_stock(
            gpu,
            &photo,
            &SourceColorSpace::srgb(),
            Size::new(301, 227),
            model,
            &st,
            &params,
        );
        eprintln!(
            "QA-02 黑白 {:?} {}（随机码值，{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
            params.bw_filter, params.bw_grade, gpu.info.name
        );
        assert!(worst <= MAX_QA02_CODES);
    }
}

#[test]
fn bw_golden_cpu_reference() {
    let photo = golden_codes();
    for (name, model, size, params) in bw_golden_cases() {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
            CHAIN_TOLERANCE,
        );
    }
}

#[test]
fn bw_golden_gpu() {
    let gpu = gpu_or_skip!();
    let photo = golden_codes();
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (name, model, size, params) in bw_golden_cases() {
        let st = bw_state(model, &params);
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, st, size);
        // 胶片环节的输出 R = G = B 逐位相同（film::tests::bw）；显示编码的 TPDF 抖动按通道独立、幅度
        // ±1 个码值（显示编码规格），8 位输出的通道之间最多差 2 个码值。
        let spread = actual
            .pixels
            .iter()
            .map(|p| p.iter().max().unwrap() - p.iter().min().unwrap())
            .max()
            .unwrap();
        assert!(spread <= 2, "黑白 8 位输出通道之间差 {spread}");
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 生成/更新黑白金样图（不触碰原有金样图）：`cargo test -p spektrum-core --lib -- --ignored update_golden_bw`。
#[test]
#[ignore = "只在有意改变黑白输出时运行"]
fn update_golden_bw() {
    let photo = golden_codes();
    for (name, model, size, params) in bw_golden_cases() {
        golden::update(
            name,
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
        );
    }
}

/// 彩色负片底片直扫（规格第 23 节，Phase 1）金样图：Portra 400 标准与柔顺两档。
fn direct_neg_scan_golden_cases() -> [(&'static str, &'static FilmModel, Size, FilmParams); 2] {
    [
        (
            "film_direct_scan_portra400_std_256x128",
            crate::film::tests::data::portra_direct_scan_standard(),
            Size::new(256, 128),
            FilmParams {
                exposure: 0.5,
                ..FilmParams::default()
            },
        ),
        (
            "film_direct_scan_portra400_soft_151x75",
            crate::film::tests::data::portra_direct_scan_soft(),
            Size::new(151, 75),
            FilmParams {
                exposure: -0.4,
                print_exposure: 0.25,
                filters: [-8.0, 6.0, -10.0],
                ..FilmParams::default()
            },
        ),
    ]
}

fn direct_neg_scan_state(model: &FilmModel, params: &FilmParams) -> EditState {
    let mut st = state(params);
    st.film.stock = model.negative.clone();
    st.print.paper = model
        .direct_neg_scan()
        .expect("底片直扫模型")
        .profile
        .id()
        .into();
    st
}

#[test]
fn direct_neg_scan_qa02_linear_output() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(640, 480), 37);
    for (name, model, _, params) in direct_neg_scan_golden_cases() {
        let st = direct_neg_scan_state(model, &params);
        let worst = qa02_for_stock(
            gpu,
            &photo,
            &SourceColorSpace::srgb(),
            Size::new(301, 227),
            model,
            &st,
            &params,
        );
        eprintln!(
            "QA-02 底片直扫 {name}（随机码值，{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
            gpu.info.name
        );
        assert!(worst <= MAX_QA02_CODES);
    }
}

/// 彩色负片底片直扫（规格第 23 节）分块与 100% 视口零接缝验证（含解耦 DIR 与 P0-5 颗粒包络）。
#[test]
fn direct_neg_scan_tiled_and_region_match_full_frame_without_seams() {
    let gpu = gpu_or_skip!();
    for (magnify, frame) in [(1.0, Frame::F135), (13.0, Frame::F135)] {
        let mut neg = crate::film::tests::data::portra().clone();
        let sp = neg.spatial.as_mut().unwrap();
        sp.scatter_um = sp.scatter_um.map(|v| v * magnify);
        sp.dir_sigma_um = sp.dir_sigma_um.map(|v| v * magnify);
        let gr = neg.granularity.as_mut().unwrap();
        gr.aperture_um *= magnify;
        gr.cloud_diameter_um *= magnify;
        let model =
            FilmModel::build_direct_neg_scan(&neg, crate::film::DirectScanProfile::Standard)
                .unwrap();
        let library = Arc::new(
            FilmLibrary::new([neg, crate::film::tests::data::supra_endura().clone()]).unwrap(),
        );
        check_tiles(
            gpu,
            library,
            &model,
            frame,
            &format!("底片直扫放大 {magnify} 倍，{}", frame.id()),
        );
    }
}

#[test]
fn direct_neg_scan_golden_cpu_reference() {
    let photo = golden_codes();
    for (name, model, size, params) in direct_neg_scan_golden_cases() {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
            CHAIN_TOLERANCE,
        );
    }
}

#[test]
fn direct_neg_scan_golden_gpu() {
    let gpu = gpu_or_skip!();
    let photo = golden_codes();
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (name, model, size, params) in direct_neg_scan_golden_cases() {
        let st = direct_neg_scan_state(model, &params);
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, st, size);
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 生成/更新底片直扫金样图：`cargo test -p spektrum-core --lib -- --ignored update_golden_direct_neg_scan`。
#[test]
#[ignore = "只在有意改变底片直扫输出时运行"]
fn update_golden_direct_neg_scan() {
    let photo = golden_codes();
    for (name, model, size, params) in direct_neg_scan_golden_cases() {
        golden::update(
            name,
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
        );
    }
}

/// Phase 3 专属金样图：VISION 2383 电影正片（LAD + 5400 K 氙灯 + 窄带印片）与 Supra Endura 哑光纸面。
fn phase3_golden_cases() -> [(
    &'static str,
    &'static FilmModel,
    Size,
    FilmParams,
    crate::film::PrintSurface,
); 2] {
    use crate::film::PrintSurface;
    [
        (
            "film_2383_vision3_250d_256x128",
            crate::film::tests::data::vision3_2383_model(),
            Size::new(256, 128),
            FilmParams {
                exposure: 0.3,
                ..FilmParams::default()
            },
            PrintSurface::Clean,
        ),
        (
            "film_surface_matte_256x128",
            crate::film::tests::data::portra_supra_matte_model(),
            Size::new(256, 128),
            FilmParams {
                exposure: 0.5,
                ..FilmParams::default()
            },
            PrintSurface::Matte,
        ),
    ]
}

fn phase3_state(
    model: &FilmModel,
    params: &FilmParams,
    surface: crate::film::PrintSurface,
) -> EditState {
    let mut st = state(params);
    st.film.stock = model.negative.clone();
    st.print.paper = model.optical().expect("光学印放模型").paper.clone();
    st.print.surface = surface;
    st
}

#[test]
fn phase3_qa02_linear_output() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(640, 480), 41);
    for (name, model, _, params, surface) in phase3_golden_cases() {
        let st = phase3_state(model, &params, surface);
        let worst = qa02_for_stock(
            gpu,
            &photo,
            &SourceColorSpace::srgb(),
            Size::new(301, 227),
            model,
            &st,
            &params,
        );
        eprintln!(
            "QA-02 Phase 3 {name}（随机码值，{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
            gpu.info.name
        );
        assert!(worst <= MAX_QA02_CODES);
    }
}

#[test]
fn phase3_golden_cpu_reference() {
    let photo = golden_codes();
    for (name, model, size, params, _) in phase3_golden_cases() {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
            CHAIN_TOLERANCE,
        );
    }
}

#[test]
fn phase3_golden_gpu() {
    let gpu = gpu_or_skip!();
    let photo = golden_codes();
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (name, model, size, params, surface) in phase3_golden_cases() {
        let st = phase3_state(model, &params, surface);
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, st, size);
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 生成/更新 Phase 3 金样图：`cargo test -p spektrum-core --lib -- --ignored update_golden_phase3`。
#[test]
#[ignore = "只在有意改变 Phase 3（2383 / 纸面）输出时运行"]
fn update_golden_phase3() {
    let photo = golden_codes();
    for (name, model, size, params, _) in phase3_golden_cases() {
        golden::update(
            name,
            &reference_for_model(&photo, &SourceColorSpace::srgb(), size, model, &params),
        );
    }
}

/// 规格 19.2 的缓存（D-43）：整幅、100% 视口、分块共用一份光晕源统计（每张照片按网格建一次）和一张光晕低频图；
/// 拖光晕（非 0 之间）不重算低频图，拖色温、色调、负片曝光要重算，但都不重建统计。
#[test]
fn halation_stats_and_map_are_shared_and_cached() {
    use crate::film::gpu_halation_map_builds as builds;
    let gpu = gpu_or_skip!();
    let photo = seam_photo();
    let size = SEAM_PHOTO;
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    let with = |halation: f64, temperature: f64| {
        state(&FilmParams {
            halation,
            temperature,
            ..FilmParams::default()
        })
    };
    let full = |scheduler: &mut Scheduler, st: EditState| {
        render(gpu, scheduler, &clock, Phase::Settled, st, size).1
    };
    let start = builds();
    let a = full(&mut scheduler, with(30.0, 0.0));
    assert_eq!(builds(), start + 1, "第一次算光晕图");
    assert_eq!(scheduler.halation_stats_builds(), 1);
    // 拖光晕：低频图命中，只改增益；输出和参考一致。
    let b = full(&mut scheduler, with(60.0, 0.0));
    let c = full(&mut scheduler, with(95.0, 0.0));
    assert_eq!(builds(), start + 1, "拖光晕不该重算光晕图");
    assert_ne!(a, b);
    for (h, image) in [(60.0, &b), (95.0, &c)] {
        let params = FilmParams {
            halation: h,
            ..FilmParams::default()
        };
        let comparison = golden::compare(&reference(&photo, size, &params), image);
        assert!(
            comparison.within(CHAIN_TOLERANCE),
            "光晕 {h}：{comparison:?}"
        );
    }
    // 光晕 0 不算，回到非 0 照样命中。
    full(&mut scheduler, with(0.0, 0.0));
    full(&mut scheduler, with(40.0, 0.0));
    assert_eq!(builds(), start + 1);
    // 100% 视口和分块出图：同一份统计、同一张光晕图。
    let region = RenderRegion {
        origin: [120, 90],
        size: Size::new(200, 160),
    };
    scheduler
        .render_region(
            handles(gpu),
            clock.issue(),
            Phase::Settled,
            &with(40.0, 0.0),
            size,
            region,
            &clock,
        )
        .expect("有照片");
    render_stitched(gpu, &mut scheduler, &clock, &with(70.0, 0.0), size, 200);
    assert_eq!(builds(), start + 1, "100% 视口、分块和整幅共用光晕图");
    // 拖色温：光晕图重算，统计不重建。
    full(&mut scheduler, with(70.0, 25.0));
    assert_eq!(builds(), start + 2, "色温改变 L1，光晕图要重算");
    full(&mut scheduler, with(20.0, 25.0));
    assert_eq!(builds(), start + 2);
    assert_eq!(
        scheduler.halation_stats_builds(),
        1,
        "拖参数、换模式都不重建光晕源统计"
    );
    // 换照片：统计重建。
    scheduler.set_photo(handles(gpu), photo.upload(gpu), &SourceColorSpace::srgb());
    full(&mut scheduler, with(20.0, 25.0));
    assert_eq!(scheduler.halation_stats_builds(), 2);
    // release_caches 释放，下次按需重建，结果不变。
    let before = full(&mut scheduler, with(50.0, -30.0));
    scheduler.release_caches();
    let after = full(&mut scheduler, with(50.0, -30.0));
    assert_eq!(before, after);
    assert_eq!(
        scheduler.halation_stats_builds(),
        3,
        "release_caches 之后重建一次"
    );
}

/// 规格 19.2 精度表“平场不变”的 GPU 部分：均匀照片经渲染调度，光晕 100 对 0 的整幅、分块 8 位输出在链路容差内
/// （只加溢出，大面积均匀区 H = ψ；f32 的 H 比 ψ 略大时乘增益可能跨过 8 位舍入，2026-12-01 实测浅肤色 +2 档
/// 836 571 个像素里 3 个差 1，其余三种 0 个）。
#[test]
fn gpu_flat_fields_are_unchanged_by_halation() {
    let gpu = gpu_or_skip!();
    let size = SEAM_PHOTO;
    let clock = RequestClock::new();
    for (label, code, exposure) in [
        ("截顶白 1.0", [65_535u16; 3], 0.0),
        ("截顶白 +2 档", [65_535u16; 3], 2.0),
        ("浅肤色 +2 档", [52_000, 40_000, 34_000], 2.0),
        ("中灰 +2 档", [30_000; 3], 2.0),
    ] {
        let photo = CodeImage::new(size, vec![code; size.pixels() as usize]);
        let mut scheduler = scheduler_with(gpu, &photo);
        let with = |halation: f64| {
            state(&FilmParams {
                halation,
                exposure,
                grain: 0.0,
                ..FilmParams::default()
            })
        };
        let off = render(gpu, &mut scheduler, &clock, Phase::Settled, with(0.0), size).1;
        let on = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Settled,
            with(100.0),
            size,
        )
        .1;
        let tiled = render_stitched(gpu, &mut scheduler, &clock, &with(100.0), size, 200);
        for (what, image) in [("整幅", &on), ("分块", &tiled)] {
            let cmp = golden::compare(&off, image);
            eprintln!(
                "GPU 平场不变（{label}，{what}，{}）：光晕 100 对 0 最大差 {}，不一致 {} / {}",
                gpu.info.name, cmp.max_abs_diff, cmp.mismatched, cmp.total
            );
            assert!(cmp.within(CHAIN_TOLERANCE), "{label} {what}：{cmp:?}");
        }
    }
}

/// 规格 19.2 的缓存（D-43）：光晕低频图的键里每个改 L1 的参数（负片曝光、色调、画幅）变了都要重算，且输出和参考
/// 一致；光晕、颗粒变了不重算。换一张同尺寸、不同内容的照片后，参数不变也不能沿用旧的光晕图。
#[test]
fn halation_map_follows_every_key_field_and_photo() {
    use crate::film::gpu_halation_map_builds as builds;
    let gpu = gpu_or_skip!();
    let photo = seam_photo();
    let size = SEAM_PHOTO;
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    let start = builds();
    let mut expected = start;
    let base = FilmParams {
        halation: 40.0,
        ..FilmParams::default()
    };
    let steps = [
        ("光晕 40", base, true),
        (
            "曝光 +0.7",
            FilmParams {
                exposure: 0.7,
                ..base
            },
            true,
        ),
        (
            "色调 +30",
            FilmParams {
                exposure: 0.7,
                tint: 30.0,
                ..base
            },
            true,
        ),
        (
            "画幅 6×7",
            FilmParams {
                exposure: 0.7,
                tint: 30.0,
                frame: Frame::F6x7,
                ..base
            },
            true,
        ),
        (
            "光晕 90",
            FilmParams {
                exposure: 0.7,
                tint: 30.0,
                frame: Frame::F6x7,
                halation: 90.0,
                ..base
            },
            false,
        ),
        (
            "颗粒 0",
            FilmParams {
                exposure: 0.7,
                tint: 30.0,
                frame: Frame::F6x7,
                halation: 90.0,
                grain: 0.0,
                ..base
            },
            false,
        ),
    ];
    for (label, params, rebuild) in steps {
        let image = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Settled,
            state(&params),
            size,
        )
        .1;
        expected += usize::from(rebuild);
        assert_eq!(builds(), expected, "{label}：光晕图建的次数不对");
        let cmp = golden::compare(&reference(&photo, size, &params), &image);
        assert!(cmp.within(CHAIN_TOLERANCE), "{label}：{cmp:?}");
    }
    // 同尺寸的另一张照片（左右翻转）。
    let flipped = {
        let mut codes: Vec<[u16; 3]> = photo.codes.iter().map(|c| [c[0], c[1], c[2]]).collect();
        for row in codes.chunks_mut(size.width as usize) {
            row.reverse();
        }
        CodeImage::new(size, codes)
    };
    scheduler.set_photo(handles(gpu), flipped.upload(gpu), &SourceColorSpace::srgb());
    let params = steps[5].1;
    let image = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        state(&params),
        size,
    )
    .1;
    let cmp = golden::compare(&reference(&flipped, size, &params), &image);
    eprintln!(
        "换同尺寸的另一张照片（{}）：对新照片的参考最大差 {}，不一致 {:.4}%",
        gpu.info.name,
        cmp.max_abs_diff,
        cmp.mismatch_fraction() * 100.0
    );
    assert!(cmp.within(CHAIN_TOLERANCE), "{cmp:?}");
    assert_eq!(builds(), expected + 1, "换照片要重算光晕图");
}

/// 降分辨率拖动（D-40 补充一）：渲染尺寸都大于 512 时，拖动中和松手后的光晕网格相同，共用一份统计、一张光晕图
/// （拖光晕不重算）。
#[test]
fn interactive_drag_shares_halation_map() {
    use crate::film::gpu_halation_map_builds as builds;
    let gpu = gpu_or_skip!();
    let size = Size::new(1800, 1200);
    let mut codes = vec![[30_000u16; 3]; size.pixels() as usize];
    for y in 500..560u32 {
        for x in 800..860u32 {
            codes[(y * size.width + x) as usize] = [65_535, 64_000, 60_000];
        }
    }
    let photo = CodeImage::new(size, codes);
    let mut scheduler = scheduler_with(gpu, &photo);
    // 拖动中约 1200 × 800。
    scheduler.set_budget(crate::schedule::RenderBudget::new(960_000, 960_000));
    let clock = RequestClock::new();
    let with = |halation: f64| {
        state(&FilmParams {
            halation,
            ..FilmParams::default()
        })
    };
    let start = builds();
    let settled = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        with(30.0),
        size,
    )
    .1;
    let dragged = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Interactive,
        with(60.0),
        size,
    )
    .1;
    let (settled, dragged) = (
        Size::new(settled.width, settled.height),
        Size::new(dragged.width, dragged.height),
    );
    assert!(dragged.pixels() < settled.pixels(), "拖动中应降分辨率");
    assert_eq!(
        spatial::halation_size(settled),
        spatial::halation_size(dragged)
    );
    assert_eq!(builds() - start, 1, "拖动中和松手后共用光晕图");
    assert_eq!(scheduler.halation_stats_builds(), 1);
}
