#!/usr/bin/env python3
"""
Komo 设计令牌生成器与防漂移校验脚本。

唯一数据源：docs/design/tokens.json（W3C DTCG 格式），桌面端与 Web 端暗房共用。

默认行为：
  1. 生成 crates/komo-desktop/src/theme_tokens.rs
  2. 生成 web/src/styles/tokens.css

  --check            不写入文件，仅校验目标文件是否与 tokens.json 生成结果逐字节一致。
  --emit-css <PATH>  供官网 komo-site 的 `pnpm sync` 使用：原样写出 docs/design/site-tokens.css。
                     官网保持原有风格，令牌单独冻结，不随 tokens.json 变（D-59）。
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
SITE_CSS_PATH = REPO_ROOT / "docs" / "design" / "site-tokens.css"
DEFAULT_RUST_OUT = REPO_ROOT / "crates" / "komo-desktop" / "src" / "theme_tokens.rs"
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
    """统一颜色中间表示，保留原始语义并支持无损输出到 Rust / CSS。"""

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


# ── Rust（桌面端 crates/komo-desktop/src/theme_tokens.rs）──────────────────

DESKTOP_PALETTE_KEYS = [
    "background",
    "surfaceRaised",
    "fill",
    "fillActive",
    "line",
    "lineStrong",
    "hoverOverlay",
    "textPrimary",
    "textSecondary",
    "textTertiary",
    "accentRed",
    "sliderTrack",
    "sliderFill",
    "sliderKnob",
    "sliderKnobBorder",
    "filmBase",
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
    "histLumaFill",
    "histLumaStroke",
    "histRed",
    "histGreen",
    "histBlue",
    "histGrid",
    "histClipIdle",
]

DENSITY_CONSTS = [
    ("titlebarHeight", "TITLEBAR_HEIGHT_REMS", "titlebar-h"),
    ("paneHeaderHeight", "PANE_HEADER_HEIGHT_REMS", "pane-header-h"),
    ("filmPaneWidth", "FILM_PANEL_WIDTH_REMS", "film-pane-w"),
    ("inspectorWidth", "INSPECTOR_WIDTH_REMS", "inspector-w"),
    ("filmstripHeight", "FILMSTRIP_HEIGHT_REMS", "filmstrip-h"),
]

RADII = ["dialog", "card", "control", "segment"]


def build_gpui_theme_json(tokens: dict[str, Any]) -> str:
    radius = tokens["radius"]
    r_control = int(round(parse_dim(tok(radius, "control"))[0]))
    r_card = int(round(parse_dim(tok(radius, "card"))[0]))

    def make_theme(name: str, mode: str, is_default: bool, pal: dict[str, Any]) -> dict[str, Any]:
        def c(k: str) -> str:
            return parse_color(tok(pal, k)).to_hex_rgba()

        clear = "#00000000"
        return {
            "is_default": is_default,
            "name": name,
            "mode": mode,
            "radius": r_control,
            "radius.lg": r_card,
            "window.radius": 0,
            "shadow": False,
            "colors": {
                "background": c("background"),
                "foreground": c("textPrimary"),
                "border": c("line"),
                "input.border": c("line"),
                "ring": c("lineStrong"),
                "muted.background": c("fill"),
                "muted.foreground": c("textSecondary"),
                "accent.background": c("fill"),
                "accent.foreground": c("textPrimary"),
                "primary.background": c("primaryButtonBg"),
                "primary.hover.background": c("primaryButtonHoverBg"),
                "primary.active.background": c("primaryButtonActiveBg"),
                "primary.foreground": c("primaryButtonFg"),
                "secondary.background": clear,
                "secondary.hover.background": c("hoverOverlay"),
                "secondary.active.background": c("fill"),
                "secondary.foreground": c("textPrimary"),
                "popover.background": c("surfaceRaised"),
                "popover.foreground": c("textPrimary"),
                "group_box.background": clear,
                "group_box.foreground": c("textPrimary"),
                "list.background": clear,
                "list.hover.background": c("hoverOverlay"),
                "list.active.background": c("fill"),
                "list.active.border": c("lineStrong"),
                "list.even.background": c("listEvenOverlay"),
                "list.head.background": c("fill"),
                "slider.bar.background": c("sliderFill"),
                "slider.thumb.background": c("sliderKnob"),
                "progress_bar.background": c("primaryButtonBg"),
                "tab_bar.background": c("background"),
                "tab_bar.segmented.background": c("fill"),
                "tab.background": clear,
                "tab.active.background": c("fillActive"),
                "tab.active.foreground": c("textPrimary"),
                "tab.foreground": c("textSecondary"),
                "title_bar.background": c("background"),
                "title_bar.border": clear,
                "scrollbar.background": clear,
                "scrollbar.thumb.background": c("scrollbarThumb"),
                "scrollbar.thumb.hover.background": c("scrollbarThumbHover"),
                "danger.background": c("dangerBg"),
                "danger.foreground": c("dangerFg"),
                "warning.background": c("warningBg"),
                "warning.foreground": c("warningFg"),
                "success.background": c("successBg"),
                "success.foreground": c("successFg"),
                "info.background": c("primaryButtonBg"),
                "info.foreground": c("primaryButtonFg"),
                "overlay": c("modalScrim"),
                "window.border": c("line"),
            },
        }

    doc = {
        "name": "Komo",
        "author": "Komo",
        "themes": [
            make_theme("Komo Light", "light", True, tokens["color"]["light"]),
            make_theme("Komo Dark", "dark", False, tokens["color"]["dark"]),
        ],
    }
    return json.dumps(doc, indent=2, ensure_ascii=False)


def render_rust(tokens: dict[str, Any]) -> str:
    color = tokens["color"]

    def dim_val(group: dict[str, Any], k: str) -> str:
        return _fmt_f32(parse_dim(tok(group, k))[0])

    def color_fn(name: str, group: str, key: str) -> list[str]:
        return [
            f"pub fn {name}() -> Hsla {{",
            f"    {parse_color(tok(color[group], key)).to_rust_expr()}",
            "}",
            "",
        ]

    def palette_fn(name: str, pal: dict[str, Any]) -> list[str]:
        return [
            f"pub fn {name}() -> GeneratedPalette {{",
            "    GeneratedPalette {",
            *(
                f"        {_camel_to_snake(k)}: {parse_color(tok(pal, k)).to_rust_expr()},"
                for k in DESKTOP_PALETTE_KEYS
            ),
            "    }",
            "}",
            "",
        ]

    lines = [
        "//! 由 `scripts/gen-design-tokens.py` 从 `docs/design/tokens.json` 自动生成。",
        "//! 严禁手改本文件！如需调整颜色、圆角或空间尺寸，请修改 `docs/design/tokens.json` 后运行：",
        "//! `python3 scripts/gen-design-tokens.py`",
        "",
        "use gpui_kit::{Hsla, hsla, rgb};",
        "",
        'pub const LIGHT_THEME_NAME: &str = "Komo Light";',
        'pub const DARK_THEME_NAME: &str = "Komo Dark";',
        "",
        *(
            f"pub const {const}: f32 = {dim_val(tokens['density'], key)};"
            for key, const, _ in DENSITY_CONSTS
        ),
        "",
        *(f"pub const RADIUS_{k.upper()}: f32 = {dim_val(tokens['radius'], k)};" for k in RADII),
        "",
        *color_fn("hud_overlay_fill", "hud", "overlayFill"),
        *color_fn("hud_overlay_text", "hud", "textPrimary"),
        *color_fn("stage_mat_dark_charcoal", "stageMat", "darkCharcoal"),
        *color_fn("stage_mat_neutral_gray", "stageMat", "neutralGray"),
        *color_fn("stage_mat_deep_black", "stageMat", "deepBlack"),
        *color_fn("stage_mat_follow_light", "stageMat", "followThemeLight"),
        *color_fn("stage_mat_follow_dark", "stageMat", "followThemeDark"),
        "#[derive(Clone, Copy, Debug)]",
        "pub struct GeneratedPalette {",
        *(f"    pub {_camel_to_snake(k)}: Hsla," for k in DESKTOP_PALETTE_KEYS),
        "}",
        "",
        *palette_fn("light_palette", color["light"]),
        *palette_fn("dark_palette", color["dark"]),
        'pub const THEME_JSON: &str = r##"' + build_gpui_theme_json(tokens) + '"##;',
        "",
    ]
    return "\n".join(lines)


# ── CSS（Web 端 web/src/styles/tokens.css）────────────────────────────────────

# (tokens.json 键, CSS 变量名)
CSS_THEME_VARS = [
    ("background", "bg"),
    ("surfaceRaised", "raised"),
    ("fill", "fill"),
    ("fillActive", "fill-active"),
    ("line", "line"),
    ("lineStrong", "line-strong"),
    ("hoverOverlay", "hover-bg"),
    ("modalScrim", "scrim"),
    ("primaryButtonBg", "primary-bg"),
    ("primaryButtonHoverBg", "primary-hover-bg"),
    ("primaryButtonActiveBg", "primary-active-bg"),
    ("primaryButtonFg", "primary-fg"),
    ("textPrimary", "fg"),
    ("textSecondary", "muted-fg"),
    ("textTertiary", "tertiary-fg"),
    ("accentRed", "accent-red"),
    ("sliderTrack", "slider-track"),
    ("sliderFill", "slider-fill"),
    ("sliderKnob", "slider-knob"),
    ("sliderKnobBorder", "slider-knob-border"),
    ("filmBase", "film-base"),
    ("noticeBg", "notice-bg"),
    ("noticeFg", "notice-fg"),
    ("noticeBorder", "notice-border"),
    ("dangerBg", "danger-bg"),
    ("dangerFg", "danger-fg"),
    ("dangerBorder", "danger-border"),
    ("filterCyan", "filter-cyan"),
    ("filterMagenta", "filter-magenta"),
    ("filterYellow", "filter-yellow"),
    ("lensYellow", "lens-yellow"),
    ("lensOrange", "lens-orange"),
    ("lensRed", "lens-red"),
    ("lensGreen", "lens-green"),
    ("histLumaFill", "hist-luma-fill"),
    ("histLumaStroke", "hist-luma-stroke"),
    ("histRed", "hist-red"),
    ("histGreen", "hist-green"),
    ("histBlue", "hist-blue"),
    ("histGrid", "hist-grid"),
    ("histClipIdle", "hist-clip-idle"),
    ("scrollbarThumb", "scrollbar-thumb"),
    ("scrollbarThumbHover", "scrollbar-thumb-hover"),
]


def render_css(tokens: dict[str, Any]) -> str:
    color = tokens["color"]
    fonts = tokens["typography"]["fontFamily"]

    def c(group: str, key: str) -> str:
        return parse_color(tok(color[group], key)).to_css()

    def theme_vars(theme: str) -> list[str]:
        return [
            f"  color-scheme: {theme};",
            f"  --stage-mat-follow-theme: {c('stageMat', 'followTheme' + theme.capitalize())};",
            *(f"  --{var}: {c(theme, key)};" for key, var in CSS_THEME_VARS),
        ]

    lines = [
        "/*",
        " * 由 scripts/gen-design-tokens.py 从 docs/design/tokens.json 自动生成。",
        " * 严禁手改本文件！如需修改令牌，请更新 docs/design/tokens.json 并重新生成。",
        " */",
        "",
        ":root {",
        "  /* 空间尺寸 */",
        *(f"  --{var}: {tok(tokens['density'], key)};" for key, _, var in DENSITY_CONSTS),
        "",
        "  /* 圆角 */",
        *(f"  --radius-{k}: {tok(tokens['radius'], k)};" for k in RADII),
        "",
        "  /* 叠在照片上的标签（不随主题变） */",
        f"  --hud-overlay-fill: {c('hud', 'overlayFill')};",
        f"  --hud-overlay-text: {c('hud', 'textPrimary')};",
        f"  --hud-overlay-text-muted: {c('hud', 'textSecondary')};",
        "",
        "  /* 照片背景（100% 不透明、零饱和度） */",
        f"  --stage-mat-dark-charcoal: {c('stageMat', 'darkCharcoal')};",
        f"  --stage-mat-neutral-gray: {c('stageMat', 'neutralGray')};",
        f"  --stage-mat-deep-black: {c('stageMat', 'deepBlack')};",
        "  --stage-surface: var(--stage-mat-neutral-gray);",
        "",
        "  /* 字体（零外部 CDN，PRV-01） */",
        f"  --font-sans: {tok(fonts, 'sans')};",
        f"  --font-mono: {tok(fonts, 'mono')};",
        "}",
        "",
        "/* 浅色主题 */",
        ":root,",
        ":root[data-theme='light'] {",
        *theme_vars("light"),
        "}",
        "",
        "/* 深色主题（默认） */",
        ":root[data-theme='dark'] {",
        *theme_vars("dark"),
        "}",
        "",
        "/* 照片背景的选择 */",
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
    ]
    return "\n".join(lines) + "\n"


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
    parser = argparse.ArgumentParser(description="生成或校验 Komo 设计令牌。")
    parser.add_argument(
        "--check",
        action="store_true",
        help="防漂移校验模式：检查目标文件与生成内容一致，不一致返回非零退出码",
    )
    parser.add_argument(
        "--emit-css",
        type=Path,
        default=None,
        help="把冻结的官网令牌（docs/design/site-tokens.css）写到指定路径（供 komo-site 使用）",
    )
    args = parser.parse_args()

    if args.emit_css is not None:
        targets = [(args.emit_css, SITE_CSS_PATH.read_text(encoding="utf-8"))]
    else:
        tokens = load_tokens()
        targets = [
            (DEFAULT_RUST_OUT, render_rust(tokens)),
            (DEFAULT_WEB_CSS_OUT, render_css(tokens)),
        ]

    results = [write_or_check(path, content, args.check) for path, content in targets]
    if all(results):
        return 0
    if args.check:
        print("请运行 `python3 scripts/gen-design-tokens.py` 重新生成。", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
