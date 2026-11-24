//! 编辑器：主窗口的内容。打开照片、预览、参数面板、撤销和重做。
//!
//! - 工具栏：打开…、文件名和尺寸（没有嵌入色彩配置时提示按 sRGB 处理，D-17）、撤销、重做。
//! - 预览区：照片适应视口（`crate::preview`）；没有照片时是空状态，打开中显示进度。
//! - 右侧参数面板（SIM-03，D-29）：“负片”一节是胶片和负片曝光，“印放”一节是相纸、印放曝光和
//!   青、品、黄三个滤色。胶片、相纸是下拉选择（`stock`），数值参数是滑块加数值框（`param`）。
//!
//! 参数的值归编辑器（[`Document`] 里的撤销历史，UX-03）：拖动滑块时拿临时值去渲染
//! （`Phase::Interactive`），松手才记一步，发补全请求（`Phase::Settled`）。
//! 打开、撤销、重做是 [`Open`]、[`Undo`]、[`Redo`] 三个动作，菜单、快捷键和工具栏按钮调同一组方法。
//!
//! 参数自动存进照片的附属文件（UX-07，`crate::sidecar`）：打开照片时和解码一起在后台读，
//! 每记一步、每次撤销重做都写一次。附属文件读不了时不覆盖它，这次的修改不保存，界面说明。

mod document;
mod param;
mod stock;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::edit::EditState;
use spektrum_core::film::{FilmLibrary, StockKind};
use spektrum_core::schedule::Phase;

use crate::photo::{ColorSource, ImportError, Photo};
use crate::preview::{FrameReceiver, PreviewPane, PreviewRenderer, ZoomMode};
use crate::sidecar::{LoadError, Sidecar, Target};
use document::Document;
#[cfg(feature = "bench")]
pub use param::slider_scalar;
use param::{ParamControl, ParamEvent, ParamSpec};
use stock::{StockChoice, StockChoices};

actions!(spektrum, [Open, Undo, Redo, ToggleZoom]);

/// 工具栏高度（rem）。
pub const TOOLBAR_HEIGHT_REMS: f32 = 2.5;
/// 参数面板宽度（rem）。
pub const INSPECTOR_WIDTH_REMS: f32 = 18.0;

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

pub struct Editor {
    document: Option<Document>,
    /// 正在打开（解码）的文件。
    opening: Option<PathBuf>,
    /// 原图宽高的上限（GPU 纹理上限），超过就打不开。
    max_photo_dimension: u32,
    preview: Entity<PreviewPane>,
    /// 数值参数的控件，按 [`Param::ALL`] 的顺序。
    params: Vec<(Param, Entity<ParamControl>)>,
    /// 胶片（负片）和相纸的下拉选择。
    negative: Entity<SelectState<StockChoices>>,
    paper: Entity<SelectState<StockChoices>>,
    /// 全部胶片包：照片的参数里有找不到的胶片、相纸时提示（film-data.md 第 5 节）。
    library: Arc<FilmLibrary>,
    /// 预览区固定为这个物理像素尺寸（基准测试用）；`None` 时预览区填满剩下的地方。
    fixed_preview: Option<(u32, u32)>,
    _prompt: Option<Task<()>>,
    _decode: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Editor {
    pub fn new(
        renderer: PreviewRenderer,
        frames: FrameReceiver,
        library: Arc<FilmLibrary>,
        max_photo_dimension: u32,
        fixed_preview: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let preview = cx.new(|cx| PreviewPane::new(renderer, frames, cx));
        let mut subscriptions = Vec::new();
        let params = Param::ALL
            .into_iter()
            .map(|param| {
                let control = cx.new(|cx| {
                    ParamControl::new(
                        param.spec(),
                        param.label(),
                        param.accessibility_label(),
                        window,
                        cx,
                    )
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
        let stock_select = |kind: StockKind, id: &str, window: &mut Window, cx: &mut App| {
            let choices = StockChoice::list(&library, kind);
            let selected = StockChoice::position(&choices, id);
            cx.new(|cx| SelectState::new(choices, selected, window, cx))
        };
        let negative = stock_select(StockKind::Negative, &defaults.film.stock, window, cx);
        let paper = stock_select(StockKind::Paper, &defaults.print.paper, window, cx);
        for (select, kind) in [(&negative, StockKind::Negative), (&paper, StockKind::Paper)] {
            subscriptions.push(cx.subscribe_in(
                select,
                window,
                move |this, _, event: &SelectEvent<StockChoices>, window, cx| {
                    let SelectEvent::Confirm(Some(id)) = event else {
                        return;
                    };
                    this.on_stock(kind, id.to_string(), window, cx);
                },
            ));
        }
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
            fixed_preview,
            _prompt: None,
            _decode: None,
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
        let document = Document::new(&photo, state.clone(), sidecar);
        window.set_window_title(document.name());
        self.show_values(&state, window, cx);
        for (_, control) in &self.params {
            control.update(cx, |control, cx| control.set_disabled(false, cx));
        }
        self.preview
            .update(cx, |pane, cx| pane.open(photo, state, cx));
        self.document = Some(document);
        cx.notify();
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
        cx.notify();
    }

    /// 把记下来的参数存进附属文件。存不下来时只提示一次（每张照片），免得每拖一下就弹一次。
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let Err(error) = document.save() else {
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
        for (select, id) in [
            (&self.negative, &state.film.stock),
            (&self.paper, &state.print.paper),
        ] {
            let id = SharedString::from(id.clone());
            select.update(cx, |select, cx| select.set_selected_value(&id, window, cx));
        }
    }

    fn on_param(
        &mut self,
        param: Param,
        event: ParamEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        }
    }

    /// 换胶片或相纸：记一步。换的时候渲染线程要重新建表（规格第 7.1 节，约 0.1 s）。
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
        }
        cx.notify();
    }

    /// 切换适应视口 ↔ 100% 预览（UX-06）。
    pub fn toggle_zoom(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.preview.update(cx, |pane, cx| pane.toggle_zoom(cx));
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let has_photo = self.document.is_some();
        let zoom = self.preview.read(cx).zoom();
        let has_undo = self.document.as_ref().is_some_and(Document::has_undo);
        let has_redo = self.document.as_ref().is_some_and(Document::has_redo);

        let title = self.document.as_ref().map(|document| {
            let size = document.size();
            let mut details = format!("{} × {}", size.width, size.height);
            if document.is_8bit() {
                details.push_str(" · ");
                details.push_str(&t!("editor.eight_bit_notice"));
            }
            match document.color_source() {
                ColorSource::AssumedSrgb => {
                    details.push_str(" · ");
                    details.push_str(&t!("editor.assumed_srgb"));
                }
                ColorSource::CameraAssumedD65 => {
                    details.push_str(" · ");
                    details.push_str(&t!("editor.assumed_d65"));
                }
                ColorSource::Embedded | ColorSource::Camera => {}
            }
            if document.sidecar_target() == Some(Target::Locked) {
                details.push_str(" · ");
                details.push_str(&t!("editor.not_saved"));
            }
            h_flex()
                .gap_2()
                .min_w_0()
                .overflow_hidden()
                .child(div().flex_none().text_sm().child(document.name().clone()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(details),
                )
        });

        h_flex()
            .flex_none()
            .h(rems(TOOLBAR_HEIGHT_REMS))
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("open")
                    .ghost()
                    .small()
                    .icon(IconName::FolderOpen)
                    .label(t!("command.open"))
                    .loading(self.opening.is_some())
                    .tooltip_with_action(t!("command.open_tooltip"), &Open, None)
                    .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
            )
            .child(div().flex_1().min_w_0().children(title))
            .child(
                Button::new("zoom-toggle")
                    .ghost()
                    .small()
                    .label(match zoom {
                        ZoomMode::Fit => t!("command.zoom_100"),
                        ZoomMode::OneToOne => t!("command.zoom_fit"),
                    })
                    .tooltip_with_action(t!("command.zoom_toggle_tooltip"), &ToggleZoom, None)
                    .disabled(!has_photo)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_zoom(window, cx))),
            )
            .child(
                Button::new("undo")
                    .ghost()
                    .small()
                    .icon(IconName::Undo)
                    .accessibility_label(t!("command.undo"))
                    .tooltip_with_action(t!("command.undo"), &Undo, None)
                    .disabled(!has_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
            )
            .child(
                Button::new("redo")
                    .ghost()
                    .small()
                    .icon(IconName::Redo)
                    .accessibility_label(t!("command.redo"))
                    .tooltip_with_action(t!("command.redo"), &Redo, None)
                    .disabled(!has_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
            )
    }

    /// 预览区：有照片时是预览；没有时是空状态，打开中显示进度。
    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.document.is_some() {
            return self.preview.clone().into_any_element();
        }
        let theme = cx.theme();
        let center = v_flex().size_full().items_center().justify_center().gap_3();
        if let Some(path) = &self.opening {
            return center
                .child(Spinner::new())
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(t!("editor.opening", name = file_name(path))),
                )
                .into_any_element();
        }
        center
            .child(div().text_base().child(t!("editor.empty_title")))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t!("editor.empty_hint")),
            )
            .child(
                Button::new("open-empty")
                    .label(t!("command.open"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
            )
            .into_any_element()
    }

    /// 右侧参数面板：“负片”和“印放”两节。面板比窗口高时可以滚动。
    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let disabled = self.document.is_none();
        let state = self.document.as_ref().map(Document::state);
        let section_title = |title: Cow<'static, str>| {
            div()
                .text_sm()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(title)
        };
        let stock_field = |id: &'static str,
                           label: Cow<'static, str>,
                           select: &Entity<SelectState<StockChoices>>,
                           current: Option<&String>| {
            v_flex().gap_2().child(Label::new(label.clone())).child(
                Select::new(select)
                    .id(id)
                    .small()
                    .accessibility_label(label)
                    // 编号找不到对应的胶片包时（附属文件来自装了别的胶片数据的电脑）什么也选不中，
                    // 选择框里写明缺哪款；预览用默认的那款（film-data.md 第 5 节）。
                    .when_some(current, |select, id| {
                        select.placeholder(t!("inspector.missing_stock", id = id))
                    })
                    .disabled(disabled),
            )
        };

        v_flex()
            .id("inspector")
            .flex_none()
            .w(rems(INSPECTOR_WIDTH_REMS))
            .p_4()
            .gap_6()
            .border_l_1()
            .border_color(theme.border)
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .gap_4()
                    .child(section_title(t!("inspector.negative")))
                    .child(stock_field(
                        "negative-stock",
                        t!("inspector.film"),
                        &self.negative,
                        state.map(|s| &s.film.stock),
                    ))
                    .child(self.control(Param::NegativeExposure).clone())
                    .child(self.control(Param::Halation).clone())
                    .child(self.control(Param::Dir).clone())
                    .child(self.control(Param::Grain).clone()),
            )
            .child(
                v_flex()
                    .gap_4()
                    .child(section_title(t!("inspector.print")))
                    .child(stock_field(
                        "paper-stock",
                        t!("inspector.paper"),
                        &self.paper,
                        state.map(|s| &s.print.paper),
                    ))
                    .child(self.control(Param::PrintExposure).clone())
                    .child(
                        v_flex()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(t!("inspector.filtration")),
                            )
                            .child(self.control(Param::Cyan).clone())
                            .child(self.control(Param::Magenta).clone())
                            .child(self.control(Param::Yellow).clone()),
                    ),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // 基准测试要预览区正好是指定的物理像素：这是物理尺寸，只能用 px。
        let content_box = match self.fixed_preview {
            Some((width, height)) => {
                let scale = window.scale_factor();
                div()
                    .flex_none()
                    .w(px(width as f32 / scale))
                    .h(px(height as f32 / scale))
            }
            None => div().flex_1().min_w_0(),
        };
        let background = theme.background;
        let foreground = theme.foreground;

        v_flex()
            .size_full()
            .bg(background)
            .text_color(foreground)
            .child(self.render_toolbar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(content_box.overflow_hidden().child(self.render_content(cx)))
                    .child(self.render_inspector(cx)),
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
