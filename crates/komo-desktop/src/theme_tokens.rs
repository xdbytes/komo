//! 由 `scripts/gen-design-tokens.py` 从 `docs/design/tokens.json` 自动生成。
//! 严禁手改本文件！如需调整颜色、圆角或空间尺寸，请修改 `docs/design/tokens.json` 后运行：
//! `python3 scripts/gen-design-tokens.py`

use gpui_kit::{Hsla, hsla, rgb};

pub const LIGHT_THEME_NAME: &str = "Komo Light";
pub const DARK_THEME_NAME: &str = "Komo Dark";

pub const TITLEBAR_HEIGHT_REMS: f32 = 2.5;
pub const PANE_HEADER_HEIGHT_REMS: f32 = 2.25;
pub const FILM_PANEL_WIDTH_REMS: f32 = 17.5;
pub const INSPECTOR_WIDTH_REMS: f32 = 18.5;
pub const FILMSTRIP_HEIGHT_REMS: f32 = 6.25;

pub const RADIUS_DIALOG: f32 = 10.0;
pub const RADIUS_CARD: f32 = 8.0;
pub const RADIUS_CONTROL: f32 = 6.0;
pub const RADIUS_SEGMENT: f32 = 4.0;

pub fn hud_overlay_fill() -> Hsla {
    hsla(0.0, 0.0, 23.0 / 255.0, 0.84)
}

pub fn hud_overlay_text() -> Hsla {
    hsla(0.0, 0.0, 245.0 / 255.0, 1.0)
}

pub fn stage_mat_dark_charcoal() -> Hsla {
    hsla(0.0, 0.0, 23.0 / 255.0, 1.0)
}

pub fn stage_mat_neutral_gray() -> Hsla {
    hsla(0.0, 0.0, 117.0 / 255.0, 1.0)
}

pub fn stage_mat_deep_black() -> Hsla {
    hsla(0.0, 0.0, 8.0 / 255.0, 1.0)
}

pub fn stage_mat_follow_light() -> Hsla {
    hsla(0.0, 0.0, 28.0 / 255.0, 1.0)
}

pub fn stage_mat_follow_dark() -> Hsla {
    hsla(0.0, 0.0, 19.0 / 255.0, 1.0)
}

#[derive(Clone, Copy, Debug)]
pub struct GeneratedPalette {
    pub background: Hsla,
    pub surface_raised: Hsla,
    pub fill: Hsla,
    pub fill_active: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub hover_overlay: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub accent_red: Hsla,
    pub slider_track: Hsla,
    pub slider_fill: Hsla,
    pub slider_knob: Hsla,
    pub slider_knob_border: Hsla,
    pub film_base: Hsla,
    pub notice_bg: Hsla,
    pub notice_fg: Hsla,
    pub notice_border: Hsla,
    pub filter_cyan: Hsla,
    pub filter_magenta: Hsla,
    pub filter_yellow: Hsla,
    pub lens_yellow: Hsla,
    pub lens_orange: Hsla,
    pub lens_red: Hsla,
    pub lens_green: Hsla,
    pub hist_luma_fill: Hsla,
    pub hist_luma_stroke: Hsla,
    pub hist_red: Hsla,
    pub hist_green: Hsla,
    pub hist_blue: Hsla,
    pub hist_grid: Hsla,
    pub hist_clip_idle: Hsla,
}

pub fn light_palette() -> GeneratedPalette {
    GeneratedPalette {
        background: hsla(0.0, 0.0, 250.0 / 255.0, 1.0),
        surface_raised: hsla(0.0, 0.0, 1.0, 1.0),
        fill: hsla(0.0, 0.0, 0.0, 0.06),
        fill_active: hsla(0.0, 0.0, 1.0, 1.0),
        line: hsla(0.0, 0.0, 0.0, 0.1),
        line_strong: hsla(0.0, 0.0, 0.0, 0.22),
        hover_overlay: hsla(0.0, 0.0, 0.0, 0.05),
        text_primary: hsla(0.0, 0.0, 23.0 / 255.0, 1.0),
        text_secondary: hsla(0.0, 0.0, 102.0 / 255.0, 1.0),
        text_tertiary: hsla(0.0, 0.0, 112.0 / 255.0, 1.0),
        accent_red: rgb(0xC83322).into(),
        slider_track: hsla(0.0, 0.0, 0.0, 0.15),
        slider_fill: hsla(0.0, 0.0, 85.0 / 255.0, 1.0),
        slider_knob: hsla(0.0, 0.0, 1.0, 1.0),
        slider_knob_border: hsla(0.0, 0.0, 0.0, 0.28),
        film_base: hsla(0.0, 0.0, 35.0 / 255.0, 1.0),
        notice_bg: hsla(36.0 / 360.0, 0.55, 0.45, 0.11),
        notice_fg: hsla(28.0 / 360.0, 0.62, 0.3, 1.0),
        notice_border: hsla(34.0 / 360.0, 0.52, 0.4, 0.24),
        filter_cyan: hsla(192.0 / 360.0, 0.46, 0.4, 1.0),
        filter_magenta: hsla(328.0 / 360.0, 0.44, 0.46, 1.0),
        filter_yellow: hsla(44.0 / 360.0, 0.6, 0.45, 1.0),
        lens_yellow: hsla(50.0 / 360.0, 0.6, 0.44, 1.0),
        lens_orange: hsla(28.0 / 360.0, 0.58, 0.46, 1.0),
        lens_red: hsla(4.0 / 360.0, 0.48, 0.46, 1.0),
        lens_green: hsla(128.0 / 360.0, 0.36, 0.36, 1.0),
        hist_luma_fill: hsla(0.0, 0.0, 46.0 / 255.0, 0.16),
        hist_luma_stroke: hsla(0.0, 0.0, 36.0 / 255.0, 0.78),
        hist_red: hsla(4.0 / 360.0, 0.48, 0.44, 0.46),
        hist_green: hsla(142.0 / 360.0, 0.38, 0.38, 0.42),
        hist_blue: hsla(214.0 / 360.0, 0.48, 0.44, 0.48),
        hist_grid: hsla(0.0, 0.0, 0.0, 0.08),
        hist_clip_idle: hsla(0.0, 0.0, 0.0, 0.18),
    }
}

pub fn dark_palette() -> GeneratedPalette {
    GeneratedPalette {
        background: hsla(0.0, 0.0, 20.0 / 255.0, 1.0),
        surface_raised: hsla(0.0, 0.0, 28.0 / 255.0, 1.0),
        fill: hsla(0.0, 0.0, 1.0, 0.07),
        fill_active: hsla(0.0, 0.0, 58.0 / 255.0, 1.0),
        line: hsla(0.0, 0.0, 1.0, 0.09),
        line_strong: hsla(0.0, 0.0, 1.0, 0.2),
        hover_overlay: hsla(0.0, 0.0, 1.0, 0.06),
        text_primary: hsla(0.0, 0.0, 242.0 / 255.0, 1.0),
        text_secondary: hsla(0.0, 0.0, 155.0 / 255.0, 1.0),
        text_tertiary: hsla(0.0, 0.0, 134.0 / 255.0, 1.0),
        accent_red: rgb(0xD83A28).into(),
        slider_track: hsla(0.0, 0.0, 1.0, 0.17),
        slider_fill: hsla(0.0, 0.0, 189.0 / 255.0, 1.0),
        slider_knob: hsla(0.0, 0.0, 242.0 / 255.0, 1.0),
        slider_knob_border: hsla(0.0, 0.0, 1.0, 0.0),
        film_base: hsla(0.0, 0.0, 11.0 / 255.0, 1.0),
        notice_bg: hsla(36.0 / 360.0, 0.55, 0.48, 0.14),
        notice_fg: hsla(38.0 / 360.0, 0.65, 0.72, 1.0),
        notice_border: hsla(36.0 / 360.0, 0.5, 0.52, 0.26),
        filter_cyan: hsla(192.0 / 360.0, 0.48, 0.54, 1.0),
        filter_magenta: hsla(328.0 / 360.0, 0.46, 0.6, 1.0),
        filter_yellow: hsla(44.0 / 360.0, 0.62, 0.58, 1.0),
        lens_yellow: hsla(50.0 / 360.0, 0.62, 0.56, 1.0),
        lens_orange: hsla(28.0 / 360.0, 0.62, 0.56, 1.0),
        lens_red: hsla(4.0 / 360.0, 0.52, 0.56, 1.0),
        lens_green: hsla(128.0 / 360.0, 0.36, 0.5, 1.0),
        hist_luma_fill: hsla(0.0, 0.0, 217.0 / 255.0, 0.18),
        hist_luma_stroke: hsla(0.0, 0.0, 230.0 / 255.0, 0.78),
        hist_red: hsla(4.0 / 360.0, 0.48, 0.56, 0.48),
        hist_green: hsla(142.0 / 360.0, 0.38, 0.5, 0.44),
        hist_blue: hsla(214.0 / 360.0, 0.48, 0.58, 0.5),
        hist_grid: hsla(0.0, 0.0, 1.0, 0.07),
        hist_clip_idle: hsla(0.0, 0.0, 1.0, 0.16),
    }
}

pub const THEME_JSON: &str = r##"{
  "name": "Komo",
  "author": "Komo",
  "themes": [
    {
      "is_default": true,
      "name": "Komo Light",
      "mode": "light",
      "radius": 6,
      "radius.lg": 8,
      "window.radius": 0,
      "shadow": false,
      "colors": {
        "background": "#FAFAFA",
        "foreground": "#171717",
        "border": "#0000001A",
        "input.border": "#0000001A",
        "ring": "#00000038",
        "muted.background": "#0000000F",
        "muted.foreground": "#666666",
        "accent.background": "#0000000F",
        "accent.foreground": "#171717",
        "primary.background": "#171717",
        "primary.hover.background": "#333333",
        "primary.active.background": "#000000",
        "primary.foreground": "#FFFFFF",
        "secondary.background": "#00000000",
        "secondary.hover.background": "#0000000D",
        "secondary.active.background": "#0000000F",
        "secondary.foreground": "#171717",
        "popover.background": "#FFFFFF",
        "popover.foreground": "#171717",
        "group_box.background": "#00000000",
        "group_box.foreground": "#171717",
        "list.background": "#00000000",
        "list.hover.background": "#0000000D",
        "list.active.background": "#0000000F",
        "list.active.border": "#00000038",
        "list.even.background": "#00000005",
        "list.head.background": "#0000000F",
        "slider.bar.background": "#555555",
        "slider.thumb.background": "#FFFFFF",
        "progress_bar.background": "#171717",
        "tab_bar.background": "#FAFAFA",
        "tab_bar.segmented.background": "#0000000F",
        "tab.background": "#00000000",
        "tab.active.background": "#FFFFFF",
        "tab.active.foreground": "#171717",
        "tab.foreground": "#666666",
        "title_bar.background": "#FAFAFA",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#0000002E",
        "scrollbar.thumb.hover.background": "#00000052",
        "danger.background": "#C83322",
        "danger.foreground": "#F5F5F5",
        "warning.background": "#8A5A12",
        "warning.foreground": "#F5F5F5",
        "success.background": "#2D6A4F",
        "success.foreground": "#F5F5F5",
        "info.background": "#171717",
        "info.foreground": "#FFFFFF",
        "overlay": "#0000004C",
        "window.border": "#0000001A"
      }
    },
    {
      "is_default": false,
      "name": "Komo Dark",
      "mode": "dark",
      "radius": 6,
      "radius.lg": 8,
      "window.radius": 0,
      "shadow": false,
      "colors": {
        "background": "#141414",
        "foreground": "#F2F2F2",
        "border": "#FFFFFF17",
        "input.border": "#FFFFFF17",
        "ring": "#FFFFFF33",
        "muted.background": "#FFFFFF12",
        "muted.foreground": "#9B9B9B",
        "accent.background": "#FFFFFF12",
        "accent.foreground": "#F2F2F2",
        "primary.background": "#F2F2F2",
        "primary.hover.background": "#FFFFFF",
        "primary.active.background": "#D6D6D6",
        "primary.foreground": "#111111",
        "secondary.background": "#00000000",
        "secondary.hover.background": "#FFFFFF0F",
        "secondary.active.background": "#FFFFFF12",
        "secondary.foreground": "#F2F2F2",
        "popover.background": "#1C1C1C",
        "popover.foreground": "#F2F2F2",
        "group_box.background": "#00000000",
        "group_box.foreground": "#F2F2F2",
        "list.background": "#00000000",
        "list.hover.background": "#FFFFFF0F",
        "list.active.background": "#FFFFFF12",
        "list.active.border": "#FFFFFF33",
        "list.even.background": "#FFFFFF05",
        "list.head.background": "#FFFFFF12",
        "slider.bar.background": "#BDBDBD",
        "slider.thumb.background": "#F2F2F2",
        "progress_bar.background": "#F2F2F2",
        "tab_bar.background": "#141414",
        "tab_bar.segmented.background": "#FFFFFF12",
        "tab.background": "#00000000",
        "tab.active.background": "#3A3A3A",
        "tab.active.foreground": "#F2F2F2",
        "tab.foreground": "#9B9B9B",
        "title_bar.background": "#141414",
        "title_bar.border": "#00000000",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#FFFFFF29",
        "scrollbar.thumb.hover.background": "#FFFFFF47",
        "danger.background": "#D83A28",
        "danger.foreground": "#F5F5F5",
        "warning.background": "#C28228",
        "warning.foreground": "#141414",
        "success.background": "#3B8C66",
        "success.foreground": "#141414",
        "info.background": "#F2F2F2",
        "info.foreground": "#111111",
        "overlay": "#0000008C",
        "window.border": "#FFFFFF17"
      }
    }
  ]
}"##;
