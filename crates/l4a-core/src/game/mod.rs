mod launch;
mod lifecycle;
mod manager;
#[cfg(any(test, feature = "test-support"))]
pub mod mock;
pub mod pe_exports;
#[cfg(windows)]
pub mod win32;

#[cfg(test)]
mod tests;

use crate::error::CoreError;
use crate::steam::detect_steam_exe_path;
use l4a_protocol::{
    win_vpk_match_key, AddonId, HookRuntimeSnapshot, HotplugApplyOptions, HotplugMapState,
    HotplugReloadHints, HotplugSyncReport,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[cfg_attr(not(any(windows, test)), allow(unused_imports))]
pub(crate) use launch::resolve_hook_dll_source_from_dirs;
pub use launch::{build_direct_launch_args, build_user_extra_tokens};
pub(crate) use launch::{collect_managed_vpk_dir_prefixes, default_hooks_search_dirs};
pub use manager::{GameInstanceManager, MutationRpcGuard};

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
