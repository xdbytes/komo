//! 胶片流水线的端到端检查：经渲染调度在 GPU 上跑整条链，和三个环节的 f64 参考接起来比（QA-02），
//! 再和金样图比。要求见胶片模型规格第 6.1、6.3 节。

use super::{reference_image, reference_linear, scheduler};
use crate::display_encode::{ChannelOrder, DisplaySpace};
use crate::edit::EditState;
use crate::film::tests::gpu::{code, handles, library, state};
use crate::film::{FilmModel, FilmParams, FilmStage};
use crate::input_transform::tests::{CodeImage, golden_codes, random_codes};
use crate::input_transform::{InputTransform, SourceColorSpace};
use crate::pipeline::Size;
use crate::schedule::{Phase, Progress, RenderRequest, RequestClock, Scheduler};
use crate::testing::golden::{self, Rgb8Image, Tolerance};
use crate::testing::gpu::{self as test_gpu, TestGpu};

/// 8 位输出：每个通道最多差 1 个码值，不一致的采样不超过 0.1%（同显示编码规格第 5 节第 4 级）。
pub(super) const CHAIN_TOLERANCE: Tolerance = Tolerance {
    max_abs_diff: 1,
    max_mismatch_fraction: 1e-3,
};

/// QA-02（第 6.1 节）：胶片流水线的输出（显示编码之前）和 f64 参考的差，按工作空间原色的 10 位码值，
/// 不超过 1。规格第 6.3 节的分配是 0.11，测试按分配查。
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

pub(super) fn first_pair() -> &'static FilmModel {
    crate::film::tests::data::first_pair()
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
    Rgb8Image {
        width: size.width,
        height: size.height,
        pixels: reference_image(
            color_space,
            &photo.codes,
            photo.size,
            size,
            first_pair(),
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

/// 输入转换 → 胶片的输出（`rgba32float`）和 f64 参考的最大差，按第 6.1 节的量法（10 位码值）。
pub(super) fn qa02(
    gpu: &TestGpu,
    photo: &CodeImage,
    color_space: &SourceColorSpace,
    size: Size,
    params: &FilmParams,
) -> f64 {
    let input = InputTransform::new(&gpu.device, color_space);
    let mut film = FilmStage::new(&gpu.device, library());
    let source = photo.upload(gpu);
    let linear = InputTransform::create_output(&gpu.device, size);
    let output = FilmStage::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    input.transform(&gpu.device, &mut encoder, &source, &linear);
    film.apply(handles(gpu), &mut encoder, &state(params), &linear, &output);
    gpu.submit_and_wait(encoder);
    let actual = gpu.read_rgba32f(&output);
    let expected = reference_linear(
        color_space,
        &photo.codes,
        photo.size,
        size,
        first_pair(),
        params,
    );
    actual
        .iter()
        .zip(&expected)
        .flat_map(|(a, e)| (0..3).map(move |k| (code(e[k]) - code(f64::from(a[k]))).abs()))
        .fold(0.0f64, f64::max)
}

/// 拖动参数：第一帧要跑输入转换（两步），后面只跑胶片和显示编码（一步），结果跟着参数变。
#[test]
fn dragging_reuses_input_transform() {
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
    for params in [
        FilmParams {
            exposure: 0.5,
            ..FilmParams::default()
        },
        FilmParams {
            print_exposure: 1.0,
            ..FilmParams::default()
        },
        FilmParams {
            filters: [0.0, 0.0, 40.0],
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
        assert_eq!(steps, 1, "拖参数不重跑输入转换");
        assert_ne!(actual, first, "参数变了，图也要变");
        let comparison = golden::compare(&reference(&photo, display, &params), &actual);
        assert!(
            comparison.within(CHAIN_TOLERANCE),
            "{params:?}：{comparison:?}"
        );
    }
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
            },
        ),
    ]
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
