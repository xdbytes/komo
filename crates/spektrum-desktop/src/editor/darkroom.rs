//! 试条与胶片对比视图的数据模型与缩略图绘制（UX-05，D-36 第 5 条）：
//! - **试条（Test Strip）**：选维度（负片曝光、印放曝光、青/品/黄滤色）、步进与格数（5 或 7 格），
//!   以当前编辑状态为中心生成对称步进变体，缩略图网格并排渲染，点击任一格即应用到主编辑。
//! - **胶片对比（Film Compare）**：支持在 12 款负片或 3 款印放介质中多选 2–6 款同屏网格并排对比，
//!   点击任一格切换胶片/印放介质并返回主编辑。

use std::sync::Arc;

use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::edit::EditState;
use spektrum_core::film::{FilmLibrary, StockKind};
use spektrum_core::pipeline::Size;

use super::param::{FILTER, NEGATIVE_EXPOSURE, PRINT_EXPOSURE, ParamSpec};
use crate::preview::fit_photo;

/// 胶片对比允许选择的最少/最多款数（UX-05，D-36）。
pub const COMPARE_MIN: usize = 2;
pub const COMPARE_MAX: usize = 6;

/// 主预览区的暗房工作模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Preview,
    TestStrip,
    FilmCompare,
}

/// 试条的步进维度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripDimension {
    NegativeExposure,
    PrintExposure,
    Cyan,
    Magenta,
    Yellow,
}

impl StripDimension {
    pub const ALL: [Self; 5] = [
        Self::NegativeExposure,
        Self::PrintExposure,
        Self::Cyan,
        Self::Magenta,
        Self::Yellow,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::NegativeExposure => "strip-dim-neg-ev",
            Self::PrintExposure => "strip-dim-print-ev",
            Self::Cyan => "strip-dim-cyan",
            Self::Magenta => "strip-dim-magenta",
            Self::Yellow => "strip-dim-yellow",
        }
    }

    pub fn label(self) -> SharedString {
        match self {
            Self::NegativeExposure => t!("inspector.negative_exposure"),
            Self::PrintExposure => t!("inspector.print_exposure"),
            Self::Cyan => t!("inspector.cyan_filter"),
            Self::Magenta => t!("inspector.magenta_filter"),
            Self::Yellow => t!("inspector.yellow_filter"),
        }
        .into()
    }

    pub fn is_exposure(self) -> bool {
        matches!(self, Self::NegativeExposure | Self::PrintExposure)
    }

    pub fn spec(self) -> ParamSpec {
        match self {
            Self::NegativeExposure => NEGATIVE_EXPOSURE,
            Self::PrintExposure => PRINT_EXPOSURE,
            Self::Cyan | Self::Magenta | Self::Yellow => FILTER,
        }
    }

    /// 该维度可选的步进值（共 3 档：细、中、粗）。
    pub fn steps(self) -> [f64; 3] {
        if self.is_exposure() {
            [1.0 / 3.0, 0.5, 1.0]
        } else {
            [5.0, 10.0, 20.0]
        }
    }

    pub fn step_label(self, step_index: usize) -> SharedString {
        if self.is_exposure() {
            match step_index {
                0 => t!("strip.step_third_ev"),
                1 => t!("strip.step_half_ev"),
                _ => t!("strip.step_one_ev"),
            }
        } else {
            match step_index {
                0 => t!("strip.step_5_cc"),
                1 => t!("strip.step_10_cc"),
                _ => t!("strip.step_20_cc"),
            }
        }
        .into()
    }

    pub fn get(self, state: &EditState) -> f64 {
        match self {
            Self::NegativeExposure => state.film.exposure,
            Self::PrintExposure => state.print.exposure,
            Self::Cyan => state.print.cyan,
            Self::Magenta => state.print.magenta,
            Self::Yellow => state.print.yellow,
        }
    }

    pub fn set(self, state: &mut EditState, value: f64) {
        match self {
            Self::NegativeExposure => state.film.exposure = value,
            Self::PrintExposure => state.print.exposure = value,
            Self::Cyan => state.print.cyan = value,
            Self::Magenta => state.print.magenta = value,
            Self::Yellow => state.print.yellow = value,
        }
    }

    pub fn format_value(self, value: f64) -> String {
        let formatted = self.spec().format(value);
        if self.is_exposure() {
            format!("{formatted} EV")
        } else {
            format!("{formatted} CC")
        }
    }
}

/// 试条格数（居中对称）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripCount {
    Five,
    Seven,
}

impl StripCount {
    pub fn half_span(self) -> i32 {
        match self {
            Self::Five => 2,
            Self::Seven => 3,
        }
    }
}

/// 试条的单一格。
#[derive(Clone, Debug)]
pub struct StripVariant {
    pub offset_steps: i32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub value: f64,
    pub is_current: bool,
    pub label: String,
    pub state: EditState,
}

/// 试条的界面选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripConfig {
    pub dimension: StripDimension,
    pub step_index: usize,
    pub count: StripCount,
}

impl Default for StripConfig {
    fn default() -> Self {
        Self {
            dimension: StripDimension::NegativeExposure,
            step_index: 1, // 默认 ±1/2 档
            count: StripCount::Five,
        }
    }
}

/// 生成一组试条变体（以当前编辑状态为中心对称步进，并按控件范围与步长取整）。
pub fn build_strip_variants(base: &EditState, config: StripConfig) -> Vec<StripVariant> {
    let dim = config.dimension;
    let step = dim.steps()[config.step_index.min(2)];
    let spec = dim.spec();
    let center = dim.get(base);
    let half = config.count.half_span();

    (-half..=half)
        .map(|offset| {
            let value = if offset == 0 {
                spec.snap(center)
            } else {
                spec.snap(center + f64::from(offset) * step)
            };
            let mut state = base.clone();
            dim.set(&mut state, value);
            StripVariant {
                offset_steps: offset,
                value,
                is_current: offset == 0,
                label: dim.format_value(value),
                state,
            }
        })
        .collect()
}

/// 胶片对比对象：负片或印放介质。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareTarget {
    Film,
    PrintMedia,
}

/// 胶片对比的单一格。
#[derive(Clone, Debug)]
pub struct CompareVariant {
    pub id: String,
    pub name: String,
    pub kind: StockKind,
    pub is_current: bool,
    pub state: EditState,
}

/// 胶片对比的默认代表负片顺序（兼顾肖像、高饱和、消费级、富士与电影负片）。
const DEFAULT_COMPARE_FILMS: &[&str] = &[
    "kodak-portra-400",
    "kodak-ektar-100",
    "kodak-gold-200",
    "fujicolor-pro-400h",
    "kodak-vision3-250d",
];

/// 按目标类型列出全部可选胶片或印放介质（排序稳定：先组别、后商品名）。
pub fn available_compare_stocks(
    library: &FilmLibrary,
    target: CompareTarget,
) -> Vec<(String, String, StockKind)> {
    let mut list: Vec<(u8, String, String, StockKind)> = library
        .stocks()
        .filter(|stock| match target {
            CompareTarget::Film => stock.kind == StockKind::Negative,
            CompareTarget::PrintMedia => stock.kind.is_print_media(),
        })
        .map(|stock| {
            let group = match stock.kind {
                StockKind::Negative | StockKind::Paper => 0,
                StockKind::PrintFilm => 1,
            };
            (group, stock.id.clone(), stock.name.clone(), stock.kind)
        })
        .collect();
    list.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.1.cmp(&b.1))
    });
    list.into_iter()
        .map(|(_, id, name, kind)| (id, name, kind))
        .collect()
}

/// 生成进入对比模式时的默认选中集合（2–4 款，始终包含当前所用胶片/印放介质）。
pub fn default_compare_selection(
    library: &FilmLibrary,
    current: &EditState,
    target: CompareTarget,
) -> Vec<String> {
    let available = available_compare_stocks(library, target);
    let mut selected = Vec::new();
    let active_id = match target {
        CompareTarget::Film => current.film.stock.as_str(),
        CompareTarget::PrintMedia => current.print.paper.as_str(),
    };
    if available.iter().any(|(id, _, _)| id == active_id) {
        selected.push(active_id.to_string());
    }
    match target {
        CompareTarget::Film => {
            for &id in DEFAULT_COMPARE_FILMS {
                if selected.len() >= 4 {
                    break;
                }
                if available.iter().any(|(avail, _, _)| avail == id)
                    && !selected.iter().any(|s| s == id)
                {
                    selected.push(id.to_string());
                }
            }
            for (id, _, _) in &available {
                if selected.len() >= 4 {
                    break;
                }
                if !selected.iter().any(|s| s == id) {
                    selected.push(id.clone());
                }
            }
        }
        CompareTarget::PrintMedia => {
            for (id, _, _) in &available {
                if selected.len() >= COMPARE_MAX {
                    break;
                }
                if !selected.iter().any(|s| s == id) {
                    selected.push(id.clone());
                }
            }
        }
    }
    selected
}

/// 切换某款胶片/印放介质的勾选状态，保证总数落在 `[COMPARE_MIN, COMPARE_MAX]` 内。
/// 返回选中列表是否发生改变。
pub fn toggle_compare_id(selected: &mut Vec<String>, id: &str) -> bool {
    if let Some(pos) = selected.iter().position(|existing| existing == id) {
        if selected.len() <= COMPARE_MIN {
            return false;
        }
        selected.remove(pos);
        true
    } else {
        if selected.len() >= COMPARE_MAX {
            return false;
        }
        selected.push(id.to_string());
        true
    }
}

/// 按勾选列表生成同屏并排对比变体（其余参数与当前编辑一致）。
pub fn build_compare_variants(
    library: &FilmLibrary,
    base: &EditState,
    target: CompareTarget,
    selected_ids: &[String],
) -> Vec<CompareVariant> {
    let active_id = match target {
        CompareTarget::Film => base.film.stock.as_str(),
        CompareTarget::PrintMedia => base.print.paper.as_str(),
    };
    selected_ids
        .iter()
        .filter_map(|id| {
            let stock = library.get(id)?;
            let mut state = base.clone();
            match target {
                CompareTarget::Film => state.film.stock = stock.id.clone(),
                CompareTarget::PrintMedia => state.print.paper = stock.id.clone(),
            }
            Some(CompareVariant {
                id: stock.id.clone(),
                name: stock.name.clone(),
                kind: stock.kind,
                is_current: stock.id == active_id,
                state,
            })
        })
        .collect()
}

/// 在给定方框内按照片宽高比居中绘制一张缩略图 `RenderImage`。
/// 图集生命周期由外层 `Editor` 在清批/退模式时统一 `window.drop_image` 管理。
pub fn render_thumb_canvas(image: Arc<RenderImage>, photo_size: Size) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let scale = window.scale_factor();
            let viewport = Size::new(
                (bounds.size.width.as_f32() * scale).round().max(1.0) as u32,
                (bounds.size.height.as_f32() * scale).round().max(1.0) as u32,
            );
            let rect = fit_photo(photo_size, viewport);
            let image_bounds = Bounds::new(
                point(
                    bounds.origin.x + px(rect.offset.0 as f32 / scale),
                    bounds.origin.y + px(rect.offset.1 as f32 / scale),
                ),
                size(
                    px(rect.size.width as f32 / scale),
                    px(rect.size.height as f32 / scale),
                ),
            );
            if let Err(error) = window.paint_image(
                bounds,
                image_bounds,
                Corners::default(),
                image.clone(),
                0,
                false,
            ) {
                log::error!("缩略图画进图集失败：{error:#}");
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use spektrum_core::edit::EditState;

    use super::{
        COMPARE_MAX, COMPARE_MIN, CompareTarget, StripConfig, StripCount, StripDimension,
        build_compare_variants, build_strip_variants, default_compare_selection, toggle_compare_id,
    };

    #[test]
    fn strip_variants_step_symmetrically_and_clamp() {
        let mut base = EditState::default();
        base.film.exposure = 4.5;
        let variants = build_strip_variants(
            &base,
            StripConfig {
                dimension: StripDimension::NegativeExposure,
                step_index: 2, // ±1 EV
                count: StripCount::Five,
            },
        );
        assert_eq!(variants.len(), 5);
        assert_eq!(
            variants.iter().map(|v| v.value).collect::<Vec<_>>(),
            vec![2.5, 3.5, 4.5, 5.0, 5.0]
        );
        assert!(variants[2].is_current);
        assert!(!variants[0].is_current);

        // 滤色 7 格 ±10 CC
        let cc = build_strip_variants(
            &EditState::default(),
            StripConfig {
                dimension: StripDimension::Magenta,
                step_index: 1,
                count: StripCount::Seven,
            },
        );
        assert_eq!(cc.len(), 7);
        assert_eq!(
            cc.iter().map(|v| v.value).collect::<Vec<_>>(),
            vec![-30.0, -20.0, -10.0, 0.0, 10.0, 20.0, 30.0]
        );
    }

    #[test]
    fn compare_selection_enforces_two_to_six_bounds() {
        let library = crate::films::load().unwrap();
        let base = EditState::default();

        let mut films = default_compare_selection(&library, &base, CompareTarget::Film);
        assert_eq!(films.len(), 4);
        assert_eq!(films[0], base.film.stock);

        // 最多加到 6 款
        assert!(toggle_compare_id(&mut films, "kodak-portra-160"));
        assert!(toggle_compare_id(&mut films, "kodak-portra-800"));
        assert_eq!(films.len(), COMPARE_MAX);
        assert!(!toggle_compare_id(&mut films, "kodak-ultramax-400"));

        // 最少减到 2 款
        while films.len() > COMPARE_MIN {
            let last = films.last().unwrap().clone();
            assert!(toggle_compare_id(&mut films, &last));
        }
        let first = films[0].clone();
        assert!(!toggle_compare_id(&mut films, &first));
        assert_eq!(films.len(), COMPARE_MIN);

        let variants = build_compare_variants(&library, &base, CompareTarget::Film, &films);
        assert_eq!(variants.len(), 2);
        assert!(variants[0].is_current);

        // 印放介质包含 2 款相纸 + 2383 共 3 款
        let media = default_compare_selection(&library, &base, CompareTarget::PrintMedia);
        assert_eq!(media.len(), 3);
        assert!(media.iter().any(|id| id == "kodak-vision-2383"));
    }
}
