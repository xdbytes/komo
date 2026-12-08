//! 底部纯粹横向照片条数据模型：扫描目录中的受支持照片（不混排子文件夹）、
//! 支持多选/拖入照片队列、按名称（自然序）或修改时间排序、合并同名 RAW+JPG 并标出 `.spektrum` 附属参数。

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gpui_kit::SharedString;

/// 照片条排序方式（与 Web 端保持一致）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilmstripSort {
    #[default]
    Name,
    Time,
}

impl FilmstripSort {
    pub fn toggle(self) -> Self {
        match self {
            Self::Name => Self::Time,
            Self::Time => Self::Name,
        }
    }
}

/// 照片条中的单张照片条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub path: PathBuf,
    pub name: SharedString,
    /// 受支持照片的简短格式徽标（`DNG` / `RAW` / `TIFF` / `JPG` / `PNG`，macOS 另含 `HEIC`）。
    pub format_tag: &'static str,
    /// 是否为 RAW / DNG 格式（用于合并同名 RAW+JPG 时优先保留 RAW）。
    pub is_raw: bool,
    /// 去扩展名后的小写主文件名（用于同目录 RAW+JPG 配对去重）。
    pub stem_lower: String,
    /// 文件修改时间（毫秒时间戳，用于按时间排序）。
    pub modified_ms: u64,
    /// 同目录下是否已存在 `<完整文件名>.spektrum` 参数附属文件。
    pub has_sidecar: bool,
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
        #[cfg(target_os = "macos")]
        "heic" | "heif" => Some("HEIC"),
        _ => None,
    }
}

pub fn is_raw_tag(tag: &str) -> bool {
    matches!(tag, "DNG" | "RAW")
}

/// 文件夹用于界面页头的短名称（根目录时显示完整路径）。
pub fn folder_display_name(path: &Path) -> SharedString {
    path.file_name()
        .map(|name| SharedString::from(name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| SharedString::from(path.display().to_string()))
}

fn file_modified_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn stem_lowercase(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// 大小写不敏感的自然序比较（如 `IMG_2.ARW` 排在 `IMG_10.ARW` 前，与 Web 端 `localeCompare(..., numeric: true)` 一致）。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut a_num = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        a_num.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut b_num = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        b_num.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let a_trim = a_num.trim_start_matches('0');
                let b_trim = b_num.trim_start_matches('0');
                let cmp = a_trim
                    .len()
                    .cmp(&b_trim.len())
                    .then_with(|| a_trim.cmp(b_trim))
                    .then_with(|| a_num.len().cmp(&b_num.len()));
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(ac), Some(bc)) => {
                let cmp = ac
                    .to_lowercase()
                    .cmp(bc.to_lowercase())
                    .then_with(|| ac.cmp(&bc));
                if cmp != Ordering::Equal {
                    return cmp;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// 扫描目录中的受支持照片（忽略 `.` 开头隐藏文件与子文件夹，底部照片条只呈现纯粹照片列表）。
///
/// 通过单次遍历先记录同目录中的 `.spektrum` 附属文件名，避免对每张照片额外执行 `stat`。
pub fn scan_directory(dir: &Path) -> io::Result<Vec<BrowserEntry>> {
    let mut entries: Vec<BrowserEntry> = Vec::new();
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
        if !meta.is_file() {
            continue;
        }
        if let Some(stem) = name.strip_suffix(".spektrum") {
            sidecar_targets.insert(stem.to_owned());
        } else if let Some(tag) = photo_format_tag(&path) {
            entries.push(BrowserEntry {
                is_raw: is_raw_tag(tag),
                stem_lower: stem_lowercase(&path),
                modified_ms: file_modified_ms(&meta),
                path,
                name: SharedString::from(name),
                format_tag: tag,
                has_sidecar: false,
            });
        }
    }

    for entry in &mut entries {
        if sidecar_targets.contains(entry.name.as_ref()) {
            entry.has_sidecar = true;
        }
    }
    entries.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(entries)
}

/// 从用户多选或拖入的文件路径构建照片条条目（自动过滤不支持的扩展名并检测同目录 `.spektrum`）。
pub fn entries_from_paths(paths: &[PathBuf]) -> Vec<BrowserEntry> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut entries = Vec::new();
    for path in paths {
        if !seen.insert(path.clone()) || !path.is_file() {
            continue;
        }
        let Some(tag) = photo_format_tag(path) else {
            continue;
        };
        let Some(name_os) = path.file_name() else {
            continue;
        };
        let name = name_os.to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let modified_ms = fs::metadata(path)
            .map(|m| file_modified_ms(&m))
            .unwrap_or(0);
        let mut sidecar_name = path.as_os_str().to_os_string();
        sidecar_name.push(".spektrum");
        let has_sidecar = PathBuf::from(sidecar_name).is_file();
        entries.push(BrowserEntry {
            is_raw: is_raw_tag(tag),
            stem_lower: stem_lowercase(path),
            modified_ms,
            path: path.clone(),
            name: SharedString::from(name),
            format_tag: tag,
            has_sidecar,
        });
    }
    entries
}

/// 计算当前应展示的照片条目索引列表：
/// - `dedup_raw_jpg = true` 时，若同一目录下存在与某 JPG / HEIC 同主文件名的 RAW/DNG，自动隐藏该 JPG / HEIC、优先保留 RAW；
/// - 按 `sort`（名称自然序 / 修改时间升序）排序。
pub fn visible_entry_indices(
    entries: &[BrowserEntry],
    sort: FilmstripSort,
    dedup_raw_jpg: bool,
) -> Vec<usize> {
    let raw_keys: HashSet<(Option<&Path>, &str)> = if dedup_raw_jpg {
        entries
            .iter()
            .filter(|e| e.is_raw)
            .map(|e| (e.path.parent(), e.stem_lower.as_str()))
            .collect()
    } else {
        HashSet::new()
    };

    let mut indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            if dedup_raw_jpg && matches!(e.format_tag, "JPG" | "HEIC") {
                !raw_keys.contains(&(e.path.parent(), e.stem_lower.as_str()))
            } else {
                true
            }
        })
        .map(|(idx, _)| idx)
        .collect();

    indices.sort_by(|&ia, &ib| {
        let a = &entries[ia];
        let b = &entries[ib];
        match sort {
            FilmstripSort::Name => natural_cmp(&a.name, &b.name),
            FilmstripSort::Time => a
                .modified_ms
                .cmp(&b.modified_ms)
                .then_with(|| natural_cmp(&a.name, &b.name)),
        }
    });
    indices
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        FilmstripSort, natural_cmp, photo_format_tag, scan_directory, visible_entry_indices,
    };

    #[test]
    fn recognizes_supported_photo_extensions() {
        assert_eq!(photo_format_tag(Path::new("a.DNG")), Some("DNG"));
        assert_eq!(photo_format_tag(Path::new("b.cr3")), Some("RAW"));
        assert_eq!(photo_format_tag(Path::new("c.ARW")), Some("RAW"));
        assert_eq!(photo_format_tag(Path::new("d.tiff")), Some("TIFF"));
        assert_eq!(photo_format_tag(Path::new("e.JPG")), Some("JPG"));
        assert_eq!(photo_format_tag(Path::new("f.png")), Some("PNG"));
        assert_eq!(photo_format_tag(Path::new("g.RAF")), Some("RAW"));
        #[cfg(target_os = "macos")]
        {
            assert_eq!(photo_format_tag(Path::new("h.HEIC")), Some("HEIC"));
            assert_eq!(photo_format_tag(Path::new("i.heif")), Some("HEIC"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(photo_format_tag(Path::new("h.HEIC")), None);
            assert_eq!(photo_format_tag(Path::new("i.heif")), None);
        }
        assert_eq!(photo_format_tag(Path::new("notes.txt")), None);
        assert_eq!(photo_format_tag(Path::new("a.dng.spektrum")), None);
    }

    #[test]
    fn scans_only_photos_in_natural_order_and_dedups_raw_jpg() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("spektrum-browser-test-{unique}"));
        fs::create_dir_all(root.join("SubFolder")).unwrap();
        fs::write(root.join(".hidden.jpg"), b"").unwrap();
        fs::write(root.join("readme.txt"), b"").unwrap();
        fs::write(root.join("IMG_10.ARW"), b"").unwrap();
        fs::write(root.join("IMG_2.ARW"), b"").unwrap();
        fs::write(root.join("IMG_2.JPG"), b"").unwrap();
        fs::write(root.join("IMG_2.ARW.spektrum"), b"").unwrap();
        fs::write(root.join("IMG_3.JPG"), b"").unwrap();

        let entries = scan_directory(&root).unwrap();
        let _ = fs::remove_dir_all(&root);

        // 不含子文件夹，按自然序排列（IMG_2 在 IMG_10 之前）。
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].name.as_ref(), "IMG_2.ARW");
        assert!(entries[0].has_sidecar);
        assert_eq!(entries[1].name.as_ref(), "IMG_2.JPG");
        assert_eq!(entries[2].name.as_ref(), "IMG_3.JPG");
        assert_eq!(entries[3].name.as_ref(), "IMG_10.ARW");

        // 合并同名 RAW+JPG：隐藏 IMG_2.JPG，保留独立的 IMG_3.JPG。
        let deduped = visible_entry_indices(&entries, FilmstripSort::Name, true);
        let names: Vec<&str> = deduped.iter().map(|&i| entries[i].name.as_ref()).collect();
        assert_eq!(names, vec!["IMG_2.ARW", "IMG_3.JPG", "IMG_10.ARW"]);

        // 关闭去重时全部显示。
        let all = visible_entry_indices(&entries, FilmstripSort::Name, false);
        assert_eq!(all.len(), 4);
        assert_eq!(
            natural_cmp("IMG_2.ARW", "IMG_10.ARW"),
            std::cmp::Ordering::Less
        );

        #[cfg(target_os = "macos")]
        {
            let root2 = std::env::temp_dir().join(format!("spektrum-browser-heic-{unique}"));
            fs::create_dir_all(&root2).unwrap();
            fs::write(root2.join("IMG_100.DNG"), b"").unwrap();
            fs::write(root2.join("IMG_100.HEIC"), b"").unwrap();
            fs::write(root2.join("IMG_101.HEIC"), b"").unwrap();
            let heic_entries = scan_directory(&root2).unwrap();
            let _ = fs::remove_dir_all(&root2);
            assert_eq!(heic_entries.len(), 3);
            let deduped = visible_entry_indices(&heic_entries, FilmstripSort::Name, true);
            let names: Vec<&str> = deduped
                .iter()
                .map(|&i| heic_entries[i].name.as_ref())
                .collect();
            assert_eq!(names, vec!["IMG_100.DNG", "IMG_101.HEIC"]);
        }
    }
}
