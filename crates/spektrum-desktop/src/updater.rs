//! 桌面端自动更新（Velopack，PRV-01、D-08）。
//!
//! - 更新源固定指向 GitHub Releases（`https://github.com/xdbytes/spektrum`），走 Velopack 官方
//!   `GithubSource`（支持跨版本 Delta 增量更新、自动区分预发布与正式通道、不附带任何统计参数）；
//! - 启动时在 `main()` 最开头调用 [`init_runtime`] 处理 Velopack 生命周期钩子；
//! - 所有联网检查与下载都在独立后台线程运行，绝不阻塞预览与界面主线程；
//! - 设置里关闭「自动检查更新」后，启动期零网络请求（PRV-01）。

use std::sync::{Arc, Mutex};
use std::thread;

use gpui_kit::Global;
use velopack::sources::{GithubSource, NoneSource};
use velopack::{Error as VelopackError, UpdateCheck, UpdateInfo, UpdateManager, VelopackAsset};

/// 官方 GitHub 仓库地址（Velopack `GithubSource` 更新源）。
pub const GITHUB_REPO_URL: &str = "https://github.com/xdbytes/spektrum";

/// 当前应用是否属于预发布版本（版本号包含 `-`，如 `0.2.0-beta.1`）。
/// 预发布版允许接收后续预发布与正式版；正式版仅接收正式 Release。
pub fn is_prerelease_build() -> bool {
    env!("CARGO_PKG_VERSION").contains('-')
}

/// 在 `main()` 最开头调用，交由 Velopack 处理安装、升级、卸载与重启激活钩子。
/// 基准测试模式（`--bench`）跳过，避免干扰测量参数。
pub fn init_runtime() {
    if std::env::args().any(|arg| arg == "--bench") {
        return;
    }
    velopack::VelopackApp::build().run();
}

/// 自动更新状态快照（供设置页与顶栏提示灯读取）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    /// 开发模式（`cargo run`）或未通过 Velopack 打包体运行。
    NotInstalled,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    Downloading {
        version: String,
        progress: u8,
    },
    ReadyToRestart {
        version: String,
    },
    Failed(String),
}

impl UpdateState {
    /// 是否存在待下载、正在下载或待重启安装的新版本（用于顶栏更新按钮与设置页高亮）。
    pub fn has_actionable_update(&self) -> bool {
        matches!(
            self,
            Self::Available { .. } | Self::Downloading { .. } | Self::ReadyToRestart { .. }
        )
    }
}

#[derive(Default)]
struct UpdaterRuntime {
    state: UpdateState,
    pending_info: Option<UpdateInfo>,
    pending_restart: Option<VelopackAsset>,
    /// 用户已在确认更新弹窗点击确认：下载完成时自动重启并安装。
    auto_apply_after_download: bool,
}

struct UpdaterInner {
    runtime: Mutex<UpdaterRuntime>,
    notify_tx: async_channel::Sender<()>,
}

/// 桌面端全局更新控制器句柄。
#[derive(Clone)]
pub struct Updater {
    inner: Arc<UpdaterInner>,
}

impl Global for Updater {}

impl Updater {
    /// 创建更新控制器，并返回供界面线程监听状态变化的接收端。
    pub fn new() -> (Self, async_channel::Receiver<()>) {
        let (notify_tx, notify_rx) = async_channel::bounded(16);
        let updater = Self {
            inner: Arc::new(UpdaterInner {
                runtime: Mutex::new(UpdaterRuntime::default()),
                notify_tx,
            }),
        };
        (updater, notify_rx)
    }

    /// 读取当前更新状态快照。
    pub fn state(&self) -> UpdateState {
        self.inner
            .runtime
            .lock()
            .expect("updater lock")
            .state
            .clone()
    }

    /// 是否发现新版本或正在更新。
    #[cfg(test)]
    pub fn has_actionable_update(&self) -> bool {
        self.inner
            .runtime
            .lock()
            .expect("updater lock")
            .state
            .has_actionable_update()
    }

    fn set_state(&self, state: UpdateState) {
        {
            let mut rt = self.inner.runtime.lock().expect("updater lock");
            if rt.state == state {
                return;
            }
            rt.state = state;
        }
        let _ = self.inner.notify_tx.try_send(());
    }

    /// 在后台线程检查 GitHub Releases 是否有新版本。
    /// - `silent = true` 用于启动期自动检查：开发态、已是最新或网络异常时保持 `Idle`，不打扰用户；
    /// - `auto_download = true` 时，检测到新版本后立即在后台静默下载，完成后进入 `ReadyToRestart`
    ///   由用户点击触发安装。
    pub fn check_for_updates(&self, silent: bool, auto_download: bool) {
        {
            let mut rt = self.inner.runtime.lock().expect("updater lock");
            if matches!(
                rt.state,
                UpdateState::Checking
                    | UpdateState::Downloading { .. }
                    | UpdateState::ReadyToRestart { .. }
            ) {
                return;
            }
            if !silent {
                rt.state = UpdateState::Checking;
            }
        }
        if !silent {
            let _ = self.inner.notify_tx.try_send(());
        }

        let this = self.clone();
        let spawn = thread::Builder::new()
            .name("spektrum-updater-check".into())
            .spawn(move || this.run_check(silent, auto_download));
        if let Err(error) = spawn {
            log::warn!("启动更新检查线程失败：{error}");
            if !silent {
                self.set_state(UpdateState::Failed(error.to_string()));
            }
        }
    }

    fn run_check(&self, silent: bool, auto_download: bool) {
        let source = GithubSource::new(GITHUB_REPO_URL, None, is_prerelease_build());
        let manager = match UpdateManager::new(source, None, None) {
            Ok(manager) => manager,
            Err(VelopackError::NotInstalled(_)) => {
                if !silent {
                    self.set_state(UpdateState::NotInstalled);
                }
                return;
            }
            Err(error) => {
                log::warn!("初始化 Velopack 更新管理器失败：{error}");
                if !silent {
                    self.set_state(UpdateState::Failed(error.to_string()));
                }
                return;
            }
        };

        // 如果之前已经下载好等待重启的包，直接提示重启安装。
        if let Some(asset) = manager.get_update_pending_restart() {
            let version = asset.Version.clone();
            {
                let mut rt = self.inner.runtime.lock().expect("updater lock");
                rt.pending_restart = Some(asset);
                rt.state = UpdateState::ReadyToRestart { version };
            }
            let _ = self.inner.notify_tx.try_send(());
            return;
        }

        match manager.check_for_updates() {
            Ok(UpdateCheck::UpdateAvailable(info)) => {
                let info = *info;
                let version = info.TargetFullRelease.Version.clone();
                log::info!("发现 Spektrum 新版本：v{version}");
                if auto_download {
                    {
                        let mut rt = self.inner.runtime.lock().expect("updater lock");
                        rt.pending_info = Some(info.clone());
                        rt.state = UpdateState::Downloading {
                            version,
                            progress: 0,
                        };
                    }
                    let _ = self.inner.notify_tx.try_send(());
                    self.run_download(info, silent);
                } else {
                    {
                        let mut rt = self.inner.runtime.lock().expect("updater lock");
                        rt.pending_info = Some(info);
                        rt.state = UpdateState::Available { version };
                    }
                    let _ = self.inner.notify_tx.try_send(());
                }
            }
            Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => {
                if !silent {
                    self.set_state(UpdateState::UpToDate);
                }
            }
            Err(error) => {
                log::warn!("检查更新失败：{error}");
                if !silent {
                    self.set_state(UpdateState::Failed(error.to_string()));
                }
            }
        }
    }

    /// 是否正在等待后台下载完成后自动重启安装。
    pub fn is_auto_apply_pending(&self) -> bool {
        self.inner
            .runtime
            .lock()
            .expect("updater lock")
            .auto_apply_after_download
    }

    /// 返回当前已知的新版本号（用于确认更新小窗展示，即使下载中途失败也保留目标版本号）。
    pub fn target_version(&self) -> Option<String> {
        let rt = self.inner.runtime.lock().expect("updater lock");
        match &rt.state {
            UpdateState::Available { version }
            | UpdateState::Downloading { version, .. }
            | UpdateState::ReadyToRestart { version } => Some(version.clone()),
            _ => rt
                .pending_restart
                .as_ref()
                .map(|a| a.Version.clone())
                .or_else(|| {
                    rt.pending_info
                        .as_ref()
                        .map(|i| i.TargetFullRelease.Version.clone())
                }),
        }
    }

    /// 取消“下载完成后自动重启安装”标记（用户在下载过程中关闭确认弹窗时调用）。
    pub fn cancel_auto_apply(&self) {
        let changed = {
            let mut rt = self.inner.runtime.lock().expect("updater lock");
            std::mem::replace(&mut rt.auto_apply_after_download, false)
        };
        if changed {
            let _ = self.inner.notify_tx.try_send(());
        }
    }

    /// 用户在确认更新小窗口点击「确认更新」：
    /// - 已下载就绪（`ReadyToRestart`）：立即重启并安装；
    /// - 正在下载（`Downloading`）：标记下载完成后自动重启安装；
    /// - 尚未下载或上次下载失败（`Available` / `Failed` 且有 `pending_info`）：立即开始下载，完成后自动重启安装。
    pub fn confirm_and_install(&self) {
        enum Action {
            ApplyNow,
            WaitDownload,
            StartDownload(Box<UpdateInfo>),
            None,
        }

        let action = {
            let mut rt = self.inner.runtime.lock().expect("updater lock");
            match &rt.state {
                UpdateState::ReadyToRestart { .. } => {
                    rt.auto_apply_after_download = false;
                    Action::ApplyNow
                }
                UpdateState::Downloading { .. } => {
                    rt.auto_apply_after_download = true;
                    Action::WaitDownload
                }
                UpdateState::Available { .. } | UpdateState::Failed(_) => {
                    if let Some(info) = rt.pending_info.clone() {
                        rt.auto_apply_after_download = true;
                        rt.state = UpdateState::Downloading {
                            version: info.TargetFullRelease.Version.clone(),
                            progress: 0,
                        };
                        Action::StartDownload(Box::new(info))
                    } else {
                        Action::None
                    }
                }
                _ => Action::None,
            }
        };

        match action {
            Action::ApplyNow => self.restart_and_apply(),
            Action::WaitDownload => {
                let _ = self.inner.notify_tx.try_send(());
            }
            Action::StartDownload(info) => {
                let _ = self.inner.notify_tx.try_send(());
                self.spawn_download(*info, false);
            }
            Action::None => {}
        }
    }

    /// 在后台下载已检测到的更新包，实时回传百分比进度。
    pub fn download_update(&self) {
        let info = {
            let mut rt = self.inner.runtime.lock().expect("updater lock");
            if !matches!(rt.state, UpdateState::Available { .. }) {
                return;
            }
            let Some(info) = rt.pending_info.clone() else {
                return;
            };
            rt.state = UpdateState::Downloading {
                version: info.TargetFullRelease.Version.clone(),
                progress: 0,
            };
            info
        };
        let _ = self.inner.notify_tx.try_send(());
        self.spawn_download(info, false);
    }

    fn spawn_download(&self, info: UpdateInfo, fallback_to_available: bool) {
        let this = self.clone();
        let spawn = thread::Builder::new()
            .name("spektrum-updater-download".into())
            .spawn(move || this.run_download(info, fallback_to_available));
        if let Err(error) = spawn {
            log::warn!("启动更新下载线程失败：{error}");
            {
                let mut rt = self.inner.runtime.lock().expect("updater lock");
                rt.auto_apply_after_download = false;
            }
            self.set_state(UpdateState::Failed(error.to_string()));
        }
    }

    fn run_download(&self, info: UpdateInfo, fallback_to_available: bool) {
        let version = info.TargetFullRelease.Version.clone();
        let source = GithubSource::new(GITHUB_REPO_URL, None, is_prerelease_build());
        let manager = match UpdateManager::new(source, None, None) {
            Ok(manager) => manager,
            Err(error) => {
                log::warn!("下载前初始化更新管理器失败：{error}");
                let fallback = {
                    let mut rt = self.inner.runtime.lock().expect("updater lock");
                    let was_user_confirmed = std::mem::take(&mut rt.auto_apply_after_download);
                    fallback_to_available && !was_user_confirmed
                };
                if fallback {
                    self.set_state(UpdateState::Available { version });
                } else {
                    self.set_state(UpdateState::Failed(error.to_string()));
                }
                return;
            }
        };

        let result = thread::scope(|scope| {
            let (progress_tx, progress_rx) = std::sync::mpsc::channel::<i16>();
            let progress_updater = self.clone();
            let progress_version = version.clone();
            scope.spawn(move || {
                while let Ok(raw) = progress_rx.recv() {
                    let pct = raw.clamp(0, 100) as u8;
                    progress_updater.set_state(UpdateState::Downloading {
                        version: progress_version.clone(),
                        progress: pct,
                    });
                }
            });
            manager.download_updates(&info, Some(progress_tx))
        });

        match result {
            Ok(()) => {
                log::info!("Spektrum v{version} 更新包下载完成，等待重启安装");
                let should_apply = {
                    let mut rt = self.inner.runtime.lock().expect("updater lock");
                    rt.pending_restart = Some(info.TargetFullRelease);
                    rt.state = UpdateState::ReadyToRestart { version };
                    std::mem::take(&mut rt.auto_apply_after_download)
                };
                let _ = self.inner.notify_tx.try_send(());
                if should_apply {
                    self.restart_and_apply();
                }
            }
            Err(error) => {
                log::warn!("下载更新包失败：{error}");
                let fallback = {
                    let mut rt = self.inner.runtime.lock().expect("updater lock");
                    let was_user_confirmed = std::mem::take(&mut rt.auto_apply_after_download);
                    fallback_to_available && !was_user_confirmed
                };
                if fallback {
                    self.set_state(UpdateState::Available { version });
                } else {
                    self.set_state(UpdateState::Failed(error.to_string()));
                }
            }
        }
    }

    /// 应用已下载的更新包并重启 Spektrum。
    pub fn restart_and_apply(&self) {
        let asset = {
            let rt = self.inner.runtime.lock().expect("updater lock");
            rt.pending_restart.clone()
        };
        let Some(asset) = asset else {
            return;
        };

        let manager = match UpdateManager::new(NoneSource {}, None, None) {
            Ok(manager) => manager,
            Err(error) => {
                log::warn!("应用更新前初始化管理器失败：{error}");
                self.set_state(UpdateState::Failed(error.to_string()));
                return;
            }
        };

        if let Err(error) = manager.apply_updates_and_restart(&asset) {
            log::warn!("应用更新并重启失败：{error}");
            self.set_state(UpdateState::Failed(error.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GITHUB_REPO_URL, UpdateState, Updater};

    #[test]
    fn update_source_points_to_official_github_repo() {
        assert_eq!(GITHUB_REPO_URL, "https://github.com/xdbytes/spektrum");
    }

    #[test]
    fn actionable_update_flag_matches_states() {
        assert!(!UpdateState::Idle.has_actionable_update());
        assert!(!UpdateState::NotInstalled.has_actionable_update());
        assert!(!UpdateState::Checking.has_actionable_update());
        assert!(!UpdateState::UpToDate.has_actionable_update());
        assert!(!UpdateState::Failed("err".into()).has_actionable_update());
        assert!(
            UpdateState::Available {
                version: "1.0.0".into()
            }
            .has_actionable_update()
        );
        assert!(
            UpdateState::Downloading {
                version: "1.0.0".into(),
                progress: 42
            }
            .has_actionable_update()
        );
        assert!(
            UpdateState::ReadyToRestart {
                version: "1.0.0".into()
            }
            .has_actionable_update()
        );
    }

    #[test]
    fn new_updater_starts_idle() {
        let (updater, _rx) = Updater::new();
        assert_eq!(updater.state(), UpdateState::Idle);
        assert!(!updater.has_actionable_update());
        assert!(!updater.is_auto_apply_pending());
    }

    #[test]
    fn confirm_during_download_arms_and_cancel_clears_auto_apply() {
        let (updater, _rx) = Updater::new();
        updater.set_state(UpdateState::Downloading {
            version: "0.2.0".into(),
            progress: 35,
        });
        assert!(!updater.is_auto_apply_pending());
        updater.confirm_and_install();
        assert!(updater.is_auto_apply_pending());
        updater.cancel_auto_apply();
        assert!(!updater.is_auto_apply_pending());
    }
}
