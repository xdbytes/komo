//! 编辑器：主窗口的悬浮磨砂暗房工作台（规格见 `docs/design/desktop-ui.md`）。
//!
//! - 一体式透明顶栏（`TitleBar`）：左区侧栏开关/品牌徽标/文档与配方身份/打开，中区悬浮胶囊模式切换
//!   （预览 / 试条 / 对比），右区撤销/重做、导出与关于。
//! - 左侧文件浏览器浮卡（可折叠，⌘B / Ctrl+B）：等高 38 px 页头（上级目录/选文件夹/刷新）、
//!   受支持照片与子目录列表（含 `.spektrum` 参数指示点），以及停靠在**左下角**的「设置」入口。
//! - 中间主舞台浮卡：等高 38 px 页头（尺寸与状态徽标、适应/100% 胶囊切换）、后台导出内嵌进度条
//!   （OUT-01），以及中性画廊/暗房衬底上的预览、试条、胶片对比网格、空状态或实时「设置」页。
//! - 右侧参数工坊浮卡（SIM-03，D-29、D-35、D-36）：等高页头（含拷贝/粘贴参数快捷按钮），
//!   主体为「预设」「负片」「印放」三张圆角分组内卡。
//!
//! 参数的值归编辑器（[`Document`] 里的撤销历史，UX-03）：拖动滑块时拿临时值去渲染
//! （`Phase::Interactive`），松手才记一步，发补全请求（`Phase::Settled`）。
//! 参数自动存进照片的附属文件（UX-07，`crate::sidecar`）。

mod about;
mod browser;
mod darkroom;
mod document;
mod export_dialog;
mod param;
mod settings_page;
mod stock;

use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::edit::{self, EditState, FileError};
use spektrum_core::export_encode::ExportSpace;
use spektrum_core::film::{FilmLibrary, StockKind};
use spektrum_core::schedule::{Phase, RequestClock};

use crate::assets::{brand_icon_large, brand_icon_small, studio_icon};
use crate::export::{self, ExportFormat, ExportOutcome, ExportProgress, ExportRequest};
use crate::photo::{ColorSource, ImportError, Photo};
use crate::presets::{PresetEntry, PresetStore};
use crate::preview::{
    FrameReceiver, PreviewPane, PreviewRenderer, THUMBNAIL_MAX_SIDE, ThumbnailBatch,
    ThumbnailReceiver, ThumbnailRenderer, ZoomChanged, ZoomMode, compute_auto_exposure,
};
use crate::settings::AppSettings;
use crate::sidecar::{LoadError, Sidecar, Target};
use crate::theme::{
    self, INSPECTOR_WIDTH_REMS, PANE_HEADER_HEIGHT_REMS, SHELL_GAP_REMS, SIDEBAR_WIDTH_REMS,
    StudioTokens, TITLEBAR_HEIGHT_REMS,
};
use crate::ui::{GlassStyleExt as _, GlassSurface, GlassTier};
use browser::{
    BrowserEntry, QuickFolder, QuickFolderKind, folder_display_name, quick_access_folders,
    scan_directory,
};
use darkroom::{
    COMPARE_MAX, COMPARE_MIN, CompareTarget, CompareVariant, StripConfig, StripCount,
    StripDimension, StripVariant, ViewMode, available_compare_stocks, build_compare_variants,
    build_strip_variants, default_compare_selection, render_thumb_canvas, toggle_compare_id,
};
use document::Document;
use export_dialog::{ExportDialogState, ensure_extension, suggested_filename};
#[cfg(feature = "bench")]
pub use param::slider_scalar;
use param::{FilterAccent, ParamControl, ParamEvent, ParamSpec};
use settings_page::{SettingsPage, SettingsPageEvent};
use stock::{PrintMediaChoices, StockChoice, StockChoices};

actions!(
    spektrum,
    [
        About,
        OpenSettings,
        ToggleSidebar,
        Open,
        Export,
        Undo,
        Redo,
        CopySettings,
        PasteSettings,
        ToggleZoom,
        ToggleTestStrip,
        ToggleFilmCompare
    ]
);

/// 面板上的数值参数（SIM-03，D-29、D-35；范围和单位见胶片模型规格第 1.5、13.2、19 节）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
    NegativeExposure,
    Halation,
    Dir,
    Grain,
    PrintExposure,
    Cyan,
    Magenta,
    Yellow,
}

impl Param {
    const ALL: [Self; 8] = [
        Self::NegativeExposure,
        Self::Halation,
        Self::Dir,
        Self::Grain,
        Self::PrintExposure,
        Self::Cyan,
        Self::Magenta,
        Self::Yellow,
    ];

    fn spec(self) -> ParamSpec {
        match self {
            Self::NegativeExposure => param::NEGATIVE_EXPOSURE,
            Self::Halation | Self::Dir | Self::Grain => param::EFFECT,
            Self::PrintExposure => param::PRINT_EXPOSURE,
            Self::Cyan | Self::Magenta | Self::Yellow => param::FILTER,
        }
    }

    /// 面板上显示的名字：所在的一节已经说明了是负片还是印放。
    fn label(self) -> SharedString {
        match self {
            Self::NegativeExposure | Self::PrintExposure => t!("inspector.exposure"),
            Self::Halation => t!("inspector.halation"),
            Self::Dir => t!("inspector.dir"),
            Self::Grain => t!("inspector.grain"),
            Self::Cyan => t!("inspector.cyan"),
            Self::Magenta => t!("inspector.magenta"),
            Self::Yellow => t!("inspector.yellow"),
        }
        .into()
    }

    /// 读屏软件念的名字：脱离了所在的一节也说得清。
    fn accessibility_label(self) -> SharedString {
        match self {
            Self::NegativeExposure => t!("inspector.negative_exposure"),
            Self::Halation => t!("inspector.halation_strength"),
            Self::Dir => t!("inspector.dir_strength"),
            Self::Grain => t!("inspector.grain_strength"),
            Self::PrintExposure => t!("inspector.print_exposure"),
            Self::Cyan => t!("inspector.cyan_filter"),
            Self::Magenta => t!("inspector.magenta_filter"),
            Self::Yellow => t!("inspector.yellow_filter"),
        }
        .into()
    }

    fn get(self, state: &EditState) -> f64 {
        match self {
            Self::NegativeExposure => state.film.exposure,
            Self::Halation => state.film.halation,
            Self::Dir => state.film.dir,
            Self::Grain => state.film.grain,
            Self::PrintExposure => state.print.exposure,
            Self::Cyan => state.print.cyan,
            Self::Magenta => state.print.magenta,
            Self::Yellow => state.print.yellow,
        }
    }

    fn set(self, state: &mut EditState, value: f64) {
        let field = match self {
            Self::NegativeExposure => &mut state.film.exposure,
            Self::Halation => &mut state.film.halation,
            Self::Dir => &mut state.film.dir,
            Self::Grain => &mut state.film.grain,
            Self::PrintExposure => &mut state.print.exposure,
            Self::Cyan => &mut state.print.cyan,
            Self::Magenta => &mut state.print.magenta,
            Self::Yellow => &mut state.print.yellow,
        };
        *field = value;
    }
}

/// 后台分块导出的运行态（不阻塞主预览，OUT-01）。
struct ActiveExport {
    file_name: SharedString,
    progress: Option<ExportProgress>,
    cancel_clock: RequestClock,
    _task: Task<()>,
}

enum ExportEvent {
    Progress(ExportProgress),
    Finished(Result<ExportOutcome, String>),
}

pub struct Editor {
    document: Option<Document>,
    /// 正在打开（解码）的文件。
    opening: Option<PathBuf>,
    /// 原图宽高的上限（GPU 纹理上限），超过就打不开。
    max_photo_dimension: u32,
    preview: Entity<PreviewPane>,
    /// 数值参数的控件，按 [`Param::ALL`] 的顺序。
    params: Vec<(Param, Entity<ParamControl>)>,
    /// 胶片（负片）与分组印放介质的下拉选择。
    negative: Entity<SelectState<StockChoices>>,
    paper: Entity<SelectState<PrintMediaChoices>>,
    /// 预设存储、列表与下拉选择（UX-04）。
    preset_store: Option<PresetStore>,
    presets: Vec<PresetEntry>,
    selected_preset: Option<String>,
    preset_select: Entity<SelectState<Vec<SharedString>>>,
    /// 全部胶片包。
    library: Arc<FilmLibrary>,
    /// 批量缩略图渲染器与试条 / 胶片对比视图状态（UX-05）。
    thumb_renderer: ThumbnailRenderer,
    view_mode: ViewMode,
    strip_config: StripConfig,
    strip_variants: Vec<StripVariant>,
    compare_target: CompareTarget,
    compare_selected: Vec<String>,
    compare_variants: Vec<CompareVariant>,
    thumb_batch_id: u64,
    thumb_images: Vec<Option<Arc<RenderImage>>>,
    /// 换批或退出暗房网格时暂存待 `window.drop_image` 释放的图集图片，防止显存图集泄漏。
    stale_thumb_images: Vec<Arc<RenderImage>>,
    /// 导出对话框保留的选项状态与后台导出任务（OUT-01）。
    export_options: Entity<ExportDialogState>,
    active_export: Option<ActiveExport>,
    /// 预览区固定为这个物理像素尺寸（基准测试用）；`None` 时预览区填满剩下的地方。
    fixed_preview: Option<(u32, u32)>,
    /// 左侧文件浏览器栏展开状态与浏览目录数据。
    sidebar_open: bool,
    browser_dir: Option<PathBuf>,
    browser_entries: Vec<BrowserEntry>,
    browser_error: Option<String>,
    quick_folders: Vec<QuickFolder>,
    /// 应用通用设置页状态与视图实体（入口停靠在左下角，⌘, / Ctrl+, 亦可随时呼出）。
    show_settings: bool,
    settings_page: Entity<SettingsPage>,
    _prompt: Option<Task<()>>,
    _folder_prompt: Option<Task<()>>,
    _export_prompt: Option<Task<()>>,
    _decode: Option<Task<()>>,
    auto_exposure_task: Option<Task<()>>,
    _thumb_dispatch: Option<Task<()>>,
    _thumb_receive: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        renderer: PreviewRenderer,
        frames: FrameReceiver,
        thumb_renderer: ThumbnailRenderer,
        thumb_rx: ThumbnailReceiver,
        library: Arc<FilmLibrary>,
        max_photo_dimension: u32,
        fixed_preview: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let preview = cx.new(|cx| PreviewPane::new(renderer, frames, cx));
        let mut subscriptions = vec![
            window.observe_window_appearance(|window, cx| {
                theme::sync_with_window(window, cx);
            }),
            cx.subscribe(&preview, |_, _, _: &ZoomChanged, cx| cx.notify()),
        ];
        let params = Param::ALL
            .into_iter()
            .map(|param| {
                let control = cx.new(|cx| {
                    let ctrl = ParamControl::new(
                        param.spec(),
                        param.label(),
                        param.accessibility_label(),
                        window,
                        cx,
                    );
                    match param {
                        Param::NegativeExposure => ctrl.with_action(
                            "auto-exposure",
                            t!("inspector.auto_exposure"),
                            t!("inspector.auto_exposure_tooltip"),
                        ),
                        Param::Cyan => ctrl.with_accent(FilterAccent::Cyan),
                        Param::Magenta => ctrl.with_accent(FilterAccent::Magenta),
                        Param::Yellow => ctrl.with_accent(FilterAccent::Yellow),
                        _ => ctrl,
                    }
                });
                subscriptions.push(cx.subscribe_in(
                    &control,
                    window,
                    move |this, _, event: &ParamEvent, window, cx| {
                        this.on_param(param, *event, window, cx)
                    },
                ));
                (param, control)
            })
            .collect();

        // 没有照片时也显示默认的一对（不能选）。
        let defaults = EditState::default();
        let negative_choices = StockChoice::list_negatives(&library);
        let negative_selected = StockChoice::position(&negative_choices, &defaults.film.stock);
        let negative =
            cx.new(|cx| SelectState::new(negative_choices, negative_selected, window, cx));

        let paper_choices = StockChoice::list_print_media(&library);
        let paper_selected =
            StockChoice::print_media_position(&paper_choices, &defaults.print.paper);
        let paper = cx.new(|cx| SelectState::new(paper_choices, paper_selected, window, cx));

        subscriptions.push(cx.subscribe_in(
            &negative,
            window,
            |this, _, event: &SelectEvent<StockChoices>, window, cx| {
                let SelectEvent::Confirm(Some(id)) = event else {
                    return;
                };
                this.on_stock(StockKind::Negative, id.to_string(), window, cx);
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &paper,
            window,
            |this, _, event: &SelectEvent<PrintMediaChoices>, window, cx| {
                let SelectEvent::Confirm(Some(id)) = event else {
                    return;
                };
                this.on_stock(StockKind::Paper, id.to_string(), window, cx);
            },
        ));

        let preset_store = PresetStore::default_store();
        let presets = preset_store
            .as_ref()
            .map(PresetStore::list)
            .unwrap_or_default();
        let preset_names: Vec<SharedString> = presets
            .iter()
            .map(|entry| SharedString::from(entry.name.clone()))
            .collect();
        let preset_select = cx.new(|cx| SelectState::new(preset_names, None, window, cx));
        subscriptions.push(cx.subscribe_in(
            &preset_select,
            window,
            |this, _, event: &SelectEvent<Vec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(name)) = event else {
                    return;
                };
                this.apply_preset(name.as_ref(), window, cx);
            },
        ));

        let export_options = cx.new(|_| ExportDialogState::new());
        let settings_page = cx.new(|cx| SettingsPage::new(window, cx));
        subscriptions.push(cx.subscribe_in(
            &settings_page,
            window,
            |this, _, event: &SettingsPageEvent, window, cx| match *event {
                SettingsPageEvent::OpenAbout => this.open_about(window, cx),
                SettingsPageEvent::SidebarVisibilityChanged(visible) => {
                    this.sidebar_open = visible && this.fixed_preview.is_none();
                    cx.notify();
                }
            },
        ));
        let initial_sidebar = fixed_preview.is_none()
            && cx
                .try_global::<AppSettings>()
                .map(|s| s.sidebar_visible)
                .unwrap_or(true);
        let quick_folders = quick_access_folders();

        let thumb_receive = cx.spawn(async move |this, cx| {
            while let Some(ready) = thumb_rx.next().await {
                let accepted = this.update(cx, |editor, cx| {
                    if ready.batch_id != editor.thumb_batch_id {
                        editor.stale_thumb_images.push(ready.image);
                        return;
                    }
                    if let Some(slot) = editor.thumb_images.get_mut(ready.index) {
                        if let Some(prev) = slot.replace(ready.image) {
                            editor.stale_thumb_images.push(prev);
                        }
                        cx.notify();
                    } else {
                        editor.stale_thumb_images.push(ready.image);
                    }
                });
                if accepted.is_err() {
                    break;
                }
            }
        });

        window.set_window_title("Spektrum");
        Self {
            document: None,
            opening: None,
            library,
            max_photo_dimension,
            preview,
            params,
            negative,
            paper,
            preset_store,
            presets,
            selected_preset: None,
            preset_select,
            thumb_renderer,
            view_mode: ViewMode::Preview,
            strip_config: StripConfig::default(),
            strip_variants: Vec::new(),
            compare_target: CompareTarget::Film,
            compare_selected: Vec::new(),
            compare_variants: Vec::new(),
            thumb_batch_id: 0,
            thumb_images: Vec::new(),
            stale_thumb_images: Vec::new(),
            export_options,
            active_export: None,
            fixed_preview,
            sidebar_open: initial_sidebar,
            browser_dir: None,
            browser_entries: Vec::new(),
            browser_error: None,
            quick_folders,
            show_settings: false,
            settings_page,
            _prompt: None,
            _folder_prompt: None,
            _export_prompt: None,
            _decode: None,
            auto_exposure_task: None,
            _thumb_dispatch: None,
            _thumb_receive: thumb_receive,
            _subscriptions: subscriptions,
        }
    }

    fn control(&self, param: Param) -> &Entity<ParamControl> {
        &self
            .params
            .iter()
            .find(|(p, _)| *p == param)
            .expect("每个参数都有控件")
            .1
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn preview(&self) -> &Entity<PreviewPane> {
        &self.preview
    }

    /// 负片曝光的滑块（基准测试拖它）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn exposure_slider(&self, cx: &App) -> Entity<gpui_kit::component::slider::SliderState> {
        self.control(Param::NegativeExposure)
            .read(cx)
            .slider()
            .clone()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn exposure_slider_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        self.control(Param::NegativeExposure)
            .read(cx)
            .slider_bounds()
    }

    /// 印放曝光的滑块（基准测试 `--target print` 拖它，检验负片结果缓存）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn print_exposure_slider(
        &self,
        cx: &App,
    ) -> Entity<gpui_kit::component::slider::SliderState> {
        self.control(Param::PrintExposure).read(cx).slider().clone()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn print_exposure_slider_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        self.control(Param::PrintExposure).read(cx).slider_bounds()
    }

    /// 打开「关于 Spektrum」弹窗（SIM-06）。
    pub fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        about::open_about_dialog(self.library.clone(), window, cx);
    }

    /// 展开或折叠左侧文件浏览器栏（⌘B / Ctrl+B），并持久化偏好。
    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.sidebar_visible = self.sidebar_open;
        cx.set_global(settings);
        settings.save();
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    /// 切换通用设置页面（左下角入口与 ⌘, / Ctrl+,）。
    pub fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings = !self.show_settings;
        if self.show_settings {
            self.settings_page
                .update(cx, |page, cx| page.sync_from_global(window, cx));
        }
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.show_settings {
            self.show_settings = false;
            cx.notify();
        }
    }

    /// 打开系统文件夹选择器以在左侧文件栏浏览。
    fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("browser.choose_folder_button").into()),
        });
        self._folder_prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let dir = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::error!("打开文件夹对话框出错: {error:#}");
                    None
                }
            };
            if let Some(dir) = dir {
                let _ = this.update_in(cx, |this, _, cx| this.open_browser_dir(dir, cx));
            }
        }));
    }

    fn open_browser_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        match scan_directory(&dir) {
            Ok(entries) => {
                self.browser_dir = Some(dir);
                self.browser_entries = entries;
                self.browser_error = None;
            }
            Err(error) => {
                log::warn!("读取文件夹 {} 失败：{error}", dir.display());
                self.browser_dir = Some(dir);
                self.browser_entries.clear();
                self.browser_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    fn navigate_browser_up(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self
            .browser_dir
            .as_ref()
            .and_then(|dir| dir.parent().map(PathBuf::from))
        else {
            return;
        };
        self.open_browser_dir(parent, cx);
    }

    fn refresh_browser(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = self.browser_dir.clone() {
            self.open_browser_dir(dir, cx);
        } else {
            self.quick_folders = quick_access_folders();
            cx.notify();
        }
    }

    /// 弹出系统的打开对话框，选好以后打开。正在打开别的照片时什么也不做。
    pub fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("command.open_dialog_button").into()),
        });
        self._prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let path = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::error!("打开对话框出错: {error:#}");
                    None
                }
            };
            if let Some(path) = path {
                let _ = this.update_in(cx, |this, window, cx| this.open_path(path, window, cx));
            }
        }));
    }

    /// 在后台解码 `path`，解码好了就显示。
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings = false;
        self.opening = Some(path.clone());
        cx.notify();
        let max_dimension = self.max_photo_dimension;
        let decode = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                let photo = Photo::open(&path, max_dimension)?;
                let mut sidecar = Sidecar::for_photo(&path);
                let loaded = sidecar.load();
                Ok((photo, sidecar, loaded))
            }
        });
        self._decode = Some(cx.spawn_in(window, async move |this, cx| {
            let result = decode.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_open(path, result, window, cx)
            });
        }));
    }

    fn finish_open(
        &mut self,
        path: PathBuf,
        result: Result<Opened, ImportError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening = None;
        match result {
            Ok((photo, sidecar, loaded)) => {
                let state = match loaded {
                    Ok(state) => state.unwrap_or_default(),
                    Err(error) => {
                        log::warn!("参数文件读不了，不覆盖它: {error}");
                        window.push_notification(
                            Notification::warning(t!("editor.load_failed", reason = error))
                                .title(t!("editor.load_failed_title")),
                            cx,
                        );
                        EditState::default()
                    }
                };
                self.show_photo(photo, state, Some(sidecar), window, cx);
            }
            Err(error) => {
                log::warn!("打不开 {}: {error}", path.display());
                window.push_notification(
                    Notification::error(error.to_string())
                        .title(t!("editor.open_failed_title", name = file_name(&path))),
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// 显示一张解码好的照片，参数从默认值开始，不读写附属文件（基准测试的合成照片用）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn open_photo(&mut self, photo: Photo, window: &mut Window, cx: &mut Context<Self>) {
        self.show_photo(photo, EditState::default(), None, window, cx);
    }

    fn show_photo(
        &mut self,
        photo: Photo,
        state: EditState,
        sidecar: Option<Sidecar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_settings = false;
        self.exit_darkroom_mode(cx);
        self.auto_exposure_task = None;
        self.control(Param::NegativeExposure)
            .update(cx, |ctrl, cx| ctrl.set_action_loading(false, cx));
        self.warn_missing_stocks(&state, window, cx);
        let photo_parent = if sidecar.is_some() {
            photo
                .path
                .parent()
                .filter(|dir| dir.is_dir())
                .map(PathBuf::from)
        } else {
            None
        };
        let document = Document::new(&photo, state.clone(), sidecar);
        window.set_window_title(document.name());
        self.show_values(&state, window, cx);
        for (_, control) in &self.params {
            control.update(cx, |control, cx| control.set_disabled(false, cx));
        }
        self.selected_preset = None;
        self.preset_select
            .update(cx, |select, cx| select.set_selected_index(None, window, cx));
        self.preview
            .update(cx, |pane, cx| pane.open(photo, state, cx));
        self.document = Some(document);
        if let Some(parent) = photo_parent {
            self.open_browser_dir(parent, cx);
        } else {
            cx.notify();
        }
    }

    fn warn_missing_stocks(&self, state: &EditState, window: &mut Window, cx: &mut App) {
        let missing = self
            .library
            .resolve(&state.film.stock, &state.print.paper)
            .missing;
        if !missing.is_empty() {
            log::warn!("参数里的胶片数据找不到：{missing:?}，用默认的胶片和相纸显示");
            window.push_notification(
                Notification::warning(t!("editor.missing_film_data", ids = missing.join("、")))
                    .title(t!("editor.missing_film_data_title")),
                cx,
            );
        }
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.document.as_mut().and_then(|d| d.undo().cloned()) else {
            return;
        };
        self.show_committed(state, window, cx);
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.document.as_mut().and_then(|d| d.redo().cloned()) else {
            return;
        };
        self.show_committed(state, window, cx);
    }

    /// 撤销、重做以后：控件和预览都换成记下来的值，存进附属文件。
    fn show_committed(&mut self, state: EditState, window: &mut Window, cx: &mut Context<Self>) {
        self.show_values(&state, window, cx);
        self.preview
            .update(cx, |pane, _| pane.show(state, Phase::Settled));
        self.save(window, cx);
        self.refresh_darkroom_if_active(cx);
        cx.notify();
    }

    /// 把记下来的参数存进附属文件。存不下来时只提示一次（每张照片），免得每拖一下就弹一次。
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let doc_path = document.path().to_path_buf();
        let Err(error) = document.save() else {
            if let Some(entry) = self.browser_entries.iter_mut().find(|e| e.path == doc_path) {
                entry.has_sidecar = true;
            }
            return;
        };
        log::warn!("参数存不下来: {error}");
        if document.mark_save_failure_reported() {
            window.push_notification(
                Notification::error(t!("editor.save_failed", reason = error))
                    .title(t!("editor.save_failed_title")),
                cx,
            );
        }
    }

    /// 控件显示 `state` 里的值（不发事件）。
    fn show_values(&self, state: &EditState, window: &mut Window, cx: &mut Context<Self>) {
        for (param, control) in &self.params {
            let value = param.get(state);
            control.update(cx, |control, cx| control.set_value(value, window, cx));
        }
        let neg_id = SharedString::from(state.film.stock.clone());
        self.negative.update(cx, |select, cx| {
            select.set_selected_value(&neg_id, window, cx)
        });
        let paper_id = SharedString::from(state.print.paper.clone());
        self.paper.update(cx, |select, cx| {
            select.set_selected_value(&paper_id, window, cx)
        });
    }

    fn on_param(
        &mut self,
        param: Param,
        event: ParamEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event == ParamEvent::Action {
            if param == Param::NegativeExposure {
                self.run_auto_exposure(window, cx);
            }
            return;
        }
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        match event {
            ParamEvent::Preview(value) => {
                param.set(&mut state, value);
                self.preview
                    .update(cx, |pane, _| pane.show(state, Phase::Interactive));
            }
            ParamEvent::Commit(value) => {
                param.set(&mut state, value);
                self.commit(state, window, cx);
            }
            ParamEvent::Action => {}
        }
    }

    /// 手动「自动测光」（SIM-03，D-36）：调用引擎 `film::auto_exposure_rgba32f` 填入负片曝光并记一步撤销。
    fn run_auto_exposure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() || self.auto_exposure_task.is_some() {
            return;
        }
        let (photo_id, gpu, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.gpu(), pane.uploaded_waiter())
        };
        self.control(Param::NegativeExposure)
            .update(cx, |ctrl, cx| ctrl.set_action_loading(true, cx));

        let compute = cx.background_executor().spawn(async move {
            let Some(uploaded) = waiter.wait(photo_id) else {
                return Ok(None);
            };
            compute_auto_exposure(&gpu, &uploaded).map(Some)
        });

        self.auto_exposure_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = compute.await;
            let _ = this.update_in(cx, |editor, window, cx| {
                editor.auto_exposure_task = None;
                editor
                    .control(Param::NegativeExposure)
                    .update(cx, |ctrl, cx| ctrl.set_action_loading(false, cx));
                if editor.preview.read(cx).photo_id() != Some(photo_id) {
                    return;
                }
                match result {
                    Ok(Some(raw_ev)) => {
                        let ev = param::NEGATIVE_EXPOSURE.snap(raw_ev);
                        let Some(document) = &editor.document else {
                            return;
                        };
                        let mut state = document.state().clone();
                        state.film.exposure = ev;
                        editor.show_values(&state, window, cx);
                        editor.commit(state, window, cx);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::error!("自动测光失败：{error:#}");
                        window.push_notification(
                            Notification::error(t!("editor.auto_exposure_failed", detail = error))
                                .title(t!("editor.auto_exposure_failed_title")),
                            cx,
                        );
                    }
                }
            });
        }));
    }

    /// 换胶片或印放介质：记一步。换的时候渲染线程要重新建表（规格第 7.1 节，约 0.1 s）。
    fn on_stock(
        &mut self,
        kind: StockKind,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        match kind {
            StockKind::Negative => state.film.stock = id,
            StockKind::Paper | StockKind::PrintFilm => state.print.paper = id,
        }
        self.commit(state, window, cx);
    }

    /// 记一步、发补全请求、存进附属文件（值没变时只发请求，补上拖动中的临时值）。
    fn commit(&mut self, state: EditState, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let changed = document.commit(state.clone());
        self.preview
            .update(cx, |pane, _| pane.show(state, Phase::Settled));
        if changed {
            self.save(window, cx);
            self.refresh_darkroom_if_active(cx);
        }
        cx.notify();
    }

    /// 切换适应视口 ↔ 100% 预览（UX-06）。
    pub fn toggle_zoom(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.show_settings = false;
        if self.view_mode != ViewMode::Preview {
            self.exit_darkroom_mode(cx);
        }
        self.preview.update(cx, |pane, cx| pane.toggle_zoom(cx));
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 剪贴板复制 / 粘贴参数（UX-04，⌘⇧C / ⌘⇧V）
    // -----------------------------------------------------------------------

    pub fn copy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        match edit::to_toml(document.state(), env!("CARGO_PKG_VERSION")) {
            Ok(toml) => {
                cx.write_to_clipboard(ClipboardItem::new_string(toml));
                window.push_notification(Notification::info(t!("clipboard.copied")), cx);
            }
            Err(error) => {
                log::error!("序列化参数到剪贴板失败：{error}");
                window.push_notification(
                    Notification::error(error.to_string()).title(t!("clipboard.copy_failed_title")),
                    cx,
                );
            }
        }
    }

    pub fn paste_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|s| !s.trim().is_empty())
        else {
            window.push_notification(
                Notification::warning(t!("clipboard.empty"))
                    .title(t!("clipboard.paste_failed_title")),
                cx,
            );
            return;
        };
        match edit::from_toml(&text) {
            Ok(loaded) => {
                self.warn_missing_stocks(&loaded.state, window, cx);
                self.show_values(&loaded.state, window, cx);
                self.commit(loaded.state, window, cx);
                window.push_notification(Notification::info(t!("clipboard.pasted")), cx);
            }
            Err(FileError::NewerFormat { found }) => {
                window.push_notification(
                    Notification::warning(t!(
                        "clipboard.newer",
                        found = found,
                        supported = edit::FORMAT_VERSION
                    ))
                    .title(t!("clipboard.paste_failed_title")),
                    cx,
                );
            }
            Err(error) => {
                window.push_notification(
                    Notification::warning(t!("clipboard.invalid", detail = error))
                        .title(t!("clipboard.paste_failed_title")),
                    cx,
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // 预设管理（UX-04：<用户目录>/Presets/*.spektrum）
    // -----------------------------------------------------------------------

    fn refresh_presets(
        &mut self,
        select_name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.presets = self
            .preset_store
            .as_ref()
            .map(PresetStore::list)
            .unwrap_or_default();
        let names: Vec<SharedString> = self
            .presets
            .iter()
            .map(|entry| SharedString::from(entry.name.clone()))
            .collect();
        self.selected_preset = select_name.map(str::to_owned);
        self.preset_select.update(cx, |select, cx| {
            select.set_items(names, window, cx);
            if let Some(name) = select_name {
                let target = SharedString::from(name.to_owned());
                select.set_selected_value(&target, window, cx);
            } else {
                select.set_selected_index(None, window, cx);
            }
        });
        cx.notify();
    }

    fn apply_preset(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let Some(store) = &self.preset_store else {
            return;
        };
        match store.load(name) {
            Ok(state) => {
                self.selected_preset = Some(name.to_string());
                self.warn_missing_stocks(&state, window, cx);
                self.show_values(&state, window, cx);
                self.commit(state, window, cx);
            }
            Err(error) => {
                log::warn!("读取预设 {name} 失败：{error}");
                window.push_notification(
                    Notification::error(error.to_string()).title(t!("preset.load_failed_title")),
                    cx,
                );
            }
        }
    }

    fn open_save_preset_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let Some(store) = self.preset_store.clone() else {
            window.push_notification(
                Notification::error(t!("preset_error.no_user_dir"))
                    .title(t!("preset.save_failed_title")),
                cx,
            );
            return;
        };
        let state_to_save = document.state().clone();
        let initial_name = self.selected_preset.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("preset.save_name_placeholder"))
                .default_value(initial_name)
        });
        let initial_focus = Cell::new(true);
        let editor = cx.entity().downgrade();

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let theme = cx.theme();
            let raw_name = input.read(cx).value().to_string();
            let trimmed = raw_name.trim();
            let will_overwrite = !trimmed.is_empty() && store.exists(trimmed);
            let can_save = PresetStore::validate_name(trimmed).is_ok();

            let input_submit = input.clone();
            let store_submit = store.clone();
            let state_submit = state_to_save.clone();
            let editor_submit = editor.clone();

            let body = v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_2()
                        .child(Label::new(t!("preset.save_name_label")))
                        .child(Input::new(&input).small()),
                )
                .when(will_overwrite, |col| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(theme.warning)
                            .child(t!("preset.save_overwrite_hint", name = trimmed)),
                    )
                });

            dialog
                .title(t!("preset.save_dialog_title"))
                .width(px(400.0))
                .child(body)
                .footer(
                    DialogFooter::new()
                        .child(
                            DialogClose::new()
                                .trigger(|button| button.small().label(t!("command.cancel"))),
                        )
                        .child(
                            Button::new("preset-save-confirm")
                                .primary()
                                .small()
                                .disabled(!can_save)
                                .label(if will_overwrite {
                                    t!("preset.save_overwrite_button")
                                } else {
                                    t!("preset.save_confirm_button")
                                })
                                .on_click(move |_, window, cx| {
                                    let name = input_submit.read(cx).value().to_string();
                                    match store_submit.save(&name, &state_submit, true) {
                                        Ok(_) => {
                                            let clean =
                                                PresetStore::validate_name(&name).unwrap_or(name);
                                            window.close_dialog(cx);
                                            let _ = editor_submit.update(cx, |this, cx| {
                                                this.refresh_presets(Some(&clean), window, cx);
                                            });
                                            window.push_notification(
                                                Notification::info(t!(
                                                    "preset.saved",
                                                    name = clean
                                                )),
                                                cx,
                                            );
                                        }
                                        Err(error) => {
                                            window.push_notification(
                                                Notification::error(error.to_string())
                                                    .title(t!("preset.save_failed_title")),
                                                cx,
                                            );
                                        }
                                    }
                                }),
                        ),
                )
        });
    }

    fn confirm_delete_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(name), Some(store)) = (self.selected_preset.clone(), self.preset_store.clone())
        else {
            return;
        };
        let editor = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let name_ok = name.clone();
            let store_ok = store.clone();
            let editor_ok = editor.clone();
            alert
                .confirm()
                .title(t!("preset.delete_confirm_title", name = name))
                .description(t!("preset.delete_confirm_body", name = name))
                .ok_text(t!("command.delete"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(t!("command.cancel"))
                .on_ok(move |_, window, cx| {
                    match store_ok.delete(&name_ok) {
                        Ok(()) => {
                            let _ = editor_ok.update(cx, |this, cx| {
                                this.refresh_presets(None, window, cx);
                            });
                            window.push_notification(
                                Notification::info(t!("preset.deleted", name = name_ok)),
                                cx,
                            );
                        }
                        Err(error) => {
                            window.push_notification(
                                Notification::error(error.to_string())
                                    .title(t!("preset.delete_failed_title")),
                                cx,
                            );
                        }
                    }
                    true
                })
        });
    }

    // -----------------------------------------------------------------------
    // 试条与胶片对比（UX-05）
    // -----------------------------------------------------------------------

    pub fn toggle_test_strip(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let was_settings = self.show_settings;
        self.show_settings = false;
        if self.view_mode == ViewMode::TestStrip && !was_settings {
            self.exit_darkroom_mode(cx);
        } else {
            self.view_mode = ViewMode::TestStrip;
            self.rebuild_test_strip(cx);
        }
    }

    pub fn toggle_film_compare(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let was_settings = self.show_settings;
        self.show_settings = false;
        if self.view_mode == ViewMode::FilmCompare && !was_settings {
            self.exit_darkroom_mode(cx);
        } else {
            let state = self.document.as_ref().expect("已检查文档存在").state();
            self.compare_selected =
                default_compare_selection(&self.library, state, self.compare_target);
            self.view_mode = ViewMode::FilmCompare;
            self.rebuild_film_compare(cx);
        }
    }

    fn exit_darkroom_mode(&mut self, cx: &mut Context<Self>) {
        if self.view_mode != ViewMode::Preview {
            self.view_mode = ViewMode::Preview;
        }
        self.clear_thumbnails();
        cx.notify();
    }

    fn clear_thumbnails(&mut self) {
        self.thumb_renderer.cancel();
        self._thumb_dispatch = None;
        self.thumb_batch_id = self.thumb_batch_id.wrapping_add(1);
        for img in self.thumb_images.drain(..).flatten() {
            self.stale_thumb_images.push(img);
        }
        self.strip_variants.clear();
        self.compare_variants.clear();
    }

    fn refresh_darkroom_if_active(&mut self, cx: &mut Context<Self>) {
        match self.view_mode {
            ViewMode::Preview => {}
            ViewMode::TestStrip => self.rebuild_test_strip(cx),
            ViewMode::FilmCompare => self.rebuild_film_compare(cx),
        }
    }

    fn rebuild_test_strip(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let variants = build_strip_variants(document.state(), self.strip_config);
        let states: Vec<EditState> = variants.iter().map(|v| v.state.clone()).collect();
        self.clear_thumbnails();
        self.strip_variants = variants;
        self.dispatch_thumbnail_batch(states, cx);
    }

    fn rebuild_film_compare(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        if self.compare_selected.len() < COMPARE_MIN {
            self.compare_selected =
                default_compare_selection(&self.library, document.state(), self.compare_target);
        }
        let variants = build_compare_variants(
            &self.library,
            document.state(),
            self.compare_target,
            &self.compare_selected,
        );
        let states: Vec<EditState> = variants.iter().map(|v| v.state.clone()).collect();
        self.clear_thumbnails();
        self.compare_variants = variants;
        self.dispatch_thumbnail_batch(states, cx);
    }

    fn dispatch_thumbnail_batch(&mut self, states: Vec<EditState>, cx: &mut Context<Self>) {
        let (photo_id, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.uploaded_waiter())
        };
        let batch_id = self.thumb_batch_id;
        self.thumb_images = vec![None; states.len()];
        cx.notify();

        let wait_uploaded = cx
            .background_executor()
            .spawn(async move { waiter.wait(photo_id) });
        self._thumb_dispatch = Some(cx.spawn(async move |this, cx| {
            let Some(uploaded) = wait_uploaded.await else {
                return;
            };
            let _ = this.update(cx, |editor, _| {
                if editor.thumb_batch_id != batch_id {
                    return;
                }
                editor.thumb_renderer.submit(ThumbnailBatch {
                    batch_id,
                    uploaded,
                    max_side: THUMBNAIL_MAX_SIDE,
                    items: states,
                });
            });
        }));
    }

    fn apply_darkroom_variant(
        &mut self,
        state: EditState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view_mode = ViewMode::Preview;
        self.clear_thumbnails();
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    // -----------------------------------------------------------------------
    // 导出成品（OUT-01，独立后台线程分块渲染，不阻塞预览）
    // -----------------------------------------------------------------------

    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        if self.active_export.is_some() {
            window.push_notification(Notification::info(t!("export.already_running")), cx);
            return;
        }
        let state = document.state();
        let film_name: SharedString = self
            .library
            .get(&state.film.stock)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| state.film.stock.clone())
            .into();
        let paper_name: SharedString = self
            .library
            .get(&state.print.paper)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| state.print.paper.clone())
            .into();
        let photo_size = document.size();
        let editor = cx.entity().downgrade();

        export_dialog::open_export_dialog(
            self.export_options.clone(),
            photo_size,
            film_name,
            paper_name,
            move |format, space, window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.prompt_export_path(format, space, window, cx);
                });
            },
            window,
            cx,
        );
    }

    fn prompt_export_path(
        &mut self,
        format: ExportFormat,
        space: ExportSpace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let dir = document
            .path()
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let suggested = suggested_filename(document.path(), format);
        let save_rx = cx.prompt_for_new_path(&dir, Some(&suggested));

        self._export_prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = match save_rx.await {
                Ok(Ok(Some(path))) => Some(ensure_extension(path, format)),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::error!("导出保存对话框出错：{error:#}");
                    None
                }
            };
            if let Some(output_path) = chosen {
                let _ = this.update_in(cx, |editor, window, cx| {
                    editor.start_background_export(format, space, output_path, window, cx);
                });
            }
        }));
    }

    fn start_background_export(
        &mut self,
        format: ExportFormat,
        space: ExportSpace,
        output_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let (photo_id, gpu, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.gpu(), pane.uploaded_waiter())
        };
        let state = document.state().clone();
        let film_name = self
            .library
            .get(&state.film.stock)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| state.film.stock.clone());
        let paper_name = self
            .library
            .get(&state.print.paper)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| state.print.paper.clone());
        let out_name: SharedString = file_name(&output_path).into();
        let request = ExportRequest {
            format,
            space,
            output_path,
            state,
            film_name,
            paper_name,
            exif: document.exif().as_ref().clone(),
        };
        let library = self.library.clone();
        let cancel_clock = RequestClock::new();
        let worker_clock = cancel_clock.clone();
        let (tx, rx) = async_channel::unbounded();

        let spawn_result = std::thread::Builder::new()
            .name("spektrum-export".into())
            .spawn(move || {
                let Some(uploaded) = waiter.wait(photo_id) else {
                    let _ = tx.send_blocking(ExportEvent::Finished(Ok(ExportOutcome::Cancelled)));
                    return;
                };
                let result = export::export_photo(
                    &gpu.device,
                    &gpu.queue,
                    library,
                    uploaded.texture,
                    &uploaded.color_space,
                    &request,
                    &worker_clock,
                    |progress| {
                        let _ = tx.send_blocking(ExportEvent::Progress(progress));
                    },
                )
                .map_err(|error| format!("{error:#}"));
                let _ = tx.send_blocking(ExportEvent::Finished(result));
            });

        if let Err(error) = spawn_result {
            log::error!("启动导出线程失败：{error}");
            window.push_notification(
                Notification::error(t!("export.failed", detail = error))
                    .title(t!("export.failed_title")),
                cx,
            );
            return;
        }

        let name_done = out_name.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                match event {
                    ExportEvent::Progress(progress) => {
                        let _ = this.update(cx, |editor, cx| {
                            if let Some(active) = &mut editor.active_export {
                                active.progress = Some(progress);
                                cx.notify();
                            }
                        });
                    }
                    ExportEvent::Finished(result) => {
                        let _ = this.update_in(cx, |editor, window, cx| {
                            editor.active_export = None;
                            match result {
                                Ok(ExportOutcome::Completed) => {
                                    window.push_notification(
                                        Notification::success(t!(
                                            "export.completed",
                                            name = name_done
                                        ))
                                        .title(t!("export.completed_title")),
                                        cx,
                                    );
                                }
                                Ok(ExportOutcome::Cancelled) => {
                                    window.push_notification(
                                        Notification::info(t!("export.cancelled")),
                                        cx,
                                    );
                                }
                                Err(detail) => {
                                    log::error!("导出失败：{detail}");
                                    window.push_notification(
                                        Notification::error(t!("export.failed", detail = detail))
                                            .title(t!("export.failed_title")),
                                        cx,
                                    );
                                }
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        });

        self.active_export = Some(ActiveExport {
            file_name: out_name,
            progress: None,
            cancel_clock,
            _task: task,
        });
        cx.notify();
    }

    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = &self.active_export {
            let _ = active.cancel_clock.issue();
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // 界面渲染（悬浮磨砂暗房工作台 · docs/design/desktop-ui.md）
    // -----------------------------------------------------------------------

    /// 当前打开照片的胶片配方副标题（如 `Kodak Portra 400 → Kodak Portra Endura`）。
    fn active_recipe_subtitle(&self) -> SharedString {
        let Some(document) = &self.document else {
            return t!("editor.brand_tagline").into();
        };
        let state = document.state();
        let film = self
            .library
            .get(&state.film.stock)
            .map(|s| s.name.as_str())
            .unwrap_or(state.film.stock.as_str());
        let paper = self
            .library
            .get(&state.print.paper)
            .map(|s| s.name.as_str())
            .unwrap_or(state.print.paper.as_str());
        format!("{film} → {paper}").into()
    }

    /// 顶栏一体式透明标题栏：左区品牌/文档身份 + 中区悬浮磨砂胶囊模式切换 + 右区精炼工具簇。
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let has_photo = self.document.is_some();
        let has_undo = self.document.as_ref().is_some_and(Document::has_undo);
        let has_redo = self.document.as_ref().is_some_and(Document::has_redo);
        let exporting = self.active_export.is_some();
        let primary_title: SharedString = self
            .document
            .as_ref()
            .map(|doc| doc.name().clone())
            .unwrap_or_else(|| "Spektrum".into());
        let subtitle = self.active_recipe_subtitle();

        let sidebar_icon = if self.sidebar_open {
            IconName::PanelLeftClose
        } else {
            IconName::PanelLeftOpen
        };

        let left = h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2p5()
            .when(self.fixed_preview.is_none(), |row| {
                row.child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .xsmall()
                        .icon(sidebar_icon)
                        .accessibility_label(t!("command.toggle_sidebar"))
                        .tooltip_with_action(t!("command.toggle_sidebar"), &ToggleSidebar, None)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)),
                        ),
                )
            })
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        brand_icon_small()
                            .flex_none()
                            .size(px(22.0))
                            .rounded(px(5.0)),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .line_height(relative(1.15))
                                    .text_color(theme.foreground)
                                    .child(primary_title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(rems(0.6875))
                                    .line_height(relative(1.15))
                                    .text_color(theme.muted_foreground)
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(
                Button::new("open")
                    .ghost()
                    .xsmall()
                    .icon(IconName::FolderOpen)
                    .label(t!("command.open"))
                    .loading(self.opening.is_some())
                    .tooltip_with_action(t!("command.open_tooltip"), &Open, None)
                    .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
            );

        let center = self.render_mode_switcher(cx);

        let right = h_flex()
            .flex_1()
            .min_w_0()
            .justify_end()
            .items_center()
            .gap_1()
            .child(
                Button::new("undo")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Undo)
                    .accessibility_label(t!("command.undo"))
                    .tooltip_with_action(t!("command.undo"), &Undo, None)
                    .disabled(!has_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
            )
            .child(
                Button::new("redo")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Redo)
                    .accessibility_label(t!("command.redo"))
                    .tooltip_with_action(t!("command.redo"), &Redo, None)
                    .disabled(!has_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
            )
            .child(div().w(px(1.0)).h_3p5().mx_1().bg(tokens.pane_divider))
            .child(
                Button::new("export")
                    .map(|btn| {
                        if has_photo {
                            btn.primary()
                        } else {
                            btn.ghost()
                        }
                    })
                    .xsmall()
                    .icon(studio_icon(LucideIcon::Share).xsmall())
                    .label(t!("command.export"))
                    .loading(exporting)
                    .tooltip_with_action(t!("command.export_tooltip"), &Export, None)
                    .disabled(!has_photo || exporting)
                    .on_click(cx.listener(|this, _, window, cx| this.open_export(window, cx))),
            )
            .child(
                Button::new("about")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Info)
                    .accessibility_label(t!("command.about"))
                    .tooltip(t!("command.about"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_about(window, cx))),
            );

        TitleBar::new()
            .h(rems(TITLEBAR_HEIGHT_REMS))
            .border_b_0()
            .bg(theme.transparent)
            .child(
                h_flex()
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_between()
                    .pr_3()
                    .gap_3()
                    .child(left)
                    .child(center)
                    .child(right),
            )
    }

    /// 顶栏居中悬浮磨砂胶囊模式切换器（预览 / 试条 / 对比）。
    fn render_mode_switcher(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let has_photo = self.document.is_some();
        let mode = self.view_mode;

        let pill = |id: &'static str,
                    icon: LucideIcon,
                    label: Cow<'static, str>,
                    active: bool,
                    disabled: bool| {
            let fg = if active {
                theme.foreground
            } else {
                theme.muted_foreground
            };
            let hover_fg = theme.foreground;
            h_flex()
                .id(id)
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_full()
                .border_1()
                .text_xs()
                .font_medium()
                .text_color(fg)
                .when(active, |el| el.glass_surface(GlassTier::PillActive, cx))
                .when(!active, |el| {
                    el.border_color(theme.transparent)
                        .when(!disabled, |el| el.hover(move |s| s.text_color(hover_fg)))
                })
                .when(disabled, |el| el.opacity(0.42))
                .on_mouse_down(MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .child(studio_icon(icon).xsmall().text_color(fg))
                .child(label)
        };

        GlassSurface::pill_track()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .p(px(2.5))
            .gap_0p5()
            .child(
                pill(
                    "mode-preview",
                    LucideIcon::Image,
                    t!("command.preview"),
                    !self.show_settings && mode == ViewMode::Preview,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_settings = false;
                    this.exit_darkroom_mode(cx);
                })),
            )
            .child(
                pill(
                    "mode-test-strip",
                    LucideIcon::Grid2x2,
                    t!("command.test_strip"),
                    !self.show_settings && mode == ViewMode::TestStrip,
                    !has_photo,
                )
                .tooltip(|window, cx| {
                    Tooltip::new(SharedString::from(t!("command.test_strip_tooltip")))
                        .action(&ToggleTestStrip, None)
                        .build(window, cx)
                })
                .when(has_photo, |el| {
                    el.on_click(cx.listener(|this, _, window, cx| {
                        if this.show_settings || this.view_mode != ViewMode::TestStrip {
                            this.toggle_test_strip(window, cx);
                        }
                    }))
                }),
            )
            .child(
                pill(
                    "mode-film-compare",
                    LucideIcon::Columns2,
                    t!("command.film_compare"),
                    !self.show_settings && mode == ViewMode::FilmCompare,
                    !has_photo,
                )
                .tooltip(|window, cx| {
                    Tooltip::new(SharedString::from(t!("command.film_compare_tooltip")))
                        .action(&ToggleFilmCompare, None)
                        .build(window, cx)
                })
                .when(has_photo, |el| {
                    el.on_click(cx.listener(|this, _, window, cx| {
                        if this.show_settings || this.view_mode != ViewMode::FilmCompare {
                            this.toggle_film_compare(window, cx);
                        }
                    }))
                }),
            )
            .into_any_element()
    }

    /// 左侧文件浏览器浮卡：等高 38 px 页头 + 文件夹/受支持照片列表 + 左下角停靠「设置」入口。
    fn render_sidebar_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let hover_bg = theme.list_hover;
        let transparent = theme.transparent;
        let mono_font = theme.mono_font_family.clone();

        let current_doc_path = self.document.as_ref().map(Document::path);
        let can_go_up = self
            .browser_dir
            .as_ref()
            .and_then(|dir| dir.parent())
            .is_some();
        let header_title: SharedString = self
            .browser_dir
            .as_deref()
            .map(folder_display_name)
            .unwrap_or_else(|| t!("browser.title").into());

        let header = GlassSurface::header()
            .rounded_t(tokens.pane_inner_radius)
            .flex()
            .flex_row()
            .flex_none()
            .h(rems(PANE_HEADER_HEIGHT_REMS))
            .px_3()
            .items_center()
            .justify_between()
            .gap_1p5()
            .border_b_1()
            .border_color(tokens.pane_divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(Icon::new(IconName::Folder).xsmall().text_color(muted_fg))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_semibold()
                            .text_color(fg)
                            .child(header_title),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Button::new("browser-up")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ArrowUp)
                            .accessibility_label(t!("browser.parent_folder"))
                            .tooltip(t!("browser.parent_folder"))
                            .disabled(!can_go_up)
                            .on_click(cx.listener(|this, _, _, cx| this.navigate_browser_up(cx))),
                    )
                    .child(
                        Button::new("browser-open-folder")
                            .ghost()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .accessibility_label(t!("browser.open_folder"))
                            .tooltip(t!("browser.open_folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_folder_dialog(window, cx)
                            })),
                    )
                    .child(
                        Button::new("browser-refresh")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .accessibility_label(t!("browser.refresh"))
                            .tooltip(t!("browser.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_browser(cx))),
                    ),
            );

        let photo_count = self.browser_entries.iter().filter(|e| !e.is_dir).count();
        let body: AnyElement = if let Some(error) = &self.browser_error {
            v_flex()
                .flex_1()
                .min_h_0()
                .p_3()
                .gap_2p5()
                .items_start()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(t!("browser.read_failed", detail = error)),
                )
                .child(
                    Button::new("browser-retry-folder")
                        .outline()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .label(t!("browser.open_folder"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_folder_dialog(window, cx)),
                        ),
                )
                .into_any_element()
        } else if self.browser_dir.is_some() {
            if self.browser_entries.is_empty() {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_2p5()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::FolderOpen)
                            .size(px(20.0))
                            .text_color(muted_fg),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_center()
                            .text_color(muted_fg)
                            .child(t!("browser.empty_folder")),
                    )
                    .child(
                        Button::new("browser-empty-choose")
                            .outline()
                            .xsmall()
                            .label(t!("browser.open_folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_folder_dialog(window, cx)
                            })),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("browser-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .p_1p5()
                    .gap_0p5()
                    .overflow_y_scrollbar()
                    .children(self.browser_entries.iter().enumerate().map(|(idx, entry)| {
                        let is_active = !entry.is_dir
                            && current_doc_path.is_some_and(|p| p == entry.path.as_path());
                        let is_dir = entry.is_dir;
                        let entry_path = entry.path.clone();
                        let name = entry.name.clone();
                        let format_tag = entry.format_tag;
                        let has_sidecar = entry.has_sidecar;

                        h_flex()
                            .id(("browser-item", idx))
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .px_2()
                            .py_1p5()
                            .rounded(tokens.control_radius)
                            .border_1()
                            .when(is_active, |row| {
                                row.glass_surface(GlassTier::PillActive, cx)
                                    .rounded(tokens.control_radius)
                            })
                            .when(!is_active, |row| {
                                row.border_color(transparent).hover(move |s| s.bg(hover_bg))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if is_dir {
                                    this.open_browser_dir(entry_path.clone(), cx);
                                } else if this
                                    .document
                                    .as_ref()
                                    .is_some_and(|d| d.path() == entry_path.as_path())
                                {
                                    this.close_settings(cx);
                                } else {
                                    this.open_path(entry_path.clone(), window, cx);
                                }
                            }))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(if is_dir {
                                        Icon::new(IconName::Folder)
                                            .xsmall()
                                            .text_color(muted_fg)
                                            .into_any_element()
                                    } else {
                                        studio_icon(LucideIcon::Image)
                                            .xsmall()
                                            .text_color(if is_active { fg } else { muted_fg })
                                            .into_any_element()
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .when(is_active, |el| el.font_medium())
                                            .text_color(fg)
                                            .child(name),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .when(has_sidecar, |row| {
                                        row.child(
                                            div()
                                                .size(px(5.0))
                                                .rounded_full()
                                                .bg(tokens.modified_dot),
                                        )
                                    })
                                    .when_some(format_tag, |row, tag| {
                                        row.child(
                                            div()
                                                .font_family(mono_font.clone())
                                                .text_size(rems(0.625))
                                                .text_color(muted_fg)
                                                .child(tag),
                                        )
                                    })
                                    .when(is_dir, |row| {
                                        row.child(
                                            Icon::new(IconName::ChevronRight)
                                                .xsmall()
                                                .text_color(muted_fg),
                                        )
                                    }),
                            )
                    }))
                    .into_any_element()
            }
        } else {
            // 尚未选择目录时的精致引导与本机快捷目录列表
            v_flex()
                .id("browser-welcome-scroll")
                .flex_1()
                .min_h_0()
                .p_3()
                .gap_3()
                .overflow_y_scrollbar()
                .child(
                    GlassSurface::section()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(t!("browser.welcome_hint")),
                        )
                        .child(
                            Button::new("browser-welcome-open")
                                .outline()
                                .xsmall()
                                .icon(IconName::FolderOpen)
                                .label(t!("browser.open_folder"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_folder_dialog(window, cx)
                                })),
                        ),
                )
                .when(!self.quick_folders.is_empty(), |col| {
                    col.child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .px_1p5()
                                    .text_size(rems(0.6875))
                                    .font_semibold()
                                    .text_color(muted_fg)
                                    .child(t!("browser.quick_folders")),
                            )
                            .children(self.quick_folders.iter().enumerate().map(
                                |(idx, folder)| {
                                    let path = folder.path.clone();
                                    let label = match folder.kind {
                                        QuickFolderKind::Pictures => t!("browser.folder_pictures"),
                                        QuickFolderKind::Desktop => t!("browser.folder_desktop"),
                                        QuickFolderKind::Downloads => {
                                            t!("browser.folder_downloads")
                                        }
                                        QuickFolderKind::Home => t!("browser.folder_home"),
                                    };
                                    h_flex()
                                        .id(("quick-folder", idx))
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2()
                                        .py_1p5()
                                        .rounded(tokens.control_radius)
                                        .hover(move |s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_browser_dir(path.clone(), cx);
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .child(
                                                    Icon::new(IconName::Folder)
                                                        .xsmall()
                                                        .text_color(muted_fg),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(fg)
                                                        .child(label),
                                                ),
                                        )
                                        .child(
                                            Icon::new(IconName::ChevronRight)
                                                .xsmall()
                                                .text_color(muted_fg),
                                        )
                                },
                            )),
                    )
                })
                .into_any_element()
        };

        let settings_active = self.show_settings;
        let settings_icon_fg = if settings_active { fg } else { muted_fg };

        let footer = v_flex()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_3()
            .gap_1p5()
            .when(self.browser_dir.is_some(), |col| {
                col.child(
                    div()
                        .px_1()
                        .text_size(rems(0.6875))
                        .text_color(muted_fg)
                        .child(t!("browser.photo_count", count = photo_count)),
                )
            })
            .child(
                h_flex().items_center().child(
                    h_flex()
                        .id("sidebar-settings-entry")
                        .items_center()
                        .gap_2()
                        .px_1p5()
                        .py_1()
                        .rounded(tokens.badge_radius)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .tooltip(|window, cx| {
                            Tooltip::new(SharedString::from(t!("command.settings_tooltip")))
                                .action(&OpenSettings, None)
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_settings(window, cx)),
                        )
                        .child(
                            Icon::new(IconName::Settings)
                                .size(px(14.0))
                                .text_color(settings_icon_fg),
                        )
                        .child(
                            div()
                                .text_sm()
                                .when(settings_active, |el| el.font_semibold())
                                .when(!settings_active, |el| el.font_medium())
                                .text_color(fg)
                                .child(t!("command.settings")),
                        ),
                ),
            );

        GlassSurface::pane()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(SIDEBAR_WIDTH_REMS))
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(body)
            .child(footer)
    }

    /// 中间主舞台浮卡（毛玻璃外框 + 页头 + 后台导出内嵌进度条 + 中性不透明照片衬底/通透空状态与设置页）。
    fn render_stage_pane(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        // 仅在实际查看照片（且不在设置页）时启用 100% 不透明中性衬底；
        // 进入设置页时保持通透毛玻璃，方便实时拖动预览毛玻璃透明度变化。
        let use_opaque_mat = self.document.is_some() && !self.show_settings;
        let content_box = match self.fixed_preview {
            Some((width, height)) => {
                let scale = window.scale_factor();
                div()
                    .flex_none()
                    .w(px(width as f32 / scale))
                    .h(px(height as f32 / scale))
            }
            None => div().flex_1().min_w_0().min_h_0(),
        };

        GlassSurface::pane()
            .flex()
            .flex_col()
            .when(self.fixed_preview.is_none(), |pane| {
                pane.flex_1().min_w_0().min_h_0()
            })
            .when(self.fixed_preview.is_some(), |pane| pane.flex_none())
            .overflow_hidden()
            .child(self.render_stage_header(cx))
            .children(self.render_export_bar(cx))
            .child(
                content_box
                    .rounded_b(tokens.pane_inner_radius)
                    .when(use_opaque_mat, |el| el.bg(tokens.stage_surface))
                    .overflow_hidden()
                    .child(self.render_content(cx)),
            )
    }

    /// 主舞台浮卡 38 px 顶部毛玻璃页头（与左栏及右侧参数工坊页头严格等高对齐）。
    fn render_stage_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);

        if self.show_settings {
            return GlassSurface::header()
                .rounded_t(tokens.pane_inner_radius)
                .flex()
                .flex_row()
                .flex_none()
                .h(rems(PANE_HEADER_HEIGHT_REMS))
                .px_3p5()
                .gap_2()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(tokens.pane_divider)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(IconName::Settings)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(t!("settings.title")),
                        ),
                )
                .child(
                    Button::new("settings-back")
                        .outline()
                        .xsmall()
                        .icon(IconName::ArrowLeft)
                        .label(t!("command.back"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                );
        }

        let has_photo = self.document.is_some();
        let (zoom, zoom_pct) = {
            let pane = self.preview.read(cx);
            (pane.zoom(), pane.zoom_percent())
        };
        let mono_font = theme.mono_font_family.clone();

        let (header_icon, header_title): (LucideIcon, SharedString) = match self.view_mode {
            ViewMode::Preview => (
                LucideIcon::Aperture,
                self.document
                    .as_ref()
                    .map(|doc| doc.name().clone())
                    .unwrap_or_else(|| t!("command.preview").into()),
            ),
            ViewMode::TestStrip => (LucideIcon::Grid2x2, t!("strip.title").into()),
            ViewMode::FilmCompare => (LucideIcon::Columns2, t!("compare.title").into()),
        };

        let notice_pill = |text: Cow<'static, str>| {
            div()
                .flex_none()
                .px_1p5()
                .py_0p5()
                .rounded(tokens.badge_radius)
                .bg(tokens.notice_bg)
                .border_1()
                .border_color(tokens.notice_border)
                .text_xs()
                .text_color(tokens.notice_fg)
                .child(text)
        };

        let mut meta_badges: Vec<AnyElement> = Vec::new();
        if let Some(document) = &self.document {
            let size = document.size();
            meta_badges.push(
                GlassSurface::badge()
                    .flex_none()
                    .px_1p5()
                    .py_0p5()
                    .font_family(mono_font.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} × {}", size.width, size.height))
                    .into_any_element(),
            );
            if document.is_8bit() {
                meta_badges.push(notice_pill(t!("editor.eight_bit_notice")).into_any_element());
            }
            match document.color_source() {
                ColorSource::AssumedSrgb => {
                    meta_badges.push(notice_pill(t!("editor.assumed_srgb")).into_any_element());
                }
                ColorSource::CameraAssumedD65 => {
                    meta_badges.push(notice_pill(t!("editor.assumed_d65")).into_any_element());
                }
                ColorSource::Embedded | ColorSource::Camera => {}
            }
            if document.sidecar_target() == Some(Target::Locked) {
                meta_badges.push(notice_pill(t!("editor.not_saved")).into_any_element());
            }
        }

        let trailing = match self.view_mode {
            ViewMode::Preview => {
                let zoom_pill =
                    |id: &'static str, label: Cow<'static, str>, active: bool, target: ZoomMode| {
                        let fg = if active {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        };
                        let hover_fg = theme.foreground;
                        div()
                            .id(id)
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .border_1()
                            .font_family(mono_font.clone())
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .when(active, |el| el.glass_surface(GlassTier::PillActive, cx))
                            .when(!active, |el| {
                                el.border_color(theme.transparent)
                                    .when(has_photo, |el| el.hover(move |s| s.text_color(hover_fg)))
                            })
                            .when(!has_photo, |el| el.opacity(0.45))
                            .when(has_photo, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_settings = false;
                                    this.preview.update(cx, |pane, cx| match target {
                                        ZoomMode::Fit => pane.set_zoom_fit(cx),
                                        ZoomMode::OneToOne => pane.set_zoom_one_to_one(cx),
                                        ZoomMode::Custom => {}
                                    });
                                    cx.notify();
                                }))
                            })
                            .child(label)
                    };

                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .when(zoom == ZoomMode::Custom, |row| {
                        row.when_some(zoom_pct, |row, pct| {
                            row.child(
                                GlassSurface::badge()
                                    .px_1p5()
                                    .py_0p5()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("{pct}%")),
                            )
                        })
                    })
                    .child(
                        h_flex()
                            .id("zoom-toggle-group")
                            .flex_none()
                            .items_center()
                            .p(px(2.0))
                            .gap_0p5()
                            .glass_surface(GlassTier::PillTrack, cx)
                            .tooltip(|window, cx| {
                                Tooltip::new(SharedString::from(t!("command.zoom_toggle_tooltip")))
                                    .action(&ToggleZoom, None)
                                    .build(window, cx)
                            })
                            .child(zoom_pill(
                                "zoom-fit-pill",
                                t!("command.zoom_fit"),
                                zoom == ZoomMode::Fit,
                                ZoomMode::Fit,
                            ))
                            .child(zoom_pill(
                                "zoom-100-pill",
                                t!("command.zoom_100"),
                                zoom == ZoomMode::OneToOne,
                                ZoomMode::OneToOne,
                            )),
                    )
                    .into_any_element()
            }
            ViewMode::TestStrip | ViewMode::FilmCompare => Button::new("stage-back-preview")
                .outline()
                .xsmall()
                .label(t!("command.back_to_preview"))
                .on_click(cx.listener(|this, _, _, cx| this.exit_darkroom_mode(cx)))
                .into_any_element(),
        };

        GlassSurface::header()
            .rounded_t(tokens.pane_inner_radius)
            .flex()
            .flex_row()
            .flex_none()
            .h(rems(PANE_HEADER_HEIGHT_REMS))
            .px_3p5()
            .gap_2()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(tokens.pane_divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        studio_icon(header_icon)
                            .xsmall()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(header_title),
                    )
                    .children(meta_badges),
            )
            .child(trailing)
    }

    /// 导出进行中时在舞台页头下方显示非阻塞进度条与取消按钮（OUT-01）。
    fn render_export_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.active_export.as_ref()?;
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let (pct, label) = match active.progress {
            Some(progress) if progress.total_tiles > 0 => {
                let pct = (progress.completed_tiles as f32 / progress.total_tiles as f32) * 100.0;
                let text = t!(
                    "export.progress_status",
                    name = active.file_name,
                    done = progress.completed_tiles,
                    total = progress.total_tiles
                );
                (pct, text)
            }
            _ => (0.0, t!("export.preparing", name = active.file_name)),
        };

        Some(
            GlassSurface::header()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3p5()
                .py_2()
                .border_b_1()
                .border_color(tokens.pane_divider)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(label),
                        )
                        .child(
                            div().flex_1().max_w(px(260.0)).child(
                                Progress::new("export-progress")
                                    .value(pct)
                                    .loading(active.progress.is_none()),
                            ),
                        ),
                )
                .child(
                    Button::new("export-cancel")
                        .outline()
                        .xsmall()
                        .label(t!("command.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_export(cx))),
                )
                .into_any_element(),
        )
    }

    /// 舞台内容区：设置页激活时显示实时通用设置；否则有照片时按模式显示主预览/试条/对比，无照片时为通透空状态。
    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.show_settings {
            return self.settings_page.clone().into_any_element();
        }
        if let Some(document) = &self.document {
            return match self.view_mode {
                ViewMode::Preview => self.preview.clone().into_any_element(),
                ViewMode::TestStrip => self.render_test_strip(document, cx),
                ViewMode::FilmCompare => self.render_film_compare(document, cx),
            };
        }
        let theme = cx.theme();
        if let Some(path) = &self.opening {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    GlassSurface::card()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .px_8()
                        .py_6()
                        .child(Spinner::new())
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(t!("editor.opening", name = file_name(path))),
                        ),
                )
                .into_any_element();
        }
        self.render_empty_state(cx)
    }

    /// 美术馆级居中毛玻璃空状态卡片。
    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let mono_font = theme.mono_font_family.clone();
        let (k_open, k_zoom, k_strip, k_compare) = if cfg!(target_os = "macos") {
            ("⌘O", "⌘1", "⌘2", "⌘3")
        } else {
            ("Ctrl+O", "Ctrl+1", "Ctrl+2", "Ctrl+3")
        };

        let format_chip = |text: &'static str| {
            GlassSurface::badge()
                .px_2()
                .py_0p5()
                .font_family(mono_font.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };

        let shortcut_item = |key: &'static str, label: Cow<'static, str>| {
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(tokens.badge_radius)
                        .bg(tokens.kbd_bg)
                        .border_1()
                        .border_color(tokens.kbd_border)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.foreground)
                        .child(key),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
        };

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                GlassSurface::card()
                    .radius(tokens.pane_radius)
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(440.0))
                    .items_center()
                    .gap_4()
                    .px_8()
                    .py_8()
                    .child(brand_icon_large().size(px(56.0)).rounded(px(13.0)))
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(t!("editor.empty_title")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_center()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("editor.empty_hint")),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_1p5()
                            .child(format_chip("DNG"))
                            .child(format_chip("RAW"))
                            .child(format_chip("16-bit TIFF"))
                            .child(format_chip("JPEG · PNG")),
                    )
                    .child(
                        Button::new("open-empty")
                            .primary()
                            .small()
                            .icon(IconName::FolderOpen)
                            .label(t!("command.open"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_dialog(window, cx)),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_3()
                            .pt_3()
                            .border_t_1()
                            .border_color(tokens.pane_divider)
                            .w_full()
                            .child(shortcut_item(k_open, t!("command.open_dialog_button")))
                            .child(shortcut_item(k_zoom, t!("command.zoom_100")))
                            .child(shortcut_item(k_strip, t!("command.test_strip")))
                            .child(shortcut_item(k_compare, t!("command.film_compare"))),
                    ),
            )
            .into_any_element()
    }

    /// 试条网格视图（UX-05）：顶部灯箱参数条选维度/步进/格数，中间冲印试样卡网格并排显示。
    fn render_test_strip(&self, document: &Document, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let config = self.strip_config;
        let photo_size = document.size();
        let primary_color = theme.primary;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let mono_font = theme.mono_font_family.clone();

        let controls = GlassSurface::header()
            .flex()
            .flex_col()
            .flex_none()
            .px_3p5()
            .py_2p5()
            .gap_2()
            .border_b_1()
            .border_color(tokens.pane_divider)
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(t!("strip.dimension")),
                            )
                            .child(
                                GlassSurface::pill_track()
                                    .radius(tokens.control_radius)
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .p(px(2.0))
                                    .gap_0p5()
                                    .children(StripDimension::ALL.into_iter().map(|dim| {
                                        Button::new(dim.id())
                                            .ghost()
                                            .xsmall()
                                            .label(dim.label())
                                            .selected(config.dimension == dim)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.strip_config.dimension != dim {
                                                    this.strip_config.dimension = dim;
                                                    this.strip_config.step_index = 1;
                                                    this.rebuild_test_strip(cx);
                                                }
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted_fg).child(t!("strip.step")))
                            .child(
                                GlassSurface::pill_track()
                                    .radius(tokens.control_radius)
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .p(px(2.0))
                                    .gap_0p5()
                                    .children((0..3).map(|idx| {
                                        Button::new(("strip-step", idx))
                                            .ghost()
                                            .xsmall()
                                            .label(config.dimension.step_label(idx))
                                            .selected(config.step_index == idx)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.strip_config.step_index != idx {
                                                    this.strip_config.step_index = idx;
                                                    this.rebuild_test_strip(cx);
                                                }
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(t!("strip.count")),
                            )
                            .child(
                                GlassSurface::pill_track()
                                    .radius(tokens.control_radius)
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .p(px(2.0))
                                    .gap_0p5()
                                    .child(
                                        Button::new("strip-count-5")
                                            .ghost()
                                            .xsmall()
                                            .label(t!("strip.count_5"))
                                            .selected(config.count == StripCount::Five)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.strip_config.count != StripCount::Five {
                                                    this.strip_config.count = StripCount::Five;
                                                    this.rebuild_test_strip(cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("strip-count-7")
                                            .ghost()
                                            .xsmall()
                                            .label(t!("strip.count_7"))
                                            .selected(config.count == StripCount::Seven)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.strip_config.count != StripCount::Seven {
                                                    this.strip_config.count = StripCount::Seven;
                                                    this.rebuild_test_strip(cx);
                                                }
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(muted_fg).child(t!("strip.hint")));

        let cards = self
            .strip_variants
            .iter()
            .enumerate()
            .map(|(index, variant)| {
                let state = variant.state.clone();
                let image = self.thumb_images.get(index).and_then(|slot| slot.clone());
                let is_current = variant.is_current;
                let label = variant.label.clone();

                v_flex()
                    .id(("strip-cell", (variant.offset_steps + 10) as usize))
                    .w(px(268.0))
                    .gap_2()
                    .p_2()
                    .glass_surface(GlassTier::Card, cx)
                    .when(is_current, |el| el.border_color(primary_color))
                    .hover(move |style| style.border_color(primary_color))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_darkroom_variant(state.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(184.0))
                            .rounded(tokens.control_radius)
                            .bg(tokens.stage_surface)
                            .overflow_hidden()
                            .child(match image {
                                Some(img) => {
                                    render_thumb_canvas(img, photo_size).into_any_element()
                                }
                                None => v_flex()
                                    .size_full()
                                    .items_center()
                                    .justify_center()
                                    .child(Spinner::new())
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child(label),
                            )
                            .when(is_current, |row| {
                                row.child(
                                    GlassSurface::badge()
                                        .radius(px(9999.0))
                                        .px_1p5()
                                        .py_0p5()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(fg)
                                        .child(t!("strip.current_badge")),
                                )
                            }),
                    )
            });

        v_flex()
            .size_full()
            .child(controls)
            .child(
                div()
                    .id("strip-grid-scroll")
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .overflow_y_scrollbar()
                    .child(h_flex().flex_wrap().gap_3p5().children(cards)),
            )
            .into_any_element()
    }

    /// 胶片对比网格视图（UX-05）：多选 2–6 款胶片或印放介质同屏并排，点击任一格应用。
    fn render_film_compare(&self, document: &Document, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let photo_size = document.size();
        let target = self.compare_target;
        let available = available_compare_stocks(&self.library, target);
        let selected_count = self.compare_selected.len();
        let primary_color = theme.primary;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;

        let controls = GlassSurface::header()
            .flex()
            .flex_col()
            .flex_none()
            .px_3p5()
            .py_2p5()
            .gap_2()
            .border_b_1()
            .border_color(tokens.pane_divider)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                GlassSurface::pill_track()
                                    .radius(tokens.control_radius)
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .p(px(2.0))
                                    .gap_0p5()
                                    .child(
                                        Button::new("compare-target-film")
                                            .ghost()
                                            .xsmall()
                                            .label(t!("compare.target_film"))
                                            .selected(target == CompareTarget::Film)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.compare_target != CompareTarget::Film {
                                                    this.compare_target = CompareTarget::Film;
                                                    if let Some(doc) = &this.document {
                                                        this.compare_selected =
                                                            default_compare_selection(
                                                                &this.library,
                                                                doc.state(),
                                                                CompareTarget::Film,
                                                            );
                                                    }
                                                    this.rebuild_film_compare(cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("compare-target-print")
                                            .ghost()
                                            .xsmall()
                                            .label(t!("compare.target_print"))
                                            .selected(target == CompareTarget::PrintMedia)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.compare_target != CompareTarget::PrintMedia
                                                {
                                                    this.compare_target = CompareTarget::PrintMedia;
                                                    if let Some(doc) = &this.document {
                                                        this.compare_selected =
                                                            default_compare_selection(
                                                                &this.library,
                                                                doc.state(),
                                                                CompareTarget::PrintMedia,
                                                            );
                                                    }
                                                    this.rebuild_film_compare(cx);
                                                }
                                            })),
                                    ),
                            )
                            .child(div().text_xs().text_color(muted_fg).child(t!(
                                "compare.selected_count",
                                count = selected_count,
                                min = COMPARE_MIN,
                                max = COMPARE_MAX
                            ))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(t!("compare.hint")),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(available.into_iter().map(|(id, name, _kind)| {
                        let is_selected = self.compare_selected.iter().any(|s| s == &id);
                        let cannot_remove = is_selected && selected_count <= COMPARE_MIN;
                        let cannot_add = !is_selected && selected_count >= COMPARE_MAX;
                        let id_click = id.clone();
                        Button::new(SharedString::from(format!("compare-pick-{id}")))
                            .outline()
                            .xsmall()
                            .label(name)
                            .selected(is_selected)
                            .disabled(cannot_remove || cannot_add)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if toggle_compare_id(&mut this.compare_selected, &id_click) {
                                    this.rebuild_film_compare(cx);
                                }
                            }))
                    })),
            );

        let cards = self
            .compare_variants
            .iter()
            .enumerate()
            .map(|(index, variant)| {
                let state = variant.state.clone();
                let image = self.thumb_images.get(index).and_then(|slot| slot.clone());
                let is_current = variant.is_current;
                let name = variant.name.clone();
                let kind_tag = match variant.kind {
                    StockKind::Paper => Some(t!("inspector.paper_group")),
                    StockKind::PrintFilm => Some(t!("inspector.print_film_group")),
                    StockKind::Negative => None,
                };

                v_flex()
                    .id(SharedString::from(format!("compare-cell-{}", variant.id)))
                    .w(px(304.0))
                    .gap_2()
                    .p_2()
                    .glass_surface(GlassTier::Card, cx)
                    .when(is_current, |el| el.border_color(primary_color))
                    .hover(move |style| style.border_color(primary_color))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_darkroom_variant(state.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(212.0))
                            .rounded(tokens.control_radius)
                            .bg(tokens.stage_surface)
                            .overflow_hidden()
                            .child(match image {
                                Some(img) => {
                                    render_thumb_canvas(img, photo_size).into_any_element()
                                }
                                None => v_flex()
                                    .size_full()
                                    .items_center()
                                    .justify_center()
                                    .child(Spinner::new())
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child(name),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1p5()
                                    .when_some(kind_tag, |row, tag| {
                                        row.child(div().text_xs().text_color(muted_fg).child(tag))
                                    })
                                    .when(is_current, |row| {
                                        row.child(
                                            GlassSurface::badge()
                                                .radius(px(9999.0))
                                                .px_1p5()
                                                .py_0p5()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(fg)
                                                .child(t!("compare.current_badge")),
                                        )
                                    }),
                            ),
                    )
            });

        v_flex()
            .size_full()
            .child(controls)
            .child(
                div()
                    .id("compare-grid-scroll")
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .overflow_y_scrollbar()
                    .child(h_flex().flex_wrap().gap_3p5().children(cards)),
            )
            .into_any_element()
    }

    /// 右侧参数工坊浮卡：与主舞台等高页头（含拷贝/粘贴参数快捷按钮）+ 三张圆角分组内卡。
    fn render_inspector_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let disabled = self.document.is_none();
        let state = self.document.as_ref().map(Document::state);

        let section_header = |icon: LucideIcon, title: Cow<'static, str>| {
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    studio_icon(icon)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
        };

        let section_card = || GlassSurface::section().flex().flex_col().p_3().gap_3();

        let preset_placeholder = if self.presets.is_empty() {
            t!("preset.empty_placeholder")
        } else {
            t!("preset.placeholder")
        };

        let header = GlassSurface::header()
            .rounded_t(tokens.pane_inner_radius)
            .flex()
            .flex_row()
            .flex_none()
            .h(rems(PANE_HEADER_HEIGHT_REMS))
            .px_3p5()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(tokens.pane_divider)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        studio_icon(LucideIcon::SlidersHorizontal)
                            .xsmall()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(t!("inspector.title")),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Button::new("copy-settings")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .accessibility_label(t!("command.copy_settings"))
                            .tooltip_with_action(t!("command.copy_settings"), &CopySettings, None)
                            .disabled(disabled)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.copy_settings(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("paste-settings")
                            .ghost()
                            .xsmall()
                            .icon(studio_icon(LucideIcon::ClipboardPaste).xsmall())
                            .accessibility_label(t!("command.paste_settings"))
                            .tooltip_with_action(t!("command.paste_settings"), &PasteSettings, None)
                            .disabled(disabled)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.paste_settings(window, cx)),
                            ),
                    ),
            );

        let body = v_flex()
            .id("inspector")
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_3()
            .overflow_y_scrollbar()
            .child(
                section_card()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(section_header(LucideIcon::Bookmark, t!("preset.section")))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        Button::new("preset-save")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Plus)
                                            .label(t!("preset.save"))
                                            .disabled(disabled || self.preset_store.is_none())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_save_preset_dialog(window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("preset-delete")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Delete)
                                            .accessibility_label(t!("preset.delete_tooltip"))
                                            .tooltip(t!("preset.delete_tooltip"))
                                            .disabled(self.selected_preset.is_none())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_delete_preset(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Select::new(&self.preset_select)
                            .id("preset-select")
                            .small()
                            .accessibility_label(t!("preset.section"))
                            .placeholder(preset_placeholder)
                            .disabled(disabled || self.presets.is_empty()),
                    ),
            )
            .child(
                section_card()
                    .child(section_header(LucideIcon::Film, t!("inspector.negative")))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("inspector.film")),
                            )
                            .child(
                                Select::new(&self.negative)
                                    .id("negative-stock")
                                    .small()
                                    .accessibility_label(t!("inspector.film"))
                                    .when_some(state.map(|s| &s.film.stock), |select, id| {
                                        select.placeholder(t!("inspector.missing_stock", id = id))
                                    })
                                    .disabled(disabled),
                            ),
                    )
                    .child(self.control(Param::NegativeExposure).clone())
                    .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(self.control(Param::Halation).clone())
                            .child(self.control(Param::Dir).clone())
                            .child(self.control(Param::Grain).clone()),
                    ),
            )
            .child(
                section_card()
                    .child(section_header(LucideIcon::Layers, t!("inspector.print")))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("inspector.print_medium")),
                            )
                            .child(
                                Select::new(&self.paper)
                                    .id("paper-stock")
                                    .small()
                                    .accessibility_label(t!("inspector.print_medium"))
                                    .when_some(state.map(|s| &s.print.paper), |select, id| {
                                        select.placeholder(t!("inspector.missing_stock", id = id))
                                    })
                                    .disabled(disabled),
                            ),
                    )
                    .child(self.control(Param::PrintExposure).clone())
                    .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("inspector.filtration")),
                            )
                            .child(self.control(Param::Cyan).clone())
                            .child(self.control(Param::Magenta).clone())
                            .child(self.control(Param::Yellow).clone()),
                    ),
            );

        GlassSurface::pane()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(INSPECTOR_WIDTH_REMS))
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(body)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 统一释放旧批次/已退出暗房网格的缩略图图集，保证显存图集不增长（AGENTS.md）。
        for img in self.stale_thumb_images.drain(..) {
            if let Err(error) = window.drop_image(img) {
                log::error!("释放缩略图图集失败：{error:#}");
            }
        }

        let foreground = cx.theme().foreground;

        GlassSurface::shell()
            .flex()
            .flex_col()
            .size_full()
            .text_color(foreground)
            .child(self.render_titlebar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .px(rems(SHELL_GAP_REMS))
                    .pb(rems(SHELL_GAP_REMS))
                    .gap(rems(SHELL_GAP_REMS))
                    .items_stretch()
                    .when(self.sidebar_open && self.fixed_preview.is_none(), |row| {
                        row.child(self.render_sidebar_pane(cx))
                    })
                    .child(self.render_stage_pane(window, cx))
                    .child(self.render_inspector_pane(cx)),
            )
    }
}

/// 后台打开的结果：照片、它的附属文件、读附属文件的结果。
type Opened = (Photo, Sidecar, Result<Option<EditState>, LoadError>);

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
