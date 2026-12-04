//! Spektrum Web 端按需懒加载 RAW 解码 WASM（D-20 / D-42）。
//!
//! 仅运行在独立的 RAW Worker 中：
//! - 打开普通 JPEG / PNG / TIFF 时浏览器**零下载**本模块（照片条里有 RAW / TIFF 时，缩略图 Worker 会按需加载它，
//!   见 [`filmstrip_thumbnail_bytes`]）；
//! - 首次打开 DNG / 6 品牌 RAW 时按需拉取，在内存中执行 `spektrum_raw` 的解码流水线（含高光恢复，
//!   D-42 补充三：高光恢复已挪进 `spektrum-raw`，这里不再另调）；
//! - 解码出的 `RGBA16` 像素交由 JS 以 `Transferable ArrayBuffer` 零拷贝移交常驻 `Render Worker`，
//!   随后 RAW Worker 直接 `terminate()` 将全部线性内存归还操作系统。
//!
//! 多核渐进增强（D-42 补充三，设计稿 `docs/web-plans/raw-band-parallel.md`）：同一个 WASM 有两种角色。
//! - **协调**：[`prepare_raw_bytes`] 解包、线性化，拜耳图按行带切开（[`spektrum_raw::PreparedBayer::band_input`]），
//!   不能分带的（LinearRaw、OpcodeList3 里有几何校正等非逐点操作的 DNG）照旧整图解完；
//! - **带**：[`BandJob`] 跑一带的去马赛克 → 裁切量化 → 两道汇合（直方图、二阶矩，只当不透明字节在 Worker 间转发）
//!   → 高光恢复 → 转向，交出输出空间里的一块矩形。
//!
//! 各带拼起来和单 Worker 整图解码逐位相同（`spektrum-raw` 的测试守着）。

use serde::Serialize;
use spektrum_core::input_transform::{CameraColor, HighlightPrelude, SourceColorSpace};
use spektrum_raw::{DevelopedBand, PhotoInfo, Prepared, PreparedBayer, RawExif, RawPhoto};

/// 解码后传递给 `Render Worker` 的 RAW 元数据（JSON 序列化）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDecodeMeta {
    pub width: u32,
    pub height: u32,
    pub camera_name: String,
    pub white_balance_assumed: bool,
    pub skipped_opcodes: usize,
    /// 分带路径里协调 Worker 给的是 0，各带交回改动的像素数后由调度方加起来填上（只用于日志与界面提示）。
    pub recovered_pixels: u64,
    pub recovery_white_ev: f64,
    pub camera: CameraColor,
    pub exif: RawExif,
}

impl RawDecodeMeta {
    fn new(info: &PhotoInfo, width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            camera_name: info.camera_name.clone(),
            white_balance_assumed: info.camera.white_balance_assumed(),
            skipped_opcodes: info.skipped.len(),
            recovered_pixels: 0,
            recovery_white_ev: 0.0,
            camera: info.camera.clone(),
            exif: info.exif.clone(),
        }
    }

    /// 序列化成 JSON（随像素移交给 `Render Worker`）。
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| format!("序列化 RAW 元数据失败：{e}"))
    }
}

/// 纯 Rust RAW 内存解码结果（原生与 wasm32 共用）。
pub struct DecodedRawPayload {
    pub width: u32,
    pub height: u32,
    /// R、G、B、A 交错的 16 位码值（小端字节序），每像素 8 字节，已完成高光恢复。
    pub pixels: Vec<u8>,
    pub meta: RawDecodeMeta,
}

impl DecodedRawPayload {
    /// 序列化元数据 JSON（供 `RAW Worker` 随像素缓冲移交给 `Render Worker`）。
    pub fn meta_json(&self) -> Result<String, String> {
        self.meta.to_json()
    }

    fn from_photo(raw: RawPhoto) -> Self {
        let info = PhotoInfo {
            camera: raw.camera,
            skipped: raw.skipped,
            camera_name: raw.camera_name,
            exif: raw.exif,
        };
        let mut meta = RawDecodeMeta::new(&info, raw.width, raw.height);
        if let Some(r) = &raw.highlights {
            meta.recovered_pixels = r.pixels;
            meta.recovery_white_ev = r.white.log2();
        }
        Self {
            width: raw.width,
            height: raw.height,
            pixels: raw.pixels,
            meta,
        }
    }
}

/// 先行校验相机色彩标签：异常标签尽早失败，避免白解几秒、白传数百 MB 像素到 Render Worker。
fn check_camera(camera: &CameraColor) -> Result<(), String> {
    SourceColorSpace::from_camera(camera)
        .map(|_| ())
        .map_err(|e| format!("相机色彩标签无效：{e}"))
}

/// 单 Worker 整图解码（`spektrum_raw::decode_bytes`，含高光恢复）+ 相机色彩校验。
pub fn decode_raw_bytes(
    bytes: &[u8],
    file_name: &str,
    max_dimension: u32,
) -> Result<DecodedRawPayload, String> {
    match prepare_raw_bytes(bytes, file_name, max_dimension)? {
        PreparedRaw::Bayer(bayer) => develop_prepared(bayer),
        PreparedRaw::Finished(payload) => Ok(payload),
    }
}

/// 协调 Worker 的第一步：做到去马赛克之前。
pub enum PreparedRaw {
    /// 可以分带的拜耳图。
    Bayer(PreparedBayer),
    /// 不能分带（LinearRaw、OpcodeList3 里有几何校正等非逐点操作的 DNG），已整图解完。
    Finished(DecodedRawPayload),
}

/// 解包、线性化，先查相机色彩标签。
pub fn prepare_raw_bytes(
    bytes: &[u8],
    file_name: &str,
    max_dimension: u32,
) -> Result<PreparedRaw, String> {
    let prepared =
        spektrum_raw::prepare_bytes(bytes, file_name, max_dimension).map_err(|e| format!("{e}"))?;
    Ok(match prepared {
        Prepared::Bayer(bayer) => {
            check_camera(&bayer.info().camera)?;
            PreparedRaw::Bayer(bayer)
        }
        Prepared::Finished(raw) => {
            check_camera(&raw.camera)?;
            PreparedRaw::Finished(DecodedRawPayload::from_photo(raw))
        }
    })
}

/// 拜耳图按整图路径解完（只有一个 Worker 时，或像素太少不值得分带时）。
pub fn develop_prepared(bayer: PreparedBayer) -> Result<DecodedRawPayload, String> {
    bayer
        .develop_all()
        .map(DecodedRawPayload::from_photo)
        .map_err(|e| format!("{e}"))
}

/// 分带路径里协调 Worker 交给 Render Worker 的元数据（恢复的像素数由各带交回后再填）。
pub fn band_meta(bayer: &PreparedBayer) -> RawDecodeMeta {
    let (width, height) = bayer.output_size();
    RawDecodeMeta::new(bayer.info(), width, height)
}

/// 一带的计算（带 Worker）：去马赛克 → 裁切量化 → 两道汇合 → 高光恢复 → 转向。
pub struct BandJob {
    band: Option<DevelopedBand>,
    prelude: Option<HighlightPrelude>,
}

/// 一带交出的结果：输出空间里的矩形。
pub struct BandOutput {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// 这一带改动的像素数。
    pub recovered_pixels: u64,
    /// 余量（档），没有恢复时是 `None`。
    pub recovery_white_ev: Option<f64>,
    pub pixels: Vec<u8>,
}

impl BandJob {
    /// 输入是协调 Worker 的 `band_input` 字节。
    pub fn new(input: &[u8]) -> Result<Self, String> {
        let band = spektrum_raw::develop_band(input).map_err(|e| format!("{e}"))?;
        Ok(Self {
            band: Some(band),
            prelude: None,
        })
    }

    fn band(&self) -> Result<&DevelopedBand, String> {
        self.band
            .as_ref()
            .ok_or_else(|| "这一带已经交出".to_string())
    }

    /// 核心行的直方图（第一道汇合的输入，不透明字节）。
    pub fn histogram(&self) -> Result<Vec<u8>, String> {
        Ok(self.band()?.histogram().to_bytes())
    }

    /// 第一道汇合：全部带的直方图 → 本带核心行的二阶矩（第二道汇合的输入）；`None` 是全图都不用恢复（每一带
    /// 算出来的都一样）。
    pub fn moments(&mut self, histograms: &[Vec<u8>]) -> Result<Option<Vec<u8>>, String> {
        let band = self.band()?;
        let prelude = band.prelude(histograms).map_err(|e| format!("{e}"))?;
        let moments = prelude.map(|p| band.moments(&p).to_bytes());
        self.prelude = prelude;
        Ok(moments)
    }

    /// 第二道汇合（`moments` 是全部带的二阶矩；全图不用恢复时给 `None`）→ 恢复本带 → 转向，交出矩形。
    pub fn finish(&mut self, moments: Option<&[Vec<u8>]>) -> Result<BandOutput, String> {
        let mut band = self
            .band
            .take()
            .ok_or_else(|| "这一带已经交出".to_string())?;
        let mut recovered_pixels = 0;
        let mut recovery_white_ev = None;
        if let (Some(prelude), Some(moments)) = (&self.prelude, moments)
            && let Some(plan) = band.plan(prelude, moments).map_err(|e| format!("{e}"))?
        {
            recovered_pixels = band.apply_highlights(&plan);
            recovery_white_ev = Some(plan.recovery(recovered_pixels).white.log2());
        }
        let block = band.into_oriented();
        Ok(BandOutput {
            x: block.x,
            y: block.y,
            width: block.width,
            height: block.height,
            recovered_pixels,
            recovery_white_ev,
            pixels: block.pixels,
        })
    }
}

/// 照片条缩略图（和桌面 `editor::filmstrip::load_filmstrip_thumbnail` 同一条规则）：先按文件结构取内嵌预览
/// （`spektrum-photo::embedded`，按文件的方向转正）；取不到的，RAW 从原始数据出小图
/// （[`spektrum_raw::thumbnail_bytes`]），TIFF 整张解码出小图（`spektrum_photo::thumbnail`）。长边不超过
/// `long_side`，返回 RGBA 8 位。都取不到时是 `None`（照片条退回格式图标）。JPEG / PNG / WebP 由浏览器自己解，
/// 不走这里。
pub fn filmstrip_thumbnail_bytes(
    bytes: &[u8],
    file_name: &str,
    long_side: u32,
) -> Option<image::RgbaImage> {
    let image = spektrum_photo::embedded::embedded_preview_from_bytes(bytes).or_else(|| {
        if !spektrum_raw::is_raw_bytes(bytes, file_name) {
            return spektrum_photo::thumbnail::decoded_thumbnail_bytes(bytes, long_side)
                .ok()
                .map(Into::into);
        }
        let thumb = spektrum_raw::thumbnail_bytes(bytes, file_name, long_side).ok()?;
        image::RgbImage::from_raw(thumb.width, thumb.height, thumb.rgb).map(Into::into)
    })?;
    Some(image.thumbnail(long_side, long_side).to_rgba8())
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::prelude::*;

    use super::{
        BandJob, DecodedRawPayload, PreparedRaw, band_meta, decode_raw_bytes, develop_prepared,
        prepare_raw_bytes,
    };

    fn js_err(e: String) -> JsValue {
        JsValue::from_str(&e)
    }

    /// 交给 `RAW Worker` 的解码结果包装。
    ///
    /// 调用 [`Self::take_pixels`] 生成独立 JS `Uint8Array`（其 `.buffer` 可直接作为
    /// `Transferable` 零拷贝移交给 `Render Worker`）并立即释放 Rust 侧像素向量。
    #[wasm_bindgen]
    pub struct RawDecodeResult {
        width: u32,
        height: u32,
        meta_json: String,
        pixels: Vec<u8>,
    }

    impl RawDecodeResult {
        fn from_payload(payload: DecodedRawPayload) -> Result<Self, JsValue> {
            let meta_json = payload.meta_json().map_err(js_err)?;
            Ok(Self {
                width: payload.width,
                height: payload.height,
                meta_json,
                pixels: payload.pixels,
            })
        }
    }

    #[wasm_bindgen]
    impl RawDecodeResult {
        #[wasm_bindgen(getter)]
        pub fn width(&self) -> u32 {
            self.width
        }

        #[wasm_bindgen(getter)]
        pub fn height(&self) -> u32 {
            self.height
        }

        #[wasm_bindgen(getter)]
        pub fn meta_json(&self) -> String {
            self.meta_json.clone()
        }

        /// 取出独立拥有 `ArrayBuffer` 的 `Uint8Array`（供 `postMessage(..., [buf])` 零拷贝移交），
        /// 并立刻释放 WASM 侧对应的像素内存。
        pub fn take_pixels(&mut self) -> js_sys::Uint8Array {
            let pixels = std::mem::take(&mut self.pixels);
            js_sys::Uint8Array::from(pixels.as_slice())
        }
    }

    /// 单 Worker 入口：输入 RAW 字节、`file_name`、`max_dimension`，整图解码（含高光恢复）。
    #[wasm_bindgen]
    pub fn decode_raw(
        bytes: &[u8],
        file_name: &str,
        max_dimension: u32,
    ) -> Result<RawDecodeResult, JsValue> {
        RawDecodeResult::from_payload(
            decode_raw_bytes(bytes, file_name, max_dimension).map_err(js_err)?,
        )
    }

    /// 照片条缩略图（见 [`super::filmstrip_thumbnail_bytes`]）。
    #[wasm_bindgen]
    pub struct FilmstripThumbnail {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    }

    #[wasm_bindgen]
    impl FilmstripThumbnail {
        #[wasm_bindgen(getter)]
        pub fn width(&self) -> u32 {
            self.width
        }

        #[wasm_bindgen(getter)]
        pub fn height(&self) -> u32 {
            self.height
        }

        /// 取出 RGBA 8 位像素（独立的 `ArrayBuffer`，可零拷贝 `postMessage`），并释放 WASM 侧的。
        pub fn take_pixels(&mut self) -> js_sys::Uint8Array {
            let pixels = std::mem::take(&mut self.pixels);
            js_sys::Uint8Array::from(pixels.as_slice())
        }
    }

    /// 照片条缩略图入口：取不到时返回 `undefined`。
    #[wasm_bindgen]
    pub fn filmstrip_thumbnail(
        bytes: &[u8],
        file_name: &str,
        long_side: u32,
    ) -> Option<FilmstripThumbnail> {
        let image = super::filmstrip_thumbnail_bytes(bytes, file_name, long_side)?;
        Some(FilmstripThumbnail {
            width: image.width(),
            height: image.height(),
            pixels: image.into_raw(),
        })
    }

    /// 协调 Worker：做到去马赛克之前的 RAW。
    #[wasm_bindgen]
    pub struct RawPrepared {
        inner: Option<PreparedRaw>,
    }

    /// 协调 Worker 入口：解包、线性化（不能分带的在这里整图解完）。
    #[wasm_bindgen]
    pub fn prepare_raw(
        bytes: &[u8],
        file_name: &str,
        max_dimension: u32,
    ) -> Result<RawPrepared, JsValue> {
        Ok(RawPrepared {
            inner: Some(prepare_raw_bytes(bytes, file_name, max_dimension).map_err(js_err)?),
        })
    }

    #[wasm_bindgen]
    impl RawPrepared {
        fn bayer(&self) -> Result<&spektrum_raw::PreparedBayer, JsValue> {
            match &self.inner {
                Some(PreparedRaw::Bayer(bayer)) => Ok(bayer),
                _ => Err(JsValue::from_str("这张 RAW 不能分带")),
            }
        }

        /// 能不能分带（拜耳阵列，OpcodeList3 没有或只有暗角校正）。
        #[wasm_bindgen(getter)]
        pub fn bandable(&self) -> bool {
            matches!(self.inner, Some(PreparedRaw::Bayer(_)))
        }

        /// 输出（裁切、转向后）的像素数。
        #[wasm_bindgen(getter)]
        pub fn pixel_count(&self) -> f64 {
            match &self.inner {
                Some(PreparedRaw::Bayer(bayer)) => {
                    let (w, h) = bayer.output_size();
                    f64::from(w) * f64::from(h)
                }
                Some(PreparedRaw::Finished(p)) => f64::from(p.width) * f64::from(p.height),
                None => 0.0,
            }
        }

        /// 分带路径的元数据 JSON（恢复的像素数待各带交回后填）。
        pub fn band_meta_json(&self) -> Result<String, JsValue> {
            band_meta(self.bayer()?).to_json().map_err(js_err)
        }

        /// 切成至多 `bands` 带，返回各带核心行 `[start0, end0, start1, end1, …]`。
        pub fn plan_bands(&self, bands: u32) -> Result<js_sys::Uint32Array, JsValue> {
            let flat: Vec<u32> = self
                .bayer()?
                .plan_bands(bands as usize)
                .into_iter()
                .flat_map(|r| [r.start as u32, r.end as u32])
                .collect();
            Ok(js_sys::Uint32Array::from(flat.as_slice()))
        }

        /// 一带的输入（不透明字节，独立的 `ArrayBuffer`，可 Transfer）。
        pub fn band_input(&self, start: u32, end: u32) -> Result<js_sys::Uint8Array, JsValue> {
            let bayer = self.bayer()?;
            if start >= end || end as usize > bayer.crop_rows() {
                return Err(JsValue::from_str("分带范围不对"));
            }
            let bytes = bayer.band_input(start as usize..end as usize);
            Ok(js_sys::Uint8Array::from(bytes.as_slice()))
        }

        /// 不分带：整图解完（拜耳图走整图路径，不能分带的已经解完）。
        pub fn develop(&mut self) -> Result<RawDecodeResult, JsValue> {
            let payload = match self.inner.take() {
                Some(PreparedRaw::Bayer(bayer)) => develop_prepared(bayer).map_err(js_err)?,
                Some(PreparedRaw::Finished(payload)) => payload,
                None => return Err(JsValue::from_str("已经解过")),
            };
            RawDecodeResult::from_payload(payload)
        }
    }

    /// 带 Worker：一带的计算。
    #[wasm_bindgen]
    pub struct RawBand {
        job: BandJob,
    }

    fn byte_parts(parts: &js_sys::Array) -> Vec<Vec<u8>> {
        parts
            .iter()
            .map(|v| js_sys::Uint8Array::new(&v).to_vec())
            .collect()
    }

    #[wasm_bindgen]
    impl RawBand {
        /// 去马赛克 → 裁切量化。`input` 是协调 Worker 的 `band_input`。
        #[wasm_bindgen(constructor)]
        pub fn new(input: &[u8]) -> Result<RawBand, JsValue> {
            Ok(Self {
                job: BandJob::new(input).map_err(js_err)?,
            })
        }

        /// 核心行的直方图（不透明字节）。
        pub fn histogram(&self) -> Result<js_sys::Uint8Array, JsValue> {
            let bytes = self.job.histogram().map_err(js_err)?;
            Ok(js_sys::Uint8Array::from(bytes.as_slice()))
        }

        /// 第一道汇合：`histograms` 是全部带的直方图（`Uint8Array` 数组）。返回本带的二阶矩；`undefined` 是全图
        /// 都不用恢复。
        pub fn moments(
            &mut self,
            histograms: &js_sys::Array,
        ) -> Result<Option<js_sys::Uint8Array>, JsValue> {
            let parts = byte_parts(histograms);
            Ok(self
                .job
                .moments(&parts)
                .map_err(js_err)?
                .map(|bytes| js_sys::Uint8Array::from(bytes.as_slice())))
        }

        /// 第二道汇合（`moments` 是全部带的二阶矩，全图不用恢复时给 `undefined`）→ 恢复 → 转向。
        pub fn finish(&mut self, moments: Option<js_sys::Array>) -> Result<RawBandResult, JsValue> {
            let parts = moments.as_ref().map(byte_parts);
            let out = self.job.finish(parts.as_deref()).map_err(js_err)?;
            Ok(RawBandResult {
                x: out.x,
                y: out.y,
                width: out.width,
                height: out.height,
                recovered_pixels: out.recovered_pixels as f64,
                recovery_white_ev: out.recovery_white_ev.unwrap_or(f64::NAN),
                pixels: out.pixels,
            })
        }
    }

    /// 一带交出的矩形（输出空间）。
    #[wasm_bindgen]
    pub struct RawBandResult {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        recovered_pixels: f64,
        recovery_white_ev: f64,
        pixels: Vec<u8>,
    }

    #[wasm_bindgen]
    impl RawBandResult {
        #[wasm_bindgen(getter)]
        pub fn x(&self) -> u32 {
            self.x
        }

        #[wasm_bindgen(getter)]
        pub fn y(&self) -> u32 {
            self.y
        }

        #[wasm_bindgen(getter)]
        pub fn width(&self) -> u32 {
            self.width
        }

        #[wasm_bindgen(getter)]
        pub fn height(&self) -> u32 {
            self.height
        }

        #[wasm_bindgen(getter)]
        pub fn recovered_pixels(&self) -> f64 {
            self.recovered_pixels
        }

        /// 余量（档）；这张图没有恢复时是 NaN。
        #[wasm_bindgen(getter)]
        pub fn recovery_white_ev(&self) -> f64 {
            self.recovery_white_ev
        }

        /// 取出独立 `ArrayBuffer` 的像素并释放 WASM 侧的。
        pub fn take_pixels(&mut self) -> js_sys::Uint8Array {
            let pixels = std::mem::take(&mut self.pixels);
            js_sys::Uint8Array::from(pixels.as_slice())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BandJob, PreparedRaw, band_meta, decode_raw_bytes, prepare_raw_bytes};

    /// 按 Web 端调度的顺序走一遍分带协议（协调 → 各带 → 两道汇合 → 拼图），返回像素和恢复的像素数。
    fn decode_in_bands(bytes: &[u8], name: &str, bands: usize) -> Option<(Vec<u8>, u64)> {
        let PreparedRaw::Bayer(bayer) = prepare_raw_bytes(bytes, name, 16_384).unwrap() else {
            return None;
        };
        let meta = band_meta(&bayer);
        let inputs: Vec<Vec<u8>> = bayer
            .plan_bands(bands)
            .into_iter()
            .map(|core| bayer.band_input(core))
            .collect();
        drop(bayer);
        let mut jobs: Vec<BandJob> = inputs.iter().map(|i| BandJob::new(i).unwrap()).collect();
        let histograms: Vec<Vec<u8>> = jobs.iter().map(|j| j.histogram().unwrap()).collect();
        let moments: Vec<Option<Vec<u8>>> = jobs
            .iter_mut()
            .map(|j| j.moments(&histograms).unwrap())
            .collect();
        let all: Option<Vec<Vec<u8>>> = moments.into_iter().collect();
        let mut pixels = vec![0u8; meta.width as usize * meta.height as usize * 8];
        let mut recovered = 0;
        for job in &mut jobs {
            let out = job.finish(all.as_deref()).unwrap();
            recovered += out.recovered_pixels;
            let row = out.width as usize * 8;
            for (j, line) in out.pixels.chunks_exact(row).enumerate() {
                let at = ((out.y as usize + j) * meta.width as usize + out.x as usize) * 8;
                pixels[at..at + row].copy_from_slice(line);
            }
        }
        Some((pixels, recovered))
    }

    /// 本地样张（不进仓库）：Web 端分带协议拼出来的和单 Worker 整图解码逐位相同。`SPEKTRUM_RAW_SAMPLES` 是一个
    /// 文本文件，每行一个 RAW 的路径。
    #[test]
    #[ignore]
    fn band_protocol_matches_single_worker_on_local_samples() {
        let list = std::env::var("SPEKTRUM_RAW_SAMPLES").expect("设 SPEKTRUM_RAW_SAMPLES");
        for line in std::fs::read_to_string(list).unwrap().lines() {
            let path = std::path::Path::new(line.trim());
            let name = path.file_name().unwrap().to_str().unwrap();
            let bytes = std::fs::read(path).unwrap();
            let Ok(whole) = decode_raw_bytes(&bytes, name, 16_384) else {
                eprintln!("跳过（打不开）：{line}");
                continue;
            };
            let Some((pixels, recovered)) = decode_in_bands(&bytes, name, 6) else {
                eprintln!("跳过（整图路径）：{line}");
                continue;
            };
            eprintln!("{}×{}，恢复 {recovered}：{line}", whole.width, whole.height);
            assert_eq!(recovered, whole.meta.recovered_pixels, "{line}");
            assert!(pixels == whole.pixels, "{line}");
        }
    }

    #[test]
    fn rejects_unsupported_raf_extension() {
        let err = decode_raw_bytes(&[0u8; 64], "DSCF0001.RAF", 16_384)
            .err()
            .expect("RAF 应返回明确错误");
        assert!(err.contains("RAF"), "{err}");
    }
}
