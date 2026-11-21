//! 主窗口：gpui-kit 搭的最小界面，一个滑块加一块预览区。

use std::cell::Cell;
use std::rc::Rc;

use anyhow::Result;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use crate::preview::{FrameReceiver, GpuContext, PreviewPane, PreviewRenderer};

/// 工具栏高度（逻辑像素）。取整数，保证预览区在 2 倍屏上从整数物理像素开始，1:1 显示不重采样。
pub const TOOLBAR_HEIGHT: f32 = 48.0;

actions!(spektrum, [Quit]);

pub struct RunOptions {
    /// 预览区固定为这个物理像素尺寸（基准测试用）；`None` 时预览区填满窗口。
    pub fixed_preview: Option<(u32, u32)>,
    /// 关掉 GPUI 在窗口失焦、低电量、过热时的主动降帧（基准测试用）。
    pub unthrottled: bool,
    #[cfg(feature = "bench")]
    pub bench: Option<crate::bench::BenchConfig>,
}

pub fn run(options: RunOptions) -> Result<()> {
    // 先建 GPU 设备：没有可用 GPU 就直接报错退出，不开空窗口。
    let gpu = GpuContext::new()?;
    let gpu_description = gpu.describe();
    log::info!("预览 GPU: {gpu_description}");
    let (renderer, frames) = PreviewRenderer::spawn(gpu)?;

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            let quit_keys = if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            };
            cx.bind_keys([KeyBinding::new(quit_keys, Quit, None)]);
            cx.set_menus([Menu {
                name: "Spektrum".into(),
                items: vec![MenuItem::action("退出 Spektrum", Quit)],
                disabled: false,
            }]);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let fixed_preview = options.fixed_preview;
            let opened = gpui_kit::open_window(window_options(&options, cx), cx, |window, cx| {
                cx.new(|cx| MainView::new(renderer, frames, fixed_preview, window, cx))
            });
            let (window, view) = match opened {
                Ok(opened) => opened,
                Err(error) => {
                    log::error!("打开主窗口失败: {error:#}");
                    cx.quit();
                    return;
                }
            };
            cx.activate(true);

            #[cfg(feature = "bench")]
            if let Some(config) = options.bench {
                crate::bench::start(config, gpu_description, window, view, cx);
            }
            #[cfg(not(feature = "bench"))]
            let _ = (gpu_description, window, view);
        });
    Ok(())
}

fn window_options(options: &RunOptions, cx: &App) -> WindowOptions {
    // 窗口打开前不知道缩放比例；按 2 倍屏估算，基准测试开始时会按实际比例校正。
    let content = match options.fixed_preview {
        Some((width, height)) => size(
            px(width as f32 / 2.0),
            px(height as f32 / 2.0 + TOOLBAR_HEIGHT),
        ),
        None => size(px(1280.0), px(800.0 + TOOLBAR_HEIGHT)),
    };
    let defaults = WindowOptions::default();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, content, cx))),
        titlebar: Some(TitlebarOptions {
            title: Some("Spektrum".into()),
            ..Default::default()
        }),
        focus: true,
        show: true,
        window_min_size: Some(size(px(480.0), px(320.0))),
        inactive_frame_interval: if options.unthrottled {
            None
        } else {
            defaults.inactive_frame_interval
        },
        low_power_frame_interval: if options.unthrottled {
            None
        } else {
            defaults.low_power_frame_interval
        },
        thermal_frame_interval: if options.unthrottled {
            None
        } else {
            defaults.thermal_frame_interval
        },
        ..defaults
    }
}

pub struct MainView {
    slider: Entity<SliderState>,
    preview: Entity<PreviewPane>,
    fixed_preview: Option<(u32, u32)>,
    /// 滑块所在区域在窗口里的位置，基准测试模拟拖动时用。
    slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

impl MainView {
    fn new(
        renderer: PreviewRenderer,
        frames: FrameReceiver,
        fixed_preview: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = 0.0;
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(0.0001)
                .default_value(initial)
        });
        let preview = cx.new(|cx| PreviewPane::new(renderer, frames, initial, cx));
        let subscription = cx.subscribe_in(
            &slider,
            window,
            |this: &mut Self, _, event: &SliderEvent, _, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let param = slider_scalar(*value);
                this.preview.update(cx, |pane, _| pane.set_param(param));
                cx.notify();
            },
        );
        Self {
            slider,
            preview,
            fixed_preview,
            slider_bounds: Rc::new(Cell::new(None)),
            _subscriptions: vec![subscription],
        }
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn preview(&self) -> &Entity<PreviewPane> {
        &self.preview
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn slider(&self) -> &Entity<SliderState> {
        &self.slider
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn slider_bounds(&self) -> Option<Bounds<Pixels>> {
        self.slider_bounds.get()
    }
}

pub fn slider_scalar(value: SliderValue) -> f32 {
    match value {
        SliderValue::Single(value) => value,
        SliderValue::Range(_, end) => end,
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let value = slider_scalar(self.slider.read(cx).value());
        let slider_bounds = self.slider_bounds.clone();

        let preview_box = match self.fixed_preview {
            Some((width, height)) => {
                let scale = window.scale_factor();
                div()
                    .flex_none()
                    .w(px(width as f32 / scale))
                    .h(px(height as f32 / scale))
            }
            None => div().flex_1().w_full(),
        };

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                h_flex()
                    .flex_none()
                    .h(px(TOOLBAR_HEIGHT))
                    .px(px(16.0))
                    .gap(px(12.0))
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("测试图参数"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .child(Slider::new(&self.slider))
                            .child(
                                // 不占布局、不接收事件的透明层，只用来记下滑块区域的位置。
                                // 绝对定位要写明 top/left，否则会排在滑块下方。
                                canvas(
                                    move |bounds, _, _| slider_bounds.set(Some(bounds)),
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full(),
                            ),
                    )
                    .child(div().w(px(56.0)).text_sm().child(format!("{value:.3}"))),
            )
            .child(preview_box.overflow_hidden().child(self.preview.clone()))
    }
}
