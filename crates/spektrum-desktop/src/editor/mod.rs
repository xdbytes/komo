//! 编辑器：主窗口的内容（M2）。打开照片、预览、参数面板（目前只有曝光）、撤销和重做。
//!
//! - 工具栏：打开…、文件名和尺寸（没有嵌入色彩配置时提示按 sRGB 处理，D-17）、撤销、重做。
//! - 预览区：照片适应视口（`crate::preview`）；没有照片时是空状态，打开中显示进度。
//! - 右侧参数面板：曝光（`exposure`）。
//!
//! 参数的值归编辑器（[`Document`] 里的撤销历史，UX-03）：拖动滑块时拿临时值去渲染
//! （`Phase::Interactive`），松手才记一步，发补全请求（`Phase::Settled`）。
//! 打开、撤销、重做是 [`Open`]、[`Undo`]、[`Redo`] 三个动作，菜单、快捷键和工具栏按钮调同一组方法。
//!
//! 参数自动存进照片的附属文件（UX-07，`crate::sidecar`）：打开照片时和解码一起在后台读，
//! 每记一步、每次撤销重做都写一次。附属文件读不了时不覆盖它，这次的修改不保存，界面说明。

mod document;
mod exposure;

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::edit::EditState;
use spektrum_core::film::FilmLibrary;
use spektrum_core::schedule::Phase;

use crate::photo::{ColorSource, ImportError, Photo};
use crate::preview::{FrameReceiver, PreviewPane, PreviewRenderer};
use crate::sidecar::{LoadError, Sidecar, Target};
use document::Document;
#[cfg(feature = "bench")]
pub use exposure::slider_scalar;
use exposure::{ExposureControl, ExposureEvent};

actions!(spektrum, [Open, Undo, Redo]);

/// 工具栏高度（rem）。
pub const TOOLBAR_HEIGHT_REMS: f32 = 2.5;
/// 参数面板宽度（rem）。
pub const INSPECTOR_WIDTH_REMS: f32 = 18.0;

pub struct Editor {
    document: Option<Document>,
    /// 正在打开（解码）的文件。
    opening: Option<PathBuf>,
    /// 原图宽高的上限（GPU 纹理上限），超过就打不开。
    max_photo_dimension: u32,
    preview: Entity<PreviewPane>,
    exposure: Entity<ExposureControl>,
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
        let exposure = cx.new(|cx| ExposureControl::new(window, cx));
        let subscription = cx.subscribe_in(&exposure, window, Self::on_exposure);
        window.set_window_title("Spektrum");
        Self {
            document: None,
            opening: None,
            library,
            max_photo_dimension,
            preview,
            exposure,
            fixed_preview,
            _prompt: None,
            _decode: None,
            _subscriptions: vec![subscription],
        }
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn preview(&self) -> &Entity<PreviewPane> {
        &self.preview
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn exposure_slider(&self, cx: &App) -> Entity<gpui_kit::component::slider::SliderState> {
        self.exposure.read(cx).slider().clone()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn exposure_slider_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        self.exposure.read(cx).slider_bounds()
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
        self.exposure.update(cx, |exposure, cx| {
            exposure.set_value(state.film.exposure, window, cx);
            exposure.set_disabled(false, cx);
        });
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
        self.exposure.update(cx, |exposure, cx| {
            exposure.set_value(state.film.exposure, window, cx)
        });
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

    fn on_exposure(
        &mut self,
        _: &Entity<ExposureControl>,
        event: &ExposureEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &mut self.document else {
            return;
        };
        let mut state = document.state().clone();
        match *event {
            ExposureEvent::Preview(ev) => {
                state.film.exposure = ev;
                self.preview
                    .update(cx, |pane, _| pane.show(state, Phase::Interactive));
            }
            ExposureEvent::Commit(ev) => {
                state.film.exposure = ev;
                let changed = document.commit(state.clone());
                self.preview
                    .update(cx, |pane, _| pane.show(state, Phase::Settled));
                if changed {
                    self.save(window, cx);
                }
                cx.notify();
            }
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let has_undo = self.document.as_ref().is_some_and(Document::has_undo);
        let has_redo = self.document.as_ref().is_some_and(Document::has_redo);

        let title = self.document.as_ref().map(|document| {
            let size = document.size();
            let mut details = format!("{} × {}", size.width, size.height);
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

    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_none()
            .w(rems(INSPECTOR_WIDTH_REMS))
            .p_4()
            .gap_4()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(self.exposure.clone())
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
