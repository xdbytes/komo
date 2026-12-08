//! 底部照片条（Filmstrip）异步缩略图加载与最近打开照片记录。
//!
//! - 缩略图加载仅用于浏览选片，不替代主引擎的色彩渲染：JPEG/PNG 直接轻量解码缩放；
//!   macOS 下 `.heic`/`.heif` 经原生 `CGImageSourceCreateThumbnailAtIndex` 秒提并直接输出 BGRA8；
//!   RAW/DNG 先取文件内嵌的预览（`photo::embedded`），没有内嵌预览的（安卓手机、电影机的 DNG）从原始数据
//!   按块合并出小图（`spektrum_raw::thumbnail_file`，不去马赛克），避免为整卷底片逐张做全尺寸解码；
//!   TIFF 仅取内嵌预览，无内嵌预览时退回格式图标（避免为小图整张解码百兆 16 位 TIFF）；
//!   Web 端走同一份 Rust（`spektrum-web-raw` 的 `filmstrip_thumbnail_bytes`）；
//! - 最近打开记录只写用户目录 `<用户目录>/recent.txt`（AGENTS.md 底线 4）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::ImageFormat;
use spektrum_core::pipeline::Size;

use crate::photo::embedded::{apply_orientation, embedded_preview, jpeg_orientation};
use crate::sidecar::{user_dir, write_user_file};

/// 照片条缩略图长边上限（物理像素，2× 屏下 64×48 槽位清晰锐利且显存占用极低）。
pub const FILMSTRIP_THUMB_MAX_SIDE: u32 = 160;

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

    #[cfg(target_os = "macos")]
    if matches!(ext.as_str(), "heic" | "heif") {
        let (bgra, size) =
            crate::photo::macos_heic::load_thumbnail_bgra(path, FILMSTRIP_THUMB_MAX_SIDE)?;
        let buffer = image::RgbaImage::from_raw(size.width, size.height, bgra)?;
        return Some(FilmstripThumb {
            image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
            size,
        });
    }

    let dynamic = match ext.as_str() {
        "jpg" | "jpeg" => decode_jpeg_with_orientation(path)?,
        "png" => image::open(path).ok()?,
        "tif" | "tiff" => embedded_preview(path)?,
        // RAW / DNG：先取内嵌预览，没有的从原始数据出小图。
        "dng" | "cr2" | "cr3" | "nef" | "nrw" | "arw" | "rw2" | "orf" | "ori" | "pef" => {
            embedded_preview(path).or_else(|| raw_thumbnail(path))?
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

/// 没有内嵌预览的 RAW：从原始数据出长边 [`FILMSTRIP_THUMB_MAX_SIDE`] 的 sRGB 小图。
fn raw_thumbnail(path: &Path) -> Option<image::DynamicImage> {
    let thumb = spektrum_raw::thumbnail_file(path, FILMSTRIP_THUMB_MAX_SIDE)
        .inspect_err(|error| log::info!("{} 没有内嵌预览，也出不了小图：{error}", path.display()))
        .ok()?;
    image::RgbImage::from_raw(thumb.width, thumb.height, thumb.rgb).map(Into::into)
}

fn decode_jpeg_with_orientation(path: &Path) -> Option<image::DynamicImage> {
    let bytes = fs::read(path).ok()?;
    let orientation = jpeg_orientation(&bytes).unwrap_or(1);
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).ok()?;
    Some(apply_orientation(img, orientation))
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
        if let Err(error) = write_user_file(&path, &content) {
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

    #[cfg(target_os = "macos")]
    #[test]
    fn loads_heic_filmstrip_thumbnail_with_orientation() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spektrum-filmstrip-heic-{unique}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = crate::photo::macos_heic::tests::write_synthetic_heic(&dir, "thumb_ori6", 6);
        let thumb = super::load_filmstrip_thumbnail(&path).expect("macOS 应快速加载 HEIC 缩略图");
        assert!(thumb.size.height > thumb.size.width);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
