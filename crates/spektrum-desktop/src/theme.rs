//! Spektrum 桌面端视觉设计系统（工业机械仪器风 · Industrial Mechanical Instrument）。
//!
//! 规范见 `docs/design/desktop-ui.md`。
//! 所有颜色、CNC 机加工材质（凹槽 / 实体按键 / 刻槽分隔线）、精密小圆角、微影与空间尺全部集中定义于此，
//! 视图代码不得散落原始 hex / rgb / hsla 字面量。
//!
//! - **双主题零饱和哑光金属机身（Saturation = 0）**：
//!   - **银白浅色（Silver，默认）**：浅银灰哑光阳极氧化金属机身 `#E6E6E6` + 深炭黑正文 `#1C1C1C`；
//!   - **暗钛深色（Titanium）**：黑漆暗钛哑光金属机身 `#1A1A1A` + 象牙银白正文 `#EDEDED`。
//! - **深炭光学观片舱（Color-Critical Viewing Chamber）**：无论浅色还是深色机身，
//!   照片画布外围始终包裹阳极氧化深炭观片框（`#212121` / `#0B0B0B`），正后方保持 100% 不透明中性深炭灰衬底。
//! - **克制正红信号色**：全屏仅以极少量正红（`#C83322` / `#D83A28`）标示偏离基准、推子准星、选中竖标、溢出与危险确认。

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{
    App, Background, BoxShadow, Hsla, Pixels, Window, WindowBackgroundAppearance, hsla, px, rgb,
};

use crate::settings::{AppSettings, AppearanceMode, StageMatTone};
use crate::ui::InstrumentTier;

/// 浅色（Silver）与深色（Titanium）主题在 `ThemeRegistry` 中注册的名称。
pub const LIGHT_THEME_NAME: &str = "Spektrum Instrument Silver";
pub const DARK_THEME_NAME: &str = "Spektrum Instrument Titanium";

/// 一体式金属顶栏高度（rem，16 px 下为 40 px）。
pub const TITLEBAR_HEIGHT_REMS: f32 = 2.5;
/// 主面板顶部页头高度（rem，16 px 下为 36 px；左/中/右三面板严格等高对齐）。
pub const PANE_HEADER_HEIGHT_REMS: f32 = 2.25;
/// 左侧胶片工坊面板宽度（rem，16 px 下为 280 px）。
pub const FILM_PANEL_WIDTH_REMS: f32 = 17.5;
/// 右侧参数工坊面板宽度（rem，16 px 下为 296 px）。
pub const INSPECTOR_WIDTH_REMS: f32 = 18.5;
/// 底部照片条（Filmstrip）面板高度（rem，16 px 下为 100 px）。
pub const FILMSTRIP_HEIGHT_REMS: f32 = 6.25;
/// 机身外边距与面板间隙（rem，16 px 下为 6 px，紧凑精密）。
pub const SHELL_GAP_REMS: f32 = 0.375;

/// 基准测试窗口估算尺寸时，预览区之外需要预留的横向 rem（基准测试默认折叠左侧胶片栏与底部照片条）。
pub const CHROME_EXTRA_WIDTH_REMS: f32 = INSPECTOR_WIDTH_REMS + SHELL_GAP_REMS * 3.0 + 0.25;
/// 基准测试窗口估算尺寸时，预览区之外需要预留的纵向 rem（顶栏 + 舞台页头 + 底部边距 + 边框余量）。
pub const CHROME_EXTRA_HEIGHT_REMS: f32 =
    TITLEBAR_HEIGHT_REMS + PANE_HEADER_HEIGHT_REMS + SHELL_GAP_REMS + 0.25;

/// 窗口底层统一使用不透明实体机身材质（零硬件模糊开销，彻底隔离桌面色彩干扰）。
pub const fn window_background() -> WindowBackgroundAppearance {
    WindowBackgroundAppearance::Opaque
}

/// Spektrum 工业机械仪器风组件库主题配置（银白浅色 Silver + 暗钛深色 Titanium）。
const INSTRUMENT_THEME_JSON: &str = r##"{
  "name": "Spektrum Instrument",
  "author": "Spektrum",
  "themes": [
    {
      "is_default": true,
      "name": "Spektrum Instrument Silver",
      "mode": "light",
      "radius": 5,
      "radius.lg": 6,
      "window.radius": 6,
      "shadow": false,
      "colors": {
        "background": "#E6E6E6",
        "foreground": "#1C1C1C",
        "border": "#00000025",
        "input.border": "#00000025",
        "ring": "#00000057",
        "muted.background": "#D7D7D7",
        "muted.foreground": "#5A5A5A",
        "accent.background": "#D7D7D7",
        "accent.foreground": "#1C1C1C",
        "primary.background": "#262626",
        "primary.hover.background": "#363636",
        "primary.active.background": "#1A1A1A",
        "primary.foreground": "#F5F5F5",
        "secondary.background": "#F2F2F2",
        "secondary.hover.background": "#FAFAFA",
        "secondary.active.background": "#D7D7D7",
        "secondary.foreground": "#1C1C1C",
        "popover.background": "#E6E6E6",
        "popover.foreground": "#1C1C1C",
        "group_box.background": "#F2F2F2",
        "group_box.foreground": "#1C1C1C",
        "list.background": "#00000000",
        "list.hover.background": "#0000000D",
        "list.active.background": "#FAFAFA",
        "list.active.border": "#00000057",
        "list.even.background": "#00000005",
        "list.head.background": "#D7D7D7",
        "slider.bar.background": "#3D3D3D",
        "slider.thumb.background": "#FAFAFA",
        "progress_bar.background": "#262626",
        "tab_bar.background": "#D7D7D7",
        "tab_bar.segmented.background": "#D7D7D7",
        "tab.background": "#00000000",
        "tab.active.background": "#FAFAFA",
        "tab.active.foreground": "#1C1C1C",
        "tab.foreground": "#5A5A5A",
        "title_bar.background": "#E6E6E6",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#0000002A",
        "scrollbar.thumb.hover.background": "#0000004A",
        "danger.background": "#C83322",
        "danger.foreground": "#F5F5F5",
        "warning.background": "#8A5A12",
        "warning.foreground": "#F5F5F5",
        "success.background": "#2D6A4F",
        "success.foreground": "#F5F5F5",
        "info.background": "#262626",
        "info.foreground": "#F5F5F5",
        "overlay": "#00000038",
        "window.border": "#00000025"
      }
    },
    {
      "is_default": false,
      "name": "Spektrum Instrument Titanium",
      "mode": "dark",
      "radius": 5,
      "radius.lg": 6,
      "window.radius": 6,
      "shadow": false,
      "colors": {
        "background": "#1A1A1A",
        "foreground": "#EDEDED",
        "border": "#FFFFFF18",
        "input.border": "#FFFFFF18",
        "ring": "#FFFFFF40",
        "muted.background": "#111111",
        "muted.foreground": "#9A9A9A",
        "accent.background": "#292929",
        "accent.foreground": "#EDEDED",
        "primary.background": "#EAEAEA",
        "primary.hover.background": "#F5F5F5",
        "primary.active.background": "#D4D4D4",
        "primary.foreground": "#141414",
        "secondary.background": "#292929",
        "secondary.hover.background": "#363636",
        "secondary.active.background": "#111111",
        "secondary.foreground": "#EDEDED",
        "popover.background": "#202020",
        "popover.foreground": "#EDEDED",
        "group_box.background": "#292929",
        "group_box.foreground": "#EDEDED",
        "list.background": "#00000000",
        "list.hover.background": "#FFFFFF0E",
        "list.active.background": "#363636",
        "list.active.border": "#FFFFFF40",
        "list.even.background": "#FFFFFF05",
        "list.head.background": "#111111",
        "slider.bar.background": "#A3A3A3",
        "slider.thumb.background": "#424242",
        "progress_bar.background": "#EAEAEA",
        "tab_bar.background": "#111111",
        "tab_bar.segmented.background": "#111111",
        "tab.background": "#00000000",
        "tab.active.background": "#363636",
        "tab.active.foreground": "#EDEDED",
        "tab.foreground": "#9A9A9A",
        "title_bar.background": "#1A1A1A",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#FFFFFF24",
        "scrollbar.thumb.hover.background": "#FFFFFF44",
        "danger.background": "#D83A28",
        "danger.foreground": "#F5F5F5",
        "warning.background": "#C28228",
        "warning.foreground": "#141414",
        "success.background": "#3B8C66",
        "success.foreground": "#141414",
        "info.background": "#EAEAEA",
        "info.foreground": "#141414",
        "overlay": "#00000068",
        "window.border": "#FFFFFF18"
      }
    }
  ]
}"##;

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
        theme.radius = px(5.0);
        theme.radius_lg = px(6.0);
        theme.window_radius = px(6.0);
        theme.shadow = false;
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

/// 1 px 凹槽内顶暗影（模拟 CNC 浅凹槽上沿内倒角）。
fn recessed_top_shadow(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.5))
        .spread_radius(px(0.0))
        .inset()
}

/// 1 px 凹槽底缘亮唇（紧贴凹槽下方的微亮接缝）。
fn recessed_bottom_lip(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.0))
        .spread_radius(px(0.0))
}

/// 短促硬朗 1 px 实体键底影。
fn crisp_key_shadow(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.75))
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
        let stage_surface = Self::stage_mat_color(is_dark, stage_mat);
        let hud_overlay_fill = hsla(0.0, 0.0, 23.0 / 255.0, 0.84);
        let hud_overlay_text: Hsla = rgb(0xF5F5F5).into();

        if is_dark {
            // ── 暗钛深色（Titanium） ──
            let accent_red: Hsla = rgb(0xD83A28).into();
            let surface_recessed = hsla(0.0, 0.0, 0.068, 1.0); // #111111
            let surface_recessed_deep = hsla(0.0, 0.0, 0.048, 1.0); // #0C0C0C
            let fader_cap_fill = hsla(0.0, 0.0, 0.258, 1.0); // #424242
            let hairline_border = hsla(0.0, 0.0, 1.0, 0.095);
            let hairline_border_active = hsla(0.0, 0.0, 1.0, 0.25);
            let hairline_divider = hsla(0.0, 0.0, 0.0, 0.55);

            Self {
                is_dark: true,
                chassis_bg: hsla(0.0, 0.0, 0.102, 1.0), // #1A1A1A
                surface_panel: hsla(0.0, 0.0, 0.125, 1.0), // #202020
                surface_recessed,
                surface_recessed_deep,
                surface_key: hsla(0.0, 0.0, 0.161, 1.0), // #292929
                surface_active: hsla(0.0, 0.0, 0.212, 1.0), // #363636
                fader_cap_fill,
                primary_button_bg: rgb(0xEAEAEA).into(),
                primary_button_fg: rgb(0x141414).into(),
                bezel_bg: hsla(0.0, 0.0, 0.043, 1.0), // #0B0B0B
                stage_surface,
                hairline_border,
                hairline_border_active,
                hairline_divider,
                hairline_divider_highlight: hsla(0.0, 0.0, 1.0, 0.075),
                top_highlight: hsla(0.0, 0.0, 1.0, 0.135),
                recessed_shadow: hsla(0.0, 0.0, 0.0, 0.62),
                recessed_lip: hsla(0.0, 0.0, 1.0, 0.085),
                key_drop_shadow: hsla(0.0, 0.0, 0.0, 0.42),
                text_primary: rgb(0xEDEDED).into(),
                text_secondary: rgb(0x9A9A9A).into(),
                text_tertiary: rgb(0x666666).into(),
                accent_red,
                hud_overlay_fill,
                hud_overlay_text,
                notice_bg: hsla(36.0 / 360.0, 0.55, 0.48, 0.14),
                notice_fg: hsla(38.0 / 360.0, 0.65, 0.72, 1.0),
                notice_border: hsla(36.0 / 360.0, 0.50, 0.52, 0.26),
                filter_cyan: hsla(192.0 / 360.0, 0.48, 0.54, 1.0),
                filter_magenta: hsla(328.0 / 360.0, 0.46, 0.60, 1.0),
                filter_yellow: hsla(44.0 / 360.0, 0.62, 0.58, 1.0),
                lens_yellow: hsla(50.0 / 360.0, 0.62, 0.56, 1.0),
                lens_orange: hsla(28.0 / 360.0, 0.62, 0.56, 1.0),
                lens_red: hsla(4.0 / 360.0, 0.52, 0.56, 1.0),
                lens_green: hsla(128.0 / 360.0, 0.36, 0.50, 1.0),
                slider_track: surface_recessed_deep,
                slider_fill: rgb(0xA3A3A3).into(),
                slider_tick: hsla(0.0, 0.0, 1.0, 0.24),
                slider_thumb_border: hairline_border_active,
                hist_luma_fill: hsla(0.0, 0.0, 0.85, 0.18),
                hist_luma_stroke: hsla(0.0, 0.0, 0.90, 0.78),
                hist_red: hsla(4.0 / 360.0, 0.48, 0.56, 0.48),
                hist_green: hsla(142.0 / 360.0, 0.38, 0.50, 0.44),
                hist_blue: hsla(214.0 / 360.0, 0.48, 0.58, 0.50),
                hist_grid: hsla(0.0, 0.0, 1.0, 0.07),
                hist_clip_idle: hsla(0.0, 0.0, 1.0, 0.16),
                hist_clip_active: accent_red,
                pane_radius: px(6.0),
                pane_inner_radius: px(5.0),
                canvas_radius: px(4.0),
                card_radius: px(6.0),
                control_radius: px(5.0),
                segment_radius: px(3.5),
                badge_radius: px(3.5),
            }
        } else {
            // ── 银白浅色（Silver，默认） ──
            let accent_red: Hsla = rgb(0xC83322).into();
            let surface_recessed = hsla(0.0, 0.0, 0.842, 1.0); // #D7D7D7
            let surface_recessed_deep = hsla(0.0, 0.0, 0.808, 1.0); // #CFCFCF
            let fader_cap_fill = hsla(0.0, 0.0, 0.980, 1.0); // #FAFAFA
            let hairline_border = hsla(0.0, 0.0, 0.0, 0.145);
            let hairline_border_active = hsla(0.0, 0.0, 0.0, 0.34);
            let hairline_divider = hsla(0.0, 0.0, 0.0, 0.11);

            Self {
                is_dark: false,
                chassis_bg: hsla(0.0, 0.0, 0.902, 1.0), // #E6E6E6
                surface_panel: hsla(0.0, 0.0, 0.886, 1.0), // #E2E2E2
                surface_recessed,
                surface_recessed_deep,
                surface_key: hsla(0.0, 0.0, 0.948, 1.0), // #F2F2F2
                surface_active: hsla(0.0, 0.0, 0.980, 1.0), // #FAFAFA
                fader_cap_fill,
                primary_button_bg: rgb(0x262626).into(),
                primary_button_fg: rgb(0xF5F5F5).into(),
                bezel_bg: hsla(0.0, 0.0, 0.130, 1.0), // #212121
                stage_surface,
                hairline_border,
                hairline_border_active,
                hairline_divider,
                hairline_divider_highlight: hsla(0.0, 0.0, 1.0, 0.62),
                top_highlight: hsla(0.0, 0.0, 1.0, 0.85),
                recessed_shadow: hsla(0.0, 0.0, 0.0, 0.13),
                recessed_lip: hsla(0.0, 0.0, 1.0, 0.78),
                key_drop_shadow: hsla(0.0, 0.0, 0.0, 0.09),
                text_primary: rgb(0x1C1C1C).into(),
                text_secondary: rgb(0x5A5A5A).into(),
                text_tertiary: rgb(0x858585).into(),
                accent_red,
                hud_overlay_fill,
                hud_overlay_text,
                notice_bg: hsla(36.0 / 360.0, 0.55, 0.45, 0.11),
                notice_fg: hsla(28.0 / 360.0, 0.62, 0.30, 1.0),
                notice_border: hsla(34.0 / 360.0, 0.52, 0.40, 0.24),
                filter_cyan: hsla(192.0 / 360.0, 0.46, 0.40, 1.0),
                filter_magenta: hsla(328.0 / 360.0, 0.44, 0.46, 1.0),
                filter_yellow: hsla(44.0 / 360.0, 0.60, 0.45, 1.0),
                lens_yellow: hsla(50.0 / 360.0, 0.60, 0.44, 1.0),
                lens_orange: hsla(28.0 / 360.0, 0.58, 0.46, 1.0),
                lens_red: hsla(4.0 / 360.0, 0.48, 0.46, 1.0),
                lens_green: hsla(128.0 / 360.0, 0.36, 0.36, 1.0),
                slider_track: surface_recessed_deep,
                slider_fill: rgb(0x3D3D3D).into(),
                slider_tick: hsla(0.0, 0.0, 0.0, 0.28),
                slider_thumb_border: hairline_border_active,
                hist_luma_fill: hsla(0.0, 0.0, 0.18, 0.16),
                hist_luma_stroke: hsla(0.0, 0.0, 0.14, 0.78),
                hist_red: hsla(4.0 / 360.0, 0.48, 0.44, 0.46),
                hist_green: hsla(142.0 / 360.0, 0.38, 0.38, 0.42),
                hist_blue: hsla(214.0 / 360.0, 0.48, 0.44, 0.48),
                hist_grid: hsla(0.0, 0.0, 0.0, 0.08),
                hist_clip_idle: hsla(0.0, 0.0, 0.0, 0.18),
                hist_clip_active: accent_red,
                pane_radius: px(6.0),
                pane_inner_radius: px(5.0),
                canvas_radius: px(4.0),
                card_radius: px(6.0),
                control_radius: px(5.0),
                segment_radius: px(3.5),
                badge_radius: px(3.5),
            }
        }
    }

    /// 照片画布衬底色：严格保证 100% 不透明与零饱和度；即使在银白浅色机身上，观片舱内部也维持深炭/中性灰。
    pub fn stage_mat_color(is_dark: bool, tone: StageMatTone) -> Hsla {
        match tone {
            StageMatTone::FollowTheme => {
                if is_dark {
                    hsla(0.0, 0.0, 0.075, 1.0)
                } else {
                    hsla(0.0, 0.0, 0.11, 1.0)
                }
            }
            StageMatTone::NeutralGray => hsla(0.0, 0.0, 0.46, 1.0),
            StageMatTone::DarkCharcoal => hsla(0.0, 0.0, 0.09, 1.0),
            StageMatTone::DeepBlack => hsla(0.0, 0.0, 0.03, 1.0),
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
                // 机身、面板、凹槽、观片框与照片衬底均严格零饱和度、100% 不透明。
                for neutral in [
                    tokens.chassis_bg,
                    tokens.surface_panel,
                    tokens.surface_recessed,
                    tokens.surface_recessed_deep,
                    tokens.surface_key,
                    tokens.surface_active,
                    tokens.fader_cap_fill,
                    tokens.bezel_bg,
                    tokens.stage_surface,
                ] {
                    assert_eq!(neutral.a, 1.0);
                    assert_eq!(neutral.s, 0.0);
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
