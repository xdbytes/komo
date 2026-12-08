//! 预设管理（UX-04，D-36 第 6 条，AGENTS.md 底线 4）：
//! 整份保存、读取、重命名、删除 `<用户目录>/Presets/<名称>.spektrum`，复用引擎
//! `edit::to_toml` / `edit::from_toml`。

use std::fmt;
use std::fs;
use std::io;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use rust_i18n::t;
use spektrum_core::edit::{self, EditState, FileError};

use crate::sidecar::{user_dir, write_user_file};

/// 预设目录名（位于用户目录下）。
const PRESETS_DIR: &str = "Presets";

/// 预设文件扩展名（与参数附属文件一致）。
const EXTENSION: &str = "spektrum";

/// 预设名称最大字符数。
const MAX_NAME_CHARS: usize = 80;

/// 程序版本（写进预设文件的 `app` 字段）。
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 一条已保存的预设。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetEntry {
    pub name: String,
    pub path: PathBuf,
}

/// 预设读写出错。
#[derive(Debug)]
pub enum PresetError {
    EmptyName,
    InvalidName(String),
    TooLong,
    AlreadyExists(String),
    NotFound(String),
    NewerFormat { name: String, found: i64 },
    InvalidFile { name: String, error: Box<FileError> },
    Io { path: PathBuf, error: io::Error },
}

impl fmt::Display for PresetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::EmptyName => t!("preset_error.empty_name"),
            Self::InvalidName(name) => t!("preset_error.invalid_name", name = name),
            Self::TooLong => t!("preset_error.too_long", max = MAX_NAME_CHARS),
            Self::AlreadyExists(name) => t!("preset_error.already_exists", name = name),
            Self::NotFound(name) => t!("preset_error.not_found", name = name),
            Self::NewerFormat { name, found } => t!(
                "preset_error.newer",
                name = name,
                found = found,
                supported = edit::FORMAT_VERSION
            ),
            Self::InvalidFile { name, error } => {
                t!("preset_error.invalid_file", name = name, detail = error)
            }
            Self::Io { path, error } => {
                t!("preset_error.io", path = path.display(), detail = error)
            }
        };
        f.write_str(&text)
    }
}

impl std::error::Error for PresetError {}

/// 预设存储目录（`<用户目录>/Presets`）。
#[derive(Clone, Debug)]
pub struct PresetStore {
    dir: PathBuf,
}

impl PresetStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// 本机用户目录下的默认预设目录；拿不到用户目录时返回 `None`。
    pub fn default_store() -> Option<Self> {
        user_dir().map(|dir| Self::new(dir.join(PRESETS_DIR)))
    }

    /// 校验并规范化预设名（去掉首尾空白，拒绝路径分隔符和跨平台非法字符）。
    pub fn validate_name(raw: &str) -> Result<String, PresetError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(PresetError::EmptyName);
        }
        if trimmed.chars().count() > MAX_NAME_CHARS {
            return Err(PresetError::TooLong);
        }
        if matches!(trimmed, "." | "..")
            || trimmed.ends_with('.')
            || trimmed.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
        {
            return Err(PresetError::InvalidName(trimmed.to_string()));
        }
        Ok(trimmed.to_string())
    }

    /// 列出目录内全部 `.spektrum` 预设，按名称不区分大小写排序。
    pub fn list(&self) -> Vec<PresetEntry> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut presets: Vec<PresetEntry> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_file() {
                    return None;
                }
                if path.extension().and_then(|e| e.to_str()) != Some(EXTENSION) {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_string();
                if name.is_empty() {
                    return None;
                }
                Some(PresetEntry { name, path })
            })
            .collect();
        presets.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        presets
    }

    pub fn exists(&self, raw_name: &str) -> bool {
        Self::validate_name(raw_name)
            .ok()
            .is_some_and(|name| self.file_path(&name).is_file())
    }

    /// 读取一条预设。
    pub fn load(&self, raw_name: &str) -> Result<EditState, PresetError> {
        let name = Self::validate_name(raw_name)?;
        let path = self.file_path(&name);
        if !path.is_file() {
            return Err(PresetError::NotFound(name));
        }
        let text = fs::read_to_string(&path).map_err(|error| PresetError::Io {
            path: path.clone(),
            error,
        })?;
        let loaded = edit::from_toml(&text).map_err(|error| match error {
            FileError::NewerFormat { found } => PresetError::NewerFormat {
                name: name.clone(),
                found,
            },
            error => PresetError::InvalidFile {
                name: name.clone(),
                error: Box::new(error),
            },
        })?;
        Ok(loaded.state)
    }

    /// 保存整份编辑状态为预设（自动剥离单张照片的 `base_exposure` 测光基准，仅保留相对 `exposure`）。
    /// `overwrite = false` 时若同名预设已存在则报错。
    pub fn save(
        &self,
        raw_name: &str,
        state: &EditState,
        overwrite: bool,
    ) -> Result<PathBuf, PresetError> {
        let name = Self::validate_name(raw_name)?;
        let path = self.file_path(&name);
        if !overwrite && path.exists() {
            return Err(PresetError::AlreadyExists(name));
        }
        let mut preset_state = state.clone();
        preset_state.film.base_exposure = 0.0;
        let text = edit::to_toml(&preset_state, APP_VERSION).map_err(|error| PresetError::Io {
            path: path.clone(),
            error: io::Error::new(io::ErrorKind::InvalidData, error),
        })?;
        write_user_file(&path, &text).map_err(|error| PresetError::Io {
            path: path.clone(),
            error,
        })?;
        Ok(path)
    }

    /// 重命名预设。
    #[allow(dead_code)]
    pub fn rename(&self, old_raw: &str, new_raw: &str) -> Result<PathBuf, PresetError> {
        let old_name = Self::validate_name(old_raw)?;
        let new_name = Self::validate_name(new_raw)?;
        let old_path = self.file_path(&old_name);
        if !old_path.is_file() {
            return Err(PresetError::NotFound(old_name));
        }
        let new_path = self.file_path(&new_name);
        if old_name != new_name && new_path.exists() {
            return Err(PresetError::AlreadyExists(new_name));
        }
        fs::rename(&old_path, &new_path).map_err(|error| PresetError::Io {
            path: new_path.clone(),
            error,
        })?;
        Ok(new_path)
    }

    /// 删除预设文件。
    pub fn delete(&self, raw_name: &str) -> Result<(), PresetError> {
        let name = Self::validate_name(raw_name)?;
        let path = self.file_path(&name);
        if !path.is_file() {
            return Err(PresetError::NotFound(name));
        }
        fs::remove_file(&path).map_err(|error| PresetError::Io { path, error })
    }

    fn file_path(&self, validated_name: &str) -> PathBuf {
        self.dir.join(format!("{validated_name}.{EXTENSION}"))
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use spektrum_core::edit::EditState;

    use super::{PresetError, PresetStore};

    fn temp_store() -> PresetStore {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir: PathBuf =
            std::env::temp_dir().join(format!("spektrum-presets-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        PresetStore::new(dir)
    }

    #[test]
    fn save_list_load_rename_delete_round_trip() {
        let store = temp_store();
        assert!(store.list().is_empty());

        let mut state = EditState::default();
        state.film.stock = "kodak-gold-200".into();
        state.film.exposure = 0.75;
        state.print.paper = "kodak-vision-2383".into();
        state.print.yellow = -12.0;

        store.save("暖调电影", &state, false).unwrap();
        store
            .save("Alpha Look", &EditState::default(), false)
            .unwrap();

        let entries = store.list();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alpha Look", "暖调电影"]
        );

        let loaded = store.load("暖调电影").unwrap();
        assert_eq!(loaded, state);

        // 不允许覆盖时拒绝同名
        assert!(matches!(
            store.save("暖调电影", &state, false),
            Err(PresetError::AlreadyExists(_))
        ));
        // 允许覆盖时成功
        let mut updated = state.clone();
        updated.print.cyan = 5.0;
        store.save("暖调电影", &updated, true).unwrap();
        assert_eq!(store.load("暖调电影").unwrap(), updated);

        // 重命名
        store.rename("暖调电影", "电影 2383").unwrap();
        assert!(!store.exists("暖调电影"));
        assert!(store.exists("电影 2383"));
        assert_eq!(store.load("电影 2383").unwrap(), updated);

        // 删除
        store.delete("电影 2383").unwrap();
        assert!(!store.exists("电影 2383"));
        assert!(matches!(
            store.delete("电影 2383"),
            Err(PresetError::NotFound(_))
        ));

        let _ = fs::remove_dir_all(store.dir());
    }

    /// 第 8 版的旧预设（带场景光源、DIR 和倍率制光晕）经引擎迁移读进来，另存时写成第 9 版（D-43）。
    #[test]
    fn loads_format_8_preset_and_saves_format_9() {
        let store = temp_store();
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(
            store.dir().join("旧预设.spektrum"),
            "format = 8\napp = \"0.1.0\"\n\n[film]\nstock = \"kodak-portra-400\"\nlight = \"3200K\"\n\
             exposure = 0.5\nhalation = 2.0\ndir = 0.5\ngrain = 1.5\n\n[print]\nyellow = -5.0\n",
        )
        .unwrap();
        let mut state = store.load("旧预设").unwrap();
        assert_eq!(state.film.halation, 50.0);
        assert_eq!(state.film.grain, 1.5);
        assert_eq!(state.film.temperature, 0.0);
        assert_eq!(state.tone, Default::default());
        assert_eq!(state.print.yellow, -5.0);

        state.film.base_exposure = 1.75;
        state.film.temperature = 40.0;
        state.tone.highlights = -30.0;
        store.save("旧预设", &state, true).unwrap();
        let text = fs::read_to_string(store.dir().join("旧预设.spektrum")).unwrap();
        assert!(
            text.starts_with(&format!("format = {}\n", super::edit::FORMAT_VERSION)),
            "{text}"
        );
        assert!(
            !text.contains("\nlight =") && !text.contains("\ndir ="),
            "{text}"
        );
        // 预设保存时剥离单张照片的测光基准 `base_exposure`，仅保留相对 `exposure`。
        let mut expected = state;
        expected.film.base_exposure = 0.0;
        assert_eq!(store.load("旧预设").unwrap(), expected);

        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn rejects_invalid_names_and_corrupt_or_newer_files() {
        let store = temp_store();
        for bad in ["", "   ", ".", "..", "a/b", "a\\b", "bad:name", "trail."] {
            assert!(
                PresetStore::validate_name(bad).is_err(),
                "应拒绝非法名称：{bad:?}"
            );
        }
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("future.spektrum"), "format = 999\n").unwrap();
        assert!(matches!(
            store.load("future"),
            Err(PresetError::NewerFormat { found: 999, .. })
        ));
        fs::write(store.dir().join("broken.spektrum"), "not valid toml ====").unwrap();
        assert!(matches!(
            store.load("broken"),
            Err(PresetError::InvalidFile { .. })
        ));

        let _ = fs::remove_dir_all(store.dir());
    }
}
