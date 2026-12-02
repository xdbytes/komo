#!/usr/bin/env python3
"""
Spektrum 跨平台工业机械仪器风设计令牌生成器与防漂移校验脚本。

唯一数据源：docs/design/tokens.json（W3C DTCG 格式）

默认行为（不传 --emit-* 时）：
  1. 生成 crates/spektrum-desktop/src/theme_tokens.rs
  2. 生成 web/src/styles/tokens.css

可选跨仓单向输出：
  --emit-css <PATH>     输出标准 CSS 令牌文件（供独立官网 spektrum-site 等 Web 仓消费）
  --emit-swift <PATH>   输出 Swift 6 令牌文件（供 spektrum-mobile iOS 端消费）
  --emit-kotlin <PATH>  输出 Kotlin / Compose 令牌文件（预留 Android 端）
  --emit-arkts <PATH>   输出 ArkTS / ArkUI 令牌文件（预留鸿蒙 HarmonyOS 端）

校验模式：
  --check               不写入文件，仅校验目标文件是否与 tokens.json 生成结果逐字节一致。
"""

from __future__ import annotations

import argparse
import colorsys
import difflib
import json
import re
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
TOKENS_PATH = REPO_ROOT / "docs" / "design" / "tokens.json"
DEFAULT_RUST_OUT = REPO_ROOT / "crates" / "spektrum-desktop" / "src" / "theme_tokens.rs"
DEFAULT_WEB_CSS_OUT = REPO_ROOT / "web" / "src" / "styles" / "tokens.css"

HEX_RE = re.compile(r"^#([0-9a-fA-F]{6})([0-9a-fA-F]{2})?$")
RGBA_RE = re.compile(
    r"^rgba\(\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*\)$"
)
HSLA_RE = re.compile(
    r"^hsla\(\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)%\s*,\s*(\d+(?:\.\d+)?)%\s*,\s*(\d+(?:\.\d+)?)\s*\)$"
)
DIM_RE = re.compile(r"^(\d+(?:\.\d+)?)(px|rem)$")


class ParsedColor:
    """统一颜色中间表示，保留原始语义并支持无损输出到 Rust / CSS / Swift / Kotlin / ArkTS。"""

    def __init__(
        self,
        raw: str,
        r: float,
        g: float,
        b: float,
        a: float,
        hsla_source: tuple[float, float, float, float] | None = None,
    ) -> None:
        self.raw = raw
        self.r = r  # 0..1
        self.g = g  # 0..1
        self.b = b  # 0..1
        self.a = a  # 0..1
        self.hsla_source = hsla_source  # (h_deg, s_pct, l_pct, a)

    @property
    def is_neutral(self) -> bool:
        return abs(self.r - self.g) < 1e-6 and abs(self.g - self.b) < 1e-6

    def to_hex_rgba(self) -> str:
        ri = round(self.r * 255)
        gi = round(self.g * 255)
        bi = round(self.b * 255)
        ai = round(self.a * 255)
        if ai == 255:
            return f"#{ri:02X}{gi:02X}{bi:02X}"
        return f"#{ri:02X}{gi:02X}{bi:02X}{ai:02X}"

    def to_argb_hex(self) -> str:
        ri = round(self.r * 255)
        gi = round(self.g * 255)
        bi = round(self.b * 255)
        ai = round(self.a * 255)
        return f"0x{ai:02X}{ri:02X}{gi:02X}{bi:02X}"

    def to_css(self) -> str:
        if self.hsla_source is not None:
            h, s, l, a = self.hsla_source
            h_str = _fmt_num(h)
            s_str = _fmt_num(s)
            l_str = _fmt_num(l)
            if abs(a - 1.0) < 1e-6:
                return f"hsl({h_str} {s_str}% {l_str}%)"
            return f"hsla({h_str}, {s_str}%, {l_str}%, {_fmt_num(a)})"
        return self.raw

    def to_rust_expr(self) -> str:
        """生成 GPUI Hsla 构造表达式；中性灰严格保证 s == 0.0。"""
        if self.hsla_source is not None:
            h, s, l, a = self.hsla_source
            return (
                f"hsla({_fmt_f32(h)} / 360.0, {_fmt_f32(s / 100.0)}, "
                f"{_fmt_f32(l / 100.0)}, {_fmt_f32(a)})"
            )
        if self.is_neutral:
            # 用精确通道值保证零饱和度（s == 0.0）
            ri = round(self.r * 255)
            if ri == 0:
                l_expr = "0.0"
            elif ri == 255:
                l_expr = "1.0"
            else:
                l_expr = f"{ri}.0 / 255.0"
            return f"hsla(0.0, 0.0, {l_expr}, {_fmt_f32(self.a)})"
        ri = round(self.r * 255)
        gi = round(self.g * 255)
        bi = round(self.b * 255)
        if abs(self.a - 1.0) < 1e-6:
            return f"rgb(0x{ri:02X}{gi:02X}{bi:02X}).into()"
        h, l, s = colorsys.rgb_to_hls(self.r, self.g, self.b)
        return f"hsla({_fmt_f32(h)}, {_fmt_f32(s)}, {_fmt_f32(l)}, {_fmt_f32(self.a)})"

    def to_swift_rgba(self) -> str:
        if self.is_neutral:
            ri = round(self.r * 255)
            w = "0.0" if ri == 0 else ("1.0" if ri == 255 else f"{ri}.0 / 255.0")
            return f"RGBAToken(white: {w}, alpha: {_fmt_f32(self.a)})"
        return (
            f"RGBAToken(r: {_fmt_f32(self.r, 4)}, g: {_fmt_f32(self.g, 4)}, "
            f"b: {_fmt_f32(self.b, 4)}, a: {_fmt_f32(self.a)})"
        )


def _fmt_num(v: float) -> str:
    if abs(v - round(v)) < 1e-6:
        return str(int(round(v)))
    return f"{v:.4f}".rstrip("0").rstrip(".")


def _fmt_f32(v: float, decimals: int = 4) -> str:
    s = f"{v:.{decimals}f}".rstrip("0")
    if s.endswith("."):
        s += "0"
    return s


def parse_color(raw: str) -> ParsedColor:
    raw = raw.strip()
    m = HEX_RE.match(raw)
    if m:
        hex6 = m.group(1)
        hex2 = m.group(2)
        r = int(hex6[0:2], 16) / 255.0
        g = int(hex6[2:4], 16) / 255.0
        b = int(hex6[4:6], 16) / 255.0
        a = int(hex2, 16) / 255.0 if hex2 else 1.0
        return ParsedColor(raw, r, g, b, a)

    m = RGBA_RE.match(raw)
    if m:
        r = float(m.group(1)) / 255.0
        g = float(m.group(2)) / 255.0
        b = float(m.group(3)) / 255.0
        a = float(m.group(4))
        return ParsedColor(raw, r, g, b, a)

    m = HSLA_RE.match(raw)
    if m:
        h_deg = float(m.group(1))
        s_pct = float(m.group(2))
        l_pct = float(m.group(3))
        a = float(m.group(4))
        r, g, b = colorsys.hls_to_rgb(h_deg / 360.0, l_pct / 100.0, s_pct / 100.0)
        return ParsedColor(raw, r, g, b, a, hsla_source=(h_deg, s_pct, l_pct, a))

    raise ValueError(f"不支持的颜色格式：{raw!r}")


def parse_dim(raw: str) -> tuple[float, str]:
    m = DIM_RE.match(raw.strip())
    if not m:
        raise ValueError(f"不支持的尺寸格式：{raw!r}")
    return float(m.group(1)), m.group(2)


def tok(group: dict[str, Any], key: str) -> Any:
    return group[key]["$value"]


def load_tokens(path: Path = TOKENS_PATH) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as f:
        return json.load(f)


def _camel_to_snake(name: str) -> str:
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name).lower()


def _camel_to_kebab(name: str) -> str:
    return re.sub(r"([a-z0-9])([A-Z])", r"\1-\2", name).lower()


# ── Rust（桌面端 crates/spektrum-desktop/src/theme_tokens.rs）──────────────────

DESKTOP_PALETTE_KEYS = [
    "chassisBg",
    "surfacePanel",
    "surfaceRecessed",
    "surfaceRecessedDeep",
    "surfaceKey",
    "surfaceActive",
    "faderCapFill",
    "primaryButtonBg",
    "primaryButtonFg",
    "bezelBg",
    "hairlineBorder",
    "hairlineBorderActive",
    "hairlineDivider",
    "hairlineDividerHighlight",
    "topHighlight",
    "recessedShadow",
    "recessedLip",
    "keyDropShadow",
    "textPrimary",
    "textSecondary",
    "textTertiary",
    "accentRed",
    "noticeBg",
    "noticeFg",
    "noticeBorder",
    "filterCyan",
    "filterMagenta",
    "filterYellow",
    "lensYellow",
    "lensOrange",
    "lensRed",
    "lensGreen",
    "sliderFill",
    "sliderTick",
    "histLumaFill",
    "histLumaStroke",
    "histRed",
    "histGreen",
    "histBlue",
    "histGrid",
    "histClipIdle",
]


def build_gpui_theme_json(tokens: dict[str, Any]) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    radius = tokens["radius"]
    r_control = int(round(parse_dim(tok(radius, "control"))[0]))
    r_card = int(round(parse_dim(tok(radius, "card"))[0]))
    r_pane = int(round(parse_dim(tok(radius, "pane"))[0]))

    def hex_of(pal: dict[str, Any], k: str) -> str:
        return parse_color(tok(pal, k)).to_hex_rgba()

    def make_theme(name: str, mode: str, is_default: bool, pal: dict[str, Any], dark: bool) -> dict[str, Any]:
        return {
            "is_default": is_default,
            "name": name,
            "mode": mode,
            "radius": r_control,
            "radius.lg": r_card,
            "window.radius": r_pane,
            "shadow": False,
            "colors": {
                "background": hex_of(pal, "chassisBg"),
                "foreground": hex_of(pal, "textPrimary"),
                "border": hex_of(pal, "hairlineBorder"),
                "input.border": hex_of(pal, "hairlineBorder"),
                "ring": hex_of(pal, "hairlineBorderActive"),
                "muted.background": hex_of(pal, "surfaceRecessed"),
                "muted.foreground": hex_of(pal, "textSecondary"),
                "accent.background": hex_of(pal, "surfaceKey" if dark else "surfaceRecessed"),
                "accent.foreground": hex_of(pal, "textPrimary"),
                "primary.background": hex_of(pal, "primaryButtonBg"),
                "primary.hover.background": hex_of(pal, "primaryButtonHoverBg"),
                "primary.active.background": hex_of(pal, "primaryButtonActiveBg"),
                "primary.foreground": hex_of(pal, "primaryButtonFg"),
                "secondary.background": hex_of(pal, "surfaceKey"),
                "secondary.hover.background": hex_of(pal, "surfaceActive"),
                "secondary.active.background": hex_of(pal, "surfaceRecessed"),
                "secondary.foreground": hex_of(pal, "textPrimary"),
                "popover.background": hex_of(pal, "surfacePanel" if dark else "chassisBg"),
                "popover.foreground": hex_of(pal, "textPrimary"),
                "group_box.background": hex_of(pal, "surfaceKey"),
                "group_box.foreground": hex_of(pal, "textPrimary"),
                "list.background": "#00000000",
                "list.hover.background": hex_of(pal, "hoverOverlay"),
                "list.active.background": hex_of(pal, "surfaceActive"),
                "list.active.border": hex_of(pal, "hairlineBorderActive"),
                "list.even.background": hex_of(pal, "listEvenOverlay"),
                "list.head.background": hex_of(pal, "surfaceRecessed"),
                "slider.bar.background": hex_of(pal, "sliderFill"),
                "slider.thumb.background": hex_of(pal, "faderCapFill"),
                "progress_bar.background": hex_of(pal, "primaryButtonBg"),
                "tab_bar.background": hex_of(pal, "surfaceRecessed"),
                "tab_bar.segmented.background": hex_of(pal, "surfaceRecessed"),
                "tab.background": "#00000000",
                "tab.active.background": hex_of(pal, "surfaceActive"),
                "tab.active.foreground": hex_of(pal, "textPrimary"),
                "tab.foreground": hex_of(pal, "textSecondary"),
                "title_bar.background": hex_of(pal, "chassisBg"),
                "title_bar.border": "#00000000",
                "scrollbar.background": "#00000000",
                "scrollbar.thumb.background": hex_of(pal, "scrollbarThumb"),
                "scrollbar.thumb.hover.background": hex_of(pal, "scrollbarThumbHover"),
                "danger.background": hex_of(pal, "dangerBg"),
                "danger.foreground": hex_of(pal, "dangerFg"),
                "warning.background": hex_of(pal, "warningBg"),
                "warning.foreground": hex_of(pal, "warningFg"),
                "success.background": hex_of(pal, "successBg"),
                "success.foreground": hex_of(pal, "successFg"),
                "info.background": hex_of(pal, "primaryButtonBg"),
                "info.foreground": hex_of(pal, "primaryButtonFg"),
                "overlay": hex_of(pal, "modalScrim"),
                "window.border": hex_of(pal, "hairlineBorder"),
            },
        }

    doc = {
        "name": "Spektrum Instrument",
        "author": "Spektrum",
        "themes": [
            make_theme("Spektrum Instrument Silver", "light", True, silver, False),
            make_theme("Spektrum Instrument Titanium", "dark", False, titanium, True),
        ],
    }
    return json.dumps(doc, indent=2, ensure_ascii=False)


def render_rust(tokens: dict[str, Any]) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    hud = tokens["color"]["hud"]
    mat = tokens["color"]["stageMat"]
    radius = tokens["radius"]
    desk = tokens["density"]["desktop"]

    theme_json = build_gpui_theme_json(tokens)

    def dim_val(group: dict[str, Any], k: str) -> str:
        val, _ = parse_dim(tok(group, k))
        return _fmt_f32(val)

    def palette_fn(fn_name: str, pal: dict[str, Any]) -> str:
        lines = [f"pub fn {fn_name}() -> GeneratedPalette {{", "    GeneratedPalette {"]
        for k in DESKTOP_PALETTE_KEYS:
            field = _camel_to_snake(k)
            expr = parse_color(tok(pal, k)).to_rust_expr()
            lines.append(f"        {field}: {expr},")
        lines.append("    }")
        lines.append("}")
        return "\n".join(lines)

    struct_fields = "\n".join(
        f"    pub {_camel_to_snake(k)}: Hsla," for k in DESKTOP_PALETTE_KEYS
    )

    lines = [
        "//! 由 `scripts/gen-design-tokens.py` 从 `docs/design/tokens.json` 自动生成。",
        "//! 严禁手改本文件！如需调整色板、圆角或空间尺，请修改 `docs/design/tokens.json` 后运行：",
        "//! `python3 scripts/gen-design-tokens.py`",
        "",
        "use gpui_kit::{Hsla, hsla, rgb};",
        "",
        'pub const LIGHT_THEME_NAME: &str = "Spektrum Instrument Silver";',
        'pub const DARK_THEME_NAME: &str = "Spektrum Instrument Titanium";',
        "",
        f"pub const TITLEBAR_HEIGHT_REMS: f32 = {dim_val(desk, 'titlebarHeight')};",
        f"pub const PANE_HEADER_HEIGHT_REMS: f32 = {dim_val(desk, 'paneHeaderHeight')};",
        f"pub const FILM_PANEL_WIDTH_REMS: f32 = {dim_val(desk, 'filmPaneWidth')};",
        f"pub const INSPECTOR_WIDTH_REMS: f32 = {dim_val(desk, 'inspectorWidth')};",
        f"pub const FILMSTRIP_HEIGHT_REMS: f32 = {dim_val(desk, 'filmstripHeight')};",
        f"pub const SHELL_GAP_REMS: f32 = {dim_val(desk, 'shellGap')};",
        "",
        f"pub const RADIUS_PANE: f32 = {dim_val(radius, 'pane')};",
        f"pub const RADIUS_PANE_INNER: f32 = {dim_val(radius, 'paneInner')};",
        f"pub const RADIUS_CANVAS: f32 = {dim_val(radius, 'canvas')};",
        f"pub const RADIUS_CARD: f32 = {dim_val(radius, 'card')};",
        f"pub const RADIUS_CONTROL: f32 = {dim_val(radius, 'control')};",
        f"pub const RADIUS_SEGMENT: f32 = {dim_val(radius, 'segment')};",
        f"pub const RADIUS_BADGE: f32 = {dim_val(radius, 'badge')};",
        "",
        "pub fn hud_overlay_fill() -> Hsla {",
        f"    {parse_color(tok(hud, 'overlayFill')).to_rust_expr()}",
        "}",
        "",
        "pub fn hud_overlay_text() -> Hsla {",
        f"    {parse_color(tok(hud, 'textPrimary')).to_rust_expr()}",
        "}",
        "",
        "pub fn stage_mat_dark_charcoal() -> Hsla {",
        f"    {parse_color(tok(mat, 'darkCharcoal')).to_rust_expr()}",
        "}",
        "",
        "pub fn stage_mat_neutral_gray() -> Hsla {",
        f"    {parse_color(tok(mat, 'neutralGray')).to_rust_expr()}",
        "}",
        "",
        "pub fn stage_mat_deep_black() -> Hsla {",
        f"    {parse_color(tok(mat, 'deepBlack')).to_rust_expr()}",
        "}",
        "",
        "pub fn stage_mat_follow_silver() -> Hsla {",
        f"    {parse_color(tok(mat, 'followThemeSilver')).to_rust_expr()}",
        "}",
        "",
        "pub fn stage_mat_follow_titanium() -> Hsla {",
        f"    {parse_color(tok(mat, 'followThemeTitanium')).to_rust_expr()}",
        "}",
        "",
        "#[derive(Clone, Copy, Debug)]",
        "pub struct GeneratedPalette {",
        struct_fields,
        "}",
        "",
        palette_fn("silver_palette", silver),
        "",
        palette_fn("titanium_palette", titanium),
        "",
        'pub const INSTRUMENT_THEME_JSON: &str = r##"' + theme_json + '"##;',
        "",
    ]
    return "\n".join(lines)


# ── CSS（Web 暗房 & 跨仓 --emit-css）──────────────────────────────────────────

def _render_css_theme_vars(pal: dict[str, Any], is_dark: bool) -> list[str]:
    c = lambda k: parse_color(tok(pal, k)).to_css()  # noqa: E731
    popover = "var(--surface-panel)" if is_dark else "var(--chassis-bg)"
    return [
        f"  color-scheme: {'dark' if is_dark else 'light'};",
        "",
        "  /* 核心机身与机加工表面（Saturation = 0，纯中性） */",
        f"  --chassis-bg: {c('chassisBg')};",
        f"  --surface-panel: {c('surfacePanel')};",
        f"  --surface-elevated: {c('surfaceElevated')};",
        f"  --surface-recessed: {c('surfaceRecessed')};",
        f"  --surface-recessed-deep: {c('surfaceRecessedDeep')};",
        f"  --surface-key: {c('surfaceKey')};",
        f"  --surface-active: {c('surfaceActive')};",
        f"  --fader-cap-fill: {c('faderCapFill')};",
        f"  --bezel-bg: {c('bezelBg')};",
        "",
        "  /* 每屏唯一高对比实心主按钮（银机黑键 / 黑机银键） */",
        f"  --primary-bg: {c('primaryButtonBg')};",
        f"  --primary-hover-bg: {c('primaryButtonHoverBg')};",
        f"  --primary-active-bg: {c('primaryButtonActiveBg')};",
        f"  --primary-fg: {c('primaryButtonFg')};",
        f"  --primary-top-highlight: {c('primaryButtonTopHighlight')};",
        f"  --primary-border: {c('primaryButtonBorder')};",
        "",
        "  /* 极细轮廓、CNC 刻槽与微影 */",
        f"  --hairline-border: {c('hairlineBorder')};",
        f"  --hairline-border-active: {c('hairlineBorderActive')};",
        f"  --hairline-divider: {c('hairlineDivider')};",
        f"  --hairline-divider-highlight: {c('hairlineDividerHighlight')};",
        f"  --top-highlight: {c('topHighlight')};",
        f"  --recessed-shadow: {c('recessedShadow')};",
        f"  --recessed-lip: {c('recessedLip')};",
        f"  --recessed-inner-outline: {c('recessedInnerOutline')};",
        f"  --key-drop-shadow: {c('keyDropShadow')};",
        "",
        "  /* 排版与唯一正红信号色 */",
        f"  --fg: {c('textPrimary')};",
        f"  --muted-fg: {c('textSecondary')};",
        f"  --tertiary-fg: {c('textTertiary')};",
        f"  --accent-red: {c('accentRed')};",
        "",
        "  /* 兼容语义别名 */",
        "  --border: var(--hairline-border);",
        "  --hairline: var(--hairline-border);",
        "  --hairline-strong: var(--hairline-border-active);",
        "  --divider-shadow: var(--hairline-divider);",
        "  --divider-highlight: var(--hairline-divider-highlight);",
        "  --surface-card: var(--surface-key);",
        "  --input-border: var(--hairline-border);",
        "  --ring: var(--hairline-border-active);",
        f"  --hover-bg: {c('hoverOverlay')};",
        "  --active-bg: var(--surface-active);",
        "  --secondary-bg: var(--surface-key);",
        "  --secondary-hover-bg: var(--surface-active);",
        f"  --popover-bg: {popover};",
        "  --pane-divider: var(--hairline-divider);",
        "  --control-bg: var(--surface-recessed);",
        "  --kbd-bg: var(--surface-key);",
        "  --kbd-border: var(--hairline-border);",
        "  --modified-dot: var(--accent-red);",
        "  --studio-backdrop: var(--chassis-bg);",
        "",
        "  /* 克制提示与破坏性确认 */",
        f"  --notice-bg: {c('noticeBg')};",
        f"  --notice-fg: {c('noticeFg')};",
        f"  --notice-border: {c('noticeBorder')};",
        f"  --danger-bg: {c('dangerBg')};",
        f"  --danger-fg: {c('dangerFg')};",
        f"  --danger-border: {c('dangerBorder')};",
        "",
        "  /* 恒定深炭角标 */",
        "  --cine-badge-bg: var(--hud-overlay-fill);",
        "  --cine-badge-fg: var(--hud-overlay-text);",
        "  --photo-badge-fg: var(--hud-overlay-text);",
        "",
        "  /* 5.5 px 低饱和光学滤片圆点（CMY 与黑白 WRATTEN 2） */",
        f"  --filter-cyan: {c('filterCyan')};",
        f"  --filter-magenta: {c('filterMagenta')};",
        f"  --filter-yellow: {c('filterYellow')};",
        f"  --lens-yellow: {c('lensYellow')};",
        f"  --lens-orange: {c('lensOrange')};",
        f"  --lens-red: {c('lensRed')};",
        f"  --lens-green: {c('lensGreen')};",
        "",
        "  /* 精密机械推子滑块（纯中性 CNC 深凹槽 + 单色偏移段） */",
        "  --slider-track: var(--surface-recessed-deep);",
        f"  --slider-fill: {c('sliderFill')};",
        f"  --slider-tick: {c('sliderTick')};",
        "  --slider-thumb: var(--fader-cap-fill);",
        "  --slider-thumb-border: var(--hairline-border-active);",
        f"  --slider-cap-neutral-line: {c('sliderCapNeutralLine')};",
        "",
        "  /* 直方图示波窗（中性亮度主导包络 + 极克制低饱和 RGB 细线 + 正红溢出点） */",
        f"  --hist-luma-fill: {c('histLumaFill')};",
        f"  --hist-luma-stroke: {c('histLumaStroke')};",
        f"  --hist-red: {c('histRed')};",
        f"  --hist-green: {c('histGreen')};",
        f"  --hist-blue: {c('histBlue')};",
        f"  --hist-grid: {c('histGrid')};",
        f"  --hist-clip-idle: {c('histClipIdle')};",
        "  --hist-clip-shadow: var(--accent-red);",
        "  --hist-clip-highlight: var(--accent-red);",
        "",
        f"  --scrollbar-thumb: {c('scrollbarThumb')};",
        f"  --scrollbar-thumb-hover: {c('scrollbarThumbHover')};",
    ]


def render_css(tokens: dict[str, Any], include_web_primitives: bool = True) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    hud = tokens["color"]["hud"]
    mat = tokens["color"]["stageMat"]
    radius = tokens["radius"]
    desk = tokens["density"]["desktop"]
    mkt = tokens["density"]["marketing"]
    fonts = tokens["typography"]["fontFamily"]

    lines = [
        "/*",
        " * 由 scripts/gen-design-tokens.py 从 docs/design/tokens.json 自动生成。",
        " * 严禁手改本文件！如需修改令牌，请更新 spektrum/docs/design/tokens.json 并重新生成。",
        " *",
        " * Spektrum 跨平台工业机械仪器风设计令牌（Industrial Mechanical Instrument · Silver / Titanium）",
        " */",
        "",
        ":root {",
        "  /* 桌面 / Web 暗房空间尺（density.desktop） */",
        f"  --titlebar-h: {tok(desk, 'titlebarHeight')};",
        f"  --pane-header-h: {tok(desk, 'paneHeaderHeight')};",
        f"  --film-pane-w: {tok(desk, 'filmPaneWidth')};",
        f"  --inspector-w: {tok(desk, 'inspectorWidth')};",
        f"  --filmstrip-h: {tok(desk, 'filmstripHeight')};",
        f"  --shell-gap: {tok(desk, 'shellGap')};",
        "",
        "  /* 官网工业画册空间尺（density.marketing） */",
        f"  --site-max-w: {tok(mkt, 'containerMaxWidth')};",
        f"  --site-header-h: {tok(mkt, 'headerHeight')};",
        f"  --site-section-gap: {tok(mkt, 'sectionGap')};",
        f"  --site-control-h: {tok(mkt, 'controlHeight')};",
        f"  --site-cta-h: {tok(mkt, 'primaryCtaHeight')};",
        "",
        "  /* 精密小圆角体系 */",
        f"  --radius-pane: {tok(radius, 'pane')};",
        f"  --radius-pane-inner: {tok(radius, 'paneInner')};",
        f"  --radius-canvas: {tok(radius, 'canvas')};",
        f"  --radius-dialog: {tok(radius, 'dialog')};",
        f"  --radius-card: {tok(radius, 'card')};",
        f"  --radius-control: {tok(radius, 'control')};",
        f"  --radius-segment: {tok(radius, 'segment')};",
        f"  --radius-badge: {tok(radius, 'badge')};",
        f"  --radius-fader-cap: {tok(radius, 'faderCap')};",
        "",
        "  /* 恒定深炭 HUD 铭牌（叠于照片观片舱内，不受浅/深机身影响） */",
        f"  --hud-overlay-fill: {parse_color(tok(hud, 'overlayFill')).to_css()};",
        f"  --hud-overlay-active-fill: {parse_color(tok(hud, 'overlayActiveFill')).to_css()};",
        f"  --hud-overlay-text: {parse_color(tok(hud, 'textPrimary')).to_css()};",
        f"  --hud-overlay-text-muted: {parse_color(tok(hud, 'textSecondary')).to_css()};",
        "",
        "  /* 照片画布衬底（100% 不透明零饱和中性灰，绝不发白反光） */",
        f"  --stage-mat-dark-charcoal: {parse_color(tok(mat, 'darkCharcoal')).to_css()};",
        f"  --stage-mat-neutral-gray: {parse_color(tok(mat, 'neutralGray')).to_css()};",
        f"  --stage-mat-deep-black: {parse_color(tok(mat, 'deepBlack')).to_css()};",
        f"  --stage-mat-follow-theme: {parse_color(tok(mat, 'followThemeSilver')).to_css()};",
        "  --stage-surface: var(--stage-mat-dark-charcoal);",
        "",
        "  /* 字体栈（零外部 CDN，PRV-01） */",
        f"  --font-sans: {tok(fonts, 'sans')};",
        f"  --font-mono: {tok(fonts, 'mono')};",
        "}",
        "",
        "/* ── 银白浅色（Silver，默认） ──────────────────────────────────────────────── */",
        ":root,",
        ":root[data-theme='light'] {",
        *_render_css_theme_vars(silver, is_dark=False),
        "}",
        "",
        "/* ── 暗钛深色（Titanium） ─────────────────────────────────────────────────── */",
        ":root[data-theme='dark'] {",
        f"  --stage-mat-follow-theme: {parse_color(tok(mat, 'followThemeTitanium')).to_css()};",
        *_render_css_theme_vars(titanium, is_dark=True),
        "}",
    ]

    if include_web_primitives:
        lines.extend(
            [
                "",
                "/* ── 观片舱中性衬底映射（100% 不透明零饱和度） ───────────────────────────── */",
                ":root[data-stage-mat='dark-charcoal'],",
                ":root[data-stage-mat='follow-theme'] {",
                "  --stage-surface: var(--stage-mat-dark-charcoal);",
                "}",
                ":root[data-stage-mat='neutral-gray'] {",
                "  --stage-surface: var(--stage-mat-neutral-gray);",
                "}",
                ":root[data-stage-mat='deep-black'] {",
                "  --stage-surface: var(--stage-mat-deep-black);",
                "}",
                "",
                "/* ── 工业机械仪器语义表面类（保留 .glass-* 兼容映射） ──────────────────────── */",
                ".studio-backdrop,",
                ".instrument-chassis,",
                ".glass-shell {",
                "  background: var(--chassis-bg);",
                "}",
                "",
                ".instrument-panel,",
                ".glass-pane {",
                "  background: var(--surface-panel);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-pane);",
                "  box-shadow: inset 0 1px 0 var(--top-highlight);",
                "}",
                "",
                ".instrument-header,",
                ".glass-header {",
                "  background: var(--surface-panel);",
                "  box-shadow: inset 0 1px 0 var(--top-highlight);",
                "}",
                "",
                ".instrument-section,",
                ".glass-section,",
                ".instrument-card,",
                ".glass-card {",
                "  background: var(--surface-key);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-card);",
                "  box-shadow:",
                "    inset 0 1px 0 var(--top-highlight),",
                "    0 1.5px 2.5px var(--key-drop-shadow);",
                "}",
                "",
                ".instrument-recessed,",
                ".glass-pill-track {",
                "  background: var(--surface-recessed);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-control);",
                "  box-shadow:",
                "    inset 0 1.5px 2px var(--recessed-shadow),",
                "    0 1px 0 var(--recessed-lip);",
                "}",
                "",
                ".instrument-recessed-deep {",
                "  background: var(--surface-recessed-deep);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-control);",
                "  box-shadow:",
                "    inset 0 1.5px 2.5px var(--recessed-shadow),",
                "    0 1px 0 var(--recessed-lip);",
                "}",
                "",
                ".instrument-keycap {",
                "  background: var(--surface-key);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-control);",
                "  box-shadow:",
                "    inset 0 1px 0 var(--top-highlight),",
                "    0 1.5px 2.5px var(--key-drop-shadow);",
                "  transition: background-color 80ms ease, border-color 80ms ease, transform 60ms ease, box-shadow 80ms ease;",
                "}",
                "",
                ".instrument-keycap:hover:not(:disabled) {",
                "  border-color: var(--hairline-border-active);",
                "  background: var(--surface-active);",
                "}",
                "",
                ".instrument-keycap:active:not(:disabled) {",
                "  transform: translateY(0.5px);",
                "  box-shadow: inset 0 1.5px 2px var(--recessed-shadow);",
                "}",
                "",
                ".instrument-keycap-active,",
                ".glass-pill-active {",
                "  background: var(--surface-active);",
                "  border: 1px solid var(--hairline-border-active);",
                "  border-radius: var(--radius-segment);",
                "  box-shadow:",
                "    inset 0 1px 0 var(--top-highlight),",
                "    0 1.5px 2.5px var(--key-drop-shadow);",
                "}",
                "",
                ".instrument-badge,",
                ".glass-badge {",
                "  background: var(--surface-recessed);",
                "  border: 1px solid var(--hairline-border);",
                "  border-radius: var(--radius-badge);",
                "  box-shadow: inset 0 1px 0 var(--recessed-shadow);",
                "}",
                "",
                ".instrument-popover,",
                ".glass-popover {",
                "  background: var(--surface-panel);",
                "  border: 1px solid var(--hairline-border-active);",
                "  border-radius: var(--radius-dialog);",
                "  box-shadow:",
                "    inset 0 1px 0 var(--top-highlight),",
                "    0 6px 18px rgba(0, 0, 0, 0.22);",
                "}",
                "",
                "/* ── CNC 刻槽双线分隔（暗刻缝 + 亮底唇） ─────────────────────────────────── */",
                ".cnc-divider {",
                "  width: 100%;",
                "  height: 2px;",
                "  flex-shrink: 0;",
                "  background: linear-gradient(",
                "    180deg,",
                "    var(--hairline-divider) 0,",
                "    var(--hairline-divider) 1px,",
                "    var(--hairline-divider-highlight) 1px,",
                "    var(--hairline-divider-highlight) 2px",
                "  );",
                "}",
                "",
                ".cnc-divider-v {",
                "  width: 2px;",
                "  flex-shrink: 0;",
                "  background: linear-gradient(",
                "    90deg,",
                "    var(--hairline-divider) 0,",
                "    var(--hairline-divider) 1px,",
                "    var(--hairline-divider-highlight) 1px,",
                "    var(--hairline-divider-highlight) 2px",
                "  );",
                "}",
            ]
        )

    return "\n".join(lines) + "\n"


# ── Swift（iOS 端 StudioThemeTokens.swift）────────────────────────────────────

SWIFT_COLOR_KEYS = [
    "chassisBg",
    "surfacePanel",
    "surfaceElevated",
    "surfaceRecessed",
    "surfaceRecessedDeep",
    "surfaceKey",
    "surfaceActive",
    "faderCapFill",
    "primaryButtonBg",
    "primaryButtonFg",
    "primaryButtonTopHighlight",
    "primaryButtonBorder",
    "shutterCoreBg",
    "shutterCoreHighlight",
    "shutterKnurlStroke",
    "shutterRingBottomBorder",
    "bezelBg",
    "hairlineBorder",
    "hairlineBorderActive",
    "hairlineDivider",
    "hairlineDividerHighlight",
    "topHighlight",
    "recessedShadow",
    "recessedLip",
    "recessedInnerOutline",
    "keyDropShadow",
    "panelTopShadow",
    "hoverOverlay",
    "mobileModalScrim",
    "textPrimary",
    "textSecondary",
    "textTertiary",
    "accentRed",
    "histGrid",
    "histSubGrid",
    "histLumaFill",
    "histLumaStroke",
    "histClipIdle",
    "histRedFill",
    "histRed",
    "histGreenFill",
    "histGreen",
    "histBlueFill",
    "histBlue",
    "sliderFill",
    "sliderTick",
    "sliderCapNeutralLine",
    "filmStripeColorNeg",
    "filmStripeSlide",
    "filmStripeBW",
    "filterCyan",
    "filterRed",
    "filterMagenta",
    "filterGreen",
    "filterYellow",
    "filterBlue",
]


def render_swift(tokens: dict[str, Any]) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    hud = tokens["color"]["hud"]
    mat = tokens["color"]["stageMat"]
    radius = tokens["radius"]

    def dim_val(k: str) -> str:
        val, _ = parse_dim(tok(radius, k))
        return _fmt_f32(val)

    def palette_enum(name: str, pal: dict[str, Any]) -> list[str]:
        out = [f"    public enum {name}: Sendable {{"]
        for k in SWIFT_COLOR_KEYS:
            expr = parse_color(tok(pal, k)).to_swift_rgba()
            out.append(f"        public static let {k} = {expr}")
        out.append("    }")
        return out

    lines = [
        "// 由 ../spektrum/scripts/gen-design-tokens.py 从 docs/design/tokens.json 单向自动生成。",
        "// 严禁手改本文件！如需调整跨端视觉数值，请修改开源仓 docs/design/tokens.json 后重新同步。",
        "",
        "import CoreGraphics",
        "import SwiftUI",
        "import UIKit",
        "",
        "public enum StudioThemeTokens: Sendable {",
        "    public struct RGBAToken: Sendable, Hashable {",
        "        public let r: CGFloat",
        "        public let g: CGFloat",
        "        public let b: CGFloat",
        "        public let a: CGFloat",
        "",
        "        public init(r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat = 1.0) {",
        "            self.r = r",
        "            self.g = g",
        "            self.b = b",
        "            self.a = a",
        "        }",
        "",
        "        public init(white: CGFloat, alpha: CGFloat = 1.0) {",
        "            self.r = white",
        "            self.g = white",
        "            self.b = white",
        "            self.a = alpha",
        "        }",
        "",
        "        public var uiColor: UIColor {",
        "            if r == g && g == b {",
        "                return UIColor(white: r, alpha: a)",
        "            }",
        "            return UIColor(red: r, green: g, blue: b, alpha: a)",
        "        }",
        "",
        "        public var color: Color {",
        "            Color(uiColor: uiColor)",
        "        }",
        "    }",
        "",
        "    public static func adaptive(_ light: RGBAToken, _ dark: RGBAToken) -> Color {",
        "        Color(uiColor: UIColor { traits in",
        "            traits.userInterfaceStyle == .dark ? dark.uiColor : light.uiColor",
        "        })",
        "    }",
        "",
        *palette_enum("Silver", silver),
        "",
        *palette_enum("Titanium", titanium),
        "",
        "    public enum HUD: Sendable {",
        f"        public static let overlayFill = {parse_color(tok(hud, 'overlayFill')).to_swift_rgba()}",
        f"        public static let overlayActiveFill = {parse_color(tok(hud, 'overlayActiveFill')).to_swift_rgba()}",
        f"        public static let textPrimary = {parse_color(tok(hud, 'textPrimary')).to_swift_rgba()}",
        f"        public static let textSecondary = {parse_color(tok(hud, 'textSecondary')).to_swift_rgba()}",
        f"        public static let selectedChipBg = {parse_color(tok(hud, 'selectedChipBg')).to_swift_rgba()}",
        f"        public static let selectedChipFg = {parse_color(tok(hud, 'selectedChipFg')).to_swift_rgba()}",
        "    }",
        "",
        "    public enum StageMat: Sendable {",
        f"        public static let darkroomGray: Float = {_fmt_f32(float(tok(mat, 'mobileDarkroomGray')))}",
        f"        public static let viewfinderGray: Float = {_fmt_f32(float(tok(mat, 'mobileViewfinderGray')))}",
        "    }",
        "",
        "    public enum Radius: Sendable {",
        f"        public static let bezel: CGFloat = {dim_val('pane')}",
        f"        public static let canvas: CGFloat = {dim_val('canvas')}",
        f"        public static let module: CGFloat = {dim_val('mobileModule')}",
        f"        public static let control: CGFloat = {dim_val('control')}",
        f"        public static let chip: CGFloat = {dim_val('badge')}",
        f"        public static let panelTop: CGFloat = {dim_val('mobilePanelTop')}",
        f"        public static let card: CGFloat = {dim_val('control')}",
        f"        public static let cardOuterRing: CGFloat = {dim_val('mobileCardOuterRing')}",
        f"        public static let sheetSection: CGFloat = {dim_val('mobileModule')}",
        "    }",
        "}",
        "",
    ]
    return "\n".join(lines)


# ── Kotlin（预留 Android Jetpack Compose）─────────────────────────────────────

MOBILE_CORE_KEYS = [
    "chassisBg",
    "surfacePanel",
    "surfaceRecessed",
    "surfaceRecessedDeep",
    "surfaceKey",
    "surfaceActive",
    "faderCapFill",
    "primaryButtonBg",
    "primaryButtonFg",
    "bezelBg",
    "hairlineBorder",
    "hairlineBorderActive",
    "hairlineDivider",
    "hairlineDividerHighlight",
    "topHighlight",
    "recessedShadow",
    "recessedLip",
    "keyDropShadow",
    "textPrimary",
    "textSecondary",
    "textTertiary",
    "accentRed",
    "sliderFill",
    "sliderTick",
]


def render_kotlin(tokens: dict[str, Any]) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    radius = tokens["radius"]

    def pal_obj(name: str, pal: dict[str, Any]) -> list[str]:
        out = [f"    object {name} {{"]
        for k in MOBILE_CORE_KEYS:
            out.append(f"        const val {k}: Long = {parse_color(tok(pal, k)).to_argb_hex()}L")
        out.append("    }")
        return out

    lines = [
        "// 由 spektrum/scripts/gen-design-tokens.py 从 docs/design/tokens.json 单向自动生成。",
        "// 严禁手改本文件！",
        "package cam.spektrum.mobile.designsystem",
        "",
        "object StudioThemeTokens {",
        *pal_obj("Silver", silver),
        "",
        *pal_obj("Titanium", titanium),
        "",
        "    object RadiusDp {",
        f"        const val bezel: Float = {_fmt_f32(parse_dim(tok(radius, 'pane'))[0])}f",
        f"        const val canvas: Float = {_fmt_f32(parse_dim(tok(radius, 'canvas'))[0])}f",
        f"        const val card: Float = {_fmt_f32(parse_dim(tok(radius, 'card'))[0])}f",
        f"        const val control: Float = {_fmt_f32(parse_dim(tok(radius, 'control'))[0])}f",
        f"        const val badge: Float = {_fmt_f32(parse_dim(tok(radius, 'badge'))[0])}f",
        "    }",
        "}",
        "",
    ]
    return "\n".join(lines)


# ── ArkTS（预留鸿蒙 HarmonyOS ArkUI）──────────────────────────────────────────

def render_arkts(tokens: dict[str, Any]) -> str:
    silver = tokens["color"]["silver"]
    titanium = tokens["color"]["titanium"]
    radius = tokens["radius"]

    def pal_obj(name: str, pal: dict[str, Any]) -> list[str]:
        out = [f"export const {name} = {{"]
        for k in MOBILE_CORE_KEYS:
            out.append(f"  {k}: '{parse_color(tok(pal, k)).to_css()}',")
        out.append("} as const;")
        return out

    lines = [
        "// 由 spektrum/scripts/gen-design-tokens.py 从 docs/design/tokens.json 单向自动生成。",
        "// 严禁手改本文件！",
        "",
        *pal_obj("StudioSilverTokens", silver),
        "",
        *pal_obj("StudioTitaniumTokens", titanium),
        "",
        "export const StudioRadiusVp = {",
        f"  bezel: {_fmt_num(parse_dim(tok(radius, 'pane'))[0])},",
        f"  canvas: {_fmt_num(parse_dim(tok(radius, 'canvas'))[0])},",
        f"  card: {_fmt_num(parse_dim(tok(radius, 'card'))[0])},",
        f"  control: {_fmt_num(parse_dim(tok(radius, 'control'))[0])},",
        f"  badge: {_fmt_num(parse_dim(tok(radius, 'badge'))[0])},",
        "} as const;",
        "",
    ]
    return "\n".join(lines)


def write_or_check(path: Path, expected: str, check: bool) -> bool:
    if check:
        if not path.exists():
            print(f"[FAIL] 缺失生成文件：{path}", file=sys.stderr)
            return False
        actual = path.read_text(encoding="utf-8")
        if actual != expected:
            print(f"[FAIL] 设计令牌已漂移：{path}", file=sys.stderr)
            diff = difflib.unified_diff(
                actual.splitlines(keepends=True),
                expected.splitlines(keepends=True),
                fromfile=str(path),
                tofile=f"{path} (expected)",
                n=2,
            )
            sys.stderr.writelines(list(diff)[:80])
            return False
        print(f"[OK] 令牌一致：{path}")
        return True

    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(expected, encoding="utf-8")
    print(f"[GEN] 已生成：{path}")
    return True


def main() -> int:
    parser = argparse.ArgumentParser(
        description="从 docs/design/tokens.json 生成或校验 Spektrum 跨平台设计令牌。"
    )
    parser.add_argument(
        "--tokens",
        type=Path,
        default=TOKENS_PATH,
        help="tokens.json 路径（默认 docs/design/tokens.json）",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="防漂移校验模式：检查目标文件与生成内容一致，不一致返回非零退出码",
    )
    parser.add_argument(
        "--emit-css",
        type=Path,
        default=None,
        help="输出跨平台标准 CSS 令牌文件到指定路径（供 spektrum-site 等消费）",
    )
    parser.add_argument(
        "--emit-swift",
        type=Path,
        default=None,
        help="输出 Swift 6 令牌文件到指定路径（供 spektrum-mobile iOS 端消费）",
    )
    parser.add_argument(
        "--emit-kotlin",
        type=Path,
        default=None,
        help="输出 Kotlin 令牌文件到指定路径（Android 预留）",
    )
    parser.add_argument(
        "--emit-arkts",
        type=Path,
        default=None,
        help="输出 ArkTS 令牌文件到指定路径（鸿蒙 HarmonyOS 预留）",
    )
    args = parser.parse_args()

    tokens = load_tokens(args.tokens)

    targets: list[tuple[Path, str]] = []
    has_custom_emit = any(
        x is not None
        for x in (args.emit_css, args.emit_swift, args.emit_kotlin, args.emit_arkts)
    )

    if not has_custom_emit:
        targets.append((DEFAULT_RUST_OUT, render_rust(tokens)))
        targets.append((DEFAULT_WEB_CSS_OUT, render_css(tokens, include_web_primitives=True)))
    else:
        if args.emit_css is not None:
            targets.append((args.emit_css, render_css(tokens, include_web_primitives=True)))
        if args.emit_swift is not None:
            targets.append((args.emit_swift, render_swift(tokens)))
        if args.emit_kotlin is not None:
            targets.append((args.emit_kotlin, render_kotlin(tokens)))
        if args.emit_arkts is not None:
            targets.append((args.emit_arkts, render_arkts(tokens)))

    ok = True
    for out_path, content in targets:
        if not write_or_check(out_path, content, args.check):
            ok = False

    if not ok:
        if args.check:
            print("请运行 `python3 scripts/gen-design-tokens.py` 重新生成同步令牌。", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
