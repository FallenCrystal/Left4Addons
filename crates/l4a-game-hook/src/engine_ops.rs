//! Target-independent VPK path normalization, hotplug reload planner,
//! session state reconciler, and JSON RPC state machine.

use core::ops::{Deref, DerefMut};
use std::collections::{HashMap, HashSet};

use l4a_protocol::{
    head_mounted_vpks, strip_win_dir_prefix, GameSessionPhase, HookRpcRequest, HookRpcResponse,
    HookRuntimeSnapshot, HotplugApplyOptions, HotplugReloadHints, HotplugSyncReport,
    HotplugVpkScope, HOOK_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};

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

pub fn format_server_restriction_warning(
    server_vanilla_mode: bool,
    sv_pure_level: u8,
    game_mode: &str,
) -> String {
    let mode = game_mode.trim();
    match (server_vanilla_mode, sv_pure_level > 0) {
        (true, true) => {
            format!(r#"i18n:game.warnings.serverRestrictedBoth:{{"level":{sv_pure_level}}}"#)
        }
        (true, false) if !mode.is_empty() => {
            let encoded_mode = serde_json::to_string(mode).unwrap_or_else(|_| "\"\"".to_string());
            format!(r#"i18n:game.warnings.serverRestrictedModeNamed:{{"mode":{encoded_mode}}}"#)
        }
        (true, false) => "game.warnings.serverRestrictedMode".to_string(),
        (false, true) => {
            format!(r#"i18n:game.warnings.serverRestrictedPure:{{"level":{sv_pure_level}}}"#)
        }
        (false, false) => String::new(),
    }
}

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

    /// Mounts `path` at `m_VPKFiles` HEAD (`PATH_ADD_TO_HEAD = 0`) ahead of `pak01_dir.vpk`.
    fn add_vpk_head(&mut self, path: &str);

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

/// Normalizes a Windows file path to Source Engine `VFileSystem018` conventions:
/// - Strips extended-length `\\?\UNC\` / `\\?\` prefixes produced by `std::fs::canonicalize`
/// - Converts `/` to `\`
/// - Collapses duplicate `\` separators (preserving leading UNC `\\`)
/// - Trims trailing `\` except on drive roots (`C:\`)
pub fn normalize_win_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut replaced: String = trimmed
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();

    let upper_prefix: String = replaced
        .chars()
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    if upper_prefix.starts_with(r"\\?\UNC\") {
        replaced = format!(r"\\{}", &replaced[8..]);
    } else if replaced.starts_with(r"\\?\") {
        replaced = replaced[4..].to_string();
    }

    let is_unc = replaced.starts_with(r"\\");
    let mut out = String::with_capacity(replaced.len());
    let mut prev_backslash = false;

    for (idx, ch) in replaced.chars().enumerate() {
        if ch == '\\' {
            if is_unc && idx < 2 {
                out.push('\\');
                prev_backslash = idx == 1;
                continue;
            }
            if !prev_backslash {
                out.push('\\');
                prev_backslash = true;
            }
        } else {
            out.push(ch);
            prev_backslash = false;
        }
    }

    while out.len() > 3 && out.ends_with('\\') {
        let bytes = out.as_bytes();
        if out.len() == 3 && bytes[1] == b':' {
            break;
        }
        out.pop();
    }

    out
}

/// Matches `engine.dll!ShouldLoadAddons` VPK path casing (`g:\steamlibrary\...\left4dead2\addons\File.vpk`):
/// `filesystem_stdio.dll`'s `AddVPKFile`, `ReorderOrAddVPKFile`, and `RemoveVPKFile` all compare `m_VPKFiles`
/// entries using case-sensitive `strcmp` (`+0x241F0`), while `ShouldLoadAddons` always lowercases the directory
/// prefix and preserves only the filename casing. Lowercasing the directory prefix prevents duplicate
/// `CPackedStore` mounts (which otherwise double map-load I/O and execute `scriptedmode_addon.nut` twice,
/// triggering infinite `ScriptMode_Init` recursion in addons such as `Left4Lib` + `Admin System`).
pub fn canonicalize_engine_vpk_path(raw: &str) -> String {
    let norm = normalize_win_path(raw);
    match norm.rfind('\\') {
        Some(sep_idx) => {
            let dir_lower = norm[..=sep_idx].to_lowercase();
            format!("{dir_lower}{}", &norm[sep_idx + 1..])
        }
        None => norm,
    }
}

/// Canonical case-folded key used to compare and deduplicate VPK paths.
/// Also normalizes `_dir.vpk` to `.vpk` so multi-chunk `_dir.vpk` pack names match base `.vpk` queries.
pub fn vpk_match_key(path: &str) -> String {
    let norm = normalize_win_path(path).to_lowercase();
    if let Some(stem) = norm.strip_suffix("_dir.vpk") {
        format!("{stem}.vpk")
    } else {
        norm
    }
}

pub fn vpk_paths_equivalent(a: &str, b: &str) -> bool {
    let ka = vpk_match_key(a);
    let kb = vpk_match_key(b);
    !ka.is_empty() && ka == kb
}

fn dedup_normalized_paths(paths: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for raw in paths {
        let norm = normalize_win_path(raw);
        if norm.is_empty() {
            continue;
        }
        let key = vpk_match_key(&norm);
        if seen.insert(key) {
            out.push(norm);
        }
    }
    out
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

    fn override_mounts_for_reconcile(&self) -> Vec<String> {
        self.desired_enabled_addon_vpks
            .iter()
            .filter(|path| {
                matches!(
                    self.vpk_scopes.get(&vpk_match_key(path)),
                    Some(HotplugVpkScope::Global | HotplugVpkScope::Mode)
                ) && self
                    .hotplug_override_vpks
                    .iter()
                    .any(|saved| vpk_paths_equivalent(saved, path))
            })
            .cloned()
            .collect()
    }

    fn unmounts_for_reconcile(&self, obs: &EngineObservation, restricted: bool) -> Vec<String> {
        let affected_paths: Vec<_> = obs
            .mounted_vpks
            .iter()
            .filter(|path| {
                let scope = self.vpk_scopes.get(&vpk_match_key(path));
                let disabled = self
                    .session_unmounted_vpks
                    .iter()
                    .any(|saved| vpk_paths_equivalent(saved, path));
                let restricted_mount = restricted
                    && (scope == Some(&HotplugVpkScope::Global)
                        || (obs.sv_pure_level >= 2 && scope == Some(&HotplugVpkScope::Mode))
                        || self
                            .hotplug_override_vpks
                            .iter()
                            .any(|saved| vpk_paths_equivalent(saved, path)));
                if disabled {
                    return true;
                }
                if !restricted_mount {
                    return false;
                }
                match scope {
                    Some(HotplugVpkScope::Global) => true,
                    Some(HotplugVpkScope::Mode) => obs.sv_pure_level >= 2,
                    Some(HotplugVpkScope::Selective { maps }) => {
                        !obs.level_name_short.trim().is_empty()
                            && (obs.is_in_game || !restricted)
                            && maps
                                .iter()
                                .all(|map| !map.eq_ignore_ascii_case(obs.level_name_short.trim()))
                    }
                    _ => true,
                }
            })
            .cloned()
            .collect();
        dedup_normalized_paths(&affected_paths)
    }

    /// Mounts/reorders an ordered slice `[v0, v1, ..., vN]` at `m_VPKFiles` HEAD (`PATH_ADD_TO_HEAD = 0`)
    /// by iterating in reverse so `v0` ends up at `m_VPKFiles[0]` (highest priority), ahead of `pak01_dir.vpk`.
    /// Canonicalizes directory prefixes to lowercase and purges any differently-cased `strcmp` duplicates.
    /// Returns `true` if any existing on-disk path could not be encoded in the active Windows `CP_ACP` (and had no 8.3 short path).
    fn mount_ordered_at_head(
        &mut self,
        ordered_paths: &[String],
        currently_mounted: &[String],
    ) -> bool {
        let mut skipped_non_acp = false;
        for path in ordered_paths.iter().rev() {
            if !self.backend.path_exists_on_disk(path) {
                continue;
            }
            if !self.backend.can_encode_vpk_path(path) {
                skipped_non_acp = true;
                continue;
            }
            let canonical = canonicalize_engine_vpk_path(path);
            let final_path = if currently_mounted.iter().any(|m| m == &canonical) {
                canonical
            } else if let Some(existing_lower_dir) = currently_mounted.iter().find(|m| {
                vpk_paths_equivalent(m, &canonical)
                    && m.rfind('\\')
                        .is_some_and(|idx| m[..idx].chars().all(|c| !c.is_ascii_uppercase()))
            }) {
                existing_lower_dir.clone()
            } else {
                canonical
            };

            for mounted in currently_mounted {
                if vpk_paths_equivalent(mounted, &final_path) && mounted != &final_path {
                    self.backend.remove_vpk(mounted);
                }
            }
            self.backend.reorder_or_add_vpk_head(&final_path);
        }
        skipped_non_acp
    }

    /// Builds the unified ordered addon list `[v0, ..., vN]` to place at `m_VPKFiles` HEAD
    /// when at the Main Menu (`!is_connected`), where `ShouldLoadAddons(0, NULL, NULL, 0)` mounts
    /// all enabled addons (`eAddonType == 0`, `1`, and `2`).
    fn build_target_head_order(&self, norm_mounts: &[String]) -> Vec<String> {
        if self.desired_enabled_addon_vpks.is_empty() {
            return norm_mounts.to_vec();
        }
        let mut out = self.desired_enabled_addon_vpks.clone();
        let mut seen: HashSet<String> = out.iter().map(|p| vpk_match_key(p)).collect();
        for mount in norm_mounts {
            let k = vpk_match_key(mount);
            if seen.insert(k) {
                out.push(mount.clone());
            }
        }
        out
    }

    /// Builds the ordered addon list `[v0, ..., vN]` to place at `m_VPKFiles` HEAD while in-game
    /// (`is_connected == true`), strictly preserving `engine.dll!ShouldLoadAddons` selective
    /// campaign/mode scoping on both dedicated servers (`!sv.IsActive()`, where inactive campaigns
    /// are unmounted) and local singleplayer/listen servers (`sv.IsActive() != 0`, where
    /// `+0x17B917` mounts inactive campaigns at `PATH_ADD_TO_TAIL = 1` *behind* `pak01_dir.vpk`):
    /// - Only treats entries in `head_mounted_vpks(currently_mounted)` (ahead of the first official
    ///   `pak01_dir.vpk`) as active in-map mounts, NEVER hoisting tail-mounted dormant campaigns
    ///   ahead of `pak01_dir.vpk`.
    /// - Preserves the exact relative priority of `(head_mounted ∪ active_mounts) \ unmounting`
    ///   according to `desired_enabled_addon_vpks` (falling back to existing `head_mounted` order
    ///   for any active mounts not listed in `desired_enabled_addon_vpks`).
    fn build_in_game_head_order(
        &self,
        active_mounts: &[String],
        currently_mounted: &[String],
        unmounting: &[String],
    ) -> Vec<String> {
        if self.desired_enabled_addon_vpks.is_empty() {
            return active_mounts.to_vec();
        }
        let head_mounted = head_mounted_vpks(currently_mounted);
        let mount_keys: HashSet<String> = active_mounts.iter().map(|p| vpk_match_key(p)).collect();
        let head_mounted_keys: HashSet<String> =
            head_mounted.iter().map(|p| vpk_match_key(p)).collect();
        let unmount_keys: HashSet<String> = unmounting.iter().map(|p| vpk_match_key(p)).collect();

        let mut out = Vec::with_capacity(active_mounts.len() + head_mounted.len());
        let mut seen = HashSet::new();

        for desired in &self.desired_enabled_addon_vpks {
            let k = vpk_match_key(desired);
            if k.is_empty() {
                continue;
            }
            let eligible = mount_keys.contains(&k)
                || (head_mounted_keys.contains(&k) && !unmount_keys.contains(&k));
            if eligible && seen.insert(k) {
                out.push(desired.clone());
            }
        }

        for mount in active_mounts {
            let k = vpk_match_key(mount);
            if !k.is_empty() && seen.insert(k) {
                out.push(mount.clone());
            }
        }

        out
    }

    /// Unmounts all requested VPKs by calling `RemoveVPKFile` on both the normalized caller path
    /// and any case-insensitively matching entry from `GetVPKFileNames()`.
    fn unmount_paths_internal(
        &mut self,
        requested: &[String],
        currently_mounted: &[String],
        record_session_unmount: bool,
    ) -> Vec<String> {
        let normalized_requests = dedup_normalized_paths(requested);
        if normalized_requests.is_empty() {
            return Vec::new();
        }

        let mut unmounted = Vec::new();
        for norm in &normalized_requests {
            let mut matched_mounted: Vec<String> = Vec::new();
            for mounted in currently_mounted {
                if vpk_paths_equivalent(mounted, norm) {
                    matched_mounted.push(mounted.clone());
                }
            }

            self.backend.remove_vpk(norm);
            for exact_mounted in &matched_mounted {
                if exact_mounted != norm {
                    self.backend.remove_vpk(exact_mounted);
                }
            }

            if record_session_unmount {
                self.add_session_unmounted(norm);
            }

            if !matched_mounted.is_empty() {
                unmounted.push(norm.clone());
            }
        }

        unmounted
    }

    /// Periodic ~250ms main-thread reconciliation:
    /// 1. When returning to Main Menu (`!is_connected`) after in-game hotplugging (`dirty_in_game`),
    ///    runs `update_addon_paths; mission_reload` (outside any `IMaterialSystem` lock!) so
    ///    `engine.dll`'s `g_AddonInfo` & `addonlist.txt` catch up.
    /// 2. When transitioning maps or switching server purity / `RestrictAddons` modes (`level_name_short`
    ///    or `restricts_addons` changed while `is_connected` and `dirty_in_game`), either:
    ///    - Under server restriction (`server_vanilla_mode || sv_pure_level > 0`): evicts both
    ///      disabled add-ons and Hotplug overrides without recording permanent unmounts,
    ///      strictly honoring `ShouldLoadAddons(1, ...)` / `sv_pure`; or
    ///    - Under unrestricted sessions: re-applies `RemoveVPKFile` on `session_unmounted_vpks` and
    ///      reverse-order `ReorderOrAddVPKFile(..., 0)` on `desired_enabled_addon_vpks`.
    pub fn tick_reconcile(&mut self) {
        self.sync_initial_baseline();
        let state = self.backend.observe_lightweight();
        let restricted = state.restricts_addons();
        let strict_purity = state.is_connected && state.sv_pure_level >= 2;

        if self.dirty_in_game {
            if !state.is_connected {
                // Main Menu Return Auto-Sync (m_nSignonState < 2) — do NOT hold MaterialSystem::Lock here!
                let sync_cmd = if self.dirty_hud_in_game {
                    MAIN_MENU_DEFERRED_HUD_SYNC_CMD
                } else {
                    MAIN_MENU_SYNC_CMD
                };
                self.backend.execute_client_cmd(sync_cmd);
                if self.reloaded_soundscripts_in_map {
                    self.pending_in_game_soundemitter_reload = true;
                    self.reloaded_soundscripts_in_map = false;
                }
                self.dirty_in_game = false;
                self.dirty_hud_in_game = false;
                self.session_reordered = false;
                self.pending_transition_reload = false;
                self.pending_main_menu_post_sync = !self.desired_enabled_addon_vpks.is_empty()
                    || !self.session_unmounted_vpks.is_empty();
                self.pending_main_menu_post_sync_model_reload = false;
                self.pending_main_menu_unmounts = std::mem::take(&mut self.session_unmounted_vpks);
                self.was_connected = false;
                self.was_in_game = false;
                self.last_restricted_in_game = false;
                self.last_strict_purity = false;
                self.last_level_name_short.clear();
                // Retail `ExecuteClientCmd` (`VEngineClient013[103]`) runs `Cbuf_Execute` synchronously,
                // so run Main Menu cleanup immediately rather than leaving a reconnect race window.
                self.reconcile_post_main_menu_cmd();
                return;
            }

            let new_map = state.level_name_short.trim();
            let map_ready = !new_map.is_empty()
                && (state.is_in_game || (!restricted && !self.last_restricted_in_game));
            let map_changed =
                map_ready && !new_map.eq_ignore_ascii_case(self.last_level_name_short.trim());
            let restriction_changed = map_ready
                && (restricted != self.last_restricted_in_game
                    || strict_purity != self.last_strict_purity);
            let entered_gameplay = state.is_in_game && (!self.was_in_game || !self.was_connected);

            if map_changed || restriction_changed {
                let obs = self.backend.observe();
                if restricted {
                    let to_evict = self.unmounts_for_reconcile(&obs, true);
                    if !to_evict.is_empty() {
                        let head_before = head_mounted_vpks(&obs.mounted_vpks);
                        let mut scope = self.enter_mutation_scope(state.is_in_game);
                        let evicted =
                            scope.unmount_paths_internal(&to_evict, &obs.mounted_vpks, false);
                        let evicted_from_head = evicted
                            .iter()
                            .any(|u| head_before.iter().any(|h| vpk_paths_equivalent(h, u)));
                        if evicted_from_head {
                            if state.is_in_game {
                                scope.reload_models_materials_and_textures();
                                scope.pending_transition_reload = false;
                            } else {
                                scope.pending_transition_reload = true;
                            }
                        } else {
                            scope.pending_transition_reload = false;
                        }
                    } else {
                        self.pending_transition_reload = false;
                    }
                } else {
                    let to_unmount = self.unmounts_for_reconcile(&obs, false);
                    let session_mounts = self.override_mounts_for_reconcile();
                    let has_reordering =
                        self.session_reordered && !self.desired_enabled_addon_vpks.is_empty();
                    if !to_unmount.is_empty() || !session_mounts.is_empty() || has_reordering {
                        let head_before = head_mounted_vpks(&obs.mounted_vpks);
                        let head_order = self.build_in_game_head_order(
                            &session_mounts,
                            &obs.mounted_vpks,
                            &to_unmount,
                        );
                        let mut scope = self.enter_mutation_scope(state.is_in_game);
                        let unmounted =
                            scope.unmount_paths_internal(&to_unmount, &obs.mounted_vpks, false);
                        let unmounted_from_head = unmounted
                            .iter()
                            .any(|u| head_before.iter().any(|h| vpk_paths_equivalent(h, u)));
                        let should_reorder_head = (!session_mounts.is_empty() || has_reordering)
                            && !head_order.is_empty();
                        if should_reorder_head {
                            let _ = scope.mount_ordered_at_head(&head_order, &obs.mounted_vpks);
                        }
                        if unmounted_from_head || should_reorder_head {
                            if state.is_in_game {
                                scope.reload_models_materials_and_textures();
                                scope.pending_transition_reload = false;
                            } else {
                                scope.pending_transition_reload = true;
                            }
                        } else {
                            scope.pending_transition_reload = false;
                        }
                    } else {
                        self.pending_transition_reload = false;
                    }
                }
                self.last_level_name_short = new_map.to_string();
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            } else if self.pending_transition_reload && state.is_in_game {
                let obs = self.backend.observe();
                if restricted {
                    let to_evict = self.unmounts_for_reconcile(&obs, true);
                    {
                        let mut scope = self.enter_mutation_scope(true);
                        let _ = scope.unmount_paths_internal(&to_evict, &obs.mounted_vpks, false);
                        scope.reload_models_materials_and_textures();
                        scope.pending_transition_reload = false;
                    }
                } else {
                    let to_unmount = self.unmounts_for_reconcile(&obs, false);
                    let session_mounts = self.override_mounts_for_reconcile();
                    let has_reordering =
                        self.session_reordered && !self.desired_enabled_addon_vpks.is_empty();
                    let head_order = self.build_in_game_head_order(
                        &session_mounts,
                        &obs.mounted_vpks,
                        &to_unmount,
                    );
                    {
                        let mut scope = self.enter_mutation_scope(true);
                        let _ = scope.unmount_paths_internal(&to_unmount, &obs.mounted_vpks, false);
                        if (!session_mounts.is_empty() || has_reordering) && !head_order.is_empty()
                        {
                            let _ = scope.mount_ordered_at_head(&head_order, &obs.mounted_vpks);
                        }
                        scope.reload_models_materials_and_textures();
                        scope.pending_transition_reload = false;
                    }
                }
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            } else if entered_gameplay {
                // Same-map restart or quick reconnect (`c1m1_hotel -> c1m1_hotel`) still triggers
                // `ShouldLoadAddons`, which resets `m_VPKFiles` to stale `g_AddonInfo` state.
                let obs = self.backend.observe();
                let to_unmount = self.unmounts_for_reconcile(&obs, restricted);
                let session_mounts = if restricted {
                    Vec::new()
                } else {
                    self.override_mounts_for_reconcile()
                };
                let head_now = head_mounted_vpks(&obs.mounted_vpks);
                let head_order = if restricted {
                    Vec::new()
                } else {
                    self.build_in_game_head_order(&session_mounts, &obs.mounted_vpks, &to_unmount)
                };
                let has_reordering =
                    self.session_reordered && !self.desired_enabled_addon_vpks.is_empty();
                let should_reorder_head = !restricted
                    && (!session_mounts.is_empty() || has_reordering)
                    && !head_order.is_empty()
                    && (head_now.len() < head_order.len()
                        || head_order
                            .iter()
                            .enumerate()
                            .any(|(idx, exp)| !vpk_paths_equivalent(&head_now[idx], exp)));
                if !to_unmount.is_empty() || should_reorder_head {
                    let head_before = head_now;
                    let mut scope = self.enter_mutation_scope(true);
                    let unmounted =
                        scope.unmount_paths_internal(&to_unmount, &obs.mounted_vpks, false);
                    let unmounted_from_head = unmounted
                        .iter()
                        .any(|u| head_before.iter().any(|h| vpk_paths_equivalent(h, u)));
                    if should_reorder_head {
                        let _ = scope.mount_ordered_at_head(&head_order, &obs.mounted_vpks);
                    }
                    if unmounted_from_head || should_reorder_head {
                        scope.reload_models_materials_and_textures();
                    }
                }
                if !new_map.is_empty() {
                    self.last_level_name_short = new_map.to_string();
                }
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            }
        } else if state.is_connected {
            self.pending_main_menu_post_sync = false;
            self.pending_main_menu_post_sync_model_reload = false;
            if !self.pending_main_menu_unmounts.is_empty() {
                let stranded = std::mem::take(&mut self.pending_main_menu_unmounts);
                for path in stranded {
                    self.add_session_unmounted(&path);
                }
                self.dirty_in_game = true;
            }
            let new_map = state.level_name_short.trim();
            if !new_map.is_empty() {
                self.last_level_name_short = new_map.to_string();
            }
            self.last_restricted_in_game = restricted;
            self.last_strict_purity = strict_purity;
        } else {
            if self.pending_main_menu_post_sync {
                self.reconcile_post_main_menu_cmd();
            }
            if self.reloaded_soundscripts_in_map {
                self.pending_in_game_soundemitter_reload = true;
                self.reloaded_soundscripts_in_map = false;
            }
            self.last_level_name_short.clear();
            self.last_restricted_in_game = false;
            self.last_strict_purity = false;
        }

        if state.is_connected
            && state.is_in_game
            && !state.level_name_short.trim().is_empty()
            && self.pending_in_game_soundemitter_reload
        {
            self.backend
                .execute_client_cmd(IN_GAME_SOUNDSCRIPT_RELOAD_CMD);
            self.pending_in_game_soundemitter_reload = false;
        }

        self.was_connected = state.is_connected;
        self.was_in_game = state.is_in_game;
    }

    /// Converges `m_VPKFiles` on the frame *after* `ExecuteClientCmd("update_addon_paths; ...")`
    /// (`Cbuf_AddText` -> `CEngine::Frame` -> `Cbuf_Execute`) finishes running at the Main Menu:
    /// - Evicts any `DummyV1`/`DummyV2` placeholder `.vpk`s or disabled addons that `ShouldLoadAddons`
    ///   re-mounted from `addons\` / `addons\workshop\` (releasing their Win32 `CPackedStore` file locks);
    /// - Restores exact `desired_enabled_addon_vpks` `PATH_ADD_TO_HEAD` priority order if `ShouldLoadAddons`
    ///   altered it or unmounted custom-directory VPKs.
    fn reconcile_post_main_menu_cmd(&mut self) {
        self.pending_main_menu_post_sync = false;
        let reload_models =
            std::mem::replace(&mut self.pending_main_menu_post_sync_model_reload, false);
        let pending_unmounts = std::mem::take(&mut self.pending_main_menu_unmounts);

        let obs = self.backend.observe();
        if obs.is_connected {
            if !pending_unmounts.is_empty() {
                for path in pending_unmounts {
                    self.add_session_unmounted(&path);
                }
                self.dirty_in_game = true;
            }
            return;
        }

        let head_now = head_mounted_vpks(&obs.mounted_vpks);
        let desired_keys: HashSet<String> = self
            .desired_enabled_addon_vpks
            .iter()
            .map(|p| vpk_match_key(p))
            .collect();
        let addons_dir = if obs.mod_dir.trim().is_empty() {
            String::new()
        } else {
            format!("{}\\addons", normalize_win_path(&obs.mod_dir))
        };

        let mut to_evict = Vec::new();
        for u in &pending_unmounts {
            if obs.mounted_vpks.iter().any(|m| vpk_paths_equivalent(m, u)) {
                to_evict.push(u.clone());
            }
        }
        if !addons_dir.is_empty() {
            for mounted in head_now {
                let norm_m = normalize_win_path(mounted);
                if strip_win_dir_prefix(&norm_m, &addons_dir).is_some()
                    && !desired_keys.contains(&vpk_match_key(&norm_m))
                    && !to_evict.iter().any(|e| vpk_paths_equivalent(e, &norm_m))
                {
                    to_evict.push(norm_m);
                }
            }
        }

        let expected_head: Vec<String> = self
            .desired_enabled_addon_vpks
            .iter()
            .filter(|p| self.backend.path_exists_on_disk(p) && self.backend.can_encode_vpk_path(p))
            .cloned()
            .collect();
        let head_order_drifted = !expected_head.is_empty()
            && (head_now.len() < expected_head.len()
                || expected_head
                    .iter()
                    .enumerate()
                    .any(|(idx, exp)| !vpk_paths_equivalent(&head_now[idx], exp)));

        if to_evict.is_empty() && !head_order_drifted {
            return;
        }

        let should_reload_models = reload_models && head_order_drifted;
        let mut scope = self.enter_mutation_scope(should_reload_models);
        if !to_evict.is_empty() {
            let _ = scope.unmount_paths_internal(&to_evict, &obs.mounted_vpks, false);
        }
        if head_order_drifted {
            let _ = scope.mount_ordered_at_head(&expected_head, &obs.mounted_vpks);
            scope.record_custom_directory_mounts(&obs.mod_dir, &expected_head);
        }
        if should_reload_models {
            scope.reload_models_materials_and_textures();
        }
    }

    pub fn handle_request(&mut self, request: HookRpcRequest) -> HookRpcResponse {
        self.sync_initial_baseline();
        match request {
            HookRpcRequest::GetStatus => {
                let obs = self.backend.observe();
                let snapshot = self.build_snapshot(&obs);
                HookRpcResponse::Status { snapshot }
            }
            HookRpcRequest::UnmountVpks {
                paths,
                record_session_unmount,
                expected_map,
            } => {
                let obs_before = self.backend.observe();
                let phase = GameSessionPhase::from_connection(
                    obs_before.is_connected,
                    obs_before.is_in_game,
                );
                if expected_map.is_some_and(|map| {
                    !map.matches(phase, &obs_before.level_name_short, &obs_before.game_mode)
                }) {
                    return HookRpcResponse::MapChanged;
                }
                let unmounted_vpks = {
                    let mut scope = self.enter_mutation_scope(false);
                    scope.unmount_paths_internal(
                        &paths,
                        &obs_before.mounted_vpks,
                        record_session_unmount,
                    )
                };
                let obs_after = self.backend.observe();
                let snapshot = self.build_snapshot(&obs_after);
                HookRpcResponse::Unmounted {
                    unmounted_vpks,
                    snapshot,
                }
            }
            HookRpcRequest::ApplyHotplug {
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                options,
            } => self.apply_hotplug(
                &unmount_vpks,
                &mount_vpks,
                &desired_enabled_addon_vpks,
                &hints,
                &options,
            ),
            HookRpcRequest::Shutdown => HookRpcResponse::ShuttingDown,
        }
    }

    fn update_desired_list(
        &mut self,
        norm_mounts: &[String],
        norm_desired: &[String],
        norm_unmounts: &[String],
    ) {
        let mut desired_keys = HashSet::new();
        self.desired_enabled_addon_vpks = norm_desired
            .iter()
            .chain(norm_mounts)
            .filter(|path| desired_keys.insert(vpk_match_key(path)))
            .cloned()
            .collect();
        self.session_unmounted_vpks
            .retain(|path| !desired_keys.contains(&vpk_match_key(path)));
        for path in norm_unmounts {
            if !desired_keys.contains(&vpk_match_key(path)) {
                self.add_session_unmounted(path);
            }
        }
    }

    fn apply_hotplug(
        &mut self,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
        options: &HotplugApplyOptions,
    ) -> HookRpcResponse {
        let obs_before = self.backend.observe();
        let phase =
            GameSessionPhase::from_connection(obs_before.is_connected, obs_before.is_in_game);
        if options.expected_map.as_ref().is_some_and(|map| {
            !map.matches(phase, &obs_before.level_name_short, &obs_before.game_mode)
        }) || (!unmount_vpks.is_empty()
            && obs_before.is_connected
            && (!obs_before.is_in_game || obs_before.level_name_short.trim().is_empty()))
        {
            return HookRpcResponse::MapChanged;
        }
        for entry in &options.vpk_scopes {
            self.vpk_scopes
                .insert(vpk_match_key(&entry.path), entry.scope.clone());
        }
        let norm_unmounts = dedup_normalized_paths(unmount_vpks);
        let norm_mounts = dedup_normalized_paths(mount_vpks);
        let norm_desired = dedup_normalized_paths(desired_enabled_addon_vpks);
        let needs_model_or_mat_reload =
            hints.has_models || hints.has_materials || hints.force_full_reload;

        let mut report = HotplugSyncReport {
            applied: true,
            ..Default::default()
        };

        if !obs_before.is_connected {
            // Main Menu (m_nSignonState < 2):
            // 1. Unmount requested VPKs first inside BeginMapAccess..EndMapAccess (do NOT hold
            //    MaterialSystem::Lock across ExecuteClientCmd("update_addon_paths")!).
            {
                let mut scope = self.enter_mutation_scope(false);
                report.unmounted_vpks =
                    scope.unmount_paths_internal(&norm_unmounts, &obs_before.mounted_vpks, false);
                scope.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
            }

            // 2. Queue native update_addon_paths; mission_reload to rebuild addonlist.txt & g_AddonInfo.
            self.backend.execute_client_cmd(MAIN_MENU_SYNC_CMD);
            report
                .executed_commands
                .push(MAIN_MENU_SYNC_CMD.to_string());

            if hints.has_scripts_or_hud || hints.force_full_reload {
                self.backend.execute_client_cmd(MAIN_MENU_EXTRA_RELOAD_CMD);
                report
                    .executed_commands
                    .push(MAIN_MENU_EXTRA_RELOAD_CMD.to_string());
            }
            if hints.has_soundscripts
                || hints.force_full_reload
                || self.reloaded_soundscripts_in_map
            {
                self.pending_in_game_soundemitter_reload = true;
                self.reloaded_soundscripts_in_map = false;
            }

            // 3. Ensure lingering unmounts stay unmounted, enforce exact reverse-order HEAD priority
            //    for desired/mounted VPKs, and run model/material reload if hinted.
            let desired_keys: HashSet<String> = self
                .desired_enabled_addon_vpks
                .iter()
                .map(|p| vpk_match_key(p))
                .collect();
            let obs_mid = self.backend.observe();
            let addons_dir_mid = if obs_mid.mod_dir.trim().is_empty() {
                String::new()
            } else {
                format!("{}\\addons", normalize_win_path(&obs_mid.mod_dir))
            };
            let mut lingering_unmounts: Vec<String> = norm_unmounts
                .iter()
                .filter(|p| !desired_keys.contains(&vpk_match_key(p)))
                .cloned()
                .collect();
            if !addons_dir_mid.is_empty() {
                for mounted in head_mounted_vpks(&obs_mid.mounted_vpks) {
                    let norm_m = normalize_win_path(mounted);
                    if strip_win_dir_prefix(&norm_m, &addons_dir_mid).is_some()
                        && !desired_keys.contains(&vpk_match_key(&norm_m))
                        && !lingering_unmounts
                            .iter()
                            .any(|e| vpk_paths_equivalent(e, &norm_m))
                    {
                        lingering_unmounts.push(norm_m);
                    }
                }
            }
            let head_order = self.build_target_head_order(&norm_mounts);

            let mut skipped_non_acp = false;
            if !lingering_unmounts.is_empty() || !head_order.is_empty() || needs_model_or_mat_reload
            {
                let mut scope = self.enter_mutation_scope(needs_model_or_mat_reload);
                if !lingering_unmounts.is_empty() {
                    let _ = scope.unmount_paths_internal(
                        &lingering_unmounts,
                        &obs_mid.mounted_vpks,
                        false,
                    );
                }
                skipped_non_acp = scope.mount_ordered_at_head(&head_order, &obs_mid.mounted_vpks);
                scope.record_custom_directory_mounts(&obs_mid.mod_dir, &head_order);
                if needs_model_or_mat_reload {
                    scope.reload_models_materials_and_textures();
                    report
                        .executed_commands
                        .push(MODEL_AND_MAT_RELOAD_PSEUDO_CMD.to_string());
                }
            }
            if skipped_non_acp {
                report
                    .warnings
                    .push(WARNING_NON_ACP_PATH_SKIPPED.to_string());
            }

            // Arm a one-shot post-sync reconciliation tick as a safeguard for deferred engine Cbuf
            // items or Dummy VPKs even when no real addons remain enabled.
            self.pending_main_menu_post_sync = true;
            self.pending_main_menu_post_sync_model_reload = false;
            self.pending_main_menu_unmounts = lingering_unmounts;

            self.dirty_in_game = false;
            self.dirty_hud_in_game = false;
            self.session_reordered = false;
            self.pending_transition_reload = false;
            self.was_connected = false;
            self.was_in_game = false;
            self.last_restricted_in_game = false;
            self.last_strict_purity = false;
            self.last_level_name_short.clear();
            self.session_unmounted_vpks.clear();
            report.deferred_to_main_menu = false;
        } else {
            // In Local Map / Server (m_nSignonState >= 2): update_addon_paths is a silent no-op!
            // Respect server `SVC_ServerInfo::m_bIsVanilla` (`RestrictAddons`) and `sv_pure` (`1`/`2`):
            // while `restricted == true`, record session mounts for future Main Menu / Coop convergence
            // and allow unmounting, but NEVER newly mount unmounted VPKs into `m_VPKFiles`!
            let restricted = obs_before.restricts_addons();
            let head_before = head_mounted_vpks(&obs_before.mounted_vpks);
            if !options.temporary_restore {
                let known_head_overrides: Vec<_> = head_before
                    .iter()
                    .filter(|path| {
                        self.vpk_scopes.get(&vpk_match_key(path)) == Some(&HotplugVpkScope::Global)
                            && norm_desired
                                .iter()
                                .any(|desired| vpk_paths_equivalent(desired, path))
                    })
                    .cloned()
                    .collect();
                self.record_custom_directory_mounts(&obs_before.mod_dir, &known_head_overrides);
                for mount in &norm_mounts {
                    if !head_before
                        .iter()
                        .any(|path| vpk_paths_equivalent(path, mount))
                    {
                        self.record_hotplug_override(mount);
                    }
                }
            }

            let effective_mounts: Vec<String> = if restricted {
                norm_mounts
                    .iter()
                    .filter(|m| {
                        head_before
                            .iter()
                            .any(|existing| vpk_paths_equivalent(existing, m))
                    })
                    .cloned()
                    .collect()
            } else {
                norm_mounts.clone()
            };
            let suppressed_mounts = restricted && effective_mounts.len() < norm_mounts.len();

            let has_vpk_mutations = !norm_unmounts.is_empty() || !effective_mounts.is_empty();
            let should_reload_subsystems =
                !restricted || has_vpk_mutations || options.pre_unmount_applied;
            let lock_for_models = needs_model_or_mat_reload && should_reload_subsystems;

            let mut skipped_non_acp = false;
            let mut reloaded_models_in_scope = false;
            let prev_desired = self.desired_enabled_addon_vpks.clone();
            if has_vpk_mutations || lock_for_models {
                let mut scope = self.enter_mutation_scope(lock_for_models);
                report.unmounted_vpks =
                    scope.unmount_paths_internal(&norm_unmounts, &obs_before.mounted_vpks, false);
                scope.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
                if desired_order_changed_after_unmounts(
                    &prev_desired,
                    &scope.desired_enabled_addon_vpks,
                    &norm_unmounts,
                ) {
                    scope.session_reordered = true;
                }

                if !effective_mounts.is_empty() || (!restricted && hints.force_full_reload) {
                    let head_order = scope.build_in_game_head_order(
                        &effective_mounts,
                        &obs_before.mounted_vpks,
                        &norm_unmounts,
                    );
                    skipped_non_acp =
                        scope.mount_ordered_at_head(&head_order, &obs_before.mounted_vpks);
                    if !head_order.is_empty() {
                        scope.session_reordered = true;
                    }
                }

                let did_effective_change = !restricted
                    || options.pre_unmount_applied
                    || !report.unmounted_vpks.is_empty()
                    || !effective_mounts.is_empty();
                if lock_for_models && did_effective_change {
                    scope.reload_models_materials_and_textures();
                    report
                        .executed_commands
                        .push(MODEL_AND_MAT_RELOAD_PSEUDO_CMD.to_string());
                    reloaded_models_in_scope = true;
                }
            } else {
                self.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
                if desired_order_changed_after_unmounts(
                    &prev_desired,
                    &self.desired_enabled_addon_vpks,
                    &norm_unmounts,
                ) {
                    self.session_reordered = true;
                }
            }

            self.dirty_in_game = true;
            if hints.has_scripts_or_hud || hints.force_full_reload {
                self.dirty_hud_in_game = true;
            }
            self.pending_transition_reload = false;
            self.was_connected = true;
            self.was_in_game = obs_before.is_in_game;
            self.last_restricted_in_game = restricted && obs_before.is_in_game;
            self.last_strict_purity = obs_before.is_in_game && obs_before.sv_pure_level >= 2;
            if !obs_before.level_name_short.trim().is_empty() {
                self.last_level_name_short = obs_before.level_name_short.trim().to_string();
            }
            report.deferred_to_main_menu = true;

            let did_effective_change = !restricted
                || options.pre_unmount_applied
                || !report.unmounted_vpks.is_empty()
                || !effective_mounts.is_empty();
            if did_effective_change {
                // Post-unlock console commands (`cl_engine_reload_rosetta` + hinted subsystems; NEVER `hud_reloadscheme` in-game!).
                if hints.has_scripts_or_hud || (!restricted && hints.force_full_reload) {
                    self.backend
                        .execute_client_cmd(IN_GAME_SCRIPTS_HUD_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SCRIPTS_HUD_RELOAD_CMD.to_string());
                } else if reloaded_models_in_scope {
                    self.backend
                        .execute_client_cmd(IN_GAME_POST_RELOAD_BASE_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_POST_RELOAD_BASE_CMD.to_string());
                }

                if hints.has_missions_or_modes || (!restricted && hints.force_full_reload) {
                    self.backend.execute_client_cmd(IN_GAME_MISSION_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_MISSION_RELOAD_CMD.to_string());
                }
                if hints.has_soundscripts || (!restricted && hints.force_full_reload) {
                    self.backend
                        .execute_client_cmd(IN_GAME_SOUNDSCRIPT_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SOUNDSCRIPT_RELOAD_CMD.to_string());
                    self.reloaded_soundscripts_in_map = true;
                    self.pending_in_game_soundemitter_reload = false;
                } else if hints.has_sounds {
                    self.backend.execute_client_cmd(IN_GAME_SOUNDS_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SOUNDS_RELOAD_CMD.to_string());
                }
            }

            if skipped_non_acp {
                report
                    .warnings
                    .push(WARNING_NON_ACP_PATH_SKIPPED.to_string());
            }
            if restricted
                && (suppressed_mounts
                    || hints.force_full_reload
                    || !report.unmounted_vpks.is_empty())
            {
                let warn = format_server_restriction_warning(
                    obs_before.server_vanilla_mode,
                    obs_before.sv_pure_level,
                    &obs_before.game_mode,
                );
                if !warn.is_empty() {
                    report.warnings.push(warn);
                }
            } else if hints.has_maps {
                report.warnings.push(WARNING_MAPS_DEFERRED.to_string());
            }
        }

        let obs_after = self.backend.observe();
        if obs_after.restricts_addons() && !self.unmounts_for_reconcile(&obs_after, true).is_empty()
        {
            // Give the next reconcile tick a chance to evict residual overrides.
            self.last_restricted_in_game = false;
        }
        let active_after = if obs_after.is_connected {
            head_mounted_vpks(&obs_after.mounted_vpks)
        } else {
            obs_after.mounted_vpks.as_slice()
        };
        for path in &norm_mounts {
            if active_after.iter().any(|m| vpk_paths_equivalent(m, path)) {
                report.mounted_vpks.push(path.clone());
            }
        }

        let snapshot = self.build_snapshot(&obs_after);
        report.phase = snapshot.session_phase();

        HookRpcResponse::HotplugApplied { report, snapshot }
    }
}

fn desired_order_changed_after_unmounts(
    prev_desired: &[String],
    next_desired: &[String],
    unmounts: &[String],
) -> bool {
    if next_desired.is_empty() {
        return false;
    }
    let surviving_prev: Vec<&String> = prev_desired
        .iter()
        .filter(|path| !unmounts.iter().any(|u| vpk_paths_equivalent(path, u)))
        .collect();
    surviving_prev.len() != next_desired.len()
        || surviving_prev
            .iter()
            .zip(next_desired.iter())
            .any(|(a, b)| !vpk_paths_equivalent(a, b))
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
            let json = serde_json::to_string(&resp).unwrap_or_else(|err| {
                format!(
                    r#"{{"status":"error","code":"serialize_error","message":{}}}"#,
                    serde_json::to_string(&err.to_string()).unwrap_or_else(|_| "\"error\"".into())
                )
            });
            (json, is_shutdown)
        }
        Err(err) => {
            let resp = HookRpcResponse::Error {
                code: "invalid_request".to_string(),
                message: format!("invalid HookRpcRequest JSON: {err}"),
            };
            let json = serde_json::to_string(&resp).unwrap_or_else(|_| {
                r#"{"status":"error","code":"invalid_request","message":"invalid JSON"}"#.into()
            });
            (json, false)
        }
    }
}
