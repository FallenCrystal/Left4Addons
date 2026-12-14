use super::launch::collect_managed_vpk_dir_prefixes;
use super::{normalize_lock_vpk_path, DiscoveredGameProcess, GameHookBridge, StartupLockedSet};
use crate::engine::EventSink;
use crate::steam::resolve_l4d2_game_paths;
use l4a_protocol::{
    normalize_win_vpk_path, strip_win_dir_prefix, win_vpk_paths_eq, AddonId, AppConfig,
    GameInstanceStatus, GameSessionPhase, HookRuntimeSnapshot,
};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) const AUTO_ATTACH_RETRY_COOLDOWN: Duration = Duration::from_secs(3);
pub(super) const TERMINAL_AUTO_ATTACH_COOLDOWN: Duration = Duration::from_secs(3_600);
pub(super) const RESOLVED_EXE_MISS_TTL: Duration = Duration::from_secs(3);
pub(super) const LAUNCHING_GRACE_WINDOW: Duration = Duration::from_secs(30);
pub(super) const HOOK_MAP_LOADING_GRACE_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const HOOK_TRANSITION_GRACE_TIMEOUT: Duration = Duration::from_secs(45);
pub(super) const GAME_INSTALL_MISMATCH: &str = "game.errors.gameInstallMismatch";

pub(super) fn loading_dir_cache_key(cfg: &AppConfig) -> String {
    std::fs::canonicalize(&cfg.loading_dir)
        .map(|target| target.to_string_lossy().into_owned())
        .unwrap_or_else(|_| cfg.loading_dir.clone())
}

fn is_terminal_attach_error(msg: &str) -> bool {
    msg.contains("hookVtableConflict")
        || msg.contains("hookSelfCheckFailed")
        || msg.contains("hookDllMissing")
        || msg.contains("unsupportedOs")
}

pub(super) struct ManagerState {
    pub(super) cached_status: GameInstanceStatus,
    pub(super) manually_detached_pid: Option<u32>,
    pub(super) launching_until: Option<Instant>,
    pub(super) auto_attach_backoff: Option<(u32, Instant, String)>,
    pub(super) last_hooked_snapshot: Option<(u32, Instant, HookRuntimeSnapshot)>,
    pub(super) startup_lock: Option<(Option<u32>, StartupLockedSet)>,
    pub(super) startup_lock_loading_key: Option<String>,
    pub(super) resolved_exe_cache: Option<(String, Option<String>, Option<String>, Instant)>,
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
    pub(super) bridge: Arc<dyn GameHookBridge>,
    pub(super) events: Arc<dyn EventSink>,
    pub(super) op_lock: Mutex<()>,
    pub(super) mutation_in_flight: AtomicUsize,
    pub(super) state: Mutex<ManagerState>,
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

    pub(super) fn resolve_exe_path_cached(&self, cfg: &AppConfig) -> Option<String> {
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

    pub(super) fn scope_startup_locks(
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

    pub(crate) fn update_from_snapshot(&self, cfg: &AppConfig, snapshot: &HookRuntimeSnapshot) {
        self.record_hooked_snapshot(snapshot.pid, snapshot);
        let exe_path = self.state.lock().unwrap().cached_status.exe_path.clone();
        let status = self.status_from_snapshot(cfg, exe_path, snapshot);
        self.publish_status(status);
    }

    pub(super) fn record_hooked_snapshot(&self, pid: u32, snapshot: &HookRuntimeSnapshot) {
        let mut st = self.state.lock().unwrap();
        st.last_hooked_snapshot = Some((pid, Instant::now(), snapshot.clone()));
    }

    pub(super) fn unmodified_cached_snapshot(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let st = self.state.lock().unwrap();
        let (cached_pid, last_seen, ref snap) = *st.last_hooked_snapshot.as_ref()?;
        (cached_pid == pid && last_seen.elapsed() <= HOOK_MAP_LOADING_GRACE_TIMEOUT)
            .then(|| snap.clone())
    }

    pub(super) fn map_loading_grace_snapshot(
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

    pub(super) fn active_backoff_error(&self, pid: u32) -> Option<String> {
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

    pub(super) fn record_auto_attach_failure(&self, pid: u32, message: String) {
        let cooldown = if is_terminal_attach_error(&message) {
            TERMINAL_AUTO_ATTACH_COOLDOWN
        } else {
            AUTO_ATTACH_RETRY_COOLDOWN
        };
        let mut st = self.state.lock().unwrap();
        st.auto_attach_backoff = Some((pid, Instant::now() + cooldown, message));
    }

    pub(super) fn clear_auto_attach_backoff(&self, pid: u32) {
        let mut st = self.state.lock().unwrap();
        if st
            .auto_attach_backoff
            .as_ref()
            .is_some_and(|(p, _, _)| *p == pid)
        {
            st.auto_attach_backoff = None;
        }
    }
}
