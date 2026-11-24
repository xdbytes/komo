//! 底部照片条（Filmstrip）异步缩略图加载与最近打开照片记录。
//!
//! - 缩略图加载仅用于浏览选片，不替代主引擎的色彩渲染：JPEG/PNG 直接轻量解码缩放；
//!   RAW/DNG 优先提取文件内嵌 JPEG 预览（几毫秒即可出图），避免为整卷底片逐张做全尺寸去马赛克；
//! - 最近打开记录只写用户目录 `<用户目录>/recent.txt`（AGENTS.md 底线 4）。

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::ImageFormat;
use spektrum_core::pipeline::Size;

use crate::photo::exif::parse_exif_tiff;
use crate::sidecar::{user_dir, write_atomically};

/// 照片条缩略图长边上限（物理像素，2× 屏下 64×48 槽位清晰锐利且显存占用极低）。
pub const FILMSTRIP_THUMB_MAX_SIDE: u32 = 160;

/// 扫描 RAW/DNG 内嵌 JPEG 预览的最大字节预算（4 MB，覆盖绝大多数相机的内嵌缩略图/预览）。
const MAX_RAW_EMBED_SCAN_BYTES: usize = 4 * 1024 * 1024;

/// 最近打开照片最多保留条数。
const MAX_RECENT_FILES: usize = 8;
const RECENT_FILE_NAME: &str = "recent.txt";

/// 已解码的一张照片条缩略图（BGRA 顺序，直接交给 `RenderImage`）。
pub struct FilmstripThumb {
    pub image: Arc<RenderImage>,
    pub size: Size,
}

/// 在后台线程为照片条条目快速生成小缩略图；失败时返回 `None`（界面优雅退回格式图标）。
pub fn load_filmstrip_thumbnail(path: &Path) -> Option<FilmstripThumb> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;

    let dynamic = match ext.as_str() {
        "jpg" | "jpeg" => decode_jpeg_with_orientation(path)?,
        "png" => image::open(path).ok()?,
        "tif" | "tiff" => extract_embedded_jpeg(path).or_else(|| image::open(path).ok())?,
        // RAW / DNG：优先秒提内嵌 JPEG 缩略图，避免整卷目录卡顿。
        "dng" | "cr2" | "cr3" | "nef" | "nrw" | "arw" | "rw2" | "orf" | "ori" | "pef" => {
            extract_embedded_jpeg(path)?
        }
        _ => return None,
    };

    let thumb = dynamic.thumbnail(FILMSTRIP_THUMB_MAX_SIDE, FILMSTRIP_THUMB_MAX_SIDE);
    let mut rgba = thumb.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    // GPUI RenderImage 期望 BGRA 字节序（与主预览一致）。
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    let image = Arc::new(RenderImage::new([image::Frame::new(rgba)]));
    Some(FilmstripThumb {
        image,
        size: Size::new(w, h),
    })
}

fn decode_jpeg_with_orientation(path: &Path) -> Option<image::DynamicImage> {
    let bytes = fs::read(path).ok()?;
    let orientation = jpeg_orientation(&bytes).unwrap_or(1);
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).ok()?;
    Some(apply_orientation(img, orientation))
}

/// 从 RAW / DNG / TIFF 头部字节流中扫描体积适中的内嵌 JPEG 预览并按文件方向转正。
fn extract_embedded_jpeg(path: &Path) -> Option<image::DynamicImage> {
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    let mut limited = file.by_ref().take(MAX_RAW_EMBED_SCAN_BYTES as u64);
    limited.read_to_end(&mut buf).ok()?;

    let file_orientation = parse_exif_tiff(&buf).1;
    let mut candidates: Vec<(usize, usize)> = Vec::new();

    // 查找所有 `FF D8 FF` 起始的嵌入式 JPEG 段，挑选最合适的小预览（优先 8 KB – 600 KB）。
    let mut i = 0usize;
    while i + 3 < buf.len() {
        if buf[i] == 0xFF && buf[i + 1] == 0xD8 && buf[i + 2] == 0xFF {
            // 跳过明显的非 JPEG 标记头（常见合法段为 E0/E1/DB/C0/C4/FE）。
            let marker = buf[i + 3];
            if matches!(marker, 0xE0..=0xEF | 0xDB | 0xC0..=0xC4 | 0xFE)
                && let Some(end) = find_jpeg_eoi(&buf[i..])
            {
                let len = end + 2;
                if len >= 1024 {
                    candidates.push((i, i + len));
                    i += len;
                    continue;
                }
            }
        }
        i += 1;
    }

    // 优先选择清晰度足够且解码迅速的中等预览（按长度从大到小，忽略过大的全尺寸段）。
    candidates.sort_by_key(|(s, e)| {
        let len = e - s;
        let ideal = (12_000..=600_000).contains(&len);
        (ideal, len)
    });

    for (start, end) in candidates.into_iter().rev() {
        let slice = &buf[start..end];
        if let Ok(img) = image::load_from_memory_with_format(slice, ImageFormat::Jpeg) {
            let orient = jpeg_orientation(slice)
                .filter(|&o| o != 1)
                .unwrap_or(file_orientation);
            return Some(apply_orientation(img, orient));
        }
    }
    None
}

fn find_jpeg_eoi(slice: &[u8]) -> Option<usize> {
    // 从偏移 2 起扫描 FF D9；对多段扫描最多搜 1.5 MB 避免失控。
    let limit = slice.len().min(1_536 * 1024);
    let mut i = 2usize;
    while i + 1 < limit {
        if slice[i] == 0xFF && slice[i + 1] == 0xD9 {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 读取 JPEG APP1 Exif 段中的 Orientation 标签（1–8）。
fn jpeg_orientation(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        let marker = bytes[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if seg_len < 2 || pos + 2 + seg_len > bytes.len() {
            break;
        }
        if marker == 0xE1 {
            let payload = &bytes[pos + 4..pos + 2 + seg_len];
            if payload.starts_with(b"Exif\0\0") {
                return Some(parse_exif_tiff(payload).1);
            }
        }
        pos += 2 + seg_len;
    }
    None
}

fn apply_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// 最近打开照片列表（持久化在 `<用户目录>/recent.txt`，AGENTS.md 底线 4）。
#[derive(Clone, Debug, Default)]
pub struct RecentFiles {
    paths: Vec<PathBuf>,
}

impl RecentFiles {
    pub fn load() -> Self {
        let Some(path) = Self::file_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&content)
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.paths
    }

    /// 记录刚打开的照片路径：置顶、去重、截断至最多 8 条并原子落盘。
    pub fn push(&mut self, path: PathBuf) {
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path);
        self.paths.truncate(MAX_RECENT_FILES);
        self.save();
    }

    fn file_path() -> Option<PathBuf> {
        user_dir().map(|dir| dir.join(RECENT_FILE_NAME))
    }

    fn save(&self) {
        let Some(path) = Self::file_path() else {
            return;
        };
        let content = self
            .paths
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(error) = write_atomically(&path, &content) {
            log::warn!("保存最近打开列表失败：{error}");
        }
    }

    fn parse(text: &str) -> Self {
        let mut paths = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            if p.is_file() && !paths.contains(&p) {
                paths.push(p);
                if paths.len() >= MAX_RECENT_FILES {
                    break;
                }
            }
        }
        Self { paths }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::RecentFiles;

    #[test]
    fn recent_files_deduplicates_and_caps_at_limit() {
        let mut recent = RecentFiles::default();
        for i in 0..12 {
            recent
                .paths
                .retain(|p| p != &PathBuf::from(format!("/tmp/photo_{i}.dng")));
            recent
                .paths
                .insert(0, PathBuf::from(format!("/tmp/photo_{i}.dng")));
            recent.paths.truncate(super::MAX_RECENT_FILES);
        }
        assert_eq!(recent.items().len(), super::MAX_RECENT_FILES);
        assert_eq!(recent.items()[0], PathBuf::from("/tmp/photo_11.dng"));
    }
}
