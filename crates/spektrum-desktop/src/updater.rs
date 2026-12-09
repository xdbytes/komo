//! 桌面端自动更新（Velopack，PRV-01、D-08）。
//!
//! - 主更新源指向自有静态分发源（Cloudflare R2 + `https://updates.spektrum.cam`，按正式/预发布分
//!   `stable/` 与 `beta/` 目录，零查询参数、不附带 `stagingId` 等任何追踪标识，严守 PRV-01）；
//! - 备用更新源固定指向官方 GitHub Releases（`https://github.com/xdbytes/spektrum`，走 Velopack
//!   `GithubSource`）：主源超时或不可达时自动无感回退，避免单点故障；
//! - 支持跨版本 Delta 增量更新、自动区分预发布与正式通道，并由 Velopack 本地校验包大小与 SHA-256；
//! - 启动时在 `main()` 最开头调用 [`init_runtime`] 处理 Velopack 生命周期钩子；
//! - 所有联网检查与下载都在独立后台线程运行，绝不阻塞预览与界面主线程；
//! - 设置里关闭「自动检查更新」后，启动期零网络请求（PRV-01）。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;

use gpui_kit::Global;
use velopack::bundle::Manifest;
use velopack::download::{download_url_as_string, download_url_to_file};
use velopack::sources::{GithubSource, NoneSource, UpdateSource};
use velopack::{
    Error as VelopackError, HttpOptions, UpdateCheck, UpdateInfo, UpdateManager, VelopackAsset,
    VelopackAssetFeed,
};

/// 自有静态更新源根地址（Cloudflare R2 自定义域名，面向中国大陆与全球加速）。
pub const PRIMARY_UPDATE_BASE_URL: &str = "https://updates.spektrum.cam";

/// 官方 GitHub 仓库地址（备用 Velopack `GithubSource` 更新源）。
pub const GITHUB_REPO_URL: &str = "https://github.com/xdbytes/spektrum";

/// 主更新源拉取清单（`releases.<channel>.json`，仅几 KB）的超时毫秒数；超时后自动回退 GitHub。
const PRIMARY_FEED_TIMEOUT_MS: u64 = 8_000;

/// 当前应用是否属于预发布版本（版本号包含 `-`，如 `0.2.0-beta.1`）。
/// 预发布版允许接收后续预发布与正式版；正式版仅接收正式 Release。
pub fn is_prerelease_build() -> bool {
    env!("CARGO_PKG_VERSION").contains('-')
}

/// 返回主更新源当前轨道的基地址：正式版读 `stable`，预发布版读 `beta`（同时接收后续预发与正式版）。
pub fn primary_feed_base_url(prerelease: bool) -> String {
    let track = if prerelease { "beta" } else { "stable" };
    format!("{PRIMARY_UPDATE_BASE_URL}/{track}")
}

/// 校验静态路径片段（channel 或文件名）安全无目录穿越且不含查询串。
fn is_safe_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.contains('/')
        && !segment.contains('\\')
        && !segment.contains('?')
        && !segment.contains('#')
        && !segment.contains("..")
}

/// 无追踪纯静态 HTTP 更新源（严守 PRV-01）。
///
/// Velopack 内置 `HttpSource` 会在清单请求后自动拼接 `?localVersion=...&id=...&stagingId=...`，
/// 既附带持久化随机标识又会击穿 CDN 缓存；本实现仅请求干净的静态路径，完全符合零遥测要求。
#[derive(Clone)]
struct StaticHttpSource {
    base_url: String,
    feed_timeout_ms: u64,
}

impl StaticHttpSource {
    fn new(base_url: impl Into<String>, feed_timeout_ms: u64) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        Self {
            base_url,
            feed_timeout_ms,
        }
    }

    fn feed_url(&self, channel: &str) -> Result<String, VelopackError> {
        if !is_safe_path_segment(channel) {
            return Err(VelopackError::Other(format!(
                "非法的更新通道名称：{channel}"
            )));
        }
        Ok(format!("{}/releases.{channel}.json", self.base_url))
    }

    fn asset_url(&self, file_name: &str) -> Result<String, VelopackError> {
        if !is_safe_path_segment(file_name) {
            return Err(VelopackError::Other(format!(
                "非法的更新包文件名：{file_name}"
            )));
        }
        Ok(format!("{}/{file_name}", self.base_url))
    }
}

impl UpdateSource for StaticHttpSource {
    fn get_release_feed(
        &self,
        channel: &str,
        _app: &Manifest,
        _staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, VelopackError> {
        let url = self.feed_url(channel)?;
        let options = HttpOptions {
            TimeoutMilliseconds: self.feed_timeout_ms,
            ..Default::default()
        };
        let json = download_url_as_string(&url, Some(&options))?;
        let feed: VelopackAssetFeed = serde_json::from_str(&json)?;
        Ok(feed)
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<Sender<i16>>,
    ) -> Result<(), VelopackError> {
        let url = self.asset_url(&asset.FileName)?;
        // 下载大包时不设固定总时长超时，避免弱网环境下长传被误中断。
        download_url_to_file(&url, local_file, None, move |progress| {
            if let Some(tx) = &progress_sender {
                let _ = tx.send(progress);
            }
        })
    }
}

/// 主备组合更新源：优先使用自有静态源，不可达或单文件缺失时自动回退到备用源。
#[derive(Clone)]
struct FallbackSource<P, F> {
    primary: P,
    fallback: F,
    prefer_fallback: Arc<AtomicBool>,
}

impl<P, F> FallbackSource<P, F> {
    fn new(primary: P, fallback: F, prefer_fallback: bool) -> Self {
        Self {
            primary,
            fallback,
            prefer_fallback: Arc::new(AtomicBool::new(prefer_fallback)),
        }
    }

    fn used_fallback(&self) -> bool {
        self.prefer_fallback.load(Ordering::Relaxed)
    }
}

impl<P, F> UpdateSource for FallbackSource<P, F>
where
    P: UpdateSource,
    F: UpdateSource,
{
    fn get_release_feed(
        &self,
        channel: &str,
        app: &Manifest,
        staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, VelopackError> {
        if self.prefer_fallback.load(Ordering::Relaxed) {
            return self.fallback.get_release_feed(channel, app, staged_user_id);
        }
        match self.primary.get_release_feed(channel, app, staged_user_id) {
            Ok(feed) => Ok(feed),
            Err(primary_err) => {
                log::info!("主更新源检查失败（{primary_err}），自动回退至 GitHub Releases");
                self.prefer_fallback.store(true, Ordering::Relaxed);
                self.fallback.get_release_feed(channel, app, staged_user_id)
            }
        }
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<Sender<i16>>,
    ) -> Result<(), VelopackError> {
        if self.prefer_fallback.load(Ordering::Relaxed) {
            return self
                .fallback
                .download_release_entry(asset, local_file, progress_sender);
        }
        match self
            .primary
            .download_release_entry(asset, local_file, progress_sender.clone())
        {
            Ok(()) => Ok(()),
            Err(primary_err) => {
                log::info!(
                    "主更新源下载 {} 失败（{primary_err}），自动回退至 GitHub Releases",
                    asset.FileName
                );
                let _ = std::fs::remove_file(local_file);
                self.fallback
                    .download_release_entry(asset, local_file, progress_sender)
            }
        }
    }
}

/// 构造默认的主备更新源（Cloudflare R2 自有域名优先，GitHub Releases 兜底）。
fn build_update_source(prefer_fallback: bool) -> FallbackSource<StaticHttpSource, GithubSource> {
    let prerelease = is_prerelease_build();
    let primary = StaticHttpSource::new(primary_feed_base_url(prerelease), PRIMARY_FEED_TIMEOUT_MS);
    let fallback = GithubSource::new(GITHUB_REPO_URL, None, prerelease);
    FallbackSource::new(primary, fallback, prefer_fallback)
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
    /// 最近一次检查更新时是否已回退到 GitHub Releases（避免下载阶段再重复等待主源超时）。
    prefer_github_fallback: bool,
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

    /// 在后台线程检查是否有新版本（优先自有静态更新源，失败自动回退 GitHub Releases）。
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
        let source = build_update_source(false);
        let source_probe = source.clone();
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
                let used_fallback = source_probe.used_fallback();
                log::info!(
                    "发现 Spektrum 新版本：v{version}（来源：{}）",
                    if used_fallback {
                        "GitHub Releases"
                    } else {
                        PRIMARY_UPDATE_BASE_URL
                    }
                );
                if auto_download {
                    {
                        let mut rt = self.inner.runtime.lock().expect("updater lock");
                        rt.pending_info = Some(info.clone());
                        rt.prefer_github_fallback = used_fallback;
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
                        rt.prefer_github_fallback = used_fallback;
                        rt.state = UpdateState::Available { version };
                    }
                    let _ = self.inner.notify_tx.try_send(());
                }
            }
            Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => {
                {
                    let mut rt = self.inner.runtime.lock().expect("updater lock");
                    rt.prefer_github_fallback = source_probe.used_fallback();
                }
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
        let prefer_fallback = self
            .inner
            .runtime
            .lock()
            .expect("updater lock")
            .prefer_github_fallback;
        let source = build_update_source(prefer_fallback);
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
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use velopack::bundle::Manifest;
    use velopack::sources::UpdateSource;
    use velopack::{Error as VelopackError, VelopackAsset, VelopackAssetFeed};

    use super::{
        FallbackSource, GITHUB_REPO_URL, PRIMARY_UPDATE_BASE_URL, StaticHttpSource, UpdateState,
        Updater, is_safe_path_segment, primary_feed_base_url,
    };

    #[test]
    fn update_sources_point_to_official_endpoints() {
        assert_eq!(PRIMARY_UPDATE_BASE_URL, "https://updates.spektrum.cam");
        assert_eq!(GITHUB_REPO_URL, "https://github.com/xdbytes/spektrum");
        assert_eq!(
            primary_feed_base_url(false),
            "https://updates.spektrum.cam/stable"
        );
        assert_eq!(
            primary_feed_base_url(true),
            "https://updates.spektrum.cam/beta"
        );
    }

    #[test]
    fn safe_path_segment_rejects_traversal_and_queries() {
        assert!(is_safe_path_segment("osx"));
        assert!(is_safe_path_segment("Spektrum-0.1.5-osx-full.nupkg"));
        assert!(!is_safe_path_segment(""));
        assert!(!is_safe_path_segment("../secret"));
        assert!(!is_safe_path_segment("a/b"));
        assert!(!is_safe_path_segment("a\\b"));
        assert!(!is_safe_path_segment("releases.osx.json?id=1"));
        assert!(!is_safe_path_segment("pkg.nupkg#frag"));
    }

    #[test]
    fn static_http_source_sends_zero_query_params_and_downloads_asset() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().expect("local addr");
        let seen_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen_requests);

        let feed_body = r#"{"Assets":[{"PackageId":"Spektrum","Version":"0.2.0","Type":"Full","FileName":"Spektrum-0.2.0-osx-full.nupkg","SHA1":"0000000000000000000000000000000000000000","SHA256":"1111111111111111111111111111111111111111111111111111111111111111","Size":16}]}"#;
        let payload = b"0123456789abcdef";

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).expect("read request");
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or_default().to_owned();
                seen_clone.lock().unwrap().push(first_line.clone());

                if first_line.starts_with("GET /stable/releases.osx.json ") {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        feed_body.len(),
                        feed_body
                    );
                    stream.write_all(resp.as_bytes()).expect("write feed");
                } else if first_line.starts_with("GET /stable/Spektrum-0.2.0-osx-full.nupkg ") {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    stream.write_all(header.as_bytes()).expect("write header");
                    stream.write_all(payload).expect("write payload");
                } else {
                    stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                        .expect("write 404");
                }
            }
        });

        let source = StaticHttpSource::new(format!("http://{addr}/stable"), 5_000);
        let feed = source
            .get_release_feed("osx", &Manifest::default(), "random-staging-id")
            .expect("feed should parse");
        assert_eq!(feed.Assets.len(), 1);
        assert_eq!(feed.Assets[0].Version, "0.2.0");

        let tmp_file = std::env::temp_dir().join(format!(
            "spektrum-updater-test-{}.nupkg",
            std::process::id()
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        source
            .download_release_entry(&feed.Assets[0], &tmp_file, Some(tx))
            .expect("asset download should succeed");
        server.join().expect("server thread");

        let downloaded = std::fs::read(&tmp_file).expect("read downloaded file");
        let _ = std::fs::remove_file(&tmp_file);
        assert_eq!(downloaded, payload);
        let progress_events: Vec<i16> = rx.try_iter().collect();
        assert_eq!(progress_events.last().copied(), Some(100));

        // 严守 PRV-01：静态源请求绝不带任何 `?` 查询参数或 `stagingId`。
        let reqs = seen_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        for req_line in reqs.iter() {
            assert!(
                !req_line.contains('?'),
                "静态更新源不得附加查询参数：{req_line}"
            );
            assert!(
                !req_line.contains("stagingId"),
                "静态更新源不得附带 stagingId：{req_line}"
            );
        }
    }

    #[derive(Clone)]
    struct MockSource {
        fail_feed: bool,
        fail_download: bool,
        write_partial_before_fail: bool,
        payload: Vec<u8>,
        feed_calls: Arc<AtomicUsize>,
        download_calls: Arc<AtomicUsize>,
    }

    impl MockSource {
        fn new(fail_feed: bool, fail_download: bool, payload: &[u8]) -> Self {
            Self {
                fail_feed,
                fail_download,
                write_partial_before_fail: false,
                payload: payload.to_vec(),
                feed_calls: Arc::new(AtomicUsize::new(0)),
                download_calls: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl UpdateSource for MockSource {
        fn get_release_feed(
            &self,
            _channel: &str,
            _app: &Manifest,
            _staged_user_id: &str,
        ) -> Result<VelopackAssetFeed, VelopackError> {
            self.feed_calls.fetch_add(1, Ordering::Relaxed);
            if self.fail_feed {
                return Err(VelopackError::Other("mock feed error".into()));
            }
            Ok(VelopackAssetFeed {
                Assets: vec![VelopackAsset {
                    Version: "0.2.0".into(),
                    FileName: "Spektrum-0.2.0-osx-full.nupkg".into(),
                    ..Default::default()
                }],
            })
        }

        fn download_release_entry(
            &self,
            _asset: &VelopackAsset,
            local_file: &Path,
            progress_sender: Option<Sender<i16>>,
        ) -> Result<(), VelopackError> {
            self.download_calls.fetch_add(1, Ordering::Relaxed);
            if self.fail_download {
                if self.write_partial_before_fail {
                    std::fs::write(local_file, b"partial-corrupt")?;
                }
                return Err(VelopackError::Other("mock download error".into()));
            }
            std::fs::write(local_file, &self.payload)?;
            if let Some(tx) = progress_sender {
                let _ = tx.send(100);
            }
            Ok(())
        }
    }

    #[test]
    fn fallback_source_uses_primary_when_healthy() {
        let primary = MockSource::new(false, false, b"from-primary");
        let fallback = MockSource::new(false, false, b"from-fallback");
        let source = FallbackSource::new(primary.clone(), fallback.clone(), false);

        let feed = source
            .get_release_feed("osx", &Manifest::default(), "")
            .expect("primary feed");
        assert!(!source.used_fallback());
        assert_eq!(primary.feed_calls.load(Ordering::Relaxed), 1);
        assert_eq!(fallback.feed_calls.load(Ordering::Relaxed), 0);

        let tmp = std::env::temp_dir().join(format!(
            "spektrum-fallback-primary-{}.bin",
            std::process::id()
        ));
        source
            .download_release_entry(&feed.Assets[0], &tmp, None)
            .expect("primary download");
        let content = std::fs::read(&tmp).expect("read");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(content, b"from-primary");
        assert_eq!(fallback.download_calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn fallback_source_recovers_when_primary_feed_or_download_fails() {
        let primary_down = MockSource::new(true, true, b"");
        let fallback = MockSource::new(false, false, b"from-github");
        let source = FallbackSource::new(primary_down.clone(), fallback.clone(), false);

        let feed = source
            .get_release_feed("osx", &Manifest::default(), "")
            .expect("fallback feed");
        assert!(source.used_fallback());
        assert_eq!(primary_down.feed_calls.load(Ordering::Relaxed), 1);
        assert_eq!(fallback.feed_calls.load(Ordering::Relaxed), 1);

        // 主源在 feed 阶段已失败：后续下载直接走备用源，不再重复撞主源。
        let tmp1 = std::env::temp_dir().join(format!(
            "spektrum-fallback-feed-fail-{}.bin",
            std::process::id()
        ));
        source
            .download_release_entry(&feed.Assets[0], &tmp1, None)
            .expect("fallback download");
        assert_eq!(primary_down.download_calls.load(Ordering::Relaxed), 0);
        assert_eq!(std::fs::read(&tmp1).unwrap(), b"from-github");
        let _ = std::fs::remove_file(&tmp1);

        // 主源 feed 正常但单文件下载失败（模拟历史 delta 缺失）：清理半截文件并回退备用源。
        let mut primary_partial = MockSource::new(false, true, b"");
        primary_partial.write_partial_before_fail = true;
        let fallback2 = MockSource::new(false, false, b"complete-from-github");
        let source2 = FallbackSource::new(primary_partial.clone(), fallback2.clone(), false);
        let tmp2 = std::env::temp_dir().join(format!(
            "spektrum-fallback-dl-fail-{}.bin",
            std::process::id()
        ));
        source2
            .download_release_entry(&feed.Assets[0], &tmp2, None)
            .expect("single-asset fallback download");
        assert_eq!(primary_partial.download_calls.load(Ordering::Relaxed), 1);
        assert_eq!(fallback2.download_calls.load(Ordering::Relaxed), 1);
        assert_eq!(std::fs::read(&tmp2).unwrap(), b"complete-from-github");
        let _ = std::fs::remove_file(&tmp2);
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
