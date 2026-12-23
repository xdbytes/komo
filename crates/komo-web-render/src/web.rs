//! `wasm32` WebGPU 常驻渲染引擎（W1 正式接口，D-42）。
//!
//! 运行在 Dedicated Web Worker（`OffscreenCanvas`）或主线程回退（`HtmlCanvasElement`）中：
//! - 严格使用 WebGPU 1.0 Core（`Features::empty()`），零 WebGL2/GLSL 副本；
//! - 初始化按 `adapter.limits()` 抬高 `max_texture_dimension_2d`（至 16384）与 `max_buffer_size`（最高 1 GiB）；
//! - 预览环路严格遵循 W0 实测结论：**按 `rAF` 节拍零拷贝 `present()`，绝不在每帧同步 `await onSubmittedWorkDone()`**；
//! - `GpuHistogram` 每帧异步回读 1,040 B（双缓冲轮换 + 独立 `HistogramReadback` 避免跨 `.await` 借用 `WebEngine`）；
//! - 常规图（JPEG/PNG/8&16 位 TIFF）与 `< 50 ms` RAW 内嵌预览秒提全部调用共享 `komo-photo`，严格零 `rawler`；
//! - 支持动态注入第 4 版胶片包（保留既有 `ModelCache` 3D LUT）、`EditState` + `History`、TOML 读写、
//!   `ParamSpec` / `StockGallery` 查询、自动测光、缩略图逐张流式渲染、100% 局部视口（`render_region` +
//!   `BlitRect` `source_rect`）、分块异步导出（JPEG 95 / 16 位无损 TIFF + 块间取消）与缓存回收。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use komo_core::border;
use komo_core::chain::{self, EXPORT_TILE_SIZE};
use komo_core::composition::Composition;
use komo_core::date_stamp::{CaptureDateTime, DateStampMode};
use komo_core::display_encode::{ChannelOrder, DisplaySpace};
use komo_core::edit::{self, BorderStyle, EditState, History, NEGATIVE_EXPOSURE};
use komo_core::export_encode::ExportSpace;
use komo_core::film::{self, FilmLibrary, FilmStock, StockGallery};
use komo_core::histogram::{GpuHistogram, HISTOGRAM_BUFFER_SIZE, HistogramRaw};
use komo_core::input_transform::{InputTransform, SourceColorSpace};
use komo_core::pipeline::{Gpu, RenderGeometry, RenderParams, Size, Stage};
use komo_core::raw_denoise::{IMAGE_USAGES, RawDenoiser};
use komo_core::schedule::{Phase, RenderRegion, RenderRequest, RequestClock, Scheduler};
use komo_photo::{ColorSource, ExifData, ExportFormat, PixelFormat, embedded, exif as photo_exif};
use wasm_bindgen::prelude::*;

use crate::blit::{BlitPass, BlitRect};
use crate::protocol::{
    HistogramDto, HistorySnapshotDto, IncomingRawMeta, ParamSpecsDto, PhotoMetaDto, TomlLoadDto,
    apply_crop_aspect, apply_crop_drag, apply_crop_mirror, apply_crop_orientation,
    apply_crop_rotate, apply_crop_zoom, build_crop_info, effective_canvas_size,
    export_exif_recipe_names, is_raw_candidate, parse_aspect_preset, parse_crop_handle,
    parse_toml_outcome,
};
use crate::viewport::{
    ViewTransform, fit_padded_size, fit_scale, full_view_blit, full_view_display, region_blit_rect,
    region_contains, visible_rects,
};

struct PresentPlan {
    /// 可选整幅底图（`>= 95%` 纯平移/缩放交互期间用于边缘无缝兜底）。
    backdrop: Option<(wgpu::Texture, BlitRect)>,
    /// 主画面纹理与 Blit 矩形；若已有局部帧已完全移出画布可为 `None`。
    primary: Option<(wgpu::Texture, BlitRect)>,
    render_w: u32,
    render_h: u32,
    hist_rect: Option<[u32; 4]>,
    hist_exclude: Option<[u32; 4]>,
}

impl PresentPlan {
    fn single(
        texture: wgpu::Texture,
        rect: BlitRect,
        hist_rect: Option<[u32; 4]>,
        hist_exclude: Option<[u32; 4]>,
    ) -> Self {
        let render_w = texture.width();
        let render_h = texture.height();
        Self {
            backdrop: None,
            primary: Some((texture, rect)),
            render_w,
            render_h,
            hist_rect,
            hist_exclude,
        }
    }
}

const AUTO_EXPOSURE_MAX_SIDE: u32 = 512;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
}

/// 判断文件头部字节与文件名是否属于 DNG / RAW（不加载 `komo-web-raw.wasm`）。
#[wasm_bindgen]
pub fn is_raw_file(header_bytes: &[u8], file_name: &str) -> bool {
    is_raw_candidate(header_bytes, file_name)
}

/// 返回全部数值参数元规格 JSON（来源于 `komo_core::edit::param`）。
#[wasm_bindgen]
pub fn param_specs_json() -> String {
    serde_json::to_string(&ParamSpecsDto::current()).expect("ParamSpecsDto 序列化不会失败")
}

/// 纯函数解析 `.komo` TOML，返回结构化 JSON（不改历史，精确区分 `NewerFormat` 与损坏内容）。
#[wasm_bindgen]
pub fn parse_toml_json(text: &str) -> String {
    serde_json::to_string(&parse_toml_outcome(text)).expect("TomlParseOutcomeDto 序列化不会失败")
}

/// 将任意 `EditState` JSON 校验并序列化为当前版本（第 13 版）`.komo` TOML 文本。
#[wasm_bindgen]
pub fn state_to_toml(state_json: &str) -> Result<String, JsValue> {
    let state: EditState = serde_json::from_str(state_json)
        .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
    edit::to_toml(&state, env!("CARGO_PKG_VERSION"))
        .map_err(|e| JsValue::from_str(&format!("导出 .komo TOML 失败：{e}")))
}

/// 剥离单张照片级字段（`film.base_exposure` 与 `composition`），用于跨照片复制调色风格。
#[wasm_bindgen]
pub fn strip_state_for_style_copy_json(state_json: &str) -> Result<String, JsValue> {
    let state: EditState = serde_json::from_str(state_json)
        .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
    serde_json::to_string(&state.stripped_for_style_copy())
        .map_err(|e| JsValue::from_str(&format!("序列化风格副本失败：{e}")))
}

/// 将外部调色风格应用到当前照片（保留当前照片自身的 `base_exposure`、`exposure` 与 `composition`）。
#[wasm_bindgen]
pub fn apply_style_json(current_json: &str, style_json: &str) -> Result<String, JsValue> {
    let current: EditState = serde_json::from_str(current_json)
        .map_err(|e| JsValue::from_str(&format!("解析当前状态失败：{e}")))?;
    let style: EditState = serde_json::from_str(style_json)
        .map_err(|e| JsValue::from_str(&format!("解析外部风格失败：{e}")))?;
    serde_json::to_string(&current.apply_style(&style))
        .map_err(|e| JsValue::from_str(&format!("序列化合并状态失败：{e}")))
}

/// 查询构图舞台布局与有效尺寸 JSON（100% 委托给 `komo-core::composition`）。
#[wasm_bindgen]
pub fn crop_info_json(source_w: u32, source_h: u32, comp_json: &str) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let dto = build_crop_info(Size::new(source_w.max(1), source_h.max(1)), comp);
    serde_json::to_string(&dto)
        .map_err(|e| JsValue::from_str(&format!("序列化 CropInfo 失败：{e}")))
}

/// 裁剪框交互拖拽求解（基于拖拽起点构图与归一化位移，返回新 `Composition` 与舞台几何）。
#[wasm_bindgen]
pub fn crop_apply_drag_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
    handle: &str,
    du: f64,
    dv: f64,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let h = parse_crop_handle(handle)
        .ok_or_else(|| JsValue::from_str(&format!("未知的裁剪控制柄：{handle}")))?;
    let dto = apply_crop_drag(Size::new(source_w.max(1), source_h.max(1)), comp, h, du, dv);
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化拖拽结果失败：{e}")))
}

/// 裁剪模式取景窗缩放求解（以裁剪框内归一化锚点缩放框下底图，返回新 `Composition` 与舞台几何）。
#[wasm_bindgen]
pub fn crop_apply_zoom_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
    factor: f64,
    anchor_x: f64,
    anchor_y: f64,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let dto = apply_crop_zoom(
        Size::new(source_w.max(1), source_h.max(1)),
        comp,
        factor,
        anchor_x,
        anchor_y,
    );
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化缩放结果失败：{e}")))
}

/// 切换裁剪宽高比预设并返回新 `Composition` 与舞台几何。
#[wasm_bindgen]
pub fn crop_set_aspect_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
    preset_id: &str,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let preset = parse_aspect_preset(preset_id)
        .ok_or_else(|| JsValue::from_str(&format!("未知的比例预设：{preset_id}")))?;
    let dto = apply_crop_aspect(Size::new(source_w.max(1), source_h.max(1)), comp, preset);
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化比例结果失败：{e}")))
}

/// 切换裁剪横竖方向并返回新 `Composition` 与舞台几何。
#[wasm_bindgen]
pub fn crop_set_orientation_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
    want_landscape: bool,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let dto = apply_crop_orientation(
        Size::new(source_w.max(1), source_h.max(1)),
        comp,
        want_landscape,
    );
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化方向结果失败：{e}")))
}

/// 顺时针或逆时针 90° 旋转构图并返回新 `Composition` 与舞台几何。
#[wasm_bindgen]
pub fn crop_rotate_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
    clockwise: bool,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let dto = apply_crop_rotate(Size::new(source_w.max(1), source_h.max(1)), comp, clockwise);
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化旋转结果失败：{e}")))
}

/// 水平镜像翻转构图并返回新 `Composition` 与舞台几何。
#[wasm_bindgen]
pub fn crop_toggle_mirror_json(
    source_w: u32,
    source_h: u32,
    comp_json: &str,
) -> Result<String, JsValue> {
    let comp: Composition = serde_json::from_str(comp_json)
        .map_err(|e| JsValue::from_str(&format!("解析 Composition 失败：{e}")))?;
    let dto = apply_crop_mirror(Size::new(source_w.max(1), source_h.max(1)), comp);
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化镜像结果失败：{e}")))
}

/// 计算构图有效尺寸与含边框画布尺寸（与引擎导出、预览 100% 同源）。
#[wasm_bindgen]
pub fn effective_canvas_size_json(
    source_w: u32,
    source_h: u32,
    state_json: &str,
) -> Result<String, JsValue> {
    let state: EditState = serde_json::from_str(state_json)
        .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
    let dto = effective_canvas_size(Size::new(source_w.max(1), source_h.max(1)), &state);
    serde_json::to_string(&dto).map_err(|e| JsValue::from_str(&format!("序列化画布尺寸失败：{e}")))
}

/// 校验并规范化 `EditState` JSON（用于 URL `#r=...` 配方解码后的引擎级单一真相校验）。
#[wasm_bindgen]
pub fn validate_state_json(state_json: &str) -> Result<String, JsValue> {
    let state: EditState = serde_json::from_str(state_json)
        .map_err(|e| JsValue::from_str(&format!("解析配方失败：{e}")))?;
    state
        .validate()
        .map_err(|e| JsValue::from_str(&format!("配方参数越界：{e}")))?;
    serde_json::to_string(&state).map_err(|e| JsValue::from_str(&format!("序列化配方失败：{e}")))
}

/// 独立异步 `device.lost` 监听句柄（不跨 `.await` 借用 `WebEngine`）。
#[wasm_bindgen]
pub struct DeviceLostMonitor {
    rx: async_channel::Receiver<(String, String)>,
}

#[wasm_bindgen]
impl DeviceLostMonitor {
    /// 等待 WebGPU 设备丢失；返回 JSON `{ reason, message }`（正常释放时 `reason` 为 `"disposed"`）。
    pub async fn wait(self) -> String {
        match self.rx.recv().await {
            Ok((reason, message)) => serde_json::json!({
                "reason": reason,
                "message": message,
            })
            .to_string(),
            Err(_) => r#"{"reason":"disposed","message":""}"#.to_string(),
        }
    }
}

/// 分块上传中的 RAW（`begin_raw_photo` → `upload_raw_block` × k → `commit_raw_photo`，D-42 补充三）。
/// 提交之前不改当前显示（内嵌预览照常显示到最后）。
struct PendingRaw {
    meta: IncomingRawMeta,
    color_space: SourceColorSpace,
    texture: wgpu::Texture,
    /// 已写入的像素数（各块不重叠，到齐时等于宽 × 高）。
    covered: u64,
    /// 与桌面 `photo_fingerprint_u8` 逐位对齐的 64 个均匀采样字节（按整图字节偏移落槽，与分带到达顺序无关）。
    fp_samples: [u8; 64],
    upload_ms: f64,
}

/// 当前已上传到 GPU 的照片上下文。
struct LoadedPhoto {
    size: Size,
    texture: wgpu::Texture,
    color_space: SourceColorSpace,
    exif: ExifData,
    /// RAW 的 8 位内嵌预览（真 RAW 装入时淡入替换它）。
    is_embedded_preview: bool,
    /// 基于原图尺寸与像素均匀抽样的跨端确定性 32 位指纹（用于边框帧号与毛边）。
    fingerprint: u32,
    /// 经共享引擎校验的真实拍摄当地墙钟时间（供日期印记使用）。
    capture_time: Option<CaptureDateTime>,
}

/// 最近一次上屏用的结果纹理与落位（换图淡入时据此拍快照）。
struct PresentedFrame {
    texture: wgpu::Texture,
    rect: BlitRect,
    photo_gen: u64,
    canvas: (u32, u32),
}

/// 进行中的换图淡入：旧画面快照（画布同尺寸）与开始时刻（新照片第一次上屏时才开始计时）。
struct Crossfade {
    snapshot: wgpu::Texture,
    canvas: (u32, u32),
    start_ms: Option<f64>,
}

/// 内嵌预览 → 真 RAW 的淡入时长（毫秒）。
const CROSSFADE_MS: f64 = 180.0;

/// 异步回读 1,040 B 直方图缓冲的独立句柄（不借用 `WebEngine`，零 `RefCell` 冲突）。
#[wasm_bindgen]
pub struct HistogramReadback {
    buffer: wgpu::Buffer,
    busy: Arc<AtomicBool>,
}

#[wasm_bindgen]
impl HistogramReadback {
    /// 异步映射并解析 1,040 B `GpuHistogram` 统计结果，返回 JSON（`HistogramDto`）。
    pub async fn read_json(self) -> Result<String, JsValue> {
        let res = map_read_buffer(&self.buffer, HISTOGRAM_BUFFER_SIZE).await;
        self.busy.store(false, Ordering::Release);
        let bytes = res.map_err(|e| JsValue::from_str(&e))?;
        let data = HistogramRaw::from_bytes(&bytes).normalize();
        serde_json::to_string(&HistogramDto::from(data))
            .map_err(|e| JsValue::from_str(&format!("序列化直方图失败：{e}")))
    }
}

/// 独立异步自动测光任务（不跨 `.await` 借用 `WebEngine`）。
#[wasm_bindgen]
pub struct AutoExposureTask {
    device: wgpu::Device,
    queue: wgpu::Queue,
    photo_texture: wgpu::Texture,
    photo_size: Size,
    color_space: SourceColorSpace,
}

#[wasm_bindgen]
impl AutoExposureTask {
    /// 经引擎 `InputTransform` 缩放到 ≤ 512 px 线性工作空间并调用 `auto_exposure_rgba32f`，
    /// 返回按 `NEGATIVE_EXPOSURE` 步长取整后的推荐负片曝光（档）。
    pub async fn run(self) -> Result<f64, JsValue> {
        let target = fit_max_side(self.photo_size, AUTO_EXPOSURE_MAX_SIDE);
        let mut input = InputTransform::new(&self.device, &self.color_space);
        let output = InputTransform::create_output(&self.device, target);

        let tight_row = (target.width * 16) as usize;
        let padded_row = (target.width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let byte_len = u64::from(padded_row) * u64::from(target.height);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("web-auto-exposure-readback"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("web-auto-exposure"),
            });
        let dummy_state = EditState::default();
        let params = RenderParams::new(&dummy_state, RenderGeometry::full(self.photo_size, target));
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        input.record(gpu, &params, &mut encoder, &self.photo_texture, &output);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &output,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(target.height),
                },
            },
            wgpu::Extent3d {
                width: target.width,
                height: target.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        let bytes = map_read_buffer(&staging, byte_len)
            .await
            .map_err(|e| JsValue::from_str(&e))?;
        let mut floats = Vec::with_capacity((target.width as usize) * (target.height as usize) * 4);
        for row in bytes
            .chunks_exact(padded_row as usize)
            .take(target.height as usize)
        {
            for px in row[..tight_row].as_chunks::<4>().0 {
                floats.push(f32::from_le_bytes(*px));
            }
        }
        let raw_ev = film::auto_exposure_rgba32f(target, &floats);
        Ok(NEGATIVE_EXPOSURE.snap(raw_ev))
    }
}

/// 批量缩略图读回结果（多张紧密排列的 RGBA8 字节流 + 对应槽位索引，单次 Transfer 回主线程）。
#[wasm_bindgen]
pub struct ThumbnailBatchResult {
    indices: Vec<usize>,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

#[wasm_bindgen]
impl ThumbnailBatchResult {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn indices_json(&self) -> String {
        serde_json::to_string(&self.indices).expect("缩略图索引序列化不会失败")
    }

    /// 取出整批紧密拼接的 RGBA8 `Uint8Array`（每张占 `width * height * 4` 字节）。
    pub fn take_rgba(&mut self) -> js_sys::Uint8Array {
        let bytes = std::mem::take(&mut self.rgba);
        js_sys::Uint8Array::from(bytes.as_slice())
    }
}

/// 批量缩略图异步读回句柄（不跨 `.await` 借用 `WebEngine`；整批 4–8 张合为单次 `map_async` 往返）。
#[wasm_bindgen]
pub struct ThumbnailBatchReadback {
    buffer: wgpu::Buffer,
    indices: Vec<usize>,
    width: u32,
    height: u32,
    padded_row: u32,
    slot_bytes: u64,
    total_bytes: u64,
}

#[wasm_bindgen]
impl ThumbnailBatchReadback {
    /// 异步映射整批暂存缓冲并解包为紧密排列的 RGBA8 字节流。
    pub async fn read_all(self) -> Result<ThumbnailBatchResult, JsValue> {
        let raw = map_read_buffer(&self.buffer, self.total_bytes)
            .await
            .map_err(|e| JsValue::from_str(&e))?;
        let tight_row = (self.width * 4) as usize;
        let padded_row = self.padded_row as usize;
        let height = self.height as usize;
        let slot_bytes = self.slot_bytes as usize;
        let mut rgba = Vec::with_capacity(self.indices.len() * tight_row * height);
        for slot in 0..self.indices.len() {
            let base = slot * slot_bytes;
            for row in 0..height {
                let start = base + row * padded_row;
                rgba.extend_from_slice(&raw[start..start + tight_row]);
            }
        }
        Ok(ThumbnailBatchResult {
            indices: self.indices,
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}

/// 分块异步成品导出任务（JPEG 可调质量默认 95 / 16 位无损 TIFF + 块间取消，不借用 `WebEngine`）。
#[wasm_bindgen]
pub struct ExportTask {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scheduler: Scheduler,
    clock: RequestClock,
    format: ExportFormat,
    space: ExportSpace,
    jpeg_quality: u8,
    full_size: Size,
    tile_size: u32,
    state: EditState,
    film_name: String,
    paper_name: Option<String>,
    exif: ExifData,
    tiles: Vec<(u32, u32)>,
    next_tile: usize,
    rgb8: Vec<u8>,
    rgb16: Vec<u16>,
    cancelled: bool,
}

#[wasm_bindgen]
impl ExportTask {
    #[wasm_bindgen(getter)]
    pub fn total_tiles(&self) -> u32 {
        self.tiles.len() as u32
    }

    #[wasm_bindgen(getter)]
    pub fn completed_tiles(&self) -> u32 {
        self.next_tile as u32
    }

    #[wasm_bindgen(getter)]
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
        let _ = self.clock.issue();
    }

    /// 渲染并读回下一块图块；返回 `true` 表示还有剩余图块，`false` 表示全部块已完成或已取消。
    /// 每块之间自然回到 JS 事件循环，确保进度回调与取消指令即时生效。
    pub async fn step_tile(&mut self) -> Result<bool, JsValue> {
        if self.cancelled || self.next_tile >= self.tiles.len() {
            return Ok(false);
        }
        let (ox, oy) = self.tiles[self.next_tile];
        let core_w = self.tile_size.min(self.full_size.width - ox);
        let core_h = self.tile_size.min(self.full_size.height - oy);
        let region = RenderRegion {
            origin: [ox, oy],
            size: Size::new(core_w, core_h),
        };
        let seq = self.clock.issue();
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        let rendered = self
            .scheduler
            .render_region(
                gpu,
                seq,
                Phase::Settled,
                &self.state,
                self.full_size,
                region,
                &self.clock,
            )
            .ok_or_else(|| JsValue::from_str("导出已取消"))?;

        let bpp: u32 = match self.format {
            ExportFormat::Jpeg8 => 4,
            ExportFormat::Tiff16 => 8,
        };
        let padded_row = (core_w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let byte_len = u64::from(padded_row) * u64::from(core_h);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("web-export-tile-readback"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("web-export-tile-copy"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &rendered.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(core_h),
                },
            },
            wgpu::Extent3d {
                width: core_w,
                height: core_h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        let tile_bytes = map_read_buffer(&staging, byte_len)
            .await
            .map_err(|e| JsValue::from_str(&e))?;

        if self.cancelled {
            return Ok(false);
        }

        match self.format {
            ExportFormat::Jpeg8 => {
                komo_photo::unpack_rgba8_tile_to_rgb8(
                    &tile_bytes,
                    padded_row as usize,
                    [ox, oy],
                    Size::new(core_w, core_h),
                    self.full_size.width,
                    &mut self.rgb8,
                );
            }
            ExportFormat::Tiff16 => {
                komo_photo::unpack_rgba16_tile_to_rgb16(
                    &tile_bytes,
                    padded_row as usize,
                    [ox, oy],
                    Size::new(core_w, core_h),
                    self.full_size.width,
                    &mut self.rgb16,
                );
            }
        }
        self.next_tile += 1;
        Ok(self.next_tile < self.tiles.len())
    }

    /// 全部图块渲染完成后，打包为含 ICC.1:2022 与合并 EXIF 的 JPEG 或 16 位无损 TIFF 字节流。
    pub fn finish_bytes(&mut self) -> Result<js_sys::Uint8Array, JsValue> {
        if self.cancelled {
            return Err(JsValue::from_str("导出已取消"));
        }
        if self.next_tile < self.tiles.len() {
            return Err(JsValue::from_str("导出尚未渲染完所有图块"));
        }
        let app_version = env!("CARGO_PKG_VERSION");
        let encoded = match self.format {
            ExportFormat::Jpeg8 => komo_photo::encode_jpeg_bytes(
                self.full_size,
                &self.rgb8,
                self.space,
                self.jpeg_quality,
                &self.exif,
                app_version,
                &self.film_name,
                self.paper_name.as_deref(),
            ),
            ExportFormat::Tiff16 => komo_photo::encode_tiff16_bytes(
                self.full_size,
                &self.rgb16,
                self.space,
                &self.exif,
                app_version,
                &self.film_name,
                self.paper_name.as_deref(),
            ),
        }
        .map_err(|e| JsValue::from_str(&format!("{e}")))?;

        self.rgb8.clear();
        self.rgb8.shrink_to_fit();
        self.rgb16.clear();
        self.rgb16.shrink_to_fit();
        self.scheduler.release_caches();

        Ok(js_sys::Uint8Array::from(encoded.as_slice()))
    }
}

/// Web 端常驻渲染引擎（运行在 `Render Worker` 或主线程回退上下文中）。
#[wasm_bindgen]
pub struct WebEngine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    blit: BlitPass,
    histogram: GpuHistogram,
    hist_staging: [wgpu::Buffer; 2],
    hist_busy: [Arc<AtomicBool>; 2],
    hist_next: usize,
    pending_histogram: Option<HistogramReadback>,
    library: Arc<FilmLibrary>,
    scheduler: Scheduler,
    clock: RequestClock,
    /// 持久复用的左侧缩略图渲染调度（惰性建一次，避免每次切图重编 20+ 个 Compute Pipeline）。
    thumb_scheduler: Option<Scheduler>,
    thumb_clock: RequestClock,
    thumb_photo_gen: u64,
    thumb_states: Vec<EditState>,
    thumb_target_size: Size,
    photo: Option<LoadedPhoto>,
    pending_raw: Option<PendingRaw>,
    /// RAW 降噪管线，第一次打开 RAW 时建（D-55）。
    raw_denoiser: Option<RawDenoiser>,
    photo_gen: u64,
    /// 上一帧整幅渲染的结果（自由缩放 `< REGION_RENDER_THRESHOLD` 时，照片、参数与适应画布尺寸没变就直接复用，
    /// 只由 Blit 做 GPU 变换，不重跑流水线）。内容只保证到下一次调度器渲染之前，所以任何别的渲染都会清掉它。
    full_frame: Option<FullFrame>,
    /// 上一帧 1:1 满分辨率局部渲染的结果（`>= REGION_RENDER_THRESHOLD` 且 `Settled` 未降分辨率时写入；
    /// 继续放大、微移或交互平移/缩放期间直接 Blit 复用，零重渲、颗粒不闪烁）。内容只保证到下一次调度器渲染之前。
    region_frame: Option<RegionFrame>,
    /// 独立的整幅底图纹理拷贝（切入 `>= REGION_RENDER_THRESHOLD` 时从同参数 `Settled` 整幅帧复制，
    /// 供平移/向外缩小期间边缘无缝兜底，D-40 补充二；参数变化、换图或退回 `< 95%` 时释放）。
    backdrop_full: Option<BackdropFull>,
    /// 上一帧裁剪模式完整旋转底图缓存（仅拖移/缩放框下底图或播放回中动画时直接 Blit，零胶片重算）。
    crop_frame: Option<CropFrame>,
    /// 最近一次上屏的结果，见 [`PresentedFrame`]。
    last_presented: Option<PresentedFrame>,
    /// 进行中的换图淡入，见 [`Crossfade`]。
    crossfade: Option<Crossfade>,
    /// 画面外的观片舱衬底色（与页面 `--stage-surface` 一致，由外壳设置）。
    stage_clear: [f32; 4],
    /// 「适应」模式四周的装裱留白（画布物理像素）。
    fit_padding: f64,
    history: History,
    preview_state: EditState,
    paper_locked: bool,
    display_space: DisplaySpace,
    surface_color_space_name: &'static str,
    adapter_name: String,
    adapter_backend: String,
    max_texture_2d: u32,
    max_buffer_size: u64,
    device_lost_rx: Option<async_channel::Receiver<(String, String)>>,
    _device_lost_guard: async_channel::Sender<(String, String)>,
}

#[wasm_bindgen]
impl WebEngine {
    /// 用 `OffscreenCanvas`（Dedicated Worker 首选）初始化 WebGPU 引擎。
    pub async fn create_offscreen(
        canvas: web_sys::OffscreenCanvas,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<WebEngine, JsValue> {
        Self::create_inner(
            wgpu::SurfaceTarget::OffscreenCanvas(canvas),
            width,
            height,
            prefer_display_p3,
            film_tomls,
        )
        .await
    }

    /// 主线程回退入口：当浏览器不支持 Worker 内 `OffscreenCanvas` WebGPU 时改用 `HtmlCanvasElement`。
    pub async fn create_canvas(
        canvas: web_sys::HtmlCanvasElement,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<WebEngine, JsValue> {
        Self::create_inner(
            wgpu::SurfaceTarget::Canvas(canvas),
            width,
            height,
            prefer_display_p3,
            film_tomls,
        )
        .await
    }

    async fn create_inner(
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
        prefer_display_p3: bool,
        film_tomls: js_sys::Array,
    ) -> Result<WebEngine, JsValue> {
        let stocks = parse_stocks_from_js(&film_tomls)?;
        let library = Arc::new(
            FilmLibrary::new(stocks)
                .map_err(|e| JsValue::from_str(&format!("初始化 FilmLibrary 失败：{e}")))?,
        );

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(target)
            .map_err(|e| JsValue::from_str(&format!("创建 WebGPU Surface 失败：{e}")))?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("未找到可用的 WebGPU 适配器：{e}")))?;

        let info = adapter.get_info();
        let adapter_limits = adapter.limits();
        // 承接 W0 实测发现：按硬件上限抬高 max_texture_dimension_2d（16384）与 max_buffer_size（最高 1 GiB），
        // 避免 Dawn 上传 45 MP Rgba16Uint（358 MiB）纹理时超出默认 256 MiB 暂存限制。
        let limits = wgpu::Limits {
            max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d,
            max_buffer_size: adapter_limits
                .max_buffer_size
                .min(1024 * 1024 * 1024)
                .max(wgpu::Limits::default().max_buffer_size),
            ..wgpu::Limits::default()
        };

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("komo-web-render"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("创建 WebGPU 设备失败：{e}")))?;

        device.on_uncaptured_error(Arc::new(|err| {
            web_sys::console::error_1(&JsValue::from_str(&format!(
                "[Komo WebGPU Uncaptured Error] {err}"
            )));
        }));

        let (lost_tx, lost_rx) = async_channel::bounded::<(String, String)>(1);
        let lost_tx_cb = lost_tx.clone();
        device.set_device_lost_callback(move |reason, message| {
            let reason_str = match reason {
                wgpu::DeviceLostReason::Destroyed => "destroyed",
                wgpu::DeviceLostReason::Unknown => "unknown",
            };
            let _ = lost_tx_cb.try_send((reason_str.to_string(), message));
        });

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| JsValue::from_str("WebGPU Surface 没有可用格式"))?;

        let supports_p3 = caps
            .format_capabilities
            .iter()
            .find(|fc| fc.format == surface_format)
            .is_some_and(|fc| {
                fc.color_spaces
                    .contains(wgpu::SurfaceColorSpaces::DISPLAY_P3)
            });

        let (surface_color_space, display_space, surface_color_space_name) =
            if prefer_display_p3 && supports_p3 {
                (
                    wgpu::SurfaceColorSpace::DisplayP3,
                    DisplaySpace::DisplayP3,
                    "display-p3",
                )
            } else {
                (wgpu::SurfaceColorSpace::Srgb, DisplaySpace::Srgb, "srgb")
            };

        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
            .or_else(|| caps.alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
            color_space: surface_color_space,
        };
        surface.configure(&device, &surface_config);

        let blit = BlitPass::new(&device, surface_format);
        let histogram = GpuHistogram::new(&device);
        let mk_hist_buf = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: HISTOGRAM_BUFFER_SIZE,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let hist_staging = [
            mk_hist_buf("web-histogram-readback-0"),
            mk_hist_buf("web-histogram-readback-1"),
        ];
        let hist_busy = [
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        ];

        let scheduler = chain::scheduler(
            &device,
            Arc::clone(&library),
            display_space,
            ChannelOrder::Rgba,
        );

        let device_limits = device.limits();
        let initial_state = EditState::default();

        Ok(Self {
            device,
            queue,
            surface,
            surface_config,
            blit,
            histogram,
            hist_staging,
            hist_busy,
            hist_next: 0,
            pending_histogram: None,
            library,
            scheduler,
            clock: RequestClock::new(),
            thumb_scheduler: None,
            thumb_clock: RequestClock::new(),
            thumb_photo_gen: 0,
            thumb_states: Vec::new(),
            thumb_target_size: Size::new(1, 1),
            photo: None,
            pending_raw: None,
            raw_denoiser: None,
            photo_gen: 0,
            full_frame: None,
            region_frame: None,
            backdrop_full: None,
            crop_frame: None,
            last_presented: None,
            crossfade: None,
            stage_clear: BlitRect::STAGE_GRAY,
            fit_padding: 0.0,
            history: History::new(initial_state.clone()),
            preview_state: initial_state,
            paper_locked: false,
            display_space,
            surface_color_space_name,
            adapter_name: info.name,
            adapter_backend: format!("{:?}", info.backend),
            max_texture_2d: device_limits.max_texture_dimension_2d,
            max_buffer_size: device_limits.max_buffer_size,
            device_lost_rx: Some(lost_rx),
            _device_lost_guard: lost_tx,
        })
    }

    /// 取出一次性的 `device.lost` 异步监听句柄（供 Worker / 主线程在后台等待设备丢失并自动重建）。
    pub fn take_device_lost_monitor(&mut self) -> Option<DeviceLostMonitor> {
        self.device_lost_rx
            .take()
            .map(|rx| DeviceLostMonitor { rx })
    }

    /// 返回适配器、色域、纹理上限与当前胶片库状态 JSON。
    pub fn engine_info_json(&self) -> String {
        let info = serde_json::json!({
            "adapterName": self.adapter_name,
            "adapterBackend": self.adapter_backend,
            "surfaceFormat": format!("{:?}", self.surface_config.format),
            "surfaceColorSpace": self.surface_color_space_name,
            "displaySpace": format!("{:?}", self.display_space),
            "maxTextureDimension2d": self.max_texture_2d,
            "maxBufferSize": self.max_buffer_size,
            "canvasWidth": self.surface_config.width,
            "canvasHeight": self.surface_config.height,
            "loadedStockCount": self.library.stock_count(),
        });
        info.to_string()
    }

    #[wasm_bindgen(getter)]
    pub fn max_texture_dimension_2d(&self) -> u32 {
        self.max_texture_2d
    }

    /// 就地动态增补第 4 版胶片包（零管线重建，保留全部已有 `ModelCache` 3D LUT），返回总胶片数。
    pub fn add_film_stocks(&mut self, film_tomls: js_sys::Array) -> Result<usize, JsValue> {
        let stocks = parse_stocks_from_js(&film_tomls)?;
        if stocks.is_empty() {
            return Ok(self.library.stock_count());
        }
        self.library
            .add_stocks(stocks)
            .map_err(|e| JsValue::from_str(&format!("更新 FilmLibrary 失败：{e}")))
    }

    /// 返回共享 `StockGallery` 目录 JSON（分组、自然排序、简称与槽位索引）。
    pub fn get_stock_gallery_json(&self) -> String {
        let gallery = StockGallery::from_library(&self.library);
        serde_json::to_string(&gallery).expect("StockGallery 序列化不会失败")
    }

    /// 查询某款彩色负片的推荐默认相纸编号。
    pub fn get_recommended_paper(&self, stock_id: &str) -> String {
        self.library.recommended_paper(stock_id)
    }

    /// 调整 WebGPU Surface 画布物理像素尺寸。
    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.surface_config.width == w && self.surface_config.height == h {
            return;
        }
        self.surface_config.width = w;
        self.surface_config.height = h;
        self.surface.configure(&self.device, &self.surface_config);
        // 快照与画布同尺寸，画布变了就不再淡入
        self.crossfade = None;
    }

    /// 打开常规照片（JPEG / PNG / 8&16 位 TIFF），调用共享 `komo-photo` 解码并按 32 MiB 分块上传 GPU。
    pub fn open_regular_photo(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        self.pending_raw = None;
        let t0 = performance_now();
        let decoded = komo_photo::decode_bytes(bytes, self.max_texture_2d)
            .map_err(|e| JsValue::from_str(&format!("{e}")))?;
        let t1 = performance_now();
        let texture = komo_photo::upload_pixels(
            &self.device,
            &self.queue,
            decoded.size,
            decoded.pixel_format,
            &decoded.pixels,
        );
        let t2 = performance_now();

        let summary = photo_exif::format_shooting_summary(&decoded.exif);
        let capture_time = CaptureDateTime::from_exif_fields(
            decoded.exif.date_time_original.as_deref(),
            decoded.exif.offset_time_original.as_deref(),
        );
        let meta = PhotoMetaDto {
            width: decoded.size.width,
            height: decoded.size.height,
            pixel_format: decoded.pixel_format,
            is_8bit: decoded.is_8bit,
            is_embedded_preview: false,
            color_source: decoded.color_source,
            camera_name: None,
            shooting_summary: summary,
            exif: decoded.exif.clone(),
            date_stamp_date_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::Date)),
            date_stamp_date_time_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::DateTime)),
            decode_ms: t1 - t0,
            upload_ms: t2 - t1,
            recovered_pixels: 0,
            skipped_opcodes: 0,
        };

        let fingerprint = border::photo_fingerprint_u8(decoded.size, &decoded.pixels);
        self.install_photo(LoadedPhoto {
            size: decoded.size,
            texture,
            color_space: decoded.color_space,
            exif: decoded.exif,
            is_embedded_preview: false,
            fingerprint,
            capture_time,
        });

        serde_json::to_string(&meta)
            .map_err(|e| JsValue::from_str(&format!("序列化照片元数据失败：{e}")))
    }

    /// 从 RAW/DNG 文件字节流 `< 50 ms` 秒提最大内嵌预览图上屏（解码期间消除等待空白感，D-42）。
    ///
    /// 若该 RAW 文件不含可用内嵌预览，返回 `None`。
    pub fn open_embedded_preview(&mut self, raw_bytes: &[u8]) -> Result<Option<String>, JsValue> {
        let t0 = performance_now();
        let Some(img) = embedded::embedded_preview_stage_from_bytes(raw_bytes) else {
            return Ok(None);
        };
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w == 0 || h == 0 || w > self.max_texture_2d || h > self.max_texture_2d {
            return Ok(None);
        }
        let size = Size::new(w, h);
        let t1 = performance_now();
        let texture = komo_photo::upload_pixels(
            &self.device,
            &self.queue,
            size,
            PixelFormat::Rgba8,
            rgba.as_raw(),
        );
        let t2 = performance_now();

        let (exif, _) = photo_exif::parse_exif_tiff(raw_bytes);
        let summary = photo_exif::format_shooting_summary(&exif);
        let capture_time = CaptureDateTime::from_exif_fields(
            exif.date_time_original.as_deref(),
            exif.offset_time_original.as_deref(),
        );
        let meta = PhotoMetaDto {
            width: w,
            height: h,
            pixel_format: PixelFormat::Rgba8,
            is_8bit: true,
            is_embedded_preview: true,
            color_source: ColorSource::AssumedSrgb,
            camera_name: None,
            shooting_summary: summary,
            exif: exif.clone(),
            date_stamp_date_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::Date)),
            date_stamp_date_time_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::DateTime)),
            decode_ms: t1 - t0,
            upload_ms: t2 - t1,
            recovered_pixels: 0,
            skipped_opcodes: 0,
        };

        let fingerprint = border::photo_fingerprint_u8(size, rgba.as_raw());
        self.install_photo(LoadedPhoto {
            size,
            texture,
            color_space: SourceColorSpace::srgb(),
            exif,
            is_embedded_preview: true,
            fingerprint,
            capture_time,
        });

        let json = serde_json::to_string(&meta)
            .map_err(|e| JsValue::from_str(&format!("序列化内嵌预览元数据失败：{e}")))?;
        Ok(Some(json))
    }

    /// 接收来自 `RAW Worker`（`komo-web-raw`）零拷贝移交的 16 位 `RGBA16` JS `Uint8Array` 与元数据 JSON，
    /// 经单块 32 MiB 复用缓冲分块流式写入 GPU 纹理（避免向常驻 `Render Worker` WASM 堆整体拷贝数百 MiB）。
    /// 单 Worker 路径用；等于 [`begin_raw_photo`](Self::begin_raw_photo) + 一整块
    /// [`upload_raw_block`](Self::upload_raw_block) + [`commit_raw_photo`](Self::commit_raw_photo)。
    pub fn open_raw_decoded(
        &mut self,
        pixels_rgba16: &js_sys::Uint8Array,
        meta_json: &str,
    ) -> Result<String, JsValue> {
        self.begin_raw_photo(meta_json)?;
        let (width, height, recovered) = {
            let pending = self.pending_raw.as_ref().expect("刚建好");
            (
                pending.meta.width,
                pending.meta.height,
                pending.meta.recovered_pixels as f64,
            )
        };
        self.upload_raw_block(0, 0, width, height, pixels_rgba16)?;
        self.commit_raw_photo(recovered)
    }

    /// 分带路径第一步（D-42 补充三）：按元数据建整张 `Rgba16Uint` 纹理，暂不安装。再调一次会丢掉上一张没提交的。
    pub fn begin_raw_photo(&mut self, meta_json: &str) -> Result<(), JsValue> {
        self.pending_raw = None;
        let t0 = performance_now();
        let incoming: IncomingRawMeta = serde_json::from_str(meta_json)
            .map_err(|e| JsValue::from_str(&format!("解析 RAW 元数据 JSON 失败：{e}")))?;
        if incoming.width == 0
            || incoming.height == 0
            || incoming.width > self.max_texture_2d
            || incoming.height > self.max_texture_2d
        {
            return Err(JsValue::from_str(&format!(
                "RAW 尺寸 {}×{} 超出 WebGPU 纹理上限 {}",
                incoming.width, incoming.height, self.max_texture_2d
            )));
        }
        let color_space = SourceColorSpace::from_camera(&incoming.camera)
            .map_err(|e| JsValue::from_str(&format!("相机色彩换算失败：{e}")))?;
        if incoming.noise.is_some() {
            self.warm_raw_denoiser();
        }
        let texture =
            create_rgba16_texture(&self.device, Size::new(incoming.width, incoming.height));
        self.pending_raw = Some(PendingRaw {
            meta: incoming,
            color_space,
            texture,
            covered: 0,
            fp_samples: [0u8; 64],
            upload_ms: performance_now() - t0,
        });
        Ok(())
    }

    /// 分带路径：把一块（输出空间里的矩形 `x, y, w, h`，`RGBA16` 行优先）写进待提交的纹理。
    pub fn upload_raw_block(
        &mut self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        pixels_rgba16: &js_sys::Uint8Array,
    ) -> Result<(), JsValue> {
        let t0 = performance_now();
        let pending = self
            .pending_raw
            .as_mut()
            .ok_or_else(|| JsValue::from_str("没有待提交的 RAW（先 begin_raw_photo）"))?;
        let fits = width > 0
            && height > 0
            && x.checked_add(width)
                .is_some_and(|r| r <= pending.meta.width)
            && y.checked_add(height)
                .is_some_and(|b| b <= pending.meta.height);
        if !fits {
            return Err(JsValue::from_str(&format!(
                "RAW 分块 ({x}, {y}, {width}×{height}) 超出 {}×{}",
                pending.meta.width, pending.meta.height
            )));
        }
        let expected = width as usize * height as usize * PixelFormat::Rgba16.bytes_per_pixel();
        let actual = pixels_rgba16.byte_length() as usize;
        if actual != expected {
            return Err(JsValue::from_str(&format!(
                "RAW 分块字节数不符：收到 {actual}，应有 {expected}"
            )));
        }
        write_js_rgba16_rect(
            &self.queue,
            &pending.texture,
            [x, y, width, height],
            pixels_rgba16,
        );
        // 抽取落在当前块内的整图 64 点指纹样本（与整图 `photo_fingerprint_u8` 逐位一致）
        let full_w = pending.meta.width as usize;
        let full_h = pending.meta.height as usize;
        let bpp = PixelFormat::Rgba16.bytes_per_pixel();
        let total_bytes = full_w * full_h * bpp;
        if total_bytes > 0 {
            let step = (total_bytes / 64).max(1);
            for (i, slot) in pending.fp_samples.iter_mut().enumerate() {
                let global_byte = (i * step).min(total_bytes - 1);
                let pixel_idx = global_byte / bpp;
                let gx = (pixel_idx % full_w) as u32;
                let gy = (pixel_idx / full_w) as u32;
                if gx >= x && gx < x + width && gy >= y && gy < y + height {
                    let local_off =
                        (((gy - y) * width + (gx - x)) as usize) * bpp + (global_byte % bpp);
                    *slot = pixels_rgba16.get_index(local_off as u32);
                }
            }
        }
        pending.covered += u64::from(width) * u64::from(height);
        pending.upload_ms += performance_now() - t0;
        Ok(())
    }

    /// 分带路径最后一步：各块到齐后安装照片。`recovered_pixels` 是各带交回的高光恢复改动像素数之和（只用于
    /// 日志与界面提示）。
    pub fn commit_raw_photo(&mut self, recovered_pixels: f64) -> Result<String, JsValue> {
        let pending = self
            .pending_raw
            .take()
            .ok_or_else(|| JsValue::from_str("没有待提交的 RAW"))?;
        let total = u64::from(pending.meta.width) * u64::from(pending.meta.height);
        if pending.covered != total {
            return Err(JsValue::from_str(&format!(
                "RAW 分块没到齐：写了 {} 个像素，应有 {total} 个",
                pending.covered
            )));
        }
        let incoming = pending.meta;
        // 各带都写进去了，装入之前降噪：预览、测光、缩略图和导出都用这张纹理（D-55）
        if let Some(noise) = &incoming.noise {
            let denoiser = self.raw_denoiser.as_ref().expect("begin_raw_photo 建好的");
            let gpu = Gpu {
                device: &self.device,
                queue: &self.queue,
            };
            denoiser.denoise(gpu, &pending.texture, noise);
        }
        let color_source = if incoming.white_balance_assumed {
            ColorSource::CameraAssumedD65
        } else {
            ColorSource::Camera
        };
        let summary = photo_exif::format_shooting_summary(&incoming.exif);
        let capture_time = CaptureDateTime::from_exif_fields(
            incoming.exif.date_time_original.as_deref(),
            incoming.exif.offset_time_original.as_deref(),
        );
        let camera_name = (!incoming.camera_name.is_empty()).then_some(incoming.camera_name);
        let meta = PhotoMetaDto {
            width: incoming.width,
            height: incoming.height,
            pixel_format: PixelFormat::Rgba16,
            is_8bit: false,
            is_embedded_preview: false,
            color_source,
            camera_name,
            shooting_summary: summary,
            exif: incoming.exif.clone(),
            date_stamp_date_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::Date)),
            date_stamp_date_time_preview: capture_time
                .and_then(|dt| dt.format_stamp(DateStampMode::DateTime)),
            decode_ms: 0.0,
            upload_ms: pending.upload_ms,
            recovered_pixels: recovered_pixels.max(0.0) as u64,
            skipped_opcodes: incoming.skipped_opcodes,
        };

        // 从内嵌预览换到真 RAW：先把屏幕上的内嵌预览存成快照，之后几帧淡出（不硬切）
        if self.photo.as_ref().is_some_and(|p| p.is_embedded_preview) {
            self.begin_crossfade();
        }
        let raw_size = Size::new(incoming.width, incoming.height);
        let fingerprint = border::photo_fingerprint_u8(raw_size, &pending.fp_samples);
        self.install_photo(LoadedPhoto {
            size: raw_size,
            texture: pending.texture,
            color_space: pending.color_space,
            exif: incoming.exif,
            is_embedded_preview: false,
            fingerprint,
            capture_time,
        });

        serde_json::to_string(&meta)
            .map_err(|e| JsValue::from_str(&format!("序列化 RAW 元数据失败：{e}")))
    }

    /// 建好 RAW 降噪管线（D-55）。前端在内嵌预览上屏之后就调用，和 RAW 解码同时进行：浏览器没有缓存时编译
    /// 着色器要占住 GPU 约 0.9 秒。已经建好就什么也不做。
    pub fn warm_raw_denoiser(&mut self) {
        if self.raw_denoiser.is_none() {
            self.raw_denoiser = Some(RawDenoiser::new(&self.device));
        }
    }

    /// 丢掉没提交的分块 RAW（切图、出错回退时）。
    pub fn abort_raw_photo(&mut self) {
        self.pending_raw = None;
    }

    /// 把最近一次上屏的画面重画进画布同尺寸的快照纹理，作为淡入的旧画面。
    fn begin_crossfade(&mut self) {
        self.crossfade = None;
        let canvas = (self.surface_config.width, self.surface_config.height);
        let Some(last) = self
            .last_presented
            .as_ref()
            .filter(|f| f.photo_gen == self.photo_gen && f.canvas == canvas)
        else {
            return;
        };
        let snapshot = self.blit.create_snapshot(&self.device, canvas.0, canvas.1);
        let view = snapshot.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("komo-web-fade-snapshot"),
            });
        self.blit.record_rect(
            &self.device,
            &self.queue,
            &mut encoder,
            &last.texture,
            &view,
            last.rect,
        );
        self.queue.submit([encoder.finish()]);
        self.crossfade = Some(Crossfade {
            snapshot,
            canvas,
            start_ms: None,
        });
    }

    /// 当前淡入的快照不透明度（`None` 表示没有淡入或已结束）；第一次调用时开始计时。
    fn crossfade_alpha(&mut self) -> Option<f32> {
        let canvas = (self.surface_config.width, self.surface_config.height);
        let fade = self.crossfade.as_mut().filter(|f| f.canvas == canvas)?;
        let now = performance_now();
        let start = *fade.start_ms.get_or_insert(now);
        let t = ((now - start) / CROSSFADE_MS).clamp(0.0, 1.0);
        if t >= 1.0 {
            self.crossfade = None;
            return None;
        }
        // 先快后慢的 smoothstep，旧画面从 1 淡到 0
        Some((1.0 - t * t * (3.0 - 2.0 * t)) as f32)
    }

    /// 取 Surface 当前帧；丢失 / 过期时重配并返回 `None`（下一帧再画）。
    fn acquire_surface_frame(&mut self) -> Result<Option<wgpu::SurfaceTexture>, JsValue> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => Ok(Some(tex)),
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.surface_config);
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                Err(JsValue::from_str("获取 WebGPU Surface 帧发生校验错误"))
            }
        }
    }

    /// 淡入进行中、没有新渲染请求的帧：只把最近一次的结果和旧画面快照按当前透明度重画上屏，
    /// 不重跑流水线。返回淡入是否还要继续（外壳据此再排一帧）。
    pub fn present_fade(&mut self) -> Result<bool, JsValue> {
        if self.crossfade.is_none() {
            return Ok(false);
        }
        let canvas = (self.surface_config.width, self.surface_config.height);
        let Some((texture, rect)) = self
            .last_presented
            .as_ref()
            .filter(|f| f.photo_gen == self.photo_gen && f.canvas == canvas)
            .map(|f| (f.texture.clone(), f.rect))
        else {
            self.crossfade = None;
            return Ok(false);
        };
        let Some(alpha) = self.crossfade_alpha() else {
            // 最后一帧：去掉快照，只画新画面
            if let Some(frame) = self.acquire_surface_frame()? {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    self.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("komo-web-fade-end"),
                        });
                self.blit.record_rect(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &texture,
                    &view,
                    rect,
                );
                self.queue.submit([encoder.finish()]);
                self.queue.present(frame);
            }
            return Ok(false);
        };
        let Some(frame) = self.acquire_surface_frame()? else {
            return Ok(true);
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("komo-web-fade"),
            });
        self.blit.record_rect(
            &self.device,
            &self.queue,
            &mut encoder,
            &texture,
            &view,
            rect,
        );
        let snapshot = self.crossfade.as_ref().map(|f| f.snapshot.clone());
        if let Some(snapshot) = snapshot {
            self.blit.record_fade(
                &self.device,
                &self.queue,
                &mut encoder,
                &snapshot,
                &view,
                alpha,
            );
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(true)
    }

    fn install_photo(&mut self, loaded: LoadedPhoto) {
        // 别的换图（常规图、新的内嵌预览）不淡入；从内嵌预览换真 RAW 时调用方已先拍好快照
        if !self
            .photo
            .as_ref()
            .is_some_and(|p| p.is_embedded_preview && !loaded.is_embedded_preview)
        {
            self.crossfade = None;
        }
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        self.scheduler
            .set_photo(gpu, loaded.texture.clone(), &loaded.color_space);
        self.scheduler.set_photo_seed(loaded.fingerprint);
        self.scheduler.set_capture_time(loaded.capture_time);
        self.photo = Some(loaded);
        self.photo_gen = self.photo_gen.wrapping_add(1);
        self.full_frame = None;
        self.region_frame = None;
        self.backdrop_full = None;
        self.crop_frame = None;
    }

    // -----------------------------------------------------------------------
    // EditState / History / TOML 读写
    // -----------------------------------------------------------------------

    pub fn get_history_snapshot_json(&self) -> String {
        let snap = HistorySnapshotDto {
            state: self.preview_state.clone(),
            can_undo: self.history.undo_steps() > 0,
            can_redo: self.history.redo_steps() > 0,
            paper_locked: self.paper_locked,
        };
        serde_json::to_string(&snap).expect("HistorySnapshotDto 序列化不会失败")
    }

    pub fn set_paper_locked(&mut self, locked: bool) {
        self.paper_locked = locked;
    }

    /// 拖动中的临时状态预览（不入撤销历史）。
    pub fn preview_state_json(&mut self, state_json: &str) -> Result<(), JsValue> {
        let state: EditState = serde_json::from_str(state_json)
            .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
        state
            .validate()
            .map_err(|e| JsValue::from_str(&format!("参数越界：{e}")))?;
        self.preview_state = state;
        Ok(())
    }

    /// 提交编辑状态进入撤销历史并返回最新快照 JSON。
    pub fn commit_state_json(&mut self, state_json: &str) -> Result<String, JsValue> {
        let state: EditState = serde_json::from_str(state_json)
            .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
        state
            .validate()
            .map_err(|e| JsValue::from_str(&format!("参数越界：{e}")))?;
        self.history.commit(state.clone());
        self.preview_state = state;
        Ok(self.get_history_snapshot_json())
    }

    /// 撤销一步并返回最新快照 JSON。
    pub fn undo(&mut self) -> String {
        if let Some(prev) = self.history.undo() {
            self.preview_state = prev.clone();
        }
        self.get_history_snapshot_json()
    }

    /// 重做一步并返回最新快照 JSON。
    pub fn redo(&mut self) -> String {
        if let Some(next) = self.history.redo() {
            self.preview_state = next.clone();
        }
        self.get_history_snapshot_json()
    }

    /// 以指定初始状态重置干净撤销历史（打开新照片/载入 sidecar 时避免污染撤销栈）。
    pub fn reset_history(
        &mut self,
        state_json: &str,
        paper_locked: bool,
    ) -> Result<String, JsValue> {
        let state: EditState = serde_json::from_str(state_json)
            .map_err(|e| JsValue::from_str(&format!("解析 EditState 失败：{e}")))?;
        state
            .validate()
            .map_err(|e| JsValue::from_str(&format!("参数越界：{e}")))?;
        self.paper_locked = paper_locked;
        self.history = History::new(state.clone());
        self.preview_state = state;
        Ok(self.get_history_snapshot_json())
    }

    /// 全部复位为默认状态（保留当前照片的自动测光基准 `base_exposure`，用户侧负片曝光归 `0.0`），记一步撤销。
    pub fn reset_all(&mut self) -> String {
        let base_exposure = self.preview_state.film.base_exposure;
        let mut state = EditState::default();
        state.film.base_exposure = base_exposure;
        self.paper_locked = false;
        self.history.commit(state.clone());
        self.preview_state = state;
        self.get_history_snapshot_json()
    }

    /// 将当前编辑状态序列化为当前版本（第 9 版）`.komo` TOML 文本。
    pub fn export_toml(&self) -> Result<String, JsValue> {
        edit::to_toml(&self.preview_state, env!("CARGO_PKG_VERSION"))
            .map_err(|e| JsValue::from_str(&format!("导出 .komo TOML 失败：{e}")))
    }

    /// 读取 `.komo` TOML 文本（自动无损迁移 1–8 版），写入历史并返回加载结果 JSON。
    pub fn import_toml(&mut self, text: &str) -> Result<String, JsValue> {
        let loaded = edit::from_toml(text)
            .map_err(|e| JsValue::from_str(&format!("解析 .komo TOML 失败：{e}")))?;
        self.history.commit(loaded.state.clone());
        self.preview_state = loaded.state.clone();
        let dto = TomlLoadDto {
            state: loaded.state,
            format_version: loaded.format,
            migrated: loaded.format < edit::FORMAT_VERSION,
            can_undo: self.history.undo_steps() > 0,
            can_redo: self.history.redo_steps() > 0,
        };
        serde_json::to_string(&dto)
            .map_err(|e| JsValue::from_str(&format!("序列化 TomlLoadDto 失败：{e}")))
    }

    // -----------------------------------------------------------------------
    // 实时渲染上屏（严格遵循 W0 结论：rAF 零拷贝同步提交，绝不每帧 await onSubmittedWorkDone）
    // -----------------------------------------------------------------------

    /// 设置画面外的观片舱衬底色（显示编码值 0..1，与页面衬底一致）和「适应」模式的装裱留白（画布物理像素）。
    pub fn set_stage_backdrop(&mut self, r: f32, g: f32, b: f32, fit_padding: f64) {
        self.stage_clear = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), 1.0];
        self.fit_padding = fit_padding.max(0.0);
    }

    /// 渲染当前照片到 WebGPU Surface 并立即 `present()`（同步、零 GPU 阻塞等待）。
    ///
    /// 画布始终铺满观片舱，照片按倍率与平移落位（与桌面预览同一套视口规则）：
    /// - `phase_str`: `"interactive"` 或 `"settled"`；
    /// - `zoom_mode`: `"fit"`（适应，倍率由画布与装裱留白推出、居中）、`"actual"`（100%，倍率 1）
    ///   或 `"custom"`（自由倍率，用 `scale`）；
    /// - `scale`: 屏幕物理像素 / 源图像素，只在 `"custom"` 下使用；
    /// - `pan_x` / `pan_y`: 照片中心相对画布中心的物理像素偏移（`"fit"` 下忽略）；
    /// - `compare_original`: 为 `true` 时执行匹配曝光原图对比（D-37，走引擎 `with_exposure_ev`）。
    ///
    /// 倍率 `>= REGION_RENDER_THRESHOLD` 时按可见源图矩形做 1:1 局部渲染：已缓存的 `Settled` 1:1 帧完全覆盖
    /// 新可见区域时直接复用，纯平移/缩放的 `Interactive` 期间复用已有 1:1 帧与整幅底图零重渲（D-40 补充二），
    /// 松手/停手 `Settled` 再按 1:1 补全；更小时按适应画布的整幅尺寸渲染并复用，缩放中与停手后均不重复重渲。
    pub fn render_frame(
        &mut self,
        phase_str: &str,
        zoom_mode: &str,
        scale: f64,
        pan_x: f64,
        pan_y: f64,
        compare_original: bool,
    ) -> Result<String, JsValue> {
        let Some(photo) = self.photo.as_ref() else {
            return Ok(r#"{"rendered":false}"#.to_string());
        };
        let photo_size = photo.size;
        let photo_color_space = photo.color_space.clone();
        let effective_size = self.preview_state.composition.effective_size(photo_size);
        let canvas_photo_size =
            border::compute_layout(effective_size, &self.preview_state.border).canvas_size;

        let canvas_w = self.surface_config.width.max(1);
        let canvas_h = self.surface_config.height.max(1);
        let phase = if phase_str == "interactive" {
            Phase::Interactive
        } else {
            Phase::Settled
        };
        let view = self.resolve_view(
            canvas_photo_size,
            canvas_w,
            canvas_h,
            zoom_mode,
            scale,
            pan_x,
            pan_y,
        );

        let t0 = performance_now();
        self.crop_frame = None;
        let plan = if compare_original {
            self.full_frame = None;
            self.region_frame = None;
            self.backdrop_full = None;
            let Some(res) = self.render_original_texture(
                &photo_color_space,
                canvas_photo_size,
                canvas_w,
                canvas_h,
                view,
            ) else {
                return Ok(r#"{"rendered":false}"#.to_string());
            };
            res
        } else if view.scale >= REGION_RENDER_THRESHOLD {
            self.promote_full_to_backdrop();
            if self
                .backdrop_full
                .as_ref()
                .is_some_and(|b| b.photo_gen != self.photo_gen || b.state != self.preview_state)
            {
                self.backdrop_full = None;
            }
            let Some(res) =
                self.render_region_view(canvas_photo_size, canvas_w, canvas_h, phase, view)
            else {
                return Ok(r#"{"rendered":false}"#.to_string());
            };
            res
        } else {
            self.region_frame = None;
            self.backdrop_full = None;
            let Some(res) =
                self.render_full_view(canvas_photo_size, canvas_w, canvas_h, phase, view)
            else {
                return Ok(r#"{"rendered":false}"#.to_string());
            };
            res
        };

        let Some(frame) = self.acquire_surface_frame()? else {
            return Ok(r#"{"rendered":false}"#.to_string());
        };

        let target_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("komo-web-present"),
            });

        let presented: Option<(&wgpu::Texture, BlitRect)> = match (&plan.backdrop, &plan.primary) {
            (Some((bg_tex, bg_rect)), Some((fg_tex, fg_rect))) => {
                self.blit.record_rect(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    bg_tex,
                    &target_view,
                    *bg_rect,
                );
                self.blit.record_rect_overlay(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    fg_tex,
                    &target_view,
                    *fg_rect,
                );
                Some((fg_tex, *fg_rect))
            }
            (None, Some((fg_tex, fg_rect))) => {
                self.blit.record_rect(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    fg_tex,
                    &target_view,
                    *fg_rect,
                );
                Some((fg_tex, *fg_rect))
            }
            (Some((bg_tex, bg_rect)), None) => {
                self.blit.record_rect(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    bg_tex,
                    &target_view,
                    *bg_rect,
                );
                Some((bg_tex, *bg_rect))
            }
            (None, None) => {
                self.blit
                    .record_clear(&mut encoder, &target_view, self.stage_clear);
                None
            }
        };
        if let Some((tex, rect)) = presented {
            self.last_presented = Some(PresentedFrame {
                texture: tex.clone(),
                rect,
                photo_gen: self.photo_gen,
                canvas: (canvas_w, canvas_h),
            });
        }
        // 换图淡入中：旧画面快照按当前透明度叠在新画面上（直方图仍只统计新画面）
        let fade_alpha = self.crossfade_alpha();
        if let (Some(alpha), Some(fade)) = (fade_alpha, self.crossfade.as_ref()) {
            self.blit.record_fade(
                &self.device,
                &self.queue,
                &mut encoder,
                &fade.snapshot,
                &target_view,
                alpha,
            );
        }

        // 若有空闲的 1,040 B 直方图读回槽，在同一次提交里顺带统计并拷贝，绝不阻塞 rAF。
        let mut queued_histogram = false;
        if let Some((hist_tex, _)) = presented
            && self.pending_histogram.is_none()
        {
            let slot = self.hist_next % 2;
            if !self.hist_busy[slot].load(Ordering::Acquire) {
                self.hist_busy[slot].store(true, Ordering::Release);
                self.hist_next = self.hist_next.wrapping_add(1);
                let gpu = Gpu {
                    device: &self.device,
                    queue: &self.queue,
                };
                self.histogram.record_in_rect_excluding(
                    gpu,
                    &mut encoder,
                    hist_tex,
                    ChannelOrder::Rgba,
                    plan.hist_rect,
                    plan.hist_exclude,
                );
                encoder.copy_buffer_to_buffer(
                    self.histogram.output_buffer(),
                    0,
                    &self.hist_staging[slot],
                    0,
                    HISTOGRAM_BUFFER_SIZE,
                );
                self.pending_histogram = Some(HistogramReadback {
                    buffer: self.hist_staging[slot].clone(),
                    busy: Arc::clone(&self.hist_busy[slot]),
                });
                queued_histogram = true;
            }
        }

        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        let submit_ms = performance_now() - t0;

        Ok(serde_json::json!({
            "rendered": true,
            "renderWidth": plan.render_w,
            "renderHeight": plan.render_h,
            "submitMs": submit_ms,
            "hasHistogram": queued_histogram,
            "fading": fade_alpha.is_some(),
        })
        .to_string())
    }

    /// 裁剪模式零拷贝渲染上屏（`Scheduler::render_crop_preview` → WebGPU `BlitPass` → `present()`）：
    /// 按取景窗参考框 `[view_u0, view_v0, view_u1, view_v1]`（无效或未传时回落至当前裁剪框）将完整旋转底图
    /// 映射上屏；拖移/缩放底图或播放回中动画时命中 `crop_frame` 缓存直接 Blit，零胶片重算。
    pub fn render_crop_frame(
        &mut self,
        phase_str: &str,
        view_u0: f64,
        view_v0: f64,
        view_u1: f64,
        view_v1: f64,
    ) -> Result<String, JsValue> {
        let Some(photo) = self.photo.as_ref() else {
            return Ok(r#"{"rendered":false}"#.to_string());
        };
        let photo_size = photo.size;
        let canvas_w = self.surface_config.width.max(1);
        let canvas_h = self.surface_config.height.max(1);
        let phase = if phase_str == "interactive" {
            Phase::Interactive
        } else {
            Phase::Settled
        };
        self.full_frame = None;
        self.region_frame = None;
        self.backdrop_full = None;

        let t0 = performance_now();
        let pad = self.fit_padding.round().max(0.0) as u32;
        let inner = Size::new(
            canvas_w.saturating_sub(pad * 2).max(1),
            canvas_h.saturating_sub(pad * 2).max(1),
        );
        let comp = self.preview_state.composition;
        let mut base_state = self.preview_state.clone();
        base_state.composition.crop = [0.0, 0.0, 1.0, 1.0];
        base_state.composition.aspect = None;
        base_state.border.style = BorderStyle::None;
        let reusable = self.crop_frame.as_ref().is_some_and(|c| {
            c.photo_gen == self.photo_gen
                && c.base_state == base_state
                && c.inner == inner
                && c.backdrop == self.stage_clear
                && (phase == Phase::Interactive || c.phase == Phase::Settled)
        });

        let texture = if reusable {
            self.crop_frame
                .as_ref()
                .expect("已检查复用命中")
                .texture
                .clone()
        } else {
            self.crop_frame = None;
            let backdrop_linear = srgb_clear_to_linear_rgb(self.stage_clear);
            let seq = self.clock.issue();
            let gpu = Gpu {
                device: &self.device,
                queue: &self.queue,
            };
            let Some(rendered) = self.scheduler.render_crop_preview(
                gpu,
                seq,
                phase,
                &self.preview_state,
                inner,
                backdrop_linear,
                &self.clock,
            ) else {
                return Ok(r#"{"rendered":false}"#.to_string());
            };
            self.crop_frame = Some(CropFrame {
                photo_gen: self.photo_gen,
                base_state,
                inner,
                backdrop: self.stage_clear,
                phase,
                texture: rendered.texture.clone(),
            });
            rendered.texture
        };

        let stage = comp.crop_stage_layout(photo_size);
        let view_rect = if view_u0.is_finite()
            && view_v0.is_finite()
            && view_u1.is_finite()
            && view_v1.is_finite()
            && view_u1 > view_u0 + 1e-6
            && view_v1 > view_v0 + 1e-6
        {
            [view_u0, view_v0, view_u1, view_v1]
        } else {
            stage.crop_rect
        };

        let avail_w = (f64::from(canvas_w) - self.fit_padding * 2.0).max(1.0);
        let avail_h = (f64::from(canvas_h) - self.fit_padding * 2.0).max(1.0);
        let sw_px = f64::from(stage.canvas_size.width.max(1));
        let sh_px = f64::from(stage.canvas_size.height.max(1));
        let rw = ((view_rect[2] - view_rect[0]) * sw_px).max(1.0);
        let rh = ((view_rect[3] - view_rect[1]) * sh_px).max(1.0);
        let scale = (avail_w / rw).min(avail_h / rh);
        let pan_x = (0.5 - (view_rect[0] + view_rect[2]) * 0.5) * sw_px * scale;
        let pan_y = (0.5 - (view_rect[1] + view_rect[3]) * 0.5) * sh_px * scale;

        let Some(vis) = visible_rects(
            stage.canvas_size,
            canvas_w,
            canvas_h,
            ViewTransform {
                scale,
                pan: (pan_x, pan_y),
            },
        ) else {
            return Ok(r#"{"rendered":false}"#.to_string());
        };

        let Some(frame) = self.acquire_surface_frame()? else {
            return Ok(r#"{"rendered":false}"#.to_string());
        };
        let (src_uv, dst_rect) = full_view_blit(&vis, stage.canvas_size, canvas_w, canvas_h, None);
        let blit_rect = BlitRect {
            src_uv,
            dst_rect,
            clear_color: self.stage_clear,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("komo-web-crop-present"),
            });
        self.blit.record_rect(
            &self.device,
            &self.queue,
            &mut encoder,
            &texture,
            &view,
            blit_rect,
        );
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        let submit_ms = performance_now() - t0;

        Ok(serde_json::json!({
            "rendered": true,
            "renderWidth": texture.width(),
            "renderHeight": texture.height(),
            "submitMs": submit_ms,
            "hasHistogram": false,
            "fading": false,
            "stageDstRect": dst_rect,
        })
        .to_string())
    }

    /// 取出刚提交的 1,040 B 异步直方图读回句柄（JS 侧可不阻塞 `rAF` 并发 `await read_json()`）。
    pub fn take_histogram_readback(&mut self) -> Option<HistogramReadback> {
        self.pending_histogram.take()
    }

    /// 把外壳给的缩放模式解析成实际倍率与平移（画布物理像素）。
    #[allow(clippy::too_many_arguments)]
    fn resolve_view(
        &self,
        photo_size: Size,
        canvas_w: u32,
        canvas_h: u32,
        zoom_mode: &str,
        scale: f64,
        pan_x: f64,
        pan_y: f64,
    ) -> ViewTransform {
        match zoom_mode {
            "fit" => ViewTransform {
                scale: fit_scale(photo_size, canvas_w, canvas_h, self.fit_padding),
                pan: (0.0, 0.0),
            },
            "actual" => ViewTransform {
                scale: 1.0,
                pan: (pan_x, pan_y),
            },
            _ => ViewTransform {
                scale: if scale.is_finite() && scale > 0.0 {
                    scale.clamp(MIN_VIEW_SCALE, MAX_VIEW_SCALE)
                } else {
                    1.0
                },
                pan: (pan_x, pan_y),
            },
        }
    }

    /// 将当前同照片、同参数的 `Settled` 整幅帧复制成独立纹理存为 `backdrop_full`，
    /// 防止后续 `Scheduler::render_region` 覆写共享输出纹理。
    fn promote_full_to_backdrop(&mut self) {
        let Some(full) = self.full_frame.take() else {
            return;
        };
        if full.photo_gen != self.photo_gen
            || full.state != self.preview_state
            || full.phase != Phase::Settled
        {
            return;
        }
        let width = full.texture.width().max(1);
        let height = full.texture.height().max(1);
        let copy = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("komo-web-backdrop-full"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: full.texture.format(),
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("komo-web-backdrop-copy"),
            });
        encoder.copy_texture_to_texture(
            full.texture.as_image_copy(),
            copy.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        self.backdrop_full = Some(BackdropFull {
            photo_gen: full.photo_gen,
            state: full.state,
            texture: copy,
        });
    }

    /// 倍率 `>= REGION_RENDER_THRESHOLD`：按可见源图矩形向引擎请求 1:1 局部渲染，再由 Blit 按倍率落位。
    /// - 已缓存的 `Settled` 1:1 满分辨率局部帧完全覆盖当前可见区域时，直接 Blit 复用，零胶片重算；
    /// - 纯平移/缩放交互期间（`phase == Phase::Interactive` 且参数未变）复用已有 `Settled` 1:1 帧与整幅底图，
    ///   不触发降分辨率重渲（D-40 补充二），松手/停手 `Settled` 后一次 1:1 补全；
    /// - 100% 下拖动参数滑块时参数已变，缓存不命中，仍走 `Scheduler::render_region` 交互预算保 60 Hz 跟手。
    fn render_region_view(
        &mut self,
        photo_size: Size,
        canvas_w: u32,
        canvas_h: u32,
        phase: Phase,
        view: ViewTransform,
    ) -> Option<PresentPlan> {
        let vis = visible_rects(photo_size, canvas_w, canvas_h, view)?;
        let [vis_px0, vis_py0, vis_px1, vis_py1] = vis.source;

        let ox = (vis_px0.floor() as u32).min(photo_size.width.saturating_sub(1));
        let oy = (vis_py0.floor() as u32).min(photo_size.height.saturating_sub(1));
        let ex = (vis_px1.ceil() as u32).clamp(ox + 1, photo_size.width);
        let ey = (vis_py1.ceil() as u32).clamp(oy + 1, photo_size.height);
        let region = RenderRegion {
            origin: [ox, oy],
            size: Size::new(ex - ox, ey - oy),
        };

        let matching_region = self.region_frame.as_ref().filter(|r| {
            r.photo_gen == self.photo_gen
                && r.state == self.preview_state
                && r.photo_size == photo_size
        });
        let matching_backdrop = self
            .backdrop_full
            .as_ref()
            .filter(|b| b.photo_gen == self.photo_gen && b.state == self.preview_state);

        // 1. 已有 1:1 局部帧完全覆盖当前可见区域：无论 Interactive 还是 Settled 均直接零重渲复用。
        if let Some(r) = matching_region
            && region_contains(r.region, region)
        {
            let [sx, sy, sw, sh] = r.source_rect;
            let rect = BlitRect {
                src_uv: [
                    ((vis_px0 - sx) / sw.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_py0 - sy) / sh.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_px1 - vis_px0) / sw.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_py1 - vis_py0) / sh.max(1e-6)).clamp(0.0, 1.0) as f32,
                ],
                dst_rect: vis.dst_rect(canvas_w, canvas_h),
                clear_color: self.stage_clear,
            };
            return Some(PresentPlan::single(r.texture.clone(), rect, None, None));
        }

        // 2. 纯平移/缩放交互期间（参数未变，已有同参数 1:1 帧或整幅底图）：直接高刷 Blit 已有画面，不降分辨率重渲。
        if phase == Phase::Interactive && (matching_region.is_some() || matching_backdrop.is_some())
        {
            let backdrop = matching_backdrop.map(|b| {
                let (src_uv, dst_rect) = full_view_blit(&vis, photo_size, canvas_w, canvas_h, None);
                (
                    b.texture.clone(),
                    BlitRect {
                        src_uv,
                        dst_rect,
                        clear_color: self.stage_clear,
                    },
                )
            });
            let primary = matching_region.and_then(|r| {
                let (src_uv, dst_rect) =
                    region_blit_rect(&vis, r.source_rect, canvas_w, canvas_h, view.scale)?;
                Some((
                    r.texture.clone(),
                    BlitRect {
                        src_uv,
                        dst_rect,
                        clear_color: self.stage_clear,
                    },
                ))
            });
            let (render_w, render_h) = primary
                .as_ref()
                .or(backdrop.as_ref())
                .map(|(t, _)| (t.width(), t.height()))
                .unwrap_or((canvas_w, canvas_h));
            return Some(PresentPlan {
                backdrop,
                primary,
                render_w,
                render_h,
                hist_rect: None,
                hist_exclude: None,
            });
        }

        // 3. 停手补全或参数变更：调用引擎局部渲染（参数拖动中仍享 D-40 交互预算；Settled 补全 1:1 满分辨率）。
        self.region_frame = None;
        let seq = self.clock.issue();
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        let rendered = self.scheduler.render_region(
            gpu,
            seq,
            phase,
            &self.preview_state,
            photo_size,
            region,
            &self.clock,
        )?;
        let source_rect = rendered.geometry.source_rect();
        if phase == Phase::Settled && rendered.geometry.size == photo_size {
            self.region_frame = Some(RegionFrame {
                photo_gen: self.photo_gen,
                state: self.preview_state.clone(),
                photo_size,
                region,
                source_rect,
                texture: rendered.texture.clone(),
            });
        }

        // 依据实际覆盖源图矩形精确裁切可见子矩形，确保拖动降分辨率、放大复用与松手满分辨率零错位。
        let [sx, sy, sw, sh] = source_rect;
        let u0 = ((vis_px0 - sx) / sw.max(1e-6)).clamp(0.0, 1.0) as f32;
        let v0 = ((vis_py0 - sy) / sh.max(1e-6)).clamp(0.0, 1.0) as f32;
        let u_span = ((vis_px1 - vis_px0) / sw.max(1e-6)).clamp(0.0, 1.0) as f32;
        let v_span = ((vis_py1 - vis_py0) / sh.max(1e-6)).clamp(0.0, 1.0) as f32;

        let rect = BlitRect {
            src_uv: [u0, v0, u_span, v_span],
            dst_rect: vis.dst_rect(canvas_w, canvas_h),
            clear_color: self.stage_clear,
        };
        Some(PresentPlan::single(rendered.texture, rect, None, None))
    }

    /// 倍率 `< REGION_RENDER_THRESHOLD`：始终按适应画布（扣除装裱留白）的整幅尺寸渲染，与桌面预览一致；
    /// 照片、参数与目标尺寸不变时（`Settled` 已就绪或仍在 `Interactive` 中）直接 Blit 复用，零重渲且颗粒不闪变。
    fn render_full_view(
        &mut self,
        photo_size: Size,
        canvas_w: u32,
        canvas_h: u32,
        phase: Phase,
        view: ViewTransform,
    ) -> Option<PresentPlan> {
        let vis = visible_rects(photo_size, canvas_w, canvas_h, view)?;
        let display = fit_padded_size(photo_size, canvas_w, canvas_h, self.fit_padding);

        let reusable = self.full_frame.as_ref().is_some_and(|f| {
            f.photo_gen == self.photo_gen
                && f.state == self.preview_state
                && f.display == display
                && (f.phase == Phase::Settled || phase == Phase::Interactive)
        });
        let (texture, image_rect, date_stamp_rect) = if reusable {
            self.full_frame
                .as_ref()
                .map(|f| (f.texture.clone(), f.image_rect, f.date_stamp_rect))?
        } else {
            self.full_frame = None;
            let seq = self.clock.issue();
            let gpu = Gpu {
                device: &self.device,
                queue: &self.queue,
            };
            let rendered = self.scheduler.render(
                gpu,
                RenderRequest {
                    seq,
                    phase,
                    state: self.preview_state.clone(),
                    display,
                },
                &self.clock,
            )?;
            self.full_frame = Some(FullFrame {
                photo_gen: self.photo_gen,
                state: self.preview_state.clone(),
                display,
                phase,
                image_rect: rendered.image_rect,
                date_stamp_rect: rendered.date_stamp_rect,
                texture: rendered.texture.clone(),
            });
            (
                rendered.texture,
                rendered.image_rect,
                rendered.date_stamp_rect,
            )
        };

        // 纹理尺寸恰好等于当前物理显示尺寸（典型为 Fit 模式）时照片起点对齐物理像素（见 `full_view_blit`）。
        let shown_w = (f64::from(photo_size.width) * view.scale).round() as u32;
        let shown_h = (f64::from(photo_size.height) * view.scale).round() as u32;
        let pixel_aligned = (texture.width() == shown_w && texture.height() == shown_h)
            .then_some(Size::new(texture.width(), texture.height()));
        let (src_uv, dst) = full_view_blit(&vis, photo_size, canvas_w, canvas_h, pixel_aligned);
        let rect = BlitRect {
            src_uv,
            dst_rect: dst,
            clear_color: self.stage_clear,
        };
        Some(PresentPlan::single(
            texture,
            rect,
            Some(image_rect),
            date_stamp_rect,
        ))
    }

    /// 跳过胶片模拟链路，经引擎 `Scheduler::render_original` 原位切回匹配曝光原图（保留边框不动）。
    #[allow(clippy::too_many_arguments)]
    fn render_original_texture(
        &mut self,
        color_space: &SourceColorSpace,
        canvas_photo_size: Size,
        canvas_w: u32,
        canvas_h: u32,
        view: ViewTransform,
    ) -> Option<PresentPlan> {
        let vis = visible_rects(canvas_photo_size, canvas_w, canvas_h, view)?;
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        let seq = self.clock.issue();
        if view.scale >= REGION_RENDER_THRESHOLD {
            let [vis_px0, vis_py0, vis_px1, vis_py1] = vis.source;
            let ox = (vis_px0.floor() as u32).min(canvas_photo_size.width.saturating_sub(1));
            let oy = (vis_py0.floor() as u32).min(canvas_photo_size.height.saturating_sub(1));
            let ex = (vis_px1.ceil() as u32).clamp(ox + 1, canvas_photo_size.width);
            let ey = (vis_py1.ceil() as u32).clamp(oy + 1, canvas_photo_size.height);
            let region = RenderRegion {
                origin: [ox, oy],
                size: Size::new(ex - ox, ey - oy),
            };
            let rendered = self.scheduler.render_original(
                gpu,
                seq,
                Phase::Settled,
                &self.preview_state,
                color_space,
                region.size,
                Some(region),
            )?;
            let [sx, sy, sw, sh] = rendered.geometry.source_rect();
            let rect = BlitRect {
                src_uv: [
                    ((vis_px0 - sx) / sw.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_py0 - sy) / sh.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_px1 - vis_px0) / sw.max(1e-6)).clamp(0.0, 1.0) as f32,
                    ((vis_py1 - vis_py0) / sh.max(1e-6)).clamp(0.0, 1.0) as f32,
                ],
                dst_rect: vis.dst_rect(canvas_w, canvas_h),
                clear_color: self.stage_clear,
            };
            return Some(PresentPlan::single(rendered.texture, rect, None, None));
        }

        let (display, actual_size) =
            full_view_display(canvas_photo_size, canvas_w, canvas_h, view.scale);
        let rendered = self.scheduler.render_original(
            gpu,
            seq,
            Phase::Settled,
            &self.preview_state,
            color_space,
            display,
            None,
        )?;
        let pixel_aligned = (actual_size
            && rendered.texture.width() == display.width
            && rendered.texture.height() == display.height)
            .then_some(display);
        let (src_uv, dst) =
            full_view_blit(&vis, canvas_photo_size, canvas_w, canvas_h, pixel_aligned);
        let rect = BlitRect {
            src_uv,
            dst_rect: dst,
            clear_color: self.stage_clear,
        };
        Some(PresentPlan::single(
            rendered.texture,
            rect,
            Some(rendered.image_rect),
            None,
        ))
    }

    // -----------------------------------------------------------------------
    // 异步独立任务构造（自动测光、缩略图批量渲染、分块导出）
    // -----------------------------------------------------------------------

    /// 构造独立异步自动测光任务。
    pub fn create_auto_exposure_task(&self) -> Result<AutoExposureTask, JsValue> {
        let photo = self
            .photo
            .as_ref()
            .ok_or_else(|| JsValue::from_str("尚未打开照片"))?;
        Ok(AutoExposureTask {
            device: self.device.clone(),
            queue: self.queue.clone(),
            photo_texture: photo.texture.clone(),
            photo_size: photo.size,
            color_space: photo.color_space.clone(),
        })
    }

    /// 准备批量胶片/相纸缩略图计划（持久复用 `thumb_scheduler`，零管线重编译；自动关闭颗粒），
    /// 参数取撤销历史里记下的状态，和桌面端一致：松手后马上又拖时，不会混进拖动中的临时值。
    /// 返回 JSON `{ width, height, items: [{ index }] }`。
    pub fn prepare_thumbnails(
        &mut self,
        max_side: u32,
        paper_locked: bool,
    ) -> Result<String, JsValue> {
        let photo = self
            .photo
            .as_ref()
            .ok_or_else(|| JsValue::from_str("尚未打开照片"))?;
        let gallery = StockGallery::from_library(&self.library);
        let states = gallery.build_states(self.history.current(), &self.library, paper_locked);
        let target_size = fit_max_side(photo.size, max_side.clamp(32, 512));

        let thumb_sched = self.thumb_scheduler.get_or_insert_with(|| {
            chain::scheduler(
                &self.device,
                Arc::clone(&self.library),
                self.display_space,
                ChannelOrder::Rgba,
            )
        });
        if self.thumb_photo_gen != self.photo_gen {
            let gpu = Gpu {
                device: &self.device,
                queue: &self.queue,
            };
            thumb_sched.set_photo(gpu, photo.texture.clone(), &photo.color_space);
            self.thumb_photo_gen = self.photo_gen;
        }

        let items: Vec<serde_json::Value> = (0..states.len())
            .map(|index| serde_json::json!({ "index": index }))
            .collect();

        self.thumb_states = states;
        self.thumb_target_size = target_size;

        Ok(serde_json::json!({
            "width": target_size.width,
            "height": target_size.height,
            "items": items,
        })
        .to_string())
    }

    /// 批量渲染指定索引集合的缩略图（复用持久化 `thumb_scheduler` 与 `InputTransform` 缓存），
    /// 将整批拷入单块共享暂存缓冲后返回独立的 [`ThumbnailBatchReadback`]，实现多张合批单次 `map_async`。
    pub fn render_thumbnail_batch(
        &mut self,
        indices: &[u32],
    ) -> Result<Option<ThumbnailBatchReadback>, JsValue> {
        if indices.is_empty() {
            return Ok(None);
        }
        let Some(thumb_sched) = self.thumb_scheduler.as_mut() else {
            return Err(JsValue::from_str("尚未调用 prepare_thumbnails"));
        };
        let target_size = self.thumb_target_size;
        let width = target_size.width;
        let height = target_size.height;
        let padded_row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let slot_bytes = u64::from(padded_row) * u64::from(height);

        let valid_indices: Vec<usize> = indices
            .iter()
            .map(|&i| i as usize)
            .filter(|&i| i < self.thumb_states.len())
            .collect();
        if valid_indices.is_empty() {
            return Ok(None);
        }
        let total_bytes = slot_bytes * (valid_indices.len() as u64);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("web-thumb-batch-readback"),
            size: total_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };

        for (slot, &idx) in valid_indices.iter().enumerate() {
            let state = &self.thumb_states[idx];
            let seq = self.thumb_clock.issue();
            let rendered = thumb_sched
                .render(
                    gpu,
                    RenderRequest {
                        seq,
                        phase: Phase::Settled,
                        state: state.clone(),
                        display: target_size,
                    },
                    &self.thumb_clock,
                )
                .ok_or_else(|| JsValue::from_str("缩略图渲染已取消"))?;

            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("web-thumb-batch-copy"),
                });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &rendered.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: (slot as u64) * slot_bytes,
                        bytes_per_row: Some(padded_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit([encoder.finish()]);
        }

        Ok(Some(ThumbnailBatchReadback {
            buffer: staging,
            indices: valid_indices,
            width,
            height,
            padded_row,
            slot_bytes,
            total_bytes,
        }))
    }

    /// 构造分块异步导出任务（`format`: `"jpeg8"` / `"tiff16"`；`space`: `"srgb"` / `"display_p3"` / `"adobe_rgb"`；
    /// `jpeg_quality`: 50–100，传 0 时回落默认 95）。
    pub fn create_export_task(
        &self,
        format_str: &str,
        space_str: &str,
        jpeg_quality: u8,
        tile_size: u32,
    ) -> Result<ExportTask, JsValue> {
        let photo = self
            .photo
            .as_ref()
            .ok_or_else(|| JsValue::from_str("尚未打开照片"))?;
        let format = match format_str {
            "jpeg8" | "jpeg" => ExportFormat::Jpeg8,
            "tiff16" | "tiff" => ExportFormat::Tiff16,
            other => {
                return Err(JsValue::from_str(&format!("不支持的导出格式：{other}")));
            }
        };
        let space = match space_str {
            "srgb" => ExportSpace::Srgb,
            "display_p3" | "p3" => ExportSpace::DisplayP3,
            "adobe_rgb" | "adobergb" => ExportSpace::AdobeRgb,
            other => {
                return Err(JsValue::from_str(&format!("不支持的导出色彩空间：{other}")));
            }
        };
        if !format.supports_space(space) {
            return Err(JsValue::from_str(&format!(
                "{format:?} 导出不支持 {space:?} 色彩空间"
            )));
        }

        let tile = if tile_size == 0 {
            EXPORT_TILE_SIZE
        } else {
            tile_size.clamp(256, 2048)
        };
        let effective_size = self.preview_state.composition.effective_size(photo.size);
        let full_size =
            border::compute_layout(effective_size, &self.preview_state.border).canvas_size;
        let mut tiles = Vec::new();
        let mut oy = 0u32;
        while oy < full_size.height {
            let mut ox = 0u32;
            while ox < full_size.width {
                tiles.push((ox, oy));
                ox += tile;
            }
            oy += tile;
        }

        let (film_name, paper_name) = export_exif_recipe_names(&self.library, &self.preview_state);

        let mut scheduler = chain::export_scheduler(
            &self.device,
            Arc::clone(&self.library),
            space,
            format.bit_depth(),
        );
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
        };
        scheduler.set_photo(gpu, photo.texture.clone(), &photo.color_space);
        scheduler.set_photo_seed(photo.fingerprint);
        scheduler.set_capture_time(photo.capture_time);

        let pixel_count = (full_size.width as usize) * (full_size.height as usize);
        let (rgb8, rgb16) = match format {
            ExportFormat::Jpeg8 => (vec![0u8; pixel_count * 3], Vec::new()),
            ExportFormat::Tiff16 => (Vec::new(), vec![0u16; pixel_count * 3]),
        };

        let quality = if jpeg_quality == 0 {
            komo_photo::JPEG_QUALITY
        } else {
            komo_photo::clamp_jpeg_quality(jpeg_quality)
        };

        Ok(ExportTask {
            device: self.device.clone(),
            queue: self.queue.clone(),
            scheduler,
            clock: RequestClock::new(),
            format,
            space,
            jpeg_quality: quality,
            full_size,
            tile_size: tile,
            state: self.preview_state.clone(),
            film_name,
            paper_name,
            exif: photo.exif.clone(),
            tiles,
            next_tile: 0,
            rgb8,
            rgb16,
            cancelled: false,
        })
    }

    // -----------------------------------------------------------------------
    // 显存与 CPU 缓存治理（visibilitychange / 低内存告警，D-38 / D-42）
    // -----------------------------------------------------------------------

    /// 释放 GPU 中间纹理与光晕低频图缓存（切标签页调用；保留已建 CPU LUT 缓存避免切回重算）。
    pub fn release_caches(&mut self) {
        self.full_frame = None;
        self.region_frame = None;
        self.backdrop_full = None;
        self.crop_frame = None;
        self.last_presented = None;
        self.crossfade = None;
        self.scheduler.release_caches();
        if let Some(thumb) = &mut self.thumb_scheduler {
            thumb.release_caches();
        }
    }

    /// 仅保留当前正在使用的胶片与相纸查找表，释放其余 CPU 3D LUT 缓存。
    pub fn trim_caches(&self) {
        let resolved = self.library.resolve_state(&self.preview_state);
        self.library
            .trim_caches(Some(&resolved.negative.id), Some(&resolved.paper.id));
    }
}

// ---------------------------------------------------------------------------
// 内部辅助函数
// ---------------------------------------------------------------------------

fn parse_stocks_from_js(film_tomls: &js_sys::Array) -> Result<Vec<FilmStock>, JsValue> {
    let mut stocks = Vec::with_capacity(film_tomls.length() as usize);
    for (idx, val) in film_tomls.iter().enumerate() {
        let text = val
            .as_string()
            .ok_or_else(|| JsValue::from_str(&format!("film_tomls[{idx}] 不是字符串")))?;
        let stock = FilmStock::from_toml(&text)
            .map_err(|e| JsValue::from_str(&format!("解析胶片包 #{idx} 失败：{e}")))?;
        stocks.push(stock);
    }
    Ok(stocks)
}

fn srgb_clear_to_linear_rgb(clear: [f32; 4]) -> [f32; 3] {
    let to_lin = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [to_lin(clear[0]), to_lin(clear[1]), to_lin(clear[2])]
}

fn fit_max_side(source: Size, max_side: u32) -> Size {
    let longest = source.width.max(source.height);
    if longest <= max_side {
        return source;
    }
    let scale = f64::from(max_side) / f64::from(longest);
    Size::new(
        ((f64::from(source.width) * scale).round() as u32).clamp(1, max_side),
        ((f64::from(source.height) * scale).round() as u32).clamp(1, max_side),
    )
}

/// 倍率不小于它时走 1:1 局部渲染，更小时整幅渲染（与桌面预览 `REGION_RENDER_THRESHOLD` 一致）。
const REGION_RENDER_THRESHOLD: f64 = 0.95;
/// 自由缩放的倍率范围（与桌面预览一致：最大 8 倍）。
const MIN_VIEW_SCALE: f64 = 0.01;
const MAX_VIEW_SCALE: f64 = 8.0;

/// 上一帧整幅渲染的结果，见 [`WebEngine::full_frame`]。
struct FullFrame {
    photo_gen: u64,
    state: EditState,
    display: Size,
    phase: Phase,
    image_rect: [u32; 4],
    date_stamp_rect: Option<[u32; 4]>,
    texture: wgpu::Texture,
}

/// 上一帧 1:1 满分辨率局部渲染的结果，见 [`WebEngine::region_frame`]。
struct RegionFrame {
    photo_gen: u64,
    state: EditState,
    photo_size: Size,
    region: RenderRegion,
    source_rect: [f64; 4],
    texture: wgpu::Texture,
}

/// 独立拷贝的整幅底图缓存，见 [`WebEngine::backdrop_full`]。
struct BackdropFull {
    photo_gen: u64,
    state: EditState,
    texture: wgpu::Texture,
}

/// 上一帧裁剪模式完整旋转底图缓存，见 [`WebEngine::crop_frame`]。
struct CropFrame {
    photo_gen: u64,
    base_state: EditState,
    inner: Size,
    backdrop: [f32; 4],
    phase: Phase,
    texture: wgpu::Texture,
}

async fn map_read_buffer(buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(0..size);
    let (tx, rx) = async_channel::bounded(1);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.try_send(res);
    });
    rx.recv()
        .await
        .map_err(|e| format!("map_async 通道异常：{e}"))?
        .map_err(|e| format!("map_async 失败：{e:?}"))?;
    let view = slice
        .get_mapped_range()
        .map_err(|e| format!("读取映射缓冲失败：{e:?}"))?;
    let bytes = view.to_vec();
    drop(view);
    buffer.unmap();
    Ok(bytes)
}

/// 整张 16 位 `Rgba16Uint` 原图纹理（内容待分块写入）。
fn create_rgba16_texture(device: &wgpu::Device, size: Size) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photo"),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PixelFormat::Rgba16.texture_format(),
        usage: IMAGE_USAGES | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// 从 JS `Uint8Array` 按单块 ≤ 32 MiB 复用缓冲流式写入纹理里的矩形 `[x, y, w, h]`，
/// 避免 `wasm-bindgen` 将 360–488 MiB 整张 RAW 像素一次拷入常驻 `Render Worker` 的 WASM 线性内存。
fn write_js_rgba16_rect(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    [x, y, width, height]: [u32; 4],
    pixels: &js_sys::Uint8Array,
) {
    let bpp = PixelFormat::Rgba16.bytes_per_pixel();
    let row_bytes = (width as usize) * bpp;
    let rows_per_chunk = (komo_photo::UPLOAD_CHUNK_BYTES / row_bytes)
        .max(1)
        .min(height as usize);
    let mut chunk_buf = vec![0u8; rows_per_chunk * row_bytes];

    let mut row = 0usize;
    while row < height as usize {
        let rows = rows_per_chunk.min((height as usize) - row);
        let byte_len = rows * row_bytes;
        let byte_start = (row * row_bytes) as u32;
        let byte_end = byte_start + (byte_len as u32);
        pixels
            .subarray(byte_start, byte_end)
            .copy_to(&mut chunk_buf[..byte_len]);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x,
                    y: y + row as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &chunk_buf[..byte_len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes as u32),
                rows_per_image: Some(rows as u32),
            },
            wgpu::Extent3d {
                width,
                height: rows as u32,
                depth_or_array_layers: 1,
            },
        );
        row += rows;
    }
}
