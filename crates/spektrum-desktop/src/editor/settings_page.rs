//! 应用通用设置弹窗：银白浅色（Silver）/ 暗钛深色（Titanium）双主题实时切换、
//! 深炭光学观片舱中性衬底设置、用户数据目录与关于入口。

use std::borrow::Cow;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

use crate::assets::brand_icon_small;
use crate::locale;
use crate::settings::{AppSettings, AppearanceMode, LanguagePref, StageMatTone};
use crate::sidecar::user_dir;
use crate::theme::{self, StudioTokens};
use crate::ui::{InstrumentDivider, InstrumentStyleExt as _, InstrumentSurface, InstrumentTier};

/// 设置弹窗向编辑器发出的操作事件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPageEvent {
    OpenAbout,
    /// 界面语言变了：编辑器要刷新菜单和缓存在控件里的文字。
    LanguageChanged,
}

/// 打开独立「通用设置」弹窗（`⌘,` / `Ctrl+,` 与顶栏入口）。
pub fn open_settings_dialog(page: Entity<SettingsPage>, window: &mut Window, cx: &mut App) {
    page.update(cx, |view, cx| view.sync_from_global(window, cx));
    window.open_dialog(cx, move |dialog, _window, cx| {
        let tokens = StudioTokens::of(cx);
        dialog
            .w(px(560.0))
            .title(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Settings)
                            .xsmall()
                            .text_color(tokens.text_secondary),
                    )
                    .child(t!("settings.title")),
            )
            .child(
                div()
                    .max_h(px(540.0))
                    .overflow_y_scrollbar()
                    .child(page.clone()),
            )
            .footer(DialogFooter::new().child(
                DialogClose::new().trigger(|button| button.small().label(t!("command.close"))),
            ))
    });
}

/// 实时生效的桌面端设置视图。
pub struct SettingsPage;

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

impl SettingsPage {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }

    /// 外部改了设置（例如顶栏一键切主题、衬底快切或面板折叠快捷键）时刷新视图显示。
    pub fn sync_from_global(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn update_and_save(
        &mut self,
        mutate: impl FnOnce(&mut AppSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = current_settings(cx);
        mutate(&mut settings);
        theme::apply_settings(settings, window, cx);
        settings.save();
        self.sync_from_global(window, cx);
    }

    fn reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = current_settings(cx);
        let defaults = AppSettings {
            sidebar_visible: current.sidebar_visible,
            inspector_visible: current.inspector_visible,
            filmstrip_visible: current.filmstrip_visible,
            export_format: current.export_format,
            export_space: current.export_space,
            // 界面语言不随「恢复默认设置」改变（和 Web 端一致）。
            language: current.language,
            ..AppSettings::default()
        };
        theme::apply_settings(defaults, window, cx);
        defaults.save();
        self.sync_from_global(window, cx);
    }

    fn set_language(
        &mut self,
        language: LanguagePref,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = locale::resolve(current_settings(cx).language);
        self.update_and_save(|s| s.language = language, window, cx);
        if locale::apply(language) != before {
            cx.emit(SettingsPageEvent::LanguageChanged);
        }
    }
}

fn current_settings(cx: &App) -> AppSettings {
    cx.try_global::<AppSettings>().copied().unwrap_or_default()
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let settings = current_settings(cx);
        let mono_font = theme.mono_font_family.clone();
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let transparent = theme.transparent;

        let section_title = |icon: IconName, title: Cow<'static, str>, desc: Cow<'static, str>| {
            v_flex()
                .gap_0p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(icon).xsmall().text_color(muted_fg))
                        .child(div().text_sm().font_semibold().text_color(fg).child(title)),
                )
                .child(div().text_xs().text_color(muted_fg).child(desc))
        };

        let appearance_option = |id: &'static str,
                                 icon: Option<IconName>,
                                 label: Cow<'static, str>,
                                 mode: AppearanceMode| {
            let active = settings.appearance == mode;
            let text_col = if active { fg } else { muted_fg };
            h_flex()
                .id(id)
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded(tokens.segment_radius)
                .border_1()
                .cursor_pointer()
                .text_xs()
                .when(active, |el| el.font_semibold())
                .when(!active, |el| el.font_medium())
                .text_color(text_col)
                .when(active, |el| {
                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                })
                .when(!active, |el| {
                    el.border_color(transparent)
                        .hover(move |s| s.text_color(fg))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.update_and_save(|s| s.appearance = mode, window, cx);
                }))
                .when_some(icon, |row, ic| {
                    row.child(Icon::new(ic).xsmall().text_color(text_col))
                })
                .child(label)
        };

        let mat_option = |id: &'static str, label: Cow<'static, str>, tone: StageMatTone| {
            let active = settings.stage_mat == tone
                || (settings.stage_mat == StageMatTone::FollowTheme
                    && tone == StageMatTone::DarkCharcoal);
            let swatch = StudioTokens::stage_mat_color(tokens.is_dark, tone);
            let text_col = if active { fg } else { muted_fg };
            h_flex()
                .id(id)
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded(tokens.segment_radius)
                .border_1()
                .cursor_pointer()
                .text_xs()
                .when(active, |el| el.font_semibold())
                .when(!active, |el| el.font_medium())
                .text_color(text_col)
                .when(active, |el| {
                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                })
                .when(!active, |el| {
                    el.border_color(transparent)
                        .hover(move |s| s.text_color(fg))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.update_and_save(|s| s.stage_mat = tone, window, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .size(px(10.0))
                        .rounded(px(2.5))
                        .bg(swatch)
                        .border_1()
                        .border_color(tokens.hairline_border),
                )
                .child(label)
        };

        let current_locale = locale::resolve(settings.language);
        let language_option = |id: &'static str, label: Cow<'static, str>, pref: LanguagePref| {
            let active = locale::resolve(pref) == current_locale;
            let text_col = if active { fg } else { muted_fg };
            h_flex()
                .id(id)
                .items_center()
                .px_2p5()
                .py_1()
                .rounded(tokens.segment_radius)
                .border_1()
                .cursor_pointer()
                .text_xs()
                .when(active, |el| el.font_semibold())
                .when(!active, |el| el.font_medium())
                .text_color(text_col)
                .when(active, |el| {
                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                })
                .when(!active, |el| {
                    el.border_color(transparent)
                        .hover(move |s| s.text_color(fg))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_language(pref, window, cx);
                }))
                .child(label)
        };

        let user_data_path = user_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| t!("settings.user_dir_unavailable").into_owned());

        let appearance_section = InstrumentSurface::section()
            .flex()
            .flex_col()
            .p_4()
            .gap_3p5()
            .child(section_title(
                IconName::Palette,
                t!("settings.appearance_section"),
                t!("settings.appearance_desc"),
            ))
            // 机身双主题（银白浅色 Silver / 暗钛深色 Titanium / 跟随系统）
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child(t!("settings.theme_mode")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(t!("settings.theme_mode_desc")),
                            ),
                    )
                    .child(
                        InstrumentSurface::recessed()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .p(px(2.0))
                            .gap(px(2.0))
                            .child(appearance_option(
                                "appearance-light",
                                Some(IconName::Sun),
                                t!("settings.theme_light"),
                                AppearanceMode::Light,
                            ))
                            .child(appearance_option(
                                "appearance-dark",
                                Some(IconName::Moon),
                                t!("settings.theme_dark"),
                                AppearanceMode::Dark,
                            ))
                            .child(appearance_option(
                                "appearance-system",
                                None,
                                t!("settings.theme_system"),
                                AppearanceMode::System,
                            )),
                    ),
            )
            .child(InstrumentDivider::horizontal())
            // 光学观片舱 100% 不透明中性衬底选择（深炭 / 18% 中灰 / 纯黑）
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child(t!("settings.stage_mat")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(t!("settings.stage_mat_desc")),
                            ),
                    )
                    .child(
                        InstrumentSurface::recessed()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .p(px(2.0))
                            .gap(px(2.0))
                            .child(mat_option(
                                "mat-dark-charcoal",
                                t!("settings.stage_mat_charcoal"),
                                StageMatTone::DarkCharcoal,
                            ))
                            .child(mat_option(
                                "mat-neutral-gray",
                                t!("settings.stage_mat_gray"),
                                StageMatTone::NeutralGray,
                            ))
                            .child(mat_option(
                                "mat-deep-black",
                                t!("settings.stage_mat_black"),
                                StageMatTone::DeepBlack,
                            )),
                    ),
            );

        let workspace_section = InstrumentSurface::section()
            .flex()
            .flex_col()
            .p_3p5()
            .gap_3()
            .child(section_title(
                IconName::HardDrive,
                t!("settings.workspace_section"),
                t!("settings.workspace_desc"),
            ))
            // 界面语言（UX-08）：按「中、英、韩、俄、德、西、日」顺序排列，切换立即生效
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::Globe).xsmall().text_color(muted_fg))
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(fg)
                                            .child(t!("settings.language")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(t!("settings.language_desc")),
                                    ),
                            ),
                    )
                    .child(
                        InstrumentSurface::recessed()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .p(px(2.0))
                            .gap(px(2.0))
                            .child(language_option(
                                "language-zh",
                                t!("settings.language_zh"),
                                LanguagePref::Chinese,
                            ))
                            .child(language_option(
                                "language-en",
                                t!("settings.language_en"),
                                LanguagePref::English,
                            ))
                            .child(language_option(
                                "language-ko",
                                t!("settings.language_ko"),
                                LanguagePref::Korean,
                            ))
                            .child(language_option(
                                "language-ru",
                                t!("settings.language_ru"),
                                LanguagePref::Russian,
                            ))
                            .child(language_option(
                                "language-de",
                                t!("settings.language_de"),
                                LanguagePref::German,
                            ))
                            .child(language_option(
                                "language-es",
                                t!("settings.language_es"),
                                LanguagePref::Spanish,
                            ))
                            .child(language_option(
                                "language-ja",
                                t!("settings.language_ja"),
                                LanguagePref::Japanese,
                            )),
                    ),
            )
            .child(InstrumentDivider::horizontal())
            // 用户目录路径（底线 4）
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child(t!("settings.user_dir")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(t!("settings.user_dir_desc")),
                    )
                    .child(
                        InstrumentSurface::badge()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .font_family(mono_font.clone())
                            .text_xs()
                            .text_color(fg)
                            .child(user_data_path),
                    ),
            );

        let about_section = InstrumentSurface::section()
            .flex()
            .flex_col()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(
                                brand_icon_small()
                                    .flex_none()
                                    .size(px(30.0))
                                    .rounded(px(5.0)),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(fg)
                                                    .child("Spektrum"),
                                            )
                                            .child(
                                                InstrumentSurface::badge()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .font_family(mono_font)
                                                    .text_xs()
                                                    .text_color(muted_fg)
                                                    .child(format!(
                                                        "v{}",
                                                        env!("CARGO_PKG_VERSION")
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(t!("settings.about_desc")),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("settings-open-about")
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Info)
                                    .label(t!("command.about"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(SettingsPageEvent::OpenAbout);
                                    })),
                            )
                            .child(
                                Button::new("settings-reset-defaults")
                                    .ghost()
                                    .xsmall()
                                    .label(t!("settings.reset_defaults"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_defaults(window, cx);
                                    })),
                            ),
                    ),
            );

        v_flex()
            .w_full()
            .gap_3()
            .pr_1()
            .child(appearance_section)
            .child(workspace_section)
            .child(about_section)
    }
}
