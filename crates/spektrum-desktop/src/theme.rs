//! Spektrum 桌面端视觉设计系统（工业机械仪器风 · Industrial Mechanical Instrument）。
//!
//! 总设计规范见 `docs/design/design-system.md`，桌面端特化布局见 `docs/design/desktop-ui.md`。
//! 所有颜色、圆角与空间尺均由 `docs/design/tokens.json` 经 `scripts/gen-design-tokens.py`
//! 自动生成至 [`crate::theme_tokens`]，视图代码不得散落原始 hex / rgb / hsla 字面量。

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{
    Anchor, App, Background, BoxShadow, Hsla, Pixels, Window, WindowBackgroundAppearance, px,
};

use crate::settings::{AppSettings, AppearanceMode, StageMatTone};
use crate::theme_tokens::{self, INSTRUMENT_THEME_JSON};
use crate::ui::InstrumentTier;

pub use crate::theme_tokens::{
    DARK_THEME_NAME, FILM_PANEL_WIDTH_REMS, FILMSTRIP_HEIGHT_REMS, INSPECTOR_WIDTH_REMS,
    LIGHT_THEME_NAME, PANE_HEADER_HEIGHT_REMS, SHELL_GAP_REMS, TITLEBAR_HEIGHT_REMS,
};

/// 基准测试窗口估算尺寸时，预览区之外需要预留的横向 rem（基准测试默认折叠左侧胶片栏与底部照片条）。
pub const CHROME_EXTRA_WIDTH_REMS: f32 = INSPECTOR_WIDTH_REMS + SHELL_GAP_REMS * 3.0 + 0.25;
/// 基准测试窗口估算尺寸时，预览区之外需要预留的纵向 rem（顶栏 + 舞台页头 + 底部边距 + 边框余量）。
pub const CHROME_EXTRA_HEIGHT_REMS: f32 =
    TITLEBAR_HEIGHT_REMS + PANE_HEADER_HEIGHT_REMS + SHELL_GAP_REMS + 0.25;

/// 窗口底层统一使用不透明实体机身材质（零硬件模糊开销，彻底隔离桌面色彩干扰）。
pub const fn window_background() -> WindowBackgroundAppearance {
    WindowBackgroundAppearance::Opaque
}

/// 注册 Spektrum Instrument 银白 / 暗钛双套主题，写入全局用户设置并同步初始外观。
/// 在 `gpui_kit::init(cx)` 之后立即调用。
pub fn init(settings: AppSettings, cx: &mut App) {
    cx.set_global(settings);

    if let Err(error) = ThemeRegistry::global_mut(cx).load_themes_from_str(INSTRUMENT_THEME_JSON) {
        log::error!("加载 Spektrum Instrument 主题配置失败：{error:#}");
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
        theme.window_radius = px(theme_tokens::RADIUS_PANE);
        theme.shadow = false;
        // 所有轻提示通知从窗口顶部正中弹出，避免遮挡右侧参数栏按钮与滑块。
        theme.notification.placement = Anchor::TopCenter;
    });
    apply_appearance(settings.appearance, None, cx);
}

/// 按设置切换外观主题（`System` 同步窗口/系统外观，`Light` 银白 / `Dark` 暗钛显式锁定）。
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

/// 应用并实时刷新全局设置（立即切换银白 / 暗钛主题与观片舱衬底，零闪烁）。
pub fn apply_settings(settings: AppSettings, window: &mut Window, cx: &mut App) {
    cx.set_global(settings);
    window.set_background_appearance(window_background());
    apply_appearance(settings.appearance, Some(window), cx);
    cx.refresh_windows();
}

/// 实体机加工表面的外沿极细描边。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstrumentEdge {
    pub color: Hsla,
    pub width: Pixels,
}

impl InstrumentEdge {
    fn hairline(color: Hsla) -> Self {
        Self {
            color,
            width: px(1.0),
        }
    }
}

/// 单层工业机械表面的完整材质配方：哑光纯色填充、极细外轮廓、精密小圆角及顶边受光高光/短促底影。
#[derive(Clone, Debug)]
pub struct InstrumentMaterial {
    pub background: Background,
    pub edge: Option<InstrumentEdge>,
    pub radius: Pixels,
    pub shadows: Vec<BoxShadow>,
}

/// 1 px 顶部受光内高光（模拟机加工金属平面倒角微反光）。
fn top_highlight_shadow(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.0))
        .spread_radius(px(0.0))
        .inset()
}

/// 1.5 px 凹槽内顶暗影（模拟 CNC 铣削凹槽上沿内倒角深度）。
fn recessed_top_shadow(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.5), color)
        .blur_radius(px(1.5))
        .spread_radius(px(0.0))
        .inset()
}

/// 1 px 凹槽底缘亮唇（紧贴凹槽下方的受光接缝）。
fn recessed_bottom_lip(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.0))
        .spread_radius(px(0.0))
}

/// 短促硬朗 1.5 px 实体键底影（强化键帽凸起拟物触感）。
fn crisp_key_shadow(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.5), color)
        .blur_radius(px(2.0))
        .spread_radius(px(0.0))
}

/// 工业机械仪器风应用级语义设计令牌（严格零饱和度中性灰阶 + 克制正红信号色）。
#[derive(Clone, Copy, Debug)]
pub struct StudioTokens {
    pub is_dark: bool,
    // ── 核心机身与机加工表面层级 ──
    /// 应用主机身底色（Silver `#E6E6E6` / Titanium `#1A1A1A`）。
    pub chassis_bg: Hsla,
    /// 侧栏 / 工具面板底色（Silver `#E2E2E2` / Titanium `#202020`）。
    pub surface_panel: Hsla,
    /// CNC 浅凹槽（分段底槽、微标签、输入框底；Silver `#D7D7D7` / Titanium `#111111`）。
    pub surface_recessed: Hsla,
    /// 深凹槽（直方图示波窗、滑块凹槽轨道；Silver `#CFCFCF` / Titanium `#0C0C0C`）。
    pub surface_recessed_deep: Hsla,
    /// 实体凸起按键、胶片卡片、分组模块（Silver `#F2F2F2` / Titanium `#292929`）。
    pub surface_key: Hsla,
    /// 选中态实体键面 / 分段选中滑块（Silver `#FAFAFA` / Titanium `#363636`）。
    pub surface_active: Hsla,
    /// 机械滑块推子帽表面（Silver `#FAFAFA` / Titanium `#424242`）。
    pub fader_cap_fill: Hsla,
    /// 每屏唯一高对比实心主按钮（Silver `#262626`/`#F5F5F5`，Titanium `#EAEAEA`/`#141414`；同步写入组件主题 JSON）。
    #[allow(dead_code)]
    pub primary_button_bg: Hsla,
    #[allow(dead_code)]
    pub primary_button_fg: Hsla,
    /// 中央观片舱阳极氧化深炭外框（Silver `#212121` / Titanium `#0B0B0B`）。
    pub bezel_bg: Hsla,
    /// 照片画布与缩略图正后方的 100% 不透明中性衬底（严防色偏）。
    pub stage_surface: Hsla,
    // ── 极细轮廓、CNC 刻槽与微影 ──
    pub hairline_border: Hsla,
    pub hairline_border_active: Hsla,
    pub hairline_divider: Hsla,
    pub hairline_divider_highlight: Hsla,
    pub top_highlight: Hsla,
    pub recessed_shadow: Hsla,
    pub recessed_lip: Hsla,
    pub key_drop_shadow: Hsla,
    // ── 排版与唯一正红强调色 ──
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    /// 全屏唯一正红强调色（Silver `#C83322` / Titanium `#D83A28`）。
    pub accent_red: Hsla,
    /// 叠于照片观片舱内的恒定深炭 HUD 铭牌（EXIF / 100% / 原图对比）。
    pub hud_overlay_fill: Hsla,
    pub hud_overlay_text: Hsla,
    // ── 语义功能色 ──
    /// 克制型提醒微徽标（8 位提示、假定色彩配置、未保存等）。
    pub notice_bg: Hsla,
    pub notice_fg: Hsla,
    pub notice_border: Hsla,
    /// 印放青 / 品 / 黄滤色标签前的 5.5 px 低饱和光学滤片圆点色。
    pub filter_cyan: Hsla,
    pub filter_magenta: Hsla,
    pub filter_yellow: Hsla,
    /// 黑白负片镜头滤镜（黄 No. 8、橙 No. 21、红 No. 25、绿 No. 58）分段选择器上的低饱和滤片圆点色。
    pub lens_yellow: Hsla,
    pub lens_orange: Hsla,
    pub lens_red: Hsla,
    pub lens_green: Hsla,
    /// 精密机械推子滑块（纯中性 CNC 凹槽 + 单色偏移段 + 基准刻线）。
    pub slider_track: Hsla,
    pub slider_fill: Hsla,
    pub slider_tick: Hsla,
    pub slider_thumb_border: Hsla,
    /// 直方图示波窗（深凹槽 + 中性亮度主导包络 + 极克制低饱和 RGB 细线 + 正红溢出点）。
    pub hist_luma_fill: Hsla,
    pub hist_luma_stroke: Hsla,
    pub hist_red: Hsla,
    pub hist_green: Hsla,
    pub hist_blue: Hsla,
    pub hist_grid: Hsla,
    pub hist_clip_idle: Hsla,
    pub hist_clip_active: Hsla,
    // ── 精密小圆角体系 ──
    /// 窗框 / 观片舱 / 主面板（6 px）。
    pub pane_radius: Pixels,
    /// 主面板内沿（5 px）。
    pub pane_inner_radius: Pixels,
    /// 观片舱内画布（4 px）。
    pub canvas_radius: Pixels,
    /// 对话框分组卡 / 独立卡片（6 px）。
    pub card_radius: Pixels,
    /// 按键 / 分段槽 / 胶片卡片 / 输入框（5 px）。
    pub control_radius: Pixels,
    /// 内嵌选中滑块 / 缩略图槽（3.5 px）。
    pub segment_radius: Pixels,
    /// 微标签 / 工艺铭牌（3.5 px）。
    pub badge_radius: Pixels,
}

impl StudioTokens {
    pub fn of(cx: &App) -> Self {
        let settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        Self::for_state(cx.theme().is_dark(), settings.stage_mat)
    }

    pub fn for_state(is_dark: bool, stage_mat: StageMatTone) -> Self {
        let p = if is_dark {
            theme_tokens::titanium_palette()
        } else {
            theme_tokens::silver_palette()
        };
        let stage_surface = Self::stage_mat_color(is_dark, stage_mat);

        Self {
            is_dark,
            chassis_bg: p.chassis_bg,
            surface_panel: p.surface_panel,
            surface_recessed: p.surface_recessed,
            surface_recessed_deep: p.surface_recessed_deep,
            surface_key: p.surface_key,
            surface_active: p.surface_active,
            fader_cap_fill: p.fader_cap_fill,
            primary_button_bg: p.primary_button_bg,
            primary_button_fg: p.primary_button_fg,
            bezel_bg: p.bezel_bg,
            stage_surface,
            hairline_border: p.hairline_border,
            hairline_border_active: p.hairline_border_active,
            hairline_divider: p.hairline_divider,
            hairline_divider_highlight: p.hairline_divider_highlight,
            top_highlight: p.top_highlight,
            recessed_shadow: p.recessed_shadow,
            recessed_lip: p.recessed_lip,
            key_drop_shadow: p.key_drop_shadow,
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
            slider_track: p.surface_recessed_deep,
            slider_fill: p.slider_fill,
            slider_tick: p.slider_tick,
            slider_thumb_border: p.hairline_border_active,
            hist_luma_fill: p.hist_luma_fill,
            hist_luma_stroke: p.hist_luma_stroke,
            hist_red: p.hist_red,
            hist_green: p.hist_green,
            hist_blue: p.hist_blue,
            hist_grid: p.hist_grid,
            hist_clip_idle: p.hist_clip_idle,
            hist_clip_active: p.accent_red,
            pane_radius: px(theme_tokens::RADIUS_PANE),
            pane_inner_radius: px(theme_tokens::RADIUS_PANE_INNER),
            canvas_radius: px(theme_tokens::RADIUS_CANVAS),
            card_radius: px(theme_tokens::RADIUS_CARD),
            control_radius: px(theme_tokens::RADIUS_CONTROL),
            segment_radius: px(theme_tokens::RADIUS_SEGMENT),
            badge_radius: px(theme_tokens::RADIUS_BADGE),
        }
    }

    /// 照片画布衬底色：严格保证 100% 不透明与零饱和度；即使在银白浅色机身上，观片舱内部也维持深炭/中性灰。
    pub fn stage_mat_color(is_dark: bool, tone: StageMatTone) -> Hsla {
        match tone {
            StageMatTone::FollowTheme => {
                if is_dark {
                    theme_tokens::stage_mat_follow_titanium()
                } else {
                    theme_tokens::stage_mat_follow_silver()
                }
            }
            StageMatTone::NeutralGray => theme_tokens::stage_mat_neutral_gray(),
            StageMatTone::DarkCharcoal => theme_tokens::stage_mat_dark_charcoal(),
            StageMatTone::DeepBlack => theme_tokens::stage_mat_deep_black(),
        }
    }

    /// 解析指定工业机械层级的完整表面材质配方（哑光金属填充、极细外框、精密小圆角、CNC 凹槽或实体键高光/微影）。
    pub fn instrument(&self, tier: InstrumentTier) -> InstrumentMaterial {
        match tier {
            InstrumentTier::Chassis => InstrumentMaterial {
                background: self.chassis_bg.into(),
                edge: None,
                radius: px(0.0),
                shadows: Vec::new(),
            },
            InstrumentTier::Panel => InstrumentMaterial {
                background: self.surface_panel.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.pane_radius,
                shadows: vec![top_highlight_shadow(self.top_highlight)],
            },
            InstrumentTier::Header => InstrumentMaterial {
                background: self.surface_panel.into(),
                edge: None,
                radius: px(0.0),
                shadows: vec![top_highlight_shadow(self.top_highlight)],
            },
            InstrumentTier::Section => InstrumentMaterial {
                background: self.surface_key.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.card_radius,
                shadows: vec![
                    top_highlight_shadow(self.top_highlight),
                    crisp_key_shadow(self.key_drop_shadow),
                ],
            },
            InstrumentTier::Card => InstrumentMaterial {
                background: self.surface_key.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.card_radius,
                shadows: vec![
                    top_highlight_shadow(self.top_highlight),
                    crisp_key_shadow(self.key_drop_shadow),
                ],
            },
            InstrumentTier::Recessed => InstrumentMaterial {
                background: self.surface_recessed.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.control_radius,
                shadows: vec![
                    recessed_top_shadow(self.recessed_shadow),
                    recessed_bottom_lip(self.recessed_lip),
                ],
            },
            InstrumentTier::RecessedDeep => InstrumentMaterial {
                background: self.surface_recessed_deep.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.control_radius,
                shadows: vec![
                    recessed_top_shadow(self.recessed_shadow),
                    recessed_bottom_lip(self.recessed_lip),
                ],
            },
            InstrumentTier::Keycap => InstrumentMaterial {
                background: self.surface_key.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.control_radius,
                shadows: vec![
                    top_highlight_shadow(self.top_highlight),
                    crisp_key_shadow(self.key_drop_shadow),
                ],
            },
            InstrumentTier::KeycapActive => InstrumentMaterial {
                background: self.surface_active.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border_active)),
                radius: self.segment_radius,
                shadows: vec![
                    top_highlight_shadow(self.top_highlight),
                    crisp_key_shadow(self.key_drop_shadow),
                ],
            },
            InstrumentTier::Badge => InstrumentMaterial {
                background: self.surface_recessed.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.badge_radius,
                shadows: vec![recessed_top_shadow(self.recessed_shadow)],
            },
            InstrumentTier::ViewingBezel => InstrumentMaterial {
                background: self.bezel_bg.into(),
                edge: Some(InstrumentEdge::hairline(self.hairline_border)),
                radius: self.pane_radius,
                shadows: Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeRegistry;

    use super::{DARK_THEME_NAME, INSTRUMENT_THEME_JSON, LIGHT_THEME_NAME, StudioTokens};
    use crate::settings::StageMatTone;
    use crate::ui::InstrumentTier;

    #[test]
    fn instrument_theme_json_parses_both_silver_and_titanium() {
        let mut registry = ThemeRegistry::default();
        registry
            .load_themes_from_str(INSTRUMENT_THEME_JSON)
            .expect("内置 Spektrum Instrument 主题 JSON 必须有效");
        assert!(registry.themes().contains_key(LIGHT_THEME_NAME));
        assert!(registry.themes().contains_key(DARK_THEME_NAME));
    }

    #[test]
    fn instrument_tokens_are_neutral_and_stage_mat_is_opaque() {
        for is_dark in [false, true] {
            for mat in StageMatTone::ALL {
                let tokens = StudioTokens::for_state(is_dark, mat);
                // 照片正后方衬底在双主题下均严格 100% 不透明、零饱和度，绝不干扰评色。
                assert_eq!(tokens.stage_surface.a, 1.0);
                assert_eq!(tokens.stage_surface.s, 0.0);

                // 机身、面板、凹槽与观片框均 100% 不透明；暗钛严格零色度，银白为轻暖自然银（RGB 通道差 ≤ 0.03）。
                let max_chroma = if is_dark { 0.0 } else { 0.03 };
                for surface in [
                    tokens.chassis_bg,
                    tokens.surface_panel,
                    tokens.surface_recessed,
                    tokens.surface_recessed_deep,
                    tokens.surface_key,
                    tokens.surface_active,
                    tokens.fader_cap_fill,
                    tokens.bezel_bg,
                ] {
                    assert_eq!(surface.a, 1.0);
                    let rgba = surface.to_rgb();
                    let chroma = rgba.r.max(rgba.g).max(rgba.b) - rgba.r.min(rgba.g).min(rgba.b);
                    assert!(
                        chroma <= max_chroma + 1e-5,
                        "表面色度超限：chroma={chroma} > {max_chroma} (is_dark={is_dark})"
                    );
                }

                // 验证全部工业机械表面层级均可正确解析，且小圆角不大于 6 px。
                for tier in InstrumentTier::ALL {
                    let material = tokens.instrument(tier);
                    assert!(f32::from(material.radius) <= 6.0, "{tier:?} 圆角超限");
                }
            }
        }
    }
}
