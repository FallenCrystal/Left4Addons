mod config;
mod covers;
mod filter;
mod game;
mod hydration;
mod operations;
mod snapshot;
mod transfers;
mod workshop;

#[cfg(test)]
mod download_tests;
#[cfg(test)]
mod path_tests;
#[cfg(test)]
mod preview_ssrf_tests;
#[cfg(test)]
mod routing_tests;
#[cfg(test)]
mod startup_tests;

use crate::config::{load_config_with_migration, save_config, AppPaths};
use crate::db::LocalDb;
use crate::download_gate::DownloadGate;
use crate::error::CoreError;
use crate::filter::LocalFilterManager;
use crate::game::{GameHookBridge, GameInstanceManager, NullGameHookBridge};
use crate::mirror::MirrorRouter;
use crate::scanner::scan_workspace;
use crate::steam::{DynamicSteamBridge, SteamBridge, SteamCapabilities};
use crate::watcher::AddonWatcher;
use crate::workshop::{ResilientDownloader, WorkshopResolver};
pub(crate) use covers::write_cached_cover;
use filter::sanitize_filter_config_for_startup;
pub(crate) use filter::FilterCacheState;
use l4a_protocol::{AppConfig, CoreEvent, WorkshopId};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use workshop::build_resolver_from_config;

pub trait EventSink: Send + Sync {
    fn emit(&self, event: CoreEvent);
}

#[derive(Default)]
pub struct NullEventSink;

impl EventSink for NullEventSink {
    fn emit(&self, _event: CoreEvent) {}
}

type RescanCallback = Arc<dyn Fn() + Send + Sync>;

fn build_loopback_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub(super) async fn run_blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| CoreError::Io(io::Error::other(err)))?
}

#[cfg(test)]
pub(super) fn make_test_mirror(rules: serde_json::Value) -> Arc<MirrorRouter> {
    let parsed: Vec<crate::mirror::MirrorRule> = serde_json::from_value(rules).unwrap();
    let mirror = Arc::new(MirrorRouter::from_rules(parsed));
    mirror.set_no_proxy_for_testing(true);
    mirror
}

#[cfg(test)]
pub(super) fn make_test_engine(
    runtime_dir: PathBuf,
    loading_dir: &Path,
    https_only: bool,
    mirror: Arc<MirrorRouter>,
) -> L4aEngine {
    L4aEngine::with_dependencies(
        AppPaths::from_runtime_dir(runtime_dir),
        Arc::new(LocalDb::open_in_memory().unwrap()),
        AppConfig {
            loading_dir: loading_dir.to_string_lossy().into_owned(),
            https_only,
            ..Default::default()
        },
        mirror,
        Arc::new(crate::steam::MockSteamBridge::new(false)),
        Arc::new(WorkshopResolver::new(
            Vec::new(),
            crate::workshop::SourceRoutingPolicy::default(),
        )),
        Arc::new(NullEventSink),
    )
    .unwrap()
}

/// 客户端核心门面：协调本地 SQLite 状态、VPK 扫描与 Dummy v2 对账、生命周期同步、
/// 断点续传下载以及树状目录组织与预设操作。
pub struct L4aEngine {
    paths: AppPaths,
    db: Arc<LocalDb>,
    config: RwLock<AppConfig>,
    mirror: Arc<MirrorRouter>,
    steam_bridge: Arc<dyn SteamBridge>,
    dynamic_bridge: Option<Arc<DynamicSteamBridge>>,
    resolver: RwLock<Arc<WorkshopResolver>>,
    downloader: ResilientDownloader,
    watcher: Mutex<AddonWatcher>,
    watcher_rescan_cb: Mutex<Option<RescanCallback>>,
    events: Arc<dyn EventSink>,
    active_cancellations: Mutex<HashMap<WorkshopId, CancellationToken>>,
    download_gate: DownloadGate,
    hydrating_workshop: AtomicBool,
    hydration_pending: AtomicBool,
    hydration_backoff: Mutex<HashMap<WorkshopId, (u32, Instant)>>,
    local_filter: Arc<LocalFilterManager>,
    pub(crate) game_manager: Arc<GameInstanceManager>,
    game_monitor_started: AtomicBool,
    game_monitor_cancel: CancellationToken,
    game_monitor_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    deferred_hotplug: Arc<Mutex<Option<game::DeferredHotplug>>>,
    pub(crate) filter_eval_semaphore: tokio::sync::Semaphore,
    // Serialize cache invalidation with writes and verdict events from active evaluations.
    pub(crate) filter_cache: Mutex<FilterCacheState>,
    allow_loopback_image_urls_for_testing: AtomicBool,
    loopback_http_client: reqwest::Client,
}

impl L4aEngine {
    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        paths: AppPaths,
        db: Arc<LocalDb>,
        mut config: AppConfig,
        mirror: Arc<MirrorRouter>,
        steam_bridge: Arc<dyn SteamBridge>,
        dynamic_bridge: Option<Arc<DynamicSteamBridge>>,
        resolver: Arc<WorkshopResolver>,
        game_bridge: Arc<dyn GameHookBridge>,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        paths.ensure_dirs()?;
        if let Err(err) = db.cancel_interrupted_tasks() {
            tracing::warn!(error = %err, "Failed to cancel interrupted tasks from previous session");
        }
        config.download_concurrency = config.download_concurrency.clamp(1, 8);
        sanitize_filter_config_for_startup(&mut config.filter);
        mirror.set_https_only(config.https_only);
        let local_filter = Arc::new(LocalFilterManager::new(events.clone()));
        let game_manager = Arc::new(GameInstanceManager::new(game_bridge, events.clone()));
        local_filter.set_launch_config(
            &config.filter.local_command,
            config.filter.local_working_dir.as_deref(),
        );
        let loopback_http_client = build_loopback_http_client();

        Ok(Self {
            downloader: ResilientDownloader::new(&paths.download_cache_dir, mirror.clone()),
            download_gate: DownloadGate::new(config.download_concurrency),
            paths,
            db,
            config: RwLock::new(config),
            mirror,
            steam_bridge,
            dynamic_bridge,
            resolver: RwLock::new(resolver),
            watcher: Mutex::new(AddonWatcher::default()),
            watcher_rescan_cb: Mutex::new(None),
            events,
            active_cancellations: Mutex::new(HashMap::new()),
            hydrating_workshop: AtomicBool::new(false),
            hydration_pending: AtomicBool::new(false),
            hydration_backoff: Mutex::new(HashMap::new()),
            local_filter,
            game_manager,
            game_monitor_started: AtomicBool::new(false),
            game_monitor_cancel: CancellationToken::new(),
            game_monitor_task: Mutex::new(None),
            deferred_hotplug: Arc::new(Mutex::new(None)),
            filter_eval_semaphore: tokio::sync::Semaphore::new(4),
            filter_cache: Mutex::new(FilterCacheState::default()),
            allow_loopback_image_urls_for_testing: AtomicBool::new(false),
            loopback_http_client,
        })
    }

    pub fn open_default(
        runtime_dir: impl AsRef<Path>,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        let paths = AppPaths::from_runtime_dir(runtime_dir);
        paths.ensure_dirs()?;

        let retired_llm_token_path = paths.config_dir.join("llm_token.sealed");
        match fs::remove_file(&retired_llm_token_path) {
            Ok(()) => {
                tracing::info!(
                    path = %retired_llm_token_path.display(),
                    "Removed retired LLM credential file on startup"
                );
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(
                    path = %retired_llm_token_path.display(),
                    error = %err,
                    "Failed to remove retired LLM credential file"
                );
            }
        }

        let (mut config, startup_migration) = load_config_with_migration(&paths.settings_path)?;
        config.download_concurrency = config.download_concurrency.clamp(1, 8);
        sanitize_filter_config_for_startup(&mut config.filter);
        let mut config_needs_save = startup_migration.any();
        if config.loading_dir.is_empty() {
            if let Some(detected) = crate::steam::detect_l4d2_addons_path() {
                let loading = Path::new(&detected);
                config.workshop_dir = loading.join("workshop").to_string_lossy().into_owned();
                config.loading_dir = detected;
            } else {
                let default_loading = paths.runtime_dir.join("addons-loading");
                config.workshop_dir = default_loading
                    .join("workshop")
                    .to_string_lossy()
                    .into_owned();
                config.loading_dir = default_loading.to_string_lossy().into_owned();
            }
            config_needs_save = true;
        }
        if config_needs_save {
            save_config(&paths.settings_path, &config)?;
        }

        let mirror = Arc::new(
            MirrorRouter::from_file(&paths.mirrors_path).unwrap_or_else(|_| MirrorRouter::empty()),
        );
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let hooks_dirs =
            crate::game::default_hooks_search_dirs(exe_dir.as_deref(), &paths.hooks_dir);
        #[cfg(windows)]
        let game_bridge: Arc<dyn GameHookBridge> =
            Arc::new(crate::game::win32::WindowsGameHookBridge::with_hooks_dirs(
                exe_dir.unwrap_or_else(|| paths.runtime_dir.clone()),
                hooks_dirs.clone(),
                paths.hook_cache_dir.clone(),
            ));
        #[cfg(not(windows))]
        let game_bridge: Arc<dyn GameHookBridge> = Arc::new(NullGameHookBridge);
        let dynamic_bridge = Arc::new(DynamicSteamBridge::with_hooks_dirs(
            hooks_dirs,
            !config.disable_steamworks_sdk,
        ));
        let steam_bridge: Arc<dyn SteamBridge> = dynamic_bridge.clone();
        let db = Arc::new(LocalDb::open(&paths.db_path)?);
        let resolver = build_resolver_from_config(&config, mirror.clone(), steam_bridge.clone());

        Self::build_inner(
            paths,
            db,
            config,
            mirror,
            steam_bridge,
            Some(dynamic_bridge),
            resolver,
            game_bridge,
            events,
        )
    }

    pub fn with_dependencies(
        paths: AppPaths,
        db: Arc<LocalDb>,
        config: AppConfig,
        mirror: Arc<MirrorRouter>,
        steam_bridge: Arc<dyn SteamBridge>,
        resolver: Arc<WorkshopResolver>,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        Self::with_dependencies_and_game_hook(
            paths,
            db,
            config,
            mirror,
            steam_bridge,
            resolver,
            Arc::new(NullGameHookBridge),
            events,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_dependencies_and_game_hook(
        paths: AppPaths,
        db: Arc<LocalDb>,
        mut config: AppConfig,
        mirror: Arc<MirrorRouter>,
        steam_bridge: Arc<dyn SteamBridge>,
        resolver: Arc<WorkshopResolver>,
        game_bridge: Arc<dyn GameHookBridge>,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        crate::ops::normalize_rename_rules(&mut config.rename_rules);
        Self::build_inner(
            paths,
            db,
            config,
            mirror,
            steam_bridge,
            None,
            resolver,
            game_bridge,
            events,
        )
    }

    /// Enables loopback (`http://127.0.0.1` / `http://localhost`) image URLs strictly for integration tests.
    pub fn set_allow_loopback_image_urls_for_testing(&self, allow: bool) {
        self.allow_loopback_image_urls_for_testing
            .store(allow, Ordering::Release);
    }

    pub(crate) fn allow_loopback_image_urls_for_testing(&self) -> bool {
        self.allow_loopback_image_urls_for_testing
            .load(Ordering::Acquire)
    }

    pub(crate) fn loopback_http_client(&self) -> &reqwest::Client {
        &self.loopback_http_client
    }

    #[cfg(test)]
    pub(crate) fn prepare_routed_post(
        &self,
        url: &str,
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, CoreError> {
        if crate::filter::evaluator::is_loopback_url(url) {
            return Ok(self.loopback_http_client.post(url).timeout(timeout));
        }
        let https_only = self.config.read().unwrap().https_only;
        let (req, _) = self
            .mirror
            .request_with_insecure_mirror_redirects(
                reqwest::Method::POST,
                url,
                Some(timeout),
                https_only,
            )
            .map_err(|e| CoreError::Network(e.to_string()))?;
        Ok(req)
    }

    pub(crate) fn current_filter_policy_signature(&self, cfg: &AppConfig) -> String {
        cfg.filter.canonical_policy_signature()
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn db(&self) -> &Arc<LocalDb> {
        &self.db
    }

    pub(crate) fn mirror_router(&self) -> &MirrorRouter {
        &self.mirror
    }

    pub(crate) fn local_filter(&self) -> &LocalFilterManager {
        &self.local_filter
    }

    pub fn config(&self) -> AppConfig {
        self.config.read().unwrap().clone()
    }

    pub fn resolve_managed_path(&self, raw_path: &str) -> Result<PathBuf, CoreError> {
        if raw_path.trim().is_empty() || raw_path.contains('\0') {
            return Err(CoreError::InvalidInput("Invalid file path".into()));
        }

        let cfg = self.config();
        let mut roots = Vec::new();
        for dir in [&cfg.loading_dir, &cfg.workshop_dir] {
            if dir.trim().is_empty() {
                continue;
            }
            if let Ok(root) = fs::canonicalize(dir) {
                if root.is_dir() {
                    roots.push(root);
                }
            }
        }
        if roots.is_empty() {
            return Err(CoreError::NotFound("No managed directories found".into()));
        }

        let target = fs::canonicalize(raw_path).map_err(|err| {
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) {
                CoreError::NotFound(raw_path.into())
            } else {
                CoreError::Io(err)
            }
        })?;
        if !roots.iter().any(|root| target.starts_with(root)) {
            return Err(CoreError::InvalidInput(
                "Path is outside managed addon directories".into(),
            ));
        }
        Ok(target)
    }

    fn lock_workspace(&self) -> Result<std::sync::MutexGuard<'_, ()>, CoreError> {
        self.db.lock_workspace()
    }

    pub async fn steam_capabilities(&self) -> SteamCapabilities {
        self.steam_bridge.capabilities().await
    }

    pub fn start_game_monitor(self: &Arc<Self>) {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => self.start_game_monitor_with_handle(&handle),
            Err(_) => {
                tracing::warn!(
                    "start_game_monitor called without an active Tokio runtime on the current thread; use start_game_monitor_with_handle"
                );
            }
        }
    }

    pub fn start_game_monitor_with_handle(self: &Arc<Self>, handle: &tokio::runtime::Handle) {
        if self.game_monitor_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let engine = Arc::downgrade(self);
        let cancel = self.game_monitor_cancel.clone();
        let join_handle = handle.spawn(async move {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            loop {
                let Some(strong) = engine.upgrade() else {
                    break;
                };

                let _ = tokio::task::spawn_blocking(move || {
                    let status = strong.get_game_instance_status();
                    strong.retry_deferred_hotplug(&status);
                })
                .await;

                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(750)) => {}
                }
            }
        });
        *self.game_monitor_task.lock().unwrap() = Some(join_handle);
    }

    pub async fn shutdown(&self) {
        self.game_monitor_cancel.cancel();
        let monitor_task = self.game_monitor_task.lock().unwrap().take();
        if let Some(handle) = monitor_task {
            let _ = handle.await;
        }
        self.watcher.lock().unwrap().stop();
        *self.watcher_rescan_cb.lock().unwrap() = None;
        self.local_filter.shutdown().await;
        self.steam_bridge.shutdown().await;
    }

    pub fn start_watcher(
        &self,
        on_external_rescan: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), CoreError> {
        *self.watcher_rescan_cb.lock().unwrap() = Some(on_external_rescan.clone());
        let cfg = self.config();
        let events_err = self.events.clone();
        let mut guard = self.watcher.lock().unwrap();
        guard
            .watch(
                Path::new(&cfg.loading_dir),
                Path::new(&cfg.workshop_dir),
                Arc::new(move |external| {
                    if external {
                        on_external_rescan();
                    }
                }),
                Arc::new(move |message| {
                    events_err.emit(CoreEvent::WatchError { message });
                }),
            )
            .map_err(CoreError::InvalidInput)
    }

    fn refresh_after_error(&self, cfg: &AppConfig) {
        if let Err(err) = scan_workspace(&self.db, cfg, &self.paths.image_cache_dir) {
            tracing::warn!(error = %err, "Failed to rescan addons directory after operation failure");
        }
    }

    pub(crate) fn emit_workspace_update(&self) {
        self.events.emit(CoreEvent::SnapshotUpdated {
            external_change: false,
        });
    }

    fn suppress_watcher(&self) {
        if let Ok(guard) = self.watcher.lock() {
            guard.suppress_internal();
        }
    }

    pub(super) fn suppress_watcher_for(&self, duration: Duration) {
        if let Ok(guard) = self.watcher.lock() {
            guard.suppress_for(duration);
        }
    }
}
