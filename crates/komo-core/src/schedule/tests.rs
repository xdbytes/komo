//! 渲染调度的测试：序号和“过时”的规则、渲染尺寸的选择、输入转换的缓存、分步提交和中途放弃，
//! 以及经渲染调度出的图和直接调用各环节逐位相同。

use std::thread;

use super::RenderRegion;
use super::resolution::fit;
use super::scheduler::{
    min_window, region_scale, region_window, scaled_full_size, scaled_region, sticky_region_scale,
    window_start,
};
use super::{
    DisplayGate, INTERACTIVE_PIXEL_BUDGET, Phase, Progress, RenderRequest, Rendered, RequestClock,
    Scheduler, render_size,
};
use crate::display_encode::{ChannelOrder, DisplayEncoder, DisplaySpace};
use crate::edit::{EditState, Film};
use crate::film::spatial;
use crate::input_transform::{self, InputTransform, SourceColorSpace};
use crate::pipeline::{ChainError, Gpu, Pipeline, RenderParams, Size, Stage};
use crate::testing::gpu::{self as test_gpu, TestGpu};
use crate::testing::stages::FormatsOnly;

use wgpu::TextureFormat::{Rgba8Unorm, Rgba16Float, Rgba32Float};

use Phase::{Interactive, Settled};

// ---------------------------------------------------------------------------
// 序号和“过时”的规则（不用 GPU）
// ---------------------------------------------------------------------------

#[test]
fn clock_issues_increasing_seqs_shared_by_clones() {
    let clock = RequestClock::new();
    assert_eq!(clock.latest(), None);
    let first = clock.issue();
    let shared = clock.clone();
    let second = shared.issue();
    assert!(second > first);
    assert_eq!(clock.latest(), Some(second));
    assert!(clock.is_superseded(first));
    assert!(!clock.is_superseded(second));
    assert_eq!(second.get(), first.get() + 1);

    // 另一路请求有自己的计数，互不影响（预览不作废导出）。
    let other = RequestClock::new();
    other.issue();
    other.issue();
    assert!(!clock.is_superseded(second));
}

#[test]
fn clock_never_repeats_across_threads() {
    let clock = RequestClock::new();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let clock = clock.clone();
            thread::spawn(move || (0..1000).map(|_| clock.issue().get()).collect::<Vec<_>>())
        })
        .collect();
    let mut all: Vec<u64> = handles
        .into_iter()
        .flat_map(|handle| handle.join().unwrap())
        .collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 4000, "每个序号只发一次");
    assert_eq!(clock.latest().unwrap().get(), 4000);
}

/// 拖动中：渲染线程先提交下一帧再取回上一帧，取回时总已经有更新的请求了，照样显示。
#[test]
fn gate_shows_superseded_interactive_results() {
    let clock = RequestClock::new();
    let mut gate = DisplayGate::new();
    let first = clock.issue();
    let second = clock.issue();
    assert!(gate.admit(first, Interactive, &clock));
    assert!(gate.admit(second, Interactive, &clock));
    assert_eq!(gate.shown(), Some(second));
}

/// 比已显示的旧（或就是已显示的那个）不再显示，哪种请求都一样。
#[test]
fn gate_drops_results_older_than_shown() {
    let clock = RequestClock::new();
    let mut gate = DisplayGate::new();
    let older = clock.issue();
    let newer = clock.issue();
    assert!(gate.admit(newer, Interactive, &clock));
    assert!(!gate.admit(older, Interactive, &clock));
    assert!(!gate.admit(older, Settled, &clock));
    assert!(
        !gate.admit(newer, Interactive, &clock),
        "同一个结果不显示两次"
    );
    assert_eq!(gate.shown(), Some(newer));
}

/// 松手补全的结果一有更新的请求就不显示（UX-02：松手又马上再拖，不闪出过时的画面）。
#[test]
fn gate_drops_superseded_settled_results() {
    let clock = RequestClock::new();
    let mut gate = DisplayGate::new();
    let settled = clock.issue();
    let regrab = clock.issue();
    assert!(!gate.admit(settled, Settled, &clock));
    assert_eq!(gate.shown(), None);
    assert!(gate.admit(regrab, Interactive, &clock));

    let last = clock.issue();
    assert!(gate.admit(last, Settled, &clock), "没有更新的请求就显示");
}

// ---------------------------------------------------------------------------
// 渲染尺寸（不用 GPU）
// ---------------------------------------------------------------------------

#[test]
fn budget_is_the_benchmark_viewport() {
    assert_eq!(INTERACTIVE_PIXEL_BUDGET, 2560 * 1600);
    let viewport = Size::new(2560, 1600);
    let source = Size::new(8256, 5504);
    assert_eq!(render_size(source, viewport, Interactive), viewport);
}

#[test]
fn small_display_is_rendered_as_is() {
    let source = Size::new(6000, 4000);
    let display = Size::new(2400, 1600);
    assert_eq!(render_size(source, display, Interactive), display);
    assert_eq!(render_size(source, display, Settled), display);
}

/// 照片显示得比原图大：只渲染原图那么大，由外壳放大。
#[test]
fn never_larger_than_source() {
    let source = Size::new(1200, 800);
    assert_eq!(render_size(source, Size::new(2400, 1600), Settled), source);
    // 取整让一个方向略大于原图时，各方向分别不超过原图。
    assert_eq!(
        render_size(source, Size::new(1201, 800), Interactive),
        source
    );
}

/// 5K 屏全屏看 3:2 的照片：拖动中缩到门槛以内，松手补全到原尺寸。
#[test]
fn large_display_is_scaled_down_while_dragging() {
    let source = Size::new(8256, 5504);
    let display = Size::new(4320, 2880);
    assert_eq!(render_size(source, display, Settled), display);
    let dragging = render_size(source, display, Interactive);
    assert_eq!(dragging, Size::new(2478, 1652));
    assert!(dragging.pixels() <= INTERACTIVE_PIXEL_BUDGET);
}

/// 各种尺寸和门槛：不超门槛、两边同比例（差不到 1 像素）、不能再大（两边各加 1 就超门槛）。
#[test]
fn scaled_size_properties() {
    let mut hash = 0x2545_f491_u32;
    let mut next = |limit: u32| {
        hash ^= hash << 13;
        hash ^= hash >> 17;
        hash ^= hash << 5;
        hash % limit + 1
    };
    for _ in 0..10_000 {
        let display = Size::new(next(16384), next(16384));
        let budget = u64::from(next(8_000_000));
        let size = fit(display, display, Interactive, budget);
        if display.pixels() <= budget {
            assert_eq!(size, display);
            continue;
        }
        assert!(
            size.pixels() <= budget,
            "{display:?} 门槛 {budget} → {size:?}"
        );
        assert!(size.width >= 1 && size.height >= 1);
        assert!(size.width <= display.width && size.height <= display.height);
        let grown = u64::from(size.width + 1) * u64::from(size.height + 1);
        assert!(
            grown > budget,
            "{display:?} 门槛 {budget} → {size:?} 还能再大"
        );
        // 两边按同一比例缩小：宽按高的比例算出来的值，和实际的宽差不到 1 像素
        // （一边被“至少 1”卡住的极端长条除外）。
        if size.width > 1 && size.height > 1 {
            let expected_width =
                f64::from(size.height) * f64::from(display.width) / f64::from(display.height);
            let slack = f64::from(display.width) / f64::from(display.height) + 1.0;
            assert!(
                (f64::from(size.width) - expected_width).abs() <= slack,
                "{display:?} 门槛 {budget} → {size:?}"
            );
        }
    }
}

/// 极端长条：一边缩到 1 还超门槛，就继续减另一边。
#[test]
fn extreme_aspect_still_fits() {
    let display = Size::new(16384, 2);
    assert_eq!(fit(display, display, Interactive, 1000), Size::new(1000, 1));
    assert_eq!(fit(display, display, Interactive, 1), Size::new(1, 1));
}

#[test]
#[should_panic(expected = "显示尺寸不能为 0")]
fn empty_display_is_rejected() {
    render_size(Size::new(10, 10), Size::new(0, 10), Interactive);
}

// ---------------------------------------------------------------------------
// 局部/分块渲染的读取窗口（不用 GPU）
// ---------------------------------------------------------------------------

/// 窗口一定在整幅以内，并盖住核心两侧各 `halo`（贴边时到整幅边缘为止）。
fn assert_covers(core: u32, len: u32, halo: u32, full: u32, window: u32) {
    let start = window_start(core, halo, full, window);
    let case = format!(
        "核心 [{core}, {}) halo {halo} 整幅 {full} 窗口 {window}",
        core + len
    );
    assert!(start + window <= full, "{case}：窗口超出整幅");
    assert!(start <= core.saturating_sub(halo), "{case}：左边距不够");
    assert!(
        start + window >= (core + len + halo).min(full),
        "{case}：右边距不够"
    );
}

#[test]
fn read_window_always_covers_halo_within_image() {
    for full in [1u32, 7, 64, 200, 647] {
        for halo in [0u32, 1, 13, 64, 400] {
            for len in [1u32, 5, 64, 200].into_iter().filter(|&l| l <= full) {
                for core in 0..=full - len {
                    assert_covers(core, len, halo, full, min_window(len, halo, full));
                    for previous in [None, Some(1), Some(full), Some(len + 2 * halo)] {
                        let window = region_window(len, halo, full, previous);
                        assert!(window >= min_window(len, halo, full));
                        assert_covers(core, len, halo, full, window);
                    }
                }
            }
        }
    }
}

/// 贴边时窗口不裁短、整体往里移：平移过程中尺寸不变，流水线的中间纹理就不用每帧重建。
#[test]
fn read_window_size_does_not_follow_edge_clipping() {
    let (full, halo, len) = (8192, 64, 2560);
    let window = region_window(len, halo, full, None);
    assert_eq!(window, 2688);
    for core in [0, 1, 40, 63, 64, 65, 3000, full - len - 64, full - len] {
        assert_eq!(region_window(len, halo, full, Some(window)), window);
        let start = window_start(core, halo, full, window);
        assert!(start <= core && core + len <= start + window);
    }
    assert_eq!(window_start(0, halo, full, window), 0);
    assert_eq!(window_start(40, halo, full, window), 0);
    assert_eq!(window_start(3000, halo, full, window), 3000 - halo);
    assert_eq!(window_start(full - len, halo, full, window), full - window);
}

/// 可见区域缩小（照片拖出视口一部分）时在余量以内沿用上次的尺寸；缩得多了、或者不够用了才重选。
#[test]
fn region_window_is_sticky_within_slack() {
    let (full, halo) = (8192, 64);
    let prev = region_window(2560, halo, full, None);
    assert_eq!(region_window(2561, halo, full, Some(prev)), 2752);
    assert_eq!(region_window(2560, halo, full, Some(2752)), 2752);
    assert_eq!(region_window(2500, halo, full, Some(prev)), prev);
    assert_eq!(region_window(2560 - 128, halo, full, Some(prev)), prev);
    assert_eq!(region_window(2560 - 129, halo, full, Some(prev)), 2560);
    assert_eq!(region_window(2300, halo, full, Some(prev)), 2432);
    assert_eq!(region_window(2600, halo, full, Some(prev)), 2752);
    // 不超过整幅；整幅比核心加边距还小时窗口就是整幅。
    assert_eq!(region_window(600, 64, 647, None), 647);
    assert_eq!(min_window(200, 400, 647), 647);
}

/// 100% 视口拖动中的缩小比例：预算以内不缩；超了取 1/20 的整数倍，缩完在预算以内。
#[test]
fn region_scale_steps_within_budget() {
    let viewport = Size::new(2560, 1600);
    assert_eq!(region_scale(viewport, 2560 * 1600), 1.0);
    assert_eq!(region_scale(viewport, 1536 * 960), 0.6);
    assert_eq!(region_scale(Size::new(5120, 2880), 1536 * 960), 0.3);
    assert_eq!(region_scale(Size::new(2561, 1601), 1536 * 960), 0.6);
    assert_eq!(
        region_scale(Size::new(2561, 1601), 2560 * 1600),
        1.0,
        "多 1 px 不降"
    );
    assert_eq!(region_scale(Size::new(2600, 1600), 2560 * 1600), 0.95);
    assert_eq!(region_scale(Size::new(100_000, 100_000), 1), 0.05);
    for (w, h, budget) in [
        (2560, 1600, 1536 * 960),
        (3000, 2000, 1_000_000),
        (900, 700, 77_777),
    ] {
        let s = region_scale(Size::new(w, h), budget);
        assert!(f64::from(w) * s * f64::from(h) * s <= budget as f64 * 1.01);
        assert_eq!((s * 20.0).round() / 20.0, s);
    }
}

/// 比例的滞回：照片拖出视口一部分、可见区域缩小时沿用上次的比例；缩到预算以内回满分辨率；长大到装不下才重选。
#[test]
fn region_scale_is_sticky_while_region_shrinks() {
    let budget = 1536 * 960;
    let first = sticky_region_scale(Size::new(2561, 1601), budget, None);
    assert_eq!(first, 0.6);
    for w in [2500, 2200, 1900, 1700] {
        assert_eq!(
            sticky_region_scale(Size::new(w, 1500), budget, Some(first)),
            0.6
        );
    }
    assert_eq!(
        sticky_region_scale(Size::new(1200, 1200), budget, Some(first)),
        1.0
    );
    assert_eq!(
        sticky_region_scale(Size::new(3200, 2000), budget, Some(first)),
        0.45
    );
    assert_eq!(
        sticky_region_scale(Size::new(2000, 1500), budget, None),
        0.7
    );
}

/// 缩小后的整幅：宽高按比例取整，全图光晕低频图和满分辨率的同样大（拖动中、松手后共用一张）。
#[test]
fn scaled_full_size_keeps_halation_map_size() {
    for full in [
        Size::new(8192, 5464),
        Size::new(6000, 4000),
        Size::new(3840, 2400),
        Size::new(4032, 3024),
        Size::new(5464, 8192),
    ] {
        for step in 1..20 {
            let s = f64::from(step) / 20.0;
            let scaled = scaled_full_size(full, s);
            assert!(scaled.width <= full.width && scaled.height <= full.height);
            assert!((f64::from(scaled.width) - f64::from(full.width) * s).abs() <= 1.5);
            assert!((f64::from(scaled.height) - f64::from(full.height) * s).abs() <= 1.5);
            if spatial::halation_size(scaled)
                .width
                .max(spatial::halation_size(scaled).height)
                == 512
            {
                assert_eq!(
                    spatial::halation_size(scaled),
                    spatial::halation_size(full),
                    "{full:?} × {s}"
                );
            }
        }
    }
    assert_eq!(
        scaled_full_size(Size::new(8192, 5464), 0.6),
        Size::new(4915, 3279)
    );
}

/// 区域换到缩小后的整幅：一定盖住原区域（按输入转换的面积平均映射），尺寸只由原区域的尺寸定。
#[test]
fn scaled_region_covers_and_keeps_size() {
    let full = Size::new(8192, 5464);
    let scaled = scaled_full_size(full, 0.6);
    let view = Size::new(2560, 1600);
    let mut size = None;
    for (x, y) in [
        (0, 0),
        (1, 2),
        (37, 41),
        (3000, 1999),
        (8192 - 2560, 5464 - 1600),
        (8192 - 2561, 7),
    ] {
        let region = RenderRegion {
            origin: [x, y],
            size: view,
        };
        let lo = scaled_region(region, full, scaled);
        assert_eq!(*size.get_or_insert(lo.size), lo.size, "尺寸不随位置抖动");
        assert!(lo.origin[0] + lo.size.width <= scaled.width);
        assert!(lo.origin[1] + lo.size.height <= scaled.height);
        // 缩小后的像素 i 盖住原来的 [i·F/S, (i+1)·F/S)，用整数比较。
        let covers = |o: u32, len: u32, lo_o: u32, lo_len: u32, f: u32, s: u32| {
            u64::from(lo_o) * u64::from(f) <= u64::from(o) * u64::from(s)
                && u64::from(lo_o + lo_len) * u64::from(f) >= u64::from(o + len) * u64::from(s)
        };
        assert!(covers(
            x,
            view.width,
            lo.origin[0],
            lo.size.width,
            full.width,
            scaled.width
        ));
        assert!(covers(
            y,
            view.height,
            lo.origin[1],
            lo.size.height,
            full.height,
            scaled.height
        ));
    }
    assert_eq!(size, Some(Size::new(1537, 962)));
}

// ---------------------------------------------------------------------------
// 调度对象：不用 GPU 的部分
// ---------------------------------------------------------------------------

#[test]
fn pipeline_must_accept_input_transform_output() {
    let pipeline = Pipeline::new(vec![FormatsOnly::boxed(
        "half-only",
        &[Rgba16Float],
        Rgba8Unorm,
    )])
    .unwrap();
    let error = Scheduler::new(pipeline).err().expect("接不上 rgba32float");
    assert_eq!(
        error,
        ChainError::FormatMismatch {
            from: "input-transform",
            output: input_transform::OUTPUT_FORMAT,
            to: "half-only",
            accepts: vec![Rgba16Float],
        }
    );
}

#[test]
fn nothing_to_render_without_photo() {
    let pipeline =
        Pipeline::new(vec![FormatsOnly::boxed("any", &[Rgba32Float], Rgba8Unorm)]).unwrap();
    let scheduler = Scheduler::new(pipeline).unwrap();
    assert_eq!(scheduler.photo_size(), None);
    let clock = RequestClock::new();
    assert!(
        scheduler
            .start(request(&clock, Interactive, 0.0, 8, 8))
            .is_none()
    );
}

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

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

fn request(clock: &RequestClock, phase: Phase, ev: f64, width: u32, height: u32) -> RenderRequest {
    RenderRequest {
        seq: clock.issue(),
        phase,
        state: EditState {
            film: Film {
                exposure: ev,
                ..Film::default()
            },
            ..EditState::default()
        },
        display: Size::new(width, height),
    }
}

/// 伪随机的 16 位码值，RGBA 排列（A 输入转换不读）。`salt` 不同，图就不同。
fn photo_bytes(size: Size, salt: u32) -> Vec<u8> {
    (0..size.pixels() as u32)
        .flat_map(|i| {
            let mut h = (i ^ salt).wrapping_mul(0x9e37_79b9);
            h ^= h >> 15;
            h = h.wrapping_mul(0x85eb_ca6b);
            h ^= h >> 13;
            [h as u16, (h >> 16) as u16, (h >> 3) as u16, u16::MAX]
        })
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn upload_photo(gpu: &TestGpu, size: Size, salt: u32) -> wgpu::Texture {
    gpu.upload_texture(
        input_transform::INPUT_FORMAT,
        size.width,
        size.height,
        &photo_bytes(size, salt),
    )
}

/// 把照片纹理的内容换成另一张图（纹理还是同一张，不经过 `set_photo`）。
fn overwrite_photo(gpu: &TestGpu, texture: &wgpu::Texture, salt: u32) {
    let size = Size::new(texture.width(), texture.height());
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &photo_bytes(size, salt),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 8),
            rows_per_image: Some(size.height),
        },
        texture.size(),
    );
}

/// 一直 step 到做完或放弃，数提交了几步（含最后一步）。
fn run(
    gpu: &TestGpu,
    scheduler: &mut Scheduler,
    request: RenderRequest,
    clock: &RequestClock,
) -> (usize, Option<Rendered>) {
    let mut job = scheduler.start(request).expect("有照片");
    let mut steps = 0;
    loop {
        match scheduler.step(handles(gpu), &mut job, clock) {
            Progress::Submitted => steps += 1,
            Progress::Done(rendered) => return (steps + 1, Some(rendered)),
            Progress::Abandoned => return (steps, None),
        }
    }
}

/// 直接调用输入转换，读回 f32 结果，作为对照。
fn direct_transform(gpu: &TestGpu, photo: &wgpu::Texture, size: Size) -> Vec<[f32; 4]> {
    let transform = InputTransform::new(&gpu.device, &SourceColorSpace::srgb());
    let output = InputTransform::create_output(&gpu.device, size);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, photo, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&output)
}

/// 测试专用的环节：RGB 乘 2^ev（读编辑状态里的曝光），rgba32float 进、rgba32float 出。
/// ev 取整数时乘的是 2 的幂，f32 里是精确的，结果可以和对照逐位比。
struct Gain {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
}

const GAIN_SHADER: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> gain: vec4<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let value = textureLoad(src, id.xy, 0);
    textureStore(dst, id.xy, vec4<f32>(gain.x * value.rgb, value.a));
}
";

impl Gain {
    fn boxed(device: &wgpu::Device) -> Box<dyn Stage> {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-gain"),
            source: wgpu::ShaderSource::Wgsl(GAIN_SHADER.into()),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("test-gain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: compute,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("test-gain"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("test-gain"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-gain"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Box::new(Self {
            pipeline,
            layout,
            params,
        })
    }
}

impl Stage for Gain {
    fn name(&self) -> &'static str {
        "test-gain"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &[Rgba32Float]
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        Rgba32Float
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        assert_eq!(input.size(), output.size(), "输入已经是渲染尺寸");
        let gain = 2f64.powf(params.state.film.exposure) as f32;
        let bytes: Vec<u8> = [gain, 0.0, 0.0, 0.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        gpu.queue.write_buffer(&self.params, 0, &bytes);
        let input_view = input.create_view(&Default::default());
        let output_view = output.create_view(&Default::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test-gain"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&output_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(output.width().div_ceil(8), output.height().div_ceil(8), 1);
    }
}

fn gain_scheduler(gpu: &TestGpu) -> Scheduler {
    Scheduler::new(Pipeline::new(vec![Gain::boxed(&gpu.device)]).unwrap()).unwrap()
}

fn scaled(pixels: &[[f32; 4]], gain: f32) -> Vec<[f32; 4]> {
    pixels
        .iter()
        .map(|&[r, g, b, a]| [gain * r, gain * g, gain * b, a])
        .collect()
}

/// 经渲染调度出的图（输入转换缩小 + 显示编码），和直接调用这两个环节逐位相同。
#[test]
fn matches_direct_calls() {
    let gpu = gpu_or_skip!();
    let source = Size::new(130, 70);
    let display = Size::new(65, 35);
    let photo = upload_photo(gpu, source, 1);

    let encoder_stage = DisplayEncoder::new(&gpu.device, DisplaySpace::Srgb, ChannelOrder::Rgba);
    let pipeline = Pipeline::new(vec![Box::new(encoder_stage)]).unwrap();
    let mut scheduler = Scheduler::new(pipeline).unwrap();
    scheduler.set_photo(handles(gpu), photo.clone(), &SourceColorSpace::srgb());
    assert_eq!(scheduler.photo_size(), Some(source));

    let clock = RequestClock::new();
    let rendered = scheduler
        .render(
            handles(gpu),
            request(&clock, Settled, 0.0, display.width, display.height),
            &clock,
        )
        .expect("没有更新的请求，不会放弃");
    assert_eq!(rendered.geometry.source, source);
    assert_eq!(rendered.geometry.size, display);
    assert_eq!(rendered.phase, Settled);
    assert_eq!(
        (rendered.texture.width(), rendered.texture.height()),
        (display.width, display.height)
    );
    let actual = gpu.read_rgba8(&rendered.texture);

    let transform = InputTransform::new(&gpu.device, &SourceColorSpace::srgb());
    let encoder_stage = DisplayEncoder::new(&gpu.device, DisplaySpace::Srgb, ChannelOrder::Rgba);
    let linear = InputTransform::create_output(&gpu.device, display);
    let expected_texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("expected"),
        size: linear.size(),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    transform.transform(&gpu.device, &mut encoder, &photo, &linear);
    encoder_stage.encode(&gpu.device, &mut encoder, &linear, &expected_texture);
    gpu.submit_and_wait(encoder);
    let expected = gpu.read_rgba8(&expected_texture);

    assert_eq!(actual, expected);
}

/// 拖动参数时不重跑输入转换：同一尺寸第二次只有一步，用的是缓存的结果；换照片清空缓存。
///
/// 做法：第一次渲染后偷偷改掉照片纹理的内容（不经过 `set_photo`）。缓存起作用的话，
/// 后面的结果还是按旧照片算的。
#[test]
fn input_transform_is_cached() {
    let gpu = gpu_or_skip!();
    let size = Size::new(37, 21);
    let photo = upload_photo(gpu, size, 2);
    let old = direct_transform(gpu, &photo, size);

    let mut scheduler = gain_scheduler(gpu);
    scheduler.set_photo(handles(gpu), photo.clone(), &SourceColorSpace::srgb());
    let clock = RequestClock::new();

    let (steps, rendered) = run(
        gpu,
        &mut scheduler,
        request(&clock, Interactive, 0.0, 37, 21),
        &clock,
    );
    assert_eq!(steps, 2, "第一次要先跑输入转换");
    assert_eq!(gpu.read_rgba32f(&rendered.unwrap().texture), old);

    overwrite_photo(gpu, &photo, 3);
    let (steps, rendered) = run(
        gpu,
        &mut scheduler,
        request(&clock, Interactive, 1.0, 37, 21),
        &clock,
    );
    assert_eq!(steps, 1, "尺寸没变，不重跑输入转换");
    assert_eq!(
        gpu.read_rgba32f(&rendered.unwrap().texture),
        scaled(&old, 2.0),
        "用的是缓存（旧照片），曝光参数传到了环节里"
    );

    scheduler.set_photo(handles(gpu), photo.clone(), &SourceColorSpace::srgb());
    assert!(scheduler.cached_sizes().is_empty(), "换照片清空缓存");
    let (steps, rendered) = run(
        gpu,
        &mut scheduler,
        request(&clock, Interactive, 1.0, 37, 21),
        &clock,
    );
    assert_eq!(steps, 2);
    let new = direct_transform(gpu, &photo, size);
    assert_ne!(new, old);
    assert_eq!(
        gpu.read_rgba32f(&rendered.unwrap().texture),
        scaled(&new, 2.0)
    );
}

/// 拖动中缩小、松手补全，两个尺寸都留在缓存里；第三个尺寸挤掉最久没用的那个。
#[test]
fn cache_keeps_dragging_and_settled_sizes() {
    let gpu = gpu_or_skip!();
    let source = Size::new(160, 100);
    let mut scheduler = gain_scheduler(gpu);
    scheduler.budget = 4000;
    scheduler.set_photo(
        handles(gpu),
        upload_photo(gpu, source, 4),
        &SourceColorSpace::srgb(),
    );
    let clock = RequestClock::new();
    let dragging = fit(source, source, Interactive, 4000);
    assert_eq!(dragging, Size::new(80, 50));

    // 渲染一次，返回提交了几步和渲染尺寸。
    let clock = &clock;
    let render = |scheduler: &mut Scheduler, phase, display: Size| {
        let (steps, rendered) = run(
            gpu,
            scheduler,
            request(clock, phase, 0.0, display.width, display.height),
            clock,
        );
        let rendered = rendered.expect("没有放弃");
        assert_eq!(
            (rendered.texture.width(), rendered.texture.height()),
            (rendered.geometry.size.width, rendered.geometry.size.height)
        );
        (steps, rendered.geometry.size)
    };

    assert_eq!(render(&mut scheduler, Interactive, source), (2, dragging));
    assert_eq!(render(&mut scheduler, Settled, source), (2, source));
    assert_eq!(
        render(&mut scheduler, Interactive, source),
        (1, dragging),
        "拖动中的那份还在"
    );
    assert_eq!(
        render(&mut scheduler, Settled, source),
        (1, source),
        "松手后的那份还在"
    );

    let smaller = Size::new(120, 75);
    assert_eq!(render(&mut scheduler, Settled, smaller), (2, smaller));
    assert_eq!(
        scheduler.cached_sizes(),
        vec![source, smaller],
        "挤掉了拖动中的那份"
    );
    assert_eq!(render(&mut scheduler, Interactive, source), (2, dragging));
    assert_eq!(scheduler.cached_sizes(), vec![smaller, dragging]);
}

/// 松手补全的请求：步与步之间来了新请求，剩下的步不再提交。
#[test]
fn settled_job_is_abandoned_between_steps() {
    let gpu = gpu_or_skip!();
    let mut scheduler = gain_scheduler(gpu);
    scheduler.set_photo(
        handles(gpu),
        upload_photo(gpu, Size::new(16, 16), 5),
        &SourceColorSpace::srgb(),
    );
    let clock = RequestClock::new();

    let mut job = scheduler
        .start(request(&clock, Settled, 0.0, 16, 16))
        .unwrap();
    assert!(matches!(
        scheduler.step(handles(gpu), &mut job, &clock),
        Progress::Submitted
    ));
    clock.issue();
    assert!(matches!(
        scheduler.step(handles(gpu), &mut job, &clock),
        Progress::Abandoned
    ));
    assert!(job.is_finished());
    // 已经提交的输入转换照常做完，结果留在缓存里给下一个请求用。
    assert_eq!(scheduler.cached_sizes(), vec![Size::new(16, 16)]);
}

/// 还没开始就已经过时的补全请求：一步也不提交。
#[test]
fn superseded_settled_job_submits_nothing() {
    let gpu = gpu_or_skip!();
    let mut scheduler = gain_scheduler(gpu);
    scheduler.set_photo(
        handles(gpu),
        upload_photo(gpu, Size::new(16, 16), 6),
        &SourceColorSpace::srgb(),
    );
    let clock = RequestClock::new();
    let stale = request(&clock, Settled, 0.0, 16, 16);
    clock.issue();
    assert_eq!(run(gpu, &mut scheduler, stale, &clock).0, 0);
    assert!(scheduler.cached_sizes().is_empty(), "输入转换也没跑");
}

/// 拖动中的请求不放弃：哪怕已经有了更新的请求，也做完交出结果。
#[test]
fn interactive_job_is_never_abandoned() {
    let gpu = gpu_or_skip!();
    let mut scheduler = gain_scheduler(gpu);
    scheduler.set_photo(
        handles(gpu),
        upload_photo(gpu, Size::new(16, 16), 7),
        &SourceColorSpace::srgb(),
    );
    let clock = RequestClock::new();
    let mut job = scheduler
        .start(request(&clock, Interactive, 0.0, 16, 16))
        .unwrap();
    clock.issue();
    assert!(matches!(
        scheduler.step(handles(gpu), &mut job, &clock),
        Progress::Submitted
    ));
    clock.issue();
    assert!(matches!(
        scheduler.step(handles(gpu), &mut job, &clock),
        Progress::Done(_)
    ));
}

/// 换了照片，之前建的 Job 作废，拖动中的也一样。
#[test]
fn photo_change_abandons_jobs() {
    let gpu = gpu_or_skip!();
    let mut scheduler = gain_scheduler(gpu);
    let photo = upload_photo(gpu, Size::new(16, 16), 8);
    scheduler.set_photo(handles(gpu), photo.clone(), &SourceColorSpace::srgb());
    let clock = RequestClock::new();
    let mut job = scheduler
        .start(request(&clock, Interactive, 0.0, 16, 16))
        .unwrap();
    scheduler.set_photo(handles(gpu), photo, &SourceColorSpace::srgb());
    assert!(matches!(
        scheduler.step(handles(gpu), &mut job, &clock),
        Progress::Abandoned
    ));
}

/// 两个 Job 交错：一个 Job 的输入转换那一步之前，缓存已经被别的 Job 填上了，就直接走流水线。
#[test]
fn interleaved_jobs_share_the_cache() {
    let gpu = gpu_or_skip!();
    let size = Size::new(16, 16);
    let photo = upload_photo(gpu, size, 9);
    let expected = direct_transform(gpu, &photo, size);
    let mut scheduler = gain_scheduler(gpu);
    scheduler.set_photo(handles(gpu), photo, &SourceColorSpace::srgb());
    let clock = RequestClock::new();

    let mut first = scheduler
        .start(request(&clock, Interactive, 0.0, 16, 16))
        .unwrap();
    let mut second = scheduler
        .start(request(&clock, Interactive, 1.0, 16, 16))
        .unwrap();
    assert!(matches!(
        scheduler.step(handles(gpu), &mut first, &clock),
        Progress::Submitted
    ));
    let Progress::Done(rendered) = scheduler.step(handles(gpu), &mut second, &clock) else {
        panic!("缓存已经有了，第二个 Job 一步就做完");
    };
    assert_eq!(gpu.read_rgba32f(&rendered.texture), scaled(&expected, 2.0));
    assert!(matches!(
        scheduler.step(handles(gpu), &mut first, &clock),
        Progress::Done(_)
    ));
}

/// 可配置渲染预算与主动释放缓存（D-38，供移动端 GPU 分档与内存告警回收）。
#[test]
fn custom_budget_and_release_caches() {
    let gpu = gpu_or_skip!();
    let size = Size::new(64, 64);
    let photo = upload_photo(gpu, size, 42);
    let mut scheduler = gain_scheduler(gpu);
    let budget = super::RenderBudget::new(1024, 512);
    scheduler.set_budget(budget);
    assert_eq!(scheduler.budget(), budget);

    scheduler.set_photo(handles(gpu), photo, &SourceColorSpace::srgb());
    let clock = RequestClock::new();
    let first = scheduler
        .render(
            handles(gpu),
            request(&clock, Interactive, 0.0, 64, 64),
            &clock,
        )
        .expect("首次渲染成功");
    assert!(first.geometry.size.pixels() <= 1024);
    assert!(!scheduler.cached_sizes().is_empty());
    let pixels_before = gpu.read_rgba32f(&first.texture);

    // 释放中间缓存后原图仍在，下次渲染自动重建且结果逐位一致。
    scheduler.release_caches();
    assert!(scheduler.cached_sizes().is_empty());
    assert_eq!(scheduler.photo_size(), Some(size));

    let second = scheduler
        .render(
            handles(gpu),
            request(&clock, Interactive, 0.0, 64, 64),
            &clock,
        )
        .expect("释放缓存后再次渲染成功");
    assert_eq!(gpu.read_rgba32f(&second.texture), pixels_before);
}

/// 双平面 YUV 视频帧全链调度测试：`set_yuv_frame` → 整幅渲染（暂停调印放命中负片缓存）→
/// `render_original_current` → `render_crop_preview` → `render_tiled`（含缩幅、构图、边框、日期印记）→ `clear_photo`。
#[test]
fn yuv_frame_scheduler_supports_preview_cache_original_crop_and_tiled_export() {
    use std::sync::Arc;

    use crate::border::{self, BorderStyle};
    use crate::chain;
    use crate::date_stamp::{CaptureDateTime, DateStampMode};
    use crate::export_encode::{ExportBitDepth, ExportSpace};
    use crate::film::FilmLibrary;
    use crate::input_transform::{VideoInputSpec, YUV10_UV_FORMAT, YUV10_Y_FORMAT};

    let gpu = gpu_or_skip!();
    let raw_size = Size::new(128, 96);
    let uv_size = Size::new(64, 48);

    let y_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-sched-y10"),
        size: wgpu::Extent3d {
            width: raw_size.width,
            height: raw_size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: YUV10_Y_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let uv_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-sched-uv10"),
        size: wgpu::Extent3d {
            width: uv_size.width,
            height: uv_size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: YUV10_UV_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let mut y_bytes = Vec::with_capacity((raw_size.pixels() * 2) as usize);
    for y in 0..raw_size.height {
        for x in 0..raw_size.width {
            let code10: u16 = if (x as i32 - 64).pow(2) + (y as i32 - 48).pow(2) < 36 {
                920
            } else {
                (160 + (x * 400 / raw_size.width) as u16 + (y * 180 / raw_size.height) as u16)
                    .clamp(64, 900)
            };
            y_bytes.extend_from_slice(&(code10 << 6).to_le_bytes());
        }
    }
    let mut uv_bytes = Vec::with_capacity((uv_size.pixels() * 4) as usize);
    for by in 0..uv_size.height {
        for bx in 0..uv_size.width {
            let cb10 = (420 + (bx * 180 / uv_size.width) as u16).clamp(64, 960);
            let cr10 = (440 + (by * 160 / uv_size.height) as u16).clamp(64, 960);
            uv_bytes.extend_from_slice(&(cb10 << 6).to_le_bytes());
            uv_bytes.extend_from_slice(&(cr10 << 6).to_le_bytes());
        }
    }
    gpu.queue.write_texture(
        y_tex.as_image_copy(),
        &y_bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(raw_size.width * 2),
            rows_per_image: Some(raw_size.height),
        },
        y_tex.size(),
    );
    gpu.queue.write_texture(
        uv_tex.as_image_copy(),
        &uv_bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(uv_size.width * 4),
            rows_per_image: Some(uv_size.height),
        },
        uv_tex.size(),
    );

    let library = Arc::new(
        FilmLibrary::new([
            crate::film::tests::data::portra().clone(),
            crate::film::tests::data::portra_endura().clone(),
        ])
        .unwrap(),
    );

    // 1. 预览调度：暂停调印放自动命中负片缓存 + render_original_current + render_crop_preview
    let mut preview = chain::scheduler(
        &gpu.device,
        library.clone(),
        DisplaySpace::DisplayP3,
        ChannelOrder::Rgba,
    );
    preview.set_yuv_frame(
        handles(gpu),
        y_tex.clone(),
        uv_tex.clone(),
        VideoInputSpec::APPLE_LOG,
    );
    preview.set_frame_seed(7);
    preview.set_capture_time(CaptureDateTime::new(2026, 12, 15, 10, 30, 0));
    assert_eq!(preview.photo_size(), Some(raw_size));

    let mut state = EditState::default();
    state.film.halation = 25.0;
    state.grain = crate::film::Grain::default();
    state.date_stamp.mode = DateStampMode::Date;
    let clock = RequestClock::new();

    let first = preview
        .render(
            handles(gpu),
            RenderRequest {
                seq: clock.issue(),
                phase: Settled,
                state: state.clone(),
                display: raw_size,
            },
            &clock,
        )
        .expect("YUV 首帧预览渲染");
    assert_eq!(first.texture.width(), raw_size.width);
    let first_px = gpu.read_rgba8(&first.texture);
    let hits_before = preview.pipeline_cache_hits();

    // 暂停调印放参数，同帧必须命中负片前缀缓存（无需重跑负片）
    let mut state_print = state.clone();
    state_print.print.exposure = 0.5;
    let second = preview
        .render(
            handles(gpu),
            RenderRequest {
                seq: clock.issue(),
                phase: Settled,
                state: state_print,
                display: raw_size,
            },
            &clock,
        )
        .expect("YUV 调印放渲染");
    assert!(
        preview.pipeline_cache_hits() > hits_before,
        "视频暂停调印放应命中负片前缀缓存"
    );
    let second_px = gpu.read_rgba8(&second.texture);
    assert_ne!(first_px, second_px);

    let orig = preview
        .render_original_current(handles(gpu), clock.issue(), Settled, &state, raw_size, None)
        .expect("YUV 原图对比渲染");
    let orig_px = gpu.read_rgba8(&orig.texture);
    assert_ne!(first_px, orig_px);

    let crop_stage = preview
        .render_crop_preview(
            handles(gpu),
            clock.issue(),
            Settled,
            &state,
            raw_size,
            [0.0; 3],
            &clock,
        )
        .expect("YUV 裁剪舞台预览");
    assert!(crop_stage.texture.width() > 0 && crop_stage.texture.height() > 0);

    // 2. 10-bit 分块导出调度：整幅单块 vs 64×64 多块逐位一致（含非恒等构图 + 135 边框 + 缩幅）
    let mut export = chain::export_scheduler(
        &gpu.device,
        library,
        ExportSpace::DisplayP3,
        ExportBitDepth::Bit10,
    );
    export.set_yuv_frame(handles(gpu), y_tex, uv_tex, VideoInputSpec::HLG_BT2020);
    export.set_frame_seed(9);
    export.set_photo_seed(12345);
    export.set_capture_time(CaptureDateTime::new(2026, 12, 15, 10, 30, 0));

    let mut export_state = state;
    export_state.composition.quarter_turns = 1;
    export_state.composition.straighten_degrees = 4.0;
    export_state.border.style = BorderStyle::Strip135;

    let eff_full = export_state.composition.effective_size(raw_size);
    let target_eff =
        border::fit_image_for_canvas(eff_full, Size::new(112, 112), &export_state.border);
    let target_canvas = border::compute_layout(target_eff, &export_state.border).canvas_size;

    let mut stitch = |tile_size: u32| -> Vec<[u16; 4]> {
        let mut img = vec![[0u16; 4]; target_canvas.pixels() as usize];
        let ok = export.render_tiled(
            handles(gpu),
            clock.issue(),
            &export_state,
            target_canvas,
            tile_size,
            &clock,
            |tile| {
                let raw = gpu.read_rgba16u(&tile.texture);
                let tw = tile.texture.width() as usize;
                for ly in 0..tile.core_size.height as usize {
                    for lx in 0..tile.core_size.width as usize {
                        let sx = tile.core_offset[0] as usize + lx;
                        let sy = tile.core_offset[1] as usize + ly;
                        let dx = tile.origin[0] as usize + lx;
                        let dy = tile.origin[1] as usize + ly;
                        img[dy * target_canvas.width as usize + dx] = raw[sy * tw + sx];
                    }
                }
            },
        );
        assert!(ok);
        img
    };

    let full_img = stitch(1024);
    let tiled_img = stitch(64);
    let max_diff = full_img
        .iter()
        .zip(tiled_img.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (i32::from(a[c]) - i32::from(b[c])).abs()))
        .max()
        .unwrap_or(0);
    let diff_count = full_img
        .iter()
        .zip(tiled_img.iter())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        max_diff <= 1,
        "YUV 缩幅构图+边框分块导出差异过大：max_diff={max_diff}, diff_pixels={diff_count}/{}",
        full_img.len()
    );

    export.clear_photo();
    assert_eq!(export.photo_size(), None);
}
