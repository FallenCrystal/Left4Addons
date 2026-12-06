pub mod mock;
pub mod pe_exports;
#[cfg(windows)]
pub mod win32;

use crate::engine::EventSink;
use crate::error::CoreError;
use l4a_protocol::{
    head_mounted_vpks, split_command_line_tokens, AppConfig, CoreEvent, GameInstanceState,
    GameInstanceStatus, GameSessionPhase, HookRuntimeSnapshot, HotplugReloadHints,
    HotplugSyncReport, LaunchGameRequest,
};
use l4a_steam::resolve_l4d2_game_paths;
use std::path::Path;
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

pub trait GameHookBridge: Send + Sync {
    fn is_hook_dll_staged(&self) -> bool;
    fn probe_process(&self) -> DiscoveredGameProcess;
    fn ensure_attached(&self, pid: u32) -> Result<HookRuntimeSnapshot, CoreError>;
    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot>;
    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError>;
    fn apply_hotplug(
        &self,
        pid: u32,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError>;
    fn detach_hook(&self, pid: u32) -> Result<(), CoreError>;
    fn spawn_insecure_game(
        &self,
        exe_path: &Path,
        game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError>;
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
        Err(CoreError::Unsupported(
            "当前操作系统不支持求生之路 2 Windows 进程内组件 Hook".into(),
        ))
    }

    fn query_attached(&self, _pid: u32) -> Option<HookRuntimeSnapshot> {
        None
    }

    fn unmount_vpks(
        &self,
        _pid: u32,
        _paths: &[String],
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        Err(CoreError::Unsupported(
            "当前操作系统不支持求生之路 2 Windows 进程内组件 Hook".into(),
        ))
    }

    fn apply_hotplug(
        &self,
        _pid: u32,
        _unmount_vpks: &[String],
        _mount_vpks: &[String],
        _desired_enabled_addon_vpks: &[String],
        _hints: &HotplugReloadHints,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        Err(CoreError::Unsupported(
            "当前操作系统不支持求生之路 2 Windows 进程内组件 Hook".into(),
        ))
    }

    fn detach_hook(&self, _pid: u32) -> Result<(), CoreError> {
        Ok(())
    }

    fn spawn_insecure_game(
        &self,
        _exe_path: &Path,
        _game_root: &Path,
        _args: &[String],
    ) -> Result<u32, CoreError> {
        Err(CoreError::Unsupported(
            "当前操作系统不支持启动 Windows 版求生之路 2".into(),
        ))
    }
}

const AUTO_ATTACH_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

struct ManagerState {
    cached_status: GameInstanceStatus,
    manually_detached_pid: Option<u32>,
    launching_state: Option<(u32, Instant, bool)>,
    auto_attach_backoff: Option<(u32, Instant, String)>,
}

pub struct GameInstanceManager {
    bridge: Arc<dyn GameHookBridge>,
    events: Arc<dyn EventSink>,
    op_lock: Mutex<()>,
    state: Mutex<ManagerState>,
}

impl GameInstanceManager {
    pub fn new(bridge: Arc<dyn GameHookBridge>, events: Arc<dyn EventSink>) -> Self {
        let hook_dll_staged = bridge.is_hook_dll_staged();
        Self {
            bridge,
            events,
            op_lock: Mutex::new(()),
            state: Mutex::new(ManagerState {
                cached_status: GameInstanceStatus {
                    hook_dll_staged,
                    ..Default::default()
                },
                manually_detached_pid: None,
                launching_state: None,
                auto_attach_backoff: None,
            }),
        }
    }

    pub fn bridge(&self) -> &Arc<dyn GameHookBridge> {
        &self.bridge
    }

    pub fn cached_status(&self) -> GameInstanceStatus {
        self.state.lock().unwrap().cached_status.clone()
    }

    pub fn refresh_status(&self, cfg: &AppConfig) -> GameInstanceStatus {
        let _guard = self.op_lock.lock().unwrap();
        self.refresh_status_locked(cfg)
    }

    pub fn attach_manual(&self, cfg: &AppConfig) -> Result<GameInstanceStatus, CoreError> {
        let _guard = self.op_lock.lock().unwrap();
        let discovered = self.bridge.probe_process();
        match discovered {
            DiscoveredGameProcess::NotRunning => {
                let status = self.refresh_status_locked(cfg);
                Err(CoreError::NotFound(status.last_error.unwrap_or_else(
                    || "未检测到正在运行的求生之路 2 进程".into(),
                )))
            }
            DiscoveredGameProcess::ElevationRequired { .. } => {
                let _ = self.refresh_status_locked(cfg);
                Err(CoreError::Unsupported(
                    "求生之路 2 正在以更高权限运行，请使用相同权限级别启动管理器".into(),
                ))
            }
            DiscoveredGameProcess::SecuredInstance { .. } => {
                let _ = self.refresh_status_locked(cfg);
                Err(CoreError::Unsupported(
                    "当前求生之路 2 未携带 -insecure 启动参数，出于 VAC 安全保护禁止注入 Hook"
                        .into(),
                ))
            }
            DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path,
                engine_ready,
            } => {
                if !engine_ready {
                    let _ = self.refresh_status_locked(cfg);
                    return Err(CoreError::Conflict(
                        "检测到 -insecure 实例，但游戏引擎模块尚未加载完成（请跳过开场动画进入主菜单）"
                            .into(),
                    ));
                }
                {
                    let mut st = self.state.lock().unwrap();
                    st.manually_detached_pid = None;
                    st.auto_attach_backoff = None;
                }
                match self.bridge.ensure_attached(pid) {
                    Ok(snapshot) => {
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
                            hook_dll_staged: self.bridge.is_hook_dll_staged(),
                            insecure_mode: true,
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

    pub fn detach_manual(&self, cfg: &AppConfig) -> Result<GameInstanceStatus, CoreError> {
        let _guard = self.op_lock.lock().unwrap();
        let discovered = self.bridge.probe_process();
        let mut detach_res = Ok(());
        if let DiscoveredGameProcess::InsecureInstance { pid, .. } = discovered {
            {
                let mut st = self.state.lock().unwrap();
                st.manually_detached_pid = Some(pid);
                st.auto_attach_backoff = None;
            }
            detach_res = self.bridge.detach_hook(pid);
        }
        let status = self.refresh_status_locked(cfg);
        detach_res?;
        Ok(status)
    }

    pub(crate) fn on_live_hotplug_enabled(&self, cfg: &AppConfig) -> GameInstanceStatus {
        let _guard = self.op_lock.lock().unwrap();
        {
            let mut st = self.state.lock().unwrap();
            st.manually_detached_pid = None;
            st.auto_attach_backoff = None;
        }
        self.refresh_status_locked(cfg)
    }

    pub fn launch_insecure(
        &self,
        cfg: &AppConfig,
        req: &LaunchGameRequest,
    ) -> Result<GameInstanceStatus, CoreError> {
        let _guard = self.op_lock.lock().unwrap();
        match self.bridge.probe_process() {
            DiscoveredGameProcess::NotRunning => {}
            DiscoveredGameProcess::SecuredInstance { pid, .. } => {
                return Err(CoreError::Conflict(format!(
                    "求生之路 2 (PID {pid}) 已在受保护模式运行中，请先退出当前游戏后再以 -insecure 启动"
                )));
            }
            DiscoveredGameProcess::InsecureInstance { pid, .. }
            | DiscoveredGameProcess::ElevationRequired { pid, .. } => {
                return Err(CoreError::Conflict(format!(
                    "求生之路 2 (PID {pid}) 已在运行中"
                )));
            }
        }

        let paths =
            resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
                .ok_or_else(|| {
                    CoreError::NotFound(
                "未能定位 left4dead2.exe，请在「设置 -> 游戏与热插拔」中配置游戏可执行文件路径"
                    .into(),
            )
                })?;

        let args = build_insecure_launch_args(cfg, req);
        let pid = self
            .bridge
            .spawn_insecure_game(&paths.exe_path, &paths.game_root, &args)?;
        let auto_attach = req.auto_attach_hook.unwrap_or(cfg.enable_live_hotplug);

        {
            let mut st = self.state.lock().unwrap();
            st.manually_detached_pid = (!auto_attach).then_some(pid);
            st.launching_state = Some((pid, Instant::now() + Duration::from_secs(20), auto_attach));
            st.auto_attach_backoff = None;
        }

        let status = GameInstanceStatus {
            state: GameInstanceState::Launching,
            phase: GameSessionPhase::Unknown,
            pid: Some(pid),
            exe_path: Some(paths.exe_path.to_string_lossy().into_owned()),
            resolved_exe_path: Some(paths.exe_path.to_string_lossy().into_owned()),
            hook_dll_staged: self.bridge.is_hook_dll_staged(),
            insecure_mode: true,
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

    /// 供事务前/后热插拔协调器直接拿到当前活跃 `-insecure` Hook 会话。
    pub(crate) fn active_hook_session(
        &self,
        cfg: &AppConfig,
    ) -> Result<Option<(u32, HookRuntimeSnapshot)>, CoreError> {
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

        if let Some(snapshot) = self.bridge.query_attached(pid) {
            self.clear_auto_attach_backoff(pid);
            let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
            self.publish_status(status);
            return Ok(Some((pid, snapshot)));
        }

        let manually_detached = self.state.lock().unwrap().manually_detached_pid == Some(pid);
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

    /// 仅在进程内 Hook 已经挂载时返回会话快照（绝不触发自动注入），
    /// 供 `enable_live_hotplug = false` 但用户手动挂载过 Hook 时释放 VPK 句柄锁使用。
    pub(crate) fn attached_hook_session_only(
        &self,
        cfg: &AppConfig,
    ) -> Option<(u32, HookRuntimeSnapshot)> {
        let _guard = self.op_lock.lock().unwrap();
        let DiscoveredGameProcess::InsecureInstance { pid, exe_path, .. } =
            self.bridge.probe_process()
        else {
            return None;
        };
        let snapshot = self.bridge.query_attached(pid)?;
        self.clear_auto_attach_backoff(pid);
        let status = self.status_from_snapshot(cfg, exe_path, &snapshot);
        self.publish_status(status);
        Some((pid, snapshot))
    }

    pub(crate) fn update_from_snapshot(&self, cfg: &AppConfig, snapshot: &HookRuntimeSnapshot) {
        let exe_path = self.state.lock().unwrap().cached_status.exe_path.clone();
        let status = self.status_from_snapshot(cfg, exe_path, snapshot);
        self.publish_status(status);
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
        let mut st = self.state.lock().unwrap();
        st.auto_attach_backoff = Some((pid, Instant::now() + AUTO_ATTACH_RETRY_COOLDOWN, message));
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

    fn refresh_status_locked(&self, cfg: &AppConfig) -> GameInstanceStatus {
        let resolved_exe_path =
            resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
                .map(|p| p.exe_path.to_string_lossy().into_owned());
        let hook_dll_staged = self.bridge.is_hook_dll_staged();

        let status = match self.bridge.probe_process() {
            DiscoveredGameProcess::NotRunning => {
                let mut st = self.state.lock().unwrap();
                if let Some((launch_pid, until, _)) = st.launching_state {
                    if Instant::now() < until {
                        return st.cached_status.clone();
                    }
                    let _ = launch_pid;
                    st.launching_state = None;
                }
                st.manually_detached_pid = None;
                st.auto_attach_backoff = None;
                GameInstanceStatus {
                    state: GameInstanceState::Stopped,
                    resolved_exe_path,
                    hook_dll_staged,
                    ..Default::default()
                }
            }
            DiscoveredGameProcess::ElevationRequired { pid, exe_path } => {
                self.state.lock().unwrap().auto_attach_backoff = None;
                GameInstanceStatus {
                    state: GameInstanceState::ElevationRequired,
                    pid: Some(pid),
                    exe_path,
                    resolved_exe_path,
                    hook_dll_staged,
                    last_error: Some("游戏进程权限高于当前程序，无法读取参数或挂载 Hook".into()),
                    ..Default::default()
                }
            }
            DiscoveredGameProcess::SecuredInstance { pid, exe_path } => {
                self.state.lock().unwrap().auto_attach_backoff = None;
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
                {
                    let mut st = self.state.lock().unwrap();
                    st.launching_state = None;
                    if st
                        .auto_attach_backoff
                        .as_ref()
                        .is_some_and(|(p, _, _)| *p != pid)
                    {
                        st.auto_attach_backoff = None;
                    }
                }
                if let Some(snapshot) = self.bridge.query_attached(pid) {
                    self.clear_auto_attach_backoff(pid);
                    self.status_from_snapshot(cfg, exe_path, &snapshot)
                } else if !engine_ready {
                    GameInstanceStatus {
                        state: GameInstanceState::WaitingForEngine,
                        pid: Some(pid),
                        exe_path,
                        resolved_exe_path,
                        hook_dll_staged,
                        insecure_mode: true,
                        ..Default::default()
                    }
                } else {
                    let manually_detached = {
                        let mut st = self.state.lock().unwrap();
                        if st.manually_detached_pid.is_some_and(|old| old != pid) {
                            st.manually_detached_pid = None;
                        }
                        st.manually_detached_pid == Some(pid)
                    };
                    if cfg.enable_live_hotplug && !manually_detached && hook_dll_staged {
                        if let Some(cached_err) = self.active_backoff_error(pid) {
                            GameInstanceStatus {
                                state: GameInstanceState::Error,
                                pid: Some(pid),
                                exe_path,
                                resolved_exe_path,
                                hook_dll_staged,
                                insecure_mode: true,
                                last_error: Some(cached_err),
                                ..Default::default()
                            }
                        } else {
                            match self.bridge.ensure_attached(pid) {
                                Ok(snapshot) => {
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
                                        last_error: Some(msg),
                                        ..Default::default()
                                    }
                                }
                            }
                        }
                    } else {
                        GameInstanceStatus {
                            state: GameInstanceState::RunningInsecureUnattached,
                            pid: Some(pid),
                            exe_path,
                            resolved_exe_path,
                            hook_dll_staged,
                            insecure_mode: true,
                            ..Default::default()
                        }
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
        let resolved_exe_path =
            resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
                .map(|p| p.exe_path.to_string_lossy().into_owned())
                .or_else(|| exe_path.clone());

        let loading_prefix = cfg.loading_dir.replace('/', "\\").to_ascii_lowercase();
        let workshop_prefix = cfg.workshop_dir.replace('/', "\\").to_ascii_lowercase();
        let active_vpks = if snapshot.is_connected {
            head_mounted_vpks(&snapshot.mounted_vpks)
        } else {
            snapshot.mounted_vpks.as_slice()
        };
        let mounted_addon_vpks: Vec<String> = active_vpks
            .iter()
            .filter(|p| {
                let norm = p.replace('/', "\\").to_ascii_lowercase();
                if !loading_prefix.is_empty() || !workshop_prefix.is_empty() {
                    (!loading_prefix.is_empty() && norm.starts_with(&loading_prefix))
                        || (!workshop_prefix.is_empty() && norm.starts_with(&workshop_prefix))
                } else {
                    norm.contains("\\addons\\")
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
            hook_attached: true,
            hook_protocol_version: Some(snapshot.protocol_version),
            current_map: (!snapshot.level_name_short.trim().is_empty())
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

pub fn build_insecure_launch_args(cfg: &AppConfig, req: &LaunchGameRequest) -> Vec<String> {
    let mut args = vec![
        "-steam".to_string(),
        "-game".to_string(),
        "left4dead2".to_string(),
        "-insecure".to_string(),
    ];

    let raw_extra = req
        .extra_args
        .as_deref()
        .unwrap_or(cfg.game_launch_args.as_str());
    for tok in split_command_line_tokens(raw_extra) {
        if tok.eq_ignore_ascii_case("-insecure")
            || tok.eq_ignore_ascii_case("-steam")
            || tok.is_empty()
        {
            continue;
        }
        args.push(tok);
    }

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
    fn launch_args_always_enforce_insecure_and_deduplicate() {
        let cfg = AppConfig {
            game_launch_args: "-novid -console -insecure".into(),
            ..Default::default()
        };
        let args = build_insecure_launch_args(
            &cfg,
            &LaunchGameRequest {
                extra_args: None,
                map: Some("c1m1_hotel".into()),
                auto_attach_hook: None,
            },
        );
        assert_eq!(
            args,
            vec![
                "-steam",
                "-game",
                "left4dead2",
                "-insecure",
                "-novid",
                "-console",
                "+map",
                "c1m1_hotel",
            ]
        );
    }

    #[test]
    fn launch_args_split_map_mode_and_strip_duplicate_plus_map_prefix() {
        let cfg = AppConfig::default();
        let args = build_insecure_launch_args(
            &cfg,
            &LaunchGameRequest {
                extra_args: Some("-novid".into()),
                map: Some("+map c1m1_hotel versus".into()),
                auto_attach_hook: None,
            },
        );
        assert_eq!(
            args,
            vec![
                "-steam",
                "-game",
                "left4dead2",
                "-insecure",
                "-novid",
                "+map",
                "c1m1_hotel",
                "versus",
            ]
        );
    }
}
