//! 胶片边框模块（规格 `docs/specs/border.md` v1）。
//!
//! 位于 `PrintStage` 与 `DisplayEncoder` / `ExportEncoder` 之间的线性 Rec.2020 工作空间：
//! - 外扩画布保留 100% 原图构图不裁切；
//! - 统一支持 135 齿孔片边、120 中画幅片边（含双 V 缺口与定位圆点）、Super 16 单排电影齿孔、
//!   暗房手工锉边片夹黑边、暗房 Baryta 相纸留白（可选内黑边与三色纸基）与反转片幻灯片框；
//! - 原创解析几何 40 字形单通道 SDF 图集（60 KiB），零外部位图与第三方字体依赖；
//! - 照片像素指纹全自动确定性生成帧号、DX 码与手锉毛边。

pub mod glyphs;
pub mod gpu;
pub mod markings;
pub mod reference;

#[cfg(test)]
mod tests;

pub use crate::edit::{
    BORDER_WIDTH_MAX, BORDER_WIDTH_MIN, Border, BorderStyle, DEFAULT_BORDER_WIDTH, PaperBorderTone,
};
pub use gpu::BorderComposer;
pub use markings::{BorderRenderPlan, BorderVariant, StockMarkings, stock_markings};

use crate::display_encode::reference::lowbias32;
use crate::film::Frame;
use crate::pipeline::Size;

/// 加上外扩边框后的整幅几何布局（像素坐标系）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BorderLayout {
    /// 照片有效区尺寸（像素）。
    pub image_size: Size,
    /// 包含边框后的最终画布总尺寸（像素）。
    pub canvas_size: Size,
    /// 照片有效区左上角在最终画布中的像素偏移 `[left, top]`。
    pub image_offset: [u32; 2],
}

impl BorderLayout {
    /// 照片有效区在最终画布中的像素矩形 `[x, y, width, height]`（供 `GpuHistogram` 裁剪统计）。
    pub const fn image_rect(self) -> [u32; 4] {
        [
            self.image_offset[0],
            self.image_offset[1],
            self.image_size.width,
            self.image_size.height,
        ]
    }

    /// 给定最终画布上的局部矩形 `[tx, ty, tw, th]`，计算它与照片有效区的交集（在照片坐标系中）：
    /// 返回 `Some((photo_origin, photo_size))`，若该块完全落在边框区则返回 `None`。
    pub fn intersect_photo(
        self,
        tile_origin: [u32; 2],
        tile_size: Size,
    ) -> Option<([u32; 2], Size)> {
        let tx0 = tile_origin[0];
        let ty0 = tile_origin[1];
        let tx1 = tx0.saturating_add(tile_size.width);
        let ty1 = ty0.saturating_add(tile_size.height);

        let ix0 = self.image_offset[0];
        let iy0 = self.image_offset[1];
        let ix1 = ix0.saturating_add(self.image_size.width);
        let iy1 = iy0.saturating_add(self.image_size.height);

        let x0 = tx0.max(ix0);
        let y0 = ty0.max(iy0);
        let x1 = tx1.min(ix1);
        let y1 = ty1.min(iy1);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(([x0 - ix0, y0 - iy0], Size::new(x1 - x0, y1 - y0)))
    }
}

/// 根据有效照片尺寸 `image_size`、画幅 `frame` 与边框参数 `border` 计算外扩布局（规格第 3 节）。
pub fn compute_layout(image_size: Size, frame: Frame, border: &Border) -> BorderLayout {
    let w = f64::from(image_size.width.max(1));
    let h = f64::from(image_size.height.max(1));
    let short = w.min(h);
    let portrait = image_size.height > image_size.width;
    let width = border.width.clamp(BORDER_WIDTH_MIN, BORDER_WIDTH_MAX);
    let px = |v: f64| -> u32 { v.round().max(1.0) as u32 };

    let (left, right, top, bottom) = match BorderVariant::resolve(border.style, frame) {
        BorderVariant::None => (0, 0, 0, 0),
        BorderVariant::Strip135 => {
            if !portrait {
                let s = px(w * 0.042);
                let b = px(h * 0.228);
                (s, s, b, b)
            } else {
                let b = px(w * 0.228);
                let s = px(h * 0.042);
                (b, b, s, s)
            }
        }
        BorderVariant::Strip120 => {
            if !portrait {
                let s = px(w * 0.044);
                let b = px(h * 0.102);
                (s, s, b, b)
            } else {
                let b = px(w * 0.102);
                let s = px(h * 0.044);
                (b, b, s, s)
            }
        }
        BorderVariant::StripSuper16 => {
            if !portrait {
                let l = px(w * 0.175);
                let r = px(w * 0.042);
                let v = px(h * 0.042);
                (l, r, v, v)
            } else {
                let s = px(w * 0.042);
                let t = px(h * 0.175);
                let b = px(h * 0.042);
                (s, s, t, b)
            }
        }
        BorderVariant::Carrier => {
            let p = px(short * 0.048 * width);
            (p, p, p, p)
        }
        BorderVariant::Paper => {
            let inner = if border.inner_black {
                px(short * 0.017 * width.sqrt())
            } else {
                0
            };
            let side = px(short * 0.125 * width);
            let bottom = px(short * 0.165 * width);
            (side + inner, side + inner, side + inner, bottom + inner)
        }
        BorderVariant::Slide => {
            if !portrait {
                let x = px(w * 0.145 * width);
                let y = px(h * 0.245 * width);
                (x, x, y, y)
            } else {
                let x = px(w * 0.245 * width);
                let y = px(h * 0.145 * width);
                (x, x, y, y)
            }
        }
    };

    BorderLayout {
        image_size,
        canvas_size: Size::new(
            image_size.width.saturating_add(left).saturating_add(right),
            image_size.height.saturating_add(top).saturating_add(bottom),
        ),
        image_offset: [left, top],
    }
}

/// 给定照片有效区尺寸 `source`、目标画布显示约束 `canvas_display` 与边框参数，
/// 推导出照片有效区应渲染的尺寸，使得最终含边框画布贴合 `canvas_display`（用于整幅预览）。
pub fn fit_image_for_canvas(
    source: Size,
    canvas_display: Size,
    frame: Frame,
    border: &Border,
) -> Size {
    if border.style == BorderStyle::None {
        return canvas_display;
    }
    let full_layout = compute_layout(source, frame, border);
    let sx =
        f64::from(canvas_display.width.max(1)) / f64::from(full_layout.canvas_size.width.max(1));
    let sy =
        f64::from(canvas_display.height.max(1)) / f64::from(full_layout.canvas_size.height.max(1));
    let scale = sx.min(sy).min(1.0);
    Size::new(
        ((f64::from(source.width) * scale).round() as u32).clamp(1, source.width.max(1)),
        ((f64::from(source.height) * scale).round() as u32).clamp(1, source.height.max(1)),
    )
}

const FNV_OFFSET: u32 = 2_166_136_261;
const FNV_PRIME: u32 = 16_777_619;
const FINGERPRINT_SAMPLES: usize = 64;

fn fnv_mix(mut h: u32, v: u32) -> u32 {
    h ^= v;
    h.wrapping_mul(FNV_PRIME)
}

/// 仅有原图尺寸时的确定性兜底指纹（规格第 4 节）。
pub fn photo_fingerprint_size(source: Size) -> u32 {
    let mut h = FNV_OFFSET;
    h = fnv_mix(h, source.width);
    h = fnv_mix(h, source.height);
    lowbias32(h)
}

/// 从 8 位字节像素缓冲抽样 64 点计算跨平台确定性照片指纹（< 1 μs）。
pub fn photo_fingerprint_u8(source: Size, bytes: &[u8]) -> u32 {
    let mut h = fnv_mix(fnv_mix(FNV_OFFSET, source.width), source.height);
    if !bytes.is_empty() {
        let step = (bytes.len() / FINGERPRINT_SAMPLES).max(1);
        for i in 0..FINGERPRINT_SAMPLES {
            let idx = (i * step).min(bytes.len() - 1);
            h = fnv_mix(h, u32::from(bytes[idx]));
        }
    }
    lowbias32(h)
}

/// 从 16 位像素缓冲抽样 64 点计算跨平台确定性照片指纹（< 1 μs）。
pub fn photo_fingerprint_u16(source: Size, samples: &[u16]) -> u32 {
    let mut h = fnv_mix(fnv_mix(FNV_OFFSET, source.width), source.height);
    if !samples.is_empty() {
        let step = (samples.len() / FINGERPRINT_SAMPLES).max(1);
        for i in 0..FINGERPRINT_SAMPLES {
            let idx = (i * step).min(samples.len() - 1);
            h = fnv_mix(h, u32::from(samples[idx]));
        }
    }
    lowbias32(h)
}

/// 从 32 位浮点像素缓冲抽样 64 点计算跨平台确定性照片指纹（< 1 μs）。
pub fn photo_fingerprint_f32(source: Size, samples: &[f32]) -> u32 {
    let mut h = fnv_mix(fnv_mix(FNV_OFFSET, source.width), source.height);
    if !samples.is_empty() {
        let step = (samples.len() / FINGERPRINT_SAMPLES).max(1);
        for i in 0..FINGERPRINT_SAMPLES {
            let idx = (i * step).min(samples.len() - 1);
            let q = (samples[idx].clamp(0.0, 4.0) * 16384.0).round() as u32;
            h = fnv_mix(h, q);
        }
    }
    lowbias32(h)
}
