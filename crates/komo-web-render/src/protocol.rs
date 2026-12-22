//! Web 端常驻渲染器协议结构、文件类型嗅探与参数元规格 DTO（纯 Rust，原生可单测）。
//!
//! 本模块严禁依赖 `komo-raw` / `rawler`：用于在打开文件前毫秒级判断是否为 DNG / 6 品牌 RAW，
//! 保证打开普通 JPEG / PNG / 8&16 位 TIFF 时浏览器**零下载** `komo-web-raw.wasm`。

use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use komo_core::border;
use komo_core::composition::{AspectPreset, Composition, CropHandle};
use komo_core::edit::{
    self, BORDER_WIDTH, COLOR_DEPTH, EditState, FILTER, FORMAT_VERSION, FileError, GRADE, HALATION,
    NEGATIVE_EXPOSURE, PRINT_EXPOSURE, ParamSpec, STRAIGHTEN, TONE, WB,
};
use komo_core::film::{DirectScanProfile, FilmLibrary, StockKind};
use komo_core::histogram::HistogramData;
use komo_core::input_transform::CameraColor;
use komo_core::pipeline::Size;
use komo_core::raw_denoise::RawNoise;
use komo_photo::{ColorSource, ExifData, PixelFormat};
use serde::{Deserialize, Serialize};

const DNG_VERSION_TAG: u16 = 50706;

/// 支持的 6 品牌 RAW 扩展名与常见需明确报错提示的不支持 RAW 扩展名（与 `komo-raw` 一致）。
const RAW_EXTENSIONS: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "rw2", "orf", "ori", "pef", "raf", "x3f", "srw",
    "rwl", "3fr", "fff", "iiq", "dcr", "kdc", "mrw", "mef", "mos", "erf", "crw", "ari",
];

/// 判断文件头部字节与文件名是否属于 DNG / RAW（不加载 `komo-web-raw.wasm`）。
///
/// - JPEG / PNG 魔数直接返回 `false`；
/// - TIFF 文件头检查 IFD0 是否含 `DNGVersion`（50706），区分 DNG 与普通 8/16 位 TIFF；
/// - 其余按扩展名匹配已知 RAW 列表。
pub fn is_raw_candidate(bytes: &[u8], file_name: &str) -> bool {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
    {
        return false;
    }
    if sniff_dng_header(bytes) {
        return true;
    }
    let Some(ext) = Path::new(file_name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    RAW_EXTENSIONS.contains(&lower.as_str())
}

/// 仅读 TIFF 头与 IFD0 检查是否含 `DNGVersion`（50706）标签。
pub fn sniff_dng_header(bytes: &[u8]) -> bool {
    let mut reader = Cursor::new(bytes);
    let mut header = [0u8; 8];
    if reader.read_exact(&mut header).is_err() {
        return false;
    }
    let big = match &header[..4] {
        [b'I', b'I', 42, 0] => false,
        [b'M', b'M', 0, 42] => true,
        _ => return false,
    };
    let u16_of = |b: [u8; 2]| {
        if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }
    };
    let u32_of = |b: [u8; 4]| {
        if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    };
    let offset = u32_of([header[4], header[5], header[6], header[7]]);
    if reader.seek(SeekFrom::Start(u64::from(offset))).is_err() {
        return false;
    }
    let mut count_buf = [0u8; 2];
    if reader.read_exact(&mut count_buf).is_err() {
        return false;
    }
    let count = usize::from(u16_of(count_buf));
    if count == 0 || count > 2048 {
        return false;
    }
    let mut entries = vec![0u8; count * 12];
    if reader.read_exact(&mut entries).is_err() {
        return false;
    }
    entries
        .as_chunks::<12>()
        .0
        .iter()
        .any(|entry| u16_of([entry[0], entry[1]]) == DNG_VERSION_TAG)
}

/// 全部数值参数元规格集合（直接来源于 `komo_core::edit::param`，单一真相源；编辑状态第 16 版，D-43、D-46、D-50）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSpecsDto {
    pub negative_exposure: ParamSpec,
    /// 色温、色调。
    pub wb: ParamSpec,
    pub halation: ParamSpec,
    /// 反差、高光、阴影、色彩。
    pub tone: ParamSpec,
    pub color_depth: ParamSpec,
    pub print_exposure: ParamSpec,
    pub filter: ParamSpec,
    pub grade: ParamSpec,
    pub border_width: ParamSpec,
    pub straighten: ParamSpec,
}

impl ParamSpecsDto {
    pub fn current() -> Self {
        Self {
            negative_exposure: NEGATIVE_EXPOSURE,
            wb: WB,
            halation: HALATION,
            tone: TONE,
            color_depth: COLOR_DEPTH,
            print_exposure: PRINT_EXPOSURE,
            filter: FILTER,
            grade: GRADE,
            border_width: BORDER_WIDTH,
            straighten: STRAIGHTEN,
        }
    }
}

/// 从 `RAW Worker`（`komo-web-raw`）传入的 RAW 元数据（与 `RawDecodeMeta` 逐字段对齐）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRawMeta {
    pub width: u32,
    pub height: u32,
    pub camera_name: String,
    pub white_balance_assumed: bool,
    pub skipped_opcodes: usize,
    pub recovered_pixels: u64,
    pub recovery_white_ev: f64,
    pub camera: CameraColor,
    pub exif: ExifData,
    /// 噪声参数；没有（LinearRaw 等）就不降噪。
    pub noise: Option<RawNoise>,
}

/// 打开照片后返回给前端的元信息。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoMetaDto {
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub is_8bit: bool,
    pub is_embedded_preview: bool,
    pub color_source: ColorSource,
    pub camera_name: Option<String>,
    pub shooting_summary: Option<String>,
    pub exif: ExifData,
    /// 经共享引擎校验并按经典日期模式格式化的预览文本（无有效拍摄时间时为 `None`）。
    pub date_stamp_date_preview: Option<String>,
    /// 经共享引擎校验并按日期+时间模式格式化的预览文本（无有效拍摄时间时为 `None`）。
    pub date_stamp_date_time_preview: Option<String>,
    pub decode_ms: f64,
    pub upload_ms: f64,
    pub recovered_pixels: u64,
    pub skipped_opcodes: usize,
}

/// 撤销/重做与编辑状态同步快照。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySnapshotDto {
    pub state: EditState,
    pub can_undo: bool,
    pub can_redo: bool,
    pub paper_locked: bool,
}

/// 导入 `.komo` TOML 的结果。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TomlLoadDto {
    pub state: EditState,
    pub format_version: u32,
    pub migrated: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// 不修改历史栈的纯 `.komo` TOML 解析结果（精确区分 `NewerFormat` 与损坏内容，对齐 D-18）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TomlParseOutcomeDto {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<EditState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migrated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found_version: Option<i64>,
    pub supported_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// 纯函数解析 `.komo` TOML，保留结构化错误码以便外壳严格遵守 D-18 不覆盖规则。
pub fn parse_toml_outcome(text: &str) -> TomlParseOutcomeDto {
    match edit::from_toml(text) {
        Ok(loaded) => TomlParseOutcomeDto {
            ok: true,
            state: Some(loaded.state),
            format_version: Some(loaded.format),
            migrated: Some(loaded.format < FORMAT_VERSION),
            error_code: None,
            found_version: None,
            supported_version: FORMAT_VERSION,
            message: None,
        },
        Err(err) => {
            let found_version = match &err {
                FileError::NewerFormat { found } | FileError::UnsupportedFormat { found } => {
                    Some(*found)
                }
                _ => None,
            };
            TomlParseOutcomeDto {
                ok: false,
                state: None,
                format_version: None,
                migrated: None,
                error_code: Some(err.code().to_string()),
                found_version,
                supported_version: FORMAT_VERSION,
                message: Some(err.to_string()),
            }
        }
    }
}

/// 构造写入导出 EXIF 的胶片与相纸名称（与桌面端 `editor::recipe_names(..., true)` 100% 逐字一致）。
pub fn export_exif_recipe_names(
    library: &FilmLibrary,
    state: &EditState,
) -> (String, Option<String>) {
    let resolved = library.resolve_state(state);
    let film = library
        .get(&state.film.stock)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| resolved.negative.name.clone());

    if resolved.negative.kind == StockKind::Reversal {
        return (film, None);
    }

    if resolved.negative.kind == StockKind::BwNegative {
        let film = match state.film.bw_filter.wratten() {
            None => film,
            Some(number) => format!("{film} + Wratten No. {number}"),
        };
        let grade = GRADE.format(state.print.bw_grade);
        let paper = library
            .get(&state.print.bw_paper)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| resolved.paper.name.clone());
        let paper = if let Some(exif_surface) = state.print.surface.exif_name() {
            format!("{paper} (grade {grade}, {exif_surface})")
        } else {
            format!("{paper} (grade {grade})")
        };
        return (film, Some(paper));
    }

    if let Some(profile) = DirectScanProfile::from_id(&state.print.paper) {
        return (film, Some(profile.ascii_name().to_owned()));
    }

    let paper = library
        .get(&state.print.paper)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| resolved.paper.name.clone());
    let is_reflective_paper = resolved.paper.kind == StockKind::Paper;
    if is_reflective_paper && let Some(exif_surface) = state.print.surface.exif_name() {
        return (film, Some(format!("{paper} ({exif_surface})")));
    }
    (film, Some(paper))
}

/// `GpuHistogram` 异步读回（1,040 B）归一化后的前端 DTO。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistogramDto {
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub b: Vec<f32>,
    pub luma: Vec<f32>,
    pub shadow_clip: bool,
    pub highlight_clip: bool,
}

impl From<HistogramData> for HistogramDto {
    fn from(h: HistogramData) -> Self {
        Self {
            r: h.r.to_vec(),
            g: h.g.to_vec(),
            b: h.b.to_vec(),
            luma: h.luma.to_vec(),
            shadow_clip: h.shadow_clip,
            highlight_clip: h.highlight_clip,
        }
    }
}

/// 构图模式舞台与尺寸只读快照（100% 源自共享 `komo_core::composition`，前端零重复几何计算）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CropInfoDto {
    pub effective_width: u32,
    pub effective_height: u32,
    pub stage_canvas_width: u32,
    pub stage_canvas_height: u32,
    pub crop_rect: [f64; 4],
    pub active_preset: Option<String>,
    pub is_default: bool,
    pub can_flip_orientation: bool,
    pub is_landscape: bool,
    pub is_portrait: bool,
}

/// 原子构图操作结果：单次往返同时给出新 `Composition` 与最新舞台几何。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CropOpResultDto {
    pub composition: Composition,
    pub info: CropInfoDto,
}

/// 构图后有效画面尺寸与含边框输出画布尺寸（与引擎 `Scheduler::canvas_layout` 一致）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveCanvasSizeDto {
    pub effective_width: u32,
    pub effective_height: u32,
    pub canvas_width: u32,
    pub canvas_height: u32,
}

pub fn build_crop_info(source: Size, comp: Composition) -> CropInfoDto {
    let stage = comp.crop_stage_layout(source);
    let eff = stage.image_size;
    let active_preset = AspectPreset::detect(comp.aspect, source).map(|p| p.id().to_string());
    let (is_square, is_landscape, is_portrait) = match comp.aspect {
        Some(a) => (a.width == a.height, a.width > a.height, a.height > a.width),
        None => (
            eff.width == eff.height,
            eff.width > eff.height,
            eff.height > eff.width,
        ),
    };
    CropInfoDto {
        effective_width: eff.width,
        effective_height: eff.height,
        stage_canvas_width: stage.canvas_size.width,
        stage_canvas_height: stage.canvas_size.height,
        crop_rect: stage.crop_rect,
        active_preset,
        is_default: comp.is_default(),
        can_flip_orientation: !is_square,
        is_landscape,
        is_portrait,
    }
}

pub fn parse_crop_handle(handle: &str) -> Option<CropHandle> {
    match handle {
        "move" => Some(CropHandle::Move),
        "top" => Some(CropHandle::Top),
        "bottom" => Some(CropHandle::Bottom),
        "left" => Some(CropHandle::Left),
        "right" => Some(CropHandle::Right),
        "top_left" => Some(CropHandle::TopLeft),
        "top_right" => Some(CropHandle::TopRight),
        "bottom_left" => Some(CropHandle::BottomLeft),
        "bottom_right" => Some(CropHandle::BottomRight),
        _ => None,
    }
}

pub fn parse_aspect_preset(id: &str) -> Option<AspectPreset> {
    match id {
        "free" => Some(AspectPreset::Free),
        "original" => Some(AspectPreset::Original),
        "1:1" => Some(AspectPreset::Ratio1x1),
        "3:2" => Some(AspectPreset::Ratio3x2),
        "4:3" => Some(AspectPreset::Ratio4x3),
        "4:5" => Some(AspectPreset::Ratio4x5),
        "16:9" => Some(AspectPreset::Ratio16x9),
        "65:24" => Some(AspectPreset::Ratio65x24),
        _ => None,
    }
}

pub fn apply_crop_drag(
    source: Size,
    comp: Composition,
    handle: CropHandle,
    du: f64,
    dv: f64,
) -> CropOpResultDto {
    let next = comp.apply_stage_drag(source, handle, [du, dv]);
    CropOpResultDto {
        composition: next,
        info: build_crop_info(source, next),
    }
}

pub fn apply_crop_zoom(
    source: Size,
    comp: Composition,
    factor: f64,
    anchor_x: f64,
    anchor_y: f64,
) -> CropOpResultDto {
    let next = comp.apply_stage_zoom(source, factor, [anchor_x, anchor_y]);
    CropOpResultDto {
        composition: next,
        info: build_crop_info(source, next),
    }
}

pub fn apply_crop_aspect(source: Size, comp: Composition, preset: AspectPreset) -> CropOpResultDto {
    let ori = comp.oriented_source_size(source);
    let eff = comp.effective_size(source);
    let portrait = match preset {
        AspectPreset::Original => ori.height > ori.width,
        AspectPreset::Ratio4x5 => true,
        _ => eff.height > eff.width,
    };
    let ratio = preset.ratio_for(ori, portrait);
    let next = comp.with_aspect(source, ratio);
    CropOpResultDto {
        composition: next,
        info: build_crop_info(source, next),
    }
}

pub fn apply_crop_orientation(
    source: Size,
    comp: Composition,
    want_landscape: bool,
) -> CropOpResultDto {
    let eff = comp.effective_size(source);
    let (is_square, is_landscape) = match comp.aspect {
        Some(a) => (a.width == a.height, a.width > a.height),
        None => (eff.width == eff.height, eff.width > eff.height),
    };
    let next = if is_square || is_landscape == want_landscape {
        comp
    } else {
        comp.toggle_orientation(source)
    };
    CropOpResultDto {
        composition: next,
        info: build_crop_info(source, next),
    }
}

pub fn apply_crop_rotate(source: Size, mut comp: Composition, clockwise: bool) -> CropOpResultDto {
    if clockwise {
        comp.rotate_clockwise();
    } else {
        comp.rotate_counterclockwise();
    }
    CropOpResultDto {
        composition: comp,
        info: build_crop_info(source, comp),
    }
}

pub fn apply_crop_mirror(source: Size, mut comp: Composition) -> CropOpResultDto {
    comp.flip_horizontal();
    CropOpResultDto {
        composition: comp,
        info: build_crop_info(source, comp),
    }
}

pub fn effective_canvas_size(source: Size, state: &EditState) -> EffectiveCanvasSizeDto {
    let effective = state.composition.effective_size(source);
    let canvas = border::compute_layout(effective, &state.border).canvas_size;
    EffectiveCanvasSizeDto {
        effective_width: effective.width,
        effective_height: effective.height,
        canvas_width: canvas.width,
        canvas_height: canvas.height,
    }
}

#[cfg(test)]
mod tests {
    use super::{ParamSpecsDto, is_raw_candidate};

    #[test]
    fn raw_candidate_distinguishes_regular_photos_and_raw() {
        assert!(!is_raw_candidate(&[0xFF, 0xD8, 0xFF, 0xE0], "IMG_0001.JPG"));
        assert!(!is_raw_candidate(
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            "test.png"
        ));
        // 普通 TIFF（无 DNGVersion 标签）不触发 RAW Worker。
        let plain_tiff = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, // header -> IFD0 at 8
            1, 0, // 1 entry
            0x00, 0x01, 3, 0, 1, 0, 0, 0, 16, 0, 0, 0, // ImageWidth = 16
            0, 0, 0, 0,
        ];
        assert!(!is_raw_candidate(&plain_tiff, "scan.tif"));

        // 带 DNGVersion (50706 = 0xC612) 的 TIFF 即使扩展名为 .tif 也识别为 DNG。
        let dng_tiff = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, // header -> IFD0 at 8
            1, 0, // 1 entry
            0x12, 0xC6, 1, 0, 4, 0, 0, 0, 1, 4, 0, 0, // DNGVersion = 1.4.0.0
            0, 0, 0, 0,
        ];
        assert!(is_raw_candidate(&dng_tiff, "renamed.tif"));
        assert!(is_raw_candidate(&[0u8; 16], "IMG_1234.CR3"));
        assert!(is_raw_candidate(&[0u8; 16], "DSC01234.ARW"));
        assert!(is_raw_candidate(&[0u8; 16], "DSC_0001.NEF"));
        assert!(is_raw_candidate(&[0u8; 16], "DSCF0001.RAF"));
    }

    #[test]
    fn param_specs_serialize_cleanly() {
        let json = serde_json::to_string(&ParamSpecsDto::current()).unwrap();
        assert!(json.contains("negativeExposure"));
        assert!(json.contains("\"grade\""));
    }

    #[test]
    fn parse_toml_outcome_distinguishes_newer_format_and_corrupt() {
        let newer = super::parse_toml_outcome("format = 99\napp = \"9.0.0\"\n");
        assert!(!newer.ok);
        assert_eq!(newer.error_code.as_deref(), Some("edit.file.newer_format"));
        assert_eq!(newer.found_version, Some(99));
        assert_eq!(newer.supported_version, super::FORMAT_VERSION);

        let broken = super::parse_toml_outcome("not valid = [toml");
        assert!(!broken.ok);
        assert_eq!(broken.error_code.as_deref(), Some("edit.file.syntax"));
        assert_eq!(broken.found_version, None);

        let valid_toml = komo_core::edit::to_toml(&super::EditState::default(), "0.1.0")
            .expect("默认状态可序列化");
        let parsed = super::parse_toml_outcome(&valid_toml);
        assert!(parsed.ok);
        assert_eq!(parsed.format_version, Some(super::FORMAT_VERSION));
        assert_eq!(parsed.migrated, Some(false));
    }

    #[test]
    fn crop_protocol_helpers_agree_with_core_composition() {
        use komo_core::composition::{AspectPreset, Composition, CropHandle};
        use komo_core::edit::{BorderStyle, EditState};
        use komo_core::pipeline::Size;

        let src = Size::new(6000, 4000);
        let init = super::build_crop_info(src, Composition::default());
        assert!(init.is_default);
        assert_eq!((init.effective_width, init.effective_height), (6000, 4000));
        assert_eq!(init.active_preset.as_deref(), Some("free"));

        let r16 = super::apply_crop_aspect(src, Composition::default(), AspectPreset::Ratio16x9);
        assert_eq!(r16.info.active_preset.as_deref(), Some("16:9"));
        assert!(r16.info.is_landscape);
        assert!(r16.info.can_flip_orientation);

        let flipped = super::apply_crop_orientation(src, r16.composition, false);
        assert!(flipped.info.is_portrait);
        assert!(flipped.info.effective_height > flipped.info.effective_width);

        let rotated = super::apply_crop_rotate(src, flipped.composition, true);
        assert_eq!(rotated.composition.quarter_turns, 1);

        let mirrored = super::apply_crop_mirror(src, rotated.composition);
        assert!(mirrored.composition.mirror_x);

        let dragged =
            super::apply_crop_drag(src, mirrored.composition, CropHandle::Move, 0.05, 0.0);
        assert_eq!(dragged.info.effective_width, mirrored.info.effective_width);

        let st = EditState {
            composition: dragged.composition,
            border: komo_core::edit::Border {
                style: BorderStyle::Paper,
                ..Default::default()
            },
            ..Default::default()
        };
        let dims = super::effective_canvas_size(src, &st);
        assert_eq!(dims.effective_width, dragged.info.effective_width);
        assert!(dims.canvas_width > dims.effective_width);
        assert!(dims.canvas_height > dims.effective_height);
    }
}
