//! 应用通用设置页面：内嵌在主舞台浮卡中，无暗色遮罩，拖动「毛玻璃透明度」滑块时
//! 全窗 8 层毛玻璃材质与系统硬件磨砂底层实时联动预览。

use std::borrow::Cow;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

use crate::assets::brand_icon_small;
use crate::settings::{
    AppSettings, AppearanceMode, DEFAULT_GLASS_TRANSPARENCY, MAX_GLASS_TRANSPARENCY, StageMatTone,
};
use crate::sidecar::user_dir;
use crate::theme::{self, StudioTokens};
use crate::ui::{GlassStyleExt as _, GlassSurface, GlassTier};

/// 设置页向编辑器发出的操作事件（如跳转打开「关于」弹窗或同步左侧栏展开状态）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPageEvent {
    OpenAbout,
    SidebarVisibilityChanged(bool),
}

/// 实时生效的桌面端设置视图。
pub struct SettingsPage {
    glass_slider: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

impl SettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_pct = current_settings(cx).glass_transparency * 100.0;
        let glass_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max((MAX_GLASS_TRANSPARENCY * 100.0).round())
                .step(1.0)
                .default_value(initial_pct)
        });
        let sub = cx.subscribe_in(&glass_slider, window, Self::on_glass_slider);
        Self {
            glass_slider,
            _subscriptions: vec![sub],
        }
    }

    /// 外部改了设置（例如侧栏快捷键）时刷新视图显示。
    pub fn sync_from_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pct = (current_settings(cx).glass_transparency * 100.0).round();
        self.glass_slider
            .update(cx, |slider, cx| slider.set_value(pct, window, cx));
        cx.notify();
    }

    fn on_glass_slider(
        &mut self,
        _: &Entity<SliderState>,
        event: &SliderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = *event;
        let pct = match value {
            SliderValue::Single(v) => v,
            SliderValue::Range(v, _) => v,
        };
        let transparency = AppSettings::clamp_transparency(pct / 100.0);
        let mut settings = current_settings(cx);
        let changed = (settings.glass_transparency - transparency).abs() > 1e-4;
        if changed {
            settings.glass_transparency = transparency;
            theme::apply_settings(settings, window, cx);
        }
        if matches!(event, SliderEvent::Release(_)) {
            settings.glass_transparency = transparency;
            settings.save();
        }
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
        settings.glass_transparency = AppSettings::clamp_transparency(settings.glass_transparency);
        theme::apply_settings(settings, window, cx);
        settings.save();
        self.sync_from_global(window, cx);
    }

    fn set_glass_preset(&mut self, value: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.update_and_save(|s| s.glass_transparency = value, window, cx);
    }

    fn reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = AppSettings::default();
        theme::apply_settings(defaults, window, cx);
        defaults.save();
        self.sync_from_global(window, cx);
        cx.emit(SettingsPageEvent::SidebarVisibilityChanged(
            defaults.sidebar_visible,
        ));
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
        let glass_pct = (settings.glass_transparency * 100.0).round() as u32;
        let glass_supported = theme::platform_supports_glass();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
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

        let appearance_pill = |id: &'static str,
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
                .rounded_full()
                .border_1()
                .text_xs()
                .font_medium()
                .text_color(text_col)
                .when(active, |el| el.glass_surface(GlassTier::PillActive, cx))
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

        let glass_preset_btn = |id: &'static str, label: Cow<'static, str>, target: f32| {
            let active = (settings.glass_transparency - target).abs() < 0.015;
            Button::new(id)
                .map(|btn| if active { btn.outline() } else { btn.ghost() })
                .xsmall()
                .label(label)
                .selected(active)
                .disabled(!glass_supported)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_glass_preset(target, window, cx);
                }))
        };

        let mat_option = |id: &'static str, label: Cow<'static, str>, tone: StageMatTone| {
            let active = settings.stage_mat == tone;
            let swatch = StudioTokens::stage_mat_color(tokens.is_dark, tone);
            let text_col = if active { fg } else { muted_fg };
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
                .text_color(text_col)
                .when(active, |el| el.glass_surface(GlassTier::PillActive, cx))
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
                        .rounded_full()
                        .bg(swatch)
                        .border_1()
                        .border_color(tokens.pane_divider),
                )
                .child(label)
        };

        let sidebar_pill = |id: &'static str, label: Cow<'static, str>, value: bool| {
            let active = settings.sidebar_visible == value;
            let text_col = if active { fg } else { muted_fg };
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_full()
                .border_1()
                .text_xs()
                .font_medium()
                .text_color(text_col)
                .when(active, |el| el.glass_surface(GlassTier::PillActive, cx))
                .when(!active, |el| {
                    el.border_color(transparent)
                        .hover(move |s| s.text_color(fg))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if current_settings(cx).sidebar_visible != value {
                        this.update_and_save(|s| s.sidebar_visible = value, window, cx);
                        cx.emit(SettingsPageEvent::SidebarVisibilityChanged(value));
                    }
                }))
                .child(label)
        };

        let user_data_path = user_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| t!("settings.user_dir_unavailable").into_owned());

        let appearance_section = GlassSurface::section()
            .flex()
            .flex_col()
            .p_4()
            .gap_4()
            .child(section_title(
                IconName::Palette,
                t!("settings.appearance_section"),
                t!("settings.appearance_desc"),
            ))
            // 外观模式（系统 / 浅色 / 深色）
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
                        GlassSurface::pill_track()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .p(px(2.5))
                            .gap_0p5()
                            .child(appearance_pill(
                                "appearance-system",
                                None,
                                t!("settings.theme_system"),
                                AppearanceMode::System,
                            ))
                            .child(appearance_pill(
                                "appearance-light",
                                Some(IconName::Sun),
                                t!("settings.theme_light"),
                                AppearanceMode::Light,
                            ))
                            .child(appearance_pill(
                                "appearance-dark",
                                Some(IconName::Moon),
                                t!("settings.theme_dark"),
                                AppearanceMode::Dark,
                            )),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
            // 毛玻璃透明度滑块 + 实时百分比 + 快捷档位
            .child(
                v_flex()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(fg)
                                            .child(t!("settings.glass_transparency")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(t!("settings.glass_transparency_desc")),
                                    ),
                            )
                            .child(
                                GlassSurface::badge()
                                    .flex_none()
                                    .px_2()
                                    .py_0p5()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(format!("{glass_pct}%")),
                            ),
                    )
                    .child(
                        Slider::new(&self.glass_slider)
                            .disabled(!glass_supported)
                            .accessibility_label(t!("settings.glass_transparency")),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(glass_preset_btn(
                                        "glass-preset-solid",
                                        t!("settings.glass_preset_solid"),
                                        0.0,
                                    ))
                                    .child(glass_preset_btn(
                                        "glass-preset-standard",
                                        t!("settings.glass_preset_standard"),
                                        DEFAULT_GLASS_TRANSPARENCY,
                                    ))
                                    .child(glass_preset_btn(
                                        "glass-preset-airy",
                                        t!("settings.glass_preset_airy"),
                                        0.72,
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child("0% – 85%"),
                            ),
                    )
                    .when(!glass_supported, |col| {
                        col.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded(tokens.control_radius)
                                .bg(tokens.notice_bg)
                                .border_1()
                                .border_color(tokens.notice_border)
                                .text_xs()
                                .text_color(tokens.notice_fg)
                                .child(t!("settings.glass_unsupported_hint")),
                        )
                    }),
            )
            .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
            // 照片正后方 100% 不透明中性衬底选择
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
                        GlassSurface::pill_track()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .p(px(2.5))
                            .gap_0p5()
                            .child(mat_option(
                                "mat-follow-theme",
                                t!("settings.stage_mat_follow"),
                                StageMatTone::FollowTheme,
                            ))
                            .child(mat_option(
                                "mat-neutral-gray",
                                t!("settings.stage_mat_gray"),
                                StageMatTone::NeutralGray,
                            ))
                            .child(mat_option(
                                "mat-dark-charcoal",
                                t!("settings.stage_mat_charcoal"),
                                StageMatTone::DarkCharcoal,
                            ))
                            .child(mat_option(
                                "mat-deep-black",
                                t!("settings.stage_mat_black"),
                                StageMatTone::DeepBlack,
                            )),
                    ),
            );

        let workspace_section = GlassSurface::section()
            .flex()
            .flex_col()
            .p_4()
            .gap_3p5()
            .child(section_title(
                IconName::HardDrive,
                t!("settings.workspace_section"),
                t!("settings.workspace_desc"),
            ))
            // 左侧文件栏默认状态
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
                                    .child(t!("settings.sidebar_default")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(t!("settings.sidebar_default_desc")),
                            ),
                    )
                    .child(
                        GlassSurface::pill_track()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .p(px(2.5))
                            .gap_0p5()
                            .child(sidebar_pill(
                                "sidebar-opt-show",
                                t!("settings.option_shown"),
                                true,
                            ))
                            .child(sidebar_pill(
                                "sidebar-opt-hide",
                                t!("settings.option_hidden"),
                                false,
                            )),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
            // 界面语言说明（UX-08）
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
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
                        GlassSurface::badge()
                            .flex_none()
                            .px_2()
                            .py_0p5()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(t!("settings.language_auto")),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(tokens.pane_divider))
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
                        GlassSurface::badge()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .font_family(mono_font.clone())
                            .text_xs()
                            .text_color(fg)
                            .child(user_data_path),
                    ),
            );

        let about_section = GlassSurface::section()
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
                                    .rounded(px(7.0)),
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
                                                GlassSurface::badge()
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

        div()
            .id("settings-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex().w_full().items_center().px_6().py_5().child(
                    v_flex()
                        .w_full()
                        .max_w(px(640.0))
                        .gap_4()
                        .child(appearance_section)
                        .child(workspace_section)
                        .child(about_section),
                ),
            )
    }
}
