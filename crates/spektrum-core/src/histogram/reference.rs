//! 实时直方图的 CPU 参考实现（规格 `docs/specs/histogram.md` v1）。

use crate::display_encode::ChannelOrder;

/// 直方图分箱数量（64 档，与桌面端一致）。
pub const HISTOGRAM_BINS: usize = 64;

/// 均匀网格单边最大采样数（128 × 128 = 16,384 点）。
pub const MAX_GRID_DIM: u32 = 128;

/// 触发暗部（0）或高光（255）溢出标记的像素占比门槛（0.1%）。
pub const CLIP_RATIO_THRESHOLD: f32 = 0.001;

/// GPU 原始输出缓冲的 `u32` 元素数（4 × 64 档 + shadow + highlight + samples + 1 填充）。
pub const RAW_BUFFER_WORDS: usize = 260;

/// GPU 原始输出缓冲字节数（1,040 字节）。
pub const HISTOGRAM_BUFFER_SIZE: u64 = (RAW_BUFFER_WORDS * std::mem::size_of::<u32>()) as u64;

/// GPU 或 CPU 统计得到的原始整数分箱计数。GPU 与 CPU 参考要求逐位相同。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistogramRaw {
    pub r: [u32; HISTOGRAM_BINS],
    pub g: [u32; HISTOGRAM_BINS],
    pub b: [u32; HISTOGRAM_BINS],
    pub luma: [u32; HISTOGRAM_BINS],
    pub shadow_hits: u32,
    pub highlight_hits: u32,
    pub samples: u32,
}

impl Default for HistogramRaw {
    fn default() -> Self {
        Self::empty()
    }
}

impl HistogramRaw {
    pub const fn empty() -> Self {
        Self {
            r: [0; HISTOGRAM_BINS],
            g: [0; HISTOGRAM_BINS],
            b: [0; HISTOGRAM_BINS],
            luma: [0; HISTOGRAM_BINS],
            shadow_hits: 0,
            highlight_hits: 0,
            samples: 0,
        }
    }

    /// 从 GPU 读回的 1,040 字节小端缓冲解析原始计数。
    pub fn from_bytes(bytes: &[u8]) -> Self {
        assert!(
            bytes.len() >= HISTOGRAM_BUFFER_SIZE as usize,
            "直方图缓冲字节数不足：{} < {}",
            bytes.len(),
            HISTOGRAM_BUFFER_SIZE
        );
        let word = |idx: usize| -> u32 {
            let off = idx * 4;
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let mut raw = Self::empty();
        for i in 0..HISTOGRAM_BINS {
            raw.r[i] = word(i);
            raw.g[i] = word(HISTOGRAM_BINS + i);
            raw.b[i] = word(2 * HISTOGRAM_BINS + i);
            raw.luma[i] = word(3 * HISTOGRAM_BINS + i);
        }
        raw.shadow_hits = word(256);
        raw.highlight_hits = word(257);
        raw.samples = word(258);
        raw
    }

    /// 规格 2.3：按中间箱峰值归一化，并判定暗部/高光溢出。
    pub fn normalize(&self) -> HistogramData {
        if self.samples == 0 {
            return HistogramData::empty();
        }
        let inner_max = (1..HISTOGRAM_BINS - 1)
            .map(|i| self.r[i].max(self.g[i]).max(self.b[i]).max(self.luma[i]))
            .max()
            .unwrap_or(0);
        let full_max = (0..HISTOGRAM_BINS)
            .map(|i| self.r[i].max(self.g[i]).max(self.b[i]).max(self.luma[i]))
            .max()
            .unwrap_or(1)
            .max(1);
        let peak = if inner_max > 0 {
            inner_max as f32
        } else {
            full_max as f32
        };

        let norm = |counts: &[u32; HISTOGRAM_BINS]| -> [f32; HISTOGRAM_BINS] {
            let mut out = [0.0f32; HISTOGRAM_BINS];
            for i in 0..HISTOGRAM_BINS {
                out[i] = (counts[i] as f32 / peak).clamp(0.0, 1.0);
            }
            out
        };

        let samples_f = self.samples as f32;
        HistogramData {
            r: norm(&self.r),
            g: norm(&self.g),
            b: norm(&self.b),
            luma: norm(&self.luma),
            shadow_clip: (self.shadow_hits as f32 / samples_f) >= CLIP_RATIO_THRESHOLD,
            highlight_clip: (self.highlight_hits as f32 / samples_f) >= CLIP_RATIO_THRESHOLD,
        }
    }
}

/// 归一化后的 64 档 RGB / 亮度直方图，供桌面与移动端 UI 绘制。
#[derive(Clone, Debug, PartialEq)]
pub struct HistogramData {
    pub r: [f32; HISTOGRAM_BINS],
    pub g: [f32; HISTOGRAM_BINS],
    pub b: [f32; HISTOGRAM_BINS],
    pub luma: [f32; HISTOGRAM_BINS],
    pub shadow_clip: bool,
    pub highlight_clip: bool,
}

impl Default for HistogramData {
    fn default() -> Self {
        Self::empty()
    }
}

impl HistogramData {
    pub const fn empty() -> Self {
        Self {
            r: [0.0; HISTOGRAM_BINS],
            g: [0.0; HISTOGRAM_BINS],
            b: [0.0; HISTOGRAM_BINS],
            luma: [0.0; HISTOGRAM_BINS],
            shadow_clip: false,
            highlight_clip: false,
        }
    }
}

/// 规格 2.1：返回给定图像尺寸下的采样网格尺寸 `(grid_w, grid_h)`。
pub const fn grid_size(width: u32, height: u32) -> (u32, u32) {
    let gw = if width < MAX_GRID_DIM {
        width
    } else {
        MAX_GRID_DIM
    };
    let gh = if height < MAX_GRID_DIM {
        height
    } else {
        MAX_GRID_DIM
    };
    (gw, gh)
}

/// 规格 2.1：网格索引 `g` 映射到的原图像素坐标。
pub const fn sample_coord(g: u32, dim: u32, grid: u32) -> u32 {
    (g * dim + (dim >> 1)) / grid
}

/// 规格 2.2：CPU 参考实现，按均匀网格统计 8 位 4 通道像素缓冲的原始直方图计数。
pub fn compute_raw(
    pixels: &[[u8; 4]],
    width: u32,
    height: u32,
    order: ChannelOrder,
) -> HistogramRaw {
    if width == 0 || height == 0 {
        return HistogramRaw::empty();
    }
    assert_eq!(
        pixels.len(),
        (width as usize).saturating_mul(height as usize),
        "像素数与图像尺寸不符"
    );
    let (grid_w, grid_h) = grid_size(width, height);
    let mut raw = HistogramRaw::empty();
    for gy in 0..grid_h {
        let py = sample_coord(gy, height, grid_h);
        let row_off = py as usize * width as usize;
        for gx in 0..grid_w {
            let px = sample_coord(gx, width, grid_w);
            let p = pixels[row_off + px as usize];
            let (r, g, b) = match order {
                ChannelOrder::Rgba => (p[0], p[1], p[2]),
                ChannelOrder::Bgra => (p[2], p[1], p[0]),
            };
            let luma =
                ((54u32 * u32::from(r) + 183u32 * u32::from(g) + 19u32 * u32::from(b)) >> 8) as u8;
            raw.r[(r >> 2) as usize] += 1;
            raw.g[(g >> 2) as usize] += 1;
            raw.b[(b >> 2) as usize] += 1;
            raw.luma[(luma >> 2) as usize] += 1;
            if r == 0 || g == 0 || b == 0 {
                raw.shadow_hits += 1;
            }
            if r == 255 || g == 255 || b == 255 {
                raw.highlight_hits += 1;
            }
            raw.samples += 1;
        }
    }
    raw
}
