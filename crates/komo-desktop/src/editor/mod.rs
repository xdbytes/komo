//! 编辑器：主窗口的工业机械仪器暗房工作台（规格见 `docs/design/desktop-ui.md`）。
//!
//! - 一体式金属顶栏（`TitleBar`）：左区面板折叠开关与品牌微标，右区打开、撤销/重做、银白/暗钛快切、设置与实心主导出键。
//! - 左侧胶片工坊面板（可折叠，⌘B / Ctrl+B）：按厂商分组的负片与相纸实时 GPU 缩略图实体卡片选区。
//! - 中间深炭光学观片舱：等高 36 px 页头、后台导出进度条，以及阳极氧化深炭观片框包裹的 100% 不透明中性画布（支持拖入打开）。
//! - 右侧参数工坊面板（SIM-03，D-29、D-35、D-36、D-43）：等高页头（拷贝/粘贴/全部复位），主体为
//!   深凹槽直方图示波窗、「负片」「影调与色彩」「边框」「印放」四个 CNC 刻槽分组与精密机械推子滑块。
//! - 底部照片条面板（Filmstrip，可折叠，⌘⇧B / Ctrl+Shift+B）：目录导航与横向异步缩略图选片条。
//!
//! 参数的值归编辑器（[`Document`] 里的撤销历史，UX-03）：拖动滑块时拿临时值去渲染
//! （`Phase::Interactive`），松手才记一步，发补全请求（`Phase::Settled`）。
//! 参数自动存进照片的附属文件（UX-07，`crate::sidecar`）。

mod about;
mod browser;
mod document;
mod export_dialog;
mod filmstrip;
mod param;
mod settings_page;
mod stock;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogClose, DialogFooter};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use komo_core::composition::{AspectPreset, Composition};
use komo_core::edit::{
    self, BorderStyle, DateStamp, DateStampMode, EditState, FileError, Grain, GrainRoughness,
    GrainSize, PaperBorderTone, Vignette,
};
use komo_core::export_encode::ExportSpace;
use komo_core::film::{
    BwFilter, DirectScanProfile, FilmLibrary, PrintSurface, StockKind, is_direct_scan_id,
};
use komo_core::schedule::{Phase, RequestClock};
use rust_i18n::t;

use crate::assets::{brand_icon_large, brand_icon_small, studio_icon};
use crate::export::{self, ExportFormat, ExportOutcome, ExportProgress, ExportRequest};
use crate::photo::{ColorSource, ImportError, Photo};
use crate::preview::{
    CropOverlayChanged, FrameReceiver, HistogramUpdated, PreviewPane, PreviewRenderer,
    ThumbnailBatch, ThumbnailReceiver, ThumbnailRenderer, ZoomChanged, ZoomMode,
    compute_auto_exposure,
};
use crate::settings::{
    AppSettings, AppearanceMode, StageMatTone, load_last_export_dir, save_last_export_dir,
};
use crate::sidecar::{LoadError, Sidecar, Target};
use crate::theme::{
    self, FILM_PANEL_WIDTH_REMS, FILMSTRIP_HEIGHT_REMS, INSPECTOR_WIDTH_REMS,
    PANE_HEADER_HEIGHT_REMS, SHELL_GAP_REMS, StudioTokens, TITLEBAR_HEIGHT_REMS,
};
use crate::ui::{
    BorderStyleThumbnail, CurveEvent, HistogramPanel, InstrumentDivider, InstrumentStyleExt as _,
    InstrumentSurface, InstrumentTier, PaneHeader, PanelSection, PillSwitch, ToneCurvePanel,
};
use browser::{
    BrowserEntry, FilmstripSort, entries_from_paths, folder_display_name, photo_format_tag,
    scan_directory, visible_entry_indices,
};
use document::Document;
use export_dialog::{ExportDialogState, ensure_extension, suggested_filename};
use filmstrip::{FilmstripThumb, RecentFiles, load_filmstrip_thumbnail};
#[cfg(feature = "bench")]
pub use param::slider_scalar;
use param::{FilterAccent, ParamControl, ParamEvent, ParamLayout, ParamSpec, STRAIGHTEN};
use settings_page::{SettingsPage, SettingsPageEvent};
use stock::{
    StockGallery, StockTile, render_stock_thumb, render_thumb_tile_canvas, tile_aspect,
    tile_fits_photo,
};

/// 左侧胶片缩略图网格单格长边渲染尺寸（物理像素，2× 视网膜屏下清晰且整批 15 张 < 80 ms）。
const GALLERY_THUMB_MAX_SIDE: u32 = 180;

/// 适应视口模式下照片四周的暗房装裱呼吸留白（逻辑像素；`--bench` 模式下归 0）。
const STAGE_FIT_PADDING_PX: f32 = 18.0;

actions!(
    komo,
    [
        About,
        OpenWebsite,
        OpenSettings,
        ToggleSidebar,
        ToggleFilmstrip,
        ToggleInspector,
        Open,
        Export,
        Undo,
        Redo,
        CopySettings,
        PasteSettings,
        ToggleCrop,
        ResetAll,
        PrevPhoto,
        NextPhoto,
        ZoomFit,
        ToggleZoom,
        ZoomIn,
        ZoomOut,
        ToggleAllPanels
    ]
);

/// 左侧胶片工坊的分类标签：彩负、正片、黑白。相纸不单列，跟在支持印放的标签里
/// （彩负下是彩色相纸与底片直扫，黑白下是黑白相纸；正片直扫没有相纸）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StockFilter {
    #[default]
    Negative,
    Reversal,
    Bw,
}

/// 右侧参数工坊的四个固定工作页（UX-09 / D-47）。
/// 切页仅更新界面状态，不触发渲染请求、不写入 `.komo`、不产生撤销记录。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum InspectorTab {
    #[default]
    Adjust = 0,
    Curve = 1,
    Print = 2,
    Border = 3,
}

impl InspectorTab {
    const ALL: [Self; 4] = [Self::Adjust, Self::Curve, Self::Print, Self::Border];

    fn label(self) -> SharedString {
        match self {
            Self::Adjust => t!("inspector.page_adjust"),
            Self::Curve => t!("inspector.page_curve"),
            Self::Print => t!("inspector.page_print"),
            Self::Border => t!("inspector.page_border"),
        }
        .into()
    }

    /// 按当前胶片工艺解析有效工作页：彩色正片不支持印放，若此前停留在印放页则回到调整页（UX-09）。
    fn resolve_for_stock(self, is_reversal: bool) -> Self {
        if is_reversal && self == Self::Print {
            Self::Adjust
        } else {
            self
        }
    }
}

/// 基准测试能拖的滑块（`--features bench`；拖哪个决定负片缓存和光晕低频图命中与否，D-21、D-43）。
#[cfg_attr(not(feature = "bench"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchSlider {
    NegativeExposure,
    PrintExposure,
    Temperature,
    Halation,
    Highlights,
}

impl BenchSlider {
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    fn param(self) -> Param {
        match self {
            Self::NegativeExposure => Param::NegativeExposure,
            Self::PrintExposure => Param::PrintExposure,
            Self::Temperature => Param::Temperature,
            Self::Halation => Param::Halation,
            Self::Highlights => Param::Highlights,
        }
    }
}

/// 面板上的数值参数（SIM-03，D-29、D-35、D-43；范围和单位见胶片模型规格第 1.5、13.2、19、27 节）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
    NegativeExposure,
    /// 入片前色温（第 27.1 节）：冷—暖，黑白负片隐藏。
    Temperature,
    /// 入片前色调（第 27.1 节）：偏绿—偏品，黑白负片隐藏。
    Tint,
    Halation,
    /// 「影调与色彩」节（第 27.2、27.3 节）：反差、色彩、色彩深度黑白负片隐藏，高光、阴影各模式都有。
    Contrast,
    Highlights,
    Shadows,
    Saturation,
    ColorDepth,
    PrintExposure,
    Cyan,
    Magenta,
    Yellow,
    /// 黑白相纸的反差号数（第 22.7 节）。
    BwGrade,
    /// 胶片边框宽度倍率（`docs/specs/border.md`）。
    BorderWidth,
}

impl Param {
    /// 按面板从上到下的顺序。
    const ALL: [Self; 15] = [
        Self::NegativeExposure,
        Self::Temperature,
        Self::Tint,
        Self::Halation,
        Self::Contrast,
        Self::Highlights,
        Self::Shadows,
        Self::Saturation,
        Self::ColorDepth,
        Self::PrintExposure,
        Self::Cyan,
        Self::Magenta,
        Self::Yellow,
        Self::BwGrade,
        Self::BorderWidth,
    ];

    fn spec(self) -> ParamSpec {
        match self {
            Self::NegativeExposure => param::NEGATIVE_EXPOSURE,
            Self::Temperature | Self::Tint => param::WB,
            Self::Halation => param::HALATION,
            Self::Contrast | Self::Highlights | Self::Shadows | Self::Saturation => param::TONE,
            Self::ColorDepth => param::COLOR_DEPTH,
            Self::PrintExposure => param::PRINT_EXPOSURE,
            Self::Cyan | Self::Magenta | Self::Yellow => param::FILTER,
            Self::BwGrade => param::GRADE,
            Self::BorderWidth => param::BORDER_WIDTH,
        }
    }

    /// 面板上显示的名字：写清“负片曝光 / 印放曝光”全称。
    fn label(self) -> SharedString {
        match self {
            Self::NegativeExposure => t!("inspector.negative_exposure"),
            Self::Temperature => t!("inspector.temperature"),
            Self::Tint => t!("inspector.tint"),
            Self::Halation => t!("inspector.halation"),
            Self::Contrast => t!("inspector.contrast"),
            Self::Highlights => t!("inspector.highlights"),
            Self::Shadows => t!("inspector.shadows"),
            Self::Saturation => t!("inspector.saturation"),
            Self::ColorDepth => t!("inspector.color_depth"),
            Self::PrintExposure => t!("inspector.print_exposure"),
            Self::Cyan => t!("inspector.cyan"),
            Self::Magenta => t!("inspector.magenta"),
            Self::Yellow => t!("inspector.yellow"),
            Self::BwGrade => t!("inspector.bw_grade"),
            Self::BorderWidth => t!("inspector.border_width"),
        }
        .into()
    }

    /// 读屏软件念的名字：脱离了所在的一节也说得清。
    fn accessibility_label(self) -> SharedString {
        match self {
            Self::NegativeExposure => t!("inspector.negative_exposure"),
            Self::Temperature => t!("inspector.temperature_full"),
            Self::Tint => t!("inspector.tint_full"),
            Self::Halation => t!("inspector.halation_strength"),
            Self::Contrast => t!("inspector.contrast_full"),
            Self::Highlights => t!("inspector.highlights_full"),
            Self::Shadows => t!("inspector.shadows_full"),
            Self::Saturation => t!("inspector.saturation_full"),
            Self::ColorDepth => t!("inspector.color_depth_full"),
            Self::PrintExposure => t!("inspector.print_exposure"),
            Self::Cyan => t!("inspector.cyan_filter"),
            Self::Magenta => t!("inspector.magenta_filter"),
            Self::Yellow => t!("inspector.yellow_filter"),
            Self::BwGrade => t!("inspector.bw_grade_full"),
            Self::BorderWidth => t!("inspector.border_width_full"),
        }
        .into()
    }

    /// 控件上跟语言有关的说明文字（悬停说明、滑块两端提示、自动测光按钮）。切换界面语言时重新取一遍。
    fn texts(self) -> ParamTexts {
        let hints = |left: Cow<'static, str>, right: Cow<'static, str>| {
            Some((SharedString::from(left), SharedString::from(right)))
        };
        let (tooltip, hints) = match self {
            Self::NegativeExposure => (t!("inspector.reset_hint"), None),
            Self::PrintExposure => (
                t!("inspector.print_exposure_tooltip"),
                hints(t!("inspector.print_lighter"), t!("inspector.print_darker")),
            ),
            Self::Cyan => (
                t!("inspector.reset_hint"),
                hints(
                    t!("inspector.filter_more_cyan"),
                    t!("inspector.filter_more_red"),
                ),
            ),
            Self::Magenta => (
                t!("inspector.reset_hint"),
                hints(
                    t!("inspector.filter_more_magenta"),
                    t!("inspector.filter_more_green"),
                ),
            ),
            Self::Yellow => (
                t!("inspector.reset_hint"),
                hints(
                    t!("inspector.filter_more_yellow"),
                    t!("inspector.filter_more_blue"),
                ),
            ),
            Self::BwGrade => (
                t!("inspector.bw_grade_tooltip"),
                hints(t!("inspector.grade_soft"), t!("inspector.grade_hard")),
            ),
            Self::Temperature => (
                t!("inspector.temperature_tooltip"),
                hints(t!("inspector.temp_cool"), t!("inspector.temp_warm")),
            ),
            Self::Tint => (
                t!("inspector.tint_tooltip"),
                hints(t!("inspector.tint_green"), t!("inspector.tint_magenta")),
            ),
            Self::Halation => (t!("inspector.halation_tooltip"), None),
            Self::Contrast => (
                t!("inspector.contrast_tooltip"),
                hints(t!("inspector.contrast_soft"), t!("inspector.contrast_hard")),
            ),
            Self::Highlights => (
                t!("inspector.highlights_tooltip"),
                hints(
                    t!("inspector.highlights_lower"),
                    t!("inspector.highlights_raise"),
                ),
            ),
            Self::Shadows => (
                t!("inspector.shadows_tooltip"),
                hints(t!("inspector.shadows_deepen"), t!("inspector.shadows_lift")),
            ),
            Self::Saturation => (
                t!("inspector.saturation_tooltip"),
                hints(
                    t!("inspector.saturation_less"),
                    t!("inspector.saturation_more"),
                ),
            ),
            Self::ColorDepth => (t!("inspector.color_depth_tooltip"), None),
            Self::BorderWidth => (
                t!("inspector.border_width_tooltip"),
                hints(t!("inspector.border_narrow"), t!("inspector.border_wide")),
            ),
        };
        ParamTexts {
            label: self.label(),
            accessibility_label: self.accessibility_label(),
            tooltip: tooltip.into(),
            hints,
        }
    }

    fn get(self, state: &EditState) -> f64 {
        match self {
            Self::NegativeExposure => state.film.exposure,
            Self::Temperature => state.film.temperature,
            Self::Tint => state.film.tint,
            Self::Halation => state.film.halation,
            Self::Contrast => state.tone.contrast,
            Self::Highlights => state.tone.highlights,
            Self::Shadows => state.tone.shadows,
            Self::Saturation => state.tone.saturation,
            Self::ColorDepth => state.tone.color_depth,
            Self::PrintExposure => state.print.exposure,
            Self::Cyan => state.print.cyan,
            Self::Magenta => state.print.magenta,
            Self::Yellow => state.print.yellow,
            Self::BwGrade => state.print.bw_grade,
            Self::BorderWidth => state.border.width,
        }
    }

    fn set(self, state: &mut EditState, value: f64) {
        let field = match self {
            Self::NegativeExposure => &mut state.film.exposure,
            Self::Temperature => &mut state.film.temperature,
            Self::Tint => &mut state.film.tint,
            Self::Halation => &mut state.film.halation,
            Self::Contrast => &mut state.tone.contrast,
            Self::Highlights => &mut state.tone.highlights,
            Self::Shadows => &mut state.tone.shadows,
            Self::Saturation => &mut state.tone.saturation,
            Self::ColorDepth => &mut state.tone.color_depth,
            Self::PrintExposure => &mut state.print.exposure,
            Self::Cyan => &mut state.print.cyan,
            Self::Magenta => &mut state.print.magenta,
            Self::Yellow => &mut state.print.yellow,
            Self::BwGrade => &mut state.print.bw_grade,
            Self::BorderWidth => &mut state.border.width,
        };
        *field = value;
    }
}

/// 一个参数控件上随界面语言变的文字。
struct ParamTexts {
    label: SharedString,
    accessibility_label: SharedString,
    tooltip: SharedString,
    hints: Option<(SharedString, SharedString)>,
}

impl ParamTexts {
    fn apply(self, ctrl: &mut ParamControl) {
        ctrl.set_texts(
            self.label,
            self.accessibility_label,
            self.tooltip,
            self.hints,
        );
    }
}

/// 后台分块导出的运行态（不阻塞主预览，OUT-01）。
struct ActiveExport {
    file_name: SharedString,
    progress: Option<ExportProgress>,
    cancel_clock: RequestClock,
    _task: Task<()>,
}

enum ExportEvent {
    Progress(ExportProgress),
    Finished(Result<ExportOutcome, String>),
}

/// 单次无损裁剪与构图交互会话：持有进入前状态快照与草稿，确认时一次性记为单条撤销记录，
/// 取消时无损还原进入前的完整编辑状态（EDIT-01）。
struct CropSession {
    entry_state: EditState,
    draft: EditState,
    restore_inspector_closed: bool,
}

pub struct Editor {
    focus_handle: FocusHandle,
    document: Option<Document>,
    /// 正在打开（解码）的文件。
    opening: Option<PathBuf>,
    /// 原图宽高的上限（GPU 纹理上限），超过就打不开。
    max_photo_dimension: u32,
    preview: Entity<PreviewPane>,
    /// 独立轻量直方图实体：新帧到达只重绘自身，不触发整个编辑器重排。
    histogram: Entity<HistogramPanel>,
    /// 独立四通道曲线实体：与直方图同步刷新背景，拖动时直接命中负片缓存。
    curve_panel: Entity<ToneCurvePanel>,
    /// 数值参数的控件，按 [`Param::ALL`] 的顺序。
    params: Vec<(Param, Entity<ParamControl>)>,
    /// 裁剪模式专用的水平校正滑块与等宽角度框（±45°，0.1° 步进，复用精密推子控件）。
    straighten_control: Entity<ParamControl>,
    /// 当前活跃的裁剪交互会话；`None` 表示处于常规暗房调色模式。
    crop_session: Option<CropSession>,
    /// 按厂商分组的负片与印放介质缩略图目录（左侧胶片工坊）。
    stock_gallery: StockGallery,
    /// 全部胶片包。
    library: Arc<FilmLibrary>,
    /// 左侧胶片/印放介质实时缩略图渲染器与缓存槽位。
    thumb_renderer: ThumbnailRenderer,
    thumb_batch_id: u64,
    thumb_images: Vec<Option<Arc<RenderImage>>>,
    /// 胶片栏收起期间参数变过，展开时要补一批缩略图。
    thumbs_stale: bool,
    /// 底部照片条异步小缩略图缓存（路径 → BGRA `RenderImage`）。
    filmstrip_thumbs: HashMap<PathBuf, FilmstripThumb>,
    filmstrip_thumb_batch: u64,
    /// 换批、切目录或切换照片时暂存待 `window.drop_image` 释放的图集图片，防止显存图集泄漏。
    stale_thumb_images: Vec<Arc<RenderImage>>,
    /// 导出对话框保留的选项状态与后台导出任务（OUT-01）。
    export_options: Entity<ExportDialogState>,
    active_export: Option<ActiveExport>,
    /// 预览区固定为这个物理像素尺寸（基准测试用）；`None` 时预览区填满剩下的地方。
    fixed_preview: Option<(u32, u32)>,
    /// 左侧胶片栏与底部照片条展开状态。
    sidebar_open: bool,
    inspector_open: bool,
    filmstrip_open: bool,
    /// 按 `Tab` 沉浸收起面板前的显隐状态备份。
    panels_before_tab: Option<(bool, bool)>,
    /// 按 `Shift+Tab` 收起全部三块工作面板前的显隐状态备份。
    panels_before_shift_tab: Option<(bool, bool, bool)>,
    /// 是否正在通过键盘 `\` 按住查看原图。
    backslash_original: bool,
    /// 是否通过 `Y` 键锁定了原图对比视图。
    original_locked: bool,
    /// 左侧胶片工坊当前分类筛选。
    stock_filter: StockFilter,
    /// 上次渲染时当前胶片所属的标签：胶片类别变了（打开照片、撤销、粘贴参数）就跟着切过去。
    stock_filter_seen: Option<StockFilter>,
    /// 右侧参数工坊当前固定工作页与四页独立滚动句柄（切页及裁剪返回时保持各自位置，UX-09）。
    inspector_tab: InspectorTab,
    inspector_scrolls: [ScrollHandle; 4],
    /// 观片舱按需照片信息 / EXIF 详情浮层开关（切图或进入裁剪时自动收起，UX-09）。
    photo_info_open: bool,
    /// 底部纯粹横向照片条的滚动句柄、来源目录与条目数据。
    filmstrip_scroll: ScrollHandle,
    browser_dir: Option<PathBuf>,
    browser_entries: Vec<BrowserEntry>,
    browser_error: Option<String>,
    /// 当前照片条是否由用户多选/多文件拖入构成的独立队列（为 true 时打开队列内照片不覆写为父目录）。
    filmstrip_is_queue: bool,
    filmstrip_sort: FilmstripSort,
    dedup_raw_jpg: bool,
    /// 上次导出选定的目录（跨次记忆，避免连续导出反复回根目录翻找）。
    last_export_dir: Option<PathBuf>,
    /// 最近打开照片列表（`<用户目录>/recent.txt`）。
    recent_files: RecentFiles,
    /// 应用通用设置弹窗的视图实体（顶栏设置按钮与 ⌘, / Ctrl+, 均可呼出）。
    settings_page: Entity<SettingsPage>,
    _prompt: Option<Task<()>>,
    _folder_prompt: Option<Task<()>>,
    _export_prompt: Option<Task<()>>,
    _decode: Option<Task<()>>,
    auto_exposure_task: Option<Task<()>>,
    _thumb_dispatch: Option<Task<()>>,
    _thumb_receive: Task<()>,
    _filmstrip_thumb_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        renderer: PreviewRenderer,
        frames: FrameReceiver,
        thumb_renderer: ThumbnailRenderer,
        thumb_rx: ThumbnailReceiver,
        library: Arc<FilmLibrary>,
        max_photo_dimension: u32,
        fixed_preview: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let preview = cx.new(|cx| {
            let mut pane = PreviewPane::new(renderer, frames, cx);
            if fixed_preview.is_none() {
                pane.set_fit_padding(STAGE_FIT_PADDING_PX);
            }
            pane
        });
        let histogram = cx.new(|_| HistogramPanel::new());
        let curve_panel = cx.new(|_| ToneCurvePanel::new());
        let histogram_sub = histogram.clone();
        let curve_sub = curve_panel.clone();
        let mut subscriptions = vec![
            window.observe_window_appearance(|window, cx| {
                theme::sync_with_window(window, cx);
            }),
            cx.subscribe(&preview, |_, _, _: &ZoomChanged, cx| cx.notify()),
            cx.subscribe(&preview, |this, _, event: &CropOverlayChanged, cx| {
                this.on_crop_overlay_changed(event.0, cx);
            }),
            cx.subscribe(&preview, move |_, _, event: &HistogramUpdated, cx| {
                histogram_sub.update(cx, |panel, cx| panel.set_data(event.0.clone(), cx));
                curve_sub.update(cx, |panel, cx| panel.set_histogram(event.0.clone(), cx));
            }),
            cx.subscribe_in(
                &curve_panel,
                window,
                |this, _, event: &CurveEvent, window, cx| this.on_curve(event.clone(), window, cx),
            ),
        ];
        let params = Param::ALL
            .into_iter()
            .map(|param| {
                let control = cx.new(|cx| {
                    let ctrl = ParamControl::new(
                        param.spec(),
                        param.label(),
                        param.accessibility_label(),
                        window,
                        cx,
                    );
                    let layout = match param {
                        Param::NegativeExposure | Param::PrintExposure => ParamLayout::FullWidth,
                        _ => ParamLayout::Inline,
                    };
                    let ctrl = ctrl.with_layout(layout);
                    let ctrl = match param {
                        Param::Cyan => ctrl.with_accent(FilterAccent::Cyan),
                        Param::Magenta => ctrl.with_accent(FilterAccent::Magenta),
                        Param::Yellow => ctrl.with_accent(FilterAccent::Yellow),
                        _ => ctrl,
                    };
                    let mut ctrl = ctrl;
                    param.texts().apply(&mut ctrl);
                    ctrl
                });
                subscriptions.push(cx.subscribe_in(
                    &control,
                    window,
                    move |this, _, event: &ParamEvent, window, cx| {
                        this.on_param(param, *event, window, cx)
                    },
                ));
                (param, control)
            })
            .collect();

        let straighten_control = cx.new(|cx| {
            let mut ctrl = ParamControl::new(
                STRAIGHTEN,
                t!("crop.straighten_label").into(),
                t!("crop.straighten_section").into(),
                window,
                cx,
            );
            ctrl.set_texts(
                t!("crop.straighten_label").into(),
                t!("crop.straighten_section").into(),
                t!("crop.straighten_tooltip").into(),
                Some((
                    t!("crop.straighten_left").into(),
                    t!("crop.straighten_right").into(),
                )),
            );
            ctrl
        });
        subscriptions.push(cx.subscribe_in(
            &straighten_control,
            window,
            |this, _, event: &ParamEvent, window, cx| {
                this.on_straighten_param(*event, window, cx);
            },
        ));

        let stock_gallery = StockGallery::from_library(&library);
        let initial_thumb_count = stock_gallery.total_tiles;

        let export_options = cx.new(|cx| {
            let settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
            ExportDialogState::new(&settings, cx)
        });
        let settings_page = cx.new(|cx| SettingsPage::new(window, cx));
        subscriptions.push(cx.subscribe_in(
            &settings_page,
            window,
            |this, _, event: &SettingsPageEvent, window, cx| match *event {
                SettingsPageEvent::OpenAbout => this.open_about(window, cx),
                SettingsPageEvent::LanguageChanged => this.relocalize(cx),
            },
        ));
        let app_settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        let initial_sidebar = fixed_preview.is_none() && app_settings.sidebar_visible;
        // 固定预览尺寸（基准测试）时右栏必须在：拖的就是里面的滑块。
        let initial_inspector = fixed_preview.is_some() || app_settings.inspector_visible;
        let initial_filmstrip = fixed_preview.is_none() && app_settings.filmstrip_visible;
        let filmstrip_sort = if app_settings.filmstrip_sort_by_time {
            FilmstripSort::Time
        } else {
            FilmstripSort::Name
        };
        let dedup_raw_jpg = app_settings.dedup_raw_jpg;
        let last_export_dir = load_last_export_dir();
        let recent_files = RecentFiles::load();

        let thumb_receive = cx.spawn(async move |this, cx| {
            while let Some(ready) = thumb_rx.next().await {
                let accepted = this.update(cx, |editor, cx| {
                    if ready.batch_id != editor.thumb_batch_id {
                        editor.stale_thumb_images.push(ready.image);
                        return;
                    }
                    if let Some(slot) = editor.thumb_images.get_mut(ready.index) {
                        if let Some(prev) = slot.replace(ready.image) {
                            editor.stale_thumb_images.push(prev);
                        }
                        cx.notify();
                    } else {
                        editor.stale_thumb_images.push(ready.image);
                    }
                });
                if accepted.is_err() {
                    break;
                }
            }
        });

        focus_handle.focus(window, cx);
        window.set_window_title("Komo");
        Self {
            focus_handle,
            document: None,
            opening: None,
            library,
            max_photo_dimension,
            preview,
            histogram,
            curve_panel,
            params,
            straighten_control,
            crop_session: None,
            stock_gallery,
            thumb_renderer,
            thumb_batch_id: 0,
            thumb_images: vec![None; initial_thumb_count],
            thumbs_stale: false,
            filmstrip_thumbs: HashMap::new(),
            filmstrip_thumb_batch: 0,
            stale_thumb_images: Vec::new(),
            export_options,
            active_export: None,
            fixed_preview,
            sidebar_open: initial_sidebar,
            inspector_open: initial_inspector,
            filmstrip_open: initial_filmstrip,
            panels_before_tab: None,
            panels_before_shift_tab: None,
            backslash_original: false,
            original_locked: false,
            stock_filter: StockFilter::Negative,
            stock_filter_seen: None,
            inspector_tab: InspectorTab::Adjust,
            inspector_scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            photo_info_open: false,
            filmstrip_scroll: ScrollHandle::new(),
            browser_dir: None,
            browser_entries: Vec::new(),
            browser_error: None,
            filmstrip_is_queue: false,
            filmstrip_sort,
            dedup_raw_jpg,
            last_export_dir,
            recent_files,
            settings_page,
            _prompt: None,
            _folder_prompt: None,
            _export_prompt: None,
            _decode: None,
            auto_exposure_task: None,
            _thumb_dispatch: None,
            _thumb_receive: thumb_receive,
            _filmstrip_thumb_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn control(&self, param: Param) -> &Entity<ParamControl> {
        &self
            .params
            .iter()
            .find(|(p, _)| *p == param)
            .expect("每个参数都有控件")
            .1
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn preview(&self) -> &Entity<PreviewPane> {
        &self.preview
    }

    /// 基准测试拖的滑块（`--target`：负片曝光、印放曝光、色温、光晕、高光）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn bench_slider(
        &self,
        target: BenchSlider,
        cx: &App,
    ) -> Entity<gpui_kit::component::slider::SliderState> {
        self.control(target.param()).read(cx).slider().clone()
    }

    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn bench_slider_bounds(&self, target: BenchSlider, cx: &App) -> Option<Bounds<Pixels>> {
        self.control(target.param()).read(cx).slider_bounds()
    }

    /// 基准测试启动前切到目标滑块所在工作页，确保可被合成鼠标拖动命中。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn prepare_bench_target(&mut self, target: BenchSlider, cx: &mut Context<Self>) {
        match target {
            BenchSlider::PrintExposure => {
                self.inspector_tab = InspectorTab::Print;
            }
            BenchSlider::Halation
            | BenchSlider::NegativeExposure
            | BenchSlider::Temperature
            | BenchSlider::Highlights => {
                self.inspector_tab = InspectorTab::Adjust;
            }
        }
        cx.notify();
    }

    /// 打开「关于 Komo」弹窗（SIM-06）。
    pub fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        about::open_about_dialog(self.library.clone(), window, cx);
    }

    /// 用系统默认浏览器打开 Komo 官网（`komocam.com`）。
    pub fn open_website(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(crate::locale::website_url());
    }

    /// 界面语言切换后：重建菜单，换掉缓存在参数控件里的文字，再重画全部窗口。
    /// 其余文字都在 `render` 里现取，重画就会换。
    fn relocalize(&mut self, cx: &mut Context<Self>) {
        crate::app::set_app_menus(cx);
        for (param, control) in &self.params {
            let texts = param.texts();
            control.update(cx, |ctrl, cx| {
                texts.apply(ctrl);
                cx.notify();
            });
        }
        self.straighten_control.update(cx, |ctrl, cx| {
            ctrl.set_texts(
                t!("crop.straighten_label").into(),
                t!("crop.straighten_section").into(),
                t!("crop.straighten_tooltip").into(),
                Some((
                    t!("crop.straighten_left").into(),
                    t!("crop.straighten_right").into(),
                )),
            );
            cx.notify();
        });
        if let Some(state) = self.document.as_ref().map(|doc| doc.state().clone()) {
            self.sync_stock_mode(&state, cx);
        }
        cx.refresh_windows();
    }

    /// 展开或折叠左侧胶片工坊栏（⌘B / Ctrl+B），并持久化偏好。
    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        self.refresh_stale_thumbnails(cx);
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.sidebar_visible = self.sidebar_open;
        cx.set_global(settings);
        settings.save();
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    /// 展开或折叠底部照片条（⌘⇧B / Ctrl+Shift+B），并持久化偏好。
    pub fn toggle_filmstrip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        self.filmstrip_open = !self.filmstrip_open;
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.filmstrip_visible = self.filmstrip_open;
        cx.set_global(settings);
        settings.save();
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    /// 展开或折叠右侧参数工坊栏（⌥⌘B / Ctrl+Alt+B），并持久化偏好。
    pub fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        self.inspector_open = !self.inspector_open;
        if !self.inspector_open {
            // 右栏里的数值框可能正有焦点；收起后把焦点还给主窗口，快捷键才继续有效。
            self.focus_handle.focus(window, cx);
        }
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.inspector_visible = self.inspector_open;
        cx.set_global(settings);
        settings.save();
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    /// 按 `Tab` 一键收起/恢复左侧胶片栏与底部照片条，供小屏或全览调参使用。
    fn toggle_panels_tab(&mut self, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        // 和 Web 端同一套规则：左栏或照片条有一个开着就全部收起并记下原样；都收着时恢复记下的样子
        // （没记过就两个都打开）。
        if self.sidebar_open || self.filmstrip_open {
            self.panels_before_tab = Some((self.sidebar_open, self.filmstrip_open));
            self.sidebar_open = false;
            self.filmstrip_open = false;
        } else {
            let (prev_sidebar, prev_filmstrip) = self.panels_before_tab.unwrap_or((true, true));
            self.sidebar_open = prev_sidebar;
            self.filmstrip_open = prev_filmstrip;
        }
        self.refresh_stale_thumbnails(cx);
        cx.notify();
    }

    /// 按 `Shift+Tab` 一键收起/恢复全部三块工作面板（左栏 + 底条 + 右栏），进入纯净审片模式。
    pub fn toggle_all_panels_shift_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        if self.sidebar_open || self.filmstrip_open || self.inspector_open {
            self.panels_before_shift_tab =
                Some((self.sidebar_open, self.filmstrip_open, self.inspector_open));
            self.sidebar_open = false;
            self.filmstrip_open = false;
            self.inspector_open = false;
            self.focus_handle.focus(window, cx);
        } else {
            let (s, f, i) = self.panels_before_shift_tab.unwrap_or((true, true, true));
            self.sidebar_open = s;
            self.filmstrip_open = f;
            self.inspector_open = i;
        }
        self.refresh_stale_thumbnails(cx);
        cx.notify();
    }

    /// 按 `Y` 键锁定/解除原图对比（与 `\` 按住瞬时对比并存；裁剪模式下忽略）。
    fn toggle_original_lock(&mut self, cx: &mut Context<Self>) {
        if self.document.is_none() || self.crop_session.is_some() {
            return;
        }
        self.original_locked = !self.original_locked;
        self.backslash_original = false;
        let show = self.original_locked;
        self.preview
            .update(cx, |pane, cx| pane.set_show_original(show, cx));
        cx.notify();
    }

    /// 在观片舱页头一键循环切换照片衬底明暗（暗房深炭 → 18% 中灰 → 纯粹深黑）。
    fn cycle_stage_mat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.stage_mat = settings.stage_mat.next();
        theme::apply_settings(settings, window, cx);
        settings.save();
        let backdrop = StudioTokens::of(cx).stage_surface;
        self.preview
            .update(cx, |pane, cx| pane.set_crop_backdrop(backdrop, cx));
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    /// 顶栏快捷切换银白浅色（Silver）↔ 暗钛深色（Titanium）双主题，实时联动设置页并持久化。
    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.appearance = if cx.theme().is_dark() {
            AppearanceMode::Light
        } else {
            AppearanceMode::Dark
        };
        theme::apply_settings(settings, window, cx);
        settings.save();
        let backdrop = StudioTokens::of(cx).stage_surface;
        self.preview
            .update(cx, |pane, cx| pane.set_crop_backdrop(backdrop, cx));
        self.settings_page
            .update(cx, |page, cx| page.sync_from_global(window, cx));
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 无损裁剪与单张构图模式（EDIT-01，D-46）
    // -----------------------------------------------------------------------

    /// 当前是否有任意参数或水平校正数值框处于文本焦点，避免单键与 Enter/Esc 抢占输入。
    fn any_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        if self
            .straighten_control
            .read(cx)
            .is_input_focused(window, cx)
        {
            return true;
        }
        self.params
            .iter()
            .any(|(_, ctrl)| ctrl.read(cx).is_input_focused(window, cx))
    }

    /// 切换裁剪与构图模式（`C` 键、观片舱页头按钮或菜单）：
    /// 未进入时进入；已在裁剪模式且有未提交改动时确认应用，无改动时直接退出。
    pub fn toggle_crop_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        if let Some(session) = &self.crop_session {
            if session.draft.composition != session.entry_state.composition {
                self.confirm_crop(window, cx);
            } else {
                self.cancel_crop(window, cx);
            }
        } else {
            self.enter_crop_mode(window, cx);
        }
    }

    fn enter_crop_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        if self.crop_session.is_some() {
            return;
        }
        let entry_state = document.state().clone();
        let draft = entry_state.clone();
        self.backslash_original = false;
        self.original_locked = false;
        self.photo_info_open = false;

        let restore_inspector_closed = !self.inspector_open;
        if !self.inspector_open {
            self.inspector_open = true;
        }
        let straighten = draft.composition.straighten_degrees;
        self.straighten_control.update(cx, |ctrl, cx| {
            ctrl.set_disabled(false, cx);
            ctrl.set_value(straighten, window, cx);
        });
        let backdrop = StudioTokens::of(cx).stage_surface;
        self.crop_session = Some(CropSession {
            entry_state,
            draft: draft.clone(),
            restore_inspector_closed,
        });
        self.preview
            .update(cx, |pane, cx| pane.set_crop_mode(true, draft, backdrop, cx));
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn confirm_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.crop_session.take() else {
            return;
        };
        if session.restore_inspector_closed {
            self.inspector_open = false;
        }
        let final_state = session.draft;
        let backdrop = StudioTokens::of(cx).stage_surface;
        if let Some(document) = &mut self.document {
            let changed = document.commit(final_state.clone());
            self.preview.update(cx, |pane, cx| {
                pane.set_crop_mode(false, final_state, backdrop, cx);
            });
            if changed {
                self.save(window, cx);
            }
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn cancel_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.crop_session.take() else {
            return;
        };
        if session.restore_inspector_closed {
            self.inspector_open = false;
        }
        let restored = session.entry_state;
        let straighten = restored.composition.straighten_degrees;
        self.straighten_control
            .update(cx, |ctrl, cx| ctrl.set_value(straighten, window, cx));
        let backdrop = StudioTokens::of(cx).stage_surface;
        self.preview.update(cx, |pane, cx| {
            pane.set_crop_mode(false, restored, backdrop, cx);
        });
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn reset_crop_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        session.draft.reset_composition();
        let next = session.draft.clone();
        self.straighten_control
            .update(cx, |ctrl, cx| ctrl.set_value(0.0, window, cx));
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    fn on_crop_overlay_changed(&mut self, comp: Composition, cx: &mut Context<Self>) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        session.draft.composition = comp;
        cx.notify();
    }

    fn on_straighten_param(
        &mut self,
        event: ParamEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        let (deg, phase, fine_grid) = match event {
            ParamEvent::Preview(v) => (v, Phase::Interactive, true),
            ParamEvent::Commit(v) => (v, Phase::Settled, false),
        };
        session.draft.composition.straighten_degrees = deg;
        let next = session.draft.clone();
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, phase, fine_grid, cx);
        });
        cx.notify();
    }

    fn crop_set_aspect(&mut self, preset: AspectPreset, cx: &mut Context<Self>) {
        let Some(photo_size) = self.document.as_ref().map(Document::size) else {
            return;
        };
        let Some(session) = &mut self.crop_session else {
            return;
        };
        let comp = session.draft.composition;
        let ori = comp.oriented_source_size(photo_size);
        let eff = comp.effective_size(photo_size);
        let portrait = match preset {
            AspectPreset::Original => ori.height > ori.width,
            AspectPreset::Ratio4x5 => true,
            _ => eff.height > eff.width,
        };
        let ratio = preset.ratio_for(ori, portrait);
        session.draft.composition = comp.with_aspect(photo_size, ratio);
        let next = session.draft.clone();
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    fn crop_set_orientation(&mut self, want_landscape: bool, cx: &mut Context<Self>) {
        let Some(photo_size) = self.document.as_ref().map(Document::size) else {
            return;
        };
        let Some(session) = &mut self.crop_session else {
            return;
        };
        let comp = session.draft.composition;
        let eff = comp.effective_size(photo_size);
        let (is_square, is_landscape) = match comp.aspect {
            Some(a) => (a.width == a.height, a.width > a.height),
            None => (eff.width == eff.height, eff.width > eff.height),
        };
        if is_square || is_landscape == want_landscape {
            return;
        }
        session.draft.composition = comp.toggle_orientation(photo_size);
        let next = session.draft.clone();
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    fn crop_rotate_ccw(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        session.draft.composition.rotate_counterclockwise();
        let next = session.draft.clone();
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    fn crop_rotate_cw(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        session.draft.composition.rotate_clockwise();
        let next = session.draft.clone();
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    fn crop_toggle_mirror_x(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &mut self.crop_session else {
            return;
        };
        session.draft.composition.flip_horizontal();
        let straighten = session.draft.composition.straighten_degrees;
        let next = session.draft.clone();
        self.straighten_control
            .update(cx, |ctrl, cx| ctrl.set_value(straighten, window, cx));
        self.preview.update(cx, |pane, cx| {
            pane.update_crop_draft(next, Phase::Settled, false, cx);
        });
        cx.notify();
    }

    /// 打开独立通用设置弹窗（顶栏入口与 ⌘, / Ctrl+,）。
    pub fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        settings_page::open_settings_dialog(self.settings_page.clone(), window, cx);
    }

    /// 后台自动更新状态发生变化时刷新顶栏更新按钮、更新确认弹窗与设置页。
    pub fn notify_update_state(&mut self, cx: &mut Context<Self>) {
        self.settings_page.update(cx, |_, cx| cx.notify());
        cx.notify();
        cx.refresh_windows();
    }

    /// 打开「确认更新」小窗口：已下载就绪时点击确认直接重启安装，未下载或下载中点击确认则下载完成后自动重启安装。
    fn open_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::updater::{UpdateState, Updater};

        let Some(updater) = cx.try_global::<Updater>().cloned() else {
            return;
        };
        if !updater.state().has_actionable_update() {
            return;
        }

        let current_version = env!("CARGO_PKG_VERSION");
        let updater_close = updater.clone();
        window.open_dialog(cx, move |dialog, _window, cx| {
            let tokens = StudioTokens::of(cx);
            let mono_font = cx.theme().mono_font_family.clone();
            let state = updater.state();
            let auto_apply = updater.is_auto_apply_pending();
            let target_version = updater
                .target_version()
                .unwrap_or_else(|| current_version.to_string());

            let (status_text, download_progress, is_error): (Cow<'static, str>, Option<u8>, bool) =
                match &state {
                    UpdateState::ReadyToRestart { version } => (
                        t!(
                            "settings.update_dialog_ready_desc",
                            version = version.as_str()
                        ),
                        None,
                        false,
                    ),
                    UpdateState::Downloading { version, progress } => (
                        if auto_apply {
                            t!(
                                "settings.update_dialog_downloading_auto_desc",
                                version = version.as_str(),
                                progress = progress.to_string()
                            )
                        } else {
                            t!(
                                "settings.update_dialog_downloading_desc",
                                version = version.as_str(),
                                progress = progress.to_string()
                            )
                        },
                        Some(*progress),
                        false,
                    ),
                    UpdateState::Available { version } => (
                        t!(
                            "settings.update_dialog_available_desc",
                            version = version.as_str()
                        ),
                        None,
                        false,
                    ),
                    UpdateState::Failed(detail) => (
                        t!("settings.updates_failed", detail = detail.as_str()),
                        None,
                        true,
                    ),
                    _ => (t!("settings.updates_up_to_date"), None, false),
                };

            let updater_confirm = updater.clone();
            let updater_cancel = updater.clone();
            let confirm_button = match &state {
                UpdateState::ReadyToRestart { .. } => Button::new("update-dialog-confirm")
                    .primary()
                    .small()
                    .icon(studio_icon(LucideIcon::RotateCcw).xsmall())
                    .label(t!("settings.update_dialog_confirm"))
                    .on_click(move |_, _, _| updater_confirm.confirm_and_install()),
                UpdateState::Available { .. } => Button::new("update-dialog-confirm")
                    .primary()
                    .small()
                    .icon(studio_icon(LucideIcon::Download).xsmall())
                    .label(t!("settings.update_dialog_confirm"))
                    .on_click(move |_, _, _| updater_confirm.confirm_and_install()),
                UpdateState::Downloading { .. } if auto_apply => {
                    Button::new("update-dialog-confirm")
                        .primary()
                        .small()
                        .loading(true)
                        .disabled(true)
                        .label(t!("settings.updates_downloading_short"))
                }
                UpdateState::Downloading { .. } => Button::new("update-dialog-confirm")
                    .primary()
                    .small()
                    .icon(studio_icon(LucideIcon::Download).xsmall())
                    .label(t!("settings.update_dialog_confirm"))
                    .on_click(move |_, _, _| updater_confirm.confirm_and_install()),
                UpdateState::Failed(_) => Button::new("update-dialog-confirm")
                    .primary()
                    .small()
                    .icon(studio_icon(LucideIcon::RotateCcw).xsmall())
                    .label(t!("settings.update_dialog_retry"))
                    .on_click(move |_, _, _| updater_confirm.confirm_and_install()),
                _ => Button::new("update-dialog-confirm")
                    .primary()
                    .small()
                    .disabled(true)
                    .label(t!("settings.update_dialog_confirm")),
            };

            let body = v_flex()
                .gap_3()
                .child(
                    InstrumentSurface::recessed()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(tokens.text_secondary)
                                .child(t!("settings.update_dialog_version_label")),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .font_family(mono_font.clone())
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(tokens.text_secondary)
                                        .child(format!("v{current_version}")),
                                )
                                .child(div().text_color(tokens.text_tertiary).child("→"))
                                .child(
                                    div()
                                        .font_semibold()
                                        .text_color(tokens.accent_red)
                                        .child(format!("v{target_version}")),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(relative(1.5))
                        .text_color(if is_error {
                            tokens.accent_red
                        } else {
                            tokens.text_secondary
                        })
                        .child(status_text),
                )
                .when_some(download_progress, |col, pct| {
                    col.child(
                        v_flex()
                            .gap_1()
                            .child(Progress::new("update-dialog-progress").value(f32::from(pct)))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .font_family(mono_font.clone())
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_secondary)
                                    .child(format!("{pct}%")),
                            ),
                    )
                });

            let updater_on_close = updater_close.clone();
            dialog
                .w(px(400.0))
                .on_close(move |_, _, _| {
                    updater_on_close.cancel_auto_apply();
                })
                .title(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            studio_icon(LucideIcon::Download)
                                .xsmall()
                                .text_color(tokens.accent_red),
                        )
                        .child(t!("settings.update_dialog_title")),
                )
                .child(body)
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(move |button| {
                            let u = updater_cancel.clone();
                            button
                                .small()
                                .label(t!("settings.update_dialog_later"))
                                .on_click(move |_, _, _| u.cancel_auto_apply())
                        }))
                        .child(confirm_button),
                )
        });
    }

    /// 切换至当前目录的上一张照片（← 键或菜单）。
    pub fn prev_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_photo(-1, window, cx);
    }

    /// 切换至当前目录的下一张照片（→ 键或菜单）。
    pub fn next_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_photo(1, window, cx);
    }

    /// 按当前排序与 RAW+JPG 去重设置返回底部照片条应展示的条目索引列表。
    fn visible_filmstrip_indices(&self) -> Vec<usize> {
        visible_entry_indices(
            &self.browser_entries,
            self.filmstrip_sort,
            self.dedup_raw_jpg,
        )
    }

    /// 把当前打开的照片卡片滚入底部照片条可视区域内。
    fn scroll_active_filmstrip_into_view(&self) {
        let Some(current) = self.document.as_ref().map(Document::path) else {
            return;
        };
        let visible = self.visible_filmstrip_indices();
        let Some(pos) = visible
            .iter()
            .position(|&idx| self.browser_entries[idx].path.as_path() == current)
        else {
            return;
        };
        // 单张卡片宽 84 px + 间距 6 px = 90 px，起始左内边距 8 px。
        let stride = 90.0_f32;
        let card_left = 8.0 + pos as f32 * stride;
        let card_right = card_left + 84.0;
        let viewport_w = self.filmstrip_scroll.bounds().size.width.as_f32();
        if viewport_w <= 1.0 {
            return;
        }
        let current_offset = self.filmstrip_scroll.offset();
        let scroll_left = -current_offset.x.as_f32();
        let scroll_right = scroll_left + viewport_w;
        let target_scroll = if card_left < scroll_left + 8.0 {
            (card_left - 8.0).max(0.0)
        } else if card_right > scroll_right - 8.0 {
            (card_right - viewport_w + 8.0).max(0.0)
        } else {
            return;
        };
        let max_scroll = self.filmstrip_scroll.max_offset().x.as_f32().max(0.0);
        let clamped = target_scroll.clamp(0.0, max_scroll);
        self.filmstrip_scroll
            .set_offset(point(px(-clamped), current_offset.y));
    }

    fn step_photo(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let visible = self.visible_filmstrip_indices();
        if visible.is_empty() {
            return;
        }
        let target = match self.document.as_ref().map(Document::path) {
            Some(current) => {
                let pos = visible
                    .iter()
                    .position(|&idx| self.browser_entries[idx].path.as_path() == current);
                match pos {
                    Some(idx) => {
                        let next = idx as isize + delta;
                        if next < 0 || next >= visible.len() as isize {
                            return;
                        }
                        self.browser_entries[visible[next as usize]].path.clone()
                    }
                    None => self.browser_entries[visible[0]].path.clone(),
                }
            }
            None => self.browser_entries[visible[0]].path.clone(),
        };
        self.open_path(target, window, cx);
    }

    /// 复位全部参数（保留当前照片的自动测光基准 `base_exposure`，用户侧负片曝光归 `0.00`；
    /// 胶片、影调与色彩、印放、边框恢复默认值，解除介质手动锁定并记一步撤销）。
    pub fn reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            self.reset_crop_draft(window, cx);
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        let base_exposure = document.state().film.base_exposure;
        document.set_paper_locked(false);
        let mut state = EditState::default();
        state.film.base_exposure = base_exposure;
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
        window.push_notification(Notification::info(t!("editor.reset_done")), cx);
    }

    /// 复位至适应视口（⌘0 / Ctrl+0；裁剪模式下将框下底图缩回最大完整画幅）。
    pub fn zoom_fit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        if self.crop_session.is_some() {
            self.preview.update(cx, |pane, cx| pane.crop_zoom_fit(cx));
            cx.notify();
            return;
        }
        self.preview.update(cx, |pane, cx| pane.set_zoom_fit(cx));
        cx.notify();
    }

    /// 阶梯放大（⌘+ / Ctrl+；裁剪模式下以裁剪框中心放大框下底图）。
    pub fn zoom_in(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        if self.crop_session.is_some() {
            self.preview
                .update(cx, |pane, cx| pane.crop_zoom_step(1.25, cx));
            cx.notify();
            return;
        }
        self.preview.update(cx, |pane, cx| pane.zoom_step(1.25, cx));
        cx.notify();
    }

    /// 阶梯缩小（⌘- / Ctrl-；裁剪模式下以裁剪框中心缩小框下底图）。
    pub fn zoom_out(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        if self.crop_session.is_some() {
            self.preview
                .update(cx, |pane, cx| pane.crop_zoom_step(0.8, cx));
            cx.notify();
            return;
        }
        self.preview.update(cx, |pane, cx| pane.zoom_step(0.8, cx));
        cx.notify();
    }

    /// 处理外部拖入窗口的照片文件或文件夹：
    /// - 拖入文件夹：载入该目录并打开首张可见照片；
    /// - 拖入多张照片：构成独立照片队列并打开第 1 张（不再丢弃其余文件）；
    /// - 拖入单张照片：打开该照片并自动载入其父目录。
    fn on_drop_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fixed_preview.is_some() {
            return;
        }
        for path in paths.paths() {
            if path.is_dir() {
                self.open_browser_dir(path.clone(), cx);
                if !self.filmstrip_open {
                    self.filmstrip_open = true;
                }
                let visible = self.visible_filmstrip_indices();
                if let Some(&first_idx) = visible.first() {
                    let first_path = self.browser_entries[first_idx].path.clone();
                    self.open_path(first_path, window, cx);
                } else {
                    cx.notify();
                }
                return;
            }
        }
        let photo_paths: Vec<PathBuf> = paths
            .paths()
            .iter()
            .filter(|p| p.is_file() && photo_format_tag(p).is_some())
            .cloned()
            .collect();
        if photo_paths.len() > 1 {
            self.open_file_queue(photo_paths, false, window, cx);
            return;
        }
        if let Some(only) = photo_paths.into_iter().next() {
            self.filmstrip_is_queue = false;
            self.open_path(only, window, cx);
            return;
        }
        if let Some(first) = paths.paths().first()
            && first.is_file()
        {
            self.filmstrip_is_queue = false;
            self.open_path(first.clone(), window, cx);
        }
    }

    /// 工作台未聚焦文本输入框时的单键暗房快捷键：
    /// `C` 裁剪模式、`Enter`/`Esc` 确认/取消裁剪、`\` 按住瞬时看原图、`Y` 锁定/解除原图、
    /// `Z` 适应↔100%、`←/→` 切图、`Tab` 收起左/底栏、`Shift+Tab` 收起全三栏。
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.platform || mods.control || mods.alt {
            return;
        }
        if self.any_text_input_focused(window, cx) {
            return;
        }
        if self.crop_session.is_some() {
            match event.keystroke.key.as_str() {
                "enter" | "return" if !event.is_held && !mods.shift => {
                    self.confirm_crop(window, cx);
                }
                "escape" => {
                    self.cancel_crop(window, cx);
                    self.focus_handle.focus(window, cx);
                }
                "c" if !event.is_held && !mods.shift => {
                    self.toggle_crop_mode(window, cx);
                }
                _ => {}
            }
            return;
        }
        match event.keystroke.key.as_str() {
            "c" if !event.is_held && !mods.shift => self.toggle_crop_mode(window, cx),
            "\\" if !event.is_held && !mods.shift => {
                if self.document.is_some() && !self.original_locked {
                    self.backslash_original = true;
                    self.preview
                        .update(cx, |pane, cx| pane.set_show_original(true, cx));
                    cx.notify();
                }
            }
            "y" if !event.is_held && !mods.shift => self.toggle_original_lock(cx),
            "z" if !event.is_held && !mods.shift => self.toggle_zoom(window, cx),
            "left" if !mods.shift => {
                if !self.curve_panel.read(cx).is_dragging() {
                    self.prev_photo(window, cx);
                }
            }
            "right" if !mods.shift => {
                if !self.curve_panel.read(cx).is_dragging() {
                    self.next_photo(window, cx);
                }
            }
            "tab" => {
                if mods.shift {
                    self.toggle_all_panels_shift_tab(window, cx);
                } else {
                    self.toggle_panels_tab(cx);
                }
            }
            "escape" => {
                if self.photo_info_open {
                    self.photo_info_open = false;
                    cx.notify();
                } else if self.original_locked {
                    self.toggle_original_lock(cx);
                }
                self.focus_handle.focus(window, cx);
            }
            _ => {}
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key.as_str() == "\\" && self.backslash_original {
            self.backslash_original = false;
            if !self.original_locked {
                self.preview
                    .update(cx, |pane, cx| pane.set_show_original(false, cx));
            }
            cx.notify();
        }
    }

    /// 打开系统文件夹选择器以在底部照片条载入该目录（若目录含照片则自动打开首张）。
    fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("browser.choose_folder_button").into()),
        });
        self._folder_prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let dir = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::error!("打开文件夹对话框出错: {error:#}");
                    None
                }
            };
            if let Some(dir) = dir {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_browser_dir(dir, cx);
                    if !this.filmstrip_open {
                        this.filmstrip_open = true;
                    }
                    let visible = this.visible_filmstrip_indices();
                    if let Some(&first_idx) = visible.first() {
                        let first_path = this.browser_entries[first_idx].path.clone();
                        this.open_path(first_path, window, cx);
                    }
                });
            }
        }));
    }

    fn clear_filmstrip_thumbnails(&mut self) {
        self.filmstrip_thumb_batch = self.filmstrip_thumb_batch.wrapping_add(1);
        self._filmstrip_thumb_task = None;
        for (_, thumb) in self.filmstrip_thumbs.drain() {
            self.stale_thumb_images.push(thumb.image);
        }
    }

    fn open_browser_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let same_dir = !self.filmstrip_is_queue && self.browser_dir.as_ref() == Some(&dir);
        self.filmstrip_is_queue = false;
        match scan_directory(&dir) {
            Ok(entries) => {
                if !same_dir {
                    self.clear_filmstrip_thumbnails();
                }
                self.browser_dir = Some(dir);
                self.browser_entries = entries;
                self.browser_error = None;
                self.load_missing_filmstrip_thumbs(cx);
            }
            Err(error) => {
                log::warn!("读取文件夹 {} 失败：{error}", dir.display());
                if !same_dir {
                    self.clear_filmstrip_thumbnails();
                }
                self.browser_dir = Some(dir);
                self.browser_entries.clear();
                self.browser_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    /// 用多选或拖入的照片路径建立（或追加）底部独立照片队列，并打开首张新照片。
    fn open_file_queue(
        &mut self,
        paths: Vec<PathBuf>,
        append: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let incoming = entries_from_paths(&paths);
        if incoming.is_empty() {
            return;
        }
        let first_new = incoming[0].path.clone();
        if append && !self.browser_entries.is_empty() {
            for entry in incoming {
                if !self.browser_entries.iter().any(|e| e.path == entry.path) {
                    self.browser_entries.push(entry);
                }
            }
        } else {
            self.clear_filmstrip_thumbnails();
            self.browser_entries = incoming;
        }
        self.browser_dir = None;
        self.browser_error = None;
        self.filmstrip_is_queue = true;
        if !self.filmstrip_open {
            self.filmstrip_open = true;
        }
        self.load_missing_filmstrip_thumbs(cx);
        if !append || self.document.is_none() {
            self.open_path(first_new, window, cx);
        } else {
            cx.notify();
        }
    }

    fn clear_filmstrip_queue(&mut self, cx: &mut Context<Self>) {
        self.clear_filmstrip_thumbnails();
        self.browser_dir = None;
        self.browser_entries.clear();
        self.browser_error = None;
        self.filmstrip_is_queue = false;
        cx.notify();
    }

    fn toggle_filmstrip_sort(&mut self, cx: &mut Context<Self>) {
        self.filmstrip_sort = self.filmstrip_sort.toggle();
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.filmstrip_sort_by_time = self.filmstrip_sort == FilmstripSort::Time;
        cx.set_global(settings);
        settings.save();
        self.scroll_active_filmstrip_into_view();
        cx.notify();
    }

    fn toggle_dedup_raw_jpg(&mut self, cx: &mut Context<Self>) {
        self.dedup_raw_jpg = !self.dedup_raw_jpg;
        let mut settings = cx.try_global::<AppSettings>().copied().unwrap_or_default();
        settings.dedup_raw_jpg = self.dedup_raw_jpg;
        cx.set_global(settings);
        settings.save();
        self.scroll_active_filmstrip_into_view();
        cx.notify();
    }

    /// 底部「+」按钮：多选照片追加到当前照片条队列。
    fn add_photos_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        cx.activate(true);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("command.open_dialog_button").into()),
        });
        self._prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = match paths.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => Vec::new(),
                Ok(Err(error)) => {
                    log::error!("添加照片对话框出错: {error:#}");
                    Vec::new()
                }
            };
            if !chosen.is_empty() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_file_queue(chosen, true, window, cx);
                });
            }
        }));
    }

    /// 在后台异步为当前照片条里尚未缓存缩略图的照片生成轻量小图，逐张返回刷新。
    fn load_missing_filmstrip_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.fixed_preview.is_some() {
            return;
        }
        let pending: Vec<PathBuf> = self
            .browser_entries
            .iter()
            .filter(|e| !self.filmstrip_thumbs.contains_key(&e.path))
            .map(|e| e.path.clone())
            .collect();
        if pending.is_empty() {
            return;
        }
        self.filmstrip_thumb_batch = self.filmstrip_thumb_batch.wrapping_add(1);
        let batch = self.filmstrip_thumb_batch;
        let (tx, rx) = async_channel::unbounded();

        cx.background_executor()
            .spawn(async move {
                for path in pending {
                    if tx.is_closed() {
                        break;
                    }
                    if let Some(thumb) = load_filmstrip_thumbnail(&path)
                        && tx.send((path, thumb)).await.is_err()
                    {
                        break;
                    }
                }
            })
            .detach();

        self._filmstrip_thumb_task = Some(cx.spawn(async move |this, cx| {
            while let Ok((path, thumb)) = rx.recv().await {
                let keep_going = this.update(cx, |editor, cx| {
                    if editor.filmstrip_thumb_batch != batch {
                        editor.stale_thumb_images.push(thumb.image);
                        return false;
                    }
                    if let Some(prev) = editor.filmstrip_thumbs.insert(path, thumb) {
                        editor.stale_thumb_images.push(prev.image);
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// 弹出系统的打开对话框（支持单选或多选照片）：单选自动载入所在目录，多选建立照片队列。
    pub fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        cx.activate(true);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("command.open_dialog_button").into()),
        });
        self._prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = match paths.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => Vec::new(),
                Ok(Err(error)) => {
                    log::error!("打开对话框出错: {error:#}");
                    Vec::new()
                }
            };
            if chosen.len() > 1 {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_file_queue(chosen, false, window, cx);
                });
            } else if let Some(path) = chosen.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.filmstrip_is_queue = false;
                    this.open_path(path, window, cx);
                });
            }
        }));
    }

    /// 在后台解码 `path`，解码好了就显示。
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            self.cancel_crop(window, cx);
        }
        self.opening = Some(path.clone());
        cx.notify();
        let max_dimension = self.max_photo_dimension;
        let gpu = self.preview.read(cx).gpu();
        let decode = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                if komo_raw::is_raw_file(&path).unwrap_or(false) {
                    gpu.warm_raw_denoiser();
                }
                let photo = Photo::open(&path, max_dimension)?;
                let mut sidecar = Sidecar::for_photo(&path);
                let loaded = sidecar.load();
                Ok((photo, sidecar, loaded))
            }
        });
        self._decode = Some(cx.spawn_in(window, async move |this, cx| {
            let result = decode.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_open(path, result, window, cx)
            });
        }));
    }

    fn finish_open(
        &mut self,
        path: PathBuf,
        result: Result<Opened, ImportError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening = None;
        match result {
            Ok((photo, sidecar, loaded)) => {
                // 首次打开且尚未保存 `.komo` 参数附属文件时，默认自动测光设置初始负片曝光（D-36）。
                let auto_meter = matches!(&loaded, Ok(None));
                let has_sidecar_state = matches!(&loaded, Ok(Some(_)));
                let state = match loaded {
                    Ok(state) => state.unwrap_or_default(),
                    Err(error) => {
                        log::warn!("参数文件读不了，不覆盖它: {error}");
                        window.push_notification(
                            Notification::warning(t!("editor.load_failed", reason = error))
                                .title(t!("editor.load_failed_title")),
                            cx,
                        );
                        EditState::default()
                    }
                };
                // 既有 `.komo` 附属文件若显式指定了非推荐介质，打开即视为手动锁定，保留原值不漂移。
                let paper_locked = has_sidecar_state && self.is_paper_locked(&state);
                self.show_photo(
                    photo,
                    state,
                    Some(sidecar),
                    auto_meter,
                    paper_locked,
                    window,
                    cx,
                );
            }
            Err(error) => {
                log::warn!("打不开 {}: {error}", path.display());
                window.push_notification(
                    Notification::error(error.to_string())
                        .title(t!("editor.open_failed_title", name = file_name(&path))),
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// 显示一张解码好的照片并指定初始编辑状态，不读写附属文件（基准测试用）。
    #[cfg_attr(not(feature = "bench"), allow(dead_code))]
    pub fn open_photo_with_state(
        &mut self,
        photo: Photo,
        state: EditState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paper_locked = self.is_paper_locked(&state);
        self.show_photo(photo, state, None, false, paper_locked, window, cx);
    }

    /// 给定编辑状态的彩色印放介质是否偏离了该胶片的推荐默认介质（修订 D-34）。
    fn is_paper_locked(&self, state: &EditState) -> bool {
        state.print.paper != self.library.recommended_paper(&state.film.stock)
    }

    /// 判定给定编辑状态当前选中的是否为彩色正片（反转片，D-39 方案 A）。
    fn is_reversal_state(&self, state: &EditState) -> bool {
        self.library
            .get(&state.film.stock)
            .is_some_and(|stock| stock.kind.is_reversal())
    }

    /// 当前打开照片是否处于彩色正片（反转片）直扫模式。
    fn active_is_reversal(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|doc| self.is_reversal_state(doc.state()))
    }

    /// 判定给定编辑状态当前选中的是否为黑白负片（第 22 节）。
    fn is_bw_state(&self, state: &EditState) -> bool {
        self.library
            .get(&state.film.stock)
            .is_some_and(|stock| stock.kind.is_bw_negative())
    }

    /// 当前胶片所属的分类标签（没打开照片时为 `None`）。
    fn active_stock_filter(&self) -> Option<StockFilter> {
        self.document.as_ref()?;
        Some(if self.active_is_reversal() {
            StockFilter::Reversal
        } else if self.active_is_bw() {
            StockFilter::Bw
        } else {
            StockFilter::Negative
        })
    }

    /// 当前胶片换了类别时，把分类标签切到它所在的那一栏；用户自己切去别的标签浏览不受影响。
    /// 若切换为彩色正片且当前停留在印放页，自动回到调整页（保留原印放值，UX-09）。
    fn sync_stock_filter(&mut self) {
        let active = self.active_stock_filter();
        if active != self.stock_filter_seen {
            self.stock_filter_seen = active;
            if let Some(filter) = active {
                self.stock_filter = filter;
            }
        }
        if self.active_is_reversal() && self.inspector_tab == InspectorTab::Print {
            self.inspector_tab = InspectorTab::Adjust;
        }
    }

    /// 当前打开照片是否用黑白负片。
    fn active_is_bw(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|doc| self.is_bw_state(doc.state()))
    }

    /// 给定编辑状态当前是否处于反射相纸（彩色相纸或黑白相纸），即纸面质感选项生效（规格第 25.2 节）。
    /// 电影正片、底片直扫与反转片不显示纸面选项并原样保留 `print.surface`。
    fn supports_print_surface(&self, state: &EditState) -> bool {
        if self.is_reversal_state(state) {
            return false;
        }
        if self.is_bw_state(state) {
            return true;
        }
        !is_direct_scan_id(&state.print.paper)
            && self
                .library
                .get(&state.print.paper)
                .is_none_or(|stock| stock.kind == StockKind::Paper)
    }

    /// 当前打开照片是否支持相纸表面质感选项（未打开照片时保持默认禁用态可见）。
    fn active_supports_print_surface(&self) -> bool {
        match &self.document {
            Some(doc) => self.supports_print_surface(doc.state()),
            None => true,
        }
    }

    /// 当前一组的显示名：胶片（黑白附镜头滤镜）、印放介质（黑白附反差号数，反射相纸非纯净纸面附纸面；正片没有）。
    /// `exif` 为真时写英文 ASCII（导出的 EXIF ImageDescription 用），否则按界面语言。
    fn recipe_names(&self, state: &EditState, exif: bool) -> (String, Option<String>) {
        let name = |id: &str| {
            self.library
                .get(id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| id.to_owned())
        };
        let film = name(&state.film.stock);
        if self.is_reversal_state(state) {
            return (film, None);
        }
        if self.is_bw_state(state) {
            let filter = state.film.bw_filter;
            let film = match filter.wratten() {
                None => film,
                Some(number) if exif => format!("{film} + Wratten No. {number}"),
                Some(_) => format!("{film} · {}", lens_filter_text(filter).0),
            };
            let grade = param::GRADE.format(state.print.bw_grade);
            let paper = name(&state.print.bw_paper);
            let surface = state.print.surface;
            let paper = if let Some(exif_surface) = surface.exif_name() {
                if exif {
                    format!("{paper} (grade {grade}, {exif_surface})")
                } else {
                    t!(
                        "inspector.paper_with_grade_surface",
                        paper = paper,
                        grade = grade,
                        surface = print_surface_text(surface).0
                    )
                    .into_owned()
                }
            } else if exif {
                format!("{paper} (grade {grade})")
            } else {
                t!("inspector.paper_with_grade", paper = paper, grade = grade).into_owned()
            };
            return (film, Some(paper));
        }
        if let Some(profile) = DirectScanProfile::from_id(&state.print.paper) {
            let scan_name = if exif {
                profile.ascii_name().to_owned()
            } else {
                match profile {
                    DirectScanProfile::Standard => {
                        t!("inspector.direct_neg_scan_standard_full").into_owned()
                    }
                    DirectScanProfile::Soft => {
                        t!("inspector.direct_neg_scan_soft_full").into_owned()
                    }
                }
            };
            return (film, Some(scan_name));
        }
        let paper = name(&state.print.paper);
        if self.supports_print_surface(state)
            && let Some(exif_surface) = state.print.surface.exif_name()
        {
            let formatted = if exif {
                format!("{paper} ({exif_surface})")
            } else {
                t!(
                    "inspector.paper_with_surface",
                    paper = paper,
                    surface = print_surface_text(state.print.surface).0
                )
                .into_owned()
            };
            return (film, Some(formatted));
        }
        (film, Some(paper))
    }

    /// 随当前胶片类别（彩色负片 ↔ 彩色正片 ↔ 黑白负片）同步右栏曝光控件标签、曲线模式与可用工作页。
    fn sync_stock_mode(&mut self, state: &EditState, cx: &mut Context<Self>) {
        let is_bw = self.is_bw_state(state);
        let is_reversal = self.is_reversal_state(state);
        self.inspector_tab = self.inspector_tab.resolve_for_stock(is_reversal);
        self.curve_panel.update(cx, |panel, cx| {
            panel.set_state(state.curve.clone(), is_bw, cx)
        });
        let label: SharedString = if is_reversal {
            t!("inspector.reversal_exposure")
        } else {
            t!("inspector.negative_exposure")
        }
        .into();
        self.control(Param::NegativeExposure)
            .update(cx, |ctrl, cx| ctrl.set_label(label.clone(), label, cx));
    }

    #[allow(clippy::too_many_arguments)]
    fn show_photo(
        &mut self,
        photo: Photo,
        state: EditState,
        sidecar: Option<Sidecar>,
        auto_meter: bool,
        paper_locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_thumbnails();
        self.auto_exposure_task = None;
        self.crop_session = None;
        self.backslash_original = false;
        self.original_locked = false;
        self.photo_info_open = false;
        self.warn_missing_stocks(&state, window, cx);
        let photo_path_for_recent = sidecar.is_some().then(|| photo.path.clone());
        let in_current_queue =
            self.filmstrip_is_queue && self.browser_entries.iter().any(|e| e.path == photo.path);
        let photo_parent = if sidecar.is_some() && !in_current_queue {
            photo
                .path
                .parent()
                .filter(|dir| dir.is_dir())
                .map(PathBuf::from)
        } else {
            None
        };
        let document = Document::new(&photo, state.clone(), sidecar, paper_locked);
        window.set_window_title(document.name());
        self.show_values(&state, window, cx);
        self.sync_stock_mode(&state, cx);
        for (_, control) in &self.params {
            control.update(cx, |control, cx| control.set_disabled(false, cx));
        }
        let straighten = state.composition.straighten_degrees;
        self.straighten_control.update(cx, |ctrl, cx| {
            ctrl.set_disabled(false, cx);
            ctrl.set_value(straighten, window, cx);
        });
        self.curve_panel
            .update(cx, |panel, cx| panel.set_disabled(false, cx));
        self.preview
            .update(cx, |pane, cx| pane.open(photo, state, cx));
        self.document = Some(document);
        if let Some(recent_path) = photo_path_for_recent {
            self.recent_files.push(recent_path);
        }
        if let Some(parent) = photo_parent {
            self.open_browser_dir(parent, cx);
        } else {
            cx.notify();
        }
        self.scroll_active_filmstrip_into_view();
        if auto_meter {
            self.run_initial_auto_exposure(window, cx);
        } else {
            self.refresh_stock_thumbnails(cx);
        }
    }

    fn warn_missing_stocks(&self, state: &EditState, window: &mut Window, cx: &mut App) {
        let missing = self.library.resolve_state(state).missing;
        if !missing.is_empty() {
            log::warn!("参数里的胶片数据找不到：{missing:?}，用默认的胶片和相纸显示");
            window.push_notification(
                Notification::warning(t!("editor.missing_film_data", ids = missing.join("、")))
                    .title(t!("editor.missing_film_data_title")),
                cx,
            );
        }
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            self.cancel_crop(window, cx);
            return;
        }
        let Some(state) = self.document.as_mut().and_then(|d| d.undo().cloned()) else {
            return;
        };
        self.show_committed(state, window, cx);
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            return;
        }
        let Some(state) = self.document.as_mut().and_then(|d| d.redo().cloned()) else {
            return;
        };
        self.show_committed(state, window, cx);
    }

    /// 撤销、重做以后：控件和预览都换成记下来的值，存进附属文件。
    fn show_committed(&mut self, state: EditState, window: &mut Window, cx: &mut Context<Self>) {
        self.show_values(&state, window, cx);
        self.sync_stock_mode(&state, cx);
        self.preview
            .update(cx, |pane, _| pane.show(state, Phase::Settled));
        self.save(window, cx);
        self.refresh_stock_thumbnails(cx);
        cx.notify();
    }

    /// 把记下来的参数存进附属文件。存不下来时只提示一次（每张照片），免得每拖一下就弹一次。
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let doc_path = document.path().to_path_buf();
        let Err(error) = document.save() else {
            if let Some(entry) = self.browser_entries.iter_mut().find(|e| e.path == doc_path) {
                entry.has_sidecar = true;
            }
            return;
        };
        log::warn!("参数存不下来: {error}");
        if document.mark_save_failure_reported() {
            window.push_notification(
                Notification::error(t!("editor.save_failed", reason = error))
                    .title(t!("editor.save_failed_title")),
                cx,
            );
        }
    }

    /// 控件显示 `state` 里的值（不发事件）。
    fn show_values(&self, state: &EditState, window: &mut Window, cx: &mut Context<Self>) {
        for (param, control) in &self.params {
            let value = param.get(state);
            control.update(cx, |control, cx| control.set_value(value, window, cx));
        }
        let is_bw = self.is_bw_state(state);
        self.curve_panel.update(cx, |panel, cx| {
            panel.set_state(state.curve.clone(), is_bw, cx)
        });
    }

    fn on_curve(&mut self, event: CurveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        match event {
            CurveEvent::Preview(curve) => {
                state.curve = curve;
                self.preview
                    .update(cx, |pane, _| pane.show(state, Phase::Interactive));
            }
            CurveEvent::Commit(curve) => {
                state.curve = curve;
                self.commit(state, window, cx);
            }
        }
    }

    fn on_param(
        &mut self,
        param: Param,
        event: ParamEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        match event {
            ParamEvent::Preview(value) => {
                param.set(&mut state, value);
                self.preview
                    .update(cx, |pane, _| pane.show(state, Phase::Interactive));
            }
            ParamEvent::Commit(value) => {
                param.set(&mut state, value);
                self.commit(state, window, cx);
            }
        }
    }

    /// 首次打开无 `.komo` 附属文件的新照片时，在后台运行引擎确定性自动测光并写入
    /// `film.base_exposure`（不产生撤销步骤），让用户侧负片曝光滑块从 `0.00` 起步（SIM-03，D-36）。
    fn run_initial_auto_exposure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() || self.auto_exposure_task.is_some() {
            return;
        }
        let (photo_id, gpu, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.gpu(), pane.uploaded_waiter())
        };

        let compute = cx.background_executor().spawn(async move {
            let Some(uploaded) = waiter.wait(photo_id) else {
                return Ok(None);
            };
            compute_auto_exposure(&gpu, &uploaded).map(Some)
        });

        self.auto_exposure_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = compute.await;
            let _ = this.update_in(cx, |editor, window, cx| {
                editor.auto_exposure_task = None;
                if editor.preview.read(cx).photo_id() != Some(photo_id) {
                    return;
                }
                match result {
                    Ok(Some(raw_ev)) => {
                        let ev = param::NEGATIVE_EXPOSURE.snap(raw_ev);
                        let Some(document) = &mut editor.document else {
                            return;
                        };
                        let mut state = document.state().clone();
                        state.film.base_exposure = ev;
                        if document.replace_initial_state(state.clone()) {
                            editor.show_values(&state, window, cx);
                            editor
                                .preview
                                .update(cx, |pane, _| pane.show(state, Phase::Settled));
                            editor.refresh_stock_thumbnails(cx);
                            cx.notify();
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::error!("自动测光失败：{error:#}");
                        editor.refresh_stock_thumbnails(cx);
                    }
                }
            });
        }));
    }

    /// 换胶片或印放介质：记一步。换的时候渲染线程要重新建表（规格第 7.1 节，约 0.1 s）。
    /// - 切换彩色负片时：未手动锁定介质则自动匹配该负片的推荐默认介质（修订 D-34）；
    /// - 手动点击任意彩色相纸、电影正片或底片直扫后锁定，之后切负片保持所选介质不变（直至全部复位）；
    /// - 切到彩色正片（反转片）或黑白负片时仅替换 `film.stock`，保留 `print.paper` 原值不清空（D-39）。
    fn on_stock(
        &mut self,
        kind: StockKind,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &mut self.document else {
            return;
        };
        let mut state = document.state().clone();
        match kind {
            StockKind::Negative => {
                if !document.paper_locked() {
                    state.print.paper = self.library.recommended_paper(&id);
                }
                state.film.stock = id;
            }
            StockKind::Reversal | StockKind::BwNegative => {
                state.film.stock = id;
            }
            StockKind::Paper | StockKind::PrintFilm => {
                document.set_paper_locked(true);
                state.print.paper = id;
            }
            // 黑白相纸和彩色相纸分开存，切换黑白/彩色胶片互不覆盖（film-data.md 第 5.3 节）。
            StockKind::BwPaper => state.print.bw_paper = id,
        }
        self.commit(state, window, cx);
    }

    /// 一键解锁手动锁定的彩色相纸，并立即按当前负片恢复推荐相纸（D-34）。
    fn unlock_paper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        if !document.paper_locked() {
            return;
        }
        document.set_paper_locked(false);
        let mut state = document.state().clone();
        state.print.paper = self.library.recommended_paper(&state.film.stock);
        self.commit(state, window, cx);
        window.push_notification(Notification::info(t!("inspector.paper_unlocked_toast")), cx);
    }

    fn exposure_wb_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let s = doc.state();
        let def = edit::Film::default();
        let is_bw = self.is_bw_state(s);
        s.film.exposure.abs() > 1e-6
            || if is_bw {
                s.film.bw_filter != def.bw_filter
            } else {
                (s.film.temperature - def.temperature).abs() > 1e-6
                    || (s.film.tint - def.tint).abs() > 1e-6
            }
    }

    fn texture_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let s = doc.state();
        let def = edit::Film::default();
        s.vignette != Vignette::Off
            || (s.film.halation - def.halation).abs() > 1e-6
            || s.grain != Grain::default()
    }

    fn adjust_tab_modified(&self) -> bool {
        self.exposure_wb_section_modified()
            || self.tone_section_modified()
            || self.texture_section_modified()
    }

    fn tab_modified(&self, tab: InspectorTab) -> bool {
        match tab {
            InspectorTab::Adjust => self.adjust_tab_modified(),
            InspectorTab::Curve => self.curve_section_modified(),
            InspectorTab::Print => self.print_section_modified(),
            InspectorTab::Border => {
                self.border_section_modified() || self.date_stamp_section_modified()
            }
        }
    }

    fn tone_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let s = doc.state();
        let is_bw = self.is_bw_state(s);
        s.tone.highlights.abs() > 1e-6
            || s.tone.shadows.abs() > 1e-6
            || (!is_bw
                && (s.tone.contrast.abs() > 1e-6
                    || s.tone.saturation.abs() > 1e-6
                    || s.tone.color_depth.abs() > 1e-6))
    }

    fn curve_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let s = doc.state();
        s.curve.is_active_for(self.is_bw_state(s))
    }

    fn reset_curve_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        if self.is_bw_state(&state) {
            state.curve.reset_channel(edit::CurveChannel::Rgb);
        } else {
            state.curve = edit::ToneCurve::default();
        }
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn print_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let s = doc.state();
        if self.is_reversal_state(s) {
            return false;
        }
        let def = edit::Print::default();
        let is_bw = self.is_bw_state(s);
        let surface_mod = self.supports_print_surface(s) && s.print.surface != def.surface;
        surface_mod
            || s.print.exposure.abs() > 1e-6
            || if is_bw {
                (s.print.bw_grade - def.bw_grade).abs() > 1e-6
            } else {
                s.print.cyan.abs() > 1e-6
                    || s.print.magenta.abs() > 1e-6
                    || s.print.yellow.abs() > 1e-6
            }
    }

    fn reset_exposure_wb_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        let def = edit::Film::default();
        let is_bw = self.is_bw_state(&state);
        state.film.exposure = def.exposure;
        if is_bw {
            state.film.bw_filter = def.bw_filter;
        } else {
            state.film.temperature = def.temperature;
            state.film.tint = def.tint;
        }
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn reset_texture_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        let def = edit::Film::default();
        state.film.halation = def.halation;
        state.grain = Grain::default();
        state.vignette = Vignette::Off;
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn reset_tone_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        if self.is_bw_state(&state) {
            state.tone.highlights = 0.0;
            state.tone.shadows = 0.0;
        } else {
            state.tone = edit::Tone::default();
        }
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn reset_print_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        let def = edit::Print::default();
        if self.supports_print_surface(&state) {
            state.print.surface = def.surface;
        }
        state.print.exposure = def.exposure;
        if self.is_bw_state(&state) {
            state.print.bw_grade = def.bw_grade;
        } else {
            state.print.cyan = def.cyan;
            state.print.magenta = def.magenta;
            state.print.yellow = def.yellow;
        }
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn border_section_modified(&self) -> bool {
        let Some(doc) = &self.document else {
            return false;
        };
        let b = &doc.state().border;
        let def = edit::Border::default();
        b.style != def.style
            || (b.style.supports_width() && (b.width - def.width).abs() > 1e-6)
            || (b.style == BorderStyle::Paper
                && (b.paper_tone != def.paper_tone || b.inner_black != def.inner_black))
    }

    fn reset_border_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let mut state = doc.state().clone();
        state.border = edit::Border::default();
        self.show_values(&state, window, cx);
        self.commit(state, window, cx);
    }

    fn on_border_style(&mut self, style: BorderStyle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        state.border.style = style;
        self.commit(state, window, cx);
    }

    fn on_border_paper_tone(
        &mut self,
        tone: PaperBorderTone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        state.border.paper_tone = tone;
        self.commit(state, window, cx);
    }

    fn on_border_inner_black(
        &mut self,
        inner_black: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        state.border.inner_black = inner_black;
        self.commit(state, window, cx);
    }

    fn date_stamp_section_modified(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|doc| !doc.state().date_stamp.is_default())
    }

    fn reset_date_stamp_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        if doc.state().date_stamp.is_default() {
            return;
        }
        let mut state = doc.state().clone();
        state.date_stamp = DateStamp::default();
        self.commit(state, window, cx);
    }

    fn on_vignette(&mut self, level: Vignette, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else { return };
        if doc.state().vignette != level {
            let mut state = doc.state().clone();
            state.vignette = level;
            self.commit(state, window, cx);
        }
    }

    fn render_vignette_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let level = self
            .document
            .as_ref()
            .map(|doc| doc.state().vignette)
            .unwrap_or_default();
        let index = Vignette::ALL.iter().position(|v| *v == level).unwrap_or(0);
        let labels = [
            t!("inspector.vignette_off"),
            t!("inspector.vignette_weak"),
            t!("inspector.vignette_medium"),
            t!("inspector.vignette_strong"),
        ];
        let mut switch = PillSwitch::new("vignette", index, t!("inspector.vignette"));
        for (option, label) in Vignette::ALL.iter().zip(&labels) {
            switch = switch.option(
                label.clone(),
                format!("{} · −{:.2} EV", label, option.corner_ev()),
            );
        }
        self.render_switch_row(
            SwitchRow {
                id: "vignette-label",
                label: t!("inspector.vignette").into(),
                tooltip: t!("inspector.vignette_hint").into(),
                value: labels[index].clone().into(),
                modified: level != Vignette::Off,
            },
            switch,
            |editor, index, window, cx| editor.on_vignette(Vignette::ALL[index], window, cx),
            |editor, window, cx| editor.on_vignette(Vignette::Off, window, cx),
            cx,
        )
    }

    fn on_date_stamp_mode(
        &mut self,
        mode: DateStampMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        if document.state().date_stamp.mode == mode {
            return;
        }
        let mut state = document.state().clone();
        state.date_stamp.mode = mode;
        self.commit(state, window, cx);
    }

    /// 换黑白负片的镜头滤镜：记一步（胶片模型规格第 22.2 节）。
    fn on_bw_filter(&mut self, filter: BwFilter, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        state.film.bw_filter = filter;
        self.commit(state, window, cx);
    }

    /// 换颗粒粗糙度档位：记一步（D-50，胶片模型规格第 19.4 节）。
    fn on_grain_roughness(
        &mut self,
        roughness: GrainRoughness,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        if document.state().grain.roughness != roughness {
            let mut state = document.state().clone();
            state.grain.roughness = roughness;
            self.commit(state, window, cx);
        }
    }

    /// 换颗粒尺寸档位：记一步（D-50，胶片模型规格第 19.4 节）。
    fn on_grain_size(&mut self, size: GrainSize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        if document.state().grain.size != size {
            let mut state = document.state().clone();
            state.grain.size = size;
            self.commit(state, window, cx);
        }
    }

    /// 换实体相纸表面质感：记一步（胶片模型规格第 25.2 节，补充 D-28）。
    fn on_print_surface(
        &mut self,
        surface: PrintSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let mut state = document.state().clone();
        state.print.surface = surface;
        self.commit(state, window, cx);
    }

    /// 记一步、发补全请求、存进附属文件（值没变时只发请求，补上拖动中的临时值）。
    fn commit(&mut self, state: EditState, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let changed = document.commit(state.clone());
        self.sync_stock_mode(&state, cx);
        self.preview
            .update(cx, |pane, _| pane.show(state, Phase::Settled));
        if changed {
            self.save(window, cx);
            self.refresh_stock_thumbnails(cx);
        }
        cx.notify();
    }

    /// 切换适应视口 ↔ 100% 预览（UX-06；裁剪模式下忽略）。
    pub fn toggle_zoom(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() || self.crop_session.is_some() {
            return;
        }
        self.preview.update(cx, |pane, cx| pane.toggle_zoom(cx));
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // 剪贴板复制 / 粘贴参数（UX-04，⌘⇧C / ⌘⇧V）
    // -----------------------------------------------------------------------

    pub fn copy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            return;
        }
        let Some(document) = &self.document else {
            return;
        };
        let copy_state = document.state().stripped_for_style_copy();
        match edit::to_toml(&copy_state, env!("CARGO_PKG_VERSION")) {
            Ok(toml) => {
                cx.write_to_clipboard(ClipboardItem::new_string(toml));
                window.push_notification(Notification::info(t!("clipboard.copied")), cx);
            }
            Err(error) => {
                log::error!("序列化参数到剪贴板失败：{error}");
                window.push_notification(
                    Notification::error(error.to_string()).title(t!("clipboard.copy_failed_title")),
                    cx,
                );
            }
        }
    }

    pub fn paste_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        if self.crop_session.is_some() {
            self.cancel_crop(window, cx);
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|s| !s.trim().is_empty())
        else {
            window.push_notification(
                Notification::warning(t!("clipboard.empty"))
                    .title(t!("clipboard.paste_failed_title")),
                cx,
            );
            return;
        };
        match edit::from_toml(&text) {
            Ok(loaded) => {
                // 粘贴参数仅应用胶片、影调、边框与印放风格，保留当前照片的负片曝光、测光基准与构图（D-37、D-46）。
                let target = if let Some(doc) = &self.document {
                    doc.state().apply_style(&loaded.state)
                } else {
                    loaded.state
                };
                let locked = self.is_paper_locked(&target);
                if let Some(doc) = &mut self.document {
                    doc.set_paper_locked(locked);
                }
                self.warn_missing_stocks(&target, window, cx);
                self.show_values(&target, window, cx);
                self.commit(target, window, cx);
                window.push_notification(Notification::info(t!("clipboard.pasted")), cx);
            }
            Err(FileError::NewerFormat { found }) => {
                window.push_notification(
                    Notification::warning(t!(
                        "clipboard.newer",
                        found = found,
                        supported = edit::FORMAT_VERSION
                    ))
                    .title(t!("clipboard.paste_failed_title")),
                    cx,
                );
            }
            Err(error) => {
                window.push_notification(
                    Notification::warning(t!("clipboard.invalid", detail = error))
                        .title(t!("clipboard.paste_failed_title")),
                    cx,
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // 左侧胶片 / 印放介质实时缩略图刷新
    // -----------------------------------------------------------------------

    fn clear_thumbnails(&mut self) {
        self.thumb_renderer.cancel();
        self._thumb_dispatch = None;
        self.thumb_batch_id = self.thumb_batch_id.wrapping_add(1);
        for slot in &mut self.thumb_images {
            if let Some(img) = slot.take() {
                self.stale_thumb_images.push(img);
            }
        }
    }

    /// 左侧胶片栏现在是否显示。
    fn film_pane_visible(&self) -> bool {
        self.sidebar_open && self.fixed_preview.is_none()
    }

    /// 胶片栏展开时，补上收起期间没有渲染的缩略图。
    fn refresh_stale_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.thumbs_stale {
            self.refresh_stock_thumbnails(cx);
        }
    }

    /// 后台刷新左侧全部胶片与印放介质缩略图；保留旧图直到新图逐格到达，避免闪烁。
    /// 胶片栏收起时不渲染，只作废旧批次，等展开时再补。
    fn refresh_stock_thumbnails(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let (photo_id, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.uploaded_waiter())
        };
        let states = self.stock_gallery.build_states(
            document.state(),
            &self.library,
            document.paper_locked(),
        );
        self.thumb_renderer.cancel();
        self._thumb_dispatch = None;
        self.thumb_batch_id = self.thumb_batch_id.wrapping_add(1);
        self.thumbs_stale = !self.film_pane_visible();
        if self.thumbs_stale {
            return;
        }
        let batch_id = self.thumb_batch_id;
        if self.thumb_images.len() != states.len() {
            self.thumb_images.resize(states.len(), None);
        }

        let wait_uploaded = cx
            .background_executor()
            .spawn(async move { waiter.wait(photo_id) });
        self._thumb_dispatch = Some(cx.spawn(async move |this, cx| {
            let Some(uploaded) = wait_uploaded.await else {
                return;
            };
            let _ = this.update(cx, |editor, _| {
                if editor.thumb_batch_id != batch_id {
                    return;
                }
                editor.thumb_renderer.submit(ThumbnailBatch {
                    batch_id,
                    uploaded,
                    max_side: GALLERY_THUMB_MAX_SIDE,
                    items: states,
                });
            });
        }));
    }

    // -----------------------------------------------------------------------
    // 导出成品（OUT-01，独立后台线程分块渲染，不阻塞预览）
    // -----------------------------------------------------------------------

    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_session.is_some() {
            self.confirm_crop(window, cx);
        }
        let Some(document) = &self.document else {
            return;
        };
        if self.active_export.is_some() {
            window.push_notification(Notification::info(t!("export.already_running")), cx);
            return;
        }
        let (film_name, paper_name) = self.recipe_names(document.state(), false);
        let film_name: SharedString = film_name.into();
        let paper_name: Option<SharedString> = paper_name.map(Into::into);
        let doc_state = document.state();
        let effective = doc_state.composition.effective_size(document.size());
        let export_size =
            komo_core::border::compute_layout(effective, &doc_state.border).canvas_size;
        let editor = cx.entity().downgrade();

        export_dialog::open_export_dialog(
            self.export_options.clone(),
            export_size,
            film_name,
            paper_name,
            move |format, space, jpeg_quality, window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.prompt_export_path(format, space, jpeg_quality, window, cx);
                });
            },
            window,
            cx,
        );
    }

    fn prompt_export_path(
        &mut self,
        format: ExportFormat,
        space: ExportSpace,
        jpeg_quality: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let dir = self
            .last_export_dir
            .as_ref()
            .filter(|p| p.is_dir())
            .cloned()
            .or_else(|| {
                document
                    .path()
                    .parent()
                    .filter(|p| p.is_dir())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let suggested = suggested_filename(document.path(), format);
        let save_rx = cx.prompt_for_new_path(&dir, Some(&suggested));

        self._export_prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = match save_rx.await {
                Ok(Ok(Some(path))) => Some(ensure_extension(path, format)),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    log::error!("导出保存对话框出错：{error:#}");
                    None
                }
            };
            if let Some(output_path) = chosen {
                let _ = this.update_in(cx, |editor, window, cx| {
                    if let Some(parent) = output_path.parent().filter(|p| p.is_dir()) {
                        editor.last_export_dir = Some(parent.to_path_buf());
                        save_last_export_dir(parent);
                    }
                    editor.start_background_export(
                        format,
                        space,
                        jpeg_quality,
                        output_path,
                        window,
                        cx,
                    );
                });
            }
        }));
    }

    fn start_background_export(
        &mut self,
        format: ExportFormat,
        space: ExportSpace,
        jpeg_quality: u8,
        output_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let (photo_id, gpu, waiter) = {
            let pane = self.preview.read(cx);
            let Some(photo_id) = pane.photo_id() else {
                return;
            };
            (photo_id, pane.gpu(), pane.uploaded_waiter())
        };
        let state = document.state().clone();
        // EXIF 的 ImageDescription 写英文 ASCII（黑白附 Wratten 编号和号数）。
        let (film_name, paper_name) = self.recipe_names(&state, true);
        let out_name: SharedString = file_name(&output_path).into();
        let mut request = ExportRequest {
            format,
            space,
            jpeg_quality,
            output_path,
            state,
            film_name,
            paper_name,
            exif: document.exif().as_ref().clone(),
            photo_seed: 0,
        };
        let library = self.library.clone();
        let cancel_clock = RequestClock::new();
        let worker_clock = cancel_clock.clone();
        let (tx, rx) = async_channel::unbounded();

        let spawn_result = std::thread::Builder::new()
            .name("komo-export".into())
            .spawn(move || {
                let Some(uploaded) = waiter.wait(photo_id) else {
                    let _ = tx.send_blocking(ExportEvent::Finished(Ok(ExportOutcome::Cancelled)));
                    return;
                };
                request.photo_seed = uploaded.fingerprint;
                let result = export::export_photo(
                    &gpu.device,
                    &gpu.queue,
                    library,
                    uploaded.texture,
                    &uploaded.color_space,
                    &request,
                    &worker_clock,
                    |progress| {
                        let _ = tx.send_blocking(ExportEvent::Progress(progress));
                    },
                )
                .map_err(|error| format!("{error:#}"));
                let _ = tx.send_blocking(ExportEvent::Finished(result));
            });

        if let Err(error) = spawn_result {
            log::error!("启动导出线程失败：{error}");
            window.push_notification(
                Notification::error(t!("export.failed", detail = error))
                    .title(t!("export.failed_title")),
                cx,
            );
            return;
        }

        let name_done = out_name.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                match event {
                    ExportEvent::Progress(progress) => {
                        let _ = this.update(cx, |editor, cx| {
                            if let Some(active) = &mut editor.active_export {
                                active.progress = Some(progress);
                                cx.notify();
                            }
                        });
                    }
                    ExportEvent::Finished(result) => {
                        let _ = this.update_in(cx, |editor, window, cx| {
                            editor.active_export = None;
                            match result {
                                Ok(ExportOutcome::Completed) => {
                                    window.push_notification(
                                        Notification::success(t!(
                                            "export.completed",
                                            name = name_done
                                        ))
                                        .title(t!("export.completed_title")),
                                        cx,
                                    );
                                }
                                Ok(ExportOutcome::Cancelled) => {
                                    window.push_notification(
                                        Notification::info(t!("export.cancelled")),
                                        cx,
                                    );
                                }
                                Err(detail) => {
                                    log::error!("导出失败：{detail}");
                                    window.push_notification(
                                        Notification::error(t!("export.failed", detail = detail))
                                            .title(t!("export.failed_title")),
                                        cx,
                                    );
                                }
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        });

        self.active_export = Some(ActiveExport {
            file_name: out_name,
            progress: None,
            cancel_clock,
            _task: task,
        });
        cx.notify();
    }

    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = &self.active_export {
            let _ = active.cancel_clock.issue();
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // 界面渲染（悬浮磨砂暗房工作台 · docs/design/desktop-ui.md）
    // -----------------------------------------------------------------------

    /// 当前打开照片的胶片配方副标题（负片：`Kodak Portra 400 → Kodak Portra Endura`；正片：`Fujichrome Velvia 50`）。
    fn active_recipe_subtitle(&self) -> SharedString {
        let Some(document) = &self.document else {
            return t!("editor.brand_tagline").into();
        };
        match self.recipe_names(document.state(), false) {
            (film, None) => film.into(),
            (film, Some(paper)) => format!("{film} → {paper}").into(),
        }
    }

    /// 顶栏一体式金属标题栏：左区面板开关与品牌标识 + 右区工具簇、银白/暗钛快切与实心主导出键。
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let has_photo = self.document.is_some();
        let has_undo = self.document.as_ref().is_some_and(Document::has_undo);
        let has_redo = self.document.as_ref().is_some_and(Document::has_redo);
        let exporting = self.active_export.is_some();
        let theme_icon = if tokens.is_dark {
            IconName::Sun
        } else {
            IconName::Moon
        };

        let sidebar_icon = if self.sidebar_open {
            IconName::PanelLeftClose
        } else {
            IconName::PanelLeftOpen
        };
        let filmstrip_icon = if self.filmstrip_open {
            LucideIcon::PanelBottomClose
        } else {
            LucideIcon::PanelBottomOpen
        };
        let inspector_icon = if self.inspector_open {
            IconName::PanelRightClose
        } else {
            IconName::PanelRightOpen
        };

        let left =
            h_flex()
                .flex_none()
                .items_center()
                .gap_1p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .ml_0p5()
                        .child(
                            brand_icon_small()
                                .flex_none()
                                .size(px(18.0))
                                .rounded(px(4.0)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(tokens.text_primary)
                                .child("Komo"),
                        ),
                )
                .when(self.fixed_preview.is_none(), |row| {
                    row.child(
                        h_flex()
                            .items_center()
                            .gap_0p5()
                            .ml_1()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .child(
                                Button::new("toggle-sidebar")
                                    .ghost()
                                    .xsmall()
                                    .icon(sidebar_icon)
                                    .accessibility_label(t!("command.toggle_sidebar"))
                                    .tooltip_with_action(
                                        t!("command.toggle_sidebar"),
                                        &ToggleSidebar,
                                        None,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_sidebar(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("toggle-filmstrip")
                                    .ghost()
                                    .xsmall()
                                    .icon(studio_icon(filmstrip_icon).xsmall())
                                    .accessibility_label(t!("command.toggle_filmstrip"))
                                    .tooltip_with_action(
                                        t!("command.toggle_filmstrip"),
                                        &ToggleFilmstrip,
                                        None,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_filmstrip(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("toggle-inspector")
                                    .ghost()
                                    .xsmall()
                                    .icon(inspector_icon)
                                    .accessibility_label(t!("command.toggle_inspector"))
                                    .tooltip_with_action(
                                        t!("command.toggle_inspector"),
                                        &ToggleInspector,
                                        None,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_inspector(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .mx_1()
                                    .child(InstrumentDivider::vertical().height(px(14.0))),
                            )
                            .child(
                                Button::new("open-website")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Globe)
                                    .label(t!("command.website"))
                                    .tooltip(t!("command.website_tooltip"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_website(window, cx)
                                    })),
                            ),
                    )
                });

        // 非驻留更新入口：仅在检测到新版本（含后台下载中或已就绪）时以醒目正红按钮显现，点击打开确认更新小窗。
        let update_state = cx
            .try_global::<crate::updater::Updater>()
            .map(crate::updater::Updater::state)
            .unwrap_or_default();
        let update_button = match update_state {
            crate::updater::UpdateState::Available { version }
            | crate::updater::UpdateState::ReadyToRestart { version } => {
                let tip: SharedString = t!(
                    "settings.titlebar_update_tooltip",
                    version = version.as_str()
                )
                .into();
                Some(
                    Button::new("titlebar-update")
                        .danger()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::Download).xsmall())
                        .label(t!(
                            "settings.titlebar_update_available",
                            version = version.as_str()
                        ))
                        .tooltip(tip)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_update_dialog(window, cx)),
                        )
                        .into_any_element(),
                )
            }
            crate::updater::UpdateState::Downloading { version, progress } => {
                let tip: SharedString = t!(
                    "settings.titlebar_update_downloading_tooltip",
                    version = version.as_str(),
                    progress = progress.to_string()
                )
                .into();
                Some(
                    Button::new("titlebar-update")
                        .danger()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::Download).xsmall())
                        .label(t!(
                            "settings.titlebar_update_downloading",
                            progress = progress.to_string()
                        ))
                        .tooltip(tip)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_update_dialog(window, cx)),
                        )
                        .into_any_element(),
                )
            }
            _ => None,
        };

        let right = h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(
                Button::new("open")
                    .ghost()
                    .xsmall()
                    .icon(studio_icon(LucideIcon::FileImage))
                    .label(t!("command.open"))
                    .loading(self.opening.is_some())
                    .tooltip_with_action(t!("command.open_tooltip"), &Open, None)
                    .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
            )
            .child(
                div()
                    .mx_0p5()
                    .child(InstrumentDivider::vertical().height(px(14.0))),
            )
            .child(
                Button::new("undo")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Undo)
                    .accessibility_label(t!("command.undo"))
                    .tooltip_with_action(t!("command.undo"), &Undo, None)
                    .disabled(!has_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
            )
            .child(
                Button::new("redo")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Redo)
                    .accessibility_label(t!("command.redo"))
                    .tooltip_with_action(t!("command.redo"), &Redo, None)
                    .disabled(!has_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
            )
            .child(
                div()
                    .mx_0p5()
                    .child(InstrumentDivider::vertical().height(px(14.0))),
            )
            .child(
                Button::new("toggle-theme")
                    .ghost()
                    .xsmall()
                    .icon(theme_icon)
                    .accessibility_label(t!("command.toggle_theme"))
                    .tooltip(t!("command.toggle_theme_tooltip"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx))),
            )
            .child(
                Button::new("settings")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Settings)
                    .accessibility_label(t!("command.settings"))
                    .tooltip_with_action(t!("command.settings_tooltip"), &OpenSettings, None)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
            )
            .when_some(update_button, |row, button| row.child(button))
            .child(
                div()
                    .mx_0p5()
                    .child(InstrumentDivider::vertical().height(px(14.0))),
            )
            .child(
                // 银机黑键 / 黑机银键：常规模式下导出为全屏唯一高对比实心主按钮；裁剪模式下将焦点让给「确认」。
                Button::new("export")
                    .map(|btn| {
                        if has_photo && self.crop_session.is_none() {
                            btn.primary()
                        } else {
                            btn.ghost()
                        }
                    })
                    .xsmall()
                    .icon(studio_icon(LucideIcon::Share).xsmall())
                    .label(t!("command.export"))
                    .loading(exporting)
                    .tooltip_with_action(t!("command.export_tooltip"), &Export, None)
                    .disabled(!has_photo || exporting || self.crop_session.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.open_export(window, cx))),
            );

        TitleBar::new()
            .h(rems(TITLEBAR_HEIGHT_REMS))
            .border_b_0()
            .bg(theme.transparent)
            .child(
                h_flex()
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_between()
                    .pr_2p5()
                    .gap_2p5()
                    .child(left)
                    .child(div().flex_1().h_full())
                    .child(right),
            )
    }

    /// 左侧胶片工坊面板：等高 36 px 页头 + 均分三列顶对齐的实体机加工胶片与相纸卡片选区。
    fn render_film_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let disabled = self.document.is_none();
        let is_reversal = self.active_is_reversal();
        let is_bw = self.active_is_bw();
        let state = self.document.as_ref().map(Document::state);
        let photo_size = self.document.as_ref().map(Document::size);
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let mono_font = theme.mono_font_family.clone();

        let tile_ratio = tile_aspect(photo_size);
        let frame_radius = tokens.segment_radius;

        let process_badge = |code: &'static str| {
            InstrumentSurface::badge()
                .px_1p5()
                .py(px(1.0))
                .font_family(mono_font.clone())
                .text_size(px(9.0))
                .font_semibold()
                .text_color(muted_fg)
                .child(code)
        };

        let render_stock_tile = |tile: &StockTile, selected: bool, tile_disabled: bool| {
            let id_str = tile.id.to_string();
            let kind = tile.kind;
            let image = self
                .thumb_images
                .get(tile.index)
                .and_then(|slot| slot.clone());
            let tile_tooltip: SharedString = match tile.direct_scan {
                Some(DirectScanProfile::Standard) => {
                    t!("inspector.direct_neg_scan_standard_tooltip").into()
                }
                Some(DirectScanProfile::Soft) => {
                    t!("inspector.direct_neg_scan_soft_tooltip").into()
                }
                None if tile.is_cinema => t!("inspector.cinema_tooltip", name = tile.name).into(),
                None => tile.name.clone().into(),
            };
            let tile_short_name: SharedString = match tile.direct_scan {
                Some(DirectScanProfile::Standard) => {
                    t!("inspector.direct_neg_scan_standard_short").into()
                }
                Some(DirectScanProfile::Soft) => t!("inspector.direct_neg_scan_soft_short").into(),
                None => tile.short_name.clone().into(),
            };
            let cine_bg = tokens.hud_overlay_fill;
            let cine_fg = tokens.hud_overlay_text;
            let label_col = if selected { fg } else { muted_fg };
            let hover_border = tokens.hairline_border_active;

            let shows_mat =
                photo_size.is_some_and(|size| image.is_none() || !tile_fits_photo(size));

            let hover_bg = tokens.surface_key;
            let quiet_bg = tokens.surface_key.opacity(0.55);
            let quiet_border = tokens.hairline_border.opacity(0.65);

            v_flex()
                .id(("stock-tile", tile.index))
                .relative()
                .w_full()
                .min_w_0()
                .p(px(2.0))
                .pb(px(3.5))
                .gap(px(3.0))
                .items_center()
                .overflow_hidden()
                .when(selected, |el| {
                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                })
                .when(!selected, |el| {
                    el.bg(quiet_bg).border_1().border_color(quiet_border)
                })
                .rounded(tokens.control_radius)
                .when(!tile_disabled, |el| el.cursor_pointer())
                .when(!selected && !tile_disabled, |el| {
                    el.hover(move |s| s.border_color(hover_border).bg(hover_bg))
                })
                .when(tile_disabled, |el| el.opacity(0.55))
                .tooltip(move |window, cx| Tooltip::new(tile_tooltip.clone()).build(window, cx))
                .when(!tile_disabled, |el| {
                    el.on_click(cx.listener(move |this, _, window, cx| {
                        this.on_stock(kind, id_str.clone(), window, cx);
                    }))
                })
                // 选中态左侧 2.5 px 正红细竖标。
                .when(selected, |card| {
                    card.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(3.0))
                            .bottom(px(3.0))
                            .w(px(2.5))
                            .rounded_r(px(1.5))
                            .bg(tokens.accent_red),
                    )
                })
                // 选中态右上角 4 px 正红状态圆点。
                .when(selected, |card| {
                    card.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .size(px(4.0))
                            .rounded_full()
                            .bg(tokens.accent_red),
                    )
                })
                .child(
                    div()
                        .relative()
                        .w_full()
                        .aspect_ratio(tile_ratio)
                        .rounded(frame_radius)
                        .overflow_hidden()
                        .when(shows_mat, |el| el.bg(tokens.stage_surface))
                        .when(photo_size.is_none(), |el| el.bg(tokens.surface_recessed))
                        .child(match (image, photo_size) {
                            (Some(img), Some(sz)) => render_stock_thumb(img, sz, frame_radius),
                            (None, Some(_)) => v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .child(Spinner::new().xsmall())
                                .into_any_element(),
                            _ => v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .child(
                                    studio_icon(if kind.is_camera_film() {
                                        LucideIcon::Film
                                    } else {
                                        LucideIcon::Layers
                                    })
                                    .xsmall()
                                    .text_color(tokens.text_tertiary),
                                )
                                .into_any_element(),
                        })
                        .when(tile.is_cinema, |frame| {
                            frame.child(
                                div()
                                    .absolute()
                                    .top_0p5()
                                    .left_0p5()
                                    .px_1()
                                    .rounded(px(2.5))
                                    .bg(cine_bg)
                                    .font_family(mono_font.clone())
                                    .text_size(px(7.5))
                                    .line_height(relative(1.2))
                                    .font_semibold()
                                    .text_color(cine_fg)
                                    .child(t!("inspector.cinema_tag")),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_center()
                        .truncate()
                        .text_size(px(10.0))
                        .line_height(relative(1.2))
                        .when(selected, |el| el.font_semibold())
                        .when(!selected, |el| el.font_medium())
                        .text_color(label_col)
                        .child(tile_short_name),
                )
        };

        let header = PaneHeader::new(t!("inspector.tab_stocks")).trailing(
            InstrumentSurface::badge()
                .px_1p5()
                .py(px(1.0))
                .font_family(mono_font.clone())
                .text_size(px(10.0))
                .text_color(muted_fg)
                .child(format!("{}", self.stock_gallery.total_tiles)),
        );

        let active_film = state.map(|s| s.film.stock.as_str());
        let active_paper = state.map(|s| s.print.paper.as_str());
        let active_bw_paper = state.map(|s| s.print.bw_paper.as_str());

        let tile_grid = || {
            div()
                .grid()
                .grid_cols(3)
                .gap_x_1p5()
                .gap_y_1p5()
                .items_start()
        };

        let brand_rule_header = |brand: &'static str| {
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .font_family(mono_font.clone())
                        .text_size(px(9.5))
                        .font_semibold()
                        .text_color(tokens.text_tertiary)
                        .child(brand),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(1.0))
                        .bg(tokens.hairline_divider.opacity(0.65)),
                )
        };

        let mut negatives =
            PanelSection::new(t!("inspector.color_negative")).trailing(process_badge("C-41"));
        for (index, (brand, tiles)) in self.stock_gallery.negative_groups.iter().enumerate() {
            negatives = negatives.child(
                v_flex()
                    .gap_1p5()
                    .when(index > 0, |el| el.mt_1p5())
                    .child(brand_rule_header(brand))
                    .child(tile_grid().children(tiles.iter().map(|tile| {
                        let selected = active_film == Some(tile.id.as_ref());
                        render_stock_tile(tile, selected, disabled)
                    }))),
            );
        }

        let brand_groups = |title: SharedString,
                            process_code: &'static str,
                            groups: &[(&'static str, Vec<StockTile>)]| {
            let mut section = PanelSection::new(title).trailing(process_badge(process_code));
            for (index, (brand, tiles)) in groups.iter().enumerate() {
                section = section.child(
                    v_flex()
                        .gap_1p5()
                        .when(index > 0, |el| el.mt_1p5())
                        .child(brand_rule_header(brand))
                        .child(tile_grid().children(tiles.iter().map(|tile| {
                            let selected = active_film == Some(tile.id.as_ref());
                            render_stock_tile(tile, selected, disabled)
                        }))),
                );
            }
            section
        };
        let reversals = brand_groups(
            t!("inspector.color_reversal").into(),
            "E-6",
            &self.stock_gallery.reversal_groups,
        );
        let bw_negatives = brand_groups(
            t!("inspector.bw_negative").into(),
            "B&W",
            &self.stock_gallery.bw_negative_groups,
        );

        let filter = self.stock_filter;
        // 相纸只跟在支持印放的标签下：彩负配彩色相纸与底片直扫，黑白配黑白相纸，正片没有。
        // 浏览的标签和当前胶片类别不一致时，相纸区照常显示但变暗不可选。
        let paper_applies = match filter {
            StockFilter::Negative => !is_reversal && !is_bw,
            StockFilter::Bw => is_bw,
            StockFilter::Reversal => false,
        };
        let paper_disabled = disabled || !paper_applies;
        let paper_locked = filter == StockFilter::Negative
            && paper_applies
            && self.document.as_ref().is_some_and(Document::paper_locked);
        let print_badge = if filter == StockFilter::Bw {
            process_badge("B&W")
        } else {
            process_badge("RA-4")
        };
        let print_trailing: AnyElement = if !disabled
            && filter == StockFilter::Negative
            && paper_applies
        {
            if paper_locked {
                let tip: SharedString = t!("inspector.paper_locked_tooltip").into();
                let hover_border = tokens.hairline_border_active;
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        h_flex()
                            .id("unlock-paper-btn")
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py(px(1.0))
                            .rounded(tokens.badge_radius)
                            .instrument_surface(InstrumentTier::Keycap, cx)
                            .cursor_pointer()
                            .hover(move |s| s.border_color(hover_border))
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.unlock_paper(window, cx)),
                            )
                            .child(
                                studio_icon(LucideIcon::Lock)
                                    .size(px(9.5))
                                    .text_color(tokens.accent_red),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .font_medium()
                                    .text_color(fg)
                                    .child(t!("inspector.paper_locked_tag")),
                            ),
                    )
                    .child(print_badge)
                    .into_any_element()
            } else {
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(tokens.text_tertiary)
                            .child(t!("inspector.paper_auto_tag")),
                    )
                    .child(print_badge)
                    .into_any_element()
            }
        } else {
            print_badge.into_any_element()
        };
        let print_media = match filter {
            StockFilter::Reversal => None,
            StockFilter::Bw => Some(
                PanelSection::new(t!("inspector.bw_paper"))
                    .divided()
                    .trailing(print_trailing)
                    .child(
                        tile_grid()
                            .when(!paper_applies, |el| el.opacity(0.65))
                            .children(self.stock_gallery.bw_paper_tiles.iter().map(|tile| {
                                let selected =
                                    paper_applies && active_bw_paper == Some(tile.id.as_ref());
                                render_stock_tile(tile, selected, paper_disabled)
                            })),
                    ),
            ),
            StockFilter::Negative => Some(
                PanelSection::new(t!("inspector.print_medium"))
                    .divided()
                    .trailing(print_trailing)
                    .child(
                        v_flex()
                            .gap_1p5()
                            .when(!paper_applies, |el| el.opacity(0.65))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_semibold()
                                            .text_color(tokens.text_tertiary)
                                            .child(t!("inspector.direct_neg_scan")),
                                    )
                                    .child(process_badge("SCAN")),
                            )
                            .child(tile_grid().children(
                                self.stock_gallery.direct_scan_tiles.iter().map(|tile| {
                                    let selected =
                                        paper_applies && active_paper == Some(tile.id.as_ref());
                                    render_stock_tile(tile, selected, paper_disabled)
                                }),
                            )),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .mt_1()
                            .when(!paper_applies, |el| el.opacity(0.65))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_semibold()
                                    .text_color(tokens.text_tertiary)
                                    .child(t!("inspector.darkroom_media")),
                            )
                            .child(tile_grid().children(
                                self.stock_gallery.print_tiles.iter().map(|tile| {
                                    let selected =
                                        paper_applies && active_paper == Some(tile.id.as_ref());
                                    render_stock_tile(tile, selected, paper_disabled)
                                }),
                            )),
                    ),
            ),
        };

        // 标尺分类筛选栏（遵循 design-system.md §5.4：底沿 CNC 刻槽 + 激活项下方 2 px 正红短标尺杠）。
        let filter_tabs = [
            (StockFilter::Negative, t!("inspector.stock_filter_negative")),
            (StockFilter::Reversal, t!("inspector.stock_filter_reversal")),
            (StockFilter::Bw, t!("inspector.stock_filter_bw")),
        ];
        let filter_bar = v_flex()
            .flex_none()
            .w_full()
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .h(px(28.0))
                    .items_stretch()
                    .children(
                        filter_tabs
                            .into_iter()
                            .enumerate()
                            .map(|(i, (tab, label))| {
                                let active = filter == tab;
                                v_flex()
                                    .id(("stock-filter-tab", i))
                                    .relative()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(10.5))
                                    .when(active, |el| el.font_semibold().text_color(fg))
                                    .when(!active, |el| {
                                        el.font_medium()
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.stock_filter != tab {
                                            this.stock_filter = tab;
                                            cx.notify();
                                        }
                                    }))
                                    .child(label)
                                    .when(active, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .bottom_0()
                                                .left_2()
                                                .right_2()
                                                .h(px(2.0))
                                                .rounded_t(px(1.0))
                                                .bg(tokens.accent_red),
                                        )
                                    })
                            }),
                    ),
            )
            .child(InstrumentDivider::horizontal());

        InstrumentSurface::panel()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(FILM_PANEL_WIDTH_REMS))
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(filter_bar)
            .child(
                v_flex()
                    .id("film-stocks-scroll")
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pt_2()
                    .pb_3()
                    .gap_3p5()
                    .overflow_y_scrollbar()
                    .map(|col| match filter {
                        StockFilter::Negative => col.child(negatives),
                        StockFilter::Reversal => col.child(reversals),
                        StockFilter::Bw => col.child(bw_negatives),
                    })
                    .children(print_media),
            )
    }

    /// 中央深炭光学观片舱（面板外框 + 页头 + 导出进度条 + 阳极氧化深炭观片框 + 100% 不透明中性画布 + 下沿低对比度配方栏）。
    fn render_stage_pane(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let has_photo = self.document.is_some();
        let crop_mode = self.crop_session.is_some();
        let showing_original = self.preview.read(cx).showing_original();
        let show_footer = has_photo && self.fixed_preview.is_none();

        let stage_inner = match self.fixed_preview {
            // `--bench` 固定物理视口模式：零额外内边距，保证预览区精确等于目标物理像素。
            Some((width, height)) => {
                let scale = window.scale_factor();
                div()
                    .flex_none()
                    .w(px(width as f32 / scale))
                    .h(px(height as f32 / scale))
                    .bg(tokens.stage_surface)
                    .overflow_hidden()
                    .child(self.render_content(cx))
            }
            None => {
                // 阳极氧化深炭黑观片框（#212121 / #0B0B0B）隔离浅银机身与照片画布，实现零反光、零色偏评色。
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .bg(tokens.bezel_bg)
                    .when(!show_footer, |el| el.rounded_b(tokens.pane_inner_radius))
                    .p(px(6.0))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .rounded(tokens.canvas_radius)
                            .bg(if has_photo {
                                tokens.stage_surface
                            } else {
                                tokens.bezel_bg
                            })
                            .overflow_hidden()
                            .child(self.render_content(cx))
                            .when(has_photo && !crop_mode && showing_original, |el| {
                                el.child(
                                    h_flex()
                                        .absolute()
                                        .top_2p5()
                                        .left_2p5()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .bg(tokens.hud_overlay_fill)
                                        .child(
                                            div()
                                                .size(px(5.0))
                                                .rounded_full()
                                                .bg(tokens.accent_red),
                                        )
                                        .child(
                                            div()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(11.0))
                                                .font_semibold()
                                                .text_color(tokens.hud_overlay_text)
                                                .child(if self.original_locked {
                                                    t!("command.compare_original_locked")
                                                } else {
                                                    t!("command.compare_original")
                                                }),
                                        ),
                                )
                            })
                            .children(
                                (has_photo && !crop_mode && self.photo_info_open)
                                    .then(|| self.render_photo_info_popover(cx)),
                            ),
                    )
            }
        };

        InstrumentSurface::panel()
            .flex()
            .flex_col()
            .when(self.fixed_preview.is_none(), |pane| {
                pane.flex_1().min_w_0().min_h_0()
            })
            .when(self.fixed_preview.is_some(), |pane| pane.flex_none())
            .overflow_hidden()
            .child(self.render_stage_header(cx))
            .children(self.render_export_bar(cx))
            .child(stage_inner)
            .children(show_footer.then(|| self.render_stage_footer(cx)))
    }

    /// 观片舱按需照片信息 / EXIF 详情浮层（点击页头信息图标呼出，不常驻占用页头）。
    fn render_photo_info_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(document) = &self.document else {
            return div().into_any_element();
        };
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let active_comp = self
            .crop_session
            .as_ref()
            .map(|s| s.draft.composition)
            .unwrap_or_else(|| document.state().composition);
        let eff_size = active_comp.effective_size(document.size());
        let recipe = self.active_recipe_subtitle();
        let exif_text: SharedString = document
            .exif_summary()
            .cloned()
            .unwrap_or_else(|| t!("editor.exif_unavailable").into());

        let notice_chip = |text: Cow<'static, str>| {
            div()
                .px_1p5()
                .py(px(1.0))
                .rounded(tokens.badge_radius)
                .bg(tokens.notice_bg)
                .border_1()
                .border_color(tokens.notice_border)
                .text_size(px(10.0))
                .text_color(tokens.notice_fg)
                .child(text)
        };
        let mut notices: Vec<AnyElement> = Vec::new();
        if document.is_8bit() {
            notices.push(notice_chip(t!("editor.eight_bit_notice")).into_any_element());
        }
        match document.color_source() {
            ColorSource::AssumedSrgb => {
                notices.push(notice_chip(t!("editor.assumed_srgb")).into_any_element());
            }
            ColorSource::CameraAssumedD65 => {
                notices.push(notice_chip(t!("editor.assumed_d65")).into_any_element());
            }
            ColorSource::Embedded | ColorSource::Camera => {}
        }
        if document.sidecar_target() == Some(Target::Locked) {
            notices.push(notice_chip(t!("editor.not_saved")).into_any_element());
        }

        v_flex()
            .id("photo-info-popover")
            .instrument_surface(InstrumentTier::Card, cx)
            .absolute()
            .top_2p5()
            .left_2p5()
            .w(px(308.0))
            .max_w(px(340.0))
            .p_2p5()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_semibold()
                            .text_color(tokens.text_primary)
                            .child(t!("editor.photo_info")),
                    )
                    .child(
                        Button::new("close-photo-info")
                            .ghost()
                            .xsmall()
                            .compact()
                            .icon(IconName::Close)
                            .accessibility_label(t!("command.close"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.photo_info_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(InstrumentDivider::horizontal())
            .child(
                v_flex()
                    .gap_1p5()
                    .text_size(px(11.0))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .font_medium()
                            .text_color(tokens.text_primary)
                            .child(document.name().clone()),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(tokens.text_tertiary)
                                    .child(t!("editor.dimensions_label")),
                            )
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_color(tokens.text_primary)
                                    .child(format!("{} × {}", eff_size.width, eff_size.height)),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(tokens.text_tertiary)
                                    .child(t!("editor.exif_label")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_right()
                                    .font_family(mono_font)
                                    .text_color(tokens.text_secondary)
                                    .child(exif_text),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(tokens.text_tertiary)
                                    .child(t!("editor.recipe_label")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_right()
                                    .text_color(tokens.text_secondary)
                                    .child(recipe),
                            ),
                    )
                    .when(!notices.is_empty(), |col| {
                        col.child(h_flex().flex_wrap().gap_1().mt_0p5().children(notices))
                    }),
            )
            .into_any_element()
    }

    /// 观片舱下沿低对比度配方状态栏（UX-09：置于成像区之外，展示当前胶片与相纸配方 + 有效像素尺寸）。
    fn render_stage_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(document) = &self.document else {
            return div().into_any_element();
        };
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let recipe = self.active_recipe_subtitle();
        let active_comp = self
            .crop_session
            .as_ref()
            .map(|s| s.draft.composition)
            .unwrap_or_else(|| document.state().composition);
        let is_cropped = !active_comp.is_default();
        let eff_size = active_comp.effective_size(document.size());
        let is_color_neg = !self.active_is_reversal() && !self.active_is_bw();
        let paper_locked = is_color_neg && document.paper_locked();
        let exif_summary = document.exif_summary().cloned();

        v_flex()
            .flex_none()
            .w_full()
            .child(InstrumentDivider::horizontal())
            .child(
                InstrumentSurface::header()
                    .rounded_b(tokens.pane_inner_radius)
                    .flex()
                    .flex_row()
                    .flex_none()
                    .h(px(26.0))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_secondary)
                                    .child(recipe),
                            )
                            .when(paper_locked, |row| {
                                let tip: SharedString = t!("inspector.paper_locked_tooltip").into();
                                row.child(
                                    h_flex()
                                        .id("stage-footer-unlock-paper")
                                        .flex_none()
                                        .items_center()
                                        .px_1()
                                        .py(px(1.0))
                                        .rounded(tokens.badge_radius)
                                        .cursor_pointer()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.unlock_paper(window, cx)
                                        }))
                                        .child(
                                            studio_icon(LucideIcon::Lock)
                                                .size(px(9.5))
                                                .text_color(tokens.accent_red),
                                        ),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .items_center()
                            .gap_2p5()
                            .when_some(exif_summary, |row, exif| {
                                row.child(
                                    div()
                                        .max_w(px(260.0))
                                        .truncate()
                                        .font_family(mono_font.clone())
                                        .text_size(px(10.5))
                                        .text_color(tokens.text_tertiary)
                                        .child(exif),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(mono_font)
                                    .text_size(px(10.5))
                                    .when(is_cropped, |el| el.font_medium())
                                    .text_color(if is_cropped {
                                        tokens.text_primary
                                    } else {
                                        tokens.text_tertiary
                                    })
                                    .child(format!("{} × {}", eff_size.width, eff_size.height)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 中央观片舱 36 px 页头（UX-09：左区精简为文件名 + 按需信息按钮 + 必要状态；右区专注衬底、缩放、裁剪与原图对比）。
    fn render_stage_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let has_photo = self.document.is_some();
        let (zoom, zoom_pct, showing_original) = {
            let pane = self.preview.read(cx);
            (pane.zoom(), pane.zoom_percent(), pane.showing_original())
        };
        let mono_font = theme.mono_font_family.clone();

        let header_icon = LucideIcon::Aperture;
        let header_title: SharedString = self
            .document
            .as_ref()
            .map(|doc| doc.name().clone())
            .unwrap_or_else(|| t!("command.preview").into());
        let header_title_tip = header_title.clone();

        let notice_pill = |text: Cow<'static, str>| {
            div()
                .flex_none()
                .px_1p5()
                .py(px(1.0))
                .rounded(tokens.badge_radius)
                .bg(tokens.notice_bg)
                .border_1()
                .border_color(tokens.notice_border)
                .text_size(px(10.0))
                .text_color(tokens.notice_fg)
                .child(text)
        };

        let mut meta_badges: Vec<AnyElement> = Vec::new();
        let active_comp = self
            .crop_session
            .as_ref()
            .map(|s| s.draft.composition)
            .or_else(|| self.document.as_ref().map(|d| d.state().composition));
        let is_cropped = active_comp.is_some_and(|c| !c.is_default());
        let crop_mode = self.crop_session.is_some();
        if let Some(document) = &self.document {
            if document.is_8bit() {
                meta_badges.push(notice_pill(t!("editor.eight_bit_notice")).into_any_element());
            }
            match document.color_source() {
                ColorSource::AssumedSrgb => {
                    meta_badges.push(notice_pill(t!("editor.assumed_srgb")).into_any_element());
                }
                ColorSource::CameraAssumedD65 => {
                    meta_badges.push(notice_pill(t!("editor.assumed_d65")).into_any_element());
                }
                ColorSource::Embedded | ColorSource::Camera => {}
            }
            if document.sidecar_target() == Some(Target::Locked) {
                meta_badges.push(notice_pill(t!("editor.not_saved")).into_any_element());
            }
        }

        let hover_border = tokens.hairline_border_active;
        let transparent = theme.transparent;
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let compare_fg = if showing_original { fg } else { muted_fg };
        let current_mat = cx
            .try_global::<AppSettings>()
            .map(|s| s.stage_mat)
            .unwrap_or_default();
        let mat_name = match current_mat {
            StageMatTone::NeutralGray => t!("settings.stage_mat_gray"),
            StageMatTone::DarkCharcoal | StageMatTone::FollowTheme => {
                t!("settings.stage_mat_charcoal")
            }
            StageMatTone::DeepBlack => t!("settings.stage_mat_black"),
        };
        let mat_tooltip: SharedString = t!("command.cycle_mat_tooltip", mat = mat_name).into();
        let is_fit = zoom == ZoomMode::Fit;
        let is_one_to_one = zoom == ZoomMode::OneToOne;
        let fit_label: SharedString = match zoom_pct {
            Some(pct) if is_fit => format!("{} {pct}%", t!("command.zoom_fit_short")).into(),
            Some(pct) if !is_one_to_one => format!("{pct}%").into(),
            _ => t!("command.zoom_fit_short").into(),
        };

        let trailing = h_flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .when(has_photo && crop_mode, |row| {
                let can_reset = self
                    .crop_session
                    .as_ref()
                    .is_some_and(|s| !s.draft.composition.is_default());
                row.child(
                    Button::new("stage-crop-reset")
                        .ghost()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::RotateCcw).xsmall())
                        .label(t!("crop.reset"))
                        .tooltip(t!("crop.reset_tooltip"))
                        .disabled(!can_reset)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.reset_crop_draft(window, cx)),
                        ),
                )
                .child(
                    Button::new("stage-crop-cancel")
                        .outline()
                        .xsmall()
                        .label(t!("crop.cancel"))
                        .tooltip(t!("crop.cancel_tooltip"))
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_crop(window, cx))),
                )
                .child(
                    Button::new("stage-crop-confirm")
                        .outline()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::Check).xsmall())
                        .label(t!("crop.confirm"))
                        .tooltip(t!("crop.confirm_tooltip"))
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_crop(window, cx))),
                )
            })
            .when(has_photo && !crop_mode, |row| {
                row.child(
                    Button::new("stage-mat-cycle")
                        .ghost()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::Contrast).xsmall())
                        .accessibility_label(t!("settings.stage_mat"))
                        .tooltip(mat_tooltip)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.cycle_stage_mat(window, cx)),
                        ),
                )
                .child(
                    InstrumentSurface::recessed()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .p(px(2.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("zoom-fit-btn")
                                .px_1p5()
                                .py(px(1.0))
                                .rounded(tokens.segment_radius)
                                .border_1()
                                .cursor_pointer()
                                .font_family(mono_font.clone())
                                .text_size(px(11.0))
                                .when(is_fit || !is_one_to_one, |el| el.font_semibold())
                                .text_color(if is_fit || !is_one_to_one {
                                    fg
                                } else {
                                    muted_fg
                                })
                                .when(is_fit || !is_one_to_one, |el| {
                                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                                })
                                .when(is_one_to_one, |el| {
                                    el.border_color(transparent)
                                        .hover(move |s| s.text_color(fg))
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new(SharedString::from(t!("command.zoom_fit")))
                                        .action(&ZoomFit, None)
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.zoom_fit(window, cx);
                                }))
                                .child(fit_label),
                        )
                        .child(
                            div()
                                .id("zoom-100-btn")
                                .px_1p5()
                                .py(px(1.0))
                                .rounded(tokens.segment_radius)
                                .border_1()
                                .cursor_pointer()
                                .font_family(mono_font.clone())
                                .text_size(px(11.0))
                                .when(is_one_to_one, |el| el.font_semibold())
                                .text_color(if is_one_to_one { fg } else { muted_fg })
                                .when(is_one_to_one, |el| {
                                    el.instrument_surface(InstrumentTier::KeycapActive, cx)
                                })
                                .when(!is_one_to_one, |el| {
                                    el.border_color(transparent)
                                        .hover(move |s| s.text_color(fg))
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new(SharedString::from(t!(
                                        "command.zoom_toggle_tooltip"
                                    )))
                                    .action(&ToggleZoom, None)
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.preview
                                        .update(cx, |pane, cx| pane.set_zoom_one_to_one(cx));
                                    cx.notify();
                                }))
                                .child(t!("command.zoom_100")),
                        ),
                )
                .child(
                    h_flex()
                        .id("stage-crop-btn")
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .cursor_pointer()
                        .text_xs()
                        .font_medium()
                        .text_color(if is_cropped { fg } else { muted_fg })
                        .instrument_surface(
                            if is_cropped {
                                InstrumentTier::KeycapActive
                            } else {
                                InstrumentTier::Keycap
                            },
                            cx,
                        )
                        .rounded(tokens.control_radius)
                        .hover(move |s| s.border_color(hover_border).text_color(fg))
                        .tooltip(|window, cx| {
                            Tooltip::new(SharedString::from(t!("command.crop_tooltip")))
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.enter_crop_mode(window, cx)),
                        )
                        .child(
                            studio_icon(LucideIcon::Crop)
                                .xsmall()
                                .text_color(if is_cropped { fg } else { muted_fg }),
                        )
                        .child(t!("command.crop"))
                        .when(is_cropped, |btn| {
                            btn.child(div().size(px(4.5)).rounded_full().bg(tokens.accent_red))
                        }),
                )
                .child(
                    h_flex()
                        .id("compare-original-hold")
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .cursor_pointer()
                        .text_xs()
                        .font_medium()
                        .text_color(compare_fg)
                        .instrument_surface(
                            if showing_original {
                                InstrumentTier::KeycapActive
                            } else {
                                InstrumentTier::Keycap
                            },
                            cx,
                        )
                        .rounded(tokens.control_radius)
                        .when(!showing_original, |el| {
                            el.hover(move |s| s.border_color(hover_border).text_color(fg))
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new(SharedString::from(t!("command.compare_original_tooltip")))
                                .build(window, cx)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.original_locked {
                                    this.toggle_original_lock(cx);
                                } else {
                                    this.preview
                                        .update(cx, |pane, cx| pane.set_show_original(true, cx));
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if !this.original_locked {
                                    this.preview
                                        .update(cx, |pane, cx| pane.set_show_original(false, cx));
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if !this.original_locked {
                                    this.preview
                                        .update(cx, |pane, cx| pane.set_show_original(false, cx));
                                    cx.notify();
                                }
                            }),
                        )
                        .when(showing_original, |row| {
                            row.child(div().size(px(4.5)).rounded_full().bg(tokens.accent_red))
                        })
                        .when(!showing_original, |row| {
                            row.child(Icon::new(IconName::Eye).xsmall().text_color(compare_fg))
                        })
                        .child(t!("command.compare_original")),
                )
            });

        v_flex()
            .flex_none()
            .w_full()
            .child(
                InstrumentSurface::header()
                    .rounded_t(tokens.pane_inner_radius)
                    .flex()
                    .flex_row()
                    .flex_none()
                    .h(rems(PANE_HEADER_HEIGHT_REMS))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                studio_icon(header_icon)
                                    .xsmall()
                                    .text_color(tokens.text_secondary),
                            )
                            .child(
                                div()
                                    .id("stage-photo-name")
                                    .min_w_0()
                                    .max_w(px(220.0))
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(tokens.text_primary)
                                    .when(has_photo, |el| {
                                        el.tooltip(move |window, cx| {
                                            Tooltip::new(header_title_tip.clone()).build(window, cx)
                                        })
                                    })
                                    .child(header_title),
                            )
                            .when(has_photo && !crop_mode, |row| {
                                row.child(
                                    Button::new("stage-photo-info-toggle")
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .icon(IconName::Info)
                                        .accessibility_label(t!("editor.photo_info"))
                                        .tooltip(t!("editor.photo_info_tooltip"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.photo_info_open = !this.photo_info_open;
                                            cx.notify();
                                        })),
                                )
                            })
                            .children(meta_badges),
                    )
                    .child(trailing),
            )
            .child(InstrumentDivider::horizontal())
    }

    /// 导出进行中时在观片舱页头下方显示非阻塞进度条与取消按钮（OUT-01）。
    fn render_export_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.active_export.as_ref()?;
        let tokens = StudioTokens::of(cx);
        let (pct, label) = match active.progress {
            Some(progress) if progress.total_tiles > 0 => {
                let pct = (progress.completed_tiles as f32 / progress.total_tiles as f32) * 100.0;
                let text = t!(
                    "export.progress_status",
                    name = active.file_name,
                    done = progress.completed_tiles,
                    total = progress.total_tiles
                );
                (pct, text)
            }
            _ => (0.0, t!("export.preparing", name = active.file_name)),
        };

        Some(
            v_flex()
                .flex_none()
                .w_full()
                .child(
                    InstrumentSurface::header()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_xs()
                                        .font_medium()
                                        .text_color(tokens.text_primary)
                                        .child(label),
                                )
                                .child(
                                    div().flex_1().max_w(px(260.0)).child(
                                        Progress::new("export-progress")
                                            .value(pct)
                                            .loading(active.progress.is_none()),
                                    ),
                                ),
                        )
                        .child(
                            Button::new("export-cancel")
                                .outline()
                                .xsmall()
                                .label(t!("command.cancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_export(cx))),
                        ),
                )
                .child(InstrumentDivider::horizontal())
                .into_any_element(),
        )
    }

    /// 观片舱内容区：有照片时显示实时预览，无照片时为居中仪器待机卡。
    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.document.is_some() {
            return self.preview.clone().into_any_element();
        }
        let tokens = StudioTokens::of(cx);
        if let Some(path) = &self.opening {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    InstrumentSurface::card()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .px_8()
                        .py_6()
                        .child(Spinner::new())
                        .child(
                            div()
                                .text_xs()
                                .text_color(tokens.text_secondary)
                                .child(t!("editor.opening", name = file_name(path))),
                        ),
                )
                .into_any_element();
        }
        self.render_empty_state(cx)
    }

    /// 居中工业机械待机欢迎卡片（嵌于深炭光学观片舱内）。
    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let mono_font = theme.mono_font_family.clone();
        let (k_open, k_zoom) = if cfg!(target_os = "macos") {
            ("⌘O", "⌘1")
        } else {
            ("Ctrl+O", "Ctrl+1")
        };

        let format_chip = |text: &'static str| {
            InstrumentSurface::badge()
                .px_2()
                .py_0p5()
                .font_family(mono_font.clone())
                .text_size(px(10.5))
                .text_color(tokens.text_secondary)
                .child(text)
        };

        let shortcut_item = |key: &'static str, label: Cow<'static, str>| {
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.0))
                        .instrument_surface(InstrumentTier::Keycap, cx)
                        .rounded(tokens.badge_radius)
                        .font_family(mono_font.clone())
                        .text_size(px(10.5))
                        .text_color(tokens.text_primary)
                        .child(key),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(tokens.text_secondary)
                        .child(label),
                )
        };

        let recent_paths: Vec<PathBuf> =
            self.recent_files.items().iter().take(4).cloned().collect();
        let hover_bg = theme.list_hover;
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                InstrumentSurface::card()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(450.0))
                    .items_center()
                    .gap_4()
                    .px_8()
                    .py_7()
                    .child(brand_icon_large().size(px(50.0)).rounded(px(7.0)))
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(t!("editor.empty_title")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_center()
                                    .text_color(muted_fg)
                                    .child(t!("editor.empty_hint")),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_1p5()
                            .child(format_chip("DNG"))
                            .child(format_chip("RAW"))
                            .child(format_chip("16-bit TIFF"))
                            .child(format_chip("JPEG · PNG"))
                            .when(cfg!(target_os = "macos"), |row| {
                                row.child(format_chip("HEIC"))
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                Button::new("open-empty")
                                    .primary()
                                    .small()
                                    .icon(studio_icon(LucideIcon::FileImage))
                                    .label(t!("command.open"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_dialog(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("open-folder-empty")
                                    .outline()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(t!("browser.open_folder"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_folder_dialog(window, cx)
                                    })),
                            ),
                    )
                    .when(!recent_paths.is_empty(), |card| {
                        card.child(
                            v_flex()
                                .w_full()
                                .gap_1()
                                .child(InstrumentDivider::horizontal())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .px_1()
                                        .pt_1p5()
                                        .child(
                                            studio_icon(LucideIcon::Clock)
                                                .xsmall()
                                                .text_color(muted_fg),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_semibold()
                                                .text_color(muted_fg)
                                                .child(t!("editor.recent_files")),
                                        ),
                                )
                                .children(recent_paths.into_iter().enumerate().map(|(i, path)| {
                                    let name = file_name(&path);
                                    let parent_name =
                                        path.parent().map(folder_display_name).unwrap_or_default();
                                    h_flex()
                                        .id(("recent-empty", i))
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .rounded(tokens.control_radius)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_path(path.clone(), window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(fg)
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_size(px(10.5))
                                                .text_color(muted_fg)
                                                .child(parent_name),
                                        )
                                })),
                        )
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2p5()
                            .child(InstrumentDivider::horizontal())
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap_3()
                                    .w_full()
                                    .child(shortcut_item(k_open, t!("command.open_short")))
                                    .child(shortcut_item(k_zoom, t!("command.zoom_100")))
                                    .child(shortcut_item("\\", t!("command.compare_original"))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 右侧参数工坊面板（UX-09 / D-47）：裁剪模式下临时切换为「裁剪与构图」仪器面板，
    /// 常态下固定「调整 / 曲线 / 印放 / 边框」四页导航，调整与印放页顶部固定 66 px 实时直方图。
    fn render_inspector_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.crop_session.is_some() {
            return self.render_crop_inspector_pane(cx);
        }
        let tokens = StudioTokens::of(cx);
        let disabled = self.document.is_none();
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;

        let header = PaneHeader::new(t!("inspector.tab_adjust")).trailing(
            h_flex()
                .items_center()
                .gap_0p5()
                .child(
                    Button::new("copy-settings")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Copy)
                        .accessibility_label(t!("command.copy_settings"))
                        .tooltip_with_action(
                            t!("command.copy_settings_tooltip"),
                            &CopySettings,
                            None,
                        )
                        .disabled(disabled)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.copy_settings(window, cx)),
                        ),
                )
                .child(
                    Button::new("paste-settings")
                        .ghost()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::ClipboardPaste).xsmall())
                        .accessibility_label(t!("command.paste_settings"))
                        .tooltip_with_action(
                            t!("command.paste_settings_tooltip"),
                            &PasteSettings,
                            None,
                        )
                        .disabled(disabled)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.paste_settings(window, cx)),
                        ),
                )
                .child(
                    Button::new("reset-all")
                        .ghost()
                        .xsmall()
                        .icon(studio_icon(LucideIcon::RotateCcw).xsmall())
                        .accessibility_label(t!("command.reset_all"))
                        .tooltip_with_action(t!("command.reset_all_tooltip"), &ResetAll, None)
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, window, cx| this.reset_all(window, cx))),
                ),
        );

        let is_reversal = self.active_is_reversal();
        let is_bw = self.active_is_bw();
        let active_tab = self.inspector_tab.resolve_for_stock(is_reversal);

        // 固定四工作页标尺栏（调整 / 曲线 / 印放 / 边框）：非当前页存在修改时点亮正红微点；
        // 彩色正片下「印放」保留位置、置灰不可用并给出反转直扫说明。
        let reversal_print_tip: SharedString = format!(
            "{} — {}",
            t!("inspector.direct_scan_badge"),
            t!("inspector.reversal_print_notice")
        )
        .into();
        let tab_modified_tip: SharedString = t!("inspector.tab_modified_tooltip").into();

        let tab_bar = v_flex()
            .flex_none()
            .w_full()
            .child(
                h_flex()
                    .w_full()
                    .px_1p5()
                    .h(px(28.0))
                    .items_stretch()
                    .children(InspectorTab::ALL.into_iter().enumerate().map(|(i, tab)| {
                        let selected = active_tab == tab;
                        let tab_disabled = is_reversal && tab == InspectorTab::Print;
                        let show_mod_dot = !selected && !tab_disabled && self.tab_modified(tab);
                        let tip = if tab_disabled {
                            Some(reversal_print_tip.clone())
                        } else if show_mod_dot {
                            Some(tab_modified_tip.clone())
                        } else {
                            None
                        };
                        v_flex()
                            .id(("inspector-tab", i))
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_center()
                            .px_0p5()
                            .when(!tab_disabled, |el| el.cursor_pointer())
                            .when(tab_disabled, |el| el.opacity(0.42))
                            .when_some(tip, |el, tip| {
                                el.tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                            })
                            .when(!tab_disabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    if this.inspector_tab != tab {
                                        this.inspector_tab = tab;
                                        cx.notify();
                                    }
                                }))
                            })
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .max_w_full()
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .text_size(px(11.0))
                                    .when(selected, |el| el.font_semibold().text_color(fg))
                                    .when(!selected && !tab_disabled, |el| {
                                        el.font_medium()
                                            .text_color(if show_mod_dot { fg } else { muted_fg })
                                            .hover(move |s| s.text_color(fg))
                                    })
                                    .when(tab_disabled, |el| {
                                        el.font_medium().text_color(tokens.text_tertiary)
                                    })
                                    .child(div().min_w_0().truncate().child(tab.label()))
                                    .when(show_mod_dot, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .size(px(4.0))
                                                .rounded_full()
                                                .bg(tokens.accent_red),
                                        )
                                    }),
                            )
                            .when(selected, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom_0()
                                        .left_1p5()
                                        .right_1p5()
                                        .h(px(2.0))
                                        .rounded_t(px(1.0))
                                        .bg(tokens.accent_red),
                                )
                            })
                    })),
            )
            .child(InstrumentDivider::horizontal());

        let show_fixed_histogram = matches!(active_tab, InspectorTab::Adjust | InspectorTab::Print);
        let fixed_histogram = show_fixed_histogram.then(|| {
            v_flex()
                .flex_none()
                .w_full()
                .child(div().px_3().py_1p5().child(self.histogram.clone()))
                .child(InstrumentDivider::horizontal())
        });

        let reset_section_btn = |id: &'static str,
                                 handler: fn(&mut Self, &mut Window, &mut Context<Self>),
                                 cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .compact()
                .icon(studio_icon(LucideIcon::RotateCcw).size(px(11.0)))
                .accessibility_label(t!("command.reset_section"))
                .tooltip(t!("command.reset_section"))
                .on_click(cx.listener(move |this, _, window, cx| handler(this, window, cx)))
        };

        let scroll_handle = &self.inspector_scrolls[active_tab as usize];
        let mut body = v_flex()
            .id(("inspector-tab-body", active_tab as usize))
            .flex_1()
            .min_h_0()
            .px_3()
            .pt_2()
            .pb_2p5()
            .when(active_tab == InspectorTab::Adjust, |el| el.gap_2())
            .when(active_tab != InspectorTab::Adjust, |el| el.gap_3())
            .track_scroll(scroll_handle)
            .overflow_y_scrollbar();

        match active_tab {
            InspectorTab::Adjust => {
                let exposure_wb_modified = self.exposure_wb_section_modified();
                let tone_modified = self.tone_section_modified();
                let texture_modified = self.texture_section_modified();

                // 1. 曝光与白平衡（黑白负片为曝光与滤镜）
                let exp_title = if is_bw {
                    t!("inspector.exposure_section")
                } else {
                    t!("inspector.exposure_wb_section")
                };
                let mut exp_section = PanelSection::new(exp_title).compact();
                if exposure_wb_modified {
                    exp_section = exp_section.trailing(reset_section_btn(
                        "reset-exposure-wb-section",
                        Self::reset_exposure_wb_section,
                        cx,
                    ));
                }
                let exp_section = exp_section
                    .child(self.control(Param::NegativeExposure).clone())
                    .when(is_bw, |section| {
                        section.child(self.render_lens_filter_row(cx))
                    })
                    .when(!is_bw, |section| {
                        section
                            .child(self.control(Param::Temperature).clone())
                            .child(self.control(Param::Tint).clone())
                    });

                // 2. 影调与色彩（黑白负片仅保留高光与阴影，反差由印放页号数承担）
                let tone_title = if is_bw {
                    t!("inspector.bw_tone_section")
                } else {
                    t!("inspector.tone_section")
                };
                let mut tone_section = PanelSection::new(tone_title).divided().compact();
                if tone_modified {
                    tone_section = tone_section.trailing(reset_section_btn(
                        "reset-tone-section",
                        Self::reset_tone_section,
                        cx,
                    ));
                }
                let tone_section = tone_section
                    .when(!is_bw, |section| {
                        section.child(self.control(Param::Contrast).clone())
                    })
                    .child(self.control(Param::Highlights).clone())
                    .child(self.control(Param::Shadows).clone())
                    .when(!is_bw, |section| {
                        section
                            .child(self.control(Param::Saturation).clone())
                            .child(self.control(Param::ColorDepth).clone())
                    });

                // 3. 胶片质感（光晕、双尺度颗粒、暗角，直接常驻展开）
                let mut texture_section = PanelSection::new(t!("inspector.film_texture_section"))
                    .divided()
                    .compact();
                if texture_modified {
                    texture_section = texture_section.trailing(reset_section_btn(
                        "reset-texture-section",
                        Self::reset_texture_section,
                        cx,
                    ));
                }
                let grain_enabled = self
                    .document
                    .as_ref()
                    .map(|doc| doc.state().grain.is_enabled())
                    .unwrap_or_else(|| Grain::default().is_enabled());
                let texture_section = texture_section
                    .child(self.control(Param::Halation).clone())
                    .child(self.render_grain_roughness_row(cx))
                    .when(grain_enabled, |section| {
                        section.child(self.render_grain_size_row(cx))
                    })
                    .child(self.render_vignette_row(cx));

                body = body
                    .child(exp_section)
                    .child(tone_section)
                    .child(texture_section);
            }
            InspectorTab::Curve => {
                let curve_modified = self.curve_section_modified();
                let mut curve_section = PanelSection::new(t!("inspector.curve_section"));
                if curve_modified {
                    curve_section = curve_section.trailing(
                        Button::new("reset-curve-section")
                            .ghost()
                            .xsmall()
                            .compact()
                            .icon(studio_icon(LucideIcon::RotateCcw).size(px(11.0)))
                            .accessibility_label(t!("curve.reset_all_tooltip"))
                            .tooltip(t!("curve.reset_all_tooltip"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_curve_section(window, cx);
                            })),
                    );
                }
                body = body.child(curve_section.child(self.curve_panel.clone()));
            }
            InspectorTab::Print => {
                let print_modified = self.print_section_modified();
                let medium_plate = self.render_active_medium_plate(is_bw, cx);
                let print_section = if is_bw {
                    let mut section = PanelSection::new(t!("inspector.print"));
                    if print_modified {
                        section = section.trailing(reset_section_btn(
                            "reset-print-section",
                            Self::reset_print_section,
                            cx,
                        ));
                    }
                    section
                        .child(medium_plate)
                        .child(self.render_print_surface_row(cx))
                        .child(self.control(Param::PrintExposure).clone())
                        .child(InstrumentDivider::horizontal())
                        .child(self.control(Param::BwGrade).clone())
                } else {
                    let supports_surface = self.active_supports_print_surface();
                    let mut section = PanelSection::new(t!("inspector.print"));
                    if print_modified {
                        section = section.trailing(reset_section_btn(
                            "reset-print-section",
                            Self::reset_print_section,
                            cx,
                        ));
                    }
                    section
                        .child(medium_plate)
                        .when(supports_surface, |section| {
                            section.child(self.render_print_surface_row(cx))
                        })
                        .child(self.control(Param::PrintExposure).clone())
                        .child(InstrumentDivider::horizontal())
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(muted_fg)
                                        .child(t!("inspector.filtration")),
                                )
                                .child(self.control(Param::Cyan).clone())
                                .child(self.control(Param::Magenta).clone())
                                .child(self.control(Param::Yellow).clone()),
                        )
                };
                body = body.child(print_section);
            }
            InspectorTab::Border => {
                body = body
                    .child(self.render_border_section(cx))
                    .child(self.render_date_stamp_section(cx));
            }
        }

        InstrumentSurface::panel()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(INSPECTOR_WIDTH_REMS))
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(tab_bar)
            .children(fixed_histogram)
            .child(body)
            .into_any_element()
    }

    /// 裁剪模式下的右侧「裁剪与构图」精密仪器面板（EDIT-01，D-44 / D-46）。
    fn render_crop_inspector_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = StudioTokens::of(cx);
        let theme = cx.theme();
        let mono_font = theme.mono_font_family.clone();
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let hover_border = tokens.hairline_border_active;
        let transparent = theme.transparent;

        let comp = self
            .crop_session
            .as_ref()
            .map(|s| s.draft.composition)
            .unwrap_or_default();
        let photo_size = self
            .document
            .as_ref()
            .map(Document::size)
            .unwrap_or_else(|| komo_core::pipeline::Size::new(1, 1));
        let eff_size = comp.effective_size(photo_size);
        let active_preset = AspectPreset::detect(comp.aspect, photo_size);
        let can_reset = !comp.is_default();
        let (is_square, is_landscape, is_portrait) = match comp.aspect {
            Some(a) => (a.width == a.height, a.width > a.height, a.height > a.width),
            None => (
                eff_size.width == eff_size.height,
                eff_size.width > eff_size.height,
                eff_size.height > eff_size.width,
            ),
        };
        let can_flip_orient = !is_square;

        let header = PaneHeader::new(t!("crop.panel_title")).trailing(
            Button::new("crop-panel-close")
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .accessibility_label(t!("crop.cancel"))
                .tooltip(t!("crop.cancel_tooltip"))
                .on_click(cx.listener(|this, _, window, cx| this.cancel_crop(window, cx))),
        );

        let preset_rows: [[(AspectPreset, SharedString, &'static str); 2]; 4] = [
            [
                (
                    AspectPreset::Free,
                    t!("crop.aspect_free").into(),
                    "crop-aspect-free",
                ),
                (
                    AspectPreset::Original,
                    t!("crop.aspect_original").into(),
                    "crop-aspect-orig",
                ),
            ],
            [
                (AspectPreset::Ratio1x1, "1:1".into(), "crop-aspect-1-1"),
                (AspectPreset::Ratio3x2, "3:2".into(), "crop-aspect-3-2"),
            ],
            [
                (AspectPreset::Ratio4x3, "4:3".into(), "crop-aspect-4-3"),
                (AspectPreset::Ratio4x5, "4:5".into(), "crop-aspect-4-5"),
            ],
            [
                (AspectPreset::Ratio16x9, "16:9".into(), "crop-aspect-16-9"),
                (
                    AspectPreset::Ratio65x24,
                    "65:24".into(),
                    "crop-aspect-65-24",
                ),
            ],
        ];

        let mut aspect_grid = v_flex().gap_1p5();
        for row_items in preset_rows {
            let mut row = h_flex().gap_1p5();
            for (preset, label, id) in row_items {
                let selected = active_preset == Some(preset);
                row = row.child(
                    h_flex()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .h(px(26.0))
                        .px_2()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .font_family(
                            if matches!(preset, AspectPreset::Free | AspectPreset::Original) {
                                theme.font_family.clone()
                            } else {
                                mono_font.clone()
                            },
                        )
                        .text_xs()
                        .when(selected, |el| el.font_semibold())
                        .text_color(if selected { fg } else { muted_fg })
                        .instrument_surface(
                            if selected {
                                InstrumentTier::KeycapActive
                            } else {
                                InstrumentTier::Keycap
                            },
                            cx,
                        )
                        .rounded(tokens.control_radius)
                        .when(!selected, |el| {
                            el.hover(move |s| s.border_color(hover_border).text_color(fg))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.crop_set_aspect(preset, cx);
                        }))
                        .when(selected, |btn| {
                            btn.child(div().size(px(4.0)).rounded_full().bg(tokens.accent_red))
                        })
                        .child(label),
                );
            }
            aspect_grid = aspect_grid.child(row);
        }

        let orient_switch = InstrumentSurface::recessed()
            .flex()
            .flex_row()
            .w_full()
            .p(px(2.0))
            .gap(px(2.0))
            .opacity(if can_flip_orient { 1.0 } else { 0.45 })
            .child(
                h_flex()
                    .id("crop-orient-landscape")
                    .flex_1()
                    .h(px(24.0))
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded(tokens.segment_radius)
                    .border_1()
                    .text_xs()
                    .when(can_flip_orient, |el| el.cursor_pointer())
                    .when(is_landscape, |el| {
                        el.font_semibold()
                            .text_color(fg)
                            .instrument_surface(InstrumentTier::KeycapActive, cx)
                    })
                    .when(!is_landscape, |el| {
                        el.border_color(transparent)
                            .text_color(muted_fg)
                            .when(can_flip_orient, |el| el.hover(move |s| s.text_color(fg)))
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("crop.orientation_tooltip")))
                            .build(window, cx)
                    })
                    .when(can_flip_orient, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.crop_set_orientation(true, cx);
                        }))
                    })
                    .child(
                        studio_icon(LucideIcon::RectangleHorizontal)
                            .xsmall()
                            .text_color(if is_landscape { fg } else { muted_fg }),
                    )
                    .child(t!("crop.orientation_landscape")),
            )
            .child(
                h_flex()
                    .id("crop-orient-portrait")
                    .flex_1()
                    .h(px(24.0))
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded(tokens.segment_radius)
                    .border_1()
                    .text_xs()
                    .when(can_flip_orient, |el| el.cursor_pointer())
                    .when(is_portrait, |el| {
                        el.font_semibold()
                            .text_color(fg)
                            .instrument_surface(InstrumentTier::KeycapActive, cx)
                    })
                    .when(!is_portrait, |el| {
                        el.border_color(transparent)
                            .text_color(muted_fg)
                            .when(can_flip_orient, |el| el.hover(move |s| s.text_color(fg)))
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("crop.orientation_tooltip")))
                            .build(window, cx)
                    })
                    .when(can_flip_orient, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.crop_set_orientation(false, cx);
                        }))
                    })
                    .child(
                        studio_icon(LucideIcon::RectangleVertical)
                            .xsmall()
                            .text_color(if is_portrait { fg } else { muted_fg }),
                    )
                    .child(t!("crop.orientation_portrait")),
            );

        let transform_row = h_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .id("crop-rotate-ccw")
                    .flex_1()
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .instrument_surface(InstrumentTier::Keycap, cx)
                    .rounded(tokens.control_radius)
                    .hover(move |s| s.border_color(hover_border))
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("crop.rotate_ccw"))).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.crop_rotate_ccw(cx)))
                    .child(studio_icon(LucideIcon::RotateCcw).xsmall().text_color(fg)),
            )
            .child(
                h_flex()
                    .id("crop-rotate-cw")
                    .flex_1()
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .instrument_surface(InstrumentTier::Keycap, cx)
                    .rounded(tokens.control_radius)
                    .hover(move |s| s.border_color(hover_border))
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("crop.rotate_cw"))).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.crop_rotate_cw(cx)))
                    .child(studio_icon(LucideIcon::RotateCw).xsmall().text_color(fg)),
            )
            .child(
                h_flex()
                    .id("crop-mirror-x")
                    .flex_1()
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .cursor_pointer()
                    .instrument_surface(
                        if comp.mirror_x {
                            InstrumentTier::KeycapActive
                        } else {
                            InstrumentTier::Keycap
                        },
                        cx,
                    )
                    .rounded(tokens.control_radius)
                    .when(!comp.mirror_x, |el| {
                        el.hover(move |s| s.border_color(hover_border))
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("crop.mirror_x"))).build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.crop_toggle_mirror_x(window, cx)),
                    )
                    .child(
                        studio_icon(LucideIcon::FlipHorizontal2)
                            .xsmall()
                            .text_color(fg),
                    )
                    .when(comp.mirror_x, |btn| {
                        btn.child(div().size(px(4.0)).rounded_full().bg(tokens.accent_red))
                    }),
            );

        let size_readout = InstrumentSurface::recessed()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2p5()
            .py_1p5()
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child(t!("crop.output_size")),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .font_family(mono_font.clone())
                    .text_size(px(11.0))
                    .child(
                        div()
                            .text_color(muted_fg)
                            .child(format!("{}×{}", photo_size.width, photo_size.height)),
                    )
                    .child(div().text_color(tokens.text_tertiary).child("→"))
                    .child(
                        div()
                            .font_semibold()
                            .text_color(if can_reset { tokens.accent_red } else { fg })
                            .child(format!("{}×{}", eff_size.width, eff_size.height)),
                    ),
            );

        let body = v_flex()
            .id("inspector-crop")
            .flex_1()
            .min_h_0()
            .px_3()
            .pt_2()
            .pb_3()
            .gap_3()
            .overflow_y_scrollbar()
            .child(size_readout)
            .child(
                PanelSection::new(t!("crop.aspect_section"))
                    .child(aspect_grid)
                    .child(orient_switch),
            )
            .child(
                PanelSection::new(t!("crop.transform_section"))
                    .divided()
                    .child(transform_row),
            )
            .child(
                PanelSection::new(t!("crop.straighten_section"))
                    .divided()
                    .child(self.straighten_control.clone()),
            );

        let footer =
            v_flex()
                .flex_none()
                .child(InstrumentDivider::horizontal())
                .child(
                    v_flex()
                        .px_3()
                        .py_2p5()
                        .gap_2()
                        .child(
                            Button::new("crop-panel-reset")
                                .outline()
                                .small()
                                .w_full()
                                .icon(studio_icon(LucideIcon::RotateCcw).xsmall())
                                .label(t!("crop.reset"))
                                .tooltip(t!("crop.reset_tooltip"))
                                .disabled(!can_reset)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_crop_draft(window, cx)
                                })),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("crop-panel-cancel")
                                        .outline()
                                        .small()
                                        .flex_1()
                                        .label(t!("crop.cancel"))
                                        .tooltip(t!("crop.cancel_tooltip"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_crop(window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("crop-panel-confirm")
                                        .primary()
                                        .small()
                                        .flex_1()
                                        .icon(studio_icon(LucideIcon::Check).xsmall())
                                        .label(t!("crop.confirm"))
                                        .tooltip(t!("crop.confirm_tooltip"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_crop(window, cx)
                                        })),
                                ),
                        ),
                );

        InstrumentSurface::panel()
            .flex()
            .flex_col()
            .flex_none()
            .w(rems(INSPECTOR_WIDTH_REMS))
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(body)
            .child(footer)
            .into_any_element()
    }

    /// “胶片质感”节的双尺度颗粒粗糙度（D-50，胶片模型规格第 19.4 节）。
    fn render_grain_roughness_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let roughness = self
            .document
            .as_ref()
            .map(|doc| doc.state().grain.roughness)
            .unwrap_or_default();
        let selected = GrainRoughness::ALL
            .iter()
            .position(|r| *r == roughness)
            .unwrap_or(1);
        let labels = [
            t!("inspector.grain_off"),
            t!("inspector.grain_weak"),
            t!("inspector.grain_medium"),
            t!("inspector.grain_strong"),
        ];
        let mut switch = PillSwitch::new("grain-roughness", selected, t!("inspector.grain"));
        for label in &labels {
            switch = switch.option(label.clone(), label.clone());
        }
        self.render_switch_row(
            SwitchRow {
                id: "grain-roughness-label",
                label: t!("inspector.grain").into(),
                tooltip: t!("inspector.grain_tooltip").into(),
                value: labels[selected].clone().into(),
                modified: roughness != GrainRoughness::default(),
            },
            switch,
            |editor, index, window, cx| {
                editor.on_grain_roughness(GrainRoughness::ALL[index], window, cx)
            },
            |editor, window, cx| editor.on_grain_roughness(GrainRoughness::default(), window, cx),
            cx,
        )
    }

    /// “胶片质感”节的双尺度颗粒尺寸（粗糙度选「关」时折叠隐藏，保留原选值）。
    fn render_grain_size_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let size = self
            .document
            .as_ref()
            .map(|doc| doc.state().grain.size)
            .unwrap_or_default();
        let selected = GrainSize::ALL.iter().position(|s| *s == size).unwrap_or(0);
        let labels = [
            t!("inspector.grain_size_small"),
            t!("inspector.grain_size_medium"),
            t!("inspector.grain_size_large"),
        ];
        let scales = ["1.0×", "1.4×", "1.9×"];
        let mut switch = PillSwitch::new("grain-size", selected, t!("inspector.grain_size"));
        for (label, scale) in labels.iter().zip(scales) {
            switch = switch.option(label.clone(), format!("{} · {}", label, scale));
        }
        self.render_switch_row(
            SwitchRow {
                id: "grain-size-label",
                label: t!("inspector.grain_size").into(),
                tooltip: t!("inspector.grain_size_tooltip").into(),
                value: labels[selected].clone().into(),
                modified: size != GrainSize::default(),
            },
            switch,
            |editor, index, window, cx| editor.on_grain_size(GrainSize::ALL[index], window, cx),
            |editor, window, cx| editor.on_grain_size(GrainSize::default(), window, cx),
            cx,
        )
    }

    /// 一个分段胶囊参数：标签（不是默认值时带指示点，双击复位）和右边的当前值一行，下面一条整宽的胶囊，
    /// 左右两端和数值参数的脊线对齐。
    fn render_switch_row(
        &self,
        row: SwitchRow,
        switch: PillSwitch,
        on_change: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
        on_reset: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let disabled = self.document.is_none();
        let editor = cx.entity().downgrade();
        let switch = switch
            .stretch()
            .disabled(disabled)
            .on_change(move |index, window, cx| {
                let _ = editor.update(cx, |editor, cx| on_change(editor, index, window, cx));
            });
        let SwitchRow {
            id,
            label,
            tooltip,
            value,
            modified,
        } = row;
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .id(id)
                            .items_center()
                            .gap_1p5()
                            .tooltip(move |window, cx| {
                                Tooltip::new(tooltip.clone()).build(window, cx)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    if event.click_count >= 2 {
                                        on_reset(this, window, cx);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if disabled {
                                        tokens.text_tertiary
                                    } else {
                                        tokens.text_primary
                                    })
                                    .child(label),
                            )
                            .when(modified && !disabled, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .size(px(4.0))
                                        .rounded_full()
                                        .bg(tokens.accent_red),
                                )
                            }),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(11.0))
                            .text_color(if modified && !disabled {
                                tokens.accent_red
                            } else {
                                tokens.text_secondary
                            })
                            .child(value),
                    ),
            )
            .child(switch)
            .into_any_element()
    }

    /// 黑白负片的镜头滤镜（第 22.2 节）：和画幅同一种分段胶囊行，胶囊上带滤片色点，
    /// 右边是 WRATTEN 编号。
    fn render_lens_filter_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let filter = self
            .document
            .as_ref()
            .map(|document| document.state().film.bw_filter)
            .unwrap_or_default();
        let switch = BwFilter::ALL.iter().fold(
            PillSwitch::new("lens-filter", filter.index(), t!("inspector.lens_filter")),
            |switch, filter| {
                let (label, description) = lens_filter_text(*filter);
                let dot = match filter {
                    BwFilter::None => None,
                    BwFilter::Yellow => Some(tokens.lens_yellow),
                    BwFilter::Orange => Some(tokens.lens_orange),
                    BwFilter::Red => Some(tokens.lens_red),
                    BwFilter::Green => Some(tokens.lens_green),
                };
                match dot {
                    Some(dot) => switch.option_with_dot(label, description, dot),
                    None => switch.option(label, description),
                }
            },
        );
        let value: SharedString = match filter.wratten() {
            Some(number) => format!("No. {number}").into(),
            None => t!("inspector.lens_none").into(),
        };
        self.render_switch_row(
            SwitchRow {
                id: "lens-filter-label",
                label: t!("inspector.lens_filter").into(),
                tooltip: t!("inspector.lens_filter_tooltip").into(),
                value,
                modified: filter != BwFilter::None,
            },
            switch,
            |editor, index, window, cx| editor.on_bw_filter(BwFilter::ALL[index], window, cx),
            |editor, window, cx| editor.on_bw_filter(BwFilter::None, window, cx),
            cx,
        )
    }

    /// “印放”节的相纸表面质感（胶片模型规格第 25.2 节，补充 D-28）：仅反射相纸显示，
    /// 电影正片、底片直扫与反转片隐藏并保留原值。右侧以等宽字体显示表面眩光百分比。
    fn render_print_surface_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = self
            .document
            .as_ref()
            .map(|document| document.state().print.surface)
            .unwrap_or_default();
        let switch = PrintSurface::ALL.iter().fold(
            PillSwitch::new(
                "print-surface",
                surface.index(),
                t!("inspector.print_surface"),
            ),
            |switch, s| {
                let (label, description) = print_surface_text(*s);
                switch.option(label, description)
            },
        );
        let flare_pct = surface.flare() * 100.0;
        let value: SharedString = if flare_pct == 0.0 {
            "0%".into()
        } else {
            format!("{flare_pct:.1}%").into()
        };
        self.render_switch_row(
            SwitchRow {
                id: "print-surface-label",
                label: t!("inspector.print_surface").into(),
                tooltip: t!("inspector.print_surface_tooltip").into(),
                value,
                modified: surface != PrintSurface::default(),
            },
            switch,
            |editor, index, window, cx| {
                editor.on_print_surface(PrintSurface::ALL[index], window, cx)
            },
            |editor, window, cx| editor.on_print_surface(PrintSurface::default(), window, cx),
            cx,
        )
    }

    /// 印放页顶部的当前相纸 / 印放工艺仪器铭牌：与左栏相纸状态实时联动，支持点击锁定标解锁自动匹配。
    fn render_active_medium_plate(&self, is_bw: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let disabled = self.document.is_none();

        let (medium_name, craft_badge, is_locked) = if let Some(doc) = &self.document {
            let state = doc.state();
            if is_bw {
                let name = self
                    .library
                    .get(&state.print.bw_paper)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| state.print.bw_paper.clone());
                (name, "B&W", false)
            } else if let Some(profile) = DirectScanProfile::from_id(&state.print.paper) {
                let name = match profile {
                    DirectScanProfile::Standard => {
                        t!("inspector.direct_neg_scan_standard_full").into_owned()
                    }
                    DirectScanProfile::Soft => {
                        t!("inspector.direct_neg_scan_soft_full").into_owned()
                    }
                };
                (name, "SCAN", doc.paper_locked())
            } else {
                let stock = self.library.get(&state.print.paper);
                let name = stock
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| state.print.paper.clone());
                let badge = if self.supports_print_surface(state) {
                    "RA-4"
                } else {
                    "CINE"
                };
                (name, badge, doc.paper_locked())
            }
        } else {
            ("—".to_owned(), "RA-4", false)
        };

        let status_pill: Option<AnyElement> = if !is_bw && !disabled {
            if is_locked {
                let tip: SharedString = t!("inspector.paper_locked_tooltip").into();
                Some(
                    h_flex()
                        .id("print-tab-unlock-paper")
                        .items_center()
                        .gap_1()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded(tokens.segment_radius)
                        .instrument_surface(InstrumentTier::Keycap, cx)
                        .cursor_pointer()
                        .hover(move |s| s.border_color(tokens.hairline_border_active))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.unlock_paper(window, cx)))
                        .child(
                            studio_icon(LucideIcon::Lock)
                                .size(px(9.5))
                                .text_color(tokens.accent_red),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .font_medium()
                                .text_color(tokens.text_primary)
                                .child(t!("inspector.paper_locked_tag")),
                        )
                        .into_any_element(),
                )
            } else {
                Some(
                    div()
                        .text_size(px(9.5))
                        .text_color(tokens.text_tertiary)
                        .child(t!("inspector.paper_auto_tag"))
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        InstrumentSurface::recessed()
            .w_full()
            .px_2p5()
            .py_1p5()
            .flex()
            .flex_col()
            .gap_1()
            .when(disabled, |el| el.opacity(0.5))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_medium()
                            .text_color(tokens.text_tertiary)
                            .child(t!("inspector.active_medium_label")),
                    )
                    .child(
                        h_flex().items_center().gap_1().children(status_pill).child(
                            InstrumentSurface::badge()
                                .px_1p5()
                                .py(px(0.5))
                                .font_family(mono_font)
                                .text_size(px(9.0))
                                .font_medium()
                                .text_color(tokens.text_secondary)
                                .child(craft_badge),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_xs()
                    .font_semibold()
                    .text_color(tokens.text_primary)
                    .child(medium_name),
            )
            .into_any_element()
    }

    /// 右栏“边框”工作页（UX-09 / D-47，`docs/specs/border.md`）：
    /// 2 列可视化矢量缩略图卡片网格（无边框 + 6 款实体边框），选中后按样式按需展开宽度、纸色与内黑边。
    fn render_border_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let disabled = self.document.is_none();
        let border = self
            .document
            .as_ref()
            .map(|doc| doc.state().border.clone())
            .unwrap_or_default();
        let style_modified = border.style != BorderStyle::default();
        let style_tip: SharedString = t!("inspector.border_style_tooltip").into();

        // 样式标题行（双击复位为无边框 + 右侧显示当前样式名）
        let style_header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .id("border-style-label")
                    .items_center()
                    .gap_1p5()
                    .tooltip(move |window, cx| Tooltip::new(style_tip.clone()).build(window, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if event.click_count >= 2 {
                                this.on_border_style(BorderStyle::default(), window, cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(if disabled {
                                tokens.text_tertiary
                            } else {
                                tokens.text_primary
                            })
                            .child(t!("inspector.border_style")),
                    )
                    .when(style_modified && !disabled, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(4.0))
                                .rounded_full()
                                .bg(tokens.accent_red),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(if style_modified && !disabled {
                        tokens.accent_red
                    } else {
                        tokens.text_secondary
                    })
                    .child(border_style_text(border.style).0),
            );

        // 2 列可视化边框缩略图机械卡片网格（7 项：4 行，末行左对齐单格配占位格保持等宽）
        let hover_border = tokens.hairline_border_active;
        let mut style_grid = v_flex().w_full().gap_1p5();
        for (row_idx, chunk) in BorderStyle::ALL.chunks(2).enumerate() {
            let mut row = h_flex().w_full().gap_1p5();
            for (col_idx, &style) in chunk.iter().enumerate() {
                let selected = style == border.style;
                let (label, tip) = border_style_text(style);
                let card = v_flex()
                    .id(("border-style-card", row_idx * 2 + col_idx))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .p_1p5()
                    .gap_1()
                    .items_center()
                    .overflow_hidden()
                    .instrument_surface(
                        if selected {
                            InstrumentTier::KeycapActive
                        } else {
                            InstrumentTier::Keycap
                        },
                        cx,
                    )
                    .rounded(tokens.control_radius)
                    .when(!disabled, |el| el.cursor_pointer())
                    .when(disabled, |el| el.opacity(0.5))
                    .when(!selected && !disabled, |el| {
                        el.hover(move |s| s.border_color(hover_border))
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .when(!disabled, |el| {
                        el.on_click(cx.listener(move |this, _, window, cx| {
                            if this
                                .document
                                .as_ref()
                                .is_some_and(|d| d.state().border.style != style)
                            {
                                this.on_border_style(style, window, cx);
                            }
                        }))
                    })
                    .when(selected, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(3.0))
                                .bottom(px(3.0))
                                .w(px(2.5))
                                .rounded_r(px(1.5))
                                .bg(tokens.accent_red),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(4.5))
                                .right(px(4.5))
                                .size(px(4.0))
                                .rounded_full()
                                .bg(tokens.accent_red),
                        )
                    })
                    .child(
                        BorderStyleThumbnail::new(style)
                            .selected(selected)
                            .disabled(disabled),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(px(10.5))
                            .when(selected, |el| {
                                el.font_semibold().text_color(tokens.text_primary)
                            })
                            .when(!selected, |el| {
                                el.font_medium().text_color(tokens.text_secondary)
                            })
                            .child(label),
                    );
                row = row.child(card);
            }
            if chunk.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            style_grid = style_grid.child(row);
        }

        let mut section = PanelSection::new(t!("inspector.border"));
        if self.border_section_modified() {
            section = section.trailing(
                Button::new("reset-border-section")
                    .ghost()
                    .xsmall()
                    .compact()
                    .icon(studio_icon(LucideIcon::RotateCcw).size(px(11.0)))
                    .accessibility_label(t!("command.reset_section"))
                    .tooltip(t!("command.reset_section"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reset_border_section(window, cx);
                    })),
            );
        }

        let has_sub_controls = border.style.supports_width() || border.style == BorderStyle::Paper;
        let section = section
            .child(v_flex().gap_1p5().child(style_header).child(style_grid))
            .when(has_sub_controls, |section| {
                section.child(InstrumentDivider::horizontal())
            })
            .when(border.style.supports_width(), |section| {
                section.child(self.control(Param::BorderWidth).clone())
            });

        if border.style == BorderStyle::Paper {
            let tone_idx = PaperBorderTone::ALL
                .iter()
                .position(|t| *t == border.paper_tone)
                .unwrap_or(0);
            let tone_switch = PaperBorderTone::ALL.iter().fold(
                PillSwitch::new(
                    "border-paper-tone",
                    tone_idx,
                    t!("inspector.border_paper_tone"),
                ),
                |switch, tone| {
                    let (label, description) = paper_border_tone_text(*tone);
                    switch.option(label, description)
                },
            );
            let tone_row = self.render_switch_row(
                SwitchRow {
                    id: "border-paper-tone-label",
                    label: t!("inspector.border_paper_tone").into(),
                    tooltip: t!("inspector.border_paper_tone_tooltip").into(),
                    value: paper_border_tone_text(border.paper_tone).0,
                    modified: border.paper_tone != PaperBorderTone::default(),
                },
                tone_switch,
                |editor, index, window, cx| {
                    editor.on_border_paper_tone(PaperBorderTone::ALL[index], window, cx)
                },
                |editor, window, cx| {
                    editor.on_border_paper_tone(PaperBorderTone::default(), window, cx)
                },
                cx,
            );

            let inner_idx = usize::from(border.inner_black);
            let inner_switch = PillSwitch::new(
                "border-inner-black",
                inner_idx,
                t!("inspector.border_inner_black"),
            )
            .option(
                t!("inspector.border_off"),
                t!("inspector.border_inner_black_tooltip"),
            )
            .option(
                t!("inspector.border_on"),
                t!("inspector.border_inner_black_tooltip"),
            );
            let inner_row = self.render_switch_row(
                SwitchRow {
                    id: "border-inner-black-label",
                    label: t!("inspector.border_inner_black").into(),
                    tooltip: t!("inspector.border_inner_black_tooltip").into(),
                    value: if border.inner_black {
                        t!("inspector.border_on").into()
                    } else {
                        t!("inspector.border_off").into()
                    },
                    modified: !border.inner_black,
                },
                inner_switch,
                |editor, index, window, cx| editor.on_border_inner_black(index != 0, window, cx),
                |editor, window, cx| editor.on_border_inner_black(true, window, cx),
                cx,
            );

            section.child(tone_row).child(inner_row)
        } else {
            section
        }
    }

    /// 胶片日期印记分组（CAM-04 / D-48）：3 档模式开关 + 深炭暗房预览槽 + 缺失 EXIF 时间清晰提示。
    fn render_date_stamp_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = StudioTokens::of(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let disabled = self.document.is_none();
        let mode = self
            .document
            .as_ref()
            .map(|doc| doc.state().date_stamp.mode)
            .unwrap_or_default();
        let capture_time = self.document.as_ref().and_then(Document::capture_time);
        let modified = mode != DateStampMode::Off;

        let mode_idx = DateStampMode::ALL
            .iter()
            .position(|m| *m == mode)
            .unwrap_or(0);
        let mode_switch = DateStampMode::ALL.iter().fold(
            PillSwitch::new("date-stamp-mode", mode_idx, t!("inspector.date_stamp_mode")),
            |switch, m| {
                let (label, desc) = date_stamp_mode_text(*m);
                switch.option(label, desc)
            },
        );
        let mode_row = self.render_switch_row(
            SwitchRow {
                id: "date-stamp-mode-label",
                label: t!("inspector.date_stamp_mode").into(),
                tooltip: t!("inspector.date_stamp_mode_tooltip").into(),
                value: date_stamp_mode_text(mode).0,
                modified,
            },
            mode_switch,
            |editor, index, window, cx| {
                editor.on_date_stamp_mode(DateStampMode::ALL[index], window, cx)
            },
            |editor, window, cx| editor.on_date_stamp_mode(DateStampMode::Off, window, cx),
            cx,
        );

        let mut section = PanelSection::new(t!("inspector.date_stamp"));
        if self.date_stamp_section_modified() {
            section = section.trailing(
                Button::new("reset-date-stamp-section")
                    .ghost()
                    .xsmall()
                    .compact()
                    .icon(studio_icon(LucideIcon::RotateCcw).size(px(11.0)))
                    .accessibility_label(t!("command.reset_section"))
                    .tooltip(t!("command.reset_section"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reset_date_stamp_section(window, cx);
                    })),
            );
        }

        // 深炭光学凹槽印记预览条：有拍摄时间时展示本张照片实际将印出的字符串；关闭态以低调预览帮用户直观理解样式。
        let preview_sample: SharedString = match capture_time {
            Some(dt) => {
                let preview_mode = match mode {
                    DateStampMode::Off => DateStampMode::Date,
                    active => active,
                };
                dt.format_stamp(preview_mode).unwrap_or_default().into()
            }
            None => match mode {
                DateStampMode::DateTime => "12 13 16:28".into(),
                DateStampMode::Off | DateStampMode::Date => "'26 12 13".into(),
            },
        };
        let stamp_active = !disabled && modified && capture_time.is_some();
        let stamp_text_color = if stamp_active {
            tokens.lens_orange
        } else {
            tokens.hud_overlay_text.opacity(0.38)
        };

        let preview_slot = h_flex()
            .w_full()
            .h(px(34.0))
            .px_2p5()
            .items_center()
            .justify_between()
            .gap_2()
            .rounded(tokens.control_radius)
            .bg(tokens.bezel_bg)
            .border_1()
            .border_color(if stamp_active {
                tokens.hairline_border_active
            } else {
                tokens.hairline_border
            })
            .when(disabled, |el| el.opacity(0.5))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(tokens.hud_overlay_text.opacity(0.60))
                    .child(t!("inspector.date_stamp_preview")),
            )
            .child(
                div()
                    .font_family(mono_font)
                    .font_semibold()
                    .text_size(px(13.0))
                    .text_color(stamp_text_color)
                    .child(preview_sample),
            );

        let show_missing_notice = !disabled && capture_time.is_none();
        let missing_notice = div()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded(tokens.control_radius)
            .bg(tokens.notice_bg)
            .border_1()
            .border_color(tokens.notice_border)
            .text_size(px(11.0))
            .text_color(tokens.notice_fg)
            .child(t!("inspector.date_stamp_missing_time"));

        section
            .child(mode_row)
            .child(preview_slot)
            .when(show_missing_notice, |sec| sec.child(missing_notice))
    }

    /// 底部照片条面板（Filmstrip，可按 ⌘⇧B / Ctrl+Shift+B 折叠）：左目录工具头 + CNC 竖缝 + 右横向异步缩略图条。
    fn render_filmstrip_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let tokens = StudioTokens::of(cx);
        let fg = tokens.text_primary;
        let muted_fg = tokens.text_secondary;
        let hover_border = tokens.hairline_border_active;
        let mono_font = theme.mono_font_family.clone();

        let current_doc_path = self.document.as_ref().map(Document::path);
        let visible_indices = self.visible_filmstrip_indices();
        let total_photos = visible_indices.len();
        let active_pos = current_doc_path.and_then(|current| {
            visible_indices
                .iter()
                .position(|&idx| self.browser_entries[idx].path.as_path() == current)
        });

        let header_title: SharedString = if let Some(dir) = self.browser_dir.as_deref() {
            folder_display_name(dir)
        } else if self.filmstrip_is_queue && !self.browser_entries.is_empty() {
            t!("browser.queue_title").into()
        } else {
            t!("browser.title").into()
        };

        let count_text: SharedString = match active_pos {
            Some(pos) => t!(
                "browser.photo_progress",
                current = pos + 1,
                total = total_photos
            )
            .into(),
            None => t!("browser.photo_count", count = total_photos).into(),
        };

        let sort_mode_label = match self.filmstrip_sort {
            FilmstripSort::Name => t!("browser.sort_name"),
            FilmstripSort::Time => t!("browser.sort_time"),
        };
        let sort_tooltip: SharedString =
            t!("browser.sort_toggle_tooltip", mode = sort_mode_label).into();
        let dedup_tooltip: SharedString = if self.dedup_raw_jpg {
            t!("browser.dedup_raw_jpg_on").into()
        } else {
            t!("browser.dedup_raw_jpg_off").into()
        };
        let dedup_active = self.dedup_raw_jpg;
        let has_entries = !self.browser_entries.is_empty();

        let left_controls = v_flex()
            .flex_none()
            .w(px(164.0))
            .h_full()
            .px_2p5()
            .py_2()
            .justify_between()
            .child(
                v_flex()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                Icon::new(IconName::FolderOpen)
                                    .xsmall()
                                    .text_color(muted_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(header_title),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_size(px(10.5))
                                    .text_color(muted_fg)
                                    .child(count_text),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("filmstrip-sort-toggle")
                                            .px_1()
                                            .py(px(1.0))
                                            .rounded(tokens.badge_radius)
                                            .cursor_pointer()
                                            .font_family(mono_font.clone())
                                            .text_size(px(9.5))
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(sort_tooltip.clone()).build(window, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_filmstrip_sort(cx)
                                            }))
                                            .child(match self.filmstrip_sort {
                                                FilmstripSort::Name => t!("browser.sort_name"),
                                                FilmstripSort::Time => t!("browser.sort_time"),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("filmstrip-dedup-toggle")
                                            .px_1()
                                            .py(px(1.0))
                                            .rounded(tokens.badge_radius)
                                            .cursor_pointer()
                                            .font_family(mono_font.clone())
                                            .text_size(px(9.0))
                                            .when(dedup_active, |el| {
                                                el.instrument_surface(
                                                    InstrumentTier::KeycapActive,
                                                    cx,
                                                )
                                                .font_semibold()
                                                .text_color(fg)
                                            })
                                            .when(!dedup_active, |el| {
                                                el.text_color(tokens.text_tertiary)
                                                    .hover(move |s| s.text_color(fg))
                                            })
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(dedup_tooltip.clone())
                                                    .build(window, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_dedup_raw_jpg(cx)
                                            }))
                                            .child(t!("browser.dedup_badge")),
                                    ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Button::new("filmstrip-open-folder")
                            .ghost()
                            .xsmall()
                            .compact()
                            .flex_1()
                            .icon(IconName::FolderOpen)
                            .label(t!("browser.open_folder_short"))
                            .accessibility_label(t!("browser.open_folder"))
                            .tooltip(t!("browser.open_folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_folder_dialog(window, cx)
                            })),
                    )
                    .child(
                        Button::new("filmstrip-add-photos")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .accessibility_label(t!("browser.add_photos"))
                            .tooltip(t!("browser.add_photos"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_photos_dialog(window, cx)
                            })),
                    )
                    .when(has_entries, |row| {
                        row.child(
                            Button::new("filmstrip-clear-queue")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Delete)
                                .accessibility_label(t!("browser.clear_queue"))
                                .tooltip(t!("browser.clear_queue"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.clear_filmstrip_queue(cx)),
                                ),
                        )
                    }),
            );

        let strip_body: AnyElement = if let Some(error) = &self.browser_error {
            h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .px_3()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(t!("browser.read_failed", detail = error)),
                )
                .child(
                    Button::new("filmstrip-retry-folder")
                        .outline()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .label(t!("browser.open_folder"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_folder_dialog(window, cx)),
                        ),
                )
                .into_any_element()
        } else if visible_indices.is_empty() {
            h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .px_4()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(if self.browser_dir.is_some() {
                            t!("browser.empty_folder")
                        } else {
                            t!("browser.filmstrip_empty")
                        }),
                )
                .into_any_element()
        } else {
            let scroll_handle = self.filmstrip_scroll.clone();
            h_flex()
                .id("filmstrip-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .px_2()
                .py_1p5()
                .gap_1p5()
                .items_center()
                .track_scroll(&self.filmstrip_scroll)
                .overflow_x_scrollbar()
                .on_scroll(move |event: &ScrollEvent, _, _| {
                    // 鼠标垂直滚轮自动转为横向滚动照片条（与 Lightroom / Capture One 习惯一致）。
                    let delta = match event.delta {
                        ScrollDelta::Lines(lines) => {
                            if lines.x.abs() > 1e-4 {
                                lines.x * 48.0
                            } else {
                                lines.y * 48.0
                            }
                        }
                        ScrollDelta::Pixels(pixels) => {
                            let px_x = pixels.x.as_f32();
                            let px_y = pixels.y.as_f32();
                            if px_x.abs() > px_y.abs() {
                                return;
                            }
                            px_y
                        }
                    };
                    if delta.abs() < 1e-4 {
                        return;
                    }
                    let current = scroll_handle.offset();
                    let max_scroll = scroll_handle.max_offset().x.as_f32().max(0.0);
                    let next_x = (current.x.as_f32() + delta).clamp(-max_scroll, 0.0);
                    scroll_handle.set_offset(point(px(next_x), current.y));
                })
                .children(visible_indices.into_iter().map(|idx| {
                    let entry = &self.browser_entries[idx];
                    let is_active = current_doc_path.is_some_and(|p| p == entry.path.as_path());
                    let entry_path = entry.path.clone();
                    let name = entry.name.clone();
                    let format_tag = entry.format_tag;
                    let has_sidecar = entry.has_sidecar;
                    let thumb = self.filmstrip_thumbs.get(&entry.path);
                    let tip_name = name.clone();

                    let quiet_bg = tokens.surface_key.opacity(0.50);
                    let quiet_border = tokens.hairline_border.opacity(0.55);
                    let hover_bg = tokens.surface_key;

                    v_flex()
                        .id(("filmstrip-item", idx))
                        .relative()
                        .flex_none()
                        .w(px(84.0))
                        .h(px(78.0))
                        .p(px(3.0))
                        .gap(px(3.0))
                        .items_center()
                        .overflow_hidden()
                        .when(is_active, |el| {
                            el.instrument_surface(InstrumentTier::KeycapActive, cx)
                        })
                        .when(!is_active, |el| {
                            el.bg(quiet_bg).border_1().border_color(quiet_border)
                        })
                        .rounded(tokens.control_radius)
                        .cursor_pointer()
                        .tooltip(move |window, cx| Tooltip::new(tip_name.clone()).build(window, cx))
                        .when(!is_active, |card| {
                            card.hover(move |s| s.border_color(hover_border).bg(hover_bg))
                        })
                        .when(is_active, |card| {
                            card.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(px(3.0))
                                    .bottom(px(3.0))
                                    .w(px(2.5))
                                    .rounded_r(px(1.5))
                                    .bg(tokens.accent_red),
                            )
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this
                                .document
                                .as_ref()
                                .is_some_and(|d| d.path() == entry_path.as_path())
                            {
                                this.open_path(entry_path.clone(), window, cx);
                            }
                        }))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(56.0))
                                .rounded(tokens.segment_radius)
                                .overflow_hidden()
                                .bg(tokens.stage_surface)
                                .child(match thumb {
                                    Some(t) => {
                                        render_thumb_tile_canvas(t.image.clone(), t.size, px(3.0))
                                            .into_any_element()
                                    }
                                    None => v_flex()
                                        .size_full()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            studio_icon(LucideIcon::Image)
                                                .xsmall()
                                                .text_color(tokens.text_tertiary),
                                        )
                                        .into_any_element(),
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .bottom_0p5()
                                        .left_0p5()
                                        .px_1()
                                        .rounded(px(2.5))
                                        .bg(tokens.hud_overlay_fill.opacity(0.85))
                                        .font_family(mono_font.clone())
                                        .text_size(px(7.5))
                                        .line_height(relative(1.2))
                                        .text_color(tokens.hud_overlay_text.opacity(0.90))
                                        .child(format_tag),
                                )
                                .when(has_sidecar, |frame| {
                                    frame.child(
                                        div()
                                            .absolute()
                                            .top_1()
                                            .right_1()
                                            .size(px(5.0))
                                            .rounded_full()
                                            .bg(tokens.accent_red),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(px(9.5))
                                .when(is_active, |el| el.font_semibold())
                                .text_color(if is_active { fg } else { tokens.text_tertiary })
                                .child(name),
                        )
                }))
                .into_any_element()
        };

        InstrumentSurface::panel()
            .flex()
            .flex_row()
            .flex_none()
            .w_full()
            .h(rems(FILMSTRIP_HEIGHT_REMS))
            .overflow_hidden()
            .child(left_controls)
            .child(InstrumentDivider::vertical())
            .child(strip_body)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 统一释放旧批次/切目录后不再使用的缩略图图集，保证显存图集不增长（AGENTS.md）。
        for img in self.stale_thumb_images.drain(..) {
            if let Err(error) = window.drop_image(img) {
                log::error!("释放缩略图图集失败：{error:#}");
            }
        }

        self.sync_stock_filter();
        let tokens = StudioTokens::of(cx);
        let show_film_pane = self.film_pane_visible();
        let show_filmstrip = self.filmstrip_open && self.fixed_preview.is_none();

        div()
            .id("editor-shell")
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_drop(cx.listener(Self::on_drop_paths))
            .child(
                InstrumentSurface::chassis()
                    .flex()
                    .flex_col()
                    .size_full()
                    .relative()
                    .text_color(tokens.text_primary)
                    .child(self.render_titlebar(cx))
                    .child(InstrumentDivider::horizontal())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .p(rems(SHELL_GAP_REMS))
                            .gap(rems(SHELL_GAP_REMS))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .gap(rems(SHELL_GAP_REMS))
                                    .items_stretch()
                                    .when(show_film_pane, |row| {
                                        row.child(self.render_film_pane(cx))
                                    })
                                    .child(self.render_stage_pane(window, cx))
                                    .when(self.inspector_open, |row| {
                                        row.child(self.render_inspector_pane(cx))
                                    }),
                            )
                            .when(show_filmstrip, |col| {
                                col.child(
                                    div()
                                        .flex_none()
                                        .w_full()
                                        .child(self.render_filmstrip_pane(cx)),
                                )
                            }),
                    ),
            )
    }
}

/// 后台打开的结果：照片、它的附属文件、读附属文件的结果。
type Opened = (Photo, Sidecar, Result<Option<EditState>, LoadError>);

/// 黑白负片镜头滤镜胶囊上的字和悬停说明（第 22.2 节）。
fn lens_filter_text(filter: BwFilter) -> (SharedString, SharedString) {
    let (label, description) = match filter {
        BwFilter::None => (t!("inspector.lens_none"), t!("inspector.lens_none_tooltip")),
        BwFilter::Yellow => (
            t!("inspector.lens_yellow"),
            t!("inspector.lens_yellow_tooltip"),
        ),
        BwFilter::Orange => (
            t!("inspector.lens_orange"),
            t!("inspector.lens_orange_tooltip"),
        ),
        BwFilter::Red => (t!("inspector.lens_red"), t!("inspector.lens_red_tooltip")),
        BwFilter::Green => (
            t!("inspector.lens_green"),
            t!("inspector.lens_green_tooltip"),
        ),
    };
    (label.into(), description.into())
}

/// 实体相纸表面质感胶囊上的字和悬停说明（规格第 25.2 节，补充 D-28）。
fn print_surface_text(surface: PrintSurface) -> (SharedString, SharedString) {
    let (label, description) = match surface {
        PrintSurface::Clean => (
            t!("inspector.surface_clean"),
            t!("inspector.surface_clean_tooltip"),
        ),
        PrintSurface::Glossy => (
            t!("inspector.surface_glossy"),
            t!("inspector.surface_glossy_tooltip"),
        ),
        PrintSurface::Lustre => (
            t!("inspector.surface_lustre"),
            t!("inspector.surface_lustre_tooltip"),
        ),
        PrintSurface::Matte => (
            t!("inspector.surface_matte"),
            t!("inspector.surface_matte_tooltip"),
        ),
    };
    (label.into(), description.into())
}

fn date_stamp_mode_text(mode: DateStampMode) -> (SharedString, SharedString) {
    match mode {
        DateStampMode::Off => (
            t!("inspector.date_stamp_off").into(),
            t!("inspector.date_stamp_off_desc").into(),
        ),
        DateStampMode::Date => (
            t!("inspector.date_stamp_date").into(),
            t!("inspector.date_stamp_date_desc").into(),
        ),
        DateStampMode::DateTime => (
            t!("inspector.date_stamp_date_time").into(),
            t!("inspector.date_stamp_date_time_desc").into(),
        ),
    }
}

fn border_style_text(style: BorderStyle) -> (SharedString, SharedString) {
    match style {
        BorderStyle::None => (
            t!("inspector.border_none").into(),
            t!("inspector.border_none_tooltip").into(),
        ),
        BorderStyle::Strip135 => (
            t!("inspector.border_strip_135").into(),
            t!("inspector.border_strip_135_tooltip").into(),
        ),
        BorderStyle::Strip120 => (
            t!("inspector.border_strip_120").into(),
            t!("inspector.border_strip_120_tooltip").into(),
        ),
        BorderStyle::StripSuper16 => (
            t!("inspector.border_strip_super16").into(),
            t!("inspector.border_strip_super16_tooltip").into(),
        ),
        BorderStyle::Carrier => (
            t!("inspector.border_carrier").into(),
            t!("inspector.border_carrier_tooltip").into(),
        ),
        BorderStyle::Paper => (
            t!("inspector.border_paper").into(),
            t!("inspector.border_paper_tooltip").into(),
        ),
        BorderStyle::Slide => (
            t!("inspector.border_slide").into(),
            t!("inspector.border_slide_tooltip").into(),
        ),
    }
}

fn paper_border_tone_text(tone: PaperBorderTone) -> (SharedString, SharedString) {
    let (label, description) = match tone {
        PaperBorderTone::WarmWhite => (
            t!("inspector.border_tone_warm"),
            t!("inspector.border_tone_warm_tooltip"),
        ),
        PaperBorderTone::White => (
            t!("inspector.border_tone_white"),
            t!("inspector.border_tone_white_tooltip"),
        ),
        PaperBorderTone::Black => (
            t!("inspector.border_tone_black"),
            t!("inspector.border_tone_black_tooltip"),
        ),
    };
    (label.into(), description.into())
}

/// 分段胶囊参数的一行字（[`Editor::render_switch_row`]）。
struct SwitchRow {
    id: &'static str,
    label: SharedString,
    tooltip: SharedString,
    /// 右边的当前值。
    value: SharedString,
    /// 不是默认值。
    modified: bool,
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod workspace_tests {
    use super::{InspectorTab, param};
    use komo_core::composition::{AspectPreset, Composition};
    use komo_core::edit::{
        BorderStyle, EditState, Grain, GrainRoughness, GrainSize, PaperBorderTone,
    };
    use komo_core::film::{BwFilter, PrintSurface};
    use komo_core::pipeline::Size;

    #[test]
    fn reversal_falls_back_from_print_tab_only() {
        assert_eq!(
            InspectorTab::Print.resolve_for_stock(true),
            InspectorTab::Adjust
        );
        assert_eq!(
            InspectorTab::Print.resolve_for_stock(false),
            InspectorTab::Print
        );
        assert_eq!(
            InspectorTab::Adjust.resolve_for_stock(true),
            InspectorTab::Adjust
        );
        assert_eq!(
            InspectorTab::Curve.resolve_for_stock(true),
            InspectorTab::Curve
        );
        assert_eq!(
            InspectorTab::Border.resolve_for_stock(true),
            InspectorTab::Border
        );
    }

    #[test]
    fn style_paste_preserves_target_exposure_base_and_composition() {
        let mut target = EditState::default();
        target.film.exposure = 0.75;
        target.film.base_exposure = -1.25;
        let photo_size = Size::new(3000, 2000);
        let ratio = AspectPreset::Ratio4x5.ratio_for(photo_size, true);
        let mut comp = Composition::default().with_aspect(photo_size, ratio);
        comp.rotate_clockwise();
        comp.flip_horizontal();
        comp.straighten_degrees = 2.5;
        target.composition = comp;

        let mut source = EditState::default();
        source.film.stock = "kodak-gold-200".into();
        source.film.exposure = -0.5;
        source.film.base_exposure = 2.0;
        source.film.temperature = 18.0;
        source.grain = Grain {
            roughness: GrainRoughness::Strong,
            size: GrainSize::Large,
        };
        source.film.bw_filter = BwFilter::Orange;
        source.tone.contrast = 20.0;
        source.print.exposure = 0.4;
        source.print.surface = PrintSurface::Matte;
        source.border.style = BorderStyle::Paper;
        source.border.paper_tone = PaperBorderTone::White;
        source.border.width = 1.25;

        let merged = target.apply_style(&source);
        // 目标照片的负片曝光、自动测光基准与构图保持不变（UX-04 / D-37 / D-46）
        assert!((merged.film.exposure - 0.75).abs() < 1e-9);
        assert!((merged.film.base_exposure - (-1.25)).abs() < 1e-9);
        assert_eq!(merged.composition, target.composition);
        // 胶片风格、色温、影调、质感、印放与边框正常迁移
        assert_eq!(merged.film.stock, "kodak-gold-200");
        assert!((merged.film.temperature - 18.0).abs() < 1e-9);
        assert_eq!(
            merged.grain,
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            }
        );
        assert!((merged.tone.contrast - 20.0).abs() < 1e-9);
        assert!((merged.print.exposure - 0.4).abs() < 1e-9);
        assert_eq!(merged.print.surface, PrintSurface::Matte);
        assert_eq!(merged.border.style, BorderStyle::Paper);
        assert_eq!(merged.border.paper_tone, PaperBorderTone::White);
        // 默认常量一致性校验
        assert_eq!(param::HALATION.default, 25.0);
        assert_eq!(Grain::default().roughness, GrainRoughness::Weak);
        assert_eq!(Grain::default().size, GrainSize::Small);
    }
}
