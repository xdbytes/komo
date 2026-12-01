//! 左侧照片文件浏览器数据模型：扫描目录、过滤受支持的照片格式并标出已有 `.spektrum` 附属参数的文件。

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::SharedString;

/// 目录中的单个浏览条目（子文件夹或受支持的照片文件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub path: PathBuf,
    pub name: SharedString,
    pub is_dir: bool,
    /// 受支持照片的简短格式徽标（`DNG` / `RAW` / `TIFF` / `JPG` / `PNG`）；子文件夹为 `None`。
    pub format_tag: Option<&'static str>,
    /// 同目录下是否已存在 `<文件名>.spektrum` 参数附属文件。
    pub has_sidecar: bool,
}

/// 尚未选择文件夹时的快速入口类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickFolderKind {
    Pictures,
    Desktop,
    Downloads,
    Home,
}

/// 快速入口文件夹条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickFolder {
    pub kind: QuickFolderKind,
    pub path: PathBuf,
}

/// 按扩展名识别照片条要列出的照片格式（对应 IN-01 / IN-02 / IN-03）。
///
/// 富士 `.raf` 现在还解不了，但照样列出：点开后由 `spektrum-raw` 给出转线性 DNG 的明确提示，
/// 和 Web 端一致（AGENTS.md 双端平行同步）。
pub fn photo_format_tag(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    match ext.to_ascii_lowercase().as_str() {
        "dng" => Some("DNG"),
        "cr2" | "cr3" | "nef" | "nrw" | "arw" | "rw2" | "orf" | "ori" | "pef" | "raf" => {
            Some("RAW")
        }
        "tif" | "tiff" => Some("TIFF"),
        "jpg" | "jpeg" => Some("JPG"),
        "png" => Some("PNG"),
        _ => None,
    }
}

/// 文件夹用于界面页头的短名称（根目录时显示完整路径）。
pub fn folder_display_name(path: &Path) -> SharedString {
    path.file_name()
        .map(|name| SharedString::from(name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| SharedString::from(path.display().to_string()))
}

/// 扫描目录：忽略隐藏条目（`.` 开头），保留子文件夹与受支持的照片；文件夹在前，均按名称排序。
///
/// 通过单次遍历先记录同目录中的 `.spektrum` 附属文件名，避免对每张照片额外执行 `stat`。
pub fn scan_directory(dir: &Path) -> io::Result<Vec<BrowserEntry>> {
    let mut raw_dirs: Vec<(String, PathBuf, String)> = Vec::new();
    let mut raw_photos: Vec<(String, PathBuf, String, &'static str)> = Vec::new();
    let mut sidecar_targets: HashSet<String> = HashSet::new();

    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let sort_key = name.to_lowercase();
            raw_dirs.push((sort_key, path, name));
        } else if meta.is_file() {
            if let Some(stem) = name.strip_suffix(".spektrum") {
                sidecar_targets.insert(stem.to_owned());
            } else if let Some(tag) = photo_format_tag(&path) {
                let sort_key = name.to_lowercase();
                raw_photos.push((sort_key, path, name, tag));
            }
        }
    }

    raw_dirs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    raw_photos.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

    let mut entries = Vec::with_capacity(raw_dirs.len() + raw_photos.len());
    for (_, path, name) in raw_dirs {
        entries.push(BrowserEntry {
            path,
            name: SharedString::from(name),
            is_dir: true,
            format_tag: None,
            has_sidecar: false,
        });
    }
    for (_, path, name, tag) in raw_photos {
        let has_sidecar = sidecar_targets.contains(&name);
        entries.push(BrowserEntry {
            path,
            name: SharedString::from(name),
            is_dir: false,
            format_tag: Some(tag),
            has_sidecar,
        });
    }
    Ok(entries)
}

/// 列出本机常见图片/用户快捷目录（仅返回实际存在的目录）。
pub fn quick_access_folders() -> Vec<QuickFolder> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let Some(home) = home else {
        return Vec::new();
    };

    let candidates = [
        (QuickFolderKind::Pictures, home.join("Pictures")),
        (QuickFolderKind::Desktop, home.join("Desktop")),
        (QuickFolderKind::Downloads, home.join("Downloads")),
        (QuickFolderKind::Home, home),
    ];

    let mut result = Vec::new();
    for (kind, path) in candidates {
        if path.is_dir() {
            result.push(QuickFolder { kind, path });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{photo_format_tag, scan_directory};

    #[test]
    fn recognizes_supported_photo_extensions() {
        assert_eq!(photo_format_tag(Path::new("a.DNG")), Some("DNG"));
        assert_eq!(photo_format_tag(Path::new("b.cr3")), Some("RAW"));
        assert_eq!(photo_format_tag(Path::new("c.ARW")), Some("RAW"));
        assert_eq!(photo_format_tag(Path::new("d.tiff")), Some("TIFF"));
        assert_eq!(photo_format_tag(Path::new("e.JPG")), Some("JPG"));
        assert_eq!(photo_format_tag(Path::new("f.png")), Some("PNG"));
        assert_eq!(photo_format_tag(Path::new("g.RAF")), Some("RAW"));
        assert_eq!(photo_format_tag(Path::new("notes.txt")), None);
        assert_eq!(photo_format_tag(Path::new("a.dng.spektrum")), None);
    }

    #[test]
    fn scans_directories_before_photos_and_detects_sidecars() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("spektrum-browser-test-{unique}"));
        fs::create_dir_all(root.join("Roll_02")).unwrap();
        fs::create_dir_all(root.join("roll_01")).unwrap();
        fs::create_dir_all(root.join(".hidden_dir")).unwrap();
        fs::write(root.join(".hidden.jpg"), b"").unwrap();
        fs::write(root.join("readme.txt"), b"").unwrap();
        fs::write(root.join("IMG_002.ARW"), b"").unwrap();
        fs::write(root.join("IMG_001.dng"), b"").unwrap();
        fs::write(root.join("IMG_001.dng.spektrum"), b"").unwrap();

        let entries = scan_directory(&root).unwrap();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(entries.len(), 4);
        assert!(entries[0].is_dir && entries[0].name.as_ref() == "roll_01");
        assert!(entries[1].is_dir && entries[1].name.as_ref() == "Roll_02");
        assert!(!entries[2].is_dir && entries[2].name.as_ref() == "IMG_001.dng");
        assert_eq!(entries[2].format_tag, Some("DNG"));
        assert!(entries[2].has_sidecar);
        assert!(!entries[3].is_dir && entries[3].name.as_ref() == "IMG_002.ARW");
        assert_eq!(entries[3].format_tag, Some("RAW"));
        assert!(!entries[3].has_sidecar);
    }
}
