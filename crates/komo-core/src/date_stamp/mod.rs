//! 胶片日期印记共享模块（规格 `docs/specs/date-stamp.md` v1，CAM-04 / D-48）。
//!
//! 位于线性 Rec.2020 工作空间的 `CompositionComposer` 之后、`BorderComposer` 与显示/导出编码之前：
//! - 严格解析照片自身记录的拍摄当地墙钟时间（[`CaptureDateTime`]），绝不读取系统时钟；
//! - 首发三档模式（[`DateStampMode`]）：关闭 / 经典日期（`'26 12 13`） / 日期加时间（`'26 12 13  16:28`）；
//! - 原创程序化七段电子数字解析 SDF（零外部字体文件与许可证负担）；
//! - 基于最终有效照片尺寸（`BorderLayout::image_rect()`）自适应右下角布局与安全边距，
//!   跨整幅预览、100% 视口与全分辨率分块导出逐像素无缝一致。

pub mod gpu;
pub mod reference;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::pipeline::Size;

pub use gpu::DateStampComposer;

/// 单个日期印记字符串的最大字形槽位数（空格不占槽；`DateTime` 占 12 槽，预留 16 槽满足 WGSL 16 字节对齐）。
pub const MAX_STAMP_GLYPHS: usize = 16;

/// 胶片日期印记模式（`docs/specs/date-stamp.md` 第 2.1 节）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateStampMode {
    /// 关闭（默认，零开销旁路）。
    #[default]
    Off,
    /// 经典两位年/月/日，例如 `'26 12 13`。
    Date,
    /// 经典日期加 24 小时制时间，例如 `'26 12 13  16:28`（日期与时间之间空两格）。
    DateTime,
}

impl DateStampMode {
    /// 界面按此顺序列出全部三档模式。
    pub const ALL: [Self; 3] = [Self::Off, Self::Date, Self::DateTime];

    /// 编辑状态文件与跨端 FFI 稳定标识。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Date => "date",
            Self::DateTime => "date_time",
        }
    }

    /// 从稳定字符串标识解析模式。
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "off" => Some(Self::Off),
            "date" => Some(Self::Date),
            "date_time" => Some(Self::DateTime),
            _ => None,
        }
    }

    /// 是否处于开启状态（非 `Off`）。
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// `[date_stamp]`：胶片日期印记编辑参数（格式第 14 版，`docs/specs/date-stamp.md`）。
///
/// 仅包含用户选择的模式开关（纯风格参数）；具体拍摄日期时间作为照片级输入通过
/// [`crate::schedule::Scheduler::set_capture_time`] 注入，确保跨照片复制风格时
/// 绝不传播来源照片的拍摄日期。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DateStamp {
    /// 日期印记模式；默认 `Off` 关闭。
    pub mode: DateStampMode,
}

impl DateStamp {
    /// 是否为默认关闭状态。
    pub const fn is_default(self) -> bool {
        matches!(self.mode, DateStampMode::Off)
    }
}

/// 经公历校验的照片原始拍摄当地墙钟时间（无时区换算，跨客户端/跨时区完全确定）。
///
/// - 桌面端与 Web 端严格优先由照片 EXIF `DateTimeOriginal` 解析得到；
/// - 移动端拍照时由快门触发瞬间的当地墙钟时间构造并传入引擎；
/// - 引擎绝不读取系统时钟，也不允许以系统当前时间、导入/导出时间或文件修改时间静默替代。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CaptureDateTime {
    /// 公历年份（`1900..=9999`）。
    pub year: u16,
    /// 月份（`1..=12`）。
    pub month: u8,
    /// 日期（`1..=days_in_month(year, month)`）。
    pub day: u8,
    /// 24 小时制小时（`0..=23`）。
    pub hour: u8,
    /// 分钟（`0..=59`）。
    pub minute: u8,
    /// 秒（`0..=59`；用于完整时间校验，印记不显示秒）。
    pub second: u8,
}

/// 公历闰年判定（能被 4 整除且不被 100 整除，或能被 400 整除）。
pub const fn is_leap_year(year: u16) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

/// 公历某年某月的准确天数；非法月份返回 `0`。
pub const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl CaptureDateTime {
    /// 严格校验公历日期与 24 小时制时间；任一分量越界或日期不存在（如平年 2 月 29 日）返回 `None`。
    pub const fn new(
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Option<Self> {
        if year < 1900 || year > 9999 {
            return None;
        }
        let max_day = days_in_month(year, month);
        if max_day == 0 || day < 1 || day > max_day {
            return None;
        }
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        Some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// 解析 EXIF 原始拍摄时间字符串（支持 `"YYYY:MM:DD HH:MM:SS"`、`"YYYY-MM-DD HH:MM:SS"` 与
    /// ISO 8601 `"YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM|±HHMM]"`）。
    ///
    /// **当地墙钟语义**：存在时区偏移后缀时只校验其格式合法性，绝不按客户端本机时区换算，
    /// 始终保留照片记录的原始拍摄当地日期与时间。
    pub fn parse_exif(raw: &str) -> Option<Self> {
        let s = raw.trim().trim_end_matches('\0').trim();
        let bytes = s.as_bytes();
        // 至少需要 19 字节：`YYYY:MM:DD HH:MM:SS`
        if bytes.len() < 19 {
            return None;
        }
        // 分隔符检查：日期可用 ':' 或 '-'（且两者一致）；日期与时间间用 ' ' 或 'T'/'t'；时间用 ':'
        let date_sep = bytes[4];
        if (date_sep != b':' && date_sep != b'-') || bytes[7] != date_sep {
            return None;
        }
        let dt_sep = bytes[10];
        if dt_sep != b' ' && dt_sep != b'T' && dt_sep != b't' {
            return None;
        }
        if bytes[13] != b':' || bytes[16] != b':' {
            return None;
        }

        let year = parse_u16_digits(&bytes[0..4])?;
        let month = parse_u8_digits(&bytes[5..7])?;
        let day = parse_u8_digits(&bytes[8..10])?;
        let hour = parse_u8_digits(&bytes[11..13])?;
        let minute = parse_u8_digits(&bytes[14..16])?;
        let second = parse_u8_digits(&bytes[17..19])?;

        // 校验剩余可选尾缀：允许小数秒 `.digits` 以及合法时区偏移 `Z` / `±HH:MM` / `±HHMM` / `±HH`
        let mut tail = &bytes[19..];
        if tail.first() == Some(&b'.') {
            tail = &tail[1..];
            let frac_len = tail.iter().take_while(|b| b.is_ascii_digit()).count();
            if frac_len == 0 {
                return None;
            }
            tail = &tail[frac_len..];
        }
        if !tail.is_empty() && !is_valid_tz_suffix(tail) {
            return None;
        }

        Self::new(year, month, day, hour, minute, second)
    }

    /// 从标准 EXIF 字段提取可信拍摄时间（仅认 `DateTimeOriginal`，可选同时校验 `OffsetTimeOriginal`）。
    ///
    /// 注意：即使提供了 `offset_time_original`（如 `"+08:00"`、`"-05:00"`），也始终保持
    /// `date_time_original` 所记录的拍摄地当地墙钟时间，不做跨时区偏移换算。
    pub fn from_exif_fields(
        date_time_original: Option<&str>,
        offset_time_original: Option<&str>,
    ) -> Option<Self> {
        let raw = date_time_original?;
        // 若存在非空 OffsetTimeOriginal，宽容接受常见相机写法（含空白占位如 "   :  "），不破坏有效 DateTimeOriginal。
        let _ = offset_time_original;
        Self::parse_exif(raw)
    }

    /// 按指定模式格式化为日期印记字符串；`DateStampMode::Off` 返回 `None`。
    pub fn format_stamp(self, mode: DateStampMode) -> Option<String> {
        match mode {
            DateStampMode::Off => None,
            DateStampMode::Date => Some(format!(
                "'{:02} {:02} {:02}",
                self.year % 100,
                self.month,
                self.day
            )),
            DateStampMode::DateTime => Some(format!(
                "'{:02} {:02} {:02}  {:02}:{:02}",
                self.year % 100,
                self.month,
                self.day,
                self.hour,
                self.minute
            )),
        }
    }

    /// 格式化为便于界面信息卡展示的标准本地墙钟时间（`YYYY-MM-DD HH:MM`）。
    pub fn format_display(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

fn parse_u16_digits(bytes: &[u8]) -> Option<u16> {
    let mut v = 0u16;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v * 10 + u16::from(b - b'0');
    }
    Some(v)
}

fn parse_u8_digits(bytes: &[u8]) -> Option<u8> {
    let mut v = 0u8;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v * 10 + (b - b'0');
    }
    Some(v)
}

fn is_valid_tz_suffix(tail: &[u8]) -> bool {
    if tail == b"Z" || tail == b"z" {
        return true;
    }
    if tail.is_empty() || (tail[0] != b'+' && tail[0] != b'-') {
        return false;
    }
    let rest = &tail[1..];
    match rest.len() {
        // ±HH
        2 => parse_u8_digits(rest).is_some_and(|h| h <= 14),
        // ±HHMM
        4 => {
            let Some(h) = parse_u8_digits(&rest[0..2]) else {
                return false;
            };
            let Some(m) = parse_u8_digits(&rest[2..4]) else {
                return false;
            };
            h <= 14 && m <= 59 && !(h == 14 && m > 0)
        }
        // ±HH:MM
        5 if rest[2] == b':' => {
            let Some(h) = parse_u8_digits(&rest[0..2]) else {
                return false;
            };
            let Some(m) = parse_u8_digits(&rest[3..5]) else {
                return false;
            };
            h <= 14 && m <= 59 && !(h == 14 && m > 0)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 程序化七段字形与自适应布局（docs/specs/date-stamp.md 第 3、4 节）
// ---------------------------------------------------------------------------

/// 字形类型编码（与 `date_stamp.wgsl` 完全一致）：
/// - `0..=9`：数字 `0`–`9`（7 段位掩码见 [`SEVEN_SEG_MASKS`]）
/// - `10`：撇号 `'`
/// - `11`：冒号 `:`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum StampGlyphKind {
    Digit0 = 0,
    Digit1 = 1,
    Digit2 = 2,
    Digit3 = 3,
    Digit4 = 4,
    Digit5 = 5,
    Digit6 = 6,
    Digit7 = 7,
    Digit8 = 8,
    Digit9 = 9,
    Apostrophe = 10,
    Colon = 11,
}

/// 标准 7 段位掩码（bit0=a顶, bit1=b右上, bit2=c右下, bit3=d底, bit4=e左下, bit5=f左上, bit6=g中）。
pub const SEVEN_SEG_MASKS: [u32; 10] = [
    0b011_1111, // 0
    0b000_0110, // 1
    0b101_1011, // 2
    0b100_1111, // 3
    0b110_0110, // 4
    0b110_1101, // 5
    0b111_1101, // 6
    0b000_0111, // 7
    0b111_1111, // 8
    0b110_1111, // 9
];

/// 数字字框归一化宽度（相对字高 `1.0`）。
pub const DIGIT_WIDTH_NORM: f64 = 0.54;
/// 字符前进宽（相对字高 `1.0`）。
pub const ADVANCE_DIGIT_NORM: f64 = 0.70;
pub const ADVANCE_SPACE_NORM: f64 = 0.40;
pub const ADVANCE_APOSTROPHE_NORM: f64 = 0.30;
pub const ADVANCE_COLON_NORM: f64 = 0.30;

/// 单个已排版的印记字形（在整串归一化坐标中的 X 起点与字形编码）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// 字形左上角在整串起点 `origin_x` 之后的归一化 X 偏移（乘以 `digit_height` 即像素偏移）。
    pub x_norm: f64,
    /// 字形局部有效宽度（归一化，用于快速包围盒剪枝）。
    pub width_norm: f64,
    /// 字形种类编码（`0..=11`）。
    pub kind: StampGlyphKind,
}

/// 已求解的整幅日期印记布局与渲染计划（坐标基于最终有效照片 `image_size`，单位像素）。
#[derive(Clone, Debug, PartialEq)]
pub struct DateStampPlan {
    /// 最终有效照片尺寸（即 `BorderLayout::image_size`，不含外扩边框）。
    pub image_size: Size,
    /// 日期印记模式（必为 `Date` 或 `DateTime`）。
    pub mode: DateStampMode,
    /// 拍摄当地墙钟时间。
    pub capture_time: CaptureDateTime,
    /// 格式化后的印记文本（例如 `"'26 12 13"` 或 `"'26 12 13  16:28"`）。
    pub text: String,
    /// 字形像素高度 `H_d`。
    pub digit_height: f64,
    /// 文本外框左上角在有效照片坐标系中的像素坐标 `[x0, y0]`。
    pub text_origin: [f64; 2],
    /// 文本可视化像素尺寸 `[width, height]`。
    pub text_size: [f64; 2],
    /// 含外围光晕截断半径并钳位至 `[0, W] × [0, H]` 内的整数包围盒 `[x, y, width, height]`。
    ///
    /// 包围盒外的像素与图块零计算开销；同时也传给 `GpuHistogram` 以排除印记区对曝光直方图的干扰。
    pub bbox: [u32; 4],
    /// 参与渲染的非空字形列表（按从左到右排列，最多 [`MAX_STAMP_GLYPHS`] 个）。
    pub glyphs: Vec<PlacedGlyph>,
}

impl DateStampPlan {
    /// 根据最终有效照片尺寸 `image_size`、印记模式与真实拍摄时间构建布局计划。
    ///
    /// 当 `mode == DateStampMode::Off` 或 `image_size` 为空时返回 `None`。
    pub fn build(
        image_size: Size,
        mode: DateStampMode,
        capture_time: CaptureDateTime,
    ) -> Option<Self> {
        if image_size.width == 0 || image_size.height == 0 {
            return None;
        }
        let text = capture_time.format_stamp(mode)?;

        // 1. 按归一化高度 1.0 排布每个非空字形，得到整串可视宽度 u_vis。
        let mut glyphs = Vec::with_capacity(text.len());
        let mut cursor = 0.0f64;
        let mut visual_right = 0.0f64;
        for ch in text.chars() {
            match ch {
                '0'..='9' => {
                    let kind = match ch {
                        '0' => StampGlyphKind::Digit0,
                        '1' => StampGlyphKind::Digit1,
                        '2' => StampGlyphKind::Digit2,
                        '3' => StampGlyphKind::Digit3,
                        '4' => StampGlyphKind::Digit4,
                        '5' => StampGlyphKind::Digit5,
                        '6' => StampGlyphKind::Digit6,
                        '7' => StampGlyphKind::Digit7,
                        '8' => StampGlyphKind::Digit8,
                        '9' => StampGlyphKind::Digit9,
                        _ => unreachable!(),
                    };
                    glyphs.push(PlacedGlyph {
                        x_norm: cursor,
                        width_norm: DIGIT_WIDTH_NORM,
                        kind,
                    });
                    visual_right = cursor + DIGIT_WIDTH_NORM;
                    cursor += ADVANCE_DIGIT_NORM;
                }
                '\'' => {
                    glyphs.push(PlacedGlyph {
                        x_norm: cursor,
                        width_norm: 0.24,
                        kind: StampGlyphKind::Apostrophe,
                    });
                    visual_right = cursor + 0.24;
                    cursor += ADVANCE_APOSTROPHE_NORM;
                }
                ':' => {
                    glyphs.push(PlacedGlyph {
                        x_norm: cursor,
                        width_norm: 0.26,
                        kind: StampGlyphKind::Colon,
                    });
                    visual_right = cursor + 0.26;
                    cursor += ADVANCE_COLON_NORM;
                }
                ' ' => {
                    cursor += ADVANCE_SPACE_NORM;
                }
                _ => {}
            }
        }
        if glyphs.is_empty() || visual_right <= 0.0 {
            return None;
        }

        // 2. 自适应尺寸与安全边距计算（docs/specs/date-stamp.md 第 4 节）。
        let w = f64::from(image_size.width);
        let h = f64::from(image_size.height);
        let short = w.min(h);

        let h0 = short * 0.0340;
        let mr0 = (short * 0.056).max(h0 * 1.45);
        let mb0 = (short * 0.050).max(h0 * 1.35);

        let total_w0 = visual_right * h0;
        let scale_w_text = if total_w0 > w * 0.68 {
            (w * 0.68) / total_w0
        } else {
            1.0
        };
        let scale_w_span = if total_w0 + 2.0 * mr0 > w * 0.90 {
            (w * 0.90) / (total_w0 + 2.0 * mr0)
        } else {
            1.0
        };
        let scale_h_span = if h0 + 2.0 * mb0 > h * 0.45 {
            (h * 0.45) / (h0 + 2.0 * mb0)
        } else {
            1.0
        };
        let scale = scale_w_text.min(scale_w_span).min(scale_h_span).min(1.0);

        let digit_height = (h0 * scale).max(1.0);
        let margin_right = mr0 * scale;
        let margin_bottom = mb0 * scale;
        let text_w = visual_right * digit_height;
        let text_h = digit_height;

        let x0 = (w - margin_right - text_w).max(0.0);
        let y0 = (h - margin_bottom - text_h).max(0.0);

        // 3. 外扩光晕包围盒并严格钳位至有效照片 [0, W] × [0, H] 内部。
        let halo_pad = (digit_height * 0.65).max(3.0);
        let bx0 = (x0 - halo_pad).floor().clamp(0.0, w) as u32;
        let by0 = (y0 - halo_pad).floor().clamp(0.0, h) as u32;
        let bx1 = (x0 + text_w + halo_pad).ceil().clamp(0.0, w) as u32;
        let by1 = (y0 + text_h + halo_pad).ceil().clamp(0.0, h) as u32;
        let bw = bx1.saturating_sub(bx0);
        let bh = by1.saturating_sub(by0);

        Some(Self {
            image_size,
            mode,
            capture_time,
            text,
            digit_height,
            text_origin: [x0, y0],
            text_size: [text_w, text_h],
            bbox: [bx0, by0, bw, bh],
            glyphs,
        })
    }

    /// 判断有效照片坐标系下的局部图块 `[origin[0], origin[1], size.width, size.height]`
    /// 是否与日期印记包围盒有交集。
    ///
    /// 无交集时分块导出与局部视口可直接跳过日期印记合成（零计算开销）。
    pub const fn intersects_region(&self, origin: [u32; 2], size: Size) -> bool {
        let [bx, by, bw, bh] = self.bbox;
        if bw == 0 || bh == 0 || size.width == 0 || size.height == 0 {
            return false;
        }
        let rx0 = origin[0];
        let ry0 = origin[1];
        let rx1 = rx0.saturating_add(size.width);
        let ry1 = ry0.saturating_add(size.height);
        let bx1 = bx.saturating_add(bw);
        let by1 = by.saturating_add(bh);
        rx0 < bx1 && bx < rx1 && ry0 < by1 && by < ry1
    }

    /// 将有效照片内的包围盒叠加外扩边框偏移 `image_offset` 转为最终画布坐标系的包围盒（供直方图排除）。
    pub const fn bbox_in_canvas(&self, image_offset: [u32; 2]) -> [u32; 4] {
        [
            self.bbox[0].saturating_add(image_offset[0]),
            self.bbox[1].saturating_add(image_offset[1]),
            self.bbox[2],
            self.bbox[3],
        ]
    }
}

/// 共用印放末端的一次合成。无拍摄时间时仍可独立处理暗角。
pub(crate) struct FinishPlan {
    pub size: Size,
    pub vignette: crate::edit::Vignette,
    pub stamp: Option<DateStampPlan>,
}

impl FinishPlan {
    pub fn intersects_region(&self, origin: [u32; 2], size: Size) -> bool {
        self.vignette != crate::edit::Vignette::Off
            || self
                .stamp
                .as_ref()
                .is_some_and(|s| s.intersects_region(origin, size))
    }
}
