use super::launch::{
    build_direct_launch_args, build_user_extra_tokens, collect_managed_vpk_dir_prefixes,
};
use super::manager::{
    loading_dir_cache_key, GameInstanceManager, GAME_INSTALL_MISMATCH, LAUNCHING_GRACE_WINDOW,
};
use super::{DiscoveredGameProcess, StartupLockedSet};
use crate::error::CoreError;
use crate::steam::resolve_l4d2_game_paths;
use l4a_protocol::{
    head_mounted_vpks, normalize_win_vpk_path, strip_win_dir_prefix, AppConfig, CoreEvent,
    GameInstanceState, GameInstanceStatus, GameSessionPhase, HookRuntimeSnapshot,
    LaunchGameRequest,
};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

struct InsecureStatusCtx {
    pid: u32,
    exe_path: Option<String>,
    resolved_exe_path: Option<String>,
    hook_dll_staged: bool,
}

impl InsecureStatusCtx {
    fn build(
        self,
        state: GameInstanceState,
        hook_attached: bool,
        can_attach_hook: bool,
        last_error: Option<String>,
    ) -> GameInstanceStatus {
        let resolved_exe_path = self.resolved_exe_path.or_else(|| self.exe_path.clone());
        GameInstanceStatus {
            state,
            pid: Some(self.pid),
            exe_path: self.exe_path,
            resolved_exe_path,
            hook_dll_staged: self.hook_dll_staged,
            insecure_mode: true,
            hook_attached,
            can_attach_hook,
            last_error,
            ..Default::default()
        }
    }
}

impl GameInstanceManager {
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
                        let resolved_exe_path = resolve_l4d2_game_paths(
                            Path::new(&cfg.loading_dir),
                            cfg.game_exe_path.as_deref(),
                        )
                        .map(|p| p.exe_path.to_string_lossy().into_owned());
                        let status = InsecureStatusCtx {
                            pid,
                            exe_path,
                            resolved_exe_path,
                            hook_dll_staged,
                        }
                        .build(
                            GameInstanceState::Error,
                            false,
                            cfg.enable_hotplug && hook_dll_staged,
                            Some(msg),
                        );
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

    fn try_existing_hook_session(
        &self,
        cfg: &AppConfig,
        pid: u32,
        exe_path: Option<&str>,
        engine_ready: bool,
    ) -> (Option<(u32, HookRuntimeSnapshot)>, bool) {
        if let Some(snapshot) = self.bridge.query_attached(pid) {
            self.record_hooked_snapshot(pid, &snapshot);
            self.clear_auto_attach_backoff(pid);
            let status = self.status_from_snapshot(cfg, exe_path.map(str::to_owned), &snapshot);
            self.publish_status(status);
            return (Some((pid, snapshot)), false);
        }

        let manually_detached = self.state.lock().unwrap().manually_detached_pid == Some(pid);
        if !manually_detached {
            if let Some(grace_snap) = self.map_loading_grace_snapshot(pid, engine_ready) {
                let status =
                    self.status_from_snapshot(cfg, exe_path.map(str::to_owned), &grace_snap);
                self.publish_status(status);
                return (Some((pid, grace_snap)), false);
            }
        }
        (None, manually_detached)
    }

    pub(crate) fn active_hook_session(
        &self,
        cfg: &AppConfig,
    ) -> Result<Option<(u32, HookRuntimeSnapshot)>, CoreError> {
        if !cfg.enable_hotplug {
            return Ok(None);
        }
        let _guard = self.op_lock.lock().unwrap();
        let DiscoveredGameProcess::InsecureInstance {
            pid,
            exe_path,
            engine_ready,
        } = self.bridge.probe_process()
        else {
            return Ok(None);
        };
        if !self.matches_configured_install(cfg, exe_path.as_deref()) {
            return Ok(None);
        }

        let (existing, manually_detached) =
            self.try_existing_hook_session(cfg, pid, exe_path.as_deref(), engine_ready);
        if existing.is_some() {
            return Ok(existing);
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
        self.try_existing_hook_session(cfg, pid, exe_path.as_deref(), engine_ready)
            .0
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

                let insecure_ctx = |exe_path, resolved_exe_path| InsecureStatusCtx {
                    pid,
                    exe_path,
                    resolved_exe_path,
                    hook_dll_staged,
                };

                if !cfg.enable_hotplug {
                    if self.bridge.hook_is_present(pid) {
                        if let Err(err) = self.bridge.detach_hook(pid) {
                            let still_present = self.bridge.hook_is_present(pid);
                            if !still_present {
                                self.state.lock().unwrap().last_hooked_snapshot = None;
                            }
                            let status = insecure_ctx(exe_path, resolved_exe_path).build(
                                GameInstanceState::Error,
                                still_present,
                                false,
                                Some(err.to_string()),
                            );
                            self.publish_status(status.clone());
                            return status;
                        }
                    }
                    self.state.lock().unwrap().last_hooked_snapshot = None;
                    insecure_ctx(exe_path, resolved_exe_path).build(
                        GameInstanceState::RunningInsecureUnattached,
                        false,
                        false,
                        None,
                    )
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
                    insecure_ctx(exe_path, resolved_exe_path).build(
                        GameInstanceState::WaitingForEngine,
                        false,
                        false,
                        None,
                    )
                } else if cfg.enable_live_hotplug && !manually_detached && hook_dll_staged {
                    if let Some(cached_err) = self.active_backoff_error(pid) {
                        insecure_ctx(exe_path, resolved_exe_path).build(
                            GameInstanceState::Error,
                            false,
                            hook_dll_staged,
                            Some(cached_err),
                        )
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
                                insecure_ctx(exe_path, resolved_exe_path).build(
                                    GameInstanceState::Error,
                                    false,
                                    hook_dll_staged,
                                    Some(msg),
                                )
                            }
                        }
                    }
                } else {
                    insecure_ctx(exe_path, resolved_exe_path).build(
                        GameInstanceState::RunningInsecureUnattached,
                        false,
                        hook_dll_staged,
                        None,
                    )
                }
            }
        };

        self.publish_status(status.clone());
        status
    }

    pub(super) fn status_from_snapshot(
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

    pub(super) fn publish_status(&self, status: GameInstanceStatus) {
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
