//! 由 `scripts/gen-design-tokens.py` 从 `docs/design/tokens.json` 自动生成。
//! 严禁手改本文件！如需调整色板、圆角或空间尺，请修改 `docs/design/tokens.json` 后运行：
//! `python3 scripts/gen-design-tokens.py`

use gpui_kit::{Hsla, hsla, rgb};

pub const LIGHT_THEME_NAME: &str = "Spektrum Instrument Silver";
pub const DARK_THEME_NAME: &str = "Spektrum Instrument Titanium";

pub const TITLEBAR_HEIGHT_REMS: f32 = 2.5;
pub const PANE_HEADER_HEIGHT_REMS: f32 = 2.25;
pub const FILM_PANEL_WIDTH_REMS: f32 = 17.5;
pub const INSPECTOR_WIDTH_REMS: f32 = 18.5;
pub const FILMSTRIP_HEIGHT_REMS: f32 = 6.25;
pub const SHELL_GAP_REMS: f32 = 0.375;

pub const RADIUS_PANE: f32 = 6.0;
pub const RADIUS_PANE_INNER: f32 = 5.0;
pub const RADIUS_CANVAS: f32 = 4.0;
pub const RADIUS_CARD: f32 = 6.0;
pub const RADIUS_CONTROL: f32 = 5.0;
pub const RADIUS_SEGMENT: f32 = 3.5;
pub const RADIUS_BADGE: f32 = 3.5;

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

pub fn stage_mat_follow_silver() -> Hsla {
    hsla(0.0, 0.0, 28.0 / 255.0, 1.0)
}

pub fn stage_mat_follow_titanium() -> Hsla {
    hsla(0.0, 0.0, 19.0 / 255.0, 1.0)
}

#[derive(Clone, Copy, Debug)]
pub struct GeneratedPalette {
    pub chassis_bg: Hsla,
    pub surface_panel: Hsla,
    pub surface_recessed: Hsla,
    pub surface_recessed_deep: Hsla,
    pub surface_key: Hsla,
    pub surface_active: Hsla,
    pub fader_cap_fill: Hsla,
    pub primary_button_bg: Hsla,
    pub primary_button_fg: Hsla,
    pub bezel_bg: Hsla,
    pub hairline_border: Hsla,
    pub hairline_border_active: Hsla,
    pub hairline_divider: Hsla,
    pub hairline_divider_highlight: Hsla,
    pub top_highlight: Hsla,
    pub recessed_shadow: Hsla,
    pub recessed_lip: Hsla,
    pub key_drop_shadow: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub accent_red: Hsla,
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
    pub slider_fill: Hsla,
    pub slider_tick: Hsla,
    pub hist_luma_fill: Hsla,
    pub hist_luma_stroke: Hsla,
    pub hist_red: Hsla,
    pub hist_green: Hsla,
    pub hist_blue: Hsla,
    pub hist_grid: Hsla,
    pub hist_clip_idle: Hsla,
}

pub fn silver_palette() -> GeneratedPalette {
    GeneratedPalette {
        chassis_bg: hsla(0.0, 0.0, 230.0 / 255.0, 1.0),
        surface_panel: hsla(0.0, 0.0, 226.0 / 255.0, 1.0),
        surface_recessed: hsla(0.0, 0.0, 215.0 / 255.0, 1.0),
        surface_recessed_deep: hsla(0.0, 0.0, 207.0 / 255.0, 1.0),
        surface_key: hsla(0.0, 0.0, 242.0 / 255.0, 1.0),
        surface_active: hsla(0.0, 0.0, 250.0 / 255.0, 1.0),
        fader_cap_fill: hsla(0.0, 0.0, 250.0 / 255.0, 1.0),
        primary_button_bg: hsla(0.0, 0.0, 38.0 / 255.0, 1.0),
        primary_button_fg: hsla(0.0, 0.0, 245.0 / 255.0, 1.0),
        bezel_bg: hsla(0.0, 0.0, 33.0 / 255.0, 1.0),
        hairline_border: hsla(0.0, 0.0, 0.0, 0.145),
        hairline_border_active: hsla(0.0, 0.0, 0.0, 0.34),
        hairline_divider: hsla(0.0, 0.0, 0.0, 0.11),
        hairline_divider_highlight: hsla(0.0, 0.0, 1.0, 0.62),
        top_highlight: hsla(0.0, 0.0, 1.0, 0.85),
        recessed_shadow: hsla(0.0, 0.0, 0.0, 0.13),
        recessed_lip: hsla(0.0, 0.0, 1.0, 0.78),
        key_drop_shadow: hsla(0.0, 0.0, 0.0, 0.09),
        text_primary: hsla(0.0, 0.0, 28.0 / 255.0, 1.0),
        text_secondary: hsla(0.0, 0.0, 90.0 / 255.0, 1.0),
        text_tertiary: hsla(0.0, 0.0, 133.0 / 255.0, 1.0),
        accent_red: rgb(0xC83322).into(),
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
        slider_fill: hsla(0.0, 0.0, 61.0 / 255.0, 1.0),
        slider_tick: hsla(0.0, 0.0, 0.0, 0.28),
        hist_luma_fill: hsla(0.0, 0.0, 46.0 / 255.0, 0.16),
        hist_luma_stroke: hsla(0.0, 0.0, 36.0 / 255.0, 0.78),
        hist_red: hsla(4.0 / 360.0, 0.48, 0.44, 0.46),
        hist_green: hsla(142.0 / 360.0, 0.38, 0.38, 0.42),
        hist_blue: hsla(214.0 / 360.0, 0.48, 0.44, 0.48),
        hist_grid: hsla(0.0, 0.0, 0.0, 0.08),
        hist_clip_idle: hsla(0.0, 0.0, 0.0, 0.18),
    }
}

pub fn titanium_palette() -> GeneratedPalette {
    GeneratedPalette {
        chassis_bg: hsla(0.0, 0.0, 26.0 / 255.0, 1.0),
        surface_panel: hsla(0.0, 0.0, 32.0 / 255.0, 1.0),
        surface_recessed: hsla(0.0, 0.0, 17.0 / 255.0, 1.0),
        surface_recessed_deep: hsla(0.0, 0.0, 12.0 / 255.0, 1.0),
        surface_key: hsla(0.0, 0.0, 41.0 / 255.0, 1.0),
        surface_active: hsla(0.0, 0.0, 54.0 / 255.0, 1.0),
        fader_cap_fill: hsla(0.0, 0.0, 66.0 / 255.0, 1.0),
        primary_button_bg: hsla(0.0, 0.0, 234.0 / 255.0, 1.0),
        primary_button_fg: hsla(0.0, 0.0, 20.0 / 255.0, 1.0),
        bezel_bg: hsla(0.0, 0.0, 11.0 / 255.0, 1.0),
        hairline_border: hsla(0.0, 0.0, 1.0, 0.095),
        hairline_border_active: hsla(0.0, 0.0, 1.0, 0.25),
        hairline_divider: hsla(0.0, 0.0, 0.0, 0.55),
        hairline_divider_highlight: hsla(0.0, 0.0, 1.0, 0.075),
        top_highlight: hsla(0.0, 0.0, 1.0, 0.135),
        recessed_shadow: hsla(0.0, 0.0, 0.0, 0.62),
        recessed_lip: hsla(0.0, 0.0, 1.0, 0.085),
        key_drop_shadow: hsla(0.0, 0.0, 0.0, 0.42),
        text_primary: hsla(0.0, 0.0, 237.0 / 255.0, 1.0),
        text_secondary: hsla(0.0, 0.0, 154.0 / 255.0, 1.0),
        text_tertiary: hsla(0.0, 0.0, 102.0 / 255.0, 1.0),
        accent_red: rgb(0xD83A28).into(),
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
        slider_fill: hsla(0.0, 0.0, 163.0 / 255.0, 1.0),
        slider_tick: hsla(0.0, 0.0, 1.0, 0.24),
        hist_luma_fill: hsla(0.0, 0.0, 217.0 / 255.0, 0.18),
        hist_luma_stroke: hsla(0.0, 0.0, 230.0 / 255.0, 0.78),
        hist_red: hsla(4.0 / 360.0, 0.48, 0.56, 0.48),
        hist_green: hsla(142.0 / 360.0, 0.38, 0.5, 0.44),
        hist_blue: hsla(214.0 / 360.0, 0.48, 0.58, 0.5),
        hist_grid: hsla(0.0, 0.0, 1.0, 0.07),
        hist_clip_idle: hsla(0.0, 0.0, 1.0, 0.16),
    }
}

pub const INSTRUMENT_THEME_JSON: &str = r##"{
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
        "list.hover.background": "#0000000E",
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
        "scrollbar.thumb.background": "#0000002E",
        "scrollbar.thumb.hover.background": "#00000052",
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
        "scrollbar.thumb.background": "#FFFFFF29",
        "scrollbar.thumb.hover.background": "#FFFFFF47",
        "danger.background": "#D83A28",
        "danger.foreground": "#F5F5F5",
        "warning.background": "#C28228",
        "warning.foreground": "#141414",
        "success.background": "#3B8C66",
        "success.foreground": "#141414",
        "info.background": "#EAEAEA",
        "info.foreground": "#141414",
        "overlay": "#00000069",
        "window.border": "#FFFFFF18"
      }
    }
  ]
}"##;
