//! 导出对话框（OUT-01，D-36 第 7 条及补充三）：
//! 选择格式（JPEG 8 位可调质量 50–100、默认 95 / TIFF 16 位无损压缩）与色彩空间
//! （JPEG：sRGB / Display P3；TIFF：sRGB / Display P3 / Adobe RGB），确认后弹出系统保存对话框并
//! 在后台分块渲染导出，不阻塞预览。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogClose;
use gpui_kit::component::radio::Radio;
use gpui_kit::component::slider::{SliderState, SliderValue};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;
use komo_core::export_encode::ExportSpace;
use komo_core::pipeline::Size;
use komo_photo::{JPEG_QUALITY, JPEG_QUALITY_MAX, JPEG_QUALITY_MIN, clamp_jpeg_quality};
use rust_i18n::t;

use crate::assets::studio_icon;
use crate::export::ExportFormat;
use crate::settings::AppSettings;
use crate::theme::StudioTokens;
use crate::ui::{
    LabeledButtonExt as _, Line, StudioSlider, Surface, SurfaceStyleExt as _, dialog_content,
    studio_dialog, studio_dialog_footer,
};

/// 拖拽标记类型（与 `ParamControl` 同构，确保指针移出滑轨区域仍可持续顺滑拖动）。
#[derive(Clone)]
struct DragExportQuality(EntityId);

impl Render for DragExportQuality {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// 导出弹窗内的 JPEG 质量滑块（复用 `StudioSlider`，支持点击/拖拽/双击复位 95/方向键步进）。
struct ExportQualityControl {
    owner: WeakEntity<ExportDialogState>,
    quality: u8,
    slider: Entity<SliderState>,
    slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus_handle: FocusHandle,
    dragging: bool,
}

impl ExportQualityControl {
    fn new(owner: WeakEntity<ExportDialogState>, quality: u8, cx: &mut Context<Self>) -> Self {
        let quality = clamp_jpeg_quality(quality);
        let slider = cx.new(|_| {
            SliderState::new()
                .min(f32::from(JPEG_QUALITY_MIN))
                .max(f32::from(JPEG_QUALITY_MAX))
                .step(1.0)
                .default_value(f32::from(quality))
        });
        Self {
            owner,
            quality,
            slider,
            slider_bounds: Rc::new(Cell::new(None)),
            focus_handle: cx.focus_handle(),
            dragging: false,
        }
    }

    fn apply_quality(&mut self, quality: u8, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = clamp_jpeg_quality(quality);
        if clamped == self.quality {
            return;
        }
        self.quality = clamped;
        self.slider.update(cx, |s, cx| {
            s.set_value(SliderValue::Single(f32::from(clamped)), window, cx);
        });
        if let Some(owner) = self.owner.upgrade() {
            owner.update(cx, |state, cx| {
                state.set_quality(clamped, cx);
            });
        }
        cx.notify();
    }

    fn quality_from_x(&self, x: f32) -> Option<u8> {
        let bounds = self.slider_bounds.get()?;
        let width = bounds.size.width.as_f32().max(1.0);
        let ratio = ((x - bounds.origin.x.as_f32()) / width).clamp(0.0, 1.0);
        let span = f32::from(JPEG_QUALITY_MAX - JPEG_QUALITY_MIN);
        let q = (f32::from(JPEG_QUALITY_MIN) + ratio * span).round() as u8;
        Some(clamp_jpeg_quality(q))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        if event.click_count >= 2 {
            self.dragging = false;
            self.apply_quality(JPEG_QUALITY, window, cx);
            return;
        }
        self.dragging = true;
        if let Some(q) = self.quality_from_x(event.position.x.as_f32()) {
            self.apply_quality(q, window, cx);
        }
    }

    fn on_drag_move(
        &mut self,
        event: &DragMoveEvent<DragExportQuality>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).0 != cx.entity_id() {
            return;
        }
        if let Some(q) = self.quality_from_x(event.event.position.x.as_f32()) {
            self.apply_quality(q, window, cx);
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dragging {
            return;
        }
        if !event.dragging() {
            self.dragging = false;
            return;
        }
        if let Some(q) = self.quality_from_x(event.position.x.as_f32()) {
            self.apply_quality(q, window, cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.platform || mods.control || mods.alt {
            return;
        }
        let step: i16 = if mods.shift { 5 } else { 1 };
        let current = i16::from(self.quality);
        let next = match event.keystroke.key.as_str() {
            "right" | "up" => Some(
                (current + step).clamp(i16::from(JPEG_QUALITY_MIN), i16::from(JPEG_QUALITY_MAX))
                    as u8,
            ),
            "left" | "down" => Some(
                (current - step).clamp(i16::from(JPEG_QUALITY_MIN), i16::from(JPEG_QUALITY_MAX))
                    as u8,
            ),
            "home" => Some(JPEG_QUALITY_MIN),
            "end" => Some(JPEG_QUALITY_MAX),
            _ => None,
        };
        if let Some(target) = next {
            cx.stop_propagation();
            self.apply_quality(target, window, cx);
        }
    }
}

impl Render for ExportQualityControl {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let modified = self.quality != JPEG_QUALITY;
        let value_color = if modified {
            tokens.accent_red
        } else {
            tokens.text_primary
        };
        let slider_bounds = self.slider_bounds.clone();
        let entity_id = cx.entity_id();

        v_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id(("export-quality-label", entity_id))
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                    if event.click_count >= 2 {
                                        this.apply_quality(JPEG_QUALITY, window, cx);
                                    }
                                }),
                            )
                            .child(t!("export.jpeg_quality")),
                    )
                    .child(
                        div()
                            .id(("export-quality-value", entity_id))
                            .tabular_nums()
                            .text_xs()
                            .font_medium()
                            .text_color(value_color)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                    if event.click_count >= 2 {
                                        this.apply_quality(JPEG_QUALITY, window, cx);
                                    }
                                }),
                            )
                            .child(format!("{}", self.quality)),
                    ),
            )
            .child(
                div()
                    .id(("export-quality-slider", entity_id))
                    .relative()
                    .w_full()
                    .track_focus(&self.focus_handle)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_drag(DragExportQuality(entity_id), |drag, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| drag.clone())
                    })
                    .on_drag_move(cx.listener(Self::on_drag_move))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.dragging = false),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.dragging = false),
                    )
                    .on_key_down(cx.listener(Self::on_key_down))
                    .child(
                        StudioSlider::new(&self.slider)
                            .baseline(f32::from(JPEG_QUALITY))
                            .modified(modified)
                            .accessibility_label(SharedString::from(t!("export.jpeg_quality"))),
                    )
                    .child(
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
    }
}

/// 导出对话框保留的选项状态（在 `open_dialog` 之前创建为 `Entity`，遵循 gpui-kit 编码规范）。
/// 选项改动即写进用户设置，下次启动沿用上次的选择（和 Web 端一致）。
pub struct ExportDialogState {
    format: ExportFormat,
    space: ExportSpace,
    quality: u8,
    quality_control: Entity<ExportQualityControl>,
}

impl ExportDialogState {
    pub fn new(settings: &AppSettings, cx: &mut Context<Self>) -> Self {
        let quality = clamp_jpeg_quality(settings.export_quality);
        let weak = cx.entity().downgrade();
        let quality_control = cx.new(|cx| ExportQualityControl::new(weak, quality, cx));
        Self {
            format: settings.export_format,
            space: settings.export_space,
            quality,
            quality_control,
        }
    }

    /// 把当前选项写回用户设置（全局与 `settings.toml`）。
    fn remember(&self, cx: &mut Context<Self>) {
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        if settings.export_format == self.format
            && settings.export_space == self.space
            && settings.export_quality == self.quality
        {
            return;
        }
        settings.export_format = self.format;
        settings.export_space = self.space;
        settings.export_quality = self.quality;
        cx.set_global(settings);
        settings.save();
    }

    pub fn format(&self) -> ExportFormat {
        self.format
    }

    pub fn space(&self) -> ExportSpace {
        self.space
    }

    pub fn quality(&self) -> u8 {
        self.quality
    }

    pub fn set_format(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        self.format = format;
        if !format.supports_space(self.space) {
            self.space = ExportSpace::DisplayP3;
        }
        self.remember(cx);
        cx.notify();
    }

    pub fn set_space(&mut self, space: ExportSpace, cx: &mut Context<Self>) {
        if self.format.supports_space(space) {
            self.space = space;
            self.remember(cx);
            cx.notify();
        }
    }

    pub fn set_quality(&mut self, quality: u8, cx: &mut Context<Self>) {
        let clamped = clamp_jpeg_quality(quality);
        if self.quality != clamped {
            self.quality = clamped;
            self.remember(cx);
            cx.notify();
        }
    }
}

/// 根据原照片名与导出格式生成默认建议文件名。
pub fn suggested_filename(photo_path: &Path, format: ExportFormat) -> String {
    let stem = photo_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "export".to_string());
    let ext = match format {
        ExportFormat::Jpeg8 => "jpg",
        ExportFormat::Tiff16 => "tif",
    };
    format!("{stem}.{ext}")
}

/// 若保存路径未带匹配扩展名则补齐 `.jpg` 或 `.tif`。
pub fn ensure_extension(path: PathBuf, format: ExportFormat) -> PathBuf {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let matches = match format {
        ExportFormat::Jpeg8 => matches!(ext.as_deref(), Some("jpg" | "jpeg")),
        ExportFormat::Tiff16 => matches!(ext.as_deref(), Some("tif" | "tiff")),
    };
    if matches {
        return path;
    }
    let suffix = match format {
        ExportFormat::Jpeg8 => "jpg",
        ExportFormat::Tiff16 => "tif",
    };
    let mut os = path.into_os_string();
    os.push(".");
    os.push(suffix);
    PathBuf::from(os)
}

/// 打开导出配置对话框；点击「选择位置并导出…」关闭弹窗并回调所选格式、色彩空间与 JPEG 质量。
///
/// 彩色正片（反转片）直扫时 `paper_name` 为 `None`。
#[allow(clippy::too_many_arguments)]
pub fn open_export_dialog(
    state: Entity<ExportDialogState>,
    photo_size: Size,
    film_name: SharedString,
    paper_name: Option<SharedString>,
    on_confirm: impl Fn(ExportFormat, ExportSpace, u8, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let current = state.read(cx);
        let format = current.format();
        let space = current.space();
        let quality_control = current.quality_control.clone();
        let allow_adobe = format.supports_space(ExportSpace::AdobeRgb);

        let state_jpg = state.clone();
        let state_tif = state.clone();
        let state_srgb = state.clone();
        let state_p3 = state.clone();
        let state_adobe = state.clone();
        let state_ok = state.clone();
        let state_enter = state.clone();
        let confirm = on_confirm.clone();
        let confirm_enter = on_confirm.clone();

        let mut format_section = Surface::card()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child(t!("export.format")),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        Radio::new("export-format-jpeg")
                            .checked(format == ExportFormat::Jpeg8)
                            .label(SharedString::from(t!("export.format_jpeg")))
                            .on_click(move |_, _, cx| {
                                state_jpg.update(cx, |s, cx| {
                                    s.set_format(ExportFormat::Jpeg8, cx);
                                });
                            }),
                    )
                    .child(
                        Radio::new("export-format-tiff")
                            .checked(format == ExportFormat::Tiff16)
                            .label(SharedString::from(t!("export.format_tiff")))
                            .on_click(move |_, _, cx| {
                                state_tif.update(cx, |s, cx| {
                                    s.set_format(ExportFormat::Tiff16, cx);
                                });
                            }),
                    ),
            );

        if format == ExportFormat::Jpeg8 {
            format_section = format_section
                .child(Line::horizontal())
                .child(quality_control);
        }

        let body =
            v_flex()
                .gap_3p5()
                .child(format_section)
                .child(
                    Surface::card()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child(t!("export.color_space")),
                        )
                        .child(
                            v_flex()
                                .gap_2()
                                .child(
                                    Radio::new("export-space-srgb")
                                        .checked(space == ExportSpace::Srgb)
                                        .label(SharedString::from(t!("export.space_srgb")))
                                        .on_click(move |_, _, cx| {
                                            state_srgb.update(cx, |s, cx| {
                                                s.set_space(ExportSpace::Srgb, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Radio::new("export-space-p3")
                                        .checked(space == ExportSpace::DisplayP3)
                                        .label(SharedString::from(t!("export.space_p3")))
                                        .on_click(move |_, _, cx| {
                                            state_p3.update(cx, |s, cx| {
                                                s.set_space(ExportSpace::DisplayP3, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Radio::new("export-space-adobe")
                                        .checked(space == ExportSpace::AdobeRgb)
                                        .disabled(!allow_adobe)
                                        .label(SharedString::from(t!("export.space_adobe")))
                                        .on_click(move |_, _, cx| {
                                            state_adobe.update(cx, |s, cx| {
                                                s.set_space(ExportSpace::AdobeRgb, cx);
                                            });
                                        }),
                                ),
                        ),
                )
                .child(
                    Surface::card()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .p_3()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(t!("export.summary_size"))
                                .child(div().tabular_nums().text_color(theme.foreground).child(
                                    format!("{} × {}", photo_size.width, photo_size.height),
                                )),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(if paper_name.is_some() {
                                    t!("export.summary_stock")
                                } else {
                                    t!("export.summary_reversal_stock")
                                })
                                .child(div().font_medium().text_color(theme.foreground).child(
                                    match &paper_name {
                                        Some(paper) => format!("{film_name} → {paper}"),
                                        None => film_name.to_string(),
                                    },
                                )),
                        )
                        .child(Line::horizontal())
                        .child(div().pt_0p5().child(if paper_name.is_some() {
                            t!("export.summary_metadata")
                        } else {
                            t!("export.summary_metadata_reversal")
                        })),
                );

        studio_dialog(
            dialog,
            t!("export.dialog_title"),
            dialog_content().child(body),
            cx,
        )
        .width(px(468.0))
        .on_ok(move |_, window, cx| {
            let chosen = state_enter.read(cx);
            let fmt = chosen.format();
            let sp = chosen.space();
            let q = chosen.quality();
            confirm_enter(fmt, sp, q, window, cx);
            true
        })
        .footer(
            studio_dialog_footer(cx)
                .child(
                    div().flex_none().child(
                        DialogClose::new()
                            .trigger(|button| button.labeled().label(t!("command.cancel"))),
                    ),
                )
                .child(
                    Button::new("export-confirm")
                        .primary()
                        .labeled()
                        .icon(studio_icon(LucideIcon::Download).xsmall())
                        .label(t!("export.confirm_button"))
                        .on_click(move |_, window, cx| {
                            let chosen = state_ok.read(cx);
                            let fmt = chosen.format();
                            let sp = chosen.space();
                            let q = chosen.quality();
                            window.close_dialog(cx);
                            confirm(fmt, sp, q, window, cx);
                        }),
                ),
        )
    });
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{ensure_extension, suggested_filename};
    use crate::export::ExportFormat;

    #[test]
    fn suggests_and_ensures_extensions() {
        assert_eq!(
            suggested_filename(Path::new("/photos/IMG_0001.CR3"), ExportFormat::Jpeg8),
            "IMG_0001.jpg"
        );
        assert_eq!(
            suggested_filename(Path::new("/photos/IMG_0001.dng"), ExportFormat::Tiff16),
            "IMG_0001.tif"
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/out/photo"), ExportFormat::Jpeg8),
            PathBuf::from("/out/photo.jpg")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/out/photo.JPEG"), ExportFormat::Jpeg8),
            PathBuf::from("/out/photo.JPEG")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/out/photo.v1"), ExportFormat::Tiff16),
            PathBuf::from("/out/photo.v1.tif")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/out/photo.tiff"), ExportFormat::Tiff16),
            PathBuf::from("/out/photo.tiff")
        );
    }
}
