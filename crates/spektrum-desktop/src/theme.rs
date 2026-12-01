//! Spektrum 桌面端视觉设计系统（悬浮磨砂暗房工作台 · Floating Frosted Studio）。
//!
//! 规范见 `docs/design/desktop-ui.md`。
//! 所有颜色、毛玻璃光学材质、圆角、阴影与空间尺全部集中定义于此，
//! 视图代码不得散落原始 hex / rgb / hsla 字面量。
//!
//! - **毛玻璃基础材质（`GlassMaterial`）**：窗口 `Root` 保持透明，由平台硬件模糊（macOS `Blurred` /
//!   Windows 11 `MicaBackdrop`）提供真实背景磨砂，上层 8 个 `GlassTier` 按 `AppSettings::glass_transparency`
//!   动态缩放半透明纵向受光渐变 + 1 px 顶部 `inset` 镜面高光边 + 外沿折射细边 + 克制浮影；
//!   透明度归 0% 或平台不支持模糊时自动切回纯实色中性层次。
//! - **严格中性无色偏**：所有界面材质均为零饱和度中性灰阶；**照片正后方衬底（`stage_surface`）
//!   始终保持 100% 不透明中性灰**，严防桌面壁纸透色干扰胶片色彩判断。

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{
    App, Background, BoxShadow, Hsla, Pixels, Window, WindowBackgroundAppearance, hsla,
    linear_color_stop, linear_gradient, px,
};

use crate::settings::{AppSettings, AppearanceMode, MAX_GLASS_TRANSPARENCY, StageMatTone};
use crate::ui::GlassTier;

/// 浅色与深色主题在 `ThemeRegistry` 中注册的名称。
pub const LIGHT_THEME_NAME: &str = "Spektrum Studio Light";
pub const DARK_THEME_NAME: &str = "Spektrum Studio Dark";

/// 一体式透明顶栏高度（rem，16 px 下为 40 px）。
pub const TITLEBAR_HEIGHT_REMS: f32 = 2.5;
/// 主浮卡顶部页头高度（rem，16 px 下为 36 px；左/中/右三张浮卡严格等高对齐）。
pub const PANE_HEADER_HEIGHT_REMS: f32 = 2.25;
/// 左侧胶片工坊浮卡宽度（rem，16 px 下为 280 px）。
pub const FILM_PANEL_WIDTH_REMS: f32 = 17.5;
/// 右侧参数工坊浮卡宽度（rem，16 px 下为 296 px）。
pub const INSPECTOR_WIDTH_REMS: f32 = 18.5;
/// 底部照片条（Filmstrip）浮卡高度（rem，16 px 下为 100 px）。
pub const FILMSTRIP_HEIGHT_REMS: f32 = 6.25;
/// 窗口外壳外边距与浮卡间距（rem，16 px 下为 8 px，给浮卡阴影留出淡出的地方）。
pub const SHELL_GAP_REMS: f32 = 0.5;

/// 基准测试窗口估算尺寸时，预览区之外需要预留的横向 rem（基准测试默认折叠左侧胶片栏与底部照片条）。
pub const CHROME_EXTRA_WIDTH_REMS: f32 = INSPECTOR_WIDTH_REMS + SHELL_GAP_REMS * 3.0 + 0.25;
/// 基准测试窗口估算尺寸时，预览区之外需要预留的纵向 rem（顶栏 + 舞台页头 + 底部边距 + 边框余量）。
pub const CHROME_EXTRA_HEIGHT_REMS: f32 =
    TITLEBAR_HEIGHT_REMS + PANE_HEADER_HEIGHT_REMS + SHELL_GAP_REMS + 0.25;

/// 平台原生支持的磨砂窗口材质：macOS 为 `Blurred`，Windows 11 为 `MicaBackdrop`，其余平台为 `Opaque`。
pub const fn platform_window_background() -> WindowBackgroundAppearance {
    #[cfg(target_os = "macos")]
    {
        WindowBackgroundAppearance::Blurred
    }
    #[cfg(target_os = "windows")]
    {
        WindowBackgroundAppearance::MicaBackdrop
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        WindowBackgroundAppearance::Opaque
    }
}

/// 当前平台是否支持硬件级半透明磨砂窗口底层。
pub const fn platform_supports_glass() -> bool {
    matches!(
        platform_window_background(),
        WindowBackgroundAppearance::Blurred
            | WindowBackgroundAppearance::MicaBackdrop
            | WindowBackgroundAppearance::MicaAltBackdrop
    )
}

/// 按当前设置决定窗口底层材质（透明度为 0% 时切换为 `Opaque` 节省合成开销）。
pub fn window_background_for(settings: &AppSettings) -> WindowBackgroundAppearance {
    if platform_supports_glass() && settings.glass_transparency > 0.005 {
        platform_window_background()
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

/// Spektrum 专属的组件库主题配置（中性无色偏，浅色画廊 + 深色暗房双套对称）。
const STUDIO_THEME_JSON: &str = r##"{
  "name": "Spektrum Studio",
  "author": "Spektrum",
  "themes": [
    {
      "is_default": false,
      "name": "Spektrum Studio Light",
      "mode": "light",
      "radius": 7,
      "radius.lg": 12,
      "window.radius": 12,
      "shadow": true,
      "colors": {
        "background": "#F4F4F6F4",
        "foreground": "#17171A",
        "border": "#00000014",
        "input.border": "#0000001A",
        "ring": "#00000038",
        "muted.background": "#0000000A",
        "muted.foreground": "#5E5E68",
        "accent.background": "#00000012",
        "accent.foreground": "#17171A",
        "primary.background": "#1C1C1F",
        "primary.hover.background": "#2E2E33",
        "primary.active.background": "#121214",
        "primary.foreground": "#FAFAFB",
        "secondary.background": "#0000000D",
        "secondary.hover.background": "#00000016",
        "secondary.active.background": "#00000021",
        "secondary.foreground": "#17171A",
        "popover.background": "#EFEFF2EB",
        "popover.foreground": "#17171A",
        "group_box.background": "#00000008",
        "group_box.foreground": "#17171A",
        "list.background": "#00000000",
        "list.hover.background": "#00000010",
        "list.active.background": "#0000001A",
        "list.active.border": "#0000001F",
        "list.even.background": "#00000005",
        "list.head.background": "#00000005",
        "slider.bar.background": "#242428",
        "slider.thumb.background": "#F8F8FA",
        "progress_bar.background": "#1C1C1F",
        "tab_bar.background": "#0000000A",
        "tab_bar.segmented.background": "#0000000D",
        "tab.background": "#00000000",
        "tab.active.background": "#00000016",
        "tab.active.foreground": "#17171A",
        "tab.foreground": "#5E5E68",
        "title_bar.background": "#00000000",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#0000002E",
        "scrollbar.thumb.hover.background": "#0000004D",
        "danger.background": "#DC2626",
        "danger.foreground": "#FAFAFA",
        "warning.background": "#D97706",
        "warning.foreground": "#FAFAFA",
        "success.background": "#16A34A",
        "success.foreground": "#FAFAFA",
        "info.background": "#27272A",
        "info.foreground": "#FAFAFA",
        "overlay": "#00000016",
        "window.border": "#0000001A"
      }
    },
    {
      "is_default": false,
      "name": "Spektrum Studio Dark",
      "mode": "dark",
      "radius": 7,
      "radius.lg": 12,
      "window.radius": 12,
      "shadow": true,
      "colors": {
        "background": "#1C1C1FF2",
        "foreground": "#F2F2F4",
        "border": "#FFFFFF14",
        "input.border": "#FFFFFF1E",
        "ring": "#FFFFFF42",
        "muted.background": "#FFFFFF0C",
        "muted.foreground": "#9A9AA4",
        "accent.background": "#FFFFFF14",
        "accent.foreground": "#F2F2F4",
        "primary.background": "#F2F2F4",
        "primary.hover.background": "#E2E2E6",
        "primary.active.background": "#D4D4D9",
        "primary.foreground": "#141416",
        "secondary.background": "#FFFFFF10",
        "secondary.hover.background": "#FFFFFF1A",
        "secondary.active.background": "#FFFFFF24",
        "secondary.foreground": "#F2F2F4",
        "popover.background": "#222226F0",
        "popover.foreground": "#F2F2F4",
        "group_box.background": "#FFFFFF0A",
        "group_box.foreground": "#F2F2F4",
        "list.background": "#00000000",
        "list.hover.background": "#FFFFFF10",
        "list.active.background": "#FFFFFF1C",
        "list.active.border": "#FFFFFF24",
        "list.even.background": "#FFFFFF05",
        "list.head.background": "#FFFFFF05",
        "slider.bar.background": "#E8E8EC",
        "slider.thumb.background": "#F0F0F2",
        "progress_bar.background": "#F2F2F4",
        "tab_bar.background": "#FFFFFF0C",
        "tab_bar.segmented.background": "#FFFFFF0C",
        "tab.background": "#00000000",
        "tab.active.background": "#FFFFFF1C",
        "tab.active.foreground": "#F2F2F4",
        "tab.foreground": "#9A9AA4",
        "title_bar.background": "#00000000",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#FFFFFF2E",
        "scrollbar.thumb.hover.background": "#FFFFFF52",
        "danger.background": "#EF4444",
        "danger.foreground": "#FAFAFA",
        "warning.background": "#F59E0B",
        "warning.foreground": "#17171A",
        "success.background": "#22C55E",
        "success.foreground": "#17171A",
        "info.background": "#E4E4E7",
        "info.foreground": "#17171A",
        "overlay": "#00000040",
        "window.border": "#FFFFFF18"
      }
    }
  ]
}"##;

/// 注册 Spektrum Studio 浅/深双套主题，写入全局用户设置并同步初始外观。
/// 在 `gpui_kit::init(cx)` 之后立即调用。
pub fn init(settings: AppSettings, cx: &mut App) {
    cx.set_global(settings);

    if let Err(error) = ThemeRegistry::global_mut(cx).load_themes_from_str(STUDIO_THEME_JSON) {
        log::error!("加载 Spektrum Studio 主题配置失败：{error:#}");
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
        theme.radius = px(7.0);
        theme.radius_lg = px(12.0);
        theme.window_radius = px(12.0);
        theme.shadow = true;
    });
    apply_appearance(settings.appearance, None, cx);
}

/// 按设置切换外观主题（`System` 同步窗口/系统外观，`Light`/`Dark` 显式锁定）。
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
    window.set_background_appearance(window_background_for(&settings));
    apply_appearance(settings.appearance, Some(window), cx);
}

/// 应用并实时刷新全局设置（立即更新外观模式、窗口毛玻璃材质与所有玻璃图层）。
pub fn apply_settings(settings: AppSettings, window: &mut Window, cx: &mut App) {
    cx.set_global(settings);
    window.set_background_appearance(window_background_for(&settings));
    apply_appearance(settings.appearance, Some(window), cx);
    cx.refresh_windows();
}

/// 深色浮卡亮边的线宽（2 倍屏上正好 1 个物理像素；1 倍屏由 GPUI 取整到 1 个物理像素）。
const HAIRLINE: Pixels = px(0.5);

/// 毛玻璃表面的外沿细边。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassEdge {
    pub color: Hsla,
    pub width: Pixels,
}

impl GlassEdge {
    fn hairline(color: Hsla) -> Self {
        Self {
            color,
            width: HAIRLINE,
        }
    }

    fn control(color: Hsla) -> Self {
        Self {
            color,
            width: px(1.0),
        }
    }
}

/// 单层毛玻璃表面的完整光学配方：填充（纯色或纵向微渐变）、外沿细边、圆角及组合阴影（含 `inset` 高光）。
#[derive(Clone, Debug)]
pub struct GlassMaterial {
    pub background: Background,
    pub edge: Option<GlassEdge>,
    pub radius: Pixels,
    pub shadows: Vec<BoxShadow>,
}

/// 纵向极柔和玻璃受光渐变（上沿略承天光，下沿沉静收束）。
fn vertical_glass(top: Hsla, bottom: Hsla) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(top, 0.0),
        linear_color_stop(bottom, 1.0),
    )
}

/// 1 px 顶部内高光（模拟磨砂玻璃斜切上缘对环境光的微弱镜面反射）。
fn top_specular_rim(color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.0), px(1.0), color)
        .blur_radius(px(0.0))
        .spread_radius(px(0.0))
        .inset()
}

/// 外投影；`blur` 按 GPUI 的尺度，是高斯的标准差 σ。
fn drop_shadow(y: f32, blur: f32, spread: f32, alpha: f32) -> BoxShadow {
    BoxShadow::new(px(0.0), px(y), hsla(0.0, 0.0, 0.0, alpha))
        .blur_radius(px(blur))
        .spread_radius(px(spread))
}

/// 线性插值工具：将透明度归一化因子 `t ∈ [0, 1]` 映射为 `[opaque_alpha, max_glass_alpha]`。
#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// 悬浮磨砂暗房工作台的应用级语义设计令牌。
#[derive(Clone, Copy, Debug)]
pub struct StudioTokens {
    pub is_dark: bool,
    /// 实际生效的毛玻璃通透强度（`0.0` = 完全不透明，`1.0` = 达到 `MAX_GLASS_TRANSPARENCY` 时的最大通透度）。
    pub glass_strength: f32,
    /// 照片画布与缩略图正后方的 100% 不透明中性衬底（严防桌面壁纸透色影响色彩判断）。
    pub stage_surface: Hsla,
    /// 浮卡内页头底线与极细分隔线。
    pub pane_divider: Hsla,
    /// 克制型提醒微徽标（8 位提示、假定色彩配置、未保存等）。
    pub notice_bg: Hsla,
    pub notice_fg: Hsla,
    pub notice_border: Hsla,
    /// 快捷键键帽底色与描边。
    pub kbd_bg: Hsla,
    pub kbd_border: Hsla,
    /// 参数偏离默认值 / 已有 `.spektrum` 参数文件的微小指示圆点色。
    pub modified_dot: Hsla,
    /// 电影负片 / 电影正片缩略图角标（「电影」）。
    pub cine_badge_bg: Hsla,
    pub cine_badge_fg: Hsla,
    /// 照片缩略图上的格式角标文字（底色同为 `cine_badge_bg` 深色，两套主题都用浅字）。
    pub photo_badge_fg: Hsla,
    /// 印放青 / 品 / 黄滤色标签前的低饱和光学滤片圆点色。
    pub filter_cyan: Hsla,
    pub filter_magenta: Hsla,
    pub filter_yellow: Hsla,
    /// 黑白负片镜头滤镜（黄 No. 8、橙 No. 21、红 No. 25、绿 No. 58）分段胶囊上的低饱和滤片圆点色。
    pub lens_yellow: Hsla,
    pub lens_orange: Hsla,
    pub lens_red: Hsla,
    pub lens_green: Hsla,
    /// 印放曝光与 CMY 滤色滑块轨道的低饱和双向渐变端色（直观呈现暗房加减方向）。
    pub slider_print_light: Hsla,
    pub slider_print_dark: Hsla,
    pub slider_cyan_left: Hsla,
    pub slider_cyan_right: Hsla,
    pub slider_magenta_left: Hsla,
    pub slider_magenta_right: Hsla,
    pub slider_yellow_left: Hsla,
    pub slider_yellow_right: Hsla,
    /// 色温（冷蓝—暖琥珀）与色调（偏绿—偏品）滑块轨道的低饱和双向渐变端色（D-43）。
    pub slider_temp_cool: Hsla,
    pub slider_temp_warm: Hsla,
    pub slider_tint_green: Hsla,
    pub slider_tint_magenta: Hsla,
    /// 极简直方图通道填充、亮度描边、分区参考线与溢出提示微圆点。
    pub hist_red: Hsla,
    pub hist_green: Hsla,
    pub hist_blue: Hsla,
    pub hist_luma_stroke: Hsla,
    pub hist_grid: Hsla,
    pub hist_clip_idle: Hsla,
    pub hist_clip_shadow: Hsla,
    pub hist_clip_highlight: Hsla,
    /// 毛玻璃面板内的微凹交互控件底色（输入框、下拉框：浅色微暗半透明，深色微亮半透明，摒弃突兀白底）。
    pub control_bg: Hsla,
    /// 精密暗房滑块轨道、激活填充、手柄底色与描边。
    pub slider_track: Hsla,
    pub slider_fill: Hsla,
    pub slider_thumb: Hsla,
    pub slider_thumb_border: Hsla,
    /// 同心圆角层级：外浮卡 → 浮卡内贴边（减去外沿细边的宽度）→ 内分组/试样卡 → 控件 → 微徽标。
    pub pane_radius: Pixels,
    pub pane_inner_radius: Pixels,
    pub card_radius: Pixels,
    pub control_radius: Pixels,
    pub badge_radius: Pixels,
}

impl StudioTokens {
    pub fn of(cx: &App) -> Self {
        let settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        Self::for_state(
            cx.theme().is_dark(),
            platform_supports_glass(),
            settings.glass_transparency,
            settings.stage_mat,
        )
    }

    pub fn for_state(
        is_dark: bool,
        platform_glass: bool,
        glass_transparency: f32,
        stage_mat: StageMatTone,
    ) -> Self {
        let glass_strength = if platform_glass {
            (AppSettings::clamp_transparency(glass_transparency) / MAX_GLASS_TRANSPARENCY)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let stage_surface = Self::stage_mat_color(is_dark, stage_mat);

        if is_dark {
            Self {
                is_dark: true,
                glass_strength,
                stage_surface,
                pane_divider: hsla(0.0, 0.0, 1.0, 0.08),
                notice_bg: hsla(38.0 / 360.0, 0.80, 0.54, 0.16),
                notice_fg: hsla(42.0 / 360.0, 0.85, 0.72, 1.0),
                notice_border: hsla(38.0 / 360.0, 0.75, 0.56, 0.26),
                kbd_bg: hsla(0.0, 0.0, 1.0, 0.07),
                kbd_border: hsla(0.0, 0.0, 1.0, 0.13),
                modified_dot: hsla(0.0, 0.0, 0.92, 0.90),
                cine_badge_bg: hsla(0.0, 0.0, 0.07, 0.78),
                cine_badge_fg: hsla(42.0 / 360.0, 0.85, 0.74, 1.0),
                photo_badge_fg: hsla(0.0, 0.0, 0.96, 1.0),
                filter_cyan: hsla(192.0 / 360.0, 0.58, 0.56, 1.0),
                filter_magenta: hsla(328.0 / 360.0, 0.56, 0.62, 1.0),
                filter_yellow: hsla(44.0 / 360.0, 0.74, 0.60, 1.0),
                lens_yellow: hsla(50.0 / 360.0, 0.70, 0.58, 1.0),
                lens_orange: hsla(28.0 / 360.0, 0.70, 0.58, 1.0),
                lens_red: hsla(4.0 / 360.0, 0.58, 0.58, 1.0),
                lens_green: hsla(128.0 / 360.0, 0.40, 0.52, 1.0),
                slider_print_light: hsla(0.0, 0.0, 0.95, 0.34),
                slider_print_dark: hsla(0.0, 0.0, 0.05, 0.45),
                slider_cyan_left: hsla(190.0 / 360.0, 0.58, 0.54, 0.40),
                slider_cyan_right: hsla(4.0 / 360.0, 0.62, 0.56, 0.40),
                slider_magenta_left: hsla(322.0 / 360.0, 0.56, 0.58, 0.40),
                slider_magenta_right: hsla(136.0 / 360.0, 0.48, 0.50, 0.40),
                slider_yellow_left: hsla(46.0 / 360.0, 0.72, 0.56, 0.42),
                slider_yellow_right: hsla(218.0 / 360.0, 0.64, 0.60, 0.42),
                slider_temp_cool: hsla(210.0 / 360.0, 0.58, 0.60, 0.40),
                slider_temp_warm: hsla(36.0 / 360.0, 0.74, 0.56, 0.42),
                slider_tint_green: hsla(132.0 / 360.0, 0.44, 0.50, 0.38),
                slider_tint_magenta: hsla(320.0 / 360.0, 0.52, 0.60, 0.38),
                hist_red: hsla(4.0 / 360.0, 0.68, 0.58, 0.28),
                hist_green: hsla(142.0 / 360.0, 0.54, 0.52, 0.26),
                hist_blue: hsla(214.0 / 360.0, 0.68, 0.60, 0.30),
                hist_luma_stroke: hsla(0.0, 0.0, 0.92, 0.72),
                hist_grid: hsla(0.0, 0.0, 1.0, 0.06),
                hist_clip_idle: hsla(0.0, 0.0, 1.0, 0.16),
                hist_clip_shadow: hsla(212.0 / 360.0, 0.72, 0.65, 0.92),
                hist_clip_highlight: hsla(4.0 / 360.0, 0.78, 0.62, 0.92),
                control_bg: hsla(0.0, 0.0, 1.0, 0.06),
                slider_track: hsla(0.0, 0.0, 1.0, 0.16),
                slider_fill: hsla(0.0, 0.0, 0.92, 0.80),
                slider_thumb: hsla(0.0, 0.0, 0.95, 0.98),
                slider_thumb_border: hsla(0.0, 0.0, 0.0, 0.35),
                pane_radius: px(16.0),
                pane_inner_radius: px(15.5),
                card_radius: px(9.0),
                control_radius: px(7.0),
                badge_radius: px(5.0),
            }
        } else {
            Self {
                is_dark: false,
                glass_strength,
                stage_surface,
                pane_divider: hsla(0.0, 0.0, 0.0, 0.07),
                notice_bg: hsla(38.0 / 360.0, 0.85, 0.50, 0.12),
                notice_fg: hsla(30.0 / 360.0, 0.80, 0.34, 1.0),
                notice_border: hsla(36.0 / 360.0, 0.75, 0.45, 0.24),
                kbd_bg: hsla(0.0, 0.0, 1.0, 0.55),
                kbd_border: hsla(0.0, 0.0, 0.0, 0.10),
                modified_dot: hsla(0.0, 0.0, 0.14, 0.88),
                cine_badge_bg: hsla(0.0, 0.0, 0.07, 0.76),
                cine_badge_fg: hsla(42.0 / 360.0, 0.85, 0.74, 1.0),
                photo_badge_fg: hsla(0.0, 0.0, 0.96, 1.0),
                filter_cyan: hsla(192.0 / 360.0, 0.56, 0.42, 1.0),
                filter_magenta: hsla(328.0 / 360.0, 0.52, 0.48, 1.0),
                filter_yellow: hsla(44.0 / 360.0, 0.72, 0.47, 1.0),
                lens_yellow: hsla(50.0 / 360.0, 0.70, 0.46, 1.0),
                lens_orange: hsla(28.0 / 360.0, 0.68, 0.48, 1.0),
                lens_red: hsla(4.0 / 360.0, 0.56, 0.48, 1.0),
                lens_green: hsla(128.0 / 360.0, 0.40, 0.38, 1.0),
                slider_print_light: hsla(0.0, 0.0, 0.98, 0.65),
                slider_print_dark: hsla(0.0, 0.0, 0.10, 0.36),
                slider_cyan_left: hsla(190.0 / 360.0, 0.62, 0.44, 0.36),
                slider_cyan_right: hsla(4.0 / 360.0, 0.65, 0.48, 0.36),
                slider_magenta_left: hsla(322.0 / 360.0, 0.58, 0.48, 0.36),
                slider_magenta_right: hsla(136.0 / 360.0, 0.50, 0.40, 0.36),
                slider_yellow_left: hsla(46.0 / 360.0, 0.76, 0.48, 0.42),
                slider_yellow_right: hsla(218.0 / 360.0, 0.66, 0.50, 0.38),
                slider_temp_cool: hsla(210.0 / 360.0, 0.62, 0.50, 0.36),
                slider_temp_warm: hsla(36.0 / 360.0, 0.78, 0.48, 0.40),
                slider_tint_green: hsla(132.0 / 360.0, 0.48, 0.40, 0.36),
                slider_tint_magenta: hsla(320.0 / 360.0, 0.56, 0.50, 0.36),
                hist_red: hsla(4.0 / 360.0, 0.68, 0.50, 0.28),
                hist_green: hsla(142.0 / 360.0, 0.54, 0.42, 0.26),
                hist_blue: hsla(214.0 / 360.0, 0.68, 0.50, 0.30),
                hist_luma_stroke: hsla(0.0, 0.0, 0.16, 0.72),
                hist_grid: hsla(0.0, 0.0, 0.0, 0.06),
                hist_clip_idle: hsla(0.0, 0.0, 0.0, 0.14),
                hist_clip_shadow: hsla(212.0 / 360.0, 0.72, 0.46, 0.92),
                hist_clip_highlight: hsla(4.0 / 360.0, 0.78, 0.48, 0.92),
                control_bg: hsla(0.0, 0.0, 0.0, 0.045),
                slider_track: hsla(0.0, 0.0, 0.0, 0.14),
                slider_fill: hsla(0.0, 0.0, 0.16, 0.74),
                slider_thumb: hsla(0.0, 0.0, 0.98, 0.98),
                slider_thumb_border: hsla(0.0, 0.0, 0.0, 0.22),
                pane_radius: px(16.0),
                pane_inner_radius: px(16.0),
                card_radius: px(9.0),
                control_radius: px(7.0),
                badge_radius: px(5.0),
            }
        }
    }

    /// 照片画布衬底色：严格保证 100% 不透明与零饱和度。
    pub fn stage_mat_color(is_dark: bool, tone: StageMatTone) -> Hsla {
        match tone {
            StageMatTone::FollowTheme => {
                if is_dark {
                    hsla(0.0, 0.0, 0.08, 1.0)
                } else {
                    hsla(0.0, 0.0, 0.94, 1.0)
                }
            }
            StageMatTone::NeutralGray => hsla(0.0, 0.0, 0.46, 1.0),
            StageMatTone::DarkCharcoal => hsla(0.0, 0.0, 0.09, 1.0),
            StageMatTone::DeepBlack => hsla(0.0, 0.0, 0.03, 1.0),
        }
    }

    /// 主浮卡的外投影（由 `ui::PaneShadowLayer` 统一画在所有浮卡下面，不写进 `Pane` 材质，
    /// 否则后画的浮卡会把影子投到先画的浮卡和照片上）。
    pub fn pane_shadows(&self) -> Vec<BoxShadow> {
        if self.is_dark {
            vec![
                drop_shadow(0.0, 1.0, 0.0, 0.34),
                drop_shadow(2.0, 4.0, -1.0, 0.22),
                drop_shadow(6.0, 11.0, -3.0, 0.24),
            ]
        } else {
            vec![
                // 贴边接触影代替描边界定轮廓，中层影托起，环境影向下散开。
                drop_shadow(0.0, 0.75, 0.0, 0.11),
                drop_shadow(1.5, 3.5, -0.5, 0.08),
                drop_shadow(6.0, 11.0, -3.0, 0.10),
            ]
        }
    }

    /// 解析指定毛玻璃层级的完整光学材质配方，随 `glass_strength` 平滑变化。
    pub fn glass(&self, tier: GlassTier) -> GlassMaterial {
        let t = self.glass_strength;
        match (self.is_dark, tier) {
            // ── Light Mode ──────────────────────────────────────────────
            // Shell 从 1.0（实色）平滑过渡至 0.14（极致通透）；默认 48% 时约 0.42，一眼即见柔雾流动。
            (false, GlassTier::Shell) => {
                let top_a = lerp(1.0, 0.14, t);
                let bot_a = lerp(1.0, 0.20, t);
                let top_l = lerp(0.925, 0.985, t);
                let bot_l = lerp(0.925, 0.955, t);
                GlassMaterial {
                    background: vertical_glass(
                        hsla(0.0, 0.0, top_l, top_a),
                        hsla(0.0, 0.0, bot_l, bot_a),
                    ),
                    edge: None,
                    radius: px(0.0),
                    shadows: Vec::new(),
                }
            }
            // Pane 叠加在 Shell 上：默认 48% 时自身 alpha ≈ 0.67–0.71，通透且字迹锐利。
            // 阴影会从半透明的卡面下透上来，alpha 已为此抬高；不透明时取浅灰，和白色页头、对话框分组卡分得出来。
            (false, GlassTier::Pane) => {
                let top_a = lerp(1.0, 0.48, t);
                let bot_a = lerp(1.0, 0.42, t);
                let lightness = lerp(0.958, 1.0, t);
                GlassMaterial {
                    background: vertical_glass(
                        hsla(0.0, 0.0, lightness, top_a),
                        hsla(0.0, 0.0, lightness - 0.008, bot_a),
                    ),
                    edge: None,
                    radius: self.pane_radius,
                    shadows: vec![top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.0, 0.52, t)))],
                }
            }
            (false, GlassTier::Header) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 1.0, lerp(0.96, 0.24, t)),
                    hsla(0.0, 0.0, 0.985, lerp(0.92, 0.12, t)),
                ),
                edge: None,
                radius: px(0.0),
                shadows: vec![top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.0, 0.72, t)))],
            },
            (false, GlassTier::Section) => GlassMaterial {
                // 没有描边，只靠底色比浮卡更白分组；始终用白，任何透明度下明暗方向都一致。
                background: hsla(0.0, 0.0, 1.0, lerp(1.0, 0.52, t)).into(),
                edge: None,
                radius: self.card_radius,
                shadows: Vec::new(),
            },
            (false, GlassTier::Card) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 1.0, lerp(1.0, 0.56, t)),
                    hsla(0.0, 0.0, 0.99, lerp(1.0, 0.44, t)),
                ),
                edge: None,
                radius: self.card_radius,
                shadows: vec![
                    top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.0, 0.92, t))),
                    drop_shadow(0.0, 0.75, 0.0, 0.10),
                    drop_shadow(1.5, 3.0, -0.5, 0.06),
                    drop_shadow(6.0, 10.0, -3.0, 0.08),
                ],
            },
            (false, GlassTier::PillTrack) => GlassMaterial {
                background: hsla(0.0, 0.0, 0.0, lerp(0.055, 0.085, t)).into(),
                edge: Some(GlassEdge::control(hsla(0.0, 0.0, 0.0, 0.06))),
                radius: px(9999.0),
                shadows: vec![top_specular_rim(hsla(0.0, 0.0, 0.0, 0.05))],
            },
            (false, GlassTier::PillActive) => GlassMaterial {
                // 毛玻璃上的激活态采用“半透明变深”而非刺眼纯白底，与原生磨砂材质融为一体。
                background: vertical_glass(
                    hsla(0.0, 0.0, 0.0, lerp(0.09, 0.11, t)),
                    hsla(0.0, 0.0, 0.0, lerp(0.11, 0.14, t)),
                ),
                edge: Some(GlassEdge::control(hsla(0.0, 0.0, 0.0, 0.10))),
                radius: px(9999.0),
                shadows: vec![
                    top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.35, 0.55, t))),
                    BoxShadow::new(px(0.0), px(1.0), hsla(0.0, 0.0, 0.0, 0.05))
                        .blur_radius(px(1.5)),
                ],
            },
            (false, GlassTier::Badge) => GlassMaterial {
                background: hsla(0.0, 0.0, 0.0, lerp(0.055, 0.075, t)).into(),
                edge: None,
                radius: self.badge_radius,
                shadows: Vec::new(),
            },

            // ── Dark Mode ───────────────────────────────────────────────
            (true, GlassTier::Shell) => {
                let top_a = lerp(1.0, 0.18, t);
                let bot_a = lerp(1.0, 0.26, t);
                GlassMaterial {
                    background: vertical_glass(
                        hsla(0.0, 0.0, 0.075, top_a),
                        hsla(0.0, 0.0, 0.045, bot_a),
                    ),
                    edge: None,
                    radius: px(0.0),
                    shadows: Vec::new(),
                }
            }
            (true, GlassTier::Pane) => {
                let top_a = lerp(1.0, 0.36, t);
                let bot_a = lerp(1.0, 0.28, t);
                GlassMaterial {
                    background: vertical_glass(
                        hsla(0.0, 0.0, 0.14, top_a),
                        hsla(0.0, 0.0, 0.105, bot_a),
                    ),
                    edge: Some(GlassEdge::hairline(hsla(
                        0.0,
                        0.0,
                        1.0,
                        lerp(0.11, 0.14, t),
                    ))),
                    radius: self.pane_radius,
                    shadows: vec![top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.08, 0.18, t)))],
                }
            }
            (true, GlassTier::Header) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 1.0, lerp(0.04, 0.07, t)),
                    hsla(0.0, 0.0, 1.0, lerp(0.02, 0.02, t)),
                ),
                edge: None,
                radius: px(0.0),
                shadows: vec![top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.05, 0.12, t)))],
            },
            (true, GlassTier::Section) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 1.0, lerp(0.045, 0.065, t)),
                    hsla(0.0, 0.0, 1.0, lerp(0.03, 0.035, t)),
                ),
                edge: None,
                radius: self.card_radius,
                shadows: vec![top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.04, 0.10, t)))],
            },
            (true, GlassTier::Card) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 0.18, lerp(1.0, 0.58, t)),
                    hsla(0.0, 0.0, 0.14, lerp(1.0, 0.48, t)),
                ),
                edge: Some(GlassEdge::hairline(hsla(
                    0.0,
                    0.0,
                    1.0,
                    lerp(0.11, 0.14, t),
                ))),
                radius: self.card_radius,
                shadows: vec![
                    top_specular_rim(hsla(0.0, 0.0, 1.0, lerp(0.08, 0.16, t))),
                    BoxShadow::new(px(0.0), px(2.0), hsla(0.0, 0.0, 0.0, 0.30))
                        .blur_radius(px(4.0)),
                ],
            },
            (true, GlassTier::PillTrack) => GlassMaterial {
                background: hsla(0.0, 0.0, 0.0, lerp(0.24, 0.32, t)).into(),
                edge: Some(GlassEdge::control(hsla(0.0, 0.0, 1.0, 0.095))),
                radius: px(9999.0),
                shadows: vec![top_specular_rim(hsla(0.0, 0.0, 0.0, 0.34))],
            },
            (true, GlassTier::PillActive) => GlassMaterial {
                background: vertical_glass(
                    hsla(0.0, 0.0, 0.28, lerp(1.0, 0.78, t)),
                    hsla(0.0, 0.0, 0.22, lerp(1.0, 0.68, t)),
                ),
                edge: Some(GlassEdge::control(hsla(0.0, 0.0, 1.0, 0.14))),
                radius: px(9999.0),
                shadows: vec![
                    top_specular_rim(hsla(0.0, 0.0, 1.0, 0.20)),
                    BoxShadow::new(px(0.0), px(1.0), hsla(0.0, 0.0, 0.0, 0.32))
                        .blur_radius(px(2.5)),
                ],
            },
            (true, GlassTier::Badge) => GlassMaterial {
                background: hsla(0.0, 0.0, 1.0, lerp(0.08, 0.09, t)).into(),
                edge: None,
                radius: self.badge_radius,
                shadows: Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeRegistry;

    use super::{DARK_THEME_NAME, LIGHT_THEME_NAME, STUDIO_THEME_JSON, StudioTokens};
    use crate::settings::{DEFAULT_GLASS_TRANSPARENCY, MAX_GLASS_TRANSPARENCY, StageMatTone};
    use crate::ui::GlassTier;

    #[test]
    fn studio_theme_json_parses_both_light_and_dark() {
        let mut registry = ThemeRegistry::default();
        registry
            .load_themes_from_str(STUDIO_THEME_JSON)
            .expect("内置 Spektrum Studio 主题 JSON 必须有效");
        assert!(registry.themes().contains_key(LIGHT_THEME_NAME));
        assert!(registry.themes().contains_key(DARK_THEME_NAME));
    }

    #[test]
    fn glass_materials_resolve_all_tiers_and_keep_stage_mat_neutral_opaque() {
        for is_dark in [false, true] {
            for platform_glass in [false, true] {
                for transparency in [0.0, DEFAULT_GLASS_TRANSPARENCY, MAX_GLASS_TRANSPARENCY] {
                    for mat in StageMatTone::ALL {
                        let tokens =
                            StudioTokens::for_state(is_dark, platform_glass, transparency, mat);
                        // 照片正后方衬底始终保持 100% 不透明中性灰，杜绝桌面壁纸透色偏色。
                        assert_eq!(tokens.stage_surface.a, 1.0);
                        assert_eq!(tokens.stage_surface.s, 0.0);

                        for tier in GlassTier::ALL {
                            let material = tokens.glass(tier);
                            // 卡片靠阴影和底色分层：浅色不描边，深色只有浮卡留一圈 0.5 px 亮边。
                            let edge_width = material.edge.map(|edge| f32::from(edge.width));
                            match tier {
                                GlassTier::Pane | GlassTier::Card => {
                                    assert_eq!(edge_width, is_dark.then_some(0.5), "{tier:?}");
                                    assert!(!material.shadows.is_empty(), "{tier:?} 必须带高光");
                                }
                                GlassTier::PillActive => {
                                    assert_eq!(edge_width, Some(1.0), "激活胶囊必须带描边");
                                    assert!(!material.shadows.is_empty(), "激活胶囊必须带托举影");
                                }
                                GlassTier::PillTrack => assert_eq!(edge_width, Some(1.0)),
                                GlassTier::Shell
                                | GlassTier::Header
                                | GlassTier::Section
                                | GlassTier::Badge => assert_eq!(edge_width, None, "{tier:?}"),
                            }
                        }
                        // 主浮卡的外投影由 PaneShadowLayer 统一画在下面，材质里只留内高光。
                        assert!(
                            tokens
                                .glass(GlassTier::Pane)
                                .shadows
                                .iter()
                                .all(|shadow| shadow.inset)
                        );
                        assert_eq!(tokens.pane_shadows().len(), 3);
                    }
                }
            }
        }
    }
}
