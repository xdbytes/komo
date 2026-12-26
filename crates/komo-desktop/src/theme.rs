//! Komo 桌面端视觉设计系统（细线风格，D-59）。
//!
//! 总设计规范见 `docs/design/design-system.md`，桌面端特化布局见 `docs/design/desktop-ui.md`。
//! 所有颜色、圆角与空间尺均由 `docs/design/tokens.json` 经 `scripts/gen-design-tokens.py`
//! 自动生成至 [`crate::theme_tokens`]，视图代码不得散落原始 hex / rgb / hsla 字面量。

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{Anchor, App, BoxShadow, Hsla, Pixels, Window, WindowBackgroundAppearance, px};

use crate::settings::{AppSettings, AppearanceMode, StageMatTone};
use crate::theme_tokens::{self, THEME_JSON};
use crate::ui::SurfaceTier;

pub use crate::theme_tokens::{
    DARK_THEME_NAME, FILM_PANEL_WIDTH_REMS, FILMSTRIP_HEIGHT_REMS, INSPECTOR_WIDTH_REMS,
    LIGHT_THEME_NAME, PANE_HEADER_HEIGHT_REMS, TITLEBAR_HEIGHT_REMS,
};

/// 基准测试窗口估算尺寸时，预览区之外需要预留的横向 rem（基准测试默认折叠左侧胶片栏与底部照片条）。
pub const CHROME_EXTRA_WIDTH_REMS: f32 = INSPECTOR_WIDTH_REMS + 0.25;
/// 基准测试窗口估算尺寸时，预览区之外需要预留的纵向 rem（顶栏 + 照片区页头 + 分隔线余量）。
pub const CHROME_EXTRA_HEIGHT_REMS: f32 = TITLEBAR_HEIGHT_REMS + PANE_HEADER_HEIGHT_REMS + 0.25;

/// 窗口底层不透明（没有模糊开销，桌面颜色也不会透进来）。
pub const fn window_background() -> WindowBackgroundAppearance {
    WindowBackgroundAppearance::Opaque
}

/// 注册浅色 / 深色两套主题，写入全局用户设置并同步初始外观。
/// 在 `gpui_kit::init(cx)` 之后立即调用。
pub fn init(settings: AppSettings, cx: &mut App) {
    cx.set_global(settings);

    if let Err(error) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEME_JSON) {
        log::error!("加载 Komo 主题配置失败：{error:#}");
        return;
    }
    let light = ThemeRegistry::global(cx)
        .themes()
        .get(LIGHT_THEME_NAME)
        .cloned();
    let dark = ThemeRegistry::global(cx)
        .themes()
        .get(DARK_THEME_NAME)
        .cloned();

    Theme::update(cx, |theme| {
        if let Some(light) = light {
            theme.light_theme = light;
        }
        if let Some(dark) = dark {
            theme.dark_theme = dark;
        }
        theme.radius = px(theme_tokens::RADIUS_CONTROL);
        theme.radius_lg = px(theme_tokens::RADIUS_CARD);
        theme.window_radius = px(0.0);
        theme.shadow = false;
        // 所有轻提示通知从窗口顶部正中弹出，避免遮挡右侧参数栏按钮与滑块。
        theme.notification.placement = Anchor::TopCenter;
    });
    apply_appearance(settings.appearance, None, cx);
}

/// 按设置切换外观主题（`System` 同步窗口/系统外观，`Light` / `Dark` 显式锁定）。
pub fn apply_appearance(mode: AppearanceMode, window: Option<&mut Window>, cx: &mut App) {
    match mode {
        AppearanceMode::System => Theme::sync_system_appearance(window, cx),
        AppearanceMode::Light => Theme::change(ThemeMode::Light, window, cx),
        AppearanceMode::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
}

/// 窗口外观变化时同步主题（仅在「跟随系统」模式下生效）。
pub fn sync_with_window(window: &mut Window, cx: &mut App) {
    let settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
    window.set_background_appearance(window_background());
    apply_appearance(settings.appearance, Some(window), cx);
}

/// 应用并实时刷新全局设置（立即切换主题与照片背景）。
pub fn apply_settings(settings: AppSettings, window: &mut Window, cx: &mut App) {
    cx.set_global(settings);
    window.set_background_appearance(window_background());
    apply_appearance(settings.appearance, Some(window), cx);
    cx.refresh_windows();
}

/// 一种公用表面的完整样式。
#[derive(Clone, Debug)]
pub struct SurfaceStyle {
    pub background: Hsla,
    pub border: Option<Hsla>,
    pub radius: Pixels,
    pub shadows: Vec<BoxShadow>,
}

/// 应用级语义设计令牌（零饱和度中性灰阶 + 只标记改动的红）。
#[derive(Clone, Copy, Debug)]
pub struct StudioTokens {
    pub is_dark: bool,
    // ── 底色与细线 ──
    /// 所有面板共用的底色（浅 `#FAFAFA` / 深 `#141414`）。
    pub background: Hsla,
    /// 弹窗、菜单、浮层的底色。
    pub surface_raised: Hsla,
    /// 分段选择器底、缩略图占位（半透明）。
    pub fill: Hsla,
    /// 分段选择器里选中块的底色。
    pub fill_active: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub hover_overlay: Hsla,
    /// 照片画布与缩略图正后方的 100% 不透明中性背景（严防色偏）。
    pub stage_surface: Hsla,
    /// 片边、日期印记预览用的片基黑。
    pub film_base: Hsla,
    // ── 文字与唯一强调色 ──
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    /// 只用于改过的参数、溢出警示和破坏性操作（浅 `#C83322` / 深 `#D83A28`）。
    pub accent_red: Hsla,
    /// 叠在照片上的标签（EXIF / 100% / 原图对比）。
    pub hud_overlay_fill: Hsla,
    pub hud_overlay_text: Hsla,
    // ── 语义功能色 ──
    /// 提醒小标签（8 位提示、假定色彩配置、未保存等）。
    pub notice_bg: Hsla,
    pub notice_fg: Hsla,
    pub notice_border: Hsla,
    /// 印放青 / 品 / 黄滤色标签前的 5.5 px 圆点。
    pub filter_cyan: Hsla,
    pub filter_magenta: Hsla,
    pub filter_yellow: Hsla,
    /// 黑白负片镜头滤镜（黄 No. 8、橙 No. 21、红 No. 25、绿 No. 58）选项上的圆点。
    pub lens_yellow: Hsla,
    pub lens_orange: Hsla,
    pub lens_red: Hsla,
    pub lens_green: Hsla,
    /// 滑块：细轨、偏移段和圆钮。
    pub slider_track: Hsla,
    pub slider_fill: Hsla,
    pub slider_knob: Hsla,
    pub slider_knob_border: Hsla,
    /// 直方图：中性亮度包络 + 低饱和 RGB 细线 + 红溢出点。
    pub hist_luma_fill: Hsla,
    pub hist_luma_stroke: Hsla,
    pub hist_red: Hsla,
    pub hist_green: Hsla,
    pub hist_blue: Hsla,
    pub hist_grid: Hsla,
    pub hist_clip_idle: Hsla,
    pub hist_clip_active: Hsla,
    // ── 圆角（面板一律直角）──
    /// 浮层（10 px）。
    pub dialog_radius: Pixels,
    /// 弹窗里的分组卡（8 px）。
    pub card_radius: Pixels,
    /// 按钮、分段选择器底、输入框（6 px）。
    pub control_radius: Pixels,
    /// 分段选中块、缩略图、小标签（4 px）。
    pub segment_radius: Pixels,
}

impl StudioTokens {
    pub fn of(cx: &App) -> Self {
        let settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        Self::for_state(cx.theme().is_dark(), settings.stage_mat)
    }

    pub fn for_state(is_dark: bool, stage_mat: StageMatTone) -> Self {
        let p = if is_dark {
            theme_tokens::dark_palette()
        } else {
            theme_tokens::light_palette()
        };

        Self {
            is_dark,
            background: p.background,
            surface_raised: p.surface_raised,
            fill: p.fill,
            fill_active: p.fill_active,
            line: p.line,
            line_strong: p.line_strong,
            hover_overlay: p.hover_overlay,
            stage_surface: Self::stage_mat_color(is_dark, stage_mat),
            film_base: p.film_base,
            text_primary: p.text_primary,
            text_secondary: p.text_secondary,
            text_tertiary: p.text_tertiary,
            accent_red: p.accent_red,
            hud_overlay_fill: theme_tokens::hud_overlay_fill(),
            hud_overlay_text: theme_tokens::hud_overlay_text(),
            notice_bg: p.notice_bg,
            notice_fg: p.notice_fg,
            notice_border: p.notice_border,
            filter_cyan: p.filter_cyan,
            filter_magenta: p.filter_magenta,
            filter_yellow: p.filter_yellow,
            lens_yellow: p.lens_yellow,
            lens_orange: p.lens_orange,
            lens_red: p.lens_red,
            lens_green: p.lens_green,
            slider_track: p.slider_track,
            slider_fill: p.slider_fill,
            slider_knob: p.slider_knob,
            slider_knob_border: p.slider_knob_border,
            hist_luma_fill: p.hist_luma_fill,
            hist_luma_stroke: p.hist_luma_stroke,
            hist_red: p.hist_red,
            hist_green: p.hist_green,
            hist_blue: p.hist_blue,
            hist_grid: p.hist_grid,
            hist_clip_idle: p.hist_clip_idle,
            hist_clip_active: p.accent_red,
            dialog_radius: px(theme_tokens::RADIUS_DIALOG),
            card_radius: px(theme_tokens::RADIUS_CARD),
            control_radius: px(theme_tokens::RADIUS_CONTROL),
            segment_radius: px(theme_tokens::RADIUS_SEGMENT),
        }
    }

    /// 照片背景色：严格 100% 不透明、零饱和度；浅色主题下默认也用深炭。
    pub fn stage_mat_color(is_dark: bool, tone: StageMatTone) -> Hsla {
        match tone {
            StageMatTone::FollowTheme => {
                if is_dark {
                    theme_tokens::stage_mat_follow_dark()
                } else {
                    theme_tokens::stage_mat_follow_light()
                }
            }
            StageMatTone::NeutralGray => theme_tokens::stage_mat_neutral_gray(),
            StageMatTone::DarkCharcoal => theme_tokens::stage_mat_dark_charcoal(),
            StageMatTone::DeepBlack => theme_tokens::stage_mat_deep_black(),
        }
    }

    /// 解析公用表面的样式。除浮层外都没有投影，任何表面都没有内阴影和高光。
    pub fn surface(&self, tier: SurfaceTier) -> SurfaceStyle {
        let flat = |background: Hsla, border: Option<Hsla>, radius: Pixels| SurfaceStyle {
            background,
            border,
            radius,
            shadows: Vec::new(),
        };
        let clear = Hsla::transparent_black();
        match tier {
            SurfaceTier::Base => flat(self.background, None, px(0.0)),
            SurfaceTier::Card => flat(clear, Some(self.line), self.card_radius),
            SurfaceTier::Popover => SurfaceStyle {
                shadows: vec![
                    BoxShadow::new(px(0.0), px(8.0), Hsla::black().opacity(0.18))
                        .blur_radius(px(24.0)),
                ],
                ..flat(
                    self.surface_raised,
                    Some(self.line_strong),
                    self.dialog_radius,
                )
            },
            SurfaceTier::Fill => flat(self.fill, None, self.control_radius),
            SurfaceTier::Selected => flat(self.fill_active, None, self.segment_radius),
            SurfaceTier::Outline => flat(clear, Some(self.line), self.control_radius),
            SurfaceTier::OutlineActive => {
                flat(self.fill, Some(self.line_strong), self.control_radius)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeRegistry;

    use super::{DARK_THEME_NAME, LIGHT_THEME_NAME, StudioTokens, THEME_JSON};
    use crate::settings::StageMatTone;
    use crate::ui::SurfaceTier;

    #[test]
    fn theme_json_parses_both_light_and_dark() {
        let mut registry = ThemeRegistry::default();
        registry
            .load_themes_from_str(THEME_JSON)
            .expect("内置主题 JSON 必须有效");
        assert!(registry.themes().contains_key(LIGHT_THEME_NAME));
        assert!(registry.themes().contains_key(DARK_THEME_NAME));
    }

    #[test]
    fn surfaces_are_neutral_and_flat() {
        for is_dark in [false, true] {
            for mat in StageMatTone::ALL {
                let tokens = StudioTokens::for_state(is_dark, mat);
                // 照片背景、面板底和浮层底严格不透明、零饱和度，不影响看颜色。
                for surface in [
                    tokens.stage_surface,
                    tokens.background,
                    tokens.surface_raised,
                    tokens.film_base,
                ] {
                    assert_eq!(surface.a, 1.0);
                    assert_eq!(surface.s, 0.0);
                }

                for tier in SurfaceTier::ALL {
                    let style = tokens.surface(tier);
                    assert_eq!(style.background.s, 0.0, "{tier:?} 底色带颜色");
                    assert!(f32::from(style.radius) <= 10.0, "{tier:?} 圆角超限");
                    // 只有浮层有投影，且不许有内阴影。
                    assert_eq!(!style.shadows.is_empty(), tier == SurfaceTier::Popover);
                    assert!(style.shadows.iter().all(|shadow| !shadow.inset));
                }
            }
        }
    }
}
