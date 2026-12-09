use super::{DiscoveredGameProcess, GameHookBridge};
use crate::error::CoreError;
use l4a_protocol::{
    head_mounted_vpks, is_official_base_pak01_vpk, win_vpk_paths_eq, HookRuntimeSnapshot,
    HotplugApplyOptions, HotplugMapState, HotplugReloadHints, HotplugSyncReport,
    HOOK_PROTOCOL_VERSION,
};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockHookCall {
    EnsureAttached {
        pid: u32,
    },
    UnmountVpks {
        pid: u32,
        paths: Vec<String>,
    },
    ApplyHotplug {
        pid: u32,
        unmount_vpks: Vec<String>,
        mount_vpks: Vec<String>,
        desired_enabled_addon_vpks: Vec<String>,
        hints: HotplugReloadHints,
        options: HotplugApplyOptions,
    },
    DetachHook {
        pid: u32,
    },
    SpawnGame {
        exe_path: String,
        args: Vec<String>,
    },
    LaunchViaSteam {
        steam_exe: String,
        extra_args: Vec<String>,
    },
}

struct Inner {
    hook_dll_staged: bool,
    process: DiscoveredGameProcess,
    attached: bool,
    simulate_map_load_stall: bool,
    attach_error: Option<String>,
    steam_exe: Option<PathBuf>,
    steam_game_exe: Option<PathBuf>,
    steam_launch_options: Option<String>,
    snapshot: HookRuntimeSnapshot,
    calls: Vec<MockHookCall>,
    queries: usize,
    held_vpk_handles: Vec<(String, File)>,
    hold_real_os_locks: bool,
    after_next_unmount: Option<Box<dyn FnOnce() + Send>>,
    before_next_apply: Option<Box<dyn FnOnce() + Send>>,
    unmount_error: Option<CoreError>,
    detach_error: Option<String>,
}

/// 面向单测与无界面集成测试的确定性 `GameHookBridge` Mock。
///
/// 当启用 `set_hold_real_os_locks(true)` 时（Windows 上尤为关键），模拟 `filesystem_stdio.dll`
/// 以独占不共享删除方式打开已挂载 `.vpk`：若 `L4aEngine` 未在 `FileChanges` 重命名/删除前先发
/// `unmount_vpks` 关闭句柄，底层文件系统操作就会像真实游戏一样报错。
pub struct MockGameHookBridge {
    inner: Mutex<Inner>,
}

impl Default for MockGameHookBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl MockGameHookBridge {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                hook_dll_staged: true,
                process: DiscoveredGameProcess::NotRunning,
                attached: false,
                simulate_map_load_stall: false,
                attach_error: None,
                steam_exe: None,
                steam_game_exe: None,
                steam_launch_options: None,
                snapshot: HookRuntimeSnapshot {
                    pid: 4242,
                    protocol_version: HOOK_PROTOCOL_VERSION,
                    insecure_verified: true,
                    is_connected: false,
                    is_in_game: false,
                    level_name: String::new(),
                    level_name_short: String::new(),
                    mod_dir: String::new(),
                    mounted_vpks: Vec::new(),
                    dirty_in_game: false,
                    sv_pure_level: 0,
                    server_vanilla_mode: false,
                    game_mode: String::new(),
                },
                calls: Vec::new(),
                queries: 0,
                held_vpk_handles: Vec::new(),
                hold_real_os_locks: false,
                after_next_unmount: None,
                before_next_apply: None,
                unmount_error: None,
                detach_error: None,
            }),
        }
    }

    pub fn set_hook_dll_staged(&self, staged: bool) {
        self.inner.lock().unwrap().hook_dll_staged = staged;
    }

    pub fn set_detach_error(&self, err: Option<String>) {
        self.inner.lock().unwrap().detach_error = err;
    }

    pub fn set_process(&self, process: DiscoveredGameProcess) {
        let mut guard = self.inner.lock().unwrap();
        match &process {
            DiscoveredGameProcess::InsecureInstance { pid, .. } => {
                guard.snapshot.pid = *pid;
                guard.snapshot.insecure_verified = true;
            }
            DiscoveredGameProcess::SecuredInstance { pid, .. } => {
                guard.snapshot.pid = *pid;
                guard.snapshot.insecure_verified = false;
                guard.attached = false;
            }
            DiscoveredGameProcess::NotRunning | DiscoveredGameProcess::ElevationRequired { .. } => {
                guard.attached = false;
                guard.held_vpk_handles.clear();
            }
        }
        guard.process = process;
    }

    pub fn set_in_game_map(&self, is_connected: bool, is_in_game: bool, map_code: &str) {
        let mut guard = self.inner.lock().unwrap();
        guard.snapshot.is_connected = is_connected;
        guard.snapshot.is_in_game = is_in_game;
        guard.snapshot.level_name_short = map_code.to_string();
        guard.snapshot.level_name = if map_code.is_empty() {
            String::new()
        } else {
            format!("maps/{map_code}.bsp")
        };
        if !is_connected {
            guard.snapshot.sv_pure_level = 0;
            guard.snapshot.server_vanilla_mode = false;
            guard.snapshot.game_mode.clear();
        }
    }

    pub fn set_server_policy(&self, sv_pure_level: u8, server_vanilla_mode: bool, game_mode: &str) {
        let mut guard = self.inner.lock().unwrap();
        guard.snapshot.sv_pure_level = sv_pure_level;
        guard.snapshot.server_vanilla_mode = server_vanilla_mode;
        guard.snapshot.game_mode = game_mode.to_string();
    }

    pub fn set_hold_real_os_locks(&self, hold: bool) {
        let mut guard = self.inner.lock().unwrap();
        guard.hold_real_os_locks = hold;
        if !hold {
            guard.held_vpk_handles.clear();
        }
    }

    pub fn mount_and_lock_vpks(&self, paths: &[String]) {
        self.mount_and_lock_vpks_internal(paths, false);
    }

    /// 模拟单机/本地建主（`sv.IsActive() != 0`）下 `engine.dll!ShouldLoadAddons`（`+0x17B917`）将非当前地图的
    /// 战役/模式包以 `PATH_ADD_TO_TAIL (1)` 挂载在官方 `pak01_dir.vpk` 之后的行为。
    pub fn mount_tail_and_lock_vpks(&self, paths: &[String]) {
        self.mount_and_lock_vpks_internal(paths, true);
    }

    fn mount_and_lock_vpks_internal(&self, paths: &[String], force_tail: bool) {
        let mut guard = self.inner.lock().unwrap();
        for p in paths {
            if !guard
                .snapshot
                .mounted_vpks
                .iter()
                .any(|existing| paths_eq(existing, p))
            {
                if force_tail || is_official_base_pak01_vpk(p) {
                    guard.snapshot.mounted_vpks.push(p.clone());
                } else {
                    guard.snapshot.mounted_vpks.insert(0, p.clone());
                }
            }
            if guard.hold_real_os_locks
                && !guard
                    .held_vpk_handles
                    .iter()
                    .any(|(existing, _)| paths_eq(existing, p))
            {
                if let Ok(file) = open_without_share_delete(Path::new(p)) {
                    guard.held_vpk_handles.push((p.clone(), file));
                }
            }
        }
    }

    pub fn set_attach_error(&self, err: Option<String>) {
        self.inner.lock().unwrap().attach_error = err;
    }

    pub fn set_attached_protocol_version(&self, version: u32) {
        let mut guard = self.inner.lock().unwrap();
        guard.attached = true;
        guard.snapshot.protocol_version = version;
    }

    pub fn set_simulate_map_load_stall(&self, stall: bool) {
        self.inner.lock().unwrap().simulate_map_load_stall = stall;
    }

    pub fn after_next_unmount(&self, action: impl FnOnce() + Send + 'static) {
        self.inner.lock().unwrap().after_next_unmount = Some(Box::new(action));
    }

    pub fn before_next_apply(&self, action: impl FnOnce() + Send + 'static) {
        self.inner.lock().unwrap().before_next_apply = Some(Box::new(action));
    }

    pub fn fail_next_unmount(&self, error: CoreError) {
        self.inner.lock().unwrap().unmount_error = Some(error);
    }

    pub fn set_steam_exe(&self, path: Option<PathBuf>) {
        self.inner.lock().unwrap().steam_exe = path;
    }

    pub fn set_steam_game_exe(&self, path: PathBuf) {
        self.inner.lock().unwrap().steam_game_exe = Some(path);
    }

    pub fn set_steam_launch_options(&self, opts: Option<String>) {
        self.inner.lock().unwrap().steam_launch_options = opts;
    }

    pub fn calls(&self) -> Vec<MockHookCall> {
        self.inner.lock().unwrap().calls.clone()
    }

    pub fn query_count(&self) -> usize {
        self.inner.lock().unwrap().queries
    }

    pub fn clear_calls(&self) {
        self.inner.lock().unwrap().calls.clear();
    }

    pub fn snapshot(&self) -> HookRuntimeSnapshot {
        self.inner.lock().unwrap().snapshot.clone()
    }
}

fn paths_eq(a: &str, b: &str) -> bool {
    win_vpk_paths_eq(a, b)
}

fn open_without_share_delete(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 精确复现 filesystem_stdio.dll!CPackedStore::GetDataFileHandle 的 FILE_SHARE_READ (0x1，不含 FILE_SHARE_DELETE)
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0001)
            .open(path)
    }
    #[cfg(not(windows))]
    {
        File::open(path)
    }
}

impl GameHookBridge for MockGameHookBridge {
    fn is_hook_dll_staged(&self) -> bool {
        self.inner.lock().unwrap().hook_dll_staged
    }

    fn probe_process(&self) -> DiscoveredGameProcess {
        self.inner.lock().unwrap().process.clone()
    }

    fn ensure_attached(&self, pid: u32) -> Result<HookRuntimeSnapshot, CoreError> {
        let mut guard = self.inner.lock().unwrap();
        match &guard.process {
            DiscoveredGameProcess::InsecureInstance {
                pid: current_pid,
                engine_ready,
                ..
            } if *current_pid == pid => {
                if !*engine_ready {
                    return Err(CoreError::Conflict("game.errors.engineNotReady".into()));
                }
                if !guard.hook_dll_staged {
                    return Err(CoreError::NotFound("game.errors.hookDllMissing".into()));
                }
                guard.calls.push(MockHookCall::EnsureAttached { pid });
                if let Some(ref err) = guard.attach_error {
                    return Err(CoreError::Conflict(err.clone()));
                }
                guard.attached = true;
                guard.snapshot.pid = pid;
                guard.snapshot.protocol_version = HOOK_PROTOCOL_VERSION;
                Ok(guard.snapshot.clone())
            }
            DiscoveredGameProcess::SecuredInstance { .. } => Err(CoreError::Unsupported(
                "game.errors.insecureRequired".into(),
            )),
            _ => Err(CoreError::NotFound("game.errors.notRunning".into())),
        }
    }

    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let mut guard = self.inner.lock().unwrap();
        guard.queries += 1;
        if guard.simulate_map_load_stall {
            return None;
        }
        (guard.attached
            && guard.snapshot.pid == pid
            && guard.snapshot.protocol_version == HOOK_PROTOCOL_VERSION)
            .then(|| guard.snapshot.clone())
    }

    fn hook_is_present(&self, pid: u32) -> bool {
        let guard = self.inner.lock().unwrap();
        guard.attached && guard.snapshot.pid == pid
    }

    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
        expected_map: &HotplugMapState,
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        let mut guard = self.inner.lock().unwrap();
        if !guard.attached || guard.snapshot.pid != pid {
            return Err(CoreError::Conflict("Game hook is not attached".into()));
        }
        if !expected_map.matches(
            guard.snapshot.session_phase(),
            &guard.snapshot.level_name_short,
            &guard.snapshot.game_mode,
        ) {
            return Err(CoreError::Conflict(
                "game.errors.mapChangedDuringHotplug".into(),
            ));
        }
        guard.calls.push(MockHookCall::UnmountVpks {
            pid,
            paths: paths.to_vec(),
        });
        if let Some(error) = guard.unmount_error.take() {
            return Err(error);
        }

        let mut removed = Vec::new();
        for target in paths {
            let before = guard.snapshot.mounted_vpks.len();
            guard
                .snapshot
                .mounted_vpks
                .retain(|mounted| !paths_eq(mounted, target));
            guard
                .held_vpk_handles
                .retain(|(locked, _)| !paths_eq(locked, target));
            if guard.snapshot.mounted_vpks.len() != before {
                removed.push(target.clone());
            }
        }
        let snapshot = guard.snapshot.clone();
        let action = guard.after_next_unmount.take();
        drop(guard);
        if let Some(action) = action {
            action();
        }
        Ok((removed, snapshot))
    }

    fn apply_hotplug(
        &self,
        pid: u32,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
        options: &HotplugApplyOptions,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        let action = self.inner.lock().unwrap().before_next_apply.take();
        if let Some(action) = action {
            action();
        }
        let mut guard = self.inner.lock().unwrap();
        if !guard.attached || guard.snapshot.pid != pid {
            return Err(CoreError::Conflict("Game hook is not attached".into()));
        }
        if options.expected_map.as_ref().is_some_and(|map| {
            !map.matches(
                guard.snapshot.session_phase(),
                &guard.snapshot.level_name_short,
                &guard.snapshot.game_mode,
            )
        }) || (!unmount_vpks.is_empty()
            && guard.snapshot.is_connected
            && (!guard.snapshot.is_in_game || guard.snapshot.level_name_short.trim().is_empty()))
        {
            return Err(CoreError::Conflict(
                "game.errors.mapChangedDuringHotplug".into(),
            ));
        }
        guard.calls.push(MockHookCall::ApplyHotplug {
            pid,
            unmount_vpks: unmount_vpks.to_vec(),
            mount_vpks: mount_vpks.to_vec(),
            desired_enabled_addon_vpks: desired_enabled_addon_vpks.to_vec(),
            hints: hints.clone(),
            options: options.clone(),
        });

        let restricted = guard.snapshot.addons_restricted_by_server();
        let head_before = head_mounted_vpks(&guard.snapshot.mounted_vpks);
        let effective_mounts: Vec<String> = if restricted {
            mount_vpks
                .iter()
                .filter(|m| head_before.iter().any(|existing| paths_eq(existing, m)))
                .cloned()
                .collect()
        } else {
            mount_vpks.to_vec()
        };

        for u in unmount_vpks {
            guard.snapshot.mounted_vpks.retain(|m| !paths_eq(m, u));
            guard
                .held_vpk_handles
                .retain(|(locked, _)| !paths_eq(locked, u));
        }

        let mut mounted_now: Vec<String> = Vec::new();
        for m in &effective_mounts {
            if !mounted_now.iter().any(|existing| paths_eq(existing, m)) {
                mounted_now.push(m.clone());
            }
        }

        if guard.snapshot.is_connected {
            let head_len = head_mounted_vpks(&guard.snapshot.mounted_vpks).len();
            let current_head = guard.snapshot.mounted_vpks[..head_len].to_vec();
            let tail_from_pak01 = guard.snapshot.mounted_vpks[head_len..].to_vec();

            let mut new_head: Vec<String> = Vec::new();
            if !restricted {
                for desired in desired_enabled_addon_vpks {
                    let eligible = effective_mounts.iter().any(|m| paths_eq(m, desired))
                        || current_head.iter().any(|h| paths_eq(h, desired));
                    if eligible && !new_head.iter().any(|existing| paths_eq(existing, desired)) {
                        new_head.push(desired.clone());
                    }
                }
            }
            for m in &effective_mounts {
                if !new_head.iter().any(|existing| paths_eq(existing, m)) {
                    new_head.push(m.clone());
                }
            }
            for h in &current_head {
                if !new_head.iter().any(|existing| paths_eq(existing, h)) {
                    new_head.push(h.clone());
                }
            }

            let mut rebuilt = new_head;
            rebuilt.extend(tail_from_pak01);
            guard.snapshot.mounted_vpks = rebuilt;
        } else {
            let official_tail: Vec<String> = guard
                .snapshot
                .mounted_vpks
                .iter()
                .filter(|p| is_official_base_pak01_vpk(p))
                .cloned()
                .collect();
            let mut rebuilt = if desired_enabled_addon_vpks.is_empty() {
                let head_len = head_mounted_vpks(&guard.snapshot.mounted_vpks).len();
                let mut cur = guard.snapshot.mounted_vpks[..head_len].to_vec();
                for m in effective_mounts.iter().rev() {
                    cur.retain(|existing| !paths_eq(existing, m));
                    cur.insert(0, m.clone());
                }
                cur
            } else {
                desired_enabled_addon_vpks.to_vec()
            };
            rebuilt.extend(official_tail);
            guard.snapshot.mounted_vpks = rebuilt;
        }

        if guard.hold_real_os_locks {
            let to_lock: Vec<String> = guard
                .snapshot
                .mounted_vpks
                .iter()
                .filter(|p| !is_official_base_pak01_vpk(p))
                .cloned()
                .collect();
            for m in to_lock {
                if !guard
                    .held_vpk_handles
                    .iter()
                    .any(|(locked, _)| paths_eq(locked, &m))
                {
                    if let Ok(file) = open_without_share_delete(Path::new(&m)) {
                        guard.held_vpk_handles.push((m, file));
                    }
                }
            }
        }

        let phase = guard.snapshot.session_phase();
        let mut executed_commands = Vec::new();
        let warnings = Vec::new();
        let deferred_to_main_menu = if guard.snapshot.is_connected {
            guard.snapshot.dirty_in_game = true;
            let did_effective_change = !restricted
                || options.pre_unmount_applied
                || !unmount_vpks.is_empty()
                || !mounted_now.is_empty();
            if did_effective_change {
                if hints.has_models
                    || hints.has_materials
                    || (!restricted && hints.force_full_reload)
                {
                    executed_commands.push("r_flushlod; mat_reloadallmaterials".to_string());
                }
                if hints.has_scripts_or_hud || (!restricted && hints.force_full_reload) {
                    executed_commands.push(
                        "cl_engine_reload_rosetta; cc_reload; gameinstructor_reload_lessons"
                            .to_string(),
                    );
                } else if hints.has_models || hints.has_materials {
                    executed_commands.push("cl_engine_reload_rosetta".to_string());
                }
                if hints.has_missions_or_modes || (!restricted && hints.force_full_reload) {
                    executed_commands.push("mission_reload".to_string());
                }
                if hints.has_soundscripts || (!restricted && hints.force_full_reload) {
                    executed_commands.push(
                        "cl_soundemitter_reload; sv_soundemitter_flush; snd_async_flush".into(),
                    );
                } else if hints.has_sounds {
                    executed_commands.push("snd_async_flush".into());
                }
            }
            true
        } else {
            guard.snapshot.dirty_in_game = false;
            executed_commands.push("update_addon_paths; mission_reload".to_string());
            false
        };

        let report = HotplugSyncReport {
            applied: true,
            phase,
            unmounted_vpks: unmount_vpks.to_vec(),
            mounted_vpks: mounted_now,
            executed_commands,
            deferred_to_main_menu,
            warnings,
        };
        Ok((report, guard.snapshot.clone()))
    }

    fn detach_hook(&self, pid: u32) -> Result<(), CoreError> {
        let mut guard = self.inner.lock().unwrap();
        guard.calls.push(MockHookCall::DetachHook { pid });
        if let Some(ref err) = guard.detach_error {
            return Err(CoreError::Conflict(err.clone()));
        }
        if guard.snapshot.pid == pid {
            guard.attached = false;
        }
        Ok(())
    }

    fn spawn_game(
        &self,
        exe_path: &Path,
        _game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError> {
        let mut guard = self.inner.lock().unwrap();
        let pid = 7788;
        let has_insecure = args.iter().any(|a| a.eq_ignore_ascii_case("-insecure"));
        guard.calls.push(MockHookCall::SpawnGame {
            exe_path: exe_path.to_string_lossy().into_owned(),
            args: args.to_vec(),
        });
        guard.process = if has_insecure {
            DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path: Some(exe_path.to_string_lossy().into_owned()),
                engine_ready: true,
            }
        } else {
            DiscoveredGameProcess::SecuredInstance {
                pid,
                exe_path: Some(exe_path.to_string_lossy().into_owned()),
            }
        };
        guard.snapshot.pid = pid;
        guard.snapshot.insecure_verified = has_insecure;
        guard.attached = false;
        Ok(pid)
    }

    fn launch_via_steam(&self, steam_exe: &Path, extra_args: &[String]) -> Result<(), CoreError> {
        let mut guard = self.inner.lock().unwrap();
        let pid = 7789;
        let steam_opts = guard.steam_launch_options.clone().unwrap_or_default();
        let combined = format!("l4d2 {steam_opts} {}", extra_args.join(" "));
        let has_insecure = l4a_protocol::has_insecure_launch_flag(&combined);
        guard.calls.push(MockHookCall::LaunchViaSteam {
            steam_exe: steam_exe.to_string_lossy().into_owned(),
            extra_args: extra_args.to_vec(),
        });
        let exe_path = guard
            .steam_game_exe
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        guard.process = if has_insecure {
            DiscoveredGameProcess::InsecureInstance {
                pid,
                exe_path,
                engine_ready: true,
            }
        } else {
            DiscoveredGameProcess::SecuredInstance { pid, exe_path }
        };
        guard.snapshot.pid = pid;
        guard.snapshot.insecure_verified = has_insecure;
        guard.attached = false;
        Ok(())
    }

    fn detect_steam_exe(&self, _hint_dir: Option<&Path>) -> Option<PathBuf> {
        self.inner.lock().unwrap().steam_exe.clone()
    }
}
