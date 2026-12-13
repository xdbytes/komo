//! 应用外壳：建 GPU 设备和预览渲染线程，开主窗口，绑定快捷键和菜单。
//! 窗口里的内容是编辑器（`crate::editor`）。

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use rust_i18n::t;

use crate::assets::KomoAssets;
use crate::editor::{
    About, CopySettings, Editor, Export, NextPhoto, Open, OpenSettings, OpenWebsite, PasteSettings,
    PrevPhoto, Redo, ResetAll, ToggleAllPanels, ToggleCrop, ToggleFilmstrip, ToggleInspector,
    ToggleSidebar, ToggleZoom, Undo, ZoomFit, ZoomIn, ZoomOut,
};
use crate::preview::{self, GpuContext, PreviewRenderer, ThumbnailRenderer};
use crate::settings::AppSettings;
use crate::theme::{self, CHROME_EXTRA_HEIGHT_REMS, CHROME_EXTRA_WIDTH_REMS};

actions!(komo, [Quit]);

/// 主窗口的最小尺寸。
const MIN_WINDOW_SIZE: Size<Pixels> = Size {
    width: px(820.0),
    height: px(520.0),
};

pub struct RunOptions {
    /// 启动时打开的照片（命令行参数）。
    pub open: Option<PathBuf>,
    /// 预览区固定为这个物理像素尺寸（基准测试用）；`None` 时预览区填满窗口。
    pub fixed_preview: Option<(u32, u32)>,
    /// 关掉 GPUI 在窗口失焦、低电量、过热时的主动降帧（基准测试用）。
    pub unthrottled: bool,
    #[cfg(feature = "bench")]
    pub bench: Option<crate::bench::BenchConfig>,
}

pub fn run(options: RunOptions) -> Result<()> {
    // 先建 GPU 设备：没有可用 GPU 就直接报错退出，不开空窗口。
    let gpu = Arc::new(GpuContext::new()?);
    let gpu_description = gpu.describe();
    let max_photo_dimension = gpu.max_photo_dimension();
    log::info!("预览 GPU: {gpu_description}，照片宽高上限 {max_photo_dimension}");
    let library = Arc::new(crate::films::load()?);
    let (renderer, frames) = PreviewRenderer::spawn(gpu.clone(), library.clone())?;
    let (thumb_renderer, thumb_rx) = ThumbnailRenderer::spawn(gpu, library.clone())?;

    gpui_kit::application()
        .with_assets(KomoAssets)
        .run(move |cx: &mut App| {
            let settings = AppSettings::load();
            gpui_kit::init(cx);
            crate::assets::install_app_icon();
            theme::init(settings, cx);
            let (updater, update_rx) = crate::updater::Updater::new();
            cx.set_global(updater.clone());
            cx.on_action(|_: &Quit, cx| cx.quit());
            bind_keys(cx);
            // 先绑快捷键再建菜单：菜单建的时候读快捷键表。
            set_app_menus(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let fixed_preview = options.fixed_preview;
            let opened = open_instrument_window(window_options(&options, cx), cx, |window, cx| {
                theme::sync_with_window(window, cx);
                cx.new(|cx| {
                    Editor::new(
                        renderer,
                        frames,
                        thumb_renderer,
                        thumb_rx,
                        library,
                        max_photo_dimension,
                        fixed_preview,
                        window,
                        cx,
                    )
                })
            });
            let (window, editor) = match opened {
                Ok(opened) => opened,
                Err(error) => {
                    log::error!("打开主窗口失败: {error:#}");
                    cx.quit();
                    return;
                }
            };
            route_editor_actions(window, editor.downgrade(), cx);
            cx.activate(true);

            // 监听后台自动更新状态变更，及时刷新顶栏提示灯与设置页。
            let editor_for_updates = editor.downgrade();
            cx.spawn(async move |cx| {
                while update_rx.recv().await.is_ok() {
                    cx.update(|cx| {
                        let _ = editor_for_updates
                            .update(cx, |editor, cx| editor.notify_update_state(cx));
                    });
                }
            })
            .detach();

            // 仅在非基准测试模式且用户开启「自动检查更新」时，延迟 3 秒静默检查并自动下载新版本（PRV-01）。
            if options.fixed_preview.is_none() && settings.auto_check_updates {
                let startup_updater = updater.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(3))
                        .await;
                    startup_updater.check_for_updates(true, true);
                })
                .detach();
            }

            if let Some(path) = options.open.clone() {
                let _ = window.update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.open_path(path, window, cx))
                });
            }

            #[cfg(feature = "bench")]
            if let Some(config) = options.bench {
                crate::bench::start(config, gpu_description, window, editor, cx);
            }
            #[cfg(not(feature = "bench"))]
            let _ = gpu_description;
        });
    Ok(())
}

/// 建应用菜单（界面语言切换后再调用一次刷新菜单文字）。要在绑快捷键之后调用：菜单建的时候读快捷键表。
pub fn set_app_menus(cx: &mut App) {
    cx.set_menus([
        Menu {
            name: "Komo".into(),
            items: vec![
                MenuItem::action(t!("menu.app_about"), About),
                MenuItem::action(t!("command.visit_website"), OpenWebsite),
                MenuItem::separator(),
                MenuItem::action(t!("menu.app_settings"), OpenSettings),
                MenuItem::separator(),
                MenuItem::action(t!("menu.app_quit"), Quit),
            ],
            disabled: false,
        },
        Menu {
            name: t!("menu.file").into(),
            items: vec![
                MenuItem::action(t!("command.open"), Open),
                MenuItem::action(t!("command.export"), Export),
            ],
            disabled: false,
        },
        Menu {
            name: t!("menu.edit").into(),
            items: vec![
                MenuItem::action(t!("command.undo"), Undo),
                MenuItem::action(t!("command.redo"), Redo),
                MenuItem::separator(),
                MenuItem::action(t!("command.copy_settings"), CopySettings),
                MenuItem::action(t!("command.paste_settings"), PasteSettings),
                MenuItem::separator(),
                MenuItem::action(t!("command.crop"), ToggleCrop),
                MenuItem::separator(),
                MenuItem::action(t!("command.reset_all"), ResetAll),
            ],
            disabled: false,
        },
        Menu {
            name: t!("menu.view").into(),
            items: vec![
                MenuItem::action(t!("command.toggle_sidebar"), ToggleSidebar),
                MenuItem::action(t!("command.toggle_filmstrip"), ToggleFilmstrip),
                MenuItem::action(t!("command.toggle_inspector"), ToggleInspector),
                MenuItem::action(t!("command.toggle_all_panels"), ToggleAllPanels),
                MenuItem::separator(),
                MenuItem::action(t!("command.prev_photo"), PrevPhoto),
                MenuItem::action(t!("command.next_photo"), NextPhoto),
                MenuItem::separator(),
                MenuItem::action(t!("command.zoom_fit"), ZoomFit),
                MenuItem::action(t!("command.zoom_toggle_menu"), ToggleZoom),
                MenuItem::action(t!("command.zoom_in"), ZoomIn),
                MenuItem::action(t!("command.zoom_out"), ZoomOut),
            ],
            disabled: false,
        },
    ]);
}

fn bind_keys(cx: &mut App) {
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-shift-b", ToggleFilmstrip, None),
            KeyBinding::new("cmd-alt-b", ToggleInspector, None),
            KeyBinding::new("cmd-o", Open, None),
            KeyBinding::new("cmd-e", Export, None),
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("cmd-shift-z", Redo, None),
            KeyBinding::new("cmd-shift-c", CopySettings, None),
            KeyBinding::new("cmd-shift-v", PasteSettings, None),
            KeyBinding::new("cmd-shift-r", ResetAll, None),
            KeyBinding::new("cmd-0", ZoomFit, None),
            KeyBinding::new("cmd-1", ToggleZoom, None),
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd-+", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("ctrl-b", ToggleSidebar, None),
            KeyBinding::new("ctrl-shift-b", ToggleFilmstrip, None),
            KeyBinding::new("ctrl-alt-b", ToggleInspector, None),
            KeyBinding::new("ctrl-o", Open, None),
            KeyBinding::new("ctrl-e", Export, None),
            KeyBinding::new("ctrl-z", Undo, None),
            KeyBinding::new("ctrl-shift-z", Redo, None),
            KeyBinding::new("ctrl-y", Redo, None),
            KeyBinding::new("ctrl-shift-c", CopySettings, None),
            KeyBinding::new("ctrl-shift-v", PasteSettings, None),
            KeyBinding::new("ctrl-shift-r", ResetAll, None),
            KeyBinding::new("ctrl-0", ZoomFit, None),
            KeyBinding::new("ctrl-1", ToggleZoom, None),
            KeyBinding::new("ctrl-=", ZoomIn, None),
            KeyBinding::new("ctrl-+", ZoomIn, None),
            KeyBinding::new("ctrl--", ZoomOut, None),
        ]);
    }
}

/// 打开主窗口（实体哑光金属机身，不启用透明磨砂层，杜绝桌面壁纸透色与多余合成开销）。
fn open_instrument_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> Result<(AnyWindowHandle, Entity<V>)> {
    let mut built = None;
    let window = cx.open_window(options, |window, cx| {
        let view = build(window, cx);
        built = Some(view.clone());
        cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
    })?;
    Ok((
        window.into(),
        built.expect("open_instrument_window ran its build closure"),
    ))
}

/// 打开、导出、撤销、重做、拷贝/粘贴参数、视图切换、侧栏与设置交给编辑器。在应用一级注册：
/// 不管焦点在哪（包括还没有焦点时），菜单和快捷键都能用。数值框有焦点时，它自己的撤销快捷键
/// （上下文更具体）先生效，撤销的是框里的文字。
fn route_editor_actions(window: AnyWindowHandle, editor: WeakEntity<Editor>, cx: &mut App) {
    fn route<A: Action>(
        window: AnyWindowHandle,
        editor: WeakEntity<Editor>,
        handle: fn(&mut Editor, &mut Window, &mut Context<Editor>),
        cx: &mut App,
    ) {
        cx.on_action(move |_: &A, cx| {
            let _ = window.update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| handle(editor, window, cx))
            });
        });
    }
    route::<About>(window, editor.clone(), Editor::open_about, cx);
    route::<OpenWebsite>(window, editor.clone(), Editor::open_website, cx);
    route::<OpenSettings>(window, editor.clone(), Editor::toggle_settings, cx);
    route::<ToggleSidebar>(window, editor.clone(), Editor::toggle_sidebar, cx);
    route::<ToggleFilmstrip>(window, editor.clone(), Editor::toggle_filmstrip, cx);
    route::<ToggleInspector>(window, editor.clone(), Editor::toggle_inspector, cx);
    route::<ToggleAllPanels>(
        window,
        editor.clone(),
        Editor::toggle_all_panels_shift_tab,
        cx,
    );
    route::<Open>(window, editor.clone(), Editor::open_dialog, cx);
    route::<Export>(window, editor.clone(), Editor::open_export, cx);
    route::<Undo>(window, editor.clone(), Editor::undo, cx);
    route::<Redo>(window, editor.clone(), Editor::redo, cx);
    route::<CopySettings>(window, editor.clone(), Editor::copy_settings, cx);
    route::<PasteSettings>(window, editor.clone(), Editor::paste_settings, cx);
    route::<ToggleCrop>(window, editor.clone(), Editor::toggle_crop_mode, cx);
    route::<ResetAll>(window, editor.clone(), Editor::reset_all, cx);
    route::<PrevPhoto>(window, editor.clone(), Editor::prev_photo, cx);
    route::<NextPhoto>(window, editor.clone(), Editor::next_photo, cx);
    route::<ZoomFit>(window, editor.clone(), Editor::zoom_fit, cx);
    route::<ToggleZoom>(window, editor.clone(), Editor::toggle_zoom, cx);
    route::<ZoomIn>(window, editor.clone(), Editor::zoom_in, cx);
    route::<ZoomOut>(window, editor, Editor::zoom_out, cx);
}

/// 默认窗口尺寸：大屏上 1920×1200，放不下时铺到可用区域（菜单栏、程序坞之外）只留一圈边。
fn default_window_size(cx: &App) -> Size<Pixels> {
    let target = size(px(1920.0), px(1200.0));
    let margin = size(px(48.0), px(32.0));
    cx.primary_display()
        .map_or(target, |display| {
            target.min(&(display.visible_bounds().size - margin))
        })
        .max(&MIN_WINDOW_SIZE)
}

fn window_options(options: &RunOptions, cx: &App) -> WindowOptions {
    // 窗口打开前不知道缩放比例和 rem；按 2 倍屏、16 px 估算，基准测试开始时会按实际尺寸校正。
    let content = match options.fixed_preview {
        Some((width, height)) => size(
            px(width as f32 / 2.0 + CHROME_EXTRA_WIDTH_REMS * 16.0),
            px(height as f32 / 2.0 + CHROME_EXTRA_HEIGHT_REMS * 16.0),
        ),
        None => default_window_size(cx),
    };
    let defaults = TitleBar::window_options();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, content, cx))),
        titlebar: Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            // 12 px 高的 macOS 红黄绿交通灯垂直居中于 40 px（2.5 rem）一体式顶栏内。
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        window_background: theme::window_background(),
        focus: true,
        show: true,
        window_min_size: Some(MIN_WINDOW_SIZE),
        // 窗口图层的色彩空间要和预览编码的一致（COL-01）：macOS 上都是 Display P3。
        use_display_p3: preview::USE_DISPLAY_P3,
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
