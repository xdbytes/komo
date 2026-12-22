//! 去马赛克之后的一串：裁切量化 → 高光恢复 → 转向（D-42 补充三），以及把整条“去马赛克 → … → 转向”按行带
//! 分给多个 Worker 的接口（设计稿 `docs/web-plans/raw-band-parallel.md` 第 4.1 节，规格
//! `docs/specs/demosaic.md` 第 5 节、`docs/specs/input-transform.md` 第 4.6.7 节）。
//!
//! 整图路径（[`PreparedBayer::develop_all`]，桌面和单 Worker 用）和分带路径（[`PreparedBayer::band_input`] →
//! [`develop_band`] → 两道汇合 → [`DevelopedBand::into_oriented`]）是同一串函数，结果逐位相同：
//!
//! - 去马赛克一个输出像素最远看 15 行（`DEMOSAIC_HALO` = 16 行余量），子图碰到真实图边时镜像和整图一样，
//!   CFA 相位靠把子图起始行加到 `trim[1]` 上对齐；
//! - 高光恢复的统计量是整数和，可以分段算完再合并；逐像素那一步只看上下各 2 行改动前的邻行；
//! - 高光恢复与 8 种方向可交换，所以在传感器方向上恢复、各带各自转向。

use std::ops::Range;

use komo_core::input_transform::{
    CameraColor, HIGHLIGHT_REACH, HighlightHistogram, HighlightMoments, HighlightPlan,
    HighlightPrelude, HighlightRecovery, recover_highlights_with_white,
};
use komo_core::raw_denoise::RawNoise;
use rayon::prelude::*;

use crate::demosaic::{self, CfaPattern, DEMOSAIC_HALO, xtrans};
use crate::exif::RawExif;
use crate::opcode::{Skipped, Stage, Vignette};
use crate::output::quantize;
use crate::planes::Planes;
use crate::{Orientation, RawError, RawPhoto};

/// 每像素的字节数：R、G、B、A 各 16 位。
const PIXEL_BYTES: usize = 8;
/// 分带时每带至少这么多行（裁切后的行）：余量的开销不超过约 9%（设计稿第 5.2 节）。
pub const MIN_BAND_ROWS: usize = 384;
/// 切点对齐到这么多行（结果和切点无关，对齐只是方便排查）。
const BAND_ALIGN: usize = 64;

/// 默认裁切在去马赛克后的图里的位置：已扣掉 TrimBounds 裁过的边，限制在图里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Crop {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

impl Crop {
    /// `crop` 是默认裁切 [左, 上, 宽, 高]（相对有效区），`trim` 是 TrimBounds 已经裁掉的左、上边。
    pub(crate) fn resolve(image: &Planes, crop: [usize; 4], trim: [usize; 2]) -> Self {
        let left = crop[0].saturating_sub(trim[0]).min(image.width - 1);
        let top = crop[1].saturating_sub(trim[1]).min(image.height - 1);
        Self {
            left,
            top,
            width: crop[2].min(image.width - left),
            height: crop[3].min(image.height - top),
        }
    }
}

/// 照片本身的信息（不随分带变）。
#[derive(Clone, Debug)]
pub struct PhotoInfo {
    /// DNG / RAW 的相机色彩标签，原样。
    pub camera: CameraColor,
    /// 跳过没执行的可选操作（仅 DNG）。
    pub skipped: Vec<Skipped>,
    /// 相机的厂商和型号，日志用。
    pub camera_name: String,
    /// 从原文件提取的 EXIF 元数据。
    pub exif: RawExif,
    /// 从 CFA 上量出的噪声参数，去马赛克之前就定下来，分不分带都一样；LinearRaw 没有（见 [`RawPhoto`]）。
    pub noise: Option<RawNoise>,
}

/// 高光恢复要的相机白；色彩标签算不出来时没有（照片交给引擎时会按同样的原因打不开）。
pub(crate) fn camera_white(camera: &CameraColor) -> Option<[f64; 3]> {
    komo_core::input_transform::camera::solve(camera)
        .ok()
        .map(|solution| solution.camera_white)
}

/// 去马赛克用的相机白：只决定在什么域里算。算不出来时不做白平衡。
pub(crate) fn demosaic_white(camera_white: Option<[f64; 3]>) -> [f32; 3] {
    camera_white.map_or([1.0; 3], |w| w.map(|v| v as f32))
}

// ---------------------------------------------------------------------------
// 裁切量化、转向
// ---------------------------------------------------------------------------

/// 线性参考值 → 16 位码值（传感器方向）：`image` 的第 `rows` 行（图的坐标）、第 [`left`, `left + width`) 列，
/// R、G、B、A 交错，A 是 65535。
pub(crate) fn crop_quantize(
    image: &Planes,
    left: usize,
    width: usize,
    rows: Range<usize>,
) -> Vec<u8> {
    debug_assert_eq!(image.planes, 3);
    let mut bytes = vec![0u8; width * rows.len() * PIXEL_BYTES];
    bytes
        .par_chunks_mut(width * PIXEL_BYTES)
        .enumerate()
        .for_each(|(j, row)| {
            let start = image.index(left, rows.start + j, 0);
            let source = &image.data[start..start + width * 3];
            for (pixel, values) in row
                .as_chunks_mut::<PIXEL_BYTES>()
                .0
                .iter_mut()
                .zip(source.as_chunks::<3>().0)
            {
                for k in 0..3 {
                    pixel[2 * k..2 * k + 2].copy_from_slice(&quantize(values[k]).to_ne_bytes());
                }
                pixel[6..8].copy_from_slice(&u16::MAX.to_ne_bytes());
            }
        });
    bytes
}

/// 转向后的一块：输出空间（转过方向）里的矩形，R、G、B、A 交错的 16 位码值（本机字节序），行优先。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrientedBlock {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl OrientedBlock {
    /// 写进整张输出图（宽 `out_width`）。
    pub fn blit_into(&self, out: &mut [u8], out_width: usize) {
        let row_bytes = self.width as usize * PIXEL_BYTES;
        for (j, row) in self.pixels.chunks_exact(row_bytes).enumerate() {
            let start = ((self.y as usize + j) * out_width + self.x as usize) * PIXEL_BYTES;
            out[start..start + row_bytes].copy_from_slice(row);
        }
    }
}

/// 转向：裁切后的图（传感器方向，宽 `width`、高 `height`）里第 `rows` 行的像素 `block` → 输出空间里的矩形。
/// 不转 90° 时是行带，转 90° 时是列带；`rows` 是整图时就是整张输出。
pub(crate) fn orient(
    block: Vec<u8>,
    width: usize,
    height: usize,
    rows: Range<usize>,
    orientation: Orientation,
) -> OrientedBlock {
    debug_assert_eq!(block.len(), width * rows.len() * PIXEL_BYTES);
    let n = rows.len();
    let (x, y, w, h) = match orientation.0 {
        1 | 2 => (0, rows.start, width, n),
        3 | 4 => (0, height - rows.end, width, n),
        5 | 8 => (rows.start, 0, n, width),
        _ => (height - rows.end, 0, n, width),
    };
    let rect = |pixels| OrientedBlock {
        x: x as u32,
        y: y as u32,
        width: w as u32,
        height: h as u32,
        pixels,
    };
    if orientation.0 == 1 {
        return rect(block);
    }
    let mut out = vec![0u8; block.len()];
    out.par_chunks_mut(w * PIXEL_BYTES)
        .enumerate()
        .for_each(|(j, row)| {
            for (i, pixel) in row.as_chunks_mut::<PIXEL_BYTES>().0.iter_mut().enumerate() {
                let (sx, sy) = orientation.source(x + i, y + j, width, height);
                let from = ((sy - rows.start) * width + sx) * PIXEL_BYTES;
                pixel.copy_from_slice(&block[from..from + PIXEL_BYTES]);
            }
        });
    rect(out)
}

/// 整图的“裁切量化 → 高光恢复 → 转向”。`image` 用完先释放，峰值内存和以前一样。`recover` 只在生成引擎
/// 测试数据时关掉（`fixtures`：那里要的是恢复之前的码值）。
pub(crate) fn develop_image(
    image: Planes,
    crop: Crop,
    orientation: Orientation,
    info: PhotoInfo,
    recover: bool,
) -> RawPhoto {
    let mut block = crop_quantize(
        &image,
        crop.left,
        crop.width,
        crop.top..crop.top + crop.height,
    );
    drop(image);
    let highlights = camera_white(&info.camera)
        .filter(|_| recover)
        .and_then(|white| recover_highlights_with_white(&mut block, crop.width, white));
    let out = orient(block, crop.width, crop.height, 0..crop.height, orientation);
    photo(out, info, highlights)
}

fn photo(out: OrientedBlock, info: PhotoInfo, highlights: Option<HighlightRecovery>) -> RawPhoto {
    for note in &info.skipped {
        log::info!("DNG：{note}");
    }
    RawPhoto {
        width: out.width,
        height: out.height,
        pixels: out.pixels,
        camera: info.camera,
        skipped: info.skipped,
        camera_name: info.camera_name,
        exif: info.exif,
        highlights,
        noise: info.noise,
    }
}

// ---------------------------------------------------------------------------
// 准备好的拜耳图
// ---------------------------------------------------------------------------

/// 去马赛克之前的全部步骤做完的结果（解包或 DNG 解压、OpcodeList1/2、线性化）。
pub enum Prepared {
    /// 单平面 CFA 阵列（2×2 拜耳或 6×6 富士 X-Trans），OpcodeList3 没有或只有逐点暗角校正：可以分带。
    Bayer(PreparedBayer),
    /// LinearRaw、OpcodeList3 里有几何校正等非逐点操作的 DNG：已按整图路径解完。
    Finished(RawPhoto),
}

impl Prepared {
    /// 按整图路径解完。
    pub fn develop(self) -> Result<RawPhoto, RawError> {
        self.develop_with(true)
    }

    pub(crate) fn develop_with(self, recover: bool) -> Result<RawPhoto, RawError> {
        match self {
            Self::Bayer(bayer) => bayer.develop_with(recover),
            Self::Finished(photo) => Ok(photo),
        }
    }
}

/// 线性化之后、去马赛克之前的单平面 CFA 图（2×2 拜耳或 6×6 富士 X-Trans）及其全部参数。
pub struct PreparedBayer {
    /// 单平面的线性 CFA（OpcodeList2 之后）。
    pub(crate) cfa: Planes,
    /// 相对有效区原点的 CFA 图案（2×2 拜耳或 6×6 X-Trans）。
    pub(crate) pattern: CfaPattern,
    /// OpcodeList2 的 TrimBounds 裁掉的左、上边。
    pub(crate) trim: [usize; 2],
    pub(crate) crop: Crop,
    pub(crate) orientation: Orientation,
    pub(crate) info: PhotoInfo,
    /// 去马赛克之后、裁切之前要做的 OpcodeList3（只有逐点的暗角校正，按顺序；多数文件是空的）。
    pub(crate) stage3: Vec<Vignette>,
}

impl PreparedBayer {
    pub(crate) fn new(
        cfa: Planes,
        pattern: CfaPattern,
        trim: [usize; 2],
        crop: [usize; 4],
        orientation: Orientation,
        info: PhotoInfo,
    ) -> Self {
        let crop = Crop::resolve(&cfa, crop, trim);
        Self {
            cfa,
            pattern,
            trim,
            crop,
            orientation,
            info,
            stage3: Vec::new(),
        }
    }

    /// 去马赛克之后要做的暗角校正（OpcodeList3，见 [`crate::opcode::row_local_stage3`]）。
    pub(crate) fn with_stage3(mut self, stage3: Vec<Vignette>) -> Self {
        self.stage3 = stage3;
        self
    }

    /// 照片的信息（相机色彩、EXIF 等）。
    pub fn info(&self) -> &PhotoInfo {
        &self.info
    }

    /// 输出（裁切、转向后）的宽高。
    pub fn output_size(&self) -> (u32, u32) {
        let (w, h) = (self.crop.width as u32, self.crop.height as u32);
        if self.orientation.transposes() {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// 裁切后的行数（传感器方向），分带按它切。
    pub fn crop_rows(&self) -> usize {
        self.crop.height
    }

    /// 整图路径：去马赛克 → 裁切量化 → 高光恢复 → 转向。`decode_file` / `decode_bytes` 由它实现。
    pub fn develop_all(self) -> Result<RawPhoto, RawError> {
        self.develop_with(true)
    }

    fn develop_with(self, recover: bool) -> Result<RawPhoto, RawError> {
        let white = demosaic_white(camera_white(&self.info.camera));
        let mut image = demosaic::demosaic(self.cfa, self.pattern, self.trim, white)?;
        let (width, height) = (image.width, image.height);
        for vignette in &self.stage3 {
            vignette.apply_rows(&mut image, 0, width, height, Stage::Three);
        }
        Ok(develop_image(
            image,
            self.crop,
            self.orientation,
            self.info,
            recover,
        ))
    }

    /// 把裁切后的行分成至多 `bands` 段核心行（每段至少 [`MIN_BAND_ROWS`] 行，切点对齐 64 行），返回各段的
    /// 范围（裁切后的行号）。
    pub fn plan_bands(&self, bands: usize) -> Vec<Range<usize>> {
        let height = self.crop.height;
        let bands = bands.clamp(1, (height / MIN_BAND_ROWS).max(1));
        let mut edges = vec![0];
        for i in 1..bands {
            let cut = (i * height / bands).div_ceil(BAND_ALIGN) * BAND_ALIGN;
            if cut > *edges.last().expect("至少一个") && cut < height {
                edges.push(cut);
            }
        }
        edges.push(height);
        edges.windows(2).map(|e| e[0]..e[1]).collect()
    }

    /// 一段核心行要的高光邻行（裁切后的行号）和去马赛克输入行（图的行号）。
    fn band_rows(&self, core: &Range<usize>) -> (Range<usize>, Range<usize>) {
        let halo = core.start.saturating_sub(HIGHLIGHT_REACH)
            ..(core.end + HIGHLIGHT_REACH).min(self.crop.height);
        let input = (self.crop.top + halo.start).saturating_sub(DEMOSAIC_HALO)
            ..(self.crop.top + halo.end + DEMOSAIC_HALO).min(self.cfa.height);
        (halo, input)
    }

    /// 拷出一段（核心行 `core`，裁切后的行号）的输入：去马赛克参数 + 要用的 f32 行，固定小端布局的一块字节，
    /// 可以跨 Worker 转交（前端只当不透明字节）。
    pub fn band_input(&self, core: Range<usize>) -> Vec<u8> {
        assert!(core.start < core.end && core.end <= self.crop.height);
        let (_, input) = self.band_rows(&core);
        let width = self.cfa.width;
        let white = camera_white(&self.info.camera);
        let header = BandHeader {
            image_width: width,
            image_height: self.cfa.height,
            input_top: input.start,
            input_rows: input.len(),
            pattern: self.pattern,
            trim: self.trim,
            crop: self.crop,
            core,
            orientation: self.orientation,
            camera_white: white,
            stage3: self.stage3.clone(),
        };
        let samples = &self.cfa.data[input.start * width..input.end * width];
        let mut bytes = Vec::with_capacity(header.bytes() + samples.len() * 4);
        header.write(&mut bytes);
        for value in samples {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// 分带路径在一个进程里的组合（和 Web 端的调度一步一步对应，测试拿它和 [`develop_all`](Self::develop_all)
    /// 逐位比）：`cores` 是各带的核心行（裁切后的行号，首尾相接、盖满整图，通常来自
    /// [`plan_bands`](Self::plan_bands)），每带的输入和两道汇合都经字节往返。
    pub fn develop_in_bands(&self, cores: &[Range<usize>]) -> Result<RawPhoto, RawError> {
        assert!(
            cores.first().is_some_and(|c| c.start == 0)
                && cores.last().is_some_and(|c| c.end == self.crop.height)
                && cores.windows(2).all(|c| c[0].end == c[1].start),
            "各带要首尾相接、盖满整图"
        );
        let mut developed = cores
            .iter()
            .map(|core| develop_band(&self.band_input(core.clone())))
            .collect::<Result<Vec<_>, _>>()?;
        let histograms: Vec<Vec<u8>> = developed
            .iter()
            .map(|band| band.histogram().to_bytes())
            .collect();
        let mut highlights = None;
        if let Some(prelude) = developed[0].prelude(&histograms)? {
            let moments: Vec<Vec<u8>> = developed
                .iter()
                .map(|band| band.moments(&prelude).to_bytes())
                .collect();
            if let Some(plan) = developed[0].plan(&prelude, &moments)? {
                let changed: u64 = developed
                    .iter_mut()
                    .map(|band| band.apply_highlights(&plan))
                    .sum();
                highlights = Some(plan.recovery(changed));
            }
        }
        let (out_width, out_height) = self.output_size();
        let mut pixels = vec![0u8; out_width as usize * out_height as usize * PIXEL_BYTES];
        for band in developed {
            band.into_oriented()
                .blit_into(&mut pixels, out_width as usize);
        }
        let out = OrientedBlock {
            x: 0,
            y: 0,
            width: out_width,
            height: out_height,
            pixels,
        };
        Ok(photo(out, self.info.clone(), highlights))
    }
}

// ---------------------------------------------------------------------------
// 一带
// ---------------------------------------------------------------------------

/// 一带的输入头：固定 21 个小端 `u64`（f64 按位），后面每个暗角校正 7 个（参数的位）。
struct BandHeader {
    image_width: usize,
    /// 整图（去马赛克的输入）的高：暗角校正按整图的尺寸算中心和半径。
    image_height: usize,
    input_top: usize,
    input_rows: usize,
    pattern: CfaPattern,
    trim: [usize; 2],
    crop: Crop,
    core: Range<usize>,
    orientation: Orientation,
    camera_white: Option<[f64; 3]>,
    /// OpcodeList3 的暗角校正，按顺序。
    stage3: Vec<Vignette>,
}

impl BandHeader {
    /// “KOMOBND” + 版本 3（版本 3 在第 4 槽编码 CFA 类型：0 = 2×2 拜耳，1 = 6×6 富士 X-Trans 移位）。
    const MAGIC: u64 = u64::from_le_bytes(*b"KOMOBND\x03");
    const FIELDS: usize = 21;
    const FIXED_BYTES: usize = Self::FIELDS * 8;
    /// 暗角校正最多几个（防坏输入；真文件一般 1 个）。
    const MAX_STAGE3: usize = 64;

    fn bytes(&self) -> usize {
        Self::FIXED_BYTES + self.stage3.len() * 7 * 8
    }

    fn write(&self, out: &mut Vec<u8>) {
        let pattern_word = match self.pattern {
            CfaPattern::Bayer(p) => {
                u64::from_le_bytes([0, p[0][0], p[0][1], p[1][0], p[1][1], 0, 0, 0])
            }
            CfaPattern::XTrans(grid) => {
                let shift = xtrans::find_shift(&grid).expect("合法 X-Trans 必有唯一移位");
                u64::from_le_bytes([1, shift[0], shift[1], 0, 0, 0, 0, 0])
            }
        };
        let white = self.camera_white.unwrap_or([0.0; 3]);
        let fields: [u64; Self::FIELDS] = [
            Self::MAGIC,
            self.image_width as u64,
            self.input_top as u64,
            self.input_rows as u64,
            pattern_word,
            self.trim[0] as u64,
            self.trim[1] as u64,
            self.crop.left as u64,
            self.crop.top as u64,
            self.crop.width as u64,
            self.crop.height as u64,
            self.core.start as u64,
            self.core.end as u64,
            u64::from(self.orientation.0),
            u64::from(self.camera_white.is_some()),
            white[0].to_bits(),
            white[1].to_bits(),
            white[2].to_bits(),
            self.image_height as u64,
            self.stage3.len() as u64,
            0,
        ];
        let stage3 = self.stage3.iter().flat_map(|v| v.to_bits());
        for field in fields.into_iter().chain(stage3) {
            out.extend_from_slice(&field.to_le_bytes());
        }
    }

    fn read(bytes: &[u8]) -> Result<Self, RawError> {
        let bad = |what: &str| RawError::Malformed(format!("分带输入不对：{what}"));
        let words = |range: Range<usize>| -> Option<Vec<u64>> {
            Some(
                bytes
                    .get(range.start * 8..range.end * 8)?
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| u64::from_le_bytes(*b))
                    .collect(),
            )
        };
        let f = words(0..Self::FIELDS).ok_or_else(|| bad("太短"))?;
        if f[0] != Self::MAGIC {
            return Err(bad("标记或版本不对"));
        }
        let n = |i: usize| usize::try_from(f[i]).map_err(|_| bad("数值溢出"));
        let count = n(19)?;
        if count > Self::MAX_STAGE3 {
            return Err(bad("暗角校正太多"));
        }
        let stage3 = words(Self::FIELDS..Self::FIELDS + count * 7)
            .ok_or_else(|| bad("太短"))?
            .as_chunks::<7>()
            .0
            .iter()
            .map(|bits| Vignette::from_bits(*bits))
            .collect::<Result<Vec<_>, _>>()?;
        let p = f[4].to_le_bytes();
        let pattern = match p[0] {
            0 => {
                let grid = [[p[1], p[2]], [p[3], p[4]]];
                if !grid.iter().flatten().all(|&c| c < 3) {
                    return Err(bad("拜耳图案不对"));
                }
                CfaPattern::Bayer(grid)
            }
            1 => {
                if p[1] >= 6 || p[2] >= 6 {
                    return Err(bad("X-Trans 移位不对"));
                }
                CfaPattern::XTrans(xtrans::from_shift([p[1], p[2]]))
            }
            _ => return Err(bad("CFA 类型不对")),
        };
        let header = Self {
            image_width: n(1)?,
            image_height: n(18)?,
            input_top: n(2)?,
            input_rows: n(3)?,
            pattern,
            trim: [n(5)?, n(6)?],
            crop: Crop {
                left: n(7)?,
                top: n(8)?,
                width: n(9)?,
                height: n(10)?,
            },
            core: n(11)?..n(12)?,
            orientation: Orientation::from_code(f[13]),
            camera_white: (f[14] != 0).then(|| [15, 16, 17].map(|i| f64::from_bits(f[i]))),
            stage3,
        };
        let h = &header;
        let halo_start = h.core.start.saturating_sub(HIGHLIGHT_REACH);
        let halo_end = (h.core.end + HIGHLIGHT_REACH).min(h.crop.height);
        let fits = h.core.start < h.core.end
            && h.core.end <= h.crop.height
            && h.crop.left + h.crop.width <= h.image_width
            && h.input_top <= h.crop.top + halo_start
            && h.crop.top + halo_end <= h.input_top + h.input_rows
            && h.input_top + h.input_rows <= h.image_height;
        if !fits {
            return Err(bad("范围不一致"));
        }
        let samples = h
            .image_width
            .checked_mul(h.input_rows)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| bad("数值溢出"))?;
        if bytes.len() != header.bytes() + samples {
            return Err(bad("数据长度不对"));
        }
        Ok(header)
    }
}

/// 一带去马赛克、裁切量化之后的结果（传感器方向，核心行加上下各至多 2 行高光邻行），留到恢复和转向。
pub struct DevelopedBand {
    /// 裁切后第 `halo` 行的像素（RGBA 16 位）。
    block: Vec<u8>,
    crop: Crop,
    core: Range<usize>,
    halo: Range<usize>,
    orientation: Orientation,
    camera_white: Option<[f64; 3]>,
}

/// 一带：去马赛克（子图，CFA 相位靠 `trim` 平移）→ 裁切量化。输入是 [`PreparedBayer::band_input`] 的字节。
pub fn develop_band(input: &[u8]) -> Result<DevelopedBand, RawError> {
    let header = BandHeader::read(input)?;
    let data: Vec<f32> = input[header.bytes()..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let sub = Planes {
        width: header.image_width,
        height: header.input_rows,
        planes: 1,
        data,
    };
    let trim = [header.trim[0], header.trim[1] + header.input_top];
    let mut image = demosaic::demosaic(
        sub,
        header.pattern,
        trim,
        demosaic_white(header.camera_white),
    )?;
    // OpcodeList3 的暗角校正：子图是整图从 `input_top` 起的行，按整图的尺寸算，和整图路径逐位相同。
    for vignette in &header.stage3 {
        vignette.apply_rows(
            &mut image,
            header.input_top,
            header.image_width,
            header.image_height,
            Stage::Three,
        );
    }
    let crop = header.crop;
    let core = header.core;
    let halo =
        core.start.saturating_sub(HIGHLIGHT_REACH)..(core.end + HIGHLIGHT_REACH).min(crop.height);
    let rows = crop.top + halo.start - header.input_top..crop.top + halo.end - header.input_top;
    let block = crop_quantize(&image, crop.left, crop.width, rows);
    Ok(DevelopedBand {
        block,
        crop,
        core,
        halo,
        orientation: header.orientation,
        camera_white: header.camera_white,
    })
}

impl DevelopedBand {
    fn stride(&self) -> usize {
        self.crop.width * PIXEL_BYTES
    }

    /// 核心行在 `block` 里的字节范围。
    fn core_bytes(&self) -> Range<usize> {
        let stride = self.stride();
        (self.core.start - self.halo.start) * stride..(self.core.end - self.halo.start) * stride
    }

    /// 核心行的直方图（第一道汇合的输入）。
    pub fn histogram(&self) -> HighlightHistogram {
        HighlightHistogram::of_rows(&self.block[self.core_bytes()])
    }

    /// 第一道汇合：全部带的直方图（[`HighlightHistogram::to_bytes`]）→ 恢复前奏；`None` 是不用恢复。每个带算
    /// 出来的都一样，所以哪一带算都行。
    pub fn prelude(&self, histograms: &[Vec<u8>]) -> Result<Option<HighlightPrelude>, RawError> {
        let Some(white) = self.camera_white else {
            return Ok(None);
        };
        let mut merged: Option<HighlightHistogram> = None;
        for bytes in histograms {
            let part = HighlightHistogram::from_bytes(bytes)
                .ok_or_else(|| RawError::Malformed("直方图长度不对".into()))?;
            match &mut merged {
                Some(m) => m.merge(&part),
                None => merged = Some(part),
            }
        }
        Ok(merged.and_then(|m| komo_core::input_transform::highlight_prelude(&m, white)))
    }

    /// 核心行的二阶矩（第二道汇合的输入）。
    pub fn moments(&self, prelude: &HighlightPrelude) -> HighlightMoments {
        HighlightMoments::of_rows(&self.block[self.core_bytes()], prelude)
    }

    /// 第二道汇合：全部带的二阶矩（[`HighlightMoments::to_bytes`]）→ 恢复参数；`None` 是没有要改的。
    pub fn plan(
        &self,
        prelude: &HighlightPrelude,
        moments: &[Vec<u8>],
    ) -> Result<Option<HighlightPlan>, RawError> {
        let mut merged: Option<HighlightMoments> = None;
        for bytes in moments {
            let part = HighlightMoments::from_bytes(bytes)
                .ok_or_else(|| RawError::Malformed("二阶矩长度不对".into()))?;
            match &mut merged {
                Some(m) => m.merge(&part),
                None => merged = Some(part),
            }
        }
        Ok(merged.and_then(|m| komo_core::input_transform::highlight_plan(prelude, &m)))
    }

    /// 恢复核心行（邻行用改动前的），返回改动的像素数。
    pub fn apply_highlights(&mut self, plan: &HighlightPlan) -> u64 {
        let range = self.core_bytes();
        let width = self.crop.width;
        let (above, rest) = self.block.split_at_mut(range.start);
        let (core, below) = rest.split_at_mut(range.len());
        komo_core::input_transform::apply_highlight_rows(core, above, below, width, plan)
    }

    /// 核心行转向成输出空间的矩形。
    pub fn into_oriented(mut self) -> OrientedBlock {
        let range = self.core_bytes();
        self.block.truncate(range.end);
        self.block.drain(..range.start);
        orient(
            self.block,
            self.crop.width,
            self.crop.height,
            self.core,
            self.orientation,
        )
    }
}
