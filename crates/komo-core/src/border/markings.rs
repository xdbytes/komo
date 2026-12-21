//! 胶片边码自动映射与统一排版计划（`docs/specs/border.md` 第 4、6 节）。
//!
//! 全部 26 款相机胶片自动映射到贴近原厂片边的标识、批次号与光学渗光配色，未知胶片包则自动大写
//! `FilmStock::name` 兜底。CPU `f64` 参考实现与 GPU WGSL 着色器共用同一份 [`BorderRenderPlan`]
//! 排版数据（所有文本段、DX 条形码与 120 定位圆点均在此算出），杜绝双端逻辑漂移。

use crate::edit::{Border, BorderStyle, PaperBorderTone};
use crate::film::StockKind;

use super::glyphs::{GLYPH_SPACE, char_to_glyph};
use super::{BorderLayout, compute_layout};
use crate::pipeline::Size;

/// 最多同时排版的文本段数。
pub const MAX_TEXT_RUNS: usize = 8;
/// 所有文本段共享的字形索引池上限。
pub const MAX_GLYPH_CHARS: usize = 160;
/// 最多同时排版的 DX 光学条形码段数（135 底部 2 段）。
pub const MAX_DX_BARS: usize = 2;

/// 边框的渲染变体（与 `BorderStyle` 1:1 对应，供 WGSL uniform 整数编码）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BorderVariant {
    None = 0,
    Strip135 = 1,
    Strip120 = 2,
    StripSuper16 = 3,
    Carrier = 4,
    Paper = 5,
    Slide = 6,
}

impl BorderVariant {
    pub const fn from_style(style: BorderStyle) -> Self {
        match style {
            BorderStyle::None => Self::None,
            BorderStyle::Strip135 => Self::Strip135,
            BorderStyle::Strip120 => Self::Strip120,
            BorderStyle::StripSuper16 => Self::StripSuper16,
            BorderStyle::Carrier => Self::Carrier,
            BorderStyle::Paper => Self::Paper,
            BorderStyle::Slide => Self::Slide,
        }
    }
}

/// 一款胶片的边码文案与光学配色。
#[derive(Clone, Debug)]
pub struct StockMarkings {
    pub primary: String,
    pub secondary: String,
    pub cine_code: String,
    pub slide_process: String,
    /// 核心字色（sRGB 0..1）。
    pub core_srgb: [f64; 3],
    pub core_alpha: f64,
    /// 乳剂底层渗光晕色（sRGB 0..1）；`halo_alpha = 0` 表示无渗光（如幻灯片油墨）。
    pub halo_srgb: [f64; 3],
    pub halo_alpha: f64,
    /// 片基是否是偏暖彩负底色（vs 中性黑白/反转底色）。
    pub warm_base: bool,
}

/// 根据胶片内部编号、显示名与类型全自动派生边码信息。
pub fn stock_markings(stock_id: &str, stock_name: &str, kind: StockKind) -> StockMarkings {
    let stock_id = crate::film::canonical_stock_id(stock_id);
    let (primary, secondary, cine_code) = match stock_id {
        "kodak-portra-160" => ("KODAK PORTRA 160", "5029", "KODAK 5029 160"),
        "kodak-portra-400" => ("KODAK PORTRA 400", "5031", "KODAK 5031 400"),
        "kodak-ektar-100" => ("KODAK EKTAR 100", "5030", "KODAK 5030 100"),
        "kodak-gold-200" => ("KODAK GB 200-6", "5095", "KODAK 5095 200"),
        "kodak-ultramax-400" => ("KODAK GC 400-8", "5094", "KODAK 5094 400"),
        "kodak-pro-image-100" => ("KODAK PRO IMAGE 100", "5097", "KODAK 5097 100"),
        "kodak-vision3-50d" => ("KODAK 5203 50D", "ECN-2", "KODAK 7203 50D"),
        "kodak-vision3-200t" => ("KODAK 5213 200T", "ECN-2", "KODAK 7213 200T"),
        "kodak-vision3-500t" => ("KODAK 5219 500T", "ECN-2", "KODAK 7219 500T"),
        "fujifilm-reala-500d" => ("FUJI 8592 500D", "ECN-2", "FUJI 8692 500D"),
        "fujifilm-eterna-vivid-160" => ("FUJI 8543 160T", "ECN-2", "FUJI 8643 160T"),
        "fujicolor-pro-400h" => ("FUJI PRO 400H", "NH400", "FUJI NH 400H"),
        "fujicolor-superia-xtra-400" => ("FUJI SUPERIA 400", "CH400", "FUJI CH 400"),
        "fujicolor-c200" => ("FUJI C200", "CA200", "FUJI CA 200"),
        "fujichrome-velvia-50" => ("FUJICHROME VELVIA 50", "RVP50", "FUJI RVP 50"),
        "fujichrome-velvia-100" => ("FUJICHROME VELVIA 100", "RVP100", "FUJI RVP 100"),
        "fujichrome-provia-100f" => ("FUJICHROME PROVIA 100F", "RDPIII", "FUJI RDPIII"),
        "fujichrome-astia-100f" => ("FUJICHROME ASTIA 100F", "RAP100", "FUJI RAP 100F"),
        "kodak-ektachrome-e100" => ("KODAK EKTACHROME E100", "5294", "KODAK 7294 E100"),
        "kodak-ektachrome-e100vs" => ("KODAK E100VS", "E-6", "KODAK E100VS"),
        "kodak-kodachrome-64" => ("KODAK KODACHROME 64", "KR 5032", "KODAK KR 64"),
        "kodak-double-x-5222" => ("KODAK 5222 XX", "SAFETY FILM KE", "KODAK 7222 XX"),
        "kodak-tri-x-400" => ("KODAK 400TX", "SAFETY FILM 5063", "KODAK 7266 TX"),
        "kodak-t-max-100" => ("KODAK 100TMX", "SAFETY FILM 5052", "KODAK 5052 TMX"),
        "kodak-t-max-400" => ("KODAK 400TMY", "SAFETY FILM 5053", "KODAK 5053 TMY"),
        _ => ("", "", ""),
    };

    let upper_name = sanitize_ascii_upper(stock_name);
    let primary = if primary.is_empty() {
        upper_name.clone()
    } else {
        primary.to_string()
    };
    let secondary = if secondary.is_empty() {
        match kind {
            StockKind::BwNegative => "SAFETY FILM".to_string(),
            StockKind::Reversal => "E-6".to_string(),
            _ => "C-41".to_string(),
        }
    } else {
        secondary.to_string()
    };
    let cine_code = if cine_code.is_empty() {
        upper_name
    } else {
        cine_code.to_string()
    };
    let slide_process = match (stock_id, kind) {
        ("kodak-kodachrome-64", _) => "K-14 PROCESS".to_string(),
        (_, StockKind::Reversal) => "E-6 PROCESS".to_string(),
        (_, StockKind::BwNegative) => "B-W SILVER".to_string(),
        _ => "C-41 PROCESS".to_string(),
    };

    let (core_srgb, core_alpha, halo_srgb, halo_alpha, warm_base) = match kind {
        StockKind::BwNegative => (
            [220.0 / 255.0, 218.0 / 255.0, 210.0 / 255.0],
            0.88,
            [200.0 / 255.0, 200.0 / 255.0, 195.0 / 255.0],
            0.22,
            false,
        ),
        StockKind::Reversal => (
            [236.0 / 255.0, 224.0 / 255.0, 186.0 / 255.0],
            0.88,
            [216.0 / 255.0, 152.0 / 255.0, 62.0 / 255.0],
            0.35,
            false,
        ),
        _ => (
            [244.0 / 255.0, 194.0 / 255.0, 108.0 / 255.0],
            0.90,
            [222.0 / 255.0, 86.0 / 255.0, 28.0 / 255.0],
            0.68,
            true,
        ),
    };

    StockMarkings {
        primary,
        secondary,
        cine_code,
        slide_process,
        core_srgb,
        core_alpha,
        halo_srgb,
        halo_alpha,
        warm_base,
    }
}

fn sanitize_ascii_upper(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c.to_ascii_uppercase();
            if u.is_ascii_alphanumeric() || matches!(u, ' ' | '-' | '+' | '.') {
                u
            } else {
                ' '
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// 一段已排版的光学边码文字。
#[derive(Clone, Copy, Debug, Default)]
pub struct TextRun {
    /// 文本中心在整幅画布上的像素坐标 `(cx, cy)`。
    pub center_x: f64,
    pub center_y: f64,
    /// 方向角余弦/正弦（`0°` 为水平向右，`-90°` 为竖排向上读）。
    pub dir_x: f64,
    pub dir_y: f64,
    /// 单个字符盒子的宽（像素）；高固定为 `1.5 * char_w`。
    pub char_w: f64,
    /// 字符步进（像素，含字距）。
    pub step: f64,
    /// 字符池里的起始下标与字符数。
    pub start: u32,
    pub len: u32,
    /// 核心字色（线性 Rec.2020）与透明度。
    pub core_rgb: [f64; 3],
    pub core_alpha: f64,
    /// 渗光晕色（线性 Rec.2020）与透明度。
    pub halo_rgb: [f64; 3],
    pub halo_alpha: f64,
}

/// 一段 135 底部 DX 二进制光学条形码。
#[derive(Clone, Copy, Debug, Default)]
pub struct DxBar {
    pub center_x: f64,
    pub center_y: f64,
    pub dir_x: f64,
    pub dir_y: f64,
    pub length: f64,
    pub thickness: f64,
    pub bits: u32,
    pub cols: u32,
}

/// 完整的边框渲染计划（CPU 参考与 GPU 着色器共用）。
#[derive(Clone, Debug)]
pub struct BorderRenderPlan {
    pub layout: BorderLayout,
    pub variant: BorderVariant,
    pub portrait: bool,
    pub seed: u32,
    pub warm_base: bool,
    pub paper_tone: PaperBorderTone,
    pub inner_black: bool,
    pub inner_black_px: f64,
    /// 胶片片边主色（线性 Rec.2020，DX 码与圆点共用）。
    pub mark_core_rgb: [f64; 3],
    pub mark_core_alpha: f64,
    pub mark_halo_rgb: [f64; 3],
    pub mark_halo_alpha: f64,
    /// 120 定位圆点列（5 个圆点，横/竖排方向同文本）。
    pub dots_enabled: bool,
    pub dots_center_x: f64,
    pub dots_center_y: f64,
    pub dots_dir_x: f64,
    pub dots_dir_y: f64,
    pub dots_spacing: f64,
    pub dots_radius: f64,
    pub text_runs: [TextRun; MAX_TEXT_RUNS],
    pub text_run_count: usize,
    pub glyph_chars: [u32; MAX_GLYPH_CHARS],
    pub glyph_char_count: usize,
    pub dx_bars: [DxBar; MAX_DX_BARS],
    pub dx_bar_count: usize,
}

impl BorderRenderPlan {
    /// 构建整幅边框的完整渲染计划（所有坐标均为整幅画布像素坐标）。
    pub fn build(image_size: Size, border: &Border, markings: &StockMarkings, seed: u32) -> Self {
        let layout = compute_layout(image_size, border);
        let variant = BorderVariant::from_style(border.style);
        let portrait = image_size.height > image_size.width;
        let short_edge = f64::from(image_size.width.min(image_size.height));
        let inner_black_px = if border.style == BorderStyle::Paper && border.inner_black {
            (short_edge * 0.017 * border.width.sqrt()).round().max(1.0)
        } else {
            0.0
        };

        let mark_core_rgb = srgb_to_rec2020_linear(markings.core_srgb);
        let mark_halo_rgb = srgb_to_rec2020_linear(markings.halo_srgb);

        let mut plan = Self {
            layout,
            variant,
            portrait,
            seed,
            warm_base: markings.warm_base,
            paper_tone: border.paper_tone,
            inner_black: border.inner_black,
            inner_black_px,
            mark_core_rgb,
            mark_core_alpha: markings.core_alpha,
            mark_halo_rgb,
            mark_halo_alpha: markings.halo_alpha,
            dots_enabled: false,
            dots_center_x: 0.0,
            dots_center_y: 0.0,
            dots_dir_x: 1.0,
            dots_dir_y: 0.0,
            dots_spacing: 0.0,
            dots_radius: 0.0,
            text_runs: [TextRun::default(); MAX_TEXT_RUNS],
            text_run_count: 0,
            glyph_chars: [GLYPH_SPACE; MAX_GLYPH_CHARS],
            glyph_char_count: 0,
            dx_bars: [DxBar::default(); MAX_DX_BARS],
            dx_bar_count: 0,
        };

        let ix = f64::from(layout.image_offset[0]);
        let iy = f64::from(layout.image_offset[1]);
        let iw = f64::from(layout.image_size.width);
        let ih = f64::from(layout.image_size.height);
        let cw = f64::from(layout.canvas_size.width);
        let ch = f64::from(layout.canvas_size.height);

        match variant {
            BorderVariant::Strip135 => {
                let n = 1 + (seed % 35);
                let n_str = format!("{n}");
                let na_str = format!("> {n}A");
                let n1_str = format!("{}", n + 1);
                let dx1 = make_dx_bits(seed ^ 0xA511_E9B3);
                let dx2 = make_dx_bits(seed.wrapping_mul(2_654_435_761) ^ 0x5EED_1350);

                if !portrait {
                    let band = iy;
                    let nominal = (band * 0.118).max(2.0);
                    let top_y = band * 0.818;
                    let bot_y = ch - band * 0.818;

                    let top_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        cw,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(ix + iw * 0.23, &markings.primary, 1.0, 0.96),
                            TrackItem::text(ix + iw * 0.50, &markings.secondary, 0.88, 0.94),
                            TrackItem::text(ix + iw * 0.78, &markings.primary, 1.0, 0.96),
                        ],
                    );
                    let dx1_len = iw * 0.135;
                    let dx2_len = iw * 0.150;
                    let bot_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        cw,
                        0.8,
                        1.2,
                        &[
                            TrackItem::text(ix + iw * 0.11, &n_str, 1.06, 0.96),
                            TrackItem::fixed(ix + iw * 0.255, dx1_len * 0.5),
                            TrackItem::text(ix + iw * 0.47, &na_str, 1.06, 0.96),
                            TrackItem::fixed(ix + iw * 0.655, dx2_len * 0.5),
                            TrackItem::text(ix + iw * 0.85, &n1_str, 1.06, 0.96),
                        ],
                    );

                    plan.push_text(
                        &markings.primary,
                        ix + iw * 0.23,
                        top_y,
                        (1.0, 0.0),
                        top_cw,
                        top_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.secondary,
                        ix + iw * 0.50,
                        top_y,
                        (1.0, 0.0),
                        top_cw * 0.88,
                        top_cw * 0.94,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.primary,
                        ix + iw * 0.78,
                        top_y,
                        (1.0, 0.0),
                        top_cw,
                        top_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n_str,
                        ix + iw * 0.11,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.06,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &na_str,
                        ix + iw * 0.47,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.06,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n1_str,
                        ix + iw * 0.85,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.06,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_dx(DxBar {
                        center_x: ix + iw * 0.255,
                        center_y: bot_y,
                        dir_x: 1.0,
                        dir_y: 0.0,
                        length: dx1_len,
                        thickness: bot_cw * 0.86,
                        bits: dx1,
                        cols: 16,
                    });
                    plan.push_dx(DxBar {
                        center_x: ix + iw * 0.655,
                        center_y: bot_y,
                        dir_x: 1.0,
                        dir_y: 0.0,
                        length: dx2_len,
                        thickness: bot_cw * 0.86,
                        bits: dx2,
                        cols: 16,
                    });
                } else {
                    // 竖图：齿孔在左右，文字竖排（自下向上读，dir = (0, -1)）
                    let band = ix;
                    let nominal = (band * 0.118).max(2.0);
                    let left_x = band * 0.818;
                    let right_x = cw - band * 0.818;

                    let left_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        ch,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(iy + ih * 0.22, &markings.primary, 1.0, 0.96),
                            TrackItem::text(iy + ih * 0.50, &markings.secondary, 0.88, 0.94),
                            TrackItem::text(iy + ih * 0.77, &markings.primary, 1.0, 0.96),
                        ],
                    );
                    let dx1_len = ih * 0.135;
                    let dx2_len = ih * 0.150;
                    let right_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        ch,
                        0.8,
                        1.2,
                        &[
                            TrackItem::text(iy + ih * 0.15, &n1_str, 1.06, 0.96),
                            TrackItem::fixed(iy + ih * 0.33, dx2_len * 0.5),
                            TrackItem::text(iy + ih * 0.52, &na_str, 1.06, 0.96),
                            TrackItem::fixed(iy + ih * 0.72, dx1_len * 0.5),
                            TrackItem::text(iy + ih * 0.88, &n_str, 1.06, 0.96),
                        ],
                    );

                    plan.push_text(
                        &markings.primary,
                        left_x,
                        iy + ih * 0.77,
                        (0.0, -1.0),
                        left_cw,
                        left_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.secondary,
                        left_x,
                        iy + ih * 0.50,
                        (0.0, -1.0),
                        left_cw * 0.88,
                        left_cw * 0.94,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.primary,
                        left_x,
                        iy + ih * 0.22,
                        (0.0, -1.0),
                        left_cw,
                        left_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n_str,
                        right_x,
                        iy + ih * 0.88,
                        (0.0, -1.0),
                        right_cw * 1.06,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &na_str,
                        right_x,
                        iy + ih * 0.52,
                        (0.0, -1.0),
                        right_cw * 1.06,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n1_str,
                        right_x,
                        iy + ih * 0.15,
                        (0.0, -1.0),
                        right_cw * 1.06,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_dx(DxBar {
                        center_x: right_x,
                        center_y: iy + ih * 0.72,
                        dir_x: 0.0,
                        dir_y: -1.0,
                        length: dx1_len,
                        thickness: right_cw * 0.86,
                        bits: dx1,
                        cols: 16,
                    });
                    plan.push_dx(DxBar {
                        center_x: right_x,
                        center_y: iy + ih * 0.33,
                        dir_x: 0.0,
                        dir_y: -1.0,
                        length: dx2_len,
                        thickness: right_cw * 0.86,
                        bits: dx2,
                        cols: 16,
                    });
                }
            }
            BorderVariant::Strip120 => {
                let n = 1 + (seed % 11);
                let n_str = format!("{n}");
                let na_str = format!("> {n}A");
                let n1_str = format!("{}", n + 1);
                // 5 个圆点沿轨道半长 = 2 * spacing(0.95) + radius(0.14) = 2.04 * char_w
                const DOTS_HALF_FACTOR: f64 = 2.0 * 0.95 + 0.14;
                if !portrait {
                    let band = iy;
                    let nominal = (band * 0.30).max(2.0);
                    let top_y = band * 0.50;
                    let bot_y = ch - band * 0.50;

                    let top_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        cw,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(ix + iw * 0.21, &markings.primary, 1.0, 0.98),
                            TrackItem::scaled(ix + iw * 0.46, DOTS_HALF_FACTOR),
                            TrackItem::text(ix + iw * 0.60, ">", 0.90, 1.0),
                            TrackItem::text(ix + iw * 0.80, &markings.secondary, 0.86, 0.90),
                        ],
                    );
                    let bot_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        cw,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(ix + iw * 0.19, &n_str, 1.08, 0.96),
                            TrackItem::text(ix + iw * 0.50, &na_str, 1.08, 0.96),
                            TrackItem::text(ix + iw * 0.82, &n1_str, 1.08, 0.96),
                        ],
                    );

                    plan.push_text(
                        &markings.primary,
                        ix + iw * 0.21,
                        top_y,
                        (1.0, 0.0),
                        top_cw,
                        top_cw * 0.98,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        ">",
                        ix + iw * 0.60,
                        top_y,
                        (1.0, 0.0),
                        top_cw * 0.90,
                        top_cw,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.secondary,
                        ix + iw * 0.80,
                        top_y,
                        (1.0, 0.0),
                        top_cw * 0.86,
                        top_cw * 0.90,
                        mark_core_rgb,
                        markings.core_alpha * 0.90,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n_str,
                        ix + iw * 0.19,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.08,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &na_str,
                        ix + iw * 0.50,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.08,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n1_str,
                        ix + iw * 0.82,
                        bot_y,
                        (1.0, 0.0),
                        bot_cw * 1.08,
                        bot_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.dots_enabled = true;
                    plan.dots_center_x = ix + iw * 0.46;
                    plan.dots_center_y = top_y;
                    plan.dots_dir_x = 1.0;
                    plan.dots_dir_y = 0.0;
                    plan.dots_spacing = top_cw * 0.95;
                    plan.dots_radius = (top_cw * 0.14).max(1.0);
                } else {
                    let band = ix;
                    let nominal = (band * 0.30).max(2.0);
                    let left_x = band * 0.50;
                    let right_x = cw - band * 0.50;

                    let left_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        ch,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(iy + ih * 0.22, &markings.secondary, 0.86, 0.90),
                            TrackItem::scaled(iy + ih * 0.52, DOTS_HALF_FACTOR),
                            TrackItem::text(iy + ih * 0.79, &markings.primary, 1.0, 0.98),
                        ],
                    );
                    let right_cw = clamp_track_char_w(
                        nominal,
                        0.0,
                        ch,
                        0.8,
                        1.5,
                        &[
                            TrackItem::text(iy + ih * 0.19, &n1_str, 1.08, 0.96),
                            TrackItem::text(iy + ih * 0.50, &na_str, 1.08, 0.96),
                            TrackItem::text(iy + ih * 0.81, &n_str, 1.08, 0.96),
                        ],
                    );

                    plan.push_text(
                        &markings.primary,
                        left_x,
                        iy + ih * 0.79,
                        (0.0, -1.0),
                        left_cw,
                        left_cw * 0.98,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &markings.secondary,
                        left_x,
                        iy + ih * 0.22,
                        (0.0, -1.0),
                        left_cw * 0.86,
                        left_cw * 0.90,
                        mark_core_rgb,
                        markings.core_alpha * 0.90,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n_str,
                        right_x,
                        iy + ih * 0.81,
                        (0.0, -1.0),
                        right_cw * 1.08,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &na_str,
                        right_x,
                        iy + ih * 0.50,
                        (0.0, -1.0),
                        right_cw * 1.08,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &n1_str,
                        right_x,
                        iy + ih * 0.19,
                        (0.0, -1.0),
                        right_cw * 1.08,
                        right_cw * 0.96,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.dots_enabled = true;
                    plan.dots_center_x = left_x;
                    plan.dots_center_y = iy + ih * 0.52;
                    plan.dots_dir_x = 0.0;
                    plan.dots_dir_y = -1.0;
                    plan.dots_spacing = left_cw * 0.95;
                    plan.dots_radius = (left_cw * 0.14).max(1.0);
                }
            }
            BorderVariant::StripSuper16 => {
                let kk_a = 10 + (seed % 89);
                let kk_b = 1000 + ((seed >> 7) % 8999);
                let kk_f = (seed >> 19) % 40;
                let kk_str = format!("KK {kk_a:02} {kk_b:04} +{kk_f:02}");
                if !portrait {
                    // 横图：左侧单排电影齿孔 + 竖排 Keykode（按画布高度自适应限幅，宽银幕/全景不重叠不裁切）
                    let band = ix;
                    let nominal = (band * 0.105).max(2.0);
                    let char_w = clamp_track_char_w(
                        nominal,
                        0.0,
                        ch,
                        1.0,
                        2.0,
                        &[
                            TrackItem::text(ch * 0.28, &markings.cine_code, 1.0, 0.98),
                            TrackItem::text(ch * 0.72, &kk_str, 0.92, 0.95),
                        ],
                    );
                    let text_x = band * 0.80;
                    plan.push_text(
                        &markings.cine_code,
                        text_x,
                        ch * 0.28,
                        (0.0, -1.0),
                        char_w,
                        char_w * 0.98,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &kk_str,
                        text_x,
                        ch * 0.72,
                        (0.0, -1.0),
                        char_w * 0.92,
                        char_w * 0.95,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                } else {
                    // 竖图：顶部单排电影齿孔 + 水平 Keykode（按画布宽度自适应限幅）
                    let band = iy;
                    let nominal = (band * 0.105).max(2.0);
                    let char_w = clamp_track_char_w(
                        nominal,
                        0.0,
                        cw,
                        1.0,
                        2.0,
                        &[
                            TrackItem::text(cw * 0.28, &markings.cine_code, 1.0, 0.98),
                            TrackItem::text(cw * 0.72, &kk_str, 0.92, 0.95),
                        ],
                    );
                    let text_y = band * 0.80;
                    plan.push_text(
                        &markings.cine_code,
                        cw * 0.28,
                        text_y,
                        (1.0, 0.0),
                        char_w,
                        char_w * 0.98,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                    plan.push_text(
                        &kk_str,
                        cw * 0.72,
                        text_y,
                        (1.0, 0.0),
                        char_w * 0.92,
                        char_w * 0.95,
                        mark_core_rgb,
                        markings.core_alpha,
                        mark_halo_rgb,
                        markings.halo_alpha,
                    );
                }
            }
            BorderVariant::Slide => {
                let frame_no = format!("{}", 1 + (seed % 36));
                let pad_y = iy;
                let nominal = (pad_y * 0.115).clamp(2.0, (iw * 0.024).max(2.0));
                let ink = srgb_to_rec2020_linear([72.0 / 255.0, 68.0 / 255.0, 62.0 / 255.0]);
                let sub_ink = srgb_to_rec2020_linear([88.0 / 255.0, 84.0 / 255.0, 78.0 / 255.0]);
                let red_ink = srgb_to_rec2020_linear([168.0 / 255.0, 54.0 / 255.0, 44.0 / 255.0]);

                let top_mid = pad_y * 0.52;
                let bot_mid = ch - pad_y * 0.48;
                let top_cw = clamp_track_char_w(
                    nominal,
                    0.0,
                    cw,
                    1.5,
                    0.0,
                    &[TrackItem::text(cw * 0.50, &markings.primary, 1.0, 1.08)],
                );
                plan.push_text(
                    &markings.primary,
                    cw * 0.50,
                    top_mid,
                    (1.0, 0.0),
                    top_cw,
                    top_cw * 1.08,
                    ink,
                    0.66,
                    [0.0; 3],
                    0.0,
                );
                let proc_span_f = text_span_factor(&markings.slide_process, 0.72, 0.72 * 1.04);
                let num_span_f = text_span_factor(&frame_no, 1.08, 1.08 * 0.96);
                let bot_cw = nominal
                    .min(iw / (proc_span_f + num_span_f + 2.0).max(1.0))
                    .max(1.0);
                let proc_w = bot_cw * 0.72;
                let proc_len = proc_span_f * bot_cw;
                plan.push_text(
                    &markings.slide_process,
                    ix + proc_len * 0.5,
                    bot_mid,
                    (1.0, 0.0),
                    proc_w,
                    proc_w * 1.04,
                    sub_ink,
                    0.50,
                    [0.0; 3],
                    0.0,
                );
                let num_w = bot_cw * 1.08;
                let num_len = num_span_f * bot_cw;
                plan.push_text(
                    &frame_no,
                    ix + iw - num_len * 0.5,
                    bot_mid,
                    (1.0, 0.0),
                    num_w,
                    num_w * 0.96,
                    red_ink,
                    0.76,
                    [0.0; 3],
                    0.0,
                );
            }
            BorderVariant::None | BorderVariant::Carrier | BorderVariant::Paper => {}
        }

        plan
    }

    #[allow(clippy::too_many_arguments)]
    fn push_text(
        &mut self,
        text: &str,
        center_x: f64,
        center_y: f64,
        dir: (f64, f64),
        char_w: f64,
        step: f64,
        core_rgb: [f64; 3],
        core_alpha: f64,
        halo_rgb: [f64; 3],
        halo_alpha: f64,
    ) {
        if self.text_run_count >= MAX_TEXT_RUNS {
            return;
        }
        let start = self.glyph_char_count;
        let mut count = 0usize;
        for ch in text.chars() {
            if self.glyph_char_count >= MAX_GLYPH_CHARS {
                break;
            }
            self.glyph_chars[self.glyph_char_count] = char_to_glyph(ch);
            self.glyph_char_count += 1;
            count += 1;
        }
        if count == 0 {
            return;
        }
        self.text_runs[self.text_run_count] = TextRun {
            center_x,
            center_y,
            dir_x: dir.0,
            dir_y: dir.1,
            char_w,
            step,
            start: start as u32,
            len: count as u32,
            core_rgb,
            core_alpha,
            halo_rgb,
            halo_alpha,
        };
        self.text_run_count += 1;
    }

    fn push_dx(&mut self, bar: DxBar) {
        if self.dx_bar_count < MAX_DX_BARS {
            self.dx_bars[self.dx_bar_count] = bar;
            self.dx_bar_count += 1;
        }
    }
}

/// 一维边码轨道上的单个排版项（半长 = `half_factor * char_w + fixed_half`）。
#[derive(Clone, Copy)]
struct TrackItem {
    pos: f64,
    half_factor: f64,
    fixed_half: f64,
}

impl TrackItem {
    fn text(pos: f64, text: &str, width_scale: f64, step_scale: f64) -> Self {
        Self {
            pos,
            half_factor: 0.5 * text_span_factor(text, width_scale, step_scale),
            fixed_half: 0.0,
        }
    }

    const fn scaled(pos: f64, half_factor: f64) -> Self {
        Self {
            pos,
            half_factor,
            fixed_half: 0.0,
        }
    }

    const fn fixed(pos: f64, fixed_half: f64) -> Self {
        Self {
            pos,
            half_factor: 0.0,
            fixed_half,
        }
    }
}

/// 计算一段文本相对基准 `char_w` 的沿轴总跨度系数（与 `reference.rs` `total_w` 公式一致）。
fn text_span_factor(text: &str, width_scale: f64, step_scale: f64) -> f64 {
    let n = text.chars().count();
    if n == 0 {
        0.0
    } else {
        (n - 1) as f64 * step_scale + width_scale
    }
}

/// 解析限幅单条边码轨道的基准字宽 `char_w`，保证全部元素不超出 `[min_bound, max_bound]`
/// 且任意两相邻元素间至少保留 `gap_factor * char_w` 的净间隔。
fn clamp_track_char_w(
    nominal: f64,
    min_bound: f64,
    max_bound: f64,
    edge_pad_factor: f64,
    gap_factor: f64,
    items: &[TrackItem],
) -> f64 {
    let mut sorted: Vec<TrackItem> = items.to_vec();
    sorted.sort_by(|a, b| a.pos.total_cmp(&b.pos));

    let mut limit = nominal;
    for item in &sorted {
        if item.half_factor > 0.0 {
            let denom = item.half_factor + edge_pad_factor;
            let avail_lo = (item.pos - min_bound - item.fixed_half).max(0.0);
            let avail_hi = (max_bound - item.pos - item.fixed_half).max(0.0);
            limit = limit.min(avail_lo / denom).min(avail_hi / denom);
        }
    }
    for pair in sorted.windows(2) {
        let denom = pair[0].half_factor + pair[1].half_factor + gap_factor;
        if denom > 0.0 {
            let avail =
                (pair[1].pos - pair[0].pos - pair[0].fixed_half - pair[1].fixed_half).max(0.0);
            limit = limit.min(avail / denom);
        }
    }
    limit.max(1.0)
}

fn make_dx_bits(seed: u32) -> u32 {
    // 起止定位条恒为 1，中间位确定性派生
    let mixed = crate::display_encode::reference::lowbias32(seed);
    (mixed & 0xFFFF) | 0b1000_0000_0000_0011
}

/// 精确 sRGB 编码值 `[0, 1]` 转工作空间线性 Rec.2020 RGB（D65）。
pub fn srgb_to_rec2020_linear(srgb: [f64; 3]) -> [f64; 3] {
    let lin = |c: f64| -> f64 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = lin(srgb[0]);
    let g = lin(srgb[1]);
    let b = lin(srgb[2]);
    // 标准 sRGB (Rec.709 D65) -> Rec.2020 (D65) 精确矩阵（ITU-R BT.2087）
    [
        0.627_403_9 * r + 0.329_283_0 * g + 0.043_313_1 * b,
        0.069_097_3 * r + 0.919_540_4 * g + 0.011_362_3 * b,
        0.016_391_4 * r + 0.088_013_3 * g + 0.895_595_3 * b,
    ]
}
