//! Spektrum Web 端按需懒加载 RAW 解码 WASM（D-20 / D-42）。
//!
//! 仅运行在独立的 `RAW Worker` 中：
//! - 打开普通 JPEG / PNG / TIFF 时浏览器**零下载**本模块；
//! - 首次打开 DNG / 6 品牌 RAW 时按需拉取，在内存中执行 `spektrum_raw::decode_bytes` +
//!   `spektrum_core::input_transform::recover_highlights`；
//! - 解码出的 `RGBA16` 像素交由 JS 以 `Transferable ArrayBuffer` 零拷贝移交常驻 `Render Worker`，
//!   随后 `RAW Worker` 在空闲超时或切新图时直接 `terminate()` 将全部线性内存归还操作系统。

use serde::Serialize;
use spektrum_core::input_transform::{CameraColor, SourceColorSpace, recover_highlights};
use spektrum_raw::RawExif;

/// 解码后传递给 `Render Worker` 的 RAW 元数据（JSON 序列化）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDecodeMeta {
    pub width: u32,
    pub height: u32,
    pub camera_name: String,
    pub white_balance_assumed: bool,
    pub skipped_opcodes: usize,
    pub recovered_pixels: u64,
    pub recovery_white_ev: f64,
    pub camera: CameraColor,
    pub exif: RawExif,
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
        serde_json::to_string(&self.meta).map_err(|e| format!("序列化 RAW 元数据失败：{e}"))
    }
}

/// 在内存中执行完整 RAW 解码（`spektrum_raw::decode_bytes`）+ 相机色彩校验 + 高光恢复（`recover_highlights`）。
pub fn decode_raw_bytes(
    bytes: &[u8],
    file_name: &str,
    max_dimension: u32,
) -> Result<DecodedRawPayload, String> {
    let mut raw =
        spektrum_raw::decode_bytes(bytes, file_name, max_dimension).map_err(|e| format!("{e}"))?;

    // 先行校验相机色彩标签，异常标签尽早失败，避免白传数百 MB 像素到 Render Worker。
    let _ =
        SourceColorSpace::from_camera(&raw.camera).map_err(|e| format!("相机色彩标签无效：{e}"))?;

    let recovery = recover_highlights(&mut raw.pixels, raw.width as usize, &raw.camera)
        .map_err(|e| format!("高光恢复失败：{e}"))?;

    let (recovered_pixels, recovery_white_ev) = match recovery {
        Some(r) => (r.pixels, r.white.log2()),
        None => (0, 0.0),
    };

    let meta = RawDecodeMeta {
        width: raw.width,
        height: raw.height,
        camera_name: raw.camera_name,
        white_balance_assumed: raw.camera.white_balance_assumed(),
        skipped_opcodes: raw.skipped.len(),
        recovered_pixels,
        recovery_white_ev,
        camera: raw.camera,
        exif: raw.exif,
    };

    Ok(DecodedRawPayload {
        width: raw.width,
        height: raw.height,
        pixels: raw.pixels,
        meta,
    })
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::prelude::*;

    use super::decode_raw_bytes;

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

    /// Web RAW Worker 入口：输入 RAW 字节、`file_name`、`max_dimension`，执行解码 + 高光恢复。
    #[wasm_bindgen]
    pub fn decode_raw(
        bytes: &[u8],
        file_name: &str,
        max_dimension: u32,
    ) -> Result<RawDecodeResult, JsValue> {
        let payload =
            decode_raw_bytes(bytes, file_name, max_dimension).map_err(|e| JsValue::from_str(&e))?;
        let meta_json = payload.meta_json().map_err(|e| JsValue::from_str(&e))?;
        Ok(RawDecodeResult {
            width: payload.width,
            height: payload.height,
            meta_json,
            pixels: payload.pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::decode_raw_bytes;

    #[test]
    fn rejects_unsupported_raf_extension() {
        let err = decode_raw_bytes(&[0u8; 64], "DSCF0001.RAF", 16_384)
            .err()
            .expect("RAF 应返回明确错误");
        assert!(err.contains("RAF"), "{err}");
    }
}
