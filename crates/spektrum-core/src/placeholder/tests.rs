//! 占位流水线的端到端检查：经渲染调度在 GPU 上跑整条链，和三个环节的 f64 参考接起来比，
//! 再和金样图比。要求见曝光规格（`docs/specs/exposure.md`）第 7 节。

use super::{reference_image, scheduler};
use crate::display_encode::{ChannelOrder, DisplaySpace};
use crate::edit::{EditState, Exposure};
use crate::input_transform::SourceColorSpace;
use crate::input_transform::tests::{CodeImage, golden_codes, random_codes};
use crate::pipeline::{Gpu, Size};
use crate::schedule::{Phase, Progress, RenderRequest, RequestClock, Scheduler};
use crate::testing::golden::{self, Rgb8Image, Tolerance};
use crate::testing::gpu::{self as test_gpu, TestGpu};

/// 规格第 7 节：每个通道最多差 1 个码值，不一致的采样不超过 0.1%（同显示编码第 5 节第 4 级）。
const CHAIN_TOLERANCE: Tolerance = Tolerance {
    max_abs_diff: 1,
    max_mismatch_fraction: 1e-3,
};

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

fn handles(gpu: &TestGpu) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

fn state(ev: f64) -> EditState {
    EditState {
        exposure: Exposure { ev },
    }
}

/// 照片交给占位流水线的渲染调度（照片按 sRGB 解释，输出 sRGB）。
fn scheduler_with(gpu: &TestGpu, photo: &CodeImage) -> Scheduler {
    let mut scheduler = scheduler(&gpu.device, DisplaySpace::Srgb, ChannelOrder::Rgba);
    scheduler.set_photo(handles(gpu), photo.upload(gpu), &SourceColorSpace::srgb());
    scheduler
}

/// 一直 step 到做完，返回提交了几步和读回的 8 位 RGB。
fn render(
    gpu: &TestGpu,
    scheduler: &mut Scheduler,
    clock: &RequestClock,
    phase: Phase,
    ev: f64,
    display: Size,
) -> (usize, Rgb8Image) {
    let request = RenderRequest {
        seq: clock.issue(),
        phase,
        state: state(ev),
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
    let image = Rgb8Image {
        width: size.width,
        height: size.height,
        pixels,
    };
    (steps, image)
}

fn reference(photo: &CodeImage, size: Size, ev: f64) -> Rgb8Image {
    Rgb8Image {
        width: size.width,
        height: size.height,
        pixels: reference_image(
            &SourceColorSpace::srgb(),
            &photo.codes,
            photo.size,
            size,
            &state(ev),
            DisplaySpace::Srgb,
        ),
    }
}

/// 整条链和 f64 参考比：1:1、只缩一点、缩很多，曝光各不相同。
#[test]
fn matches_reference_chain() {
    let gpu = gpu_or_skip!();
    let photo = random_codes(Size::new(1027, 1021), 11);
    let mut scheduler = scheduler_with(gpu, &photo);
    let clock = RequestClock::new();
    for (size, ev) in [
        (photo.size, 0.0),
        (Size::new(400, 333), 1.3),
        (Size::new(97, 61), -2.0),
    ] {
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, ev, size);
        let comparison = golden::compare(&reference(&photo, size, ev), &actual);
        eprintln!(
            "占位流水线 {}×{} ev {ev}：最大差 {}，不一致 {} / {}（{:.4}%），允许差 {}、{:.1}%",
            size.width,
            size.height,
            comparison.max_abs_diff,
            comparison.mismatched,
            comparison.total,
            comparison.mismatch_fraction() * 100.0,
            CHAIN_TOLERANCE.max_abs_diff,
            CHAIN_TOLERANCE.max_mismatch_fraction * 100.0,
        );
        assert!(comparison.within(CHAIN_TOLERANCE), "{size:?} ev {ev}");
    }
}

/// 拖动曝光：第一帧要跑输入转换（两步），后面只跑曝光和显示编码（一步），结果跟着曝光变。
#[test]
fn dragging_exposure_reuses_input_transform() {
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
        0.0,
        display,
    );
    assert_eq!(steps, 2);
    for ev in [0.5, 1.0, -3.0] {
        let (steps, actual) = render(gpu, &mut scheduler, &clock, Phase::Interactive, ev, display);
        assert_eq!(steps, 1, "拖动曝光不重跑输入转换");
        assert_ne!(actual, first, "曝光变了，图也要变");
        let comparison = golden::compare(&reference(&photo, display, ev), &actual);
        assert!(
            comparison.within(CHAIN_TOLERANCE),
            "ev {ev}：{comparison:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 金样图
// ---------------------------------------------------------------------------

/// 规格第 7 节的两张金样图：名字、渲染尺寸、曝光。输入是输入转换金样图用的合成 16 位图。
const GOLDEN_CASES: [(&str, Size, f64); 2] = [
    ("placeholder_256x128", Size::new(256, 128), -1.0),
    ("placeholder_151x75", Size::new(151, 75), 0.5),
];

#[test]
fn golden_cpu_reference() {
    let photo = golden_codes();
    for (name, size, ev) in GOLDEN_CASES {
        golden::assert_matches(
            name,
            "CPU 参考",
            &reference(&photo, size, ev),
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
    for (name, size, ev) in GOLDEN_CASES {
        let (_, actual) = render(gpu, &mut scheduler, &clock, Phase::Settled, ev, size);
        golden::assert_matches(name, "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    let photo = golden_codes();
    for (name, size, ev) in GOLDEN_CASES {
        golden::update(name, &reference(&photo, size, ev));
    }
}
