//! 七种物理边框样式的矢量缩略图示意图（UX-09 / D-47）。
//!
//! 严格遵循设计宪法：
//! - 全部颜色取自 `StudioTokens` 语义令牌，严禁散落原始 hex / rgb / hsla；
//! - 缩略图仅承担清晰样式识别（无边框、135 双排齿孔、120 双 V 缺口、S16 单排齿孔、
//!   手锉片夹、相纸留白、幻灯片斜切框），实际成片由共享引擎 `komo_core::border` 绘制；
//! - 双主题（Titanium 暗钛 / Silver 银白）均保持高辨识度与克制机械质感。

use gpui_kit::*;
use komo_core::edit::BorderStyle;

use crate::theme::StudioTokens;

/// 渲染指定边框样式的精密矢量缩略图（占满父容器，高 40 px）。
#[derive(IntoElement)]
pub struct BorderStyleThumbnail {
    style: BorderStyle,
    selected: bool,
    disabled: bool,
}

impl BorderStyleThumbnail {
    pub fn new(style: BorderStyle) -> Self {
        Self {
            style,
            selected: false,
            disabled: false,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

fn paint_photo_window(
    rect: Bounds<Pixels>,
    radius: Pixels,
    tokens: &StudioTokens,
    window: &mut Window,
) {
    // 恒定物理中性灰画窗（明暗双主题均能与黑片边和白相纸拉开清晰层次）
    let photo_bg = tokens.hud_overlay_text.opacity(0.68);
    let hill_far = tokens.bezel_bg.opacity(0.28);
    let hill_near = tokens.bezel_bg.opacity(0.54);

    window.paint_quad(PaintQuad {
        bounds: rect,
        corner_radii: Corners::all(radius),
        background: photo_bg.into(),
        border_widths: Edges::default(),
        border_color: Hsla::transparent_black(),
        border_style: gpui_kit::BorderStyle::Solid,
    });

    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width).max(1.0);
    let h = f32::from(rect.size.height).max(1.0);

    // 远山剪影
    let mut far = PathBuilder::fill();
    far.move_to(point(px(x0), px(y0 + h)));
    far.line_to(point(px(x0), px(y0 + h * 0.68)));
    far.line_to(point(px(x0 + w * 0.34), px(y0 + h * 0.42)));
    far.line_to(point(px(x0 + w * 0.62), px(y0 + h * 0.58)));
    far.line_to(point(px(x0 + w * 0.84), px(y0 + h * 0.36)));
    far.line_to(point(px(x0 + w), px(y0 + h * 0.50)));
    far.line_to(point(px(x0 + w), px(y0 + h)));
    far.close();
    if let Ok(path) = far.build() {
        window.paint_path(path, hill_far);
    }

    // 近坡剪影
    let mut near = PathBuilder::fill();
    near.move_to(point(px(x0), px(y0 + h)));
    near.line_to(point(px(x0), px(y0 + h * 0.78)));
    near.line_to(point(px(x0 + w * 0.46), px(y0 + h * 0.64)));
    near.line_to(point(px(x0 + w), px(y0 + h * 0.72)));
    near.line_to(point(px(x0 + w), px(y0 + h)));
    near.close();
    if let Ok(path) = near.build() {
        window.paint_path(path, hill_near);
    }
}

fn fill_rounded_rect(rect: Bounds<Pixels>, radius: Pixels, color: Hsla, window: &mut Window) {
    window.paint_quad(PaintQuad {
        bounds: rect,
        corner_radii: Corners::all(radius),
        background: color.into(),
        border_widths: Edges::default(),
        border_color: Hsla::transparent_black(),
        border_style: gpui_kit::BorderStyle::Solid,
    });
}

fn fill_outlined_rect(
    rect: Bounds<Pixels>,
    radius: Pixels,
    fill_col: Hsla,
    stroke_col: Hsla,
    stroke_w: f32,
    window: &mut Window,
) {
    window.paint_quad(PaintQuad {
        bounds: rect,
        corner_radii: Corners::all(radius),
        background: fill_col.into(),
        border_widths: Edges::all(px(stroke_w)),
        border_color: stroke_col,
        border_style: gpui_kit::BorderStyle::Solid,
    });
}

fn stroke_line(
    from: Point<Pixels>,
    to: Point<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut b = PathBuilder::stroke(px(width));
    b.move_to(from);
    b.line_to(to);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

impl RenderOnce for BorderStyleThumbnail {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let style = self.style;
        let selected = self.selected;
        let disabled = self.disabled;
        let well_bg = if tokens.is_dark {
            tokens.surface_panel
        } else {
            tokens.surface_recessed
        };

        div()
            .w_full()
            .h(px(40.0))
            .rounded(tokens.segment_radius)
            .overflow_hidden()
            .bg(well_bg)
            .border_1()
            .border_color(if selected {
                tokens.hairline_border_active
            } else {
                tokens.hairline_border
            })
            .opacity(if disabled { 0.48 } else { 1.0 })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let bx = f32::from(bounds.origin.x);
                        let by = f32::from(bounds.origin.y);
                        let bw = f32::from(bounds.size.width).max(1.0);
                        let bh = f32::from(bounds.size.height).max(1.0);

                        // 居中 3:2 示意图画框
                        let card_h = (bh - 6.0).max(18.0);
                        let card_w = (card_h * 1.58).min(bw - 12.0);
                        let cx0 = bx + (bw - card_w) * 0.5;
                        let cy0 = by + (bh - card_h) * 0.5;
                        let outer =
                            Bounds::new(point(px(cx0), px(cy0)), size(px(card_w), px(card_h)));

                        let film_dark = tokens.bezel_bg;
                        let film_outline = if tokens.is_dark {
                            tokens.hairline_border_active
                        } else {
                            Hsla::transparent_black()
                        };
                        let hole_col = tokens.hud_overlay_text.opacity(0.66);
                        let paper_light = tokens.hud_overlay_text;
                        let slide_card = if tokens.is_dark {
                            tokens.hud_overlay_text.opacity(0.72)
                        } else {
                            tokens.surface_active
                        };

                        match style {
                            BorderStyle::None => {
                                // 无边框：满幅画面 + 四角取景定位角标
                                let win = Bounds::new(
                                    point(px(cx0 + 2.0), px(cy0 + 1.0)),
                                    size(px(card_w - 4.0), px(card_h - 2.0)),
                                );
                                paint_photo_window(win, px(1.5), &tokens, window);
                                let mark = tokens.text_primary.opacity(0.60);
                                let l = 4.5;
                                let x1 = cx0 + 2.0;
                                let y1 = cy0 + 1.0;
                                let x2 = x1 + card_w - 4.0;
                                let y2 = y1 + card_h - 2.0;
                                stroke_line(
                                    point(px(x1), px(y1 + l)),
                                    point(px(x1), px(y1)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x1), px(y1)),
                                    point(px(x1 + l), px(y1)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x2 - l), px(y1)),
                                    point(px(x2), px(y1)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x2), px(y1)),
                                    point(px(x2), px(y1 + l)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x1), px(y2 - l)),
                                    point(px(x1), px(y2)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x1), px(y2)),
                                    point(px(x1 + l), px(y2)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x2 - l), px(y2)),
                                    point(px(x2), px(y2)),
                                    1.0,
                                    mark,
                                    window,
                                );
                                stroke_line(
                                    point(px(x2), px(y2)),
                                    point(px(x2), px(y2 - l)),
                                    1.0,
                                    mark,
                                    window,
                                );
                            }
                            BorderStyle::Strip135 => {
                                // 135 胶片片边：上下双排透光齿孔 + 居中 3:2 画面
                                fill_outlined_rect(
                                    outer,
                                    px(1.5),
                                    film_dark,
                                    film_outline,
                                    0.75,
                                    window,
                                );
                                let hole_w = 3.8;
                                let hole_h = 3.0;
                                let cols = 6;
                                let pad_x = 3.5;
                                let step = (card_w - pad_x * 2.0 - hole_w) / (cols - 1) as f32;
                                for i in 0..cols {
                                    let hx = cx0 + pad_x + i as f32 * step;
                                    fill_rounded_rect(
                                        Bounds::new(
                                            point(px(hx), px(cy0 + 2.0)),
                                            size(px(hole_w), px(hole_h)),
                                        ),
                                        px(0.8),
                                        hole_col,
                                        window,
                                    );
                                    fill_rounded_rect(
                                        Bounds::new(
                                            point(px(hx), px(cy0 + card_h - 2.0 - hole_h)),
                                            size(px(hole_w), px(hole_h)),
                                        ),
                                        px(0.8),
                                        hole_col,
                                        window,
                                    );
                                }
                                let win = Bounds::new(
                                    point(px(cx0 + 5.5), px(cy0 + 6.8)),
                                    size(px(card_w - 11.0), px(card_h - 13.6)),
                                );
                                paint_photo_window(win, px(0.5), &tokens, window);
                            }
                            BorderStyle::Strip120 => {
                                // 120 中画幅：无齿孔窄黑片边 + 左侧双 V 缺口 + 定位圆点
                                fill_outlined_rect(
                                    outer,
                                    px(1.5),
                                    film_dark,
                                    film_outline,
                                    0.75,
                                    window,
                                );
                                let win_x = cx0 + 6.0;
                                let win_y = cy0 + 4.0;
                                let win_w = card_w - 12.0;
                                let win_h = card_h - 8.0;
                                let win = Bounds::new(
                                    point(px(win_x), px(win_y)),
                                    size(px(win_w), px(win_h)),
                                );
                                paint_photo_window(win, px(0.5), &tokens, window);
                                for frac in [0.33f32, 0.67] {
                                    let ny = win_y + win_h * frac;
                                    let mut v = PathBuilder::fill();
                                    v.move_to(point(px(win_x - 0.5), px(ny - 2.2)));
                                    v.line_to(point(px(win_x + 2.6), px(ny)));
                                    v.line_to(point(px(win_x - 0.5), px(ny + 2.2)));
                                    v.close();
                                    if let Ok(path) = v.build() {
                                        window.paint_path(path, film_dark);
                                    }
                                }
                                fill_rounded_rect(
                                    Bounds::new(
                                        point(px(cx0 + card_w * 0.5 - 1.0), px(cy0 + 1.2)),
                                        size(px(2.0), px(1.8)),
                                    ),
                                    px(1.0),
                                    hole_col,
                                    window,
                                );
                            }
                            BorderStyle::StripSuper16 => {
                                // Super 16：仅左侧单排较大电影齿孔 + 圆角片门画面
                                fill_outlined_rect(
                                    outer,
                                    px(1.5),
                                    film_dark,
                                    film_outline,
                                    0.75,
                                    window,
                                );
                                let hole_w = 4.6;
                                let hole_h = 3.6;
                                for frac in [0.22f32, 0.50, 0.78] {
                                    let hy = cy0 + card_h * frac - hole_h * 0.5;
                                    fill_rounded_rect(
                                        Bounds::new(
                                            point(px(cx0 + 2.4), px(hy)),
                                            size(px(hole_w), px(hole_h)),
                                        ),
                                        px(1.0),
                                        hole_col,
                                        window,
                                    );
                                }
                                let win = Bounds::new(
                                    point(px(cx0 + 10.0), px(cy0 + 3.2)),
                                    size(px(card_w - 13.0), px(card_h - 6.4)),
                                );
                                paint_photo_window(win, px(2.2), &tokens, window);
                            }
                            BorderStyle::Carrier => {
                                // 手锉片夹：深黑不规则手工锉边 + 内陷画面
                                fill_outlined_rect(
                                    outer,
                                    px(1.5),
                                    film_dark,
                                    film_outline,
                                    0.75,
                                    window,
                                );
                                let win_x = cx0 + 4.5;
                                let win_y = cy0 + 4.0;
                                let win_w = card_w - 9.0;
                                let win_h = card_h - 8.0;
                                paint_photo_window(
                                    Bounds::new(
                                        point(px(win_x), px(win_y)),
                                        size(px(win_w), px(win_h)),
                                    ),
                                    px(0.5),
                                    &tokens,
                                    window,
                                );
                                let notches = [
                                    (win_x + win_w * 0.24, win_y - 0.5, 3.0, 1.4),
                                    (win_x + win_w * 0.72, win_y + win_h - 0.9, 3.6, 1.4),
                                    (win_x - 0.5, win_y + win_h * 0.58, 1.5, 2.8),
                                    (win_x + win_w - 1.0, win_y + win_h * 0.30, 1.5, 2.6),
                                ];
                                for (nx, ny, nw, nh) in notches {
                                    fill_rounded_rect(
                                        Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh))),
                                        px(0.4),
                                        film_dark,
                                        window,
                                    );
                                }
                            }
                            BorderStyle::Paper => {
                                // 相纸留白：恒定画廊白相纸卡（底部略厚重心）+ 内细黑边
                                fill_outlined_rect(
                                    outer,
                                    px(1.5),
                                    paper_light,
                                    tokens.hairline_border_active,
                                    0.75,
                                    window,
                                );
                                let rebate = Bounds::new(
                                    point(px(cx0 + 6.0), px(cy0 + 4.2)),
                                    size(px(card_w - 12.0), px(card_h - 10.4)),
                                );
                                fill_rounded_rect(rebate, px(0.5), film_dark, window);
                                let win = Bounds::new(
                                    point(px(cx0 + 7.2), px(cy0 + 5.4)),
                                    size(px(card_w - 14.4), px(card_h - 12.8)),
                                );
                                paint_photo_window(win, px(0.3), &tokens, window);
                            }
                            BorderStyle::Slide => {
                                // 幻灯片框：硬卡纸外框 + 四角 45° 斜切斜面线 + 编号印记
                                fill_outlined_rect(
                                    outer,
                                    px(2.5),
                                    slide_card,
                                    tokens.hairline_border_active,
                                    0.8,
                                    window,
                                );
                                let win_x = cx0 + 7.5;
                                let win_y = cy0 + 5.2;
                                let win_w = card_w - 15.0;
                                let win_h = card_h - 10.4;
                                fill_rounded_rect(
                                    Bounds::new(
                                        point(px(win_x - 1.2), px(win_y - 1.2)),
                                        size(px(win_w + 2.4), px(win_h + 2.4)),
                                    ),
                                    px(1.5),
                                    film_dark.opacity(0.72),
                                    window,
                                );
                                paint_photo_window(
                                    Bounds::new(
                                        point(px(win_x), px(win_y)),
                                        size(px(win_w), px(win_h)),
                                    ),
                                    px(1.0),
                                    &tokens,
                                    window,
                                );
                                let bevel = film_dark.opacity(0.45);
                                stroke_line(
                                    point(px(cx0 + 4.2), px(cy0 + 2.0)),
                                    point(px(win_x - 1.0), px(win_y - 1.0)),
                                    0.9,
                                    bevel,
                                    window,
                                );
                                stroke_line(
                                    point(px(cx0 + card_w - 4.2), px(cy0 + 2.0)),
                                    point(px(win_x + win_w + 1.0), px(win_y - 1.0)),
                                    0.9,
                                    bevel,
                                    window,
                                );
                                stroke_line(
                                    point(px(cx0 + 4.2), px(cy0 + card_h - 2.0)),
                                    point(px(win_x - 1.0), px(win_y + win_h + 1.0)),
                                    0.9,
                                    bevel,
                                    window,
                                );
                                stroke_line(
                                    point(px(cx0 + card_w - 4.2), px(cy0 + card_h - 2.0)),
                                    point(px(win_x + win_w + 1.0), px(win_y + win_h + 1.0)),
                                    0.9,
                                    bevel,
                                    window,
                                );
                                fill_rounded_rect(
                                    Bounds::new(
                                        point(px(cx0 + card_w - 11.5), px(cy0 + 1.6)),
                                        size(px(7.0), px(1.6)),
                                    ),
                                    px(0.5),
                                    film_dark.opacity(0.42),
                                    window,
                                );
                            }
                        }
                    },
                )
                .size_full(),
            )
    }
}
