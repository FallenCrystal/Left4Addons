use super::{DiscoveredGameProcess, GameHookBridge};
use crate::error::CoreError;
use l4a_protocol::{
    HookRuntimeSnapshot, HotplugReloadHints, HotplugSyncReport, HOOK_PROTOCOL_VERSION,
};
use std::fs::File;
use std::path::Path;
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
    },
    DetachHook {
        pid: u32,
    },
    SpawnInsecureGame {
        exe_path: String,
        args: Vec<String>,
    },
}

struct Inner {
    hook_dll_staged: bool,
    process: DiscoveredGameProcess,
    attached: bool,
    snapshot: HookRuntimeSnapshot,
    calls: Vec<MockHookCall>,
    held_vpk_handles: Vec<(String, File)>,
    hold_real_os_locks: bool,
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
                held_vpk_handles: Vec::new(),
                hold_real_os_locks: false,
            }),
        }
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
        let mut guard = self.inner.lock().unwrap();
        for p in paths {
            if !guard
                .snapshot
                .mounted_vpks
                .iter()
                .any(|existing| paths_eq(existing, p))
            {
                guard.snapshot.mounted_vpks.push(p.clone());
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

    pub fn calls(&self) -> Vec<MockHookCall> {
        self.inner.lock().unwrap().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.inner.lock().unwrap().calls.clear();
    }

    pub fn snapshot(&self) -> HookRuntimeSnapshot {
        self.inner.lock().unwrap().snapshot.clone()
    }
}

fn paths_eq(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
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
                    return Err(CoreError::Conflict("游戏引擎尚未完成初始化".into()));
                }
                guard.attached = true;
                guard.snapshot.pid = pid;
                guard.calls.push(MockHookCall::EnsureAttached { pid });
                Ok(guard.snapshot.clone())
            }
            DiscoveredGameProcess::SecuredInstance { .. } => Err(CoreError::Unsupported(
                "拒绝向未携带 -insecure 参数的受保护游戏实例注入 Hook".into(),
            )),
            _ => Err(CoreError::NotFound(format!("未找到运行中的游戏进程 {pid}"))),
        }
    }

    fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
        let guard = self.inner.lock().unwrap();
        (guard.attached && guard.snapshot.pid == pid).then(|| guard.snapshot.clone())
    }

    fn unmount_vpks(
        &self,
        pid: u32,
        paths: &[String],
    ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
        let mut guard = self.inner.lock().unwrap();
        if !guard.attached || guard.snapshot.pid != pid {
            return Err(CoreError::Conflict("组件管理 Hook 未连接".into()));
        }
        guard.calls.push(MockHookCall::UnmountVpks {
            pid,
            paths: paths.to_vec(),
        });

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
        Ok((removed, guard.snapshot.clone()))
    }

    fn apply_hotplug(
        &self,
        pid: u32,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
    ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
        let mut guard = self.inner.lock().unwrap();
        if !guard.attached || guard.snapshot.pid != pid {
            return Err(CoreError::Conflict("组件管理 Hook 未连接".into()));
        }
        guard.calls.push(MockHookCall::ApplyHotplug {
            pid,
            unmount_vpks: unmount_vpks.to_vec(),
            mount_vpks: mount_vpks.to_vec(),
            desired_enabled_addon_vpks: desired_enabled_addon_vpks.to_vec(),
            hints: hints.clone(),
        });

        let restricted = guard.snapshot.addons_restricted_by_server();
        let effective_mounts: Vec<String> = if restricted {
            mount_vpks
                .iter()
                .filter(|m| {
                    guard
                        .snapshot
                        .mounted_vpks
                        .iter()
                        .any(|existing| paths_eq(existing, m))
                })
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
        for m in effective_mounts.iter().rev() {
            guard
                .snapshot
                .mounted_vpks
                .retain(|existing| !paths_eq(existing, m));
            guard.snapshot.mounted_vpks.insert(0, m.clone());
            if !mounted_now.iter().any(|existing| paths_eq(existing, m)) {
                mounted_now.push(m.clone());
            }
            if guard.hold_real_os_locks
                && !guard
                    .held_vpk_handles
                    .iter()
                    .any(|(locked, _)| paths_eq(locked, m))
            {
                if let Ok(file) = open_without_share_delete(Path::new(m)) {
                    guard.held_vpk_handles.push((m.clone(), file));
                }
            }
        }
        mounted_now.reverse();

        let phase = guard.snapshot.session_phase();
        let mut executed_commands = Vec::new();
        let warnings = Vec::new();
        let deferred_to_main_menu = if guard.snapshot.is_connected {
            guard.snapshot.dirty_in_game = true;
            let did_effective_change =
                !restricted || !unmount_vpks.is_empty() || !mounted_now.is_empty();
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
                if hints.has_sounds || (!restricted && hints.force_full_reload) {
                    executed_commands.push(
                        "cl_soundemitter_reload; sv_soundemitter_reload; snd_async_flush".into(),
                    );
                }
            }
            true
        } else {
            guard.snapshot.dirty_in_game = false;
            guard.snapshot.mounted_vpks = desired_enabled_addon_vpks.to_vec();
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
        if guard.snapshot.pid == pid {
            guard.attached = false;
        }
        Ok(())
    }

    fn spawn_insecure_game(
        &self,
        exe_path: &Path,
        _game_root: &Path,
        args: &[String],
    ) -> Result<u32, CoreError> {
        let mut guard = self.inner.lock().unwrap();
        let pid = 7788;
        guard.calls.push(MockHookCall::SpawnInsecureGame {
            exe_path: exe_path.to_string_lossy().into_owned(),
            args: args.to_vec(),
        });
        guard.process = DiscoveredGameProcess::InsecureInstance {
            pid,
            exe_path: Some(exe_path.to_string_lossy().into_owned()),
            engine_ready: true,
        };
        guard.snapshot.pid = pid;
        guard.snapshot.insecure_verified = true;
        Ok(pid)
    }
}
