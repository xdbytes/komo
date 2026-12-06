//! 参数附属文件（UX-07）：一张照片的编辑状态自动存成 TOML 文本，不改原图。
//!
//! - 存在照片旁边：照片的完整文件名后面加 `.spektrum`，例如 `IMG_0001.tif.spektrum`。照片挪到哪里，
//!   参数跟到哪里。
//! - 照片所在位置写不进去时，存到用户目录（AGENTS.md 底线 4）：
//!   `<用户目录>/Sidecars/<照片文件名>.<照片绝对路径的 16 位哈希>.spektrum`（2026-11-22 定，D-18）。
//!   用户目录：macOS `~/Library/Application Support/Spektrum`，Windows `%LocalAppData%\Spektrum`，
//!   Linux `$XDG_DATA_HOME/spektrum`（没设时是 `~/.local/share/spektrum`）。
//! - 读的顺序：先找照片旁边，再找用户目录；两处都有时取最近改过的那个（照片旁边的写不进去以后，
//!   新的参数在用户目录里）。
//! - 文件内容由引擎的 `edit::to_toml`、`edit::from_toml` 读写。读不了的文件（格式比本程序新、
//!   内容坏了、没权限读）不覆盖：这张照片这次的修改不保存，由界面说明（架构第 3 节“编辑状态”）。
//! - 写的时候先写临时文件再改名，写到一半断电也不会留下半个文件。

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rust_i18n::t;
use spektrum_core::edit::{self, EditState, FileError};

/// 附属文件的扩展名。
const EXTENSION: &str = "spektrum";

/// 用户目录里放附属文件的子目录。
const FALLBACK_DIR: &str = "Sidecars";

/// 写进文件的程序版本（`edit::to_toml` 的 `app`）。
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 一张照片的附属文件：在哪、下次往哪写。
#[derive(Clone, Debug)]
pub struct Sidecar {
    /// 照片旁边的那个。
    beside: PathBuf,
    /// 用户目录里的那个；拿不到用户目录时为 `None`。
    fallback: Option<PathBuf>,
    target: Target,
}

/// 下次往哪写。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// 照片旁边（写不进去时自动改到用户目录）。
    Beside,
    /// 用户目录。
    Fallback,
    /// 不写：读到的文件读不了，不能覆盖它。
    Locked,
}

/// 读附属文件出的错。出了错，这个文件就不会被覆盖。
#[derive(Debug)]
pub enum LoadError {
    /// 文件来自更新版本的 Spektrum（格式版本比本程序新）。
    Newer { path: PathBuf, found: i64 },
    /// 内容不对（不是合法的 TOML、认不得的参数、值超出范围……）。
    Invalid {
        path: PathBuf,
        error: Box<FileError>,
    },
    /// 读文件出错。
    Io { path: PathBuf, error: io::Error },
}

/// 写附属文件出的错（照片旁边和用户目录都写不进去）。
#[derive(Debug)]
pub struct SaveError {
    pub path: PathBuf,
    pub error: io::Error,
}

impl Sidecar {
    /// 照片 `photo` 的附属文件。`user_dir` 是用户目录（见本模块开头），拿不到时为 `None`，
    /// 这时照片旁边写不进去就存不下来。
    pub fn new(photo: &Path, user_dir: Option<&Path>) -> Self {
        let photo = fs::canonicalize(photo).unwrap_or_else(|_| photo.to_path_buf());
        let file_name = photo
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut beside = photo.clone().into_os_string();
        beside.push(".");
        beside.push(EXTENSION);
        let fallback = user_dir.map(|dir| {
            dir.join(FALLBACK_DIR).join(format!(
                "{file_name}.{:016x}.{EXTENSION}",
                fnv1a64(photo.to_string_lossy().as_bytes())
            ))
        });
        Self {
            beside: beside.into(),
            fallback,
            target: Target::Beside,
        }
    }

    /// 照片 `photo` 的附属文件，用户目录取本机的（[`user_dir`]）。
    pub fn for_photo(photo: &Path) -> Self {
        Self::new(photo, user_dir().as_deref())
    }

    /// 照片旁边那个附属文件的路径。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn beside(&self) -> &Path {
        &self.beside
    }

    /// 用户目录里那个附属文件的路径。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn fallback(&self) -> Option<&Path> {
        self.fallback.as_deref()
    }

    pub fn target(&self) -> Target {
        self.target
    }

    /// 读参数：先找照片旁边，再找用户目录，两处都有时取最近改过的。都没有时返回 `Ok(None)`。
    /// 读到哪个，以后就往哪写；出错时以后都不写（[`Target::Locked`]）。
    pub fn load(&mut self) -> Result<Option<EditState>, LoadError> {
        let beside = modified(&self.beside);
        let fallback = self.fallback.as_deref().and_then(modified);
        let (path, target) = match (beside, fallback) {
            (None, None) => {
                self.target = Target::Beside;
                return Ok(None);
            }
            (Some(_), None) => (self.beside.clone(), Target::Beside),
            (None, Some(_)) => (
                self.fallback.clone().expect("有修改时间就有路径"),
                Target::Fallback,
            ),
            (Some(beside), Some(fallback)) if fallback > beside => (
                self.fallback.clone().expect("有修改时间就有路径"),
                Target::Fallback,
            ),
            (Some(_), Some(_)) => (self.beside.clone(), Target::Beside),
        };
        self.target = Target::Locked;
        let text = fs::read_to_string(&path).map_err(|error| LoadError::Io {
            path: path.clone(),
            error,
        })?;
        let loaded = edit::from_toml(&text).map_err(|error| match error {
            FileError::NewerFormat { found } => LoadError::Newer {
                path: path.clone(),
                found,
            },
            error => LoadError::Invalid {
                path: path.clone(),
                error: Box::new(error),
            },
        })?;
        self.target = target;
        Ok(Some(loaded.state))
    }

    /// 存参数。照片旁边写不进去时改存用户目录，以后也一直存那里。返回写到了哪里；
    /// [`Target::Locked`] 时什么也不写，返回 `Ok(None)`。
    pub fn save(&mut self, state: &EditState) -> Result<Option<&Path>, SaveError> {
        let text = edit::to_toml(state, APP_VERSION).map_err(|error| SaveError {
            path: self.beside.clone(),
            error: io::Error::new(io::ErrorKind::InvalidData, error),
        })?;
        match self.target {
            Target::Locked => return Ok(None),
            Target::Beside => match write_atomically(&self.beside, &text) {
                Ok(()) => return Ok(Some(&self.beside)),
                Err(error) => {
                    log::info!(
                        "照片旁边写不进参数文件（{}: {error}），改存用户目录",
                        self.beside.display()
                    );
                    if self.fallback.is_none() {
                        return Err(SaveError {
                            path: self.beside.clone(),
                            error,
                        });
                    }
                    self.target = Target::Fallback;
                }
            },
            Target::Fallback => {}
        }
        let fallback = self.fallback.as_ref().expect("Fallback 只在有用户目录时设");
        match write_user_file(fallback, &text) {
            Ok(()) => Ok(Some(fallback)),
            Err(error) => Err(SaveError {
                path: fallback.clone(),
                error,
            }),
        }
    }
}

/// 本机的用户目录（见本模块开头）；拿不到时返回 `None`。
pub fn user_dir() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(target_os = "macos") {
        env("HOME").map(|home| PathBuf::from(home).join("Library/Application Support/Spektrum"))
    } else if cfg!(windows) {
        env("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Spektrum"))
    } else {
        env("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| env("HOME").map(|home| PathBuf::from(home).join(".local/share")))
            .map(|dir| dir.join("spektrum"))
    }
}

/// 文件存在时返回它的修改时间（拿不到修改时间时按最早算）。
fn modified(path: &Path) -> Option<std::time::SystemTime> {
    let metadata = fs::metadata(path).ok()?;
    metadata.is_file().then(|| {
        metadata
            .modified()
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    })
}

/// 写用户目录里的文件（设置、最近打开、预设、附属文件的退路）：目录还不存在时先建好，再原子写入。
/// 照片旁边的附属文件不用它：照片所在的目录被移走时不该重新建出来。
pub(crate) fn write_user_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    write_atomically(path, text)
}

/// 先写 `<文件名>.tmp`，再改名成 `path`（同一目录里改名是原子的，Windows 上也会替换已有文件）。
fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let result = fs::write(&temporary, text).and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// 64 位 FNV-1a。用户目录里的文件名要在不同版本、不同平台的程序之间保持不变，
/// 所以不用标准库的 `DefaultHasher`（它的算法不保证稳定）。
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// 界面上显示的说明（UX-08，`locales/app.yml` 的 `sidecar`），是完整的句子。
/// 引擎读文件的出错细节（`FileError`）和系统的出错细节原样附在里面。
impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Newer { path, found } => t!(
                "sidecar.newer",
                file = file_name(path),
                found = found,
                supported = edit::FORMAT_VERSION
            ),
            Self::Invalid { path, error } => {
                t!("sidecar.unreadable", file = file_name(path), detail = error)
            }
            Self::Io { path, error } => {
                t!("sidecar.unreadable", file = file_name(path), detail = error)
            }
        };
        f.write_str(&text)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = t!(
            "sidecar.unwritable",
            path = self.path.display(),
            detail = self.error
        );
        f.write_str(&text)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests;
