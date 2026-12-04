//! DNG 规范 1.7.1 第 7 章：OpcodeList（第 105–122 页）。rawler 不执行它们（D-20），这里自己写。
//!
//! - OpcodeList1 作用在第 1 阶段：文件里读出的原始图（整幅，值是原始整数，逻辑范围 0–65535）。
//! - OpcodeList2 作用在第 2 阶段：第 5 章线性化以后的有效区（逻辑范围 0–1）。
//! - OpcodeList3 作用在第 3 阶段：去马赛克以后（逻辑范围 0–1）。
//!
//! 每个操作做完都把受影响的值裁到这一阶段的逻辑范围（第 105 页）。规范没写的细节照 Adobe DNG SDK
//! 1.4 的实现（`dng_gain_map.cpp`、`dng_lens_correction.cpp`、`dng_misc_opcodes.cpp`），注释里标了
//! “照 SDK”。

mod bad_pixels;
mod lens;
mod map;

pub(crate) use lens::Vignette;

use std::fmt;

use crate::planes::Planes;
use crate::{RawError, Unsupported};

/// 本程序按 DNG 规范 1.7.1.0 写。操作的版本比它高时不执行（第 105 页）。
pub(crate) const SUPPORTED_VERSION: u32 = 0x0107_0100;

/// 操作作用在哪个阶段（决定逻辑范围）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// OpcodeList1：原始整数，0–65535（位深不超过 16，第 105 页）。
    One,
    /// OpcodeList2：线性参考值，0–1。
    Two,
    /// OpcodeList3：去马赛克以后，0–1。
    Three,
}

impl Stage {
    /// 逻辑范围的上界。
    pub(crate) fn max(self) -> f32 {
        match self {
            Self::One => 65_535.0,
            Self::Two | Self::Three => 1.0,
        }
    }

    /// 1、2、3。
    pub fn list_number(self) -> u8 {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
        }
    }

    /// 把一个算出来的值放回这一阶段：裁到逻辑范围；第 1 阶段的图是整数，再取整（照 SDK，
    /// 第 1 阶段的图按 16 位整数存）。
    pub(crate) fn store(self, value: f32) -> f32 {
        let clipped = value.clamp(0.0, self.max());
        match self {
            Self::One => clipped.round(),
            Self::Two | Self::Three => clipped,
        }
    }
}

/// 操作的编号（第 7 章各节）。
pub(crate) mod id {
    pub const WARP_RECTILINEAR: u32 = 1;
    pub const WARP_FISHEYE: u32 = 2;
    pub const FIX_VIGNETTE_RADIAL: u32 = 3;
    pub const FIX_BAD_PIXELS_CONSTANT: u32 = 4;
    pub const FIX_BAD_PIXELS_LIST: u32 = 5;
    pub const TRIM_BOUNDS: u32 = 6;
    pub const MAP_TABLE: u32 = 7;
    pub const MAP_POLYNOMIAL: u32 = 8;
    pub const GAIN_MAP: u32 = 9;
    pub const DELTA_PER_ROW: u32 = 10;
    pub const DELTA_PER_COLUMN: u32 = 11;
    pub const SCALE_PER_ROW: u32 = 12;
    pub const SCALE_PER_COLUMN: u32 = 13;
    pub const WARP_RECTILINEAR_2: u32 = 14;
}

/// 列表里的一个操作，参数还没解析。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opcode {
    pub id: u32,
    pub version: u32,
    /// 标志位 0：可选，读者可以不执行。
    pub optional: bool,
    pub params: Vec<u8>,
}

/// 跳过没执行的可选操作，记下来写日志、给界面看。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub stage: Stage,
    pub id: u32,
    pub reason: SkipReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// 本程序不认识或不支持的操作（可选的才能跳过）。
    Unsupported,
    /// 紧跟在可选的 WarpRectilinear2 后面的 WarpRectilinear / WarpFisheye（第 105、121 页）。
    FollowsWarpRectilinear2,
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.reason {
            SkipReason::Unsupported => "不支持，可选，跳过",
            SkipReason::FollowsWarpRectilinear2 => "紧跟可选的 WarpRectilinear2，按规范跳过",
        };
        write!(
            f,
            "OpcodeList{} 的操作 {}（{reason}）",
            self.stage.list_number(),
            self.id
        )
    }
}

// ---------------------------------------------------------------------------
// 解析
// ---------------------------------------------------------------------------

/// 按大端读参数（第 105 页：OpcodeList 总是大端）。
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], what: &'static str) -> Self {
        Self { bytes, at: 0, what }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], RawError> {
        let slice = self
            .bytes
            .get(self.at..self.at + N)
            .ok_or_else(|| RawError::Malformed(format!("{} 的参数不完整", self.what)))?;
        self.at += N;
        Ok(slice.try_into().expect("长度已经检查"))
    }

    pub fn u32(&mut self) -> Result<u32, RawError> {
        Ok(u32::from_be_bytes(self.take()?))
    }

    pub fn u16(&mut self) -> Result<u16, RawError> {
        Ok(u16::from_be_bytes(self.take()?))
    }

    pub fn f32(&mut self) -> Result<f32, RawError> {
        Ok(f32::from_be_bytes(self.take()?))
    }

    pub fn f64(&mut self) -> Result<f64, RawError> {
        Ok(f64::from_be_bytes(self.take()?))
    }

    /// 读一个有限的 f64。
    pub fn finite(&mut self) -> Result<f64, RawError> {
        let value = self.f64()?;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(RawError::Malformed(format!(
                "{} 的参数有非有限数",
                self.what
            )))
        }
    }

    /// 参数读完了没有多余的字节。
    pub fn finish(&self) -> Result<(), RawError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(RawError::Malformed(format!(
                "{} 的参数长度不对（{} 字节，用了 {}）",
                self.what,
                self.bytes.len(),
                self.at
            )))
        }
    }

    pub fn error(&self, text: impl fmt::Display) -> RawError {
        RawError::Malformed(format!("{}：{text}", self.what))
    }
}

/// 解析一个列表：u32 的个数，然后每个操作是 ID、版本、标志、参数字节数（都是 u32）和参数。
pub(crate) fn parse_list(bytes: &[u8]) -> Result<Vec<Opcode>, RawError> {
    let mut reader = Reader::new(bytes, "OpcodeList");
    let count = reader.u32()? as usize;
    let mut list = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let id = reader.u32()?;
        let version = reader.u32()?;
        let flags = reader.u32()?;
        let size = reader.u32()? as usize;
        let start = reader.at;
        let params = bytes
            .get(start..start + size)
            .ok_or_else(|| RawError::Malformed(format!("OpcodeList 里操作 {id} 的参数越界")))?
            .to_vec();
        reader.at += size;
        list.push(Opcode {
            id,
            version,
            optional: flags & 1 != 0,
            params,
        });
    }
    Ok(list)
}

// ---------------------------------------------------------------------------
// 区域（MapTable 等操作共用的前 8 个参数）
// ---------------------------------------------------------------------------

/// 受影响的区域和平面（第 113 页 MapTable 的说明，其余操作相同）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
    pub plane: usize,
    pub planes: usize,
    pub row_pitch: usize,
    pub col_pitch: usize,
}

impl Area {
    pub fn read(reader: &mut Reader<'_>) -> Result<Self, RawError> {
        let mut values = [0usize; 8];
        for value in &mut values {
            *value = reader.u32()? as usize;
        }
        let [
            top,
            left,
            bottom,
            right,
            plane,
            planes,
            row_pitch,
            col_pitch,
        ] = values;
        if row_pitch == 0 || col_pitch == 0 {
            return Err(reader.error("RowPitch、ColPitch 不能是 0"));
        }
        Ok(Self {
            top,
            left,
            bottom,
            right,
            plane,
            planes,
            row_pitch,
            col_pitch,
        })
    }

    /// 区域为空（上不小于下、或左不小于右）时作用于整幅图（照 SDK 的 `dng_area_spec::Overlap`）。
    fn bounds(&self, image: &Planes) -> [usize; 4] {
        if self.top >= self.bottom || self.left >= self.right {
            [0, 0, image.height, image.width]
        } else {
            [
                self.top,
                self.left,
                self.bottom.min(image.height),
                self.right.min(image.width),
            ]
        }
    }

    /// 受影响的行：从区域的上边起每 RowPitch 行一行。
    pub fn rows(&self, image: &Planes) -> impl Iterator<Item = usize> + Clone {
        let [top, _, bottom, _] = self.bounds(image);
        (top..bottom).step_by(self.row_pitch)
    }

    /// 受影响的列。
    pub fn cols(&self, image: &Planes) -> impl Iterator<Item = usize> + Clone {
        let [_, left, _, right] = self.bounds(image);
        (left..right).step_by(self.col_pitch)
    }

    /// 受影响的平面。
    pub fn plane_range(&self, image: &Planes) -> std::ops::Range<usize> {
        let end = (self.plane + self.planes).min(image.planes);
        self.plane.min(end)..end
    }

    /// 区域的原点（区域为空时是图的左上角），按行、列表的下标从这里数。
    pub fn origin(&self, image: &Planes) -> [usize; 2] {
        let [top, left, _, _] = self.bounds(image);
        [top, left]
    }

    /// 按规范要有多少行、列（DeltaPerRow 等的 Count 要和它相等）。
    pub fn row_count(&self, image: &Planes) -> usize {
        let [top, _, bottom, _] = self.bounds(image);
        if self.top >= self.bottom || self.left >= self.right {
            bottom.saturating_sub(top).div_ceil(self.row_pitch)
        } else {
            (self.bottom - self.top).div_ceil(self.row_pitch)
        }
    }

    pub fn col_count(&self, image: &Planes) -> usize {
        let [_, left, _, right] = self.bounds(image);
        if self.top >= self.bottom || self.left >= self.right {
            right.saturating_sub(left).div_ceil(self.col_pitch)
        } else {
            (self.right - self.left).div_ceil(self.col_pitch)
        }
    }
}

// ---------------------------------------------------------------------------
// 执行
// ---------------------------------------------------------------------------

/// 执行一个 OpcodeList。`trim` 累计 TrimBounds 裁掉的左、上边（默认裁切要扣掉它）。
pub(crate) fn apply_list(
    image: &mut Planes,
    bytes: &[u8],
    stage: Stage,
    trim: &mut [usize; 2],
    skipped: &mut Vec<Skipped>,
) -> Result<(), RawError> {
    let list = parse_list(bytes)?;
    let mut skip_next_warp = false;
    for opcode in &list {
        let follows_warp2 = std::mem::take(&mut skip_next_warp);
        if follows_warp2 && matches!(opcode.id, id::WARP_RECTILINEAR | id::WARP_FISHEYE) {
            skipped.push(Skipped {
                stage,
                id: opcode.id,
                reason: SkipReason::FollowsWarpRectilinear2,
            });
            continue;
        }
        let applied = if opcode.version > SUPPORTED_VERSION {
            false
        } else {
            apply(image, opcode, stage, trim)?
        };
        if !applied {
            if opcode.optional {
                skipped.push(Skipped {
                    stage,
                    id: opcode.id,
                    reason: SkipReason::Unsupported,
                });
            } else {
                return Err(RawError::Unsupported(Unsupported::RequiredOpcode {
                    list: stage.list_number(),
                    id: opcode.id,
                }));
            }
        }
        if opcode.id == id::WARP_RECTILINEAR_2 && opcode.optional {
            skip_next_warp = true;
        }
    }
    Ok(())
}

/// OpcodeList3 能不能按行带做（D-42 补充三第 4 条，2026-12-04 修订）：每个操作都是只看像素在整图里位置的
/// 逐点运算时可以，返回按顺序要做的暗角校正（空列表返回空的）；有别的操作（几何校正、TrimBounds、版本更高
/// 的等）返回 `None`，照旧整图做。参数不对时报错，和整图路径一样在解包阶段就报。
///
/// 目前只收 FixVignetteRadial：手机（iPhone、大疆）DNG 常见，且不挪像素。
pub(crate) fn row_local_stage3(bytes: &[u8]) -> Result<Option<Vec<Vignette>>, RawError> {
    let mut vignettes = Vec::new();
    for opcode in parse_list(bytes)? {
        if opcode.id != id::FIX_VIGNETTE_RADIAL || opcode.version > SUPPORTED_VERSION {
            return Ok(None);
        }
        vignettes.push(Vignette::read(&opcode.params)?);
    }
    Ok(Some(vignettes))
}

/// 执行一个操作。不认识的、或者这张图上不能做的（例如坏点修补遇到多平面的图）返回 `false`。
fn apply(
    image: &mut Planes,
    opcode: &Opcode,
    stage: Stage,
    trim: &mut [usize; 2],
) -> Result<bool, RawError> {
    let params = opcode.params.as_slice();
    match opcode.id {
        id::WARP_RECTILINEAR => lens::warp_rectilinear(image, params, stage),
        id::WARP_FISHEYE => lens::warp_fisheye(image, params, stage),
        id::WARP_RECTILINEAR_2 => lens::warp_rectilinear_2(image, params, stage),
        id::FIX_VIGNETTE_RADIAL => lens::fix_vignette_radial(image, params, stage),
        id::FIX_BAD_PIXELS_CONSTANT => bad_pixels::fix_constant(image, params, stage),
        id::FIX_BAD_PIXELS_LIST => bad_pixels::fix_list(image, params, stage),
        id::TRIM_BOUNDS => trim_bounds(image, params, trim),
        id::MAP_TABLE => map::map_table(image, params, stage),
        id::MAP_POLYNOMIAL => map::map_polynomial(image, params, stage),
        id::GAIN_MAP => map::gain_map(image, params, stage),
        id::DELTA_PER_ROW => map::per_row(image, params, stage, map::Kind::Delta),
        id::DELTA_PER_COLUMN => map::per_column(image, params, stage, map::Kind::Delta),
        id::SCALE_PER_ROW => map::per_row(image, params, stage, map::Kind::Scale),
        id::SCALE_PER_COLUMN => map::per_column(image, params, stage, map::Kind::Scale),
        _ => Ok(false),
    }
}

/// TrimBounds（第 113 页）：把图裁成 [Top, Bottom) × [Left, Right)。
fn trim_bounds(image: &mut Planes, params: &[u8], trim: &mut [usize; 2]) -> Result<bool, RawError> {
    let mut reader = Reader::new(params, "TrimBounds");
    let top = reader.u32()? as usize;
    let left = reader.u32()? as usize;
    let bottom = reader.u32()? as usize;
    let right = reader.u32()? as usize;
    reader.finish()?;
    let bottom = bottom.min(image.height);
    let right = right.min(image.width);
    if top >= bottom || left >= right {
        return Err(reader.error(format!("裁剪范围 [{top}, {left}, {bottom}, {right}) 为空")));
    }
    *image = image.crop(left, top, right - left, bottom - top);
    trim[0] += left;
    trim[1] += top;
    Ok(true)
}
