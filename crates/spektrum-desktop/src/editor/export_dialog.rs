//! 导出对话框（OUT-01，D-36 第 7 条）：
//! 选择格式（JPEG 8 位固定质量 95 / TIFF 16 位无损压缩）与色彩空间（JPEG：sRGB / Display P3；
//! TIFF：sRGB / Display P3 / Adobe RGB），确认后弹出系统保存对话框并在后台分块渲染导出，不阻塞预览。

use std::path::{Path, PathBuf};

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::export_encode::ExportSpace;
use spektrum_core::pipeline::Size;

use crate::export::ExportFormat;
use crate::settings::AppSettings;
use crate::ui::{InstrumentDivider, InstrumentSurface};

/// 导出对话框保留的选项状态（在 `open_dialog` 之前创建为 `Entity`，遵循 gpui-kit 编码规范）。
/// 选项改动即写进用户设置，下次启动沿用上次的选择（和 Web 端一致）。
pub struct ExportDialogState {
    format: ExportFormat,
    space: ExportSpace,
}

impl ExportDialogState {
    pub fn new(settings: &AppSettings) -> Self {
        Self {
            format: settings.export_format,
            space: settings.export_space,
        }
    }

    /// 把当前选项写回用户设置（全局与 `settings.toml`）。
    fn remember(&self, cx: &mut Context<Self>) {
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        if settings.export_format == self.format && settings.export_space == self.space {
            return;
        }
        settings.export_format = self.format;
        settings.export_space = self.space;
        cx.set_global(settings);
        settings.save();
    }

    pub fn format(&self) -> ExportFormat {
        self.format
    }

    pub fn space(&self) -> ExportSpace {
        self.space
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

/// 打开导出配置对话框；点击「选择位置并导出…」关闭弹窗并回调所选格式与色彩空间。
///
/// 彩色正片（反转片）直扫时 `paper_name` 为 `None`。
#[allow(clippy::too_many_arguments)]
pub fn open_export_dialog(
    state: Entity<ExportDialogState>,
    photo_size: Size,
    film_name: SharedString,
    paper_name: Option<SharedString>,
    on_confirm: impl Fn(ExportFormat, ExportSpace, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let mono_font = theme.mono_font_family.clone();
        let current = state.read(cx);
        let format = current.format();
        let space = current.space();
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

        let body = v_flex()
            .gap_3p5()
            .child(
                InstrumentSurface::section()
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
                    ),
            )
            .child(
                InstrumentSurface::section()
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
                InstrumentSurface::section()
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
                            .child(
                                div()
                                    .font_family(mono_font)
                                    .text_color(theme.foreground)
                                    .child(format!("{} × {}", photo_size.width, photo_size.height)),
                            ),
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
                    .child(InstrumentDivider::horizontal())
                    .child(div().pt_0p5().child(if paper_name.is_some() {
                        t!("export.summary_metadata")
                    } else {
                        t!("export.summary_metadata_reversal")
                    })),
            );

        dialog
            .title(t!("export.dialog_title"))
            .width(px(468.0))
            .on_ok(move |_, window, cx| {
                let chosen = state_enter.read(cx);
                let fmt = chosen.format();
                let sp = chosen.space();
                confirm_enter(fmt, sp, window, cx);
                true
            })
            .child(body)
            .footer(
                DialogFooter::new()
                    .child(
                        DialogClose::new()
                            .trigger(|button| button.small().label(t!("command.cancel"))),
                    )
                    .child(
                        Button::new("export-confirm")
                            .primary()
                            .small()
                            .label(t!("export.confirm_button"))
                            .on_click(move |_, window, cx| {
                                let chosen = state_ok.read(cx);
                                let fmt = chosen.format();
                                let sp = chosen.space();
                                window.close_dialog(cx);
                                confirm(fmt, sp, window, cx);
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
