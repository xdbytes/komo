//! 预览链路基准测试（M1 第一项验收；M2 起拖的是曝光，M3 起是胶片流水线的负片曝光）。
//!
//! ```text
//! cargo run --release --features bench -- --bench \
//!     [--duration 600] [--warmup 5] [--viewport 2560x1600] [--sweep 4] \
//!     [--vignette off] [--memory-interval 10] [--out bench-out/<时间>]
//! ```
//!
//! 做法：
//! - 预览区固定为 `--viewport` 物理像素（默认 2560×1600，约 400 万像素），关掉 GPUI 的主动降帧。
//! - 打开一张合成照片（[`synthetic_photo`]）：宽高比和视口相同，是视口的 1.5 倍，适应视口后正好占满，
//!   所以引擎按视口尺寸渲染（2560×1600 正好是拖动中的像素门槛，不缩小）。
//! - 用 `Window::dispatch_event` 合成鼠标按下、每帧一次的移动和松开，走 gpui-kit 滑块自己的
//!   拖拽代码，拖的是负片曝光的滑块；每次移动都改变参数，渲染线程每次都跑一遍胶片环节和显示编码
//!   （输入转换的输出已经缓存，不重跑），出一张全新的图。
//! - `--target print`：拖印放曝光（命中负片缓存，D-21）；`--target tone`：拖高光（D-43，同样命中负片缓存，
//!   只跑印放和显示编码）；`--target temperature`：拖色温（D-43，负片环节重跑，光晕低频图每帧重算）；
//!   `--target halation`：拖光晕（D-43，负片环节重跑，光晕低频图命中缓存，只改叠加增益）。这三个滑块
//!   一档是 1（色温、高光 ±100 共 200 档，光晕 0–100 共 100 档），比负片、印放曝光（0.01 档）粗得多：周期太长时
//!   有的移动走不满一档、不出新图，帧率被滑块限住而不是被渲染限住（120 Hz 屏上 4 s 周期的 ±100 滑块每次移动
//!   约 0.8 档，最多约 94 帧/秒）。所以没给 `--sweep` 时色温、高光周期默认 2 s、光晕 1 s，120 Hz 下每次移动约 1.6 档。
//! - `--target pan`：照片切到 100%，在预览区按住拖动照片（横竖两个方向各走一条三角波，周期不同，
//!   走的是斜线；照片一直盖满视口），每次移动都是新的可见区域，负片缓存不命中，拖动中按交互预算降分辨率（D-40 补充一）；
//!   结束时松开，补全满分辨率。合成照片是视口的 1.5 倍，100% 时左右、上下各有 1/4 视口的余量。
//! - 滑块在参数栏可视区以下时，开拖前先用滚轮把参数栏往下滚（基础调参阶段 3 以后印放一节排到最下面，
//!   2560×1600 视口配的窗口里看不到印放曝光，按下会落空）。
//! - 逐帧记录：渲染线程的读回时间点、`paint_image`（上传）和 `drop_image`（释放）的耗时、
//!   GPUI 自带 profiler 记下的 draw / present 起止时间。
//! - 另起线程每 `--memory-interval` 秒记一次进程的 phys_footprint。
//! - 记录用的内存全部预先分配并写过一遍；GPUI profiler 的环形缓冲每秒取走并清空一次，
//!   保证测量本身不会让内存曲线上涨。
//! - 结束后在 `--out` 目录写出 frames.csv、memory.csv、summary.json、summary.md，然后退出。

mod memory;
mod record;
mod report;
mod sysinfo;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use gpui_kit::*;

use crate::editor::{BenchSlider, Editor, slider_scalar};
use crate::photo::{ColorSource, ExifData, Photo, PixelFormat};
use crate::preview::ZoomMode;
use crate::theme::{CHROME_EXTRA_HEIGHT_REMS, CHROME_EXTRA_WIDTH_REMS};
use komo_core::edit::Vignette;
use komo_core::input_transform::SourceColorSpace;
use komo_core::pipeline::Size;
use komo_photo::BYTES_PER_PIXEL;
use memory::MemorySampler;
use record::Recorder;

/// 基准测试拖哪个滑块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchTarget {
    /// 拖负片曝光（全链重跑：负片 + 印放 + 显示编码）。
    Negative,
    /// 拖印放曝光（命中负片缓存，只跑印放 + 显示编码，D-21）。
    Print,
    /// 100% 视口里拖动照片平移（UX-06，D-40 补充一）。
    Pan,
    /// 拖色温（D-43：负片环节重跑，光晕低频图也重算）。
    Temperature,
    /// 拖光晕（D-43：负片环节重跑，光晕低频图命中缓存）。
    Halation,
    /// 拖高光（D-43：影调参数，命中负片缓存，只跑印放和显示编码）。
    Tone,
}

impl BenchTarget {
    fn as_str(self) -> &'static str {
        match self {
            Self::Negative => "negative",
            Self::Print => "print",
            Self::Pan => "pan",
            Self::Temperature => "temperature",
            Self::Halation => "halation",
            Self::Tone => "tone",
        }
    }

    /// 拖的滑块；平移时没有。
    fn slider(self) -> Option<BenchSlider> {
        match self {
            Self::Negative => Some(BenchSlider::NegativeExposure),
            Self::Print => Some(BenchSlider::PrintExposure),
            Self::Temperature => Some(BenchSlider::Temperature),
            Self::Halation => Some(BenchSlider::Halation),
            Self::Tone => Some(BenchSlider::Highlights),
            Self::Pan => None,
        }
    }
}

/// 基准测试参数。
#[derive(Clone, Debug)]
pub struct BenchConfig {
    /// 连续拖动的时长。
    pub duration: Duration,
    /// 拖动开始前的预热时长（不计入耗时统计）。
    pub warmup: Duration,
    /// 预览区的物理像素尺寸。
    pub viewport: (u32, u32),
    /// 滑块来回一趟的周期。
    pub sweep_period: Duration,
    /// 内存采样间隔。
    pub memory_interval: Duration,
    /// 拖动的目标滑块（负片曝光或印放曝光）。
    pub target: BenchTarget,
    /// 可选指定胶片编号（例如 `fujichrome-velvia-50`）；缺省用默认负片。
    pub stock: Option<String>,
    /// 可选指定彩色印放介质或底片直扫编号（例如 `direct-scan-standard`）。
    pub paper: Option<String>,
    /// 印放暗角档位，默认关闭。
    pub vignette: Vignette,
    /// 结果目录。
    pub out_dir: PathBuf,
}

impl BenchConfig {
    /// 命令行里有 `--bench` 时返回配置，否则返回 `None`。
    pub fn from_args(args: &[String]) -> Result<Option<Self>> {
        if !args.iter().any(|arg| arg == "--bench") {
            return Ok(None);
        }
        let mut config = Self {
            duration: Duration::from_secs(600),
            warmup: Duration::from_secs(5),
            viewport: (2560, 1600),
            sweep_period: Duration::from_secs(4),
            memory_interval: Duration::from_secs(10),
            target: BenchTarget::Negative,
            stock: None,
            paper: None,
            vignette: Vignette::Off,
            out_dir: PathBuf::from("bench-out").join(sysinfo::utc_timestamp()),
        };
        let mut sweep_given = false;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} 后面缺少参数值"));
            match arg.as_str() {
                "--bench" => {}
                "--duration" => config.duration = parse_seconds(value()?)?,
                "--warmup" => config.warmup = parse_seconds(value()?)?,
                "--sweep" => {
                    config.sweep_period = parse_seconds(value()?)?;
                    sweep_given = true;
                }
                "--memory-interval" => config.memory_interval = parse_seconds(value()?)?,
                "--viewport" => config.viewport = parse_viewport(value()?)?,
                "--target" => {
                    config.target = match value()?.as_str() {
                        "negative" => BenchTarget::Negative,
                        "print" => BenchTarget::Print,
                        "pan" => BenchTarget::Pan,
                        "temperature" => BenchTarget::Temperature,
                        "halation" => BenchTarget::Halation,
                        "tone" => BenchTarget::Tone,
                        other => bail!(
                            "--target 只支持 negative、print、pan、temperature、halation 或 tone，实际: {other}"
                        ),
                    };
                }
                "--stock" => config.stock = Some(value()?.clone()),
                "--paper" => config.paper = Some(value()?.clone()),
                "--vignette" => {
                    config.vignette = match value()?.as_str() {
                        "off" => Vignette::Off,
                        "weak" => Vignette::Weak,
                        "medium" => Vignette::Medium,
                        "strong" => Vignette::Strong,
                        other => {
                            bail!("--vignette 只支持 off、weak、medium 或 strong，实际为 {other}")
                        }
                    };
                }
                "--out" => config.out_dir = PathBuf::from(value()?),
                other => bail!("不认识的参数: {other}"),
            }
        }
        if !sweep_given {
            match config.target {
                BenchTarget::Temperature | BenchTarget::Tone => {
                    config.sweep_period = Duration::from_secs(2);
                }
                BenchTarget::Halation => config.sweep_period = Duration::from_secs(1),
                _ => {}
            }
        }
        Ok(Some(config))
    }
}

fn parse_seconds(text: &str) -> Result<Duration> {
    let seconds: f64 = text.parse().with_context(|| format!("不是秒数: {text}"))?;
    if !(seconds > 0.0 && seconds.is_finite()) {
        bail!("秒数必须为正: {text}");
    }
    Ok(Duration::from_secs_f64(seconds))
}

fn parse_viewport(text: &str) -> Result<(u32, u32)> {
    let (width, height) = text
        .split_once(['x', 'X', '×'])
        .with_context(|| format!("视口格式应为 宽x高: {text}"))?;
    Ok((width.trim().parse()?, height.trim().parse()?))
}

/// 启动基准测试。在主窗口打开之后调用。
pub fn start(
    config: BenchConfig,
    gpu: String,
    window: AnyWindowHandle,
    view: Entity<Editor>,
    cx: &mut App,
) {
    println!(
        "基准测试：目标 {}，暗角 {:?}，视口 {}×{}，预热 {:.0} s，连续拖动 {:.0} s，结果写到 {}",
        config.target.as_str(),
        config.vignette,
        config.viewport.0,
        config.viewport.1,
        config.warmup.as_secs_f64(),
        config.duration.as_secs_f64(),
        config.out_dir.display()
    );
    println!("测试期间请不要把鼠标移进 Komo 窗口，也不要让电脑睡眠。");

    let started = Instant::now();
    // 按 150 帧/秒留余量；到上限后不再记录逐帧数据（会在报告里注明），也不再分配内存。
    let capacity = ((config.warmup + config.duration).as_secs_f64() * 150.0) as usize + 30 * 150;
    let recorder = Rc::new(RefCell::new(Recorder::with_capacity(started, capacity)));

    let preview = view.read(cx).preview().clone();
    let observer_recorder = recorder.clone();
    preview.update(cx, |pane, _| {
        pane.set_observer(Some(Box::new(move |frame| {
            observer_recorder.borrow_mut().push_painted(frame);
        })));
    });

    let photo = synthetic_photo(config.viewport);
    let mut initial_state = komo_core::edit::EditState {
        vignette: config.vignette,
        ..Default::default()
    };
    if let Some(stock) = &config.stock {
        initial_state.film.stock = stock.clone();
    }
    if let Some(paper) = &config.paper {
        initial_state.print.paper = paper.clone();
    }
    let opened = window.update(cx, |_, window, cx| {
        view.update(cx, |editor, cx| {
            editor.open_photo_with_state(photo, initial_state, window, cx);
            if let Some(slider) = config.target.slider() {
                editor.prepare_bench_target(slider, cx);
            }
        })
    });
    if let Err(error) = opened {
        log::error!("基准测试打不开合成照片: {error:#}");
        cx.quit();
        return;
    }

    set_trace_enabled(true);
    let bench = Rc::new(RefCell::new(Bench {
        config,
        gpu,
        view,
        recorder,
        started,
        phase: Phase::Setup,
        collector: FrameTimingCollector::new(),
        last_collect: started,
        memory: None,
        startup_footprint: memory::phys_footprint(),
        drag: DragState::default(),
        environment_start: None,
        resized: false,
        scroll_attempts: 0,
    }));

    let scheduled = window.update(cx, |_, window, _| schedule(bench, window));
    if let Err(error) = scheduled {
        log::error!("基准测试无法启动: {error:#}");
        cx.quit();
    }
}

fn schedule(bench: Rc<RefCell<Bench>>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let keep_going = bench.borrow_mut().tick(window, cx);
        if keep_going {
            schedule(bench, window);
        }
    });
}

enum Phase {
    Setup,
    Dragging { since: Instant },
    Cooldown { since: Instant },
}

#[derive(Default)]
struct DragState {
    pressed: bool,
    position: Point<Pixels>,
    last_value: Option<f32>,
    frames_without_change: u32,
    restarts: u32,
    moves: u64,
    started_at: Option<Instant>,
    ended_at: Option<Instant>,
}

/// 测试开始和结束时的环境，写进报告。
#[derive(Clone, Debug)]
pub struct Environment {
    pub scale_factor: f32,
    pub refresh_interval: Option<Duration>,
    pub thermal_state: String,
    pub power_mode: String,
    pub window_active: bool,
}

struct Bench {
    config: BenchConfig,
    gpu: String,
    view: Entity<Editor>,
    recorder: Rc<RefCell<Recorder>>,
    started: Instant,
    phase: Phase,
    collector: FrameTimingCollector,
    last_collect: Instant,
    memory: Option<MemorySampler>,
    startup_footprint: Option<u64>,
    drag: DragState,
    environment_start: Option<Environment>,
    resized: bool,
    /// 为露出滑块滚动参数栏的次数（见 `setup`）。
    scroll_attempts: u32,
}

impl Bench {
    /// 拖动的区域：滑块，或者平移时的预览区。
    fn target_slider_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let editor = self.view.read(cx);
        match self.config.target.slider() {
            Some(slider) => editor.bench_slider_bounds(slider, cx),
            None => editor.preview().read(cx).bounds(),
        }
    }

    /// 拖的滑块；平移时没有。
    fn target_slider(&self, cx: &App) -> Option<Entity<gpui_kit::component::slider::SliderState>> {
        let slider = self.config.target.slider()?;
        Some(self.view.read(cx).bench_slider(slider, cx))
    }

    /// 每帧开始时调用一次；返回 false 表示测试结束。
    fn tick(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let now = Instant::now();
        if now.duration_since(self.last_collect) >= Duration::from_secs(1) {
            self.collect_frame_events(now);
        }

        match self.phase {
            Phase::Setup => self.setup(now, window, cx),
            Phase::Dragging { since } => {
                if now.duration_since(since) >= self.config.duration {
                    self.release(window, cx);
                    self.drag.ended_at = Some(now);
                    self.phase = Phase::Cooldown { since: now };
                } else {
                    self.drag_step(now.duration_since(since), window, cx);
                }
                true
            }
            Phase::Cooldown { since } => {
                // 等最后几帧走完整条链路。
                if now.duration_since(since) < Duration::from_millis(1500) {
                    return true;
                }
                self.finish(window, cx);
                false
            }
        }
    }

    fn setup(&mut self, now: Instant, window: &mut Window, cx: &mut App) -> bool {
        let scale = window.scale_factor();
        if !self.resized {
            // 窗口按 2 倍屏、16 px 的 rem 估算的尺寸打开；按实际缩放比例和 rem 校正，
            // 保证预览区完整可见。
            self.resized = true;
            let rem = window.rem_size();
            let needed = size(
                px(self.config.viewport.0 as f32 / scale) + rem * CHROME_EXTRA_WIDTH_REMS,
                px(self.config.viewport.1 as f32 / scale) + rem * CHROME_EXTRA_HEIGHT_REMS,
            );
            let current = window.viewport_size();
            if current.width < needed.width || current.height < needed.height {
                window.resize(needed);
            }
        }

        let viewport = Size::new(self.config.viewport.0, self.config.viewport.1);
        let (display, displayed) = {
            let view = self.view.read(cx);
            let pane = view.preview().read(cx);
            (pane.display_size(), pane.has_displayed_frame())
        };
        let slider = self.target_slider_bounds(cx);
        let waited = now.duration_since(self.started);

        let mut ready = display == Some(viewport) && displayed && slider.is_some();
        if self.config.target == BenchTarget::Pan && ready {
            // 平移：先切到 100%（照片是视口的 1.5 倍，100% 时可见区域正好是整个视口），预热期间补全。
            let preview = self.view.read(cx).preview().clone();
            if preview.read(cx).zoom() != ZoomMode::OneToOne {
                preview.update(cx, |pane, cx| pane.set_zoom_one_to_one(cx));
                ready = false;
            }
        }
        if ready
            && self.config.target.slider().is_some()
            && let Some(bar) = slider
        {
            // 参数栏比窗口高时，下面几节（影调与色彩、印放）的滑块在可视区外，按下会落空：先用滚轮把参数栏
            // 往下滚，直到整条滑块露出来（底下留 4 rem，避开参数栏下沿的渐隐和按钮）。
            let limit = window.viewport_size().height - window.rem_size() * 4.0;
            if bar.bottom() > limit && self.scroll_attempts < 60 {
                self.scroll_attempts += 1;
                log::info!("滑块 {bar:?} 在可视区以下（下限 {limit:?}），滚动参数栏");
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(bar.center().x, limit - px(40.0)),
                        delta: ScrollDelta::Pixels(point(px(0.0), limit - bar.bottom() - px(24.0))),
                        ..Default::default()
                    }),
                    cx,
                );
                ready = false;
            }
        }
        if !ready || waited < self.config.warmup {
            if waited > self.config.warmup + Duration::from_secs(20) {
                log::error!(
                    "基准测试没能就绪：照片显示尺寸 {display:?}（要求 {viewport:?}），已显示首帧 {displayed}，滑块位置 {slider:?}"
                );
                cx.quit();
                return false;
            }
            return true;
        }

        self.environment_start = Some(environment(window, cx));
        self.memory = Some(MemorySampler::start(
            self.config.memory_interval,
            self.config.duration,
        ));
        self.recorder.borrow_mut().mark_drag_start(now);
        self.drag.started_at = Some(now);
        self.phase = Phase::Dragging { since: now };
        self.drag_step(Duration::ZERO, window, cx);
        true
    }

    /// 把鼠标移到这一帧该在的位置；滑块值连续几帧不动就重新按下（拖拽被打断时自愈）。
    fn drag_step(&mut self, elapsed: Duration, window: &mut Window, cx: &mut App) {
        let Some(bar) = self.target_slider_bounds(cx) else {
            return;
        };
        let fraction = sweep_fraction(elapsed, self.config.sweep_period);
        let position = if self.config.target == BenchTarget::Pan {
            // 在预览区中心附近按住，横竖各 ±0.2 个预览区宽高来回拖（照片按住的点跟着走）。照片是视口的
            // 1.5 倍，100% 时左右、上下各有 1/4 视口的余量，这样拖照片一直盖满视口，是平常看片时的平移。
            let vertical = sweep_fraction(elapsed, self.config.sweep_period.mul_f32(1.37));
            point(
                bar.origin.x + bar.size.width * (0.5 + 0.4 * (fraction - 0.5)),
                bar.origin.y + bar.size.height * (0.5 + 0.4 * (vertical - 0.5)),
            )
        } else {
            point(
                bar.origin.x + bar.size.width * fraction,
                bar.origin.y + bar.size.height * 0.5,
            )
        };

        if self.drag.pressed {
            self.drag.position = position;
            self.drag.moves += 1;
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        } else {
            self.press(position, window, cx);
        }

        let Some(slider) = self.target_slider(cx) else {
            return;
        };
        let value = slider_scalar(slider.read(cx).value());
        if self.drag.last_value == Some(value) {
            self.drag.frames_without_change += 1;
        } else {
            self.drag.frames_without_change = 0;
        }
        self.drag.last_value = Some(value);
        if self.drag.frames_without_change >= 10 {
            log::warn!("滑块连续 10 帧没动，重新按下");
            self.release(window, cx);
            self.drag.restarts += 1;
            self.drag.frames_without_change = 0;
        }
    }

    fn press(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        self.drag.pressed = true;
        self.drag.position = position;
        log::debug!(
            "按下 {position:?}，拖动区域 {:?}，滑块值 {:?}",
            self.target_slider_bounds(cx),
            self.target_slider(cx).map(|slider| slider.read(cx).value())
        );
        let result = window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        log::debug!(
            "按下后：propagate={} default_prevented={}，滑块值 {:?}",
            result.propagate,
            result.default_prevented,
            self.target_slider(cx).map(|slider| slider.read(cx).value())
        );
    }

    fn release(&mut self, window: &mut Window, cx: &mut App) {
        if !self.drag.pressed {
            return;
        }
        self.drag.pressed = false;
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: self.drag.position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    }

    /// 取走 GPUI profiler 记下的帧事件，并清空它的缓冲（否则缓冲会在测试期间增长到 16 MB）。
    fn collect_frame_events(&mut self, now: Instant) {
        self.last_collect = now;
        let events = self.collector.collect_unseen();
        set_trace_enabled(false);
        set_trace_enabled(true);
        self.collector = FrameTimingCollector::new();

        let mut recorder = self.recorder.borrow_mut();
        for event in events {
            match event {
                FrameEvent::Draw(timing) => recorder.push_draw(&timing),
                FrameEvent::Present(timing) => recorder.push_present(&timing),
            }
        }
    }

    fn finish(&mut self, window: &mut Window, cx: &mut App) {
        self.collect_frame_events(Instant::now());
        set_trace_enabled(false);
        let memory = self
            .memory
            .take()
            .map(MemorySampler::stop)
            .unwrap_or_default();
        let environment_end = environment(window, cx);
        let (rendered, superseded, discarded) = {
            let pane = self.view.read(cx).preview().read(cx);
            (
                pane.rendered_frames(),
                pane.superseded_frames(),
                pane.discarded_frames(),
            )
        };

        let input = report::ReportInput {
            config: &self.config,
            gpu: &self.gpu,
            machine: sysinfo::machine(),
            environment_start: self.environment_start.clone(),
            environment_end,
            recorder: &self.recorder.borrow(),
            memory: &memory,
            startup_footprint: self.startup_footprint,
            rendered_frames: rendered,
            superseded_frames: superseded,
            discarded_frames: discarded,
            drag_moves: self.drag.moves,
            drag_restarts: self.drag.restarts,
            drag_seconds: match (self.drag.started_at, self.drag.ended_at) {
                (Some(start), Some(end)) => end.duration_since(start).as_secs_f64(),
                _ => 0.0,
            },
        };
        match report::write(&input) {
            Ok(summary) => println!("{summary}"),
            Err(error) => log::error!("写测量结果失败: {error:#}"),
        }
        cx.quit();
    }
}

/// 基准测试用的合成照片：sRGB，宽高是视口的 1.5 倍（宽高比相同，适应视口后正好占满，
/// 缩小比例又不是整数，和真实照片一样要做面积平均）。内容是平滑渐变加一层 8 像素的细格子，
/// 码值铺满 16 位。
fn synthetic_photo(viewport: (u32, u32)) -> Photo {
    let size = Size::new(viewport.0 * 3 / 2, viewport.1 * 3 / 2);
    let (width, height) = (size.width as usize, size.height as usize);
    let mut pixels = Vec::with_capacity(width * height * BYTES_PER_PIXEL);
    for y in 0..height {
        let fy = y as f32 / height as f32;
        for x in 0..width {
            let fx = x as f32 / width as f32;
            let detail = if (x / 8 + y / 8) % 2 == 0 {
                0.04
            } else {
                -0.04
            };
            let rgb =
                [fx, fy, 1.0 - fx * fy].map(|v| ((v + detail).clamp(0.0, 1.0) * 65535.0) as u16);
            for value in rgb.into_iter().chain([u16::MAX]) {
                pixels.extend_from_slice(&value.to_ne_bytes());
            }
        }
    }
    let fingerprint = komo_core::border::photo_fingerprint_u8(size, &pixels);
    Photo {
        path: "合成照片（基准测试）".into(),
        size,
        pixels,
        pixel_format: PixelFormat::Rgba16,
        is_8bit: false,
        color_space: SourceColorSpace::srgb(),
        color_source: ColorSource::Embedded,
        exif: ExifData::default(),
        fingerprint,
        noise: None,
    }
}

/// 三角波：在滑块的 3%–97% 之间来回，周期为 `period`。
fn sweep_fraction(elapsed: Duration, period: Duration) -> f32 {
    let phase = (elapsed.as_secs_f64() / period.as_secs_f64()).fract();
    let triangle = if phase < 0.5 {
        phase * 2.0
    } else {
        2.0 - phase * 2.0
    };
    (0.03 + 0.94 * triangle) as f32
}

fn environment(window: &Window, cx: &App) -> Environment {
    Environment {
        scale_factor: window.scale_factor(),
        refresh_interval: window.refresh_interval(cx),
        thermal_state: format!("{:?}", cx.thermal_state()),
        power_mode: format!("{:?}", cx.power_mode()),
        window_active: window.is_window_active(),
    }
}

#[cfg(test)]
mod tests {
    // 不能 `use super::*`：那会把 gpui 的 `test` 宏引进来，盖住标准库的 `#[test]`。
    use super::{BenchConfig, BenchTarget, Vignette, sweep_fraction};
    use std::time::Duration;

    #[test]
    fn sweep_goes_back_and_forth() {
        let period = Duration::from_secs(4);
        assert!((sweep_fraction(Duration::ZERO, period) - 0.03).abs() < 1e-6);
        assert!((sweep_fraction(Duration::from_secs(2), period) - 0.97).abs() < 1e-6);
        assert!((sweep_fraction(Duration::from_secs(4), period) - 0.03).abs() < 1e-6);
    }

    #[test]
    fn parses_arguments() {
        let args: Vec<String> = ["--bench", "--duration", "30", "--viewport", "1920x1080"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let config = BenchConfig::from_args(&args).unwrap().unwrap();
        assert_eq!(config.duration, Duration::from_secs(30));
        assert_eq!(config.viewport, (1920, 1080));
        assert_eq!(config.vignette, Vignette::Off);
        assert!(BenchConfig::from_args(&[]).unwrap().is_none());
    }

    #[test]
    fn parses_vignette_levels() {
        let parse = |level: &str| {
            BenchConfig::from_args(&["--bench".into(), "--vignette".into(), level.into()])
        };
        for (name, expected) in ["off", "weak", "medium", "strong"]
            .into_iter()
            .zip(Vignette::ALL)
        {
            assert_eq!(parse(name).unwrap().unwrap().vignette, expected);
        }
        assert!(parse("unknown").is_err());
    }

    #[test]
    fn coarse_sliders_default_to_faster_sweep() {
        let parse = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            BenchConfig::from_args(&args).unwrap().unwrap()
        };
        let config = parse(&["--bench", "--target", "halation"]);
        assert_eq!(config.target, BenchTarget::Halation);
        assert_eq!(config.sweep_period, Duration::from_secs(1));
        // 显式给了 --sweep 就照给的。
        let config = parse(&["--bench", "--sweep", "6", "--target", "halation"]);
        assert_eq!(config.sweep_period, Duration::from_secs(6));
        for (name, target) in [
            ("temperature", BenchTarget::Temperature),
            ("tone", BenchTarget::Tone),
        ] {
            let config = parse(&["--bench", "--target", name]);
            assert_eq!(config.target, target);
            assert_eq!(config.sweep_period, Duration::from_secs(2));
        }
        // 曝光滑块照旧 4 s。
        let config = parse(&["--bench", "--target", "print"]);
        assert_eq!(config.sweep_period, Duration::from_secs(4));
    }
}
