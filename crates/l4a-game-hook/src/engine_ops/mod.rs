//! Target-independent VPK path normalization, hotplug reload planner,
//! session state reconciler, and JSON RPC state machine.

mod apply;
mod reconcile;
#[cfg(test)]
pub(crate) mod tests;
mod vpk_order;

use core::ops::{Deref, DerefMut};
use std::collections::HashMap;

use l4a_protocol::{
    strip_win_dir_prefix, HookRpcRequest, HookRpcResponse, HookRuntimeSnapshot, HotplugVpkScope,
    HOOK_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};

pub use apply::format_server_restriction_warning;
pub use l4a_protocol::{
    normalize_win_vpk_path as normalize_win_path, win_vpk_match_key as vpk_match_key,
    win_vpk_paths_eq as vpk_paths_equivalent,
};
pub use vpk_order::canonicalize_engine_vpk_path;

pub const MAIN_MENU_SYNC_CMD: &str = "update_addon_paths; mission_reload";
pub const MAIN_MENU_DEFERRED_HUD_SYNC_CMD: &str = "update_addon_paths; mission_reload; cc_reload";
// CRITICAL (`engine.dll!Host_Init` +0x1915E6..+0x191894 & `ShouldLoadAddons` +0x17B770):
// `cl_soundemitter_reload` MUST NEVER execute at the Main Menu (`!is_connected`)! On cold boot,
// `Host_Init` initializes `soundemittersystem.dll` (`SV_InitGameDLL` / `ClientDLL_Init`) BEFORE
// `update_addon_paths`, loading official `update/pak01_dir.vpk`'s 54-file `game_sounds_manifest.txt`.
// At the Main Menu, `ShouldLoadAddons(0, NULL, NULL, 0)` mounts ALL enabled dormant campaign VPKs
// ahead of `update/pak01_dir.vpk` (and only flushes audio via `snd_async_flush`). Calling
// `cl_soundemitter_reload` at the Main Menu lets any dormant campaign shipping an outdated L4D1
// `scripts/game_sounds_manifest.txt` (e.g. Vienna Calling 2) wipe all L4D2 survivor voice scripts!
// Note: in retail `engine.dll`, `VEngineClient013[103]` (`ExecuteClientCmd`) runs `Cbuf_Execute`
// synchronously and `ShouldLoadAddons` already executes `hud_reloadscheme`, `r_flushlod`,
// `UncacheAllMaterials`, `VClient016[87]`, and `snd_async_flush`, so only `cc_reload` is needed.
pub const MAIN_MENU_EXTRA_RELOAD_CMD: &str = "cc_reload";
// CRITICAL (`client.dll+0x2C1B20` `CStatsCrawl::ApplySchemeSettings` `idiv [esi+0x210]`):
// `hud_reloadscheme` MUST NEVER be executed while `is_connected == true`! In-game, `CStatsCrawl`
// is instantiated on the viewport with `m_iTotalHeight == 0` and unconditionally crashes L4D2
// with `0xC0000094` (`STATUS_INTEGER_DIVIDE_BY_ZERO`). HUD `.vtf` textures still hot-reload live
// via `ReloadTextures()`, while `.res` VGUI layout reloads are deferred to Main Menu return.
pub const IN_GAME_POST_RELOAD_BASE_CMD: &str = "cl_engine_reload_rosetta";
pub const IN_GAME_SCRIPTS_HUD_RELOAD_CMD: &str =
    "cl_engine_reload_rosetta; cc_reload; gameinstructor_reload_lessons";
pub const IN_GAME_MISSION_RELOAD_CMD: &str = "mission_reload";
// CRITICAL (`mss32.dll+0x500D6` `RaiseException(0x406D1388)` `SetThreadName("MSSAsync")`):
// Valve's `ShouldLoadAddons` (+0x17B976) flushes VPK audio via `CAsyncWavDataCache::Flush(0)`
// (`snd_async_flush`, `engine.dll+0x37D60`), NEVER `snd_restart`! Pure `.wav`/`.mp3` replacements
// ONLY require `snd_async_flush`. When `scripts/game_sounds*.txt` or `level_sounds*.txt` actually
// changes in-game, `cl_soundemitter_reload` (`client.dll+0x1985D0`) reloads the shared
// `soundemittersystem.dll` singleton (`m_nInitCount` 2->0->2) and `sv_soundemitter_flush`
// (`server.dll+0x1D5F60` -> `LevelInitPreEntity` +0x1D5DB0) restores `maps/<map>_level_sounds.txt`
// (unlike `sv_soundemitter_reload` +0x1D7710, which only reloads `closecaption_english.dat`).
pub const IN_GAME_SOUNDS_RELOAD_CMD: &str = "snd_async_flush";
pub const IN_GAME_SOUNDSCRIPT_RELOAD_CMD: &str =
    "cl_soundemitter_reload; sv_soundemitter_flush; snd_async_flush";
pub const MODEL_AND_MAT_RELOAD_PSEUDO_CMD: &str = "r_flushlod; mat_reloadallmaterials";

pub const WARNING_MAPS_DEFERRED: &str = "game.warnings.mapsDeferred";
pub const WARNING_NON_ACP_PATH_SKIPPED: &str = "game.warnings.nonAcpPathSkipped";

/// Lightweight engine session state sampled during periodic 250ms main-thread ticks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LightweightSessionState {
    pub is_connected: bool,
    pub is_in_game: bool,
    pub level_name_short: String,
    #[serde(default)]
    pub sv_pure_level: u8,
    #[serde(default)]
    pub server_vanilla_mode: bool,
}

impl LightweightSessionState {
    pub fn restricts_addons(&self) -> bool {
        self.is_connected && (self.server_vanilla_mode || self.sv_pure_level > 0)
    }
}

/// Full engine runtime observation including `MOD` path and mounted `CPackedStore` VPK list.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EngineObservation {
    pub is_connected: bool,
    pub is_in_game: bool,
    pub level_name: String,
    pub level_name_short: String,
    pub mod_dir: String,
    pub mounted_vpks: Vec<String>,
    #[serde(default)]
    pub sv_pure_level: u8,
    #[serde(default)]
    pub server_vanilla_mode: bool,
    #[serde(default)]
    pub game_mode: String,
}

impl EngineObservation {
    pub fn restricts_addons(&self) -> bool {
        self.is_connected && (self.server_vanilla_mode || self.sv_pure_level > 0)
    }
}

/// Abstraction over 32-bit Source Engine interfaces (`VFileSystem018`, `VEngineClient013`,
/// `VMaterialSystem080`, `VEngineCvar007`, `VClient016`), enabling thorough host-side unit testing
/// on 64-bit Windows & Linux.
pub trait EngineBackend {
    fn pid(&self) -> u32;

    fn observe(&mut self) -> EngineObservation;

    fn observe_lightweight(&mut self) -> LightweightSessionState {
        let obs = self.observe();
        LightweightSessionState {
            is_connected: obs.is_connected,
            is_in_game: obs.is_in_game,
            level_name_short: obs.level_name_short,
            sv_pure_level: obs.sv_pure_level,
            server_vanilla_mode: obs.server_vanilla_mode,
        }
    }

    /// Quiesces async VPK I/O (`AsyncFinishAll(0)` + `BeginMapAccess()`) and optionally locks
    /// `IMaterialSystem::Lock()` when performing direct model/material reloads in-game.
    fn begin_filesystem_mutation(&mut self, lock_render_thread: bool);

    /// Idempotently releases `IMaterialSystem::Unlock(token)` while keeping `BeginMapAccess()` held.
    fn unlock_render_thread(&mut self);

    /// Releases `IMaterialSystem::Unlock(token)` (if still locked) and `EndMapAccess()`.
    fn end_filesystem_mutation(&mut self);

    /// Moves or mounts `path` at `m_VPKFiles` HEAD (`PATH_ADD_TO_HEAD = 0`) ahead of `pak01_dir.vpk`.
    fn reorder_or_add_vpk_head(&mut self, path: &str);

    fn remove_vpk(&mut self, path: &str);

    fn execute_client_cmd(&mut self, cmd: &str);

    /// Executes the `ShouldLoadAddons` model-safe & material-safe reload sequence while
    /// `begin_filesystem_mutation(true)` holds `IMaterialSystem::Lock()`:
    /// `UncacheAllMaterials()` -> synchronous `r_flushlod()` (`Studio_ReloadModels(true)`) ->
    /// `CacheUsedMaterials()` -> `CHLClient::vslot[87]()`.
    fn reload_models_and_materials_locked(&mut self);

    /// Releases `IMaterialSystem::Unlock(token)` first (so `ForceSingleThreaded()` never mutates
    /// `m_ThreadMode` while `Lock()` is held under `mat_queue_mode 2`) and executes
    /// `IMaterialSystem::ReloadTextures()` while `BeginMapAccess()` remains active.
    fn reload_textures_unlocked(&mut self);

    fn path_exists_on_disk(&self, path: &str) -> bool;

    fn can_encode_vpk_path(&self, _path: &str) -> bool {
        true
    }
}

/// RAII guard guaranteeing `end_filesystem_mutation` runs even on early return or panic unwind.
struct FilesystemMutationScope<'a, B: EngineBackend>(&'a mut HookStateMachine<B>);

impl<B: EngineBackend> Deref for FilesystemMutationScope<'_, B> {
    type Target = HookStateMachine<B>;

    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl<B: EngineBackend> DerefMut for FilesystemMutationScope<'_, B> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}

impl<B: EngineBackend> Drop for FilesystemMutationScope<'_, B> {
    fn drop(&mut self) {
        self.0.backend.end_filesystem_mutation();
    }
}

/// Stateful coordinator running on L4D2's main thread.
pub struct HookStateMachine<B: EngineBackend> {
    backend: B,
    insecure_verified: bool,
    baseline_initialized: bool,
    dirty_in_game: bool,
    dirty_hud_in_game: bool,
    session_reordered: bool,
    pending_transition_reload: bool,
    pending_main_menu_post_sync: bool,
    pending_main_menu_post_sync_model_reload: bool,
    pending_main_menu_unmounts: Vec<String>,
    pending_in_game_soundemitter_reload: bool,
    reloaded_soundscripts_in_map: bool,
    was_connected: bool,
    was_in_game: bool,
    last_restricted_in_game: bool,
    last_strict_purity: bool,
    last_level_name_short: String,
    session_unmounted_vpks: Vec<String>,
    // A live override can outlast its entry in the desired list.
    hotplug_override_vpks: Vec<String>,
    vpk_scopes: HashMap<String, HotplugVpkScope>,
    desired_enabled_addon_vpks: Vec<String>,
}

impl<B: EngineBackend> HookStateMachine<B> {
    pub fn new(backend: B, insecure_verified: bool) -> Self {
        let mut machine = Self::new_deferred(backend, insecure_verified);
        machine.sync_initial_baseline();
        machine
    }

    /// Creates the state machine without touching any live engine pointers (safe on worker threads);
    /// initial session baseline is captured on L4D2's main thread on the first tick or RPC.
    pub fn new_deferred(backend: B, insecure_verified: bool) -> Self {
        Self {
            backend,
            insecure_verified,
            baseline_initialized: false,
            dirty_in_game: false,
            dirty_hud_in_game: false,
            session_reordered: false,
            pending_transition_reload: false,
            pending_main_menu_post_sync: false,
            pending_main_menu_post_sync_model_reload: false,
            pending_main_menu_unmounts: Vec::new(),
            pending_in_game_soundemitter_reload: false,
            reloaded_soundscripts_in_map: false,
            was_connected: false,
            was_in_game: false,
            last_restricted_in_game: false,
            last_strict_purity: false,
            last_level_name_short: String::new(),
            session_unmounted_vpks: Vec::new(),
            hotplug_override_vpks: Vec::new(),
            vpk_scopes: HashMap::new(),
            desired_enabled_addon_vpks: Vec::new(),
        }
    }

    pub fn sync_initial_baseline(&mut self) {
        if self.baseline_initialized {
            return;
        }
        let initial = self.backend.observe_lightweight();
        self.was_connected = initial.is_connected;
        self.was_in_game = initial.is_in_game;
        self.last_restricted_in_game = initial.restricts_addons();
        self.last_strict_purity = initial.is_connected && initial.sv_pure_level >= 2;
        self.last_level_name_short = if initial.is_connected {
            initial.level_name_short
        } else {
            String::new()
        };
        self.baseline_initialized = true;
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn is_dirty_in_game(&self) -> bool {
        self.dirty_in_game
    }

    pub fn needs_periodic_reconcile(&self) -> bool {
        self.dirty_in_game || self.pending_main_menu_post_sync
    }

    pub fn session_unmounted_vpks(&self) -> &[String] {
        &self.session_unmounted_vpks
    }

    pub fn desired_enabled_addon_vpks(&self) -> &[String] {
        &self.desired_enabled_addon_vpks
    }

    pub fn current_snapshot(&mut self) -> HookRuntimeSnapshot {
        let obs = self.backend.observe();
        self.build_snapshot(&obs)
    }

    fn enter_mutation_scope(&mut self, lock_render_thread: bool) -> FilesystemMutationScope<'_, B> {
        self.backend.begin_filesystem_mutation(lock_render_thread);
        FilesystemMutationScope(self)
    }

    fn reload_models_materials_and_textures(&mut self) {
        self.backend.reload_models_and_materials_locked();
        self.backend.reload_textures_unlocked();
    }

    fn build_snapshot(&self, obs: &EngineObservation) -> HookRuntimeSnapshot {
        HookRuntimeSnapshot {
            pid: self.backend.pid(),
            protocol_version: HOOK_PROTOCOL_VERSION,
            insecure_verified: self.insecure_verified,
            is_connected: obs.is_connected,
            is_in_game: obs.is_in_game,
            level_name: obs.level_name.clone(),
            level_name_short: obs.level_name_short.clone(),
            mod_dir: normalize_win_path(&obs.mod_dir),
            mounted_vpks: obs
                .mounted_vpks
                .iter()
                .map(|p| normalize_win_path(p))
                .collect(),
            dirty_in_game: self.dirty_in_game,
            sv_pure_level: if obs.is_connected {
                obs.sv_pure_level
            } else {
                0
            },
            server_vanilla_mode: obs.is_connected && obs.server_vanilla_mode,
            game_mode: if obs.is_connected {
                obs.game_mode.clone()
            } else {
                String::new()
            },
        }
    }

    fn add_session_unmounted(&mut self, norm_path: &str) {
        let key = vpk_match_key(norm_path);
        if key.is_empty() {
            return;
        }
        self.desired_enabled_addon_vpks
            .retain(|existing| vpk_match_key(existing) != key);
        self.hotplug_override_vpks
            .retain(|existing| vpk_match_key(existing) != key);
        if !self
            .session_unmounted_vpks
            .iter()
            .any(|existing| vpk_match_key(existing) == key)
        {
            self.session_unmounted_vpks.push(norm_path.to_string());
        }
    }

    fn record_hotplug_override(&mut self, path: &str) {
        if !self
            .hotplug_override_vpks
            .iter()
            .any(|saved| vpk_paths_equivalent(saved, path))
        {
            self.hotplug_override_vpks.push(path.to_string());
        }
    }

    fn record_custom_directory_mounts(&mut self, mod_dir: &str, paths: &[String]) {
        let mod_dir = normalize_win_path(mod_dir);
        if mod_dir.is_empty() {
            return;
        }
        let addons_dir = format!(r"{mod_dir}\addons");
        for path in paths {
            if strip_win_dir_prefix(path, &addons_dir).is_none() {
                self.record_hotplug_override(path);
            }
        }
    }

    pub(super) fn reset_session_tracking(&mut self) {
        self.dirty_in_game = false;
        self.dirty_hud_in_game = false;
        self.session_reordered = false;
        self.pending_transition_reload = false;
        self.was_connected = false;
        self.was_in_game = false;
        self.last_restricted_in_game = false;
        self.last_strict_purity = false;
        self.last_level_name_short.clear();
    }
}

pub(super) fn collect_unmanaged_addons_dir_vpks(
    mod_dir: &str,
    head_mounted: &[String],
    desired_keys: &std::collections::HashSet<String>,
    out: &mut Vec<String>,
) {
    if mod_dir.trim().is_empty() {
        return;
    }
    let addons_dir = format!("{}\\addons", normalize_win_path(mod_dir));
    for mounted in head_mounted {
        let norm_m = normalize_win_path(mounted);
        if strip_win_dir_prefix(&norm_m, &addons_dir).is_some()
            && !desired_keys.contains(&vpk_match_key(&norm_m))
            && !out.iter().any(|e| vpk_paths_equivalent(e, &norm_m))
        {
            out.push(norm_m);
        }
    }
}

/// Serializes a `HookRpcResponse::Error` JSON line (without trailing `\n`), falling back to a
/// minimal static JSON frame if serialization fails.
pub(crate) fn hook_error_json(code: &str, message: impl Into<String>) -> String {
    serde_json::to_string(&HookRpcResponse::Error {
        code: code.to_string(),
        message: message.into(),
    })
    .unwrap_or_else(|_| format!(r#"{{"status":"error","code":"{code}","message":"error"}}"#))
}

/// Parses a single newline-delimited JSON RPC request frame and returns the serialized JSON line
/// (without trailing `\n`) plus a boolean indicating whether `Shutdown` was requested.
pub fn dispatch_rpc_json_line<B: EngineBackend>(
    machine: &mut HookStateMachine<B>,
    line: &str,
) -> (String, bool) {
    let trimmed = line.trim();
    match serde_json::from_str::<HookRpcRequest>(trimmed) {
        Ok(req) => {
            let is_shutdown = matches!(req, HookRpcRequest::Shutdown);
            let resp = machine.handle_request(req);
            let json = serde_json::to_string(&resp)
                .unwrap_or_else(|err| hook_error_json("serialize_error", err.to_string()));
            (json, is_shutdown)
        }
        Err(err) => (
            hook_error_json(
                "invalid_request",
                format!("invalid HookRpcRequest JSON: {err}"),
            ),
            false,
        ),
    }
}
