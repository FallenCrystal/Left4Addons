mod covers;
mod filter;
mod game;
mod hydration;
mod operations;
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

use crate::config::{load_config, save_config, AppPaths};
use crate::db::LocalDb;
use crate::download_gate::DownloadGate;
use crate::error::CoreError;
use crate::filter::evaluator::CatalogScoringState;
use crate::filter::{LocalFilterManager, TokenVault};
use crate::game::{GameHookBridge, GameInstanceManager, NullGameHookBridge};
use crate::grouping::rebuild_auto_bundles;
use crate::reconcile::{auto_resolve_by_policy_checked, select_auto_policy_action};
use crate::scanner::scan_workspace;
use crate::watcher::AddonWatcher;
pub(crate) use filter::FilterCacheState;
use filter::{sanitize_filter_config, sanitize_filter_config_for_startup};
use l4a_mirror::MirrorRouter;
use l4a_protocol::{AppConfig, ClientFilterSourceMode, CoreEvent, DashboardSnapshot, WorkshopId};
use l4a_steam::{DynamicSteamBridge, SteamBridge, SteamCapabilities};
use l4a_workshop::{ResilientDownloader, WorkshopResolver};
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

/// 客户端核心门面：协调本地 SQLite 状态、VPK 扫描与 Dummy v2 对账、生命周期同步、
/// 断点续传下载与四层分组预设操作。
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
    token_vault: RwLock<TokenVault>,
    pub(crate) filter_eval_semaphore: tokio::sync::Semaphore,
    // Serialize cache invalidation with writes and verdict events from active evaluations.
    pub(crate) filter_cache: Mutex<FilterCacheState>,
    pub(crate) catalog_scoring_cache: Mutex<Option<CatalogScoringState>>,
    pub(crate) catalog_scoring_probe: tokio::sync::Mutex<()>,
    allow_loopback_image_urls_for_testing: AtomicBool,
    loopback_http_client: reqwest::Client,
}

impl L4aEngine {
    pub fn open_default(
        runtime_dir: impl AsRef<Path>,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        let paths = AppPaths::from_runtime_dir(runtime_dir);
        paths.ensure_dirs()?;

        let mut config = load_config(&paths.settings_path)?;
        config.download_concurrency = config.download_concurrency.clamp(1, 8);
        sanitize_filter_config_for_startup(&mut config.filter, config.https_only);
        if config.loading_dir.is_empty() {
            if let Some(detected) = l4a_steam::detect_l4d2_addons_path() {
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
            save_config(&paths.settings_path, &config)?;
        }

        let mirror = Arc::new(
            MirrorRouter::from_file(&paths.mirrors_path).unwrap_or_else(|_| MirrorRouter::empty()),
        );
        mirror.set_https_only(config.https_only);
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
        if let Err(err) = db.cancel_interrupted_tasks() {
            tracing::warn!(error = %err, "Failed to cancel interrupted tasks from previous session");
        }
        let resolver = build_resolver_from_config(&config, mirror.clone(), steam_bridge.clone());
        let local_filter = Arc::new(LocalFilterManager::new(paths.clone(), events.clone()));
        let game_manager = Arc::new(GameInstanceManager::new(game_bridge, events.clone()));
        local_filter.set_desired_params(&config.filter.local_params);
        let token_vault = TokenVault::default_for_paths(&paths);
        let filter_cache = FilterCacheState::new(&db, &config.filter, &token_vault)?;
        let loopback_http_client = build_loopback_http_client();

        Ok(Self {
            downloader: ResilientDownloader::new(&paths.download_cache_dir, mirror.clone()),
            download_gate: DownloadGate::new(config.download_concurrency),
            paths,
            db,
            config: RwLock::new(config),
            mirror,
            steam_bridge,
            dynamic_bridge: Some(dynamic_bridge),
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
            token_vault: RwLock::new(token_vault),
            filter_eval_semaphore: tokio::sync::Semaphore::new(4),
            filter_cache: Mutex::new(filter_cache),
            catalog_scoring_cache: Mutex::new(None),
            catalog_scoring_probe: tokio::sync::Mutex::new(()),
            allow_loopback_image_urls_for_testing: AtomicBool::new(false),
            loopback_http_client,
        })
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
        paths.ensure_dirs()?;
        if let Err(err) = db.cancel_interrupted_tasks() {
            tracing::warn!(error = %err, "Failed to cancel interrupted tasks from previous session");
        }
        config.download_concurrency = config.download_concurrency.clamp(1, 8);
        sanitize_filter_config_for_startup(&mut config.filter, config.https_only);
        mirror.set_https_only(config.https_only);
        let local_filter = Arc::new(LocalFilterManager::new(paths.clone(), events.clone()));
        let game_manager = Arc::new(GameInstanceManager::new(game_bridge, events.clone()));
        local_filter.set_desired_params(&config.filter.local_params);
        let token_vault = TokenVault::default_for_paths(&paths);
        let filter_cache = FilterCacheState::new(&db, &config.filter, &token_vault)?;
        let loopback_http_client = build_loopback_http_client();
        Ok(Self {
            downloader: ResilientDownloader::new(&paths.download_cache_dir, mirror.clone()),
            download_gate: DownloadGate::new(config.download_concurrency),
            paths,
            db,
            config: RwLock::new(config),
            mirror,
            steam_bridge,
            dynamic_bridge: None,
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
            token_vault: RwLock::new(token_vault),
            filter_eval_semaphore: tokio::sync::Semaphore::new(4),
            filter_cache: Mutex::new(filter_cache),
            catalog_scoring_cache: Mutex::new(None),
            catalog_scoring_probe: tokio::sync::Mutex::new(()),
            allow_loopback_image_urls_for_testing: AtomicBool::new(false),
            loopback_http_client,
        })
    }

    /// Enables loopback (`http://127.0.0.1` / `http://localhost`) image URLs strictly for integration tests.
    pub fn set_allow_loopback_image_urls_for_testing(&self, allow: bool) {
        self.allow_loopback_image_urls_for_testing
            .store(allow, Ordering::Release);
    }

    /// Expires the 30-second Catalog `/api/v1/filter/info` cache timestamp strictly for integration tests.
    pub fn expire_catalog_scoring_cache_for_testing(&self) {
        if let Some(entry) = self.catalog_scoring_cache.lock().unwrap().as_mut() {
            entry.checked_at = None;
        }
    }

    pub(crate) fn allow_loopback_image_urls_for_testing(&self) -> bool {
        self.allow_loopback_image_urls_for_testing
            .load(Ordering::Acquire)
    }

    pub(crate) fn loopback_http_client(&self) -> &reqwest::Client {
        &self.loopback_http_client
    }

    pub(crate) fn prepare_routed_get(
        &self,
        url: &str,
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, CoreError> {
        if crate::filter::llm::is_loopback_url(url) {
            return Ok(self.loopback_http_client.get(url).timeout(timeout));
        }
        let https_only = self.config.read().unwrap().https_only;
        let (req, _) = self
            .mirror
            .request_with_insecure_mirror_redirects(
                reqwest::Method::GET,
                url,
                Some(timeout),
                https_only,
            )
            .map_err(|e| CoreError::Network(e.to_string()))?;
        Ok(req)
    }

    pub(crate) fn prepare_routed_post(
        &self,
        url: &str,
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, CoreError> {
        if crate::filter::llm::is_loopback_url(url) {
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

    pub(crate) fn cached_catalog_scoring_revision(
        &self,
        catalog_server_url: Option<&str>,
    ) -> Option<String> {
        let normalized = catalog_server_url
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        if normalized.is_empty() {
            return None;
        }
        let guard = self.catalog_scoring_cache.lock().unwrap();
        match &*guard {
            Some(entry) if entry.url == normalized => entry.revision.clone(),
            _ => None,
        }
    }

    pub(crate) fn current_filter_policy_signature(&self, cfg: &AppConfig) -> String {
        let catalog_rev = if cfg.filter.mode == ClientFilterSourceMode::Catalog {
            self.cached_catalog_scoring_revision(cfg.catalog_server_url.as_deref())
        } else {
            None
        };
        cfg.filter.canonical_policy_signature(
            cfg.catalog_server_url.as_deref(),
            cfg.https_only,
            catalog_rev.as_deref(),
        )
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

    fn apply_saved_config(&self, mut next: AppConfig) -> Result<(AppConfig, bool), CoreError> {
        let workspace = self.lock_workspace()?;
        if next.workshop_dir.is_empty() && !next.loading_dir.is_empty() {
            next.workshop_dir = Path::new(&next.loading_dir)
                .join("workshop")
                .to_string_lossy()
                .into_owned();
        }
        next.download_concurrency = next.download_concurrency.clamp(1, 8);
        sanitize_filter_config(&mut next.filter, next.https_only)?;
        save_config(&self.paths.settings_path, &next)?;
        let filter_cache = self.filter_cache.lock().unwrap();
        let (
            dirs_changed,
            filter_params_changed,
            game_cfg_changed,
            should_detach_hook,
            should_enable_hotplug,
        ) = {
            let mut guard = self.config.write().unwrap();
            self.mirror.set_https_only(next.https_only);
            let changed =
                guard.loading_dir != next.loading_dir || guard.workshop_dir != next.workshop_dir;
            let params_changed = guard.filter.local_params != next.filter.local_params;
            let detach_hook = (guard.enable_hotplug && !next.enable_hotplug)
                || (next.enable_hotplug && guard.enable_live_hotplug && !next.enable_live_hotplug);
            let enable_hotplug = next.enable_hotplug
                && (!guard.enable_hotplug
                    || (!guard.enable_live_hotplug && next.enable_live_hotplug));
            let game_changed = changed
                || guard.game_exe_path != next.game_exe_path
                || guard.game_launch_args != next.game_launch_args
                || guard.inherit_steam_launch_args != next.inherit_steam_launch_args
                || guard.enable_hotplug != next.enable_hotplug
                || guard.enable_live_hotplug != next.enable_live_hotplug;
            *guard = next.clone();
            (
                changed,
                params_changed,
                game_changed,
                detach_hook,
                enable_hotplug,
            )
        };
        self.local_filter
            .set_desired_params(&next.filter.local_params);

        let active_policy_sig = self.current_filter_policy_signature(&next);
        if let Err(err) = self.db.prune_filter_verdicts_except(&active_policy_sig) {
            tracing::warn!(error = %err, "Failed to clear stale filter verdict cache while saving config");
        }
        drop(filter_cache);

        if let Some(ref dyn_bridge) = self.dynamic_bridge {
            dyn_bridge.set_enabled(!next.disable_steamworks_sdk);
        }
        let new_resolver =
            build_resolver_from_config(&next, self.mirror.clone(), self.steam_bridge.clone());
        *self.resolver.write().unwrap() = new_resolver;
        self.download_gate.set_limit(next.download_concurrency);
        self.hydration_backoff.lock().unwrap().clear();

        let watch_error = if dirs_changed {
            let callback = self.watcher_rescan_cb.lock().unwrap().clone();
            callback.and_then(|cb| self.start_watcher(cb).err())
        } else {
            None
        };
        drop(workspace);
        if should_detach_hook {
            if let Err(err) = self
                .game_manager
                .detach_manual_with_capture(&next, || self.capture_startup_locked_set(&next))
            {
                tracing::warn!(error = %err, "Failed to detach game hook when disabling hotplug");
            }
            self.clear_deferred_hotplug();
        } else if should_enable_hotplug {
            let _ = self
                .game_manager
                .on_hotplug_settings_enabled(&next, || self.capture_startup_locked_set(&next));
        } else if game_cfg_changed {
            let _ = self
                .game_manager
                .refresh_status_with_capture(&next, || self.capture_startup_locked_set(&next));
        }
        if let Some(err) = watch_error {
            self.events.emit(CoreEvent::WatchError {
                message: format!("Failed to rebind addon directory watcher: {err}"),
            });
        }
        Ok((next, filter_params_changed))
    }

    pub fn save_config(&self, next: AppConfig) -> Result<AppConfig, CoreError> {
        let (saved, filter_params_changed) = self.apply_saved_config(next)?;
        if filter_params_changed {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let lf = self.local_filter.clone();
                handle.spawn(async move {
                    if let Err(err) = lf.reconfigure_to_desired().await {
                        tracing::warn!(error = %err, "Failed to hot-reload local filter runtime parameters");
                    }
                });
            }
        }
        Ok(saved)
    }

    pub async fn save_config_async(&self, next: AppConfig) -> Result<AppConfig, CoreError> {
        let (saved, filter_params_changed) = self.apply_saved_config(next)?;
        if filter_params_changed {
            if let Err(err) = self.local_filter.reconfigure_to_desired().await {
                tracing::warn!(error = %err, "Failed to hot-reload local filter runtime parameters");
            }
        }
        Ok(saved)
    }

    pub async fn save_config_nonblocking(
        self: &Arc<Self>,
        next: AppConfig,
    ) -> Result<AppConfig, CoreError> {
        let engine = Arc::clone(self);
        let (saved, filter_params_changed) =
            tokio::task::spawn_blocking(move || engine.apply_saved_config(next))
                .await
                .map_err(|err| CoreError::Io(io::Error::other(err)))??;
        if filter_params_changed {
            if let Err(err) = self.local_filter.reconfigure_to_desired().await {
                tracing::warn!(error = %err, "Failed to hot-reload local filter runtime parameters");
            }
        }
        Ok(saved)
    }

    pub fn scan(&self) -> Result<DashboardSnapshot, CoreError> {
        self.scan_internal(false)
    }

    pub fn scan_external(&self) -> Result<DashboardSnapshot, CoreError> {
        self.scan_internal(true)
    }

    fn refresh_bundles_logged(&self) {
        if let Err(err) = rebuild_auto_bundles(&self.db) {
            tracing::warn!(error = %err, "Failed to rebuild campaign bundles automatically");
        }
    }

    fn scan_internal(&self, external_change: bool) -> Result<DashboardSnapshot, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        scan_workspace(&self.db, &cfg, &self.paths.image_cache_dir)?;
        let issues = self.db.list_open_reconcile_issues()?;
        let auto_issue_actions: Vec<_> = issues
            .iter()
            .filter_map(|issue| {
                select_auto_policy_action(&cfg, issue).map(|act| (issue.id.clone(), Some(act)))
            })
            .collect();
        if !auto_issue_actions.is_empty() {
            self.suppress_watcher();
            let target = self.target_for_issues_with_actions(&auto_issue_actions);
            match self.run_with_vpk_hotplug_issues_if(
                &cfg,
                target,
                |check| {
                    auto_resolve_by_policy_checked(
                        &self.db,
                        &cfg,
                        &self.paths.image_cache_dir,
                        &issues,
                        check,
                    )
                },
                |(resolved, _)| *resolved > 0,
            ) {
                Ok((resolved, Some(err))) => {
                    tracing::warn!(
                        resolved,
                        error = %err,
                        "Partial failure during automatic reconcile policy"
                    );
                    if resolved == 0 {
                        if let CoreError::Conflict(msg) = err {
                            tracing::warn!(
                                error = %msg,
                                "Deferred automatic reconcile policy while VPK is actively in use in-game"
                            );
                        } else {
                            return Err(err);
                        }
                    }
                }
                Ok(_) => {}
                Err(CoreError::Conflict(msg)) => {
                    tracing::warn!(
                        error = %msg,
                        "Deferred automatic reconcile policy while VPK is actively in use in-game"
                    );
                }
                Err(err) => return Err(err),
            }
        }
        self.refresh_bundles_logged();
        let snapshot = self.snapshot_locked()?;
        drop(workspace);
        if !snapshot.open_issues.is_empty() {
            self.events.emit(CoreEvent::ReconcileIssuesDetected {
                count: snapshot.open_issues.len(),
            });
        }
        self.events
            .emit(CoreEvent::SnapshotUpdated { external_change });
        Ok(snapshot)
    }

    pub fn snapshot(&self) -> Result<DashboardSnapshot, CoreError> {
        let _workspace = self.lock_workspace()?;
        self.snapshot_locked()
    }

    fn snapshot_locked(&self) -> Result<DashboardSnapshot, CoreError> {
        let mut filter_cache = self.filter_cache.lock().unwrap();
        let config = self.config();
        self.refresh_filter_env_token(&mut filter_cache, &config.filter)?;
        let addons = self.db.list_addons()?;
        let filter_policy_signature = self.current_filter_policy_signature(&config);
        let max_age = crate::filter::evaluator::remote_verdict_cache_max_age(&config.filter);
        let raw_verdict_rows = self
            .db
            .list_filter_verdicts_for_policy(&filter_policy_signature, max_age)?;

        let addon_sigs_by_key: HashMap<String, String> = addons
            .iter()
            .map(|addon| {
                (
                    format!("addon:{}", addon.id.as_str()),
                    crate::filter::compute_addon_state_sig(addon),
                )
            })
            .collect();

        let cached_filter_verdicts = raw_verdict_rows
            .into_iter()
            .filter_map(|row| {
                if let Some(current_sig) = addon_sigs_by_key.get(&row.verdict.target_key) {
                    if row.addon_state_sig.as_deref() != Some(current_sig.as_str()) {
                        return None;
                    }
                } else if row.addon_state_sig.is_some() {
                    return None;
                }
                Some(row.verdict)
            })
            .collect();

        Ok(DashboardSnapshot {
            config,
            addons,
            bundles: self.db.list_bundles()?,
            collections: self.db.list_tracked_collections()?,
            user_groups: self.db.list_user_groups()?,
            profiles: self.db.list_profiles()?,
            open_issues: self.db.list_open_reconcile_issues()?,
            tasks: self.db.list_tasks()?,
            filter_exclusions: self.db.list_filter_exclusions()?,
            cached_filter_verdicts,
            filter_policy_signature,
            filter_cache_generation: filter_cache.generation,
        })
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
