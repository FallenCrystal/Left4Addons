pub mod mock;
pub mod pe_exports;
#[cfg(windows)]
pub mod win32;

use crate::engine::EventSink;
use crate::error::CoreError;
use crate::steam::{detect_steam_exe_path, resolve_l4d2_game_paths};
use l4a_protocol::{
    head_mounted_vpks, normalize_win_vpk_path, split_command_line_tokens, strip_win_dir_prefix,
    win_vpk_match_key, win_vpk_paths_eq, AddonId, AppConfig, CoreEvent, GameInstanceState,
    GameInstanceStatus, GameSessionPhase, HookRuntimeSnapshot, HotplugApplyOptions,
    HotplugMapState, HotplugReloadHints, HotplugSyncReport, LaunchGameRequest,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DiscoveredGameProcess {
    #[default]
    NotRunning,
    ElevationRequired {
        pid: u32,
        exe_path: Option<String>,
    },
    SecuredInstance {
        pid: u32,
        exe_path: Option<String>,
    },
    InsecureInstance {
        pid: u32,
        exe_path: Option<String>,
        engine_ready: bool,
    },
}

impl DiscoveredGameProcess {
    pub fn pid(&self) -> Option<u32> {
        match self {
            Self::NotRunning => None,
            Self::ElevationRequired { pid, .. }
            | Self::SecuredInstance { pid, .. }
            | Self::InsecureInstance { pid, .. } => Some(*pid),
        }
    }

    pub(crate) fn exe_path(&self) -> Option<&str> {
        match self {
            Self::NotRunning => None,
            Self::ElevationRequired { exe_path, .. }
            | Self::SecuredInstance { exe_path, .. }
            | Self::InsecureInstance { exe_path, .. } => exe_path.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StartupLockedSet {
    pub addon_ids: HashSet<AddonId>,
    pub vpk_paths: HashSet<String>,
}

pub fn normalize_lock_vpk_path(path: &str) -> String {
    win_vpk_match_key(path)
}

fn loading_dir_cache_key(cfg: &AppConfig) -> String {
    std::fs::canonicalize(&cfg.loading_dir)
        .map(|target| target.to_string_lossy().into_owned())
        .unwrap_or_else(|_| cfg.loading_dir.clone())
}

pub(crate) fn collect_managed_vpk_dir_prefixes(
    cfg: &AppConfig,
    mod_dir: Option<&str>,
) -> Vec<String> {
    let mut prefixes = Vec::new();
    let mut push_dir = |raw: &str| {
        let norm = normalize_win_vpk_path(raw);
        if !norm.is_empty()
            && !prefixes
                .iter()
                .any(|existing: &String| existing.to_lowercase() == norm.to_lowercase())
        {
            prefixes.push(norm);
        }
        if !raw.trim().is_empty() {
            if let Ok(canon) = std::fs::canonicalize(raw.trim()) {
                let canon_norm = normalize_win_vpk_path(&canon.to_string_lossy());
                if !canon_norm.is_empty()
                    && !prefixes
                        .iter()
                        .any(|existing| existing.to_lowercase() == canon_norm.to_lowercase())
                {
                    prefixes.push(canon_norm);
                }
            }
        }
    };

    push_dir(&cfg.loading_dir);
    push_dir(&cfg.workshop_dir);
    if let Some(md) = mod_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let norm_mod = normalize_win_vpk_path(md);
        if !norm_mod.is_empty() {
            push_dir(&format!(r"{norm_mod}\addons"));
            push_dir(&format!(r"{norm_mod}\addons\workshop"));
        }
    }
    prefixes
}

pub trait GameHookBridge: Send + Sync {
    fn is_hook_dll_staged(&self) -> bool;
    fn probe_process(&self) -> DiscoveredGameProcess;
    fn probe_running_only(&self) -> DiscoveredGameProcess {
        self.probe_process()
    }
    fn probe_process_for_monitor(&self, inspect_hotplug: bool) -> DiscoveredGameProcess {
        let _ = inspect_hotplug;
        self.probe_process()
    }
    fn ensure_attached(&self, pid: u32) -> Result<HookRuntimeSnapshot, CoreError>;
    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot>;
    fn hook_is_present(&self, pid: u32) -> bool;
    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
        expected_map: &HotplugMapState,
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError>;
    fn apply_hotplug(
        &self,
        pid: u32,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
        options: &HotplugApplyOptions,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError>;
    fn detach_hook(&self, pid: u32) -> Result<(), CoreError>;
    fn spawn_game(
        &self,
        exe_path: &Path,
        game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError>;
    fn launch_via_steam(&self, steam_exe: &Path, extra_args: &[String]) -> Result<(), CoreError>;

    fn detect_steam_exe(&self, hint_dir: Option<&Path>) -> Option<PathBuf> {
        detect_steam_exe_path(hint_dir)
    }
}

#[derive(Default)]
pub struct NullGameHookBridge;

impl GameHookBridge for NullGameHookBridge {
    fn is_hook_dll_staged(&self) -> bool {
        false
    }

    fn probe_process(&self) -> DiscoveredGameProcess {
        DiscoveredGameProcess::NotRunning
    }

    fn ensure_attached(&self, _pid: u32) -> Result<HookRuntimeSnapshot, CoreError> {
        Err(CoreError::Unsupported("game.errors.unsupportedOs".into()))
    }

    fn query_attached(&self, _pid: u32) -> Option<HookRuntimeSnapshot> {
        None
    }

    fn hook_is_present(&self, _pid: u32) -> bool {
        false
    }

    fn unmount_vpks(
        &self,
        _pid: u32,
        _paths: &[String],
        _expected_map: &HotplugMapState,
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        Err(CoreError::Unsupported("game.errors.unsupportedOs".into()))
    }

    fn apply_hotplug(
        &self,
        _pid: u32,
        _unmount_vpks: &[String],
        _mount_vpks: &[String],
        _desired_enabled_addon_vpks: &[String],
        _hints: &HotplugReloadHints,
        _options: &HotplugApplyOptions,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        Err(CoreError::Unsupported("game.errors.unsupportedOs".into()))
    }

    fn detach_hook(&self, _pid: u32) -> Result<(), CoreError> {
        Ok(())
    }

    fn spawn_game(
        &self,
        _exe_path: &Path,
        _game_root: &Path,
        _args: &[String],
    ) -> Result<u32, CoreError> {
        Err(CoreError::Unsupported("game.errors.unsupportedOs".into()))
    }

    fn launch_via_steam(&self, _steam_exe: &Path, _extra_args: &[String]) -> Result<(), CoreError> {
        Err(CoreError::Unsupported("game.errors.unsupportedOs".into()))
    }

    fn detect_steam_exe(&self, _hint_dir: Option<&Path>) -> Option<PathBuf> {
        None
    }
}

const AUTO_ATTACH_RETRY_COOLDOWN: Duration = Duration::from_secs(3);
const TERMINAL_AUTO_ATTACH_COOLDOWN: Duration = Duration::from_secs(3_600);
const RESOLVED_EXE_MISS_TTL: Duration = Duration::from_secs(3);
const LAUNCHING_GRACE_WINDOW: Duration = Duration::from_secs(30);
const HOOK_MAP_LOADING_GRACE_TIMEOUT: Duration = Duration::from_secs(60);
const HOOK_TRANSITION_GRACE_TIMEOUT: Duration = Duration::from_secs(45);
const GAME_INSTALL_MISMATCH: &str = "game.errors.gameInstallMismatch";

fn is_terminal_attach_error(msg: &str) -> bool {
    msg.contains("hookVtableConflict")
        || msg.contains("hookSelfCheckFailed")
        || msg.contains("hookDllMissing")
        || msg.contains("unsupportedOs")
}

struct ManagerState {
    cached_status: GameInstanceStatus,
    manually_detached_pid: Option<u32>,
    launching_until: Option<Instant>,
    auto_attach_backoff: Option<(u32, Instant, String)>,
    last_hooked_snapshot: Option<(u32, Instant, HookRuntimeSnapshot)>,
    startup_lock: Option<(Option<u32>, StartupLockedSet)>,
    startup_lock_loading_key: Option<String>,
    resolved_exe_cache: Option<(String, Option<String>, Option<String>, Instant)>,
}

pub struct MutationRpcGuard<'a> {
    counter: &'a AtomicUsize,
}

impl Drop for MutationRpcGuard<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct GameInstanceManager {
    bridge: Arc<dyn GameHookBridge>,
    events: Arc<dyn EventSink>,
    op_lock: Mutex<()>,
    mutation_in_flight: AtomicUsize,
    state: Mutex<ManagerState>,
}

impl GameInstanceManager {
    pub fn new(bridge: Arc<dyn GameHookBridge>, events: Arc<dyn EventSink>) -> Self {
        let hook_dll_staged = bridge.is_hook_dll_staged();
        Self {
            bridge,
            events,
            op_lock: Mutex::new(()),
            mutation_in_flight: AtomicUsize::new(0),
            state: Mutex::new(ManagerState {
                cached_status: GameInstanceStatus {
                    hook_dll_staged,
                    ..Default::default()
                },
                manually_detached_pid: None,
                launching_until: None,
                auto_attach_backoff: None,
                last_hooked_snapshot: None,
                startup_lock: None,
                startup_lock_loading_key: None,
                resolved_exe_cache: None,
            }),
        }
    }

    pub fn enter_mutation_rpc(&self) -> MutationRpcGuard<'_> {
        self.mutation_in_flight.fetch_add(1, Ordering::AcqRel);
        MutationRpcGuard {
            counter: &self.mutation_in_flight,
        }
    }

    pub fn snapshot_for_active_pid(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        if let Some(snap) = self.bridge.query_attached(pid) {
            self.record_hooked_snapshot(pid, &snap);
            return Some(snap);
        }
        self.map_loading_grace_snapshot(pid, true)
    }

    fn resolve_exe_path_cached(&self, cfg: &AppConfig) -> Option<String> {
        let loading_key = loading_dir_cache_key(cfg);
        let cached = {
            let st = self.state.lock().unwrap();
            st.resolved_exe_cache
                .as_ref()
                .filter(|(loading, override_path, _, _)| {
                    loading == &loading_key && override_path == &cfg.game_exe_path
                })
                .map(|(_, _, resolved, cached_at)| (resolved.clone(), *cached_at))
        };
        let configured_override = cfg
            .game_exe_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        if let Some((resolved, cached_at)) = cached {
            let override_is_live_file =
                configured_override.is_some_and(|override_path| Path::new(override_path).is_file());
            match resolved {
                Some(path)
                    if Path::new(&path).is_file()
                        && configured_override
                            .is_none_or(|override_path| win_vpk_paths_eq(override_path, &path)) =>
                {
                    return Some(path);
                }
                None if !override_is_live_file && cached_at.elapsed() < RESOLVED_EXE_MISS_TTL => {
                    return None;
                }
                _ => {}
            }
        }
        let resolved =
            resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
                .map(|p| p.exe_path.to_string_lossy().into_owned());
        self.state.lock().unwrap().resolved_exe_cache = Some((
            loading_key,
            cfg.game_exe_path.clone(),
            resolved.clone(),
            Instant::now(),
        ));
        resolved
    }

    pub(crate) fn matches_configured_install(
        &self,
        cfg: &AppConfig,
        running_exe: Option<&str>,
    ) -> bool {
        let expected = self.resolve_exe_path_cached(cfg);
        let Some(expected) = expected.as_deref() else {
            return false;
        };
        running_exe.is_some_and(|actual| {
            win_vpk_paths_eq(expected, actual)
                || match (
                    std::fs::canonicalize(expected),
                    std::fs::canonicalize(actual),
                ) {
                    (Ok(expected), Ok(actual)) => {
                        win_vpk_paths_eq(&expected.to_string_lossy(), &actual.to_string_lossy())
                    }
                    _ => false,
                }
        })
    }

    pub(crate) fn process_uses_managed_addons(
        &self,
        cfg: &AppConfig,
        process: &DiscoveredGameProcess,
    ) -> bool {
        let Some(pid) = process.pid() else {
            return false;
        };
        let Some(exe_path) = process.exe_path() else {
            return true;
        };
        if self.matches_configured_install(cfg, Some(exe_path)) {
            return true;
        }

        let managed_dirs = collect_managed_vpk_dir_prefixes(cfg, None);
        let in_managed_dir = |path: &str| {
            managed_dirs
                .iter()
                .any(|dir| strip_win_dir_prefix(path, dir).is_some())
        };
        {
            let state = self.state.lock().unwrap();
            if state
                .startup_lock
                .as_ref()
                .is_some_and(|(locked_pid, locked)| {
                    *locked_pid == Some(pid)
                        && locked.vpk_paths.iter().any(|path| in_managed_dir(path))
                })
            {
                return true;
            }
        }
        self.native_addon_dirs(pid, exe_path)
            .iter()
            .any(|game_dir| {
                in_managed_dir(game_dir)
                    || managed_dirs.iter().any(|managed| {
                        win_vpk_paths_eq(managed, game_dir)
                            || strip_win_dir_prefix(managed, game_dir).is_some()
                    })
            })
    }

    fn native_addon_dirs(&self, pid: u32, exe_path: &str) -> Vec<String> {
        let observed_mod_dir = {
            let state = self.state.lock().unwrap();
            state
                .last_hooked_snapshot
                .as_ref()
                .filter(|(cached_pid, _, _)| *cached_pid == pid)
                .map(|(_, _, snapshot)| snapshot.mod_dir.clone())
                .filter(|dir| !dir.trim().is_empty())
        };
        let mod_dir = observed_mod_dir.or_else(|| {
            Path::new(exe_path)
                .parent()
                .map(|parent| parent.join("left4dead2").to_string_lossy().into_owned())
        });
        collect_managed_vpk_dir_prefixes(&AppConfig::default(), mod_dir.as_deref())
    }

    fn scope_startup_locks(
        &self,
        cfg: &AppConfig,
        pid: u32,
        exe_path: Option<&str>,
        mut captured: StartupLockedSet,
    ) -> StartupLockedSet {
        let Some(exe_path) = exe_path else {
            return captured;
        };
        if self.matches_configured_install(cfg, Some(exe_path)) {
            return captured;
        }
        let native_dirs = self.native_addon_dirs(pid, exe_path);
        let in_native_dir = |path: &str| {
            native_dirs
                .iter()
                .any(|dir| strip_win_dir_prefix(path, dir).is_some())
        };
        let state = self.state.lock().unwrap();
        let existing = state
            .startup_lock
            .as_ref()
            .filter(|(old_pid, _)| *old_pid == Some(pid));
        let mounted = state
            .last_hooked_snapshot
            .as_ref()
            .filter(|(old_pid, _, _)| *old_pid == pid);
        captured.addon_ids.clear();
        captured.vpk_paths.retain(|path| {
            in_native_dir(path)
                || std::fs::canonicalize(path).is_ok_and(|target| {
                    in_native_dir(&normalize_win_vpk_path(&target.to_string_lossy()))
                })
                || existing.is_some_and(|(_, known)| known.vpk_paths.contains(path))
                || mounted.is_some_and(|(_, _, snapshot)| {
                    snapshot
                        .mounted_vpks
                        .iter()
                        .any(|vpk| win_vpk_paths_eq(vpk, path))
                })
        });
        captured
    }

    pub fn bridge(&self) -> &Arc<dyn GameHookBridge> {
        &self.bridge
    }

    pub fn cached_status(&self) -> GameInstanceStatus {
        self.state.lock().unwrap().cached_status.clone()
    }

    pub fn is_launching(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        match st.launching_until {
            Some(until) if Instant::now() < until => true,
            Some(_) => {
                st.launching_until = None;
                false
            }
            None => false,
        }
    }

    pub(crate) fn ensure_startup_lock_for_process<F>(
        &self,
        cfg: &AppConfig,
        process: &DiscoveredGameProcess,
        capture_fn: F,
    ) where
        F: FnOnce() -> StartupLockedSet,
    {
        let Some(pid) = process.pid() else { return };
        let loading_key = loading_dir_cache_key(cfg);
        let pending_launch = {
            let mut state = self.state.lock().unwrap();
            if state.startup_lock_loading_key.as_deref() != Some(loading_key.as_str()) {
                state.startup_lock = None;
                state.startup_lock_loading_key = None;
            }
            match &state.startup_lock {
                Some((None, locked)) => Some(locked.clone()),
                Some((Some(existing_pid), _)) if *existing_pid == pid => return,
                _ => None,
            }
        };
        let captured = self.scope_startup_locks(
            cfg,
            pid,
            process.exe_path(),
            pending_launch.unwrap_or_else(capture_fn),
        );
        let mut state = self.state.lock().unwrap();
        if !state
            .startup_lock
            .as_ref()
            .is_some_and(|(existing_pid, _)| *existing_pid == Some(pid))
        {
            state.startup_lock = Some((Some(pid), captured));
            state.startup_lock_loading_key = Some(loading_key);
        }
    }

    pub fn is_startup_locked(&self, addon_id: &AddonId, candidate_paths: &[String]) -> bool {
        let st = self.state.lock().unwrap();
        let Some((_, ref locked)) = st.startup_lock else {
            return false;
        };
        if locked.addon_ids.contains(addon_id) {
            return true;
        }
        candidate_paths
            .iter()
            .any(|p| locked.vpk_paths.contains(&normalize_lock_vpk_path(p)))
    }

    pub fn refresh_status(&self, cfg: &AppConfig) -> GameInstanceStatus {
        self.refresh_status_with_capture(cfg, StartupLockedSet::default)
    }

    pub fn refresh_status_with_capture<F>(
        &self,
        cfg: &AppConfig,
        capture_fn: F,
    ) -> GameInstanceStatus
    where
        F: FnOnce() -> StartupLockedSet,
    {
        let _guard = self.op_lock.lock().unwrap();
        self.refresh_status_locked(cfg, Some(capture_fn))
    }

    pub fn attach_manual(&self, cfg: &AppConfig) -> Result<GameInstanceStatus, CoreError> {
        let _guard = self.op_lock.lock().unwrap();
        if !cfg.enable_hotplug {
            let _ = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
            return Err(CoreError::Unsupported("game.errors.hotplugDisabled".into()));
        }

        let discovered = self.bridge.probe_process();
        match discovered {
            DiscoveredGameProcess::NotRunning => {
                let status = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                Err(CoreError::NotFound(
                    status
                        .last_error
                        .unwrap_or_else(|| "game.errors.notRunning".into()),
                ))
            }
            DiscoveredGameProcess::ElevationRequired { .. } => {
                let _ = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                Err(CoreError::Unsupported(
                    "game.errors.elevationRequired".into(),
                ))
            }
            DiscoveredGameProcess::SecuredInstance { .. } => {
                let _ = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                Err(CoreError::Unsupported(
                    "game.errors.insecureRequired".into(),
                ))
            }
            DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path,
                engine_ready,
            } => {
                if !self.matches_configured_install(cfg, exe_path.as_deref()) {
                    let _ = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                    return Err(CoreError::Conflict(GAME_INSTALL_MISMATCH.into()));
                }
                if !engine_ready {
                    let _ = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                    return Err(CoreError::Conflict("game.errors.engineNotReady".into()));
                }
                {
                    let mut st = self.state.lock().unwrap();
                    st.manually_detached_pid = None;
                    st.auto_attach_backoff = None;
                }
                let hook_dll_staged = self.bridge.is_hook_dll_staged();
                match self.bridge.ensure_attached(pid) {
                    Ok(snapshot) => {
                        self.record_hooked_snapshot(pid, &snapshot);
                        let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
                        self.publish_status(status.clone());
                        Ok(status)
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        self.record_auto_attach_failure(pid, msg.clone());
                        let status = GameInstanceStatus {
                            state: GameInstanceState::Error,
                            pid: Some(pid),
                            exe_path: exe_path.clone(),
                            resolved_exe_path: resolve_l4d2_game_paths(
                                Path::new(&cfg.loading_dir),
                                cfg.game_exe_path.as_deref(),
                            )
                            .map(|p| p.exe_path.to_string_lossy().into_owned())
                            .or(exe_path),
                            hook_dll_staged,
                            insecure_mode: true,
                            can_attach_hook: cfg.enable_hotplug && hook_dll_staged,
                            last_error: Some(msg),
                            ..Default::default()
                        };
                        self.publish_status(status);
                        Err(err)
                    }
                }
            }
        }
    }

    pub fn detach_manual_with_capture<F>(
        &self,
        cfg: &AppConfig,
        capture_fn: F,
    ) -> Result<GameInstanceStatus, CoreError>
    where
        F: FnOnce() -> StartupLockedSet,
    {
        let _guard = self.op_lock.lock().unwrap();
        let discovered = self.bridge.probe_process();
        if let DiscoveredGameProcess::InsecureInstance { pid, .. } = discovered {
            let locked_set = self
                .process_uses_managed_addons(cfg, &discovered)
                .then(|| self.scope_startup_locks(cfg, pid, discovered.exe_path(), capture_fn()));
            if let Err(err) = self.bridge.detach_hook(pid) {
                let mut status = self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None);
                if !matches!(status.state, GameInstanceState::Error) {
                    status.state = GameInstanceState::Error;
                    status.last_error = Some(err.to_string());
                    self.publish_status(status);
                }
                return Err(err);
            }
            let loading_key = loading_dir_cache_key(cfg);
            let mut st = self.state.lock().unwrap();
            st.manually_detached_pid = Some(pid);
            st.auto_attach_backoff = None;
            st.last_hooked_snapshot = None;
            if let Some(locked_set) = locked_set {
                st.startup_lock = Some((Some(pid), locked_set));
                st.startup_lock_loading_key = Some(loading_key);
            }
        }
        Ok(self.refresh_status_locked::<fn() -> StartupLockedSet>(cfg, None))
    }

    pub fn detach_manual(&self, cfg: &AppConfig) -> Result<GameInstanceStatus, CoreError> {
        self.detach_manual_with_capture(cfg, StartupLockedSet::default)
    }

    pub(crate) fn on_hotplug_settings_enabled<F>(
        &self,
        cfg: &AppConfig,
        capture_fn: F,
    ) -> GameInstanceStatus
    where
        F: FnOnce() -> StartupLockedSet,
    {
        let _guard = self.op_lock.lock().unwrap();
        {
            let mut st = self.state.lock().unwrap();
            st.manually_detached_pid = None;
            st.auto_attach_backoff = None;
        }
        self.refresh_status_locked(cfg, Some(capture_fn))
    }

    pub fn launch_game(
        &self,
        cfg: &AppConfig,
        req: &LaunchGameRequest,
        startup_set: StartupLockedSet,
    ) -> Result<GameInstanceStatus, CoreError> {
        let _guard = self.op_lock.lock().unwrap();
        if let Some(pid) = self.bridge.probe_running_only().pid() {
            return Err(CoreError::Conflict(format!(
                r#"i18n:game.errors.alreadyRunning:{{"pid":{pid}}}"#
            )));
        }
        if self.is_launching() {
            return Err(CoreError::Conflict("game.errors.alreadyLaunching".into()));
        }

        let resolved_paths =
            resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref());
        let user_extra_tokens = build_user_extra_tokens(cfg, req);
        let direct_args = build_direct_launch_args(cfg, req);
        let combined_has_insecure = direct_args
            .iter()
            .any(|tok| tok.eq_ignore_ascii_case("-insecure"));
        let has_exe_override = cfg
            .game_exe_path
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());

        let mut spawned_pid = None;
        let mut launched_via_steam = false;

        if cfg.inherit_steam_launch_args && !has_exe_override {
            let hint_dir =
                (!cfg.loading_dir.trim().is_empty()).then(|| Path::new(&cfg.loading_dir));
            if let Some(steam_exe) = self.bridge.detect_steam_exe(hint_dir) {
                self.bridge
                    .launch_via_steam(&steam_exe, &user_extra_tokens)?;
                launched_via_steam = true;
            }
        }

        if !launched_via_steam {
            let paths = resolved_paths
                .as_ref()
                .ok_or_else(|| CoreError::NotFound("game.errors.exeNotFound".into()))?;
            let pid = self
                .bridge
                .spawn_game(&paths.exe_path, &paths.game_root, &direct_args)?;
            spawned_pid = Some(pid);
        }

        let resolved_exe_str = resolved_paths
            .as_ref()
            .map(|p| p.exe_path.to_string_lossy().into_owned());
        {
            let loading_key = loading_dir_cache_key(cfg);
            let mut st = self.state.lock().unwrap();
            st.manually_detached_pid = None;
            st.launching_until = Some(Instant::now() + LAUNCHING_GRACE_WINDOW);
            st.auto_attach_backoff = None;
            st.last_hooked_snapshot = None;
            st.startup_lock = Some((spawned_pid, startup_set));
            st.startup_lock_loading_key = Some(loading_key.clone());
            st.resolved_exe_cache = Some((
                loading_key,
                cfg.game_exe_path.clone(),
                resolved_exe_str.clone(),
                Instant::now(),
            ));
        }

        let status = GameInstanceStatus {
            state: GameInstanceState::Launching,
            phase: GameSessionPhase::Unknown,
            pid: spawned_pid,
            exe_path: spawned_pid.and_then(|_| resolved_exe_str.clone()),
            resolved_exe_path: resolved_exe_str,
            hook_dll_staged: self.bridge.is_hook_dll_staged(),
            insecure_mode: combined_has_insecure,
            can_attach_hook: false,
            hook_attached: false,
            hook_protocol_version: None,
            current_map: None,
            current_game_mode: None,
            sv_pure_level: 0,
            server_vanilla_mode: false,
            addons_restricted_by_server: false,
            mounted_vpk_count: 0,
            mounted_addon_vpks: Vec::new(),
            pending_main_menu_sync: false,
            last_error: None,
        };
        self.publish_status(status.clone());
        Ok(status)
    }

    pub(crate) fn active_hook_session(
        &self,
        cfg: &AppConfig,
    ) -> Result<Option<(u32, HookRuntimeSnapshot)>, CoreError> {
        if !cfg.enable_hotplug {
            return Ok(None);
        }
        let _guard = self.op_lock.lock().unwrap();
        let discovered = self.bridge.probe_process();
        let DiscoveredGameProcess::InsecureInstance {
            pid,
            exe_path,
            engine_ready,
        } = discovered
        else {
            return Ok(None);
        };
        if !self.matches_configured_install(cfg, exe_path.as_deref()) {
            return Ok(None);
        }

        if let Some(snapshot) = self.bridge.query_attached(pid) {
            self.record_hooked_snapshot(pid, &snapshot);
            self.clear_auto_attach_backoff(pid);
            let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
            self.publish_status(status);
            return Ok(Some((pid, snapshot)));
        }

        let manually_detached = self.state.lock().unwrap().manually_detached_pid == Some(pid);
        if !manually_detached {
            if let Some(grace_snap) = self.map_loading_grace_snapshot(pid, engine_ready) {
                let status = self.status_from_snapshot(cfg, exe_path, &grace_snap);
                self.publish_status(status);
                return Ok(Some((pid, grace_snap)));
            }
        }

        if cfg.enable_live_hotplug
            && !manually_detached
            && engine_ready
            && self.bridge.is_hook_dll_staged()
        {
            if let Some(cached_err) = self.active_backoff_error(pid) {
                return Err(CoreError::Conflict(cached_err));
            }
            match self.bridge.ensure_attached(pid) {
                Ok(snapshot) => {
                    self.record_hooked_snapshot(pid, &snapshot);
                    self.clear_auto_attach_backoff(pid);
                    let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
                    self.publish_status(status);
                    return Ok(Some((pid, snapshot)));
                }
                Err(err) => {
                    self.record_auto_attach_failure(pid, err.to_string());
                    return Err(err);
                }
            }
        }

        Ok(None)
    }

    pub(crate) fn attached_hook_session_only(
        &self,
        cfg: &AppConfig,
    ) -> Option<(u32, HookRuntimeSnapshot)> {
        if !cfg.enable_hotplug {
            return None;
        }
        let _guard = self.op_lock.lock().unwrap();
        let DiscoveredGameProcess::InsecureInstance {
            pid,
            exe_path,
            engine_ready,
        } = self.bridge.probe_process()
        else {
            return None;
        };
        if !self.matches_configured_install(cfg, exe_path.as_deref()) {
            return None;
        }
        if let Some(snapshot) = self.bridge.query_attached(pid) {
            self.record_hooked_snapshot(pid, &snapshot);
            self.clear_auto_attach_backoff(pid);
            let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
            self.publish_status(status);
            return Some((pid, snapshot));
        }
        let manually_detached = self.state.lock().unwrap().manually_detached_pid == Some(pid);
        if !manually_detached {
            if let Some(grace_snap) = self.map_loading_grace_snapshot(pid, engine_ready) {
                let status = self.status_from_snapshot(cfg, exe_path, &grace_snap);
                self.publish_status(status);
                return Some((pid, grace_snap));
            }
        }
        None
    }

    pub(crate) fn update_from_snapshot(&self, cfg: &AppConfig, snapshot: &HookRuntimeSnapshot) {
        self.record_hooked_snapshot(snapshot.pid, snapshot);
        let exe_path = self.state.lock().unwrap().cached_status.exe_path.clone();
        let status = self.status_from_snapshot(cfg, exe_path, snapshot);
        self.publish_status(status);
    }

    fn record_hooked_snapshot(&self, pid: u32, snapshot: &HookRuntimeSnapshot) {
        let mut st = self.state.lock().unwrap();
        st.last_hooked_snapshot = Some((pid, Instant::now(), snapshot.clone()));
    }

    fn unmodified_cached_snapshot(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let st = self.state.lock().unwrap();
        let (cached_pid, last_seen, ref snap) = *st.last_hooked_snapshot.as_ref()?;
        (cached_pid == pid && last_seen.elapsed() <= HOOK_MAP_LOADING_GRACE_TIMEOUT)
            .then(|| snap.clone())
    }

    fn map_loading_grace_snapshot(
        &self,
        pid: u32,
        engine_ready: bool,
    ) -> Option<HookRuntimeSnapshot> {
        if !self.bridge.hook_is_present(pid) {
            let mut st = self.state.lock().unwrap();
            if st
                .last_hooked_snapshot
                .as_ref()
                .is_some_and(|(cached_pid, _, _)| *cached_pid == pid)
            {
                st.last_hooked_snapshot = None;
            }
            return None;
        }
        let mut st = self.state.lock().unwrap();
        let (cached_pid, last_seen, mut loading_snap) = st.last_hooked_snapshot.clone()?;
        if cached_pid != pid {
            st.last_hooked_snapshot = None;
            return None;
        }
        let grace = if loading_snap.session_phase() == GameSessionPhase::LoadingMap || !engine_ready
        {
            HOOK_MAP_LOADING_GRACE_TIMEOUT
        } else {
            HOOK_TRANSITION_GRACE_TIMEOUT
        };
        if last_seen.elapsed() <= grace {
            let was_connected = loading_snap.is_connected;
            loading_snap.is_connected = true;
            loading_snap.is_in_game = false;
            if !was_connected {
                loading_snap.level_name.clear();
                loading_snap.level_name_short.clear();
            }
            Some(loading_snap)
        } else {
            st.last_hooked_snapshot = None;
            None
        }
    }

    fn active_backoff_error(&self, pid: u32) -> Option<String> {
        let mut st = self.state.lock().unwrap();
        match &st.auto_attach_backoff {
            Some((backoff_pid, until, msg)) if *backoff_pid == pid && Instant::now() < *until => {
                Some(msg.clone())
            }
            Some(_) => {
                st.auto_attach_backoff = None;
                None
            }
            None => None,
        }
    }

    fn record_auto_attach_failure(&self, pid: u32, message: String) {
        let cooldown = if is_terminal_attach_error(&message) {
            TERMINAL_AUTO_ATTACH_COOLDOWN
        } else {
            AUTO_ATTACH_RETRY_COOLDOWN
        };
        let mut st = self.state.lock().unwrap();
        st.auto_attach_backoff = Some((pid, Instant::now() + cooldown, message));
    }

    fn clear_auto_attach_backoff(&self, pid: u32) {
        let mut st = self.state.lock().unwrap();
        if st
            .auto_attach_backoff
            .as_ref()
            .is_some_and(|(p, _, _)| *p == pid)
        {
            st.auto_attach_backoff = None;
        }
    }

    fn refresh_status_locked<F>(&self, cfg: &AppConfig, capture_fn: Option<F>) -> GameInstanceStatus
    where
        F: FnOnce() -> StartupLockedSet,
    {
        let resolved_exe_path = self.resolve_exe_path_cached(cfg);
        let hook_dll_staged = self.bridge.is_hook_dll_staged();
        let has_active_hook_cache = self.state.lock().unwrap().last_hooked_snapshot.is_some();
        let discovered = self
            .bridge
            .probe_process_for_monitor(cfg.enable_hotplug || has_active_hook_cache);

        let matches_install = self.matches_configured_install(cfg, discovered.exe_path());
        if matches_install || self.process_uses_managed_addons(cfg, &discovered) {
            if let Some(cap) = capture_fn {
                self.ensure_startup_lock_for_process(cfg, &discovered, cap);
            }
        }

        let status = match discovered {
            DiscoveredGameProcess::NotRunning => {
                let mut st = self.state.lock().unwrap();
                if let Some(until) = st.launching_until {
                    if Instant::now() < until {
                        let mut launching = st.cached_status.clone();
                        launching.resolved_exe_path =
                            resolved_exe_path.or(launching.resolved_exe_path);
                        return launching;
                    }
                    st.launching_until = None;
                }
                st.manually_detached_pid = None;
                st.auto_attach_backoff = None;
                st.last_hooked_snapshot = None;
                st.startup_lock = None;
                st.startup_lock_loading_key = None;
                GameInstanceStatus {
                    state: GameInstanceState::Stopped,
                    resolved_exe_path,
                    hook_dll_staged,
                    ..Default::default()
                }
            }
            DiscoveredGameProcess::ElevationRequired { pid, exe_path } => {
                {
                    let mut st = self.state.lock().unwrap();
                    st.launching_until = None;
                    st.auto_attach_backoff = None;
                    st.last_hooked_snapshot = None;
                }
                let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                GameInstanceStatus {
                    state: GameInstanceState::ElevationRequired,
                    pid: Some(pid),
                    exe_path,
                    resolved_exe_path,
                    hook_dll_staged,
                    last_error: cfg
                        .enable_hotplug
                        .then(|| "game.errors.elevationRequired".into()),
                    ..Default::default()
                }
            }
            DiscoveredGameProcess::SecuredInstance { pid, exe_path } => {
                {
                    let mut st = self.state.lock().unwrap();
                    st.launching_until = None;
                    st.auto_attach_backoff = None;
                    st.last_hooked_snapshot = None;
                }
                let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                GameInstanceStatus {
                    state: GameInstanceState::RunningSecured,
                    pid: Some(pid),
                    exe_path,
                    resolved_exe_path,
                    hook_dll_staged,
                    ..Default::default()
                }
            }
            DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path,
                engine_ready,
            } => {
                let manually_detached = {
                    let mut st = self.state.lock().unwrap();
                    st.launching_until = None;
                    if st
                        .auto_attach_backoff
                        .as_ref()
                        .is_some_and(|(p, _, _)| *p != pid)
                    {
                        st.auto_attach_backoff = None;
                    }
                    if st
                        .last_hooked_snapshot
                        .as_ref()
                        .is_some_and(|(p, _, _)| *p != pid)
                    {
                        st.last_hooked_snapshot = None;
                    }
                    if st.manually_detached_pid.is_some_and(|old| old != pid) {
                        st.manually_detached_pid = None;
                    }
                    st.manually_detached_pid == Some(pid)
                };

                if !cfg.enable_hotplug {
                    if self.bridge.hook_is_present(pid) {
                        if let Err(err) = self.bridge.detach_hook(pid) {
                            let still_present = self.bridge.hook_is_present(pid);
                            if !still_present {
                                self.state.lock().unwrap().last_hooked_snapshot = None;
                            }
                            let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                            let status = GameInstanceStatus {
                                state: GameInstanceState::Error,
                                pid: Some(pid),
                                exe_path,
                                resolved_exe_path,
                                hook_dll_staged,
                                insecure_mode: true,
                                hook_attached: still_present,
                                can_attach_hook: false,
                                last_error: Some(err.to_string()),
                                ..Default::default()
                            };
                            self.publish_status(status.clone());
                            return status;
                        }
                    }
                    self.state.lock().unwrap().last_hooked_snapshot = None;
                    let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                    GameInstanceStatus {
                        state: GameInstanceState::RunningInsecureUnattached,
                        pid: Some(pid),
                        exe_path,
                        resolved_exe_path,
                        hook_dll_staged,
                        insecure_mode: true,
                        can_attach_hook: false,
                        ..Default::default()
                    }
                } else if !matches_install {
                    let snapshot = if let Some(snapshot) = self.bridge.query_attached(pid) {
                        self.record_hooked_snapshot(pid, &snapshot);
                        Some(snapshot)
                    } else {
                        // A blocked status query can be temporary. Keep the last managed
                        // hook detachable until we successfully detach it or lose the process.
                        self.state
                            .lock()
                            .unwrap()
                            .last_hooked_snapshot
                            .as_ref()
                            .filter(|(cached_pid, _, _)| *cached_pid == pid)
                            .map(|(_, _, snapshot)| snapshot.clone())
                    };
                    let mut status = if let Some(snapshot) = snapshot {
                        self.status_from_snapshot(cfg, exe_path, &snapshot)
                    } else {
                        GameInstanceStatus {
                            pid: Some(pid),
                            exe_path,
                            resolved_exe_path,
                            hook_dll_staged,
                            hook_attached: self.bridge.hook_is_present(pid),
                            insecure_mode: true,
                            ..Default::default()
                        }
                    };
                    status.state = GameInstanceState::Error;
                    status.last_error = Some(GAME_INSTALL_MISMATCH.into());
                    status
                } else if self.mutation_in_flight.load(Ordering::Acquire) > 0 {
                    if let Some(cached_snap) = (!manually_detached)
                        .then(|| self.unmodified_cached_snapshot(pid))
                        .flatten()
                    {
                        self.status_from_snapshot(cfg, exe_path, &cached_snap)
                    } else {
                        self.state.lock().unwrap().cached_status.clone()
                    }
                } else if let Some(snapshot) = self.bridge.query_attached(pid) {
                    self.record_hooked_snapshot(pid, &snapshot);
                    self.clear_auto_attach_backoff(pid);
                    self.status_from_snapshot(cfg, exe_path, &snapshot)
                } else if let Some(grace_snap) = (!manually_detached)
                    .then(|| self.map_loading_grace_snapshot(pid, engine_ready))
                    .flatten()
                {
                    self.status_from_snapshot(cfg, exe_path, &grace_snap)
                } else if !engine_ready {
                    let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                    GameInstanceStatus {
                        state: GameInstanceState::WaitingForEngine,
                        pid: Some(pid),
                        exe_path,
                        resolved_exe_path,
                        hook_dll_staged,
                        insecure_mode: true,
                        can_attach_hook: false,
                        ..Default::default()
                    }
                } else if cfg.enable_live_hotplug && !manually_detached && hook_dll_staged {
                    let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                    if let Some(cached_err) = self.active_backoff_error(pid) {
                        GameInstanceStatus {
                            state: GameInstanceState::Error,
                            pid: Some(pid),
                            exe_path,
                            resolved_exe_path,
                            hook_dll_staged,
                            insecure_mode: true,
                            can_attach_hook: hook_dll_staged,
                            last_error: Some(cached_err),
                            ..Default::default()
                        }
                    } else {
                        match self.bridge.ensure_attached(pid) {
                            Ok(snapshot) => {
                                self.record_hooked_snapshot(pid, &snapshot);
                                self.clear_auto_attach_backoff(pid);
                                self.status_from_snapshot(cfg, exe_path, &snapshot)
                            }
                            Err(err) => {
                                let msg = err.to_string();
                                self.record_auto_attach_failure(pid, msg.clone());
                                GameInstanceStatus {
                                    state: GameInstanceState::Error,
                                    pid: Some(pid),
                                    exe_path,
                                    resolved_exe_path,
                                    hook_dll_staged,
                                    insecure_mode: true,
                                    can_attach_hook: hook_dll_staged,
                                    last_error: Some(msg),
                                    ..Default::default()
                                }
                            }
                        }
                    }
                } else {
                    let resolved_exe_path = resolved_exe_path.or_else(|| exe_path.clone());
                    GameInstanceStatus {
                        state: GameInstanceState::RunningInsecureUnattached,
                        pid: Some(pid),
                        exe_path,
                        resolved_exe_path,
                        hook_dll_staged,
                        insecure_mode: true,
                        can_attach_hook: hook_dll_staged,
                        ..Default::default()
                    }
                }
            }
        };

        self.publish_status(status.clone());
        status
    }

    fn status_from_snapshot(
        &self,
        cfg: &AppConfig,
        exe_path: Option<String>,
        snapshot: &HookRuntimeSnapshot,
    ) -> GameInstanceStatus {
        let resolved_exe_path = self
            .resolve_exe_path_cached(cfg)
            .or_else(|| exe_path.clone());

        let managed_prefixes = collect_managed_vpk_dir_prefixes(cfg, Some(&snapshot.mod_dir));
        let active_vpks = if snapshot.is_connected {
            head_mounted_vpks(&snapshot.mounted_vpks)
        } else {
            snapshot.mounted_vpks.as_slice()
        };
        let mounted_addon_vpks: Vec<String> = active_vpks
            .iter()
            .filter(|p| {
                let norm = normalize_win_vpk_path(p);
                if !managed_prefixes.is_empty() {
                    managed_prefixes
                        .iter()
                        .any(|prefix| strip_win_dir_prefix(&norm, prefix).is_some())
                } else {
                    norm.to_lowercase().contains("\\addons\\")
                }
            })
            .cloned()
            .collect();
        let mounted_vpk_count = mounted_addon_vpks.len();

        GameInstanceStatus {
            state: GameInstanceState::HookReady,
            phase: snapshot.session_phase(),
            pid: Some(snapshot.pid),
            exe_path,
            resolved_exe_path,
            hook_dll_staged: self.bridge.is_hook_dll_staged(),
            insecure_mode: snapshot.insecure_verified,
            can_attach_hook: false,
            hook_attached: true,
            hook_protocol_version: Some(snapshot.protocol_version),
            current_map: (snapshot.is_connected && !snapshot.level_name_short.trim().is_empty())
                .then(|| snapshot.level_name_short.clone()),
            current_game_mode: (snapshot.is_connected && !snapshot.game_mode.trim().is_empty())
                .then(|| snapshot.game_mode.trim().to_string()),
            sv_pure_level: if snapshot.is_connected {
                snapshot.sv_pure_level
            } else {
                0
            },
            server_vanilla_mode: snapshot.is_connected && snapshot.server_vanilla_mode,
            addons_restricted_by_server: snapshot.addons_restricted_by_server(),
            mounted_vpk_count,
            mounted_addon_vpks,
            pending_main_menu_sync: snapshot.dirty_in_game,
            last_error: None,
        }
    }

    fn publish_status(&self, status: GameInstanceStatus) {
        let changed = {
            let mut st = self.state.lock().unwrap();
            if st.cached_status == status {
                false
            } else {
                st.cached_status = status.clone();
                true
            }
        };
        if changed {
            self.events
                .emit(CoreEvent::GameInstanceStatusChanged { status });
        }
    }
}

pub(crate) fn default_hooks_search_dirs(
    exe_dir: Option<&Path>,
    runtime_hooks_dir: &Path,
) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(2);
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("l4a").join("hooks"));
    }
    if !dirs.iter().any(|d| d == runtime_hooks_dir) {
        dirs.push(runtime_hooks_dir.to_path_buf());
    }
    dirs
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn is_l4a_workspace_root(dir: &Path) -> bool {
    dir.join("crates")
        .join("l4a-game-hook")
        .join("Cargo.toml")
        .is_file()
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn resolve_hook_dll_source_from_dirs(
    hooks_dirs: &[PathBuf],
    exe_dir: &Path,
    cwd: Option<&Path>,
    allow_dev_workspace_fallback: bool,
) -> Option<PathBuf> {
    const DEV_GAME_HOOK_REL_PATHS: &[&str] = &[
        "l4a/hooks/l4a-game-hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-msvc/release/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-gnu/release/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-gnu/debug/l4a_game_hook.dll",
        "target/i686-pc-windows-msvc/release/l4a_game_hook.dll",
        "target/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
        "target/i686-pc-windows-gnu/release/l4a_game_hook.dll",
        "target/i686-pc-windows-gnu/debug/l4a_game_hook.dll",
    ];

    for hooks_dir in hooks_dirs {
        let staged = hooks_dir.join("l4a-game-hook.dll");
        if staged.is_file() {
            return Some(staged);
        }
    }

    if !allow_dev_workspace_fallback {
        return None;
    }

    // 开发态回退：仅在确认命中 Left4Addons Cargo 工作区根目录时读取编译出的 32 位 DLL，避免越界向上加载
    for ancestor in exe_dir.ancestors().take(5) {
        if !is_l4a_workspace_root(ancestor) {
            continue;
        }
        for rel in DEV_GAME_HOOK_REL_PATHS {
            let candidate = ancestor.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(cwd) = cwd {
        for ancestor in cwd.ancestors().take(3) {
            if !is_l4a_workspace_root(ancestor) {
                continue;
            }
            for rel in DEV_GAME_HOOK_REL_PATHS {
                let candidate = ancestor.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

fn push_launch_tokens_dedup_flags(args: &mut Vec<String>, raw: &str) {
    let mut iter = split_command_line_tokens(raw).into_iter().peekable();
    while let Some(tok) = iter.next() {
        if tok.is_empty() || tok.eq_ignore_ascii_case("-steam") {
            continue;
        }
        if tok.eq_ignore_ascii_case("-game")
            && iter
                .peek()
                .is_some_and(|next| next.eq_ignore_ascii_case("left4dead2"))
        {
            iter.next();
            continue;
        }
        if (tok.eq_ignore_ascii_case("-insecure")
            || tok.eq_ignore_ascii_case("-novid")
            || tok.eq_ignore_ascii_case("-console"))
            && args
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&tok))
        {
            continue;
        }
        args.push(tok);
    }
}

pub fn build_user_extra_tokens(cfg: &AppConfig, req: &LaunchGameRequest) -> Vec<String> {
    let mut args = Vec::new();
    let raw_extra = req
        .extra_args
        .as_deref()
        .unwrap_or(cfg.game_launch_args.as_str());
    push_launch_tokens_dedup_flags(&mut args, raw_extra);

    if let Some(map) = req.map.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        let mut map_tokens = split_command_line_tokens(map);
        if map_tokens
            .first()
            .is_some_and(|t| t.eq_ignore_ascii_case("+map"))
        {
            map_tokens.remove(0);
        }
        if !map_tokens.is_empty() {
            args.push("+map".to_string());
            args.extend(map_tokens);
        }
    }

    args
}

pub fn build_direct_launch_args(cfg: &AppConfig, req: &LaunchGameRequest) -> Vec<String> {
    let mut args = vec![
        "-steam".to_string(),
        "-game".to_string(),
        "left4dead2".to_string(),
    ];

    let raw_extra = req
        .extra_args
        .as_deref()
        .unwrap_or(cfg.game_launch_args.as_str());
    push_launch_tokens_dedup_flags(&mut args, raw_extra);

    if let Some(map) = req.map.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        let mut map_tokens = split_command_line_tokens(map);
        if map_tokens
            .first()
            .is_some_and(|t| t.eq_ignore_ascii_case("+map"))
        {
            map_tokens.remove(0);
        }
        if !map_tokens.is_empty() {
            args.push("+map".to_string());
            args.extend(map_tokens);
        }
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_launch_args_do_not_force_insecure_and_preserve_user_flags() {
        let cfg = AppConfig {
            game_launch_args: "-dev -novid".into(),
            inherit_steam_launch_args: false,
            ..Default::default()
        };
        let args_without_insecure = build_direct_launch_args(
            &cfg,
            &LaunchGameRequest {
                extra_args: None,
                map: Some("c1m1_hotel".into()),
            },
        );
        assert_eq!(
            args_without_insecure,
            vec![
                "-steam",
                "-game",
                "left4dead2",
                "-dev",
                "-novid",
                "+map",
                "c1m1_hotel",
            ]
        );
    }

    #[test]
    fn user_extra_tokens_deduplicate_flags_and_format_map_command() {
        let cfg = AppConfig {
            game_launch_args: "-novid -novid".into(),
            ..Default::default()
        };
        let args = build_user_extra_tokens(
            &cfg,
            &LaunchGameRequest {
                extra_args: None,
                map: Some("+map c1m1_hotel versus".into()),
            },
        );
        assert_eq!(args, vec!["-novid", "+map", "c1m1_hotel", "versus"]);
    }

    #[test]
    fn refresh_during_inflight_mutation_preserves_main_menu_phase() {
        let installation = tempfile::tempdir().unwrap();
        let executable = installation.path().join("left4dead2.exe");
        std::fs::write(&executable, b"fake game executable").unwrap();
        let exe_path = executable.to_string_lossy().into_owned();
        let hook = Arc::new(mock::MockGameHookBridge::new());
        hook.set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 5501,
            exe_path: Some(exe_path.clone()),
            engine_ready: true,
        });
        let manager = GameInstanceManager::new(hook, Arc::new(crate::engine::NullEventSink));
        let cfg = AppConfig {
            enable_hotplug: true,
            enable_live_hotplug: true,
            game_exe_path: Some(exe_path),
            ..Default::default()
        };

        let initial = manager.refresh_status(&cfg);
        assert_eq!(initial.state, GameInstanceState::HookReady);
        assert_eq!(initial.phase, GameSessionPhase::MainMenu);

        let _guard = manager.enter_mutation_rpc();
        let during_mutation = manager.refresh_status(&cfg);
        assert_eq!(during_mutation.state, GameInstanceState::HookReady);
        assert_eq!(
            during_mutation.phase,
            GameSessionPhase::MainMenu,
            "background monitor refresh during an in-flight mutation RPC must not flicker to LoadingMap"
        );
    }

    #[test]
    fn unexpected_hook_drop_and_failed_detach_do_not_hide_hook_state() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("left4dead2.exe");
        std::fs::write(&exe, b"fake").unwrap();
        let exe_str = exe.to_string_lossy().into_owned();
        let hook = Arc::new(mock::MockGameHookBridge::new());
        hook.set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 6601,
            exe_path: Some(exe_str.clone()),
            engine_ready: true,
        });
        let manager =
            GameInstanceManager::new(hook.clone(), Arc::new(crate::engine::NullEventSink));
        let cfg = AppConfig {
            enable_hotplug: true,
            enable_live_hotplug: true,
            game_exe_path: Some(exe_str),
            ..Default::default()
        };

        let attached = manager.refresh_status(&cfg);
        assert_eq!(attached.state, GameInstanceState::HookReady);

        // Simulate hook DLL disappearing from the process unexpectedly while connected/running.
        hook.detach_hook(6601).unwrap();
        let mut live_off_cfg = cfg.clone();
        live_off_cfg.enable_live_hotplug = false;
        let dropped = manager.refresh_status(&live_off_cfg);
        assert_eq!(
            dropped.state,
            GameInstanceState::RunningInsecureUnattached,
            "grace snapshot must not claim HookReady when hook_is_present is false"
        );
        assert!(!dropped.hook_attached);

        // Reattach and simulate detach_hook failure -> state must surface Error instead of false clean detach.
        let attached2 = manager.refresh_status(&cfg);
        assert_eq!(attached2.state, GameInstanceState::HookReady);
        hook.set_detach_error(Some("game.errors.hookDetachConflict".into()));
        assert!(manager.detach_manual(&cfg).is_err());
        assert_eq!(manager.cached_status().state, GameInstanceState::Error);

        let mut disabled_cfg = cfg;
        disabled_cfg.enable_hotplug = false;
        let err_status = manager.refresh_status(&disabled_cfg);
        assert_eq!(err_status.state, GameInstanceState::Error);
        assert!(err_status.hook_attached);
    }

    #[test]
    fn resolves_game_hook_dll_from_l4a_hooks_dir_and_blocks_unanchored_parent_planting() {
        let dir = tempfile::tempdir().unwrap();
        let parent_downloads = dir.path().join("Downloads");
        let exe_dir = parent_downloads.join("Left4Addons");
        let runtime_hooks = exe_dir.join("l4a").join("hooks");
        let search_dirs = default_hooks_search_dirs(Some(&exe_dir), &runtime_hooks);
        assert_eq!(search_dirs, vec![exe_dir.join("l4a").join("hooks")]);

        // Legacy `./hook/l4a-game-hook.dll` and unanchored parent `Downloads/l4a/hooks/...` must not be picked up.
        let legacy_dir = exe_dir.join("hook");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(legacy_dir.join("l4a-game-hook.dll"), b"legacy").unwrap();
        let planted_parent_hooks = parent_downloads.join("l4a").join("hooks");
        std::fs::create_dir_all(&planted_parent_hooks).unwrap();
        std::fs::write(planted_parent_hooks.join("l4a-game-hook.dll"), b"planted").unwrap();

        assert_eq!(
            resolve_hook_dll_source_from_dirs(
                &search_dirs,
                &exe_dir,
                Some(&parent_downloads),
                false
            ),
            None
        );
        assert_eq!(
            resolve_hook_dll_source_from_dirs(
                &search_dirs,
                &exe_dir,
                Some(&parent_downloads),
                true
            ),
            None
        );

        // Verified Cargo workspace root fallback works in dev mode (`allow_dev_workspace_fallback = true`),
        // and remains disabled in release mode (`false`).
        let fake_ws = dir.path().join("ws");
        let ws_marker = fake_ws
            .join("crates")
            .join("l4a-game-hook")
            .join("Cargo.toml");
        std::fs::create_dir_all(ws_marker.parent().unwrap()).unwrap();
        std::fs::write(&ws_marker, b"[package]\nname = \"l4a-game-hook\"\n").unwrap();
        let ws_built_dll =
            fake_ws.join("src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll");
        std::fs::create_dir_all(ws_built_dll.parent().unwrap()).unwrap();
        std::fs::write(&ws_built_dll, b"dev-built").unwrap();
        let dev_exe_dir = fake_ws.join("target").join("debug");
        let dev_search_dirs =
            default_hooks_search_dirs(Some(&dev_exe_dir), &fake_ws.join("l4a").join("hooks"));
        assert_eq!(
            resolve_hook_dll_source_from_dirs(&dev_search_dirs, &dev_exe_dir, None, false),
            None
        );
        assert_eq!(
            resolve_hook_dll_source_from_dirs(&dev_search_dirs, &dev_exe_dir, None, true),
            Some(ws_built_dll)
        );

        // Separate fallback runtime hooks dir (e.g. dev mode or fallback `%APPDATA%/.../l4a/hooks`).
        let fallback_hooks = dir.path().join("runtime-l4a").join("hooks");
        let dual_dirs = default_hooks_search_dirs(Some(&exe_dir), &fallback_hooks);
        assert_eq!(
            dual_dirs,
            vec![exe_dir.join("l4a").join("hooks"), fallback_hooks.clone()]
        );

        std::fs::create_dir_all(&fallback_hooks).unwrap();
        let fallback_dll = fallback_hooks.join("l4a-game-hook.dll");
        std::fs::write(&fallback_dll, b"fallback").unwrap();
        assert_eq!(
            resolve_hook_dll_source_from_dirs(&dual_dirs, &exe_dir, None, false),
            Some(fallback_dll)
        );

        std::fs::create_dir_all(&runtime_hooks).unwrap();
        let primary_dll = runtime_hooks.join("l4a-game-hook.dll");
        std::fs::write(&primary_dll, b"primary").unwrap();
        assert_eq!(
            resolve_hook_dll_source_from_dirs(&dual_dirs, &exe_dir, None, false),
            Some(primary_dll)
        );
    }
}
