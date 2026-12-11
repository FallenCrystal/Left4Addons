use super::L4aEngine;
use crate::error::CoreError;
use crate::game::{
    collect_managed_vpk_dir_prefixes, normalize_lock_vpk_path, DiscoveredGameProcess,
    StartupLockedSet,
};
use crate::ops::addon_path;
use crate::steam::resolve_l4d2_game_paths;
use l4a_protocol::{
    head_mounted_vpks, normalize_win_vpk_path, strip_win_dir_prefix, win_vpk_match_key,
    win_vpk_paths_eq, AddonId, AddonSummary, AppConfig, CoreEvent, FileRole, GameInstanceState,
    GameInstanceStatus, HookRuntimeSnapshot, HotplugApplyOptions, HotplugMapState,
    HotplugReloadHints, HotplugSyncReport, InstallState, IssueId, LaunchGameRequest,
    ReconcileAction,
};
use l4a_vpk::{
    inspect_dummy_vpk, inspect_hotplug_vpk_scopes, inspect_vpk_mount_scope,
    inspect_vpk_reload_hints, is_official_valve_map, normalize_addonlist_key,
    plan_in_game_vpk_mounts_with_policy, vpk_backs_active_custom_map, AddonListFile,
    DummyInspection, ServerAddonPolicy,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const WARNING_SELECTIVE_CAMPAIGN_DEFERRED: &str = "game.warnings.selectiveCampaignDeferred";
const ADDONLIST_SYNC_FAILED: &str = "game.errors.addonlistSyncFailed";
const STARTUP_VPK_LOCKED: &str = "game.errors.unhookedStartupVpkLocked";
const HOTPLUG_MAP_CHANGED: &str = "game.errors.mapChangedDuringHotplug";
const HOOK_TIMEOUT: &str = "game.errors.hookTimeout";
const HOTPLUG_SYNC_QUEUED: &str = "game.warnings.hotplugSyncQueued";
const ACTIVE_CUSTOM_MAP_UNLOAD: &str = "i18n:game.errors.activeMapUnload:";

fn has_active_map(snapshot: &HookRuntimeSnapshot) -> bool {
    snapshot.is_in_game && !snapshot.level_name_short.trim().is_empty()
}

fn hotplug_apply_options(
    cfg: &AppConfig,
    snapshot: &HookRuntimeSnapshot,
    unmounts: &[String],
    candidates: &[String],
    desired: &[String],
    on_disk: &[String],
) -> HotplugApplyOptions {
    // Include desired/native menu entries and active HEAD mounts so `HookStateMachine::vpk_scopes`
    // has full scope coverage across transitions and NTFS junction aliases.
    let mut raw_targets = candidates.to_vec();
    for path in desired {
        push_unique_path(&mut raw_targets, path.clone());
    }
    for path in head_mounted_vpks(&snapshot.mounted_vpks) {
        push_unique_path(&mut raw_targets, path.clone());
    }
    for path in unmounts {
        push_unique_path(&mut raw_targets, path.clone());
    }
    let targets = expand_engine_path_aliases(&raw_targets, cfg, &snapshot.mod_dir);

    let mut raw_scope_pool = on_disk.to_vec();
    for path in head_mounted_vpks(&snapshot.mounted_vpks) {
        push_unique_path(&mut raw_scope_pool, path.clone());
    }
    let scope_pool = expand_engine_path_aliases(&raw_scope_pool, cfg, &snapshot.mod_dir);

    let base_scopes = inspect_hotplug_vpk_scopes(&targets, &scope_pool);
    let mut vpk_scopes = Vec::with_capacity(base_scopes.len() * 2);
    let mut seen_keys = HashSet::new();
    for entry in base_scopes {
        let aliases =
            expand_engine_path_aliases(std::slice::from_ref(&entry.path), cfg, &snapshot.mod_dir);
        for alias in aliases {
            let k = win_vpk_match_key(&alias);
            if !k.is_empty() && seen_keys.insert(k) {
                vpk_scopes.push(l4a_protocol::HotplugVpkScopeEntry {
                    path: alias,
                    scope: entry.scope.clone(),
                });
            }
        }
    }

    HotplugApplyOptions {
        expected_map: Some(HotplugMapState::from(snapshot)),
        vpk_scopes,
        ..Default::default()
    }
}

fn policy_from_snapshot(snap: &HookRuntimeSnapshot) -> ServerAddonPolicy {
    if !snap.is_connected {
        return ServerAddonPolicy::default();
    }
    ServerAddonPolicy {
        server_vanilla_mode: snap.server_vanilla_mode,
        sv_pure_level: snap.sv_pure_level,
    }
}

fn format_server_restriction_warning(snap: &HookRuntimeSnapshot) -> String {
    let mode = snap.game_mode.trim();
    match (snap.server_vanilla_mode, snap.sv_pure_level > 0) {
        (true, true) => {
            format!(
                r#"i18n:game.warnings.serverRestrictedBoth:{{"level":{}}}"#,
                snap.sv_pure_level
            )
        }
        (true, false) if !mode.is_empty() => {
            let encoded_mode = serde_json::to_string(mode).unwrap_or_else(|_| "\"\"".to_string());
            format!(r#"i18n:game.warnings.serverRestrictedModeNamed:{{"mode":{encoded_mode}}}"#)
        }
        (true, false) => "game.warnings.serverRestrictedMode".to_string(),
        (false, true) => {
            format!(
                r#"i18n:game.warnings.serverRestrictedPure:{{"level":{}}}"#,
                snap.sv_pure_level
            )
        }
        (false, false) => String::new(),
    }
}

#[derive(Default)]
pub(super) struct VpkMutationTarget {
    pub addon_ids: Vec<AddonId>,
    pub issue_targets: HashMap<IssueId, Vec<PathBuf>>,
    pub extra_paths: Vec<PathBuf>,
    pub include_workshop_dummies: bool,
    pub report_addon_conflicts: bool,
}

#[derive(Default)]
struct VpkUnmountTargets {
    paths: Vec<String>,
    addon_paths: Vec<(AddonId, Vec<String>)>,
}

#[derive(Clone)]
struct UnmountedHeadVpk {
    path: String,
    content_hash: String,
    map: String,
    mode: String,
}

struct PreparedHotplugTx {
    original_session: Option<(u32, HookRuntimeSnapshot)>,
    unhooked_running: bool,
    pre_enabled_vpks: Vec<String>,
    pre_desired_vpks: Option<Vec<String>>,
    pre_unmounted_candidates: Vec<String>,
    pre_unmounted_head: Vec<UnmountedHeadVpk>,
    pre_hints: HotplugReloadHints,
    addons: HashMap<AddonId, AddonSummary>,
    batch_unmounts: HashMap<AddonId, Result<VpkUnmountTargets, CoreError>>,
    batch_issue_unmounts: HashMap<IssueId, Result<VpkUnmountTargets, CoreError>>,
    hook_unavailable: bool,
}

#[derive(PartialEq, Eq)]
struct HotplugDirectories {
    loading: PathBuf,
    workshop: PathBuf,
    addonlist: Option<PathBuf>,
}

impl From<&AppConfig> for HotplugDirectories {
    fn from(cfg: &AppConfig) -> Self {
        let resolve =
            |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        Self {
            loading: resolve(&cfg.loading_dir),
            workshop: resolve(&cfg.workshop_dir),
            addonlist: resolve_addonlist_context(cfg, false).map(|(path, _)| path),
        }
    }
}

pub(super) struct DeferredHotplug {
    directories: HotplugDirectories,
    // Some also requests persistence when the batch only disabled or removed files.
    activated: Option<Vec<String>>,
    live: Option<DeferredLiveHotplug>,
    next_retry_at: Option<Instant>,
    backoff_secs: u64,
    paused_invalid_addonlist: Option<(PathBuf, u64, Option<SystemTime>)>,
}

const MAX_DEFERRED_HOTPLUG_BACKOFF_SECS: u64 = 30;

fn file_len_and_mtime(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn is_transient_hotplug_error(err: &CoreError) -> bool {
    match err {
        CoreError::Io(io_err) => matches!(
            io_err.kind(),
            io::ErrorKind::TimedOut
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
        ),
        CoreError::Conflict(key) => {
            key == HOOK_TIMEOUT
                || key == "game.errors.hookNotReady"
                || key == HOTPLUG_MAP_CHANGED
                || key.starts_with(ACTIVE_CUSTOM_MAP_UNLOAD)
        }
        _ => false,
    }
}

struct DeferredLiveHotplug {
    pid: u32,
    sync_hints: Option<HotplugReloadHints>,
    restores: VecDeque<VpkRestore>,
}

impl DeferredLiveHotplug {
    fn sync(pid: u32, hints: HotplugReloadHints) -> Self {
        Self {
            pid,
            sync_hints: Some(hints),
            restores: VecDeque::new(),
        }
    }
}

struct VpkRestore {
    paths: Vec<String>,
    previous_head: Vec<UnmountedHeadVpk>,
    previous_desired: Vec<String>,
    previous_enabled: Vec<String>,
}

fn mounts_for_scope<'a>(
    previous_head: &[UnmountedHeadVpk],
    cfg: &AppConfig,
    snapshot: &'a HookRuntimeSnapshot,
) -> Cow<'a, [String]> {
    if !has_active_map(snapshot) || snapshot.addons_restricted_by_server() {
        return Cow::Borrowed(&snapshot.mounted_vpks);
    }

    let previously_active: Vec<_> = previous_head
        .iter()
        .filter(|saved| {
            snapshot.level_name_short.eq_ignore_ascii_case(&saved.map)
                && snapshot.game_mode.eq_ignore_ascii_case(&saved.mode)
                && real_vpk_content_hash(&saved.path).as_deref()
                    == Some(saved.content_hash.as_str())
        })
        .map(|saved| saved.path.clone())
        .collect();
    if previously_active.is_empty() {
        return Cow::Borrowed(&snapshot.mounted_vpks);
    }

    // An unchanged archive can retain the map or mode scope it had before the temporary unmount.
    let mut mounted = expand_engine_path_aliases(&previously_active, cfg, &snapshot.mod_dir);
    mounted.extend_from_slice(&snapshot.mounted_vpks);
    Cow::Owned(mounted)
}

fn real_vpk_content_hash(path: &str) -> Option<String> {
    match inspect_dummy_vpk(Path::new(path)) {
        DummyInspection::RealVpk { content_hash, .. } => Some(content_hash),
        _ => None,
    }
}

fn paths_eq(a: &str, b: &str) -> bool {
    win_vpk_paths_eq(a, b)
}

/// Resolves NTFS junction / symlink equivalence between a configured directory (`cfg.loading_dir` /
/// `cfg.workshop_dir`) and L4D2's `<mod_dir>\addons` so VPK paths match across junctions.
fn expand_engine_path_aliases(paths: &[String], cfg: &AppConfig, mod_dir: &str) -> Vec<String> {
    if paths.is_empty() {
        return Vec::new();
    }
    let norm_mod = normalize_win_vpk_path(mod_dir);
    if norm_mod.is_empty() {
        return paths.to_vec();
    }
    let engine_addons = format!(r"{norm_mod}\addons");
    let engine_workshop = format!(r"{engine_addons}\workshop");
    let norm_loading = normalize_win_vpk_path(&cfg.loading_dir);
    let norm_workshop = normalize_win_vpk_path(&cfg.workshop_dir);

    let same_canon = |a: &str, b: &str| -> bool {
        if a.is_empty() || b.is_empty() {
            return false;
        }
        if a.to_lowercase() == b.to_lowercase() {
            return false;
        }
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => false,
        }
    };
    let loading_junctioned = same_canon(&norm_loading, &engine_addons);
    let workshop_junctioned = same_canon(&norm_workshop, &engine_workshop);
    if !loading_junctioned && !workshop_junctioned {
        return paths.to_vec();
    }

    let mut out = Vec::with_capacity(paths.len() * 2);
    for p in paths {
        push_unique_path(&mut out, p.clone());
        let norm_p = normalize_win_vpk_path(p);
        if workshop_junctioned {
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &norm_workshop) {
                push_unique_path(&mut out, format!(r"{engine_workshop}\{rel}"));
                continue;
            }
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &engine_workshop) {
                push_unique_path(&mut out, format!(r"{norm_workshop}\{rel}"));
                continue;
            }
        }
        if loading_junctioned {
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &norm_loading) {
                push_unique_path(&mut out, format!(r"{engine_addons}\{rel}"));
            } else if let Some(rel) = strip_win_dir_prefix(&norm_p, &engine_addons) {
                push_unique_path(&mut out, format!(r"{norm_loading}\{rel}"));
            }
        }
    }
    out
}

fn path_in_list_with_junctions(
    list: &[String],
    target: &str,
    cfg: &AppConfig,
    mod_dir: &str,
) -> bool {
    if path_in_list(list, target) {
        return true;
    }
    let aliases =
        expand_engine_path_aliases(std::slice::from_ref(&target.to_string()), cfg, mod_dir);
    aliases.iter().any(|alias| path_in_list(list, alias))
}

fn check_active_custom_map_unload_conflict(
    current_map: &str,
    candidate_unmounts: &[String],
    all_enabled_vpks: &[String],
    addons_by_id: &HashMap<AddonId, AddonSummary>,
    touched_addons: &[(&AddonSummary, Vec<String>)],
) -> Result<(), CoreError> {
    let current_map = current_map.trim();
    if current_map.is_empty() || is_official_valve_map(current_map) {
        return Ok(());
    }

    let make_err = |title: &str| -> CoreError {
        let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"\"".to_string());
        let map_json = serde_json::to_string(current_map).unwrap_or_else(|_| "\"\"".to_string());
        CoreError::Conflict(format!(
            r#"{ACTIVE_CUSTOM_MAP_UNLOAD}{{"title":{title_json},"map":{map_json}}}"#
        ))
    };

    for (addon, addon_paths) in touched_addons {
        if !addon.enabled {
            continue;
        }
        let map_listed = addon
            .maps
            .iter()
            .any(|m| m.code.eq_ignore_ascii_case(current_map));
        let pure_mode_only = addon_paths.iter().any(|p| {
            inspect_vpk_mount_scope(Path::new(p))
                .is_ok_and(|sc| sc.has_modes && !sc.has_bsp_maps && !sc.has_missions)
        });
        if map_listed && !pure_mode_only {
            return Err(make_err(&addon.title));
        }
    }

    for vpk_str in candidate_unmounts {
        let vpk_path = Path::new(vpk_str);
        if vpk_backs_active_custom_map(vpk_path, all_enabled_vpks, current_map) {
            let owner_title = addons_by_id
                .values()
                .find(|a| {
                    a.current_path
                        .as_deref()
                        .is_some_and(|cp| paths_eq(cp, vpk_str))
                })
                .map(|a| a.title.as_str())
                .or_else(|| vpk_path.file_name().and_then(|n| n.to_str()))
                .unwrap_or(vpk_str.as_str());
            return Err(make_err(owner_title));
        }
    }

    Ok(())
}

fn path_in_list(list: &[String], target: &str) -> bool {
    list.iter().any(|item| paths_eq(item, target))
}

fn push_unique_path(list: &mut Vec<String>, path: String) {
    if !path.trim().is_empty() && !path_in_list(list, &path) {
        list.push(path);
    }
}

fn is_enabled_vpk_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".vpk"))
        && path.is_file()
}

fn is_sharing_violation_str(msg: &str) -> bool {
    msg.contains("os error 32")
        || msg.contains("32)")
        || msg.contains("另一个程序正在使用此文件")
        || msg.to_ascii_lowercase().contains("used by another process")
}

fn is_sharing_violation(err: &CoreError) -> bool {
    match err {
        CoreError::Io(io_err) => io_err.raw_os_error() == Some(32),
        _ => is_sharing_violation_str(&err.to_string()),
    }
}

pub(super) fn enrich_secured_batch_report(
    game_manager: &crate::game::GameInstanceManager,
    report: &mut l4a_protocol::AddonBatchReport,
) {
    if matches!(
        game_manager.bridge().probe_running_only(),
        DiscoveredGameProcess::NotRunning
    ) {
        return;
    }
    for item in &mut report.items {
        if let l4a_protocol::AddonOperationOutcome::Failed { error } = &mut item.outcome {
            if is_sharing_violation_str(&error.message) {
                error.message = "game.errors.securedFileLocked".to_string();
            }
        }
    }
}

fn collect_startup_locked_set_from_db(
    db: &crate::db::LocalDb,
    cfg: &AppConfig,
) -> StartupLockedSet {
    let mut addon_ids = HashSet::new();
    let mut vpk_paths = HashSet::new();

    if let Ok(addons) = db.list_addons() {
        for addon in addons {
            if addon.install_state == InstallState::Installed && addon.enabled {
                addon_ids.insert(addon.id.clone());
                if let Ok(p) = addon_path(cfg, &addon) {
                    vpk_paths.insert(normalize_lock_vpk_path(&p.to_string_lossy()));
                }
                if let Some(ref cp) = addon.current_path {
                    vpk_paths.insert(normalize_lock_vpk_path(cp));
                }
            }
        }
    }

    fn has_matching_enabled_dir_vpk(
        rows: &[crate::db::repo::PhysicalFileRow],
        chunk_path: &str,
    ) -> bool {
        let Some(parent) = Path::new(chunk_path).parent() else {
            return false;
        };
        let Some(name) = Path::new(chunk_path).file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        let Some(without_ext) = lower.strip_suffix(".vpk") else {
            return false;
        };
        let Some((stem_lower, digits)) = without_ext.rsplit_once('_') else {
            return false;
        };
        if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let expected_dir = format!("{stem_lower}_dir.vpk");
        rows.iter().any(|other| {
            other.record.enabled
                && other.record.role == FileRole::RealAddon
                && Path::new(&other.record.path).parent() == Some(parent)
                && other.record.file_name.to_ascii_lowercase() == expected_dir
        })
    }

    if let Ok(rows) = db.list_physical_files() {
        for row in &rows {
            if row.record.enabled
                && (row.record.role != FileRole::Corrupted
                    || has_matching_enabled_dir_vpk(&rows, &row.record.path))
            {
                vpk_paths.insert(normalize_lock_vpk_path(&row.record.path));
            }
        }
    }

    StartupLockedSet {
        addon_ids,
        vpk_paths,
    }
}

impl L4aEngine {
    pub(crate) fn capture_startup_locked_set(&self, cfg: &AppConfig) -> StartupLockedSet {
        collect_startup_locked_set_from_db(&self.db, cfg)
    }

    pub fn get_game_instance_status(&self) -> GameInstanceStatus {
        let cfg = self.config();
        self.game_manager
            .refresh_status_with_capture(&cfg, || self.capture_startup_locked_set(&cfg))
    }

    fn defer_hotplug(
        &self,
        cfg: &AppConfig,
        live: Option<DeferredLiveHotplug>,
        activated: Option<Vec<String>>,
    ) {
        let directories = HotplugDirectories::from(cfg);
        let mut deferred = self.deferred_hotplug.lock().unwrap();
        if let Some(pending) = deferred
            .as_mut()
            .filter(|pending| pending.directories == directories)
        {
            pending.next_retry_at = None;
            pending.backoff_secs = 0;
            pending.paused_invalid_addonlist = None;
            if let Some(paths) = activated {
                let queued = pending.activated.get_or_insert_with(Vec::new);
                for path in paths {
                    push_unique_path(queued, path);
                }
            }
            if let Some(mut new) = live {
                if let Some(previous) = pending
                    .live
                    .as_mut()
                    .filter(|previous| previous.pid == new.pid)
                {
                    if let Some(hints) = new.sync_hints {
                        previous
                            .sync_hints
                            .get_or_insert_with(HotplugReloadHints::default)
                            .merge(&hints);
                    }
                    previous.restores.append(&mut new.restores);
                } else {
                    pending.live = Some(new);
                }
            }
        } else {
            *deferred = Some(DeferredHotplug {
                directories,
                activated,
                live,
                next_retry_at: None,
                backoff_secs: 0,
                paused_invalid_addonlist: None,
            });
        }
    }

    pub(crate) fn clear_deferred_hotplug(&self) {
        *self.deferred_hotplug.lock().unwrap() = None;
    }

    pub(super) fn retry_deferred_hotplug(&self, status: &GameInstanceStatus) {
        {
            let guard = self.deferred_hotplug.lock().unwrap();
            let Some(pending) = guard.as_ref() else {
                return;
            };
            if let Some(until) = pending.next_retry_at {
                if Instant::now() < until {
                    return;
                }
            }
            if let Some((ref path, len, mtime)) = pending.paused_invalid_addonlist {
                if file_len_and_mtime(path) == Some((len, mtime)) {
                    return;
                }
            }
        }
        let Ok(_workspace) = self.lock_workspace() else {
            return;
        };
        let cfg = self.config();
        let Some(mut pending) = self.deferred_hotplug.lock().unwrap().take() else {
            return;
        };
        if !cfg.enable_hotplug || HotplugDirectories::from(&cfg) != pending.directories {
            return;
        }
        pending.paused_invalid_addonlist = None;

        let mut progress_made = false;
        let mut backoff_needed = false;

        if let Some(activated) = &pending.activated {
            let result = self
                .collect_all_enabled_disk_vpks_ordered(&cfg, &[])
                .and_then(|paths| {
                    let paths: Vec<_> = paths
                        .into_iter()
                        .filter(|path| is_enabled_vpk_path(Path::new(path)))
                        .collect();
                    let mut desired = Vec::new();
                    reconcile_addonlist(&cfg, &paths, activated, &mut desired, false)
                        .and_then(write_addonlist)
                        .map_err(CoreError::Io)
                });
            match result {
                Ok(()) => {
                    pending.activated = None;
                    progress_made = true;
                }
                Err(CoreError::Io(ref io_err)) if io_err.kind() == io::ErrorKind::InvalidData => {
                    tracing::warn!(error = %io_err, "Pausing deferred addonlist sync due to unreadable addonlist.txt");
                    if let Some((addonlist_path, _)) = resolve_addonlist_context(&cfg, true) {
                        if let Some((len, mtime)) = file_len_and_mtime(&addonlist_path) {
                            pending.paused_invalid_addonlist = Some((addonlist_path, len, mtime));
                        }
                    }
                    self.events.emit(CoreEvent::AddonHotplugApplied {
                        report: HotplugSyncReport {
                            warnings: vec![ADDONLIST_SYNC_FAILED.into()],
                            ..Default::default()
                        },
                    });
                }
                Err(_) => {
                    backoff_needed = true;
                }
            }
        }

        pending.live = pending.live.filter(|live| status.pid == Some(live.pid));
        if pending.activated.is_none()
            && pending.paused_invalid_addonlist.is_none()
            && status.state == GameInstanceState::HookReady
        {
            if let Some(live) = pending.live.as_mut() {
                let pid = live.pid;
                if let Some(snapshot) = self
                    .game_manager
                    .bridge()
                    .query_attached(pid)
                    .filter(|snap| !snap.is_connected || has_active_map(snap))
                {
                    let result = if let Some(restore) = live.restores.front() {
                        self.restore_vpks(&cfg, pid, &snapshot, restore)
                    } else if let Some(hints) = live.sync_hints.as_ref() {
                        self.clone_game_sync_ctx()
                            .sync_attached(pid, &snapshot, false, hints)
                            .map(|_| ())
                    } else {
                        Ok(())
                    };
                    match result {
                        Ok(()) => {
                            if live.restores.pop_front().is_none() {
                                live.sync_hints = None;
                            }
                            progress_made = true;
                        }
                        Err(CoreError::Conflict(ref key)) if key == ADDONLIST_SYNC_FAILED => {
                            let is_invalid_addonlist = resolve_addonlist_context(&cfg, true)
                                .is_some_and(|(addonlist_path, addons_dir)| {
                                    let empty_indexed = HashSet::new();
                                    AddonListFile::read_source_with_probe(&addonlist_path, |key| {
                                        addonlist_key_exists_on_disk(
                                            key,
                                            &addons_dir,
                                            &cfg,
                                            &empty_indexed,
                                        )
                                    })
                                    .is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
                                });
                            if is_invalid_addonlist {
                                if let Some((addonlist_path, _)) =
                                    resolve_addonlist_context(&cfg, true)
                                {
                                    if let Some((len, mtime)) = file_len_and_mtime(&addonlist_path)
                                    {
                                        pending.paused_invalid_addonlist =
                                            Some((addonlist_path, len, mtime));
                                    }
                                }
                                self.events.emit(CoreEvent::AddonHotplugApplied {
                                    report: HotplugSyncReport {
                                        phase: snapshot.session_phase(),
                                        warnings: vec![ADDONLIST_SYNC_FAILED.into()],
                                        ..Default::default()
                                    },
                                });
                            } else {
                                backoff_needed = true;
                            }
                        }
                        Err(CoreError::Conflict(ref key))
                            if key == HOTPLUG_MAP_CHANGED
                                || key.starts_with(ACTIVE_CUSTOM_MAP_UNLOAD) =>
                        {
                            // Wait cleanly for map transition without escalating retry backoff.
                        }
                        Err(ref err) if is_transient_hotplug_error(err) => {
                            tracing::warn!(pid, error = %err, "Transient error during deferred hotplug sync; keeping queued");
                            backoff_needed = true;
                        }
                        Err(err) => {
                            tracing::warn!(pid, error = %err, "Non-retryable deferred hotplug failure");
                            if live.restores.pop_front().is_none() {
                                live.sync_hints = None;
                            }
                        }
                    }
                }
            }
        }

        if progress_made {
            pending.backoff_secs = 0;
            pending.next_retry_at = None;
        } else if backoff_needed {
            pending.backoff_secs = if pending.backoff_secs == 0 {
                2
            } else {
                (pending.backoff_secs * 2).min(MAX_DEFERRED_HOTPLUG_BACKOFF_SECS)
            };
            pending.next_retry_at =
                Some(Instant::now() + Duration::from_secs(pending.backoff_secs));
        } else {
            pending.next_retry_at = None;
        }

        pending.live = pending
            .live
            .filter(|live| live.sync_hints.is_some() || !live.restores.is_empty());
        if pending.activated.is_some() || pending.live.is_some() {
            *self.deferred_hotplug.lock().unwrap() = Some(pending);
        }
    }

    fn emit_hotplug_queued(&self, snapshot: &HookRuntimeSnapshot) {
        self.events.emit(CoreEvent::AddonHotplugApplied {
            report: HotplugSyncReport {
                phase: snapshot.session_phase(),
                warnings: vec![HOTPLUG_SYNC_QUEUED.into()],
                ..Default::default()
            },
        });
    }

    pub async fn launch_game(
        &self,
        request: LaunchGameRequest,
    ) -> Result<GameInstanceStatus, CoreError> {
        // Release AppID 550 Steamworks session first so Steam does not complain L4D2 is already running.
        self.steam_bridge.shutdown().await;
        let cfg = self.config();
        let startup_set = {
            let _workspace = self.lock_workspace()?;
            self.capture_startup_locked_set(&cfg)
        };
        let manager = self.game_manager.clone();
        tokio::task::spawn_blocking(move || manager.launch_game(&cfg, &request, startup_set))
            .await
            .map_err(|err| CoreError::Io(std::io::Error::other(err)))?
    }

    pub async fn attach_game_hook(&self) -> Result<GameInstanceStatus, CoreError> {
        let cfg = self.config();
        let manager = self.game_manager.clone();
        tokio::task::spawn_blocking(move || manager.attach_manual(&cfg))
            .await
            .map_err(|err| CoreError::Io(std::io::Error::other(err)))?
    }

    pub async fn detach_game_hook(&self) -> Result<GameInstanceStatus, CoreError> {
        let cfg = self.config();
        let db_lock = self.db.clone();
        let db = self.db.clone();
        let manager = self.game_manager.clone();
        let status = tokio::task::spawn_blocking(move || {
            let _workspace = db_lock.lock_workspace()?;
            let cfg_cap = cfg.clone();
            manager.detach_manual_with_capture(&cfg, move || {
                collect_startup_locked_set_from_db(&db, &cfg_cap)
            })
        })
        .await
        .map_err(|err| CoreError::Io(std::io::Error::other(err)))??;
        self.clear_deferred_hotplug();
        Ok(status)
    }

    pub async fn sync_game_hotplug(
        &self,
        force_full_reload: bool,
    ) -> Result<HotplugSyncReport, CoreError> {
        let engine = self.clone_game_sync_ctx();
        tokio::task::spawn_blocking(move || engine.sync_game_hotplug_blocking(force_full_reload))
            .await
            .map_err(|err| CoreError::Io(std::io::Error::other(err)))?
    }

    pub(super) fn target_for_addons(&self, addon_ids: &[AddonId]) -> VpkMutationTarget {
        VpkMutationTarget {
            addon_ids: addon_ids.to_vec(),
            issue_targets: HashMap::new(),
            extra_paths: Vec::new(),
            include_workshop_dummies: true,
            report_addon_conflicts: addon_ids.len() > 1,
        }
    }

    pub(super) fn target_for_addons_primary_only(
        &self,
        addon_ids: &[AddonId],
    ) -> VpkMutationTarget {
        VpkMutationTarget {
            addon_ids: addon_ids.to_vec(),
            issue_targets: HashMap::new(),
            extra_paths: Vec::new(),
            include_workshop_dummies: false,
            report_addon_conflicts: addon_ids.len() > 1,
        }
    }

    pub(super) fn target_for_profile(
        &self,
        profile_id: &l4a_protocol::ProfileId,
    ) -> VpkMutationTarget {
        let Ok(profiles) = self.db.list_profiles() else {
            return VpkMutationTarget::default();
        };
        let Some(profile) = profiles.into_iter().find(|p| &p.id == profile_id) else {
            return VpkMutationTarget::default();
        };
        let Ok(addons) = self.db.list_addons() else {
            return VpkMutationTarget::default();
        };
        let enabled_set: std::collections::HashSet<_> =
            profile.enabled_addon_ids.into_iter().collect();
        let addon_ids = addons
            .into_iter()
            .filter(|a| {
                a.install_state == InstallState::Installed
                    && a.primary_dir == Some(l4a_protocol::AddonDirType::Loading)
                    && a.enabled
                    && !enabled_set.contains(&a.id)
            })
            .map(|a| a.id)
            .collect();
        VpkMutationTarget {
            addon_ids,
            issue_targets: HashMap::new(),
            extra_paths: Vec::new(),
            include_workshop_dummies: false,
            report_addon_conflicts: true,
        }
    }

    pub(super) fn target_for_folder_plan(
        &self,
        plan: &crate::grouping::FolderTogglePlan,
    ) -> VpkMutationTarget {
        VpkMutationTarget {
            addon_ids: plan.to_disable.clone(),
            issue_targets: HashMap::new(),
            extra_paths: Vec::new(),
            include_workshop_dummies: false,
            report_addon_conflicts: plan.to_disable.len() > 1 || !plan.to_enable.is_empty(),
        }
    }

    pub(super) fn target_for_issues_with_actions(
        &self,
        items: &[(IssueId, Option<ReconcileAction>)],
    ) -> VpkMutationTarget {
        let mut target = VpkMutationTarget {
            include_workshop_dummies: true,
            report_addon_conflicts: items.len() > 1,
            ..VpkMutationTarget::default()
        };
        let Ok(issues) = self.db.list_open_reconcile_issues() else {
            return target;
        };
        for issue in issues {
            let Some((_, action)) = items.iter().find(|(id, _)| id == &issue.id) else {
                continue;
            };
            let mut paths = Vec::new();
            match action {
                Some(ReconcileAction::Ignore | ReconcileAction::LeaveInWorkshop) => continue,
                Some(ReconcileAction::KeepWorkshopDeleteLoading) => {
                    if let Some(lp) = issue.loading_path {
                        paths.push(PathBuf::from(lp));
                    }
                }
                Some(
                    ReconcileAction::KeepLocalAndRegenerateDummy
                    | ReconcileAction::RefreshDummy
                    | ReconcileAction::EnableWorkshopFile,
                ) => {
                    if let Some(wp) = issue.workshop_path {
                        paths.push(PathBuf::from(wp));
                    }
                }
                Some(ReconcileAction::ImportToLoadingAndCreateDummy) => {
                    if let Some(wp) = issue.workshop_path {
                        paths.push(PathBuf::from(wp));
                    }
                }
                Some(ReconcileAction::AdoptWorkshopUpdate | ReconcileAction::RemoveOrphanDummy)
                | None => {
                    if let Some(lp) = issue.loading_path {
                        paths.push(PathBuf::from(lp));
                    }
                    if let Some(wp) = issue.workshop_path {
                        paths.push(PathBuf::from(wp));
                    }
                    if items.len() == 1 {
                        if let Some(addon_id) = issue.addon_id {
                            target.addon_ids.push(addon_id);
                        }
                    }
                }
            }
            if items.len() > 1 {
                target.issue_targets.insert(issue.id, paths);
            } else {
                target.extra_paths.extend(paths);
            }
        }
        target
    }

    pub(super) fn run_with_vpk_hotplug<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce() -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.run_with_vpk_hotplug_if(cfg, target, |_| mutate_fn(), |_| true)
    }

    pub(super) fn run_with_vpk_hotplug_if<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce(
            &mut dyn FnMut(&AddonId) -> Result<(), CoreError>,
        ) -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        self.suppress_watcher_for(Duration::from_secs(65));
        let mut prepared = match self.prepare_vpk_hotplug(cfg, &target) {
            Ok(p) => p,
            Err(err) => {
                self.suppress_watcher();
                return Err(err);
            }
        };
        let result = mutate_fn(&mut |id| {
            if let Some(targets) = prepared.batch_unmounts.remove(id) {
                self.pre_unmount_vpks(cfg, &mut prepared, targets?)?;
            }
            Ok(())
        });

        match result {
            Ok(value) => {
                if did_mutate(&value) {
                    self.commit_vpk_hotplug(cfg, prepared);
                } else {
                    self.rollback_vpk_hotplug(cfg, &prepared);
                }
                self.suppress_watcher();
                Ok(value)
            }
            Err(err) => {
                self.rollback_vpk_hotplug(cfg, &prepared);
                self.suppress_watcher();
                if prepared.unhooked_running && is_sharing_violation(&err) {
                    return Err(CoreError::Conflict("game.errors.securedFileLocked".into()));
                }
                Err(err)
            }
        }
    }

    pub(super) fn run_with_vpk_hotplug_issues_if<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce(
            &mut dyn FnMut(&IssueId) -> Result<(), CoreError>,
        ) -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        self.suppress_watcher_for(Duration::from_secs(65));
        let mut prepared = match self.prepare_vpk_hotplug(cfg, &target) {
            Ok(p) => p,
            Err(err) => {
                self.suppress_watcher();
                return Err(err);
            }
        };
        let result = mutate_fn(&mut |issue_id| {
            if let Some(targets) = prepared.batch_issue_unmounts.remove(issue_id) {
                self.pre_unmount_vpks(cfg, &mut prepared, targets?)?;
            }
            Ok(())
        });

        match result {
            Ok(value) => {
                if did_mutate(&value) {
                    self.commit_vpk_hotplug(cfg, prepared);
                } else {
                    self.rollback_vpk_hotplug(cfg, &prepared);
                }
                self.suppress_watcher();
                Ok(value)
            }
            Err(err) => {
                self.rollback_vpk_hotplug(cfg, &prepared);
                self.suppress_watcher();
                if prepared.unhooked_running && is_sharing_violation(&err) {
                    return Err(CoreError::Conflict("game.errors.securedFileLocked".into()));
                }
                Err(err)
            }
        }
    }

    fn prepare_vpk_hotplug(
        &self,
        cfg: &AppConfig,
        target: &VpkMutationTarget,
    ) -> Result<PreparedHotplugTx, CoreError> {
        let pre_enabled_vpks = self.collect_enabled_real_vpks_ordered(cfg, &[])?;
        let addons: HashMap<AddonId, AddonSummary> = self
            .db
            .list_addons()?
            .into_iter()
            .map(|a| (a.id.clone(), a))
            .collect();

        let discovered = self.game_manager.bridge().probe_running_only();
        let game_pid = discovered.pid().filter(|_| {
            self.game_manager
                .process_uses_managed_addons(cfg, &discovered)
        });
        if game_pid.is_some() {
            self.game_manager
                .ensure_startup_lock_for_process(cfg, &discovered, || {
                    self.capture_startup_locked_set(cfg)
                });
        }
        let is_game_running = game_pid.is_some() || self.game_manager.is_launching();
        let active_session = if !cfg.enable_hotplug {
            None
        } else if cfg.enable_live_hotplug {
            match self.game_manager.active_hook_session(cfg) {
                Ok(session) => session,
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "Failed to establish live game hook session before VPK mutation"
                    );
                    None
                }
            }
        } else {
            self.game_manager.attached_hook_session_only(cfg)
        };
        let unhooked_running = is_game_running && active_session.is_none();

        let no_addon_id = AddonId(String::new());
        let check_startup_lock =
            |candidate_paths: &[String], touched_addons: &[(&AddonSummary, Vec<String>)]| {
                if unhooked_running
                    && (touched_addons.iter().any(|(addon, paths)| {
                        addon.enabled && self.game_manager.is_startup_locked(&addon.id, paths)
                    }) || self
                        .game_manager
                        .is_startup_locked(&no_addon_id, candidate_paths))
                {
                    return Err(CoreError::Conflict(STARTUP_VPK_LOCKED.into()));
                }
                Ok(())
            };
        let mut immediate_unmounts = VpkUnmountTargets::default();
        let mut batch_unmounts = HashMap::new();

        for id in &target.addon_ids {
            if let Some(addon) = addons.get(id) {
                let mut addon_paths = Vec::new();
                let mut addon_candidates = Vec::new();
                if let Ok(path) = addon_path(cfg, addon) {
                    let path_str = path.to_string_lossy().into_owned();
                    addon_paths.push(path_str.clone());
                    if is_enabled_vpk_path(path) {
                        addon_candidates.push(path_str);
                    }
                }
                if let Some(ref cp) = addon.current_path {
                    push_unique_path(&mut addon_paths, cp.clone());
                }
                if target.include_workshop_dummies {
                    if let Some(wid) = addon
                        .workshop_id
                        .filter(|_| !cfg.workshop_dir.trim().is_empty())
                    {
                        let ws_path = Path::new(&cfg.workshop_dir).join(format!("{wid}.vpk"));
                        let ws_str = ws_path.to_string_lossy().into_owned();
                        push_unique_path(&mut addon_paths, ws_str.clone());
                        if is_enabled_vpk_path(&ws_path) {
                            push_unique_path(&mut addon_candidates, ws_str);
                        }
                    }
                }
                let checked =
                    check_startup_lock(&addon_candidates, &[(addon, addon_paths.clone())]).map(
                        |()| VpkUnmountTargets {
                            paths: addon_candidates,
                            addon_paths: vec![(id.clone(), addon_paths)],
                        },
                    );
                if target.report_addon_conflicts {
                    batch_unmounts.insert(id.clone(), checked);
                } else {
                    let targets = checked?;
                    for path in targets.paths {
                        push_unique_path(&mut immediate_unmounts.paths, path);
                    }
                    immediate_unmounts.addon_paths.extend(targets.addon_paths);
                }
            }
        }

        for extra in &target.extra_paths {
            if is_enabled_vpk_path(extra) {
                let extra_str = extra.to_string_lossy().into_owned();
                let touched_addons: Vec<_> = addons
                    .values()
                    .filter(|addon| {
                        addon
                            .current_path
                            .as_deref()
                            .is_some_and(|cp| paths_eq(cp, &extra_str))
                    })
                    .map(|addon| (addon, vec![extra_str.clone()]))
                    .collect();
                check_startup_lock(std::slice::from_ref(&extra_str), &touched_addons)?;
                immediate_unmounts.addon_paths.extend(
                    touched_addons
                        .into_iter()
                        .map(|(addon, paths)| (addon.id.clone(), paths)),
                );
                push_unique_path(&mut immediate_unmounts.paths, extra_str);
            }
        }

        let mut batch_issue_unmounts = HashMap::new();
        for (issue_id, issue_paths) in &target.issue_targets {
            let mut issue_candidates = Vec::new();
            let mut touched_addons = Vec::new();
            for extra in issue_paths {
                if is_enabled_vpk_path(extra) {
                    let extra_str = extra.to_string_lossy().into_owned();
                    for addon in addons.values().filter(|addon| {
                        addon
                            .current_path
                            .as_deref()
                            .is_some_and(|cp| paths_eq(cp, &extra_str))
                    }) {
                        touched_addons.push((addon, vec![extra_str.clone()]));
                    }
                    push_unique_path(&mut issue_candidates, extra_str);
                }
            }
            let addon_path_pairs: Vec<_> = touched_addons
                .iter()
                .map(|(addon, paths)| (addon.id.clone(), paths.clone()))
                .collect();
            let checked = check_startup_lock(&issue_candidates, &touched_addons).map(|()| {
                VpkUnmountTargets {
                    paths: issue_candidates,
                    addon_paths: addon_path_pairs,
                }
            });
            if target.report_addon_conflicts {
                batch_issue_unmounts.insert(issue_id.clone(), checked);
            } else {
                let targets = checked?;
                for path in targets.paths {
                    push_unique_path(&mut immediate_unmounts.paths, path);
                }
                immediate_unmounts.addon_paths.extend(targets.addon_paths);
            }
        }

        let mut prepared = PreparedHotplugTx {
            original_session: active_session,
            unhooked_running,
            pre_enabled_vpks,
            pre_desired_vpks: None,
            pre_unmounted_candidates: Vec::new(),
            pre_unmounted_head: Vec::new(),
            pre_hints: HotplugReloadHints::default(),
            addons,
            batch_unmounts,
            batch_issue_unmounts,
            hook_unavailable: false,
        };
        self.pre_unmount_vpks(cfg, &mut prepared, immediate_unmounts)?;
        Ok(prepared)
    }

    fn pre_unmount_vpks(
        &self,
        cfg: &AppConfig,
        prepared: &mut PreparedHotplugTx,
        targets: VpkUnmountTargets,
    ) -> Result<(), CoreError> {
        let paths = &targets.paths;
        let Some(pid) = prepared
            .original_session
            .as_ref()
            .filter(|_| !paths.is_empty())
            .map(|(pid, _)| *pid)
        else {
            return Ok(());
        };
        if prepared.hook_unavailable {
            return Err(CoreError::Conflict(HOOK_TIMEOUT.into()));
        }
        if prepared.pre_desired_vpks.is_none() {
            let mut desired = prepared.pre_enabled_vpks.clone();
            reconcile_addonlist(cfg, &prepared.pre_enabled_vpks, &[], &mut desired, false)
                .map_err(|err| {
                    tracing::warn!(pid, error = %err, "Failed to read addonlist.txt before VPK mutation");
                    CoreError::Conflict(ADDONLIST_SYNC_FAILED.into())
                })?;
            prepared.pre_desired_vpks = Some(desired);
        }

        let _mutation_guard = self.game_manager.enter_mutation_rpc();
        let Some(snapshot) = self.game_manager.bridge().query_attached(pid) else {
            prepared.hook_unavailable = true;
            return Err(CoreError::Conflict(HOOK_TIMEOUT.into()));
        };
        if snapshot.is_connected {
            if !has_active_map(&snapshot) {
                return Err(CoreError::Conflict(HOTPLUG_MAP_CHANGED.into()));
            }
            let touched_addons: Vec<_> = targets
                .addon_paths
                .into_iter()
                .filter_map(|(id, paths)| prepared.addons.get(&id).map(|addon| (addon, paths)))
                .collect();
            let mut map_vpks = prepared.pre_enabled_vpks.clone();
            map_vpks.extend(head_mounted_vpks(&snapshot.mounted_vpks).iter().cloned());
            check_active_custom_map_unload_conflict(
                &snapshot.level_name_short,
                paths,
                &map_vpks,
                &prepared.addons,
                &touched_addons,
            )?;
        }

        let head_mounted = head_mounted_vpks(&snapshot.mounted_vpks);
        let mut pre_hints = Vec::new();
        let mut unmounted_head = Vec::new();
        for path in paths {
            let at_head = path_in_list_with_junctions(head_mounted, path, cfg, &snapshot.mod_dir);
            if !snapshot.is_connected || at_head {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path)) {
                    pre_hints.push((path, hints));
                }
            }
            if snapshot.is_connected && at_head {
                if let Some(content_hash) = real_vpk_content_hash(path) {
                    unmounted_head.push(UnmountedHeadVpk {
                        path: path.clone(),
                        content_hash,
                        map: snapshot.level_name_short.clone(),
                        mode: snapshot.game_mode.clone(),
                    });
                }
            }
        }
        let unmount_requests = expand_engine_path_aliases(paths, cfg, &snapshot.mod_dir);
        let expected_map = HotplugMapState::from(&snapshot);
        match self
            .game_manager
            .bridge()
            .unmount_vpks(pid, &unmount_requests, &expected_map)
        {
            Ok((actually_unmounted, updated_snap)) => {
                let actual_aliases =
                    expand_engine_path_aliases(&actually_unmounted, cfg, &snapshot.mod_dir);
                for (path, hints) in pre_hints {
                    if path_in_list(&actual_aliases, path) {
                        prepared.pre_hints.merge(&hints);
                    }
                }
                prepared.pre_unmounted_head.extend(
                    unmounted_head
                        .into_iter()
                        .filter(|saved| path_in_list(&actual_aliases, &saved.path)),
                );
                for path in actually_unmounted {
                    push_unique_path(&mut prepared.pre_unmounted_candidates, path);
                }
                self.game_manager.update_from_snapshot(cfg, &updated_snap);
                Ok(())
            }
            Err(err) => {
                if !matches!(&err, CoreError::Conflict(message) if message == HOTPLUG_MAP_CHANGED) {
                    prepared.hook_unavailable = true;
                    tracing::warn!(pid, error = %err, "Deferring hotplug after a failed unmount");
                }
                match &err {
                    CoreError::Io(io_err) if io_err.kind() == io::ErrorKind::TimedOut => {
                        Err(CoreError::Conflict(HOOK_TIMEOUT.into()))
                    }
                    _ => Err(err),
                }
            }
        }
    }

    fn commit_vpk_hotplug(&self, cfg: &AppConfig, prepared: PreparedHotplugTx) {
        let active_pid = prepared.original_session.as_ref().map(|(pid, _)| *pid);
        let maybe_snap = active_pid
            .filter(|_| !prepared.hook_unavailable)
            .and_then(|pid| self.game_manager.snapshot_for_active_pid(pid));
        let fallback_snap = maybe_snap
            .as_ref()
            .or_else(|| prepared.original_session.as_ref().map(|(_, snap)| snap));
        let fallback_head = fallback_snap
            .map(|s| head_mounted_vpks(&s.mounted_vpks))
            .unwrap_or(&[]);

        let Ok(post_enabled_vpks) = self.collect_enabled_real_vpks_ordered(cfg, fallback_head)
        else {
            return;
        };
        let all_enabled_disk_vpks = self
            .collect_all_enabled_disk_vpks_ordered(cfg, fallback_head)
            .unwrap_or_else(|_| post_enabled_vpks.clone());
        let mut desired_vpks = post_enabled_vpks.clone();

        let mut unmounted_vpks: Vec<String> = prepared
            .pre_enabled_vpks
            .iter()
            .filter(|pre| !path_in_list(&post_enabled_vpks, pre))
            .cloned()
            .collect();

        let unmounted_aliases = expand_engine_path_aliases(
            &prepared.pre_unmounted_candidates,
            cfg,
            fallback_snap
                .map(|snap| snap.mod_dir.as_str())
                .unwrap_or_default(),
        );
        let mount_candidates: Vec<String> = post_enabled_vpks
            .iter()
            .filter(|post| {
                !path_in_list(&prepared.pre_enabled_vpks, post)
                    || path_in_list(&unmounted_aliases, post)
            })
            .cloned()
            .collect();

        if unmounted_vpks.is_empty() && mount_candidates.is_empty() {
            return;
        }

        let activated_vpks: Vec<_> = mount_candidates
            .iter()
            .filter(|path| !path_in_list(&prepared.pre_enabled_vpks, path))
            .cloned()
            .collect();
        if cfg.enable_hotplug && !prepared.unhooked_running {
            if let Err(err) = reconcile_addonlist(
                cfg,
                &all_enabled_disk_vpks,
                &activated_vpks,
                &mut desired_vpks,
                active_pid.is_none(),
            )
            .and_then(write_addonlist)
            {
                tracing::warn!(error = %err, "Deferring addonlist.txt sync after VPK mutation");
                self.defer_hotplug(
                    cfg,
                    active_pid
                        .filter(|_| !prepared.hook_unavailable)
                        .map(|pid| DeferredLiveHotplug::sync(pid, prepared.pre_hints.clone())),
                    Some(activated_vpks),
                );
                self.rollback_vpk_hotplug(cfg, &prepared);
                self.events.emit(CoreEvent::AddonHotplugApplied {
                    report: HotplugSyncReport {
                        phase: fallback_snap
                            .map(|snap| snap.session_phase())
                            .unwrap_or_default(),
                        warnings: vec![ADDONLIST_SYNC_FAILED.into()],
                        ..Default::default()
                    },
                });
                return;
            }
        }

        if prepared.hook_unavailable {
            if let Some(pid) = active_pid {
                self.defer_hotplug(
                    cfg,
                    Some(DeferredLiveHotplug::sync(pid, prepared.pre_hints)),
                    None,
                );
            }
            self.events.emit(CoreEvent::AddonHotplugApplied {
                report: HotplugSyncReport {
                    warnings: vec!["game.errors.hookNotReady".into()],
                    ..Default::default()
                },
            });
            return;
        }

        if let (Some(pid), Some(snap)) = (active_pid, maybe_snap.as_ref()) {
            let mounted_vpks: Vec<_> = mount_candidates
                .iter()
                .filter(|path| path_in_list(&desired_vpks, path))
                .cloned()
                .collect();
            let mut effective_mounts = mounted_vpks.clone();
            let mut deferred_selective_vpks = Vec::new();
            let mut deferred_restricted_vpks = Vec::new();
            let mut evicted_restricted_vpks = Vec::new();

            if snap.is_connected {
                let scope_mounted = expand_engine_path_aliases(
                    &mounts_for_scope(&prepared.pre_unmounted_head, cfg, snap),
                    cfg,
                    &snap.mod_dir,
                );
                let plan = plan_in_game_vpk_mounts_with_policy(
                    &mounted_vpks,
                    &post_enabled_vpks,
                    &scope_mounted,
                    &snap.level_name_short,
                    false,
                    policy_from_snapshot(snap),
                );
                for restricted in &plan.restricted_mounted_vpks {
                    push_unique_path(&mut unmounted_vpks, restricted.clone());
                }
                effective_mounts = plan.mount_vpks;
                deferred_selective_vpks = plan.deferred_selective_vpks;
                deferred_restricted_vpks = plan.deferred_server_restricted_vpks;
                evicted_restricted_vpks = plan.restricted_mounted_vpks;
            }
            unmounted_vpks = expand_engine_path_aliases(&unmounted_vpks, cfg, &snap.mod_dir);

            let mut merged_hints = prepared.pre_hints.clone();
            for path_str in &effective_mounts {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                    merged_hints.merge(&hints);
                }
            }
            for path_str in &evicted_restricted_vpks {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                    merged_hints.merge(&hints);
                }
            }

            let options = HotplugApplyOptions {
                pre_unmount_applied: prepared.pre_hints != HotplugReloadHints::default(),
                ..hotplug_apply_options(
                    cfg,
                    snap,
                    &unmounted_vpks,
                    &mount_candidates,
                    &desired_vpks,
                    &post_enabled_vpks,
                )
            };
            let _mutation_guard = self.game_manager.enter_mutation_rpc();
            match self.game_manager.bridge().apply_hotplug(
                pid,
                &unmounted_vpks,
                &effective_mounts,
                &desired_vpks,
                &merged_hints,
                &options,
            ) {
                Ok((mut report, updated_snap)) => {
                    if !deferred_restricted_vpks.is_empty() || !evicted_restricted_vpks.is_empty() {
                        let warn = format_server_restriction_warning(snap);
                        if !warn.is_empty() && !report.warnings.iter().any(|w| w == &warn) {
                            report.warnings.insert(0, warn);
                        }
                    }
                    if !deferred_selective_vpks.is_empty()
                        && !report
                            .warnings
                            .iter()
                            .any(|w| w == WARNING_SELECTIVE_CAMPAIGN_DEFERRED)
                    {
                        report
                            .warnings
                            .push(WARNING_SELECTIVE_CAMPAIGN_DEFERRED.to_string());
                    }
                    self.game_manager.update_from_snapshot(cfg, &updated_snap);
                    self.events.emit(CoreEvent::AddonHotplugApplied { report });
                }
                Err(CoreError::Conflict(message)) if message == HOTPLUG_MAP_CHANGED => {
                    self.defer_hotplug(
                        cfg,
                        Some(DeferredLiveHotplug::sync(pid, prepared.pre_hints)),
                        None,
                    );
                    self.emit_hotplug_queued(snap);
                }
                Err(err) => {
                    tracing::warn!(pid, error = %err, "Failed to apply post-mutation VPK hotplug");
                    if !matches!(err, CoreError::Unsupported(_) | CoreError::InvalidInput(_)) {
                        self.defer_hotplug(
                            cfg,
                            Some(DeferredLiveHotplug::sync(pid, prepared.pre_hints)),
                            None,
                        );
                        self.emit_hotplug_queued(snap);
                    }
                    let _ = self
                        .game_manager
                        .refresh_status_with_capture(cfg, || self.capture_startup_locked_set(cfg));
                }
            }
        }
    }

    fn rollback_vpk_hotplug(&self, cfg: &AppConfig, prepared: &PreparedHotplugTx) {
        if prepared.hook_unavailable {
            return;
        }
        let (Some((pid, original)), Some(pre_desired)) = (
            prepared.original_session.as_ref(),
            prepared.pre_desired_vpks.as_ref(),
        ) else {
            return;
        };
        if prepared.pre_unmounted_candidates.is_empty() {
            return;
        }
        let latest = self.game_manager.snapshot_for_active_pid(*pid);
        let snap = latest.as_ref().unwrap_or(original);
        let restore = VpkRestore {
            paths: prepared.pre_unmounted_candidates.clone(),
            previous_head: prepared.pre_unmounted_head.clone(),
            previous_desired: pre_desired.clone(),
            previous_enabled: prepared.pre_enabled_vpks.clone(),
        };
        match self.restore_vpks(cfg, *pid, snap, &restore) {
            Err(ref err) if is_transient_hotplug_error(err) => {
                self.defer_hotplug(
                    cfg,
                    Some(DeferredLiveHotplug {
                        pid: *pid,
                        sync_hints: None,
                        restores: VecDeque::from([restore]),
                    }),
                    None,
                );
                self.emit_hotplug_queued(snap);
            }
            Err(err) => {
                tracing::warn!(pid, error = %err, "Failed to restore temporarily unmounted VPKs")
            }
            Ok(()) => {}
        }
    }

    fn restore_vpks(
        &self,
        cfg: &AppConfig,
        pid: u32,
        snap: &HookRuntimeSnapshot,
        restore: &VpkRestore,
    ) -> Result<(), CoreError> {
        if snap.is_connected && !has_active_map(snap) {
            return Err(CoreError::Conflict(HOTPLUG_MAP_CHANGED.into()));
        }
        let on_disk: Vec<String> = self
            .collect_enabled_real_vpks_ordered(cfg, head_mounted_vpks(&snap.mounted_vpks))
            .unwrap_or_else(|_| restore.previous_enabled.clone())
            .into_iter()
            .filter(|path| is_enabled_vpk_path(Path::new(path)))
            .collect();
        let mut desired = on_disk.clone();
        let current_addonlist = reconcile_addonlist(cfg, &on_disk, &[], &mut desired, false);
        if !matches!(
            current_addonlist,
            Ok(Some(AddonListUpdate {
                original: Some(_),
                ..
            }))
        ) {
            desired.retain(|path| path_in_list(&restore.previous_desired, path));
        }
        let mut still_on_disk: Vec<String> = restore
            .paths
            .iter()
            .filter(|p| {
                path_in_list_with_junctions(&desired, p, cfg, &snap.mod_dir)
                    && is_enabled_vpk_path(Path::new(p))
            })
            .cloned()
            .collect();
        if snap.is_connected {
            let scope_mounted = expand_engine_path_aliases(
                &mounts_for_scope(&restore.previous_head, cfg, snap),
                cfg,
                &snap.mod_dir,
            );
            still_on_disk = plan_in_game_vpk_mounts_with_policy(
                &still_on_disk,
                &on_disk,
                &scope_mounted,
                &snap.level_name_short,
                false,
                policy_from_snapshot(snap),
            )
            .mount_vpks;
        }
        if still_on_disk.is_empty() && desired == restore.previous_desired {
            return Ok(());
        }
        let mut hints = HotplugReloadHints::default();
        for path in &still_on_disk {
            if let Ok(mounted_hints) = inspect_vpk_reload_hints(Path::new(path)) {
                hints.merge(&mounted_hints);
            }
        }
        let options = HotplugApplyOptions {
            temporary_restore: true,
            ..hotplug_apply_options(cfg, snap, &[], &restore.paths, &desired, &on_disk)
        };
        let _mutation_guard = self.game_manager.enter_mutation_rpc();
        let (_, snap) = self.game_manager.bridge().apply_hotplug(
            pid,
            &[],
            &still_on_disk,
            &desired,
            &hints,
            &options,
        )?;
        self.game_manager.update_from_snapshot(cfg, &snap);
        Ok(())
    }

    fn collect_enabled_real_vpks_ordered(
        &self,
        cfg: &AppConfig,
        fallback_head_order: &[String],
    ) -> Result<Vec<String>, CoreError> {
        let rows = self.db.list_physical_files()?;
        let mut paths: Vec<String> = rows
            .into_iter()
            .filter(|r| r.record.enabled && r.record.role == FileRole::RealAddon)
            .map(|r| r.record.path)
            .collect();
        order_vpks_by_addonlist(cfg, &mut paths, fallback_head_order);
        Ok(paths)
    }

    fn collect_all_enabled_disk_vpks_ordered(
        &self,
        cfg: &AppConfig,
        fallback_head_order: &[String],
    ) -> Result<Vec<String>, CoreError> {
        let rows = self.db.list_physical_files()?;
        let mut paths: Vec<String> = rows
            .into_iter()
            .filter(|r| r.record.enabled && r.record.role != FileRole::Corrupted)
            .map(|r| r.record.path)
            .collect();
        order_vpks_by_addonlist(cfg, &mut paths, fallback_head_order);
        Ok(paths)
    }

    fn clone_game_sync_ctx(&self) -> GameSyncCtx {
        GameSyncCtx {
            db: self.db.clone(),
            config: self.config(),
            game_manager: self.game_manager.clone(),
            events: self.events.clone(),
            deferred_hotplug: self.deferred_hotplug.clone(),
        }
    }
}

fn resolve_addonlist_context(
    cfg: &AppConfig,
    require_existing_file: bool,
) -> Option<(PathBuf, PathBuf)> {
    if let Some(game_paths) =
        resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
    {
        if game_paths.addonlist_path.is_file()
            || (!require_existing_file
                && game_paths.addonlist_path.parent().is_some_and(Path::is_dir))
        {
            return Some((game_paths.addonlist_path, game_paths.addons_dir));
        }
    }
    let loading = Path::new(cfg.loading_dir.trim());
    if !loading.as_os_str().is_empty() {
        if let Some(mod_dir) = loading.parent() {
            let candidate = mod_dir.join("addonlist.txt");
            if candidate.is_file() || (!require_existing_file && mod_dir.is_dir()) {
                return Some((candidate, loading.to_path_buf()));
            }
        }
    }
    None
}

fn relative_addonlist_key(
    full: &str,
    addons_prefix: &str,
    loading_prefix: &str,
    workshop_prefix: &str,
) -> String {
    let norm = normalize_win_vpk_path(full);
    if let Some(rel) = strip_win_dir_prefix(&norm, workshop_prefix) {
        normalize_addonlist_key(&format!("workshop\\{rel}"))
    } else if let Some(rel) = strip_win_dir_prefix(&norm, addons_prefix) {
        normalize_addonlist_key(rel)
    } else if let Some(rel) = strip_win_dir_prefix(&norm, loading_prefix) {
        normalize_addonlist_key(rel)
    } else if let Some(name) = Path::new(full).file_name().and_then(|n| n.to_str()) {
        normalize_addonlist_key(name)
    } else {
        normalize_addonlist_key(&norm)
    }
}

fn order_vpks_by_addonlist(cfg: &AppConfig, paths: &mut [String], fallback_head_order: &[String]) {
    if paths.len() <= 1 {
        return;
    }

    let loading_prefix = normalize_win_vpk_path(&cfg.loading_dir);
    let workshop_prefix = normalize_win_vpk_path(&cfg.workshop_dir);

    let mut addons_prefix = String::new();
    let mut addonlist_rank: HashMap<String, usize> = HashMap::new();
    if let Some((addonlist_path, addons_dir)) = resolve_addonlist_context(cfg, true) {
        addons_prefix = normalize_win_vpk_path(&addons_dir.to_string_lossy());
        let indexed: HashSet<String> = paths
            .iter()
            .map(|full| {
                relative_addonlist_key(full, &addons_prefix, &loading_prefix, &workshop_prefix)
                    .to_lowercase()
            })
            .collect();
        if let Ok(parsed) = AddonListFile::read_with_probe(&addonlist_path, |key| {
            addonlist_key_exists_on_disk(key, &addons_dir, cfg, &indexed)
        }) {
            for (idx, (key, _)) in parsed.entries.into_iter().enumerate() {
                addonlist_rank.entry(key.to_lowercase()).or_insert(idx);
            }
        }
    }

    let mut fallback_rank: HashMap<String, usize> = HashMap::new();
    if addonlist_rank.is_empty() && fallback_head_order.len() >= 2 {
        for (idx, mounted) in fallback_head_order.iter().enumerate() {
            let norm_lower = win_vpk_match_key(mounted);
            fallback_rank.entry(norm_lower).or_insert(idx);
        }
    }

    paths.sort_by_cached_key(|full| {
        let rel = relative_addonlist_key(full, &addons_prefix, &loading_prefix, &workshop_prefix);
        let rel_lower = rel.to_lowercase();
        let full_lower = win_vpk_match_key(full);
        let r_addonlist = addonlist_rank
            .get(&rel_lower)
            .copied()
            .unwrap_or(usize::MAX);
        let r_fallback = fallback_rank
            .get(&full_lower)
            .copied()
            .unwrap_or(usize::MAX);
        (r_addonlist, r_fallback, rel_lower, full_lower)
    });
}

struct AddonListUpdate {
    path: PathBuf,
    original: Option<Vec<u8>>,
    list: AddonListFile,
}

fn addonlist_entry_exists(key: &str, addons_dir: &Path, cfg: &AppConfig) -> bool {
    let mut components = key.split('\\');
    if components
        .clone()
        .any(|part| part.is_empty() || part == "." || part == ".." || part.contains([':', '/']))
    {
        return false;
    }
    let is_workshop = components
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("workshop"));
    let relative: PathBuf = key.split('\\').collect();
    let exists = |root: &Path, relative: &Path| {
        !root.as_os_str().is_empty()
            && match std::fs::metadata(root.join(relative)) {
                Ok(metadata) => metadata.is_file(),
                Err(err) => err.kind() != io::ErrorKind::NotFound,
            }
    };
    exists(addons_dir, &relative)
        || exists(Path::new(&cfg.loading_dir), &relative)
        || (is_workshop
            && exists(
                Path::new(&cfg.workshop_dir),
                &components.collect::<PathBuf>(),
            ))
}

/// Strictly probes whether an `addonlist.txt` key matches an existing addon file, `.vpk.disabled`
/// file, or unpacked addon directory on disk (used only to disambiguate non-ASCII encodings).
fn addonlist_key_exists_on_disk(
    key: &str,
    addons_dir: &Path,
    cfg: &AppConfig,
    indexed_rel_lower: &HashSet<String>,
) -> bool {
    let folded = key.to_lowercase();
    if indexed_rel_lower.contains(&folded) {
        return true;
    }
    let mut components = key.split('\\');
    if components
        .clone()
        .any(|part| part.is_empty() || part == "." || part == ".." || part.contains([':', '/']))
    {
        return false;
    }
    let is_workshop = components
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("workshop"));
    let relative: PathBuf = key.split('\\').collect();
    let workshop_relative: PathBuf = components.collect();
    let is_vpk = folded.ends_with(".vpk");

    let exists_in = |root: &Path, rel: &Path| -> bool {
        if root.as_os_str().is_empty() || rel.as_os_str().is_empty() {
            return false;
        }
        let candidate = root.join(rel);
        if std::fs::metadata(&candidate).is_ok_and(|meta| meta.is_file() || meta.is_dir()) {
            return true;
        }
        if is_vpk {
            let mut disabled = candidate.into_os_string();
            disabled.push(".disabled");
            if std::fs::metadata(Path::new(&disabled)).is_ok_and(|meta| meta.is_file()) {
                return true;
            }
        }
        false
    };

    exists_in(addons_dir, &relative)
        || exists_in(Path::new(&cfg.loading_dir), &relative)
        || (is_workshop && exists_in(Path::new(&cfg.workshop_dir), &workshop_relative))
}

fn reconcile_addonlist(
    cfg: &AppConfig,
    on_disk_full_paths: &[String],
    activated_full_paths: &[String],
    desired_full_paths: &mut Vec<String>,
    require_existing_file: bool,
) -> io::Result<Option<AddonListUpdate>> {
    let Some((addonlist_path, addons_dir)) = resolve_addonlist_context(cfg, require_existing_file)
    else {
        return Ok(None);
    };
    let addons_prefix = normalize_win_vpk_path(&addons_dir.to_string_lossy());
    let loading_prefix = normalize_win_vpk_path(&cfg.loading_dir);
    let workshop_prefix = normalize_win_vpk_path(&cfg.workshop_dir);

    let to_rel = |full: &String| {
        relative_addonlist_key(full, &addons_prefix, &loading_prefix, &workshop_prefix)
    };

    let mut rel_on_disk: Vec<_> = on_disk_full_paths.iter().map(to_rel).collect();
    let rel_activated: Vec<_> = activated_full_paths.iter().map(to_rel).collect();
    let indexed: HashSet<_> = rel_on_disk.iter().map(|key| key.to_lowercase()).collect();
    let source = AddonListFile::read_source_with_probe(&addonlist_path, |key| {
        addonlist_key_exists_on_disk(key, &addons_dir, cfg, &indexed)
    })?;
    let (original, mut list) = match source {
        Some(src) => (Some(src.raw_bytes), AddonListFile::parse(&src.text)),
        None => (None, AddonListFile::default()),
    };
    // The game can save entries before the next workspace scan finds their VPKs.
    rel_on_disk.extend(list.entries.iter().filter_map(|(key, _)| {
        let folded = key.to_lowercase();
        (folded.ends_with(".vpk")
            && !indexed.contains(&folded)
            && addonlist_entry_exists(key, &addons_dir, cfg))
        .then(|| key.clone())
    }));
    list.reconcile_vpks(&rel_on_disk, &rel_activated);
    let disabled: HashSet<_> = list
        .entries
        .iter()
        .filter(|(_, enabled)| !enabled)
        .map(|(key, _)| key.to_lowercase())
        .collect();
    desired_full_paths.retain(|path| !disabled.contains(&to_rel(path).to_lowercase()));
    Ok(Some(AddonListUpdate {
        path: addonlist_path,
        original,
        list,
    }))
}

fn write_addonlist(plan: Option<AddonListUpdate>) -> io::Result<()> {
    if let Some(update) = plan {
        update
            .list
            .write_if_unchanged(&update.path, update.original.as_deref())?;
    }
    Ok(())
}

struct GameSyncCtx {
    db: std::sync::Arc<crate::db::LocalDb>,
    config: AppConfig,
    game_manager: std::sync::Arc<crate::game::GameInstanceManager>,
    events: std::sync::Arc<dyn super::EventSink>,
    deferred_hotplug: Arc<Mutex<Option<DeferredHotplug>>>,
}

impl GameSyncCtx {
    fn sync_game_hotplug_blocking(
        &self,
        force_full_reload: bool,
    ) -> Result<HotplugSyncReport, CoreError> {
        if !self.config.enable_hotplug {
            return Err(CoreError::Unsupported("game.errors.hotplugDisabled".into()));
        }
        let _workspace = self.db.lock_workspace()?;
        let status = self.game_manager.attach_manual(&self.config)?;
        let pid = status
            .pid
            .ok_or_else(|| CoreError::NotFound("game.errors.notRunning".into()))?;
        let snapshot = self
            .game_manager
            .bridge()
            .query_attached(pid)
            .ok_or_else(|| CoreError::Conflict("game.errors.hookNotReady".into()))?;
        let report = self.sync_attached(
            pid,
            &snapshot,
            force_full_reload,
            &HotplugReloadHints::default(),
        )?;
        *self.deferred_hotplug.lock().unwrap() = None;
        Ok(report)
    }

    fn sync_attached(
        &self,
        pid: u32,
        snapshot: &HookRuntimeSnapshot,
        force_full_reload: bool,
        pre_unmount_hints: &HotplugReloadHints,
    ) -> Result<HotplugSyncReport, CoreError> {
        let active_mounted = if snapshot.is_connected {
            head_mounted_vpks(&snapshot.mounted_vpks)
        } else {
            snapshot.mounted_vpks.as_slice()
        };

        let all_physical = self.db.list_physical_files()?;
        let mut all_enabled_disk_vpks: Vec<String> = all_physical
            .iter()
            .filter(|r| r.record.enabled && r.record.role != FileRole::Corrupted)
            .map(|r| r.record.path.clone())
            .collect();
        order_vpks_by_addonlist(&self.config, &mut all_enabled_disk_vpks, active_mounted);

        let mut post_enabled_vpks: Vec<String> = all_physical
            .into_iter()
            .filter(|r| r.record.enabled && r.record.role == FileRole::RealAddon)
            .map(|r| r.record.path)
            .collect();
        order_vpks_by_addonlist(&self.config, &mut post_enabled_vpks, active_mounted);
        let mut desired_vpks = post_enabled_vpks.clone();

        let addonlist = reconcile_addonlist(
            &self.config,
            &all_enabled_disk_vpks,
            &[],
            &mut desired_vpks,
            false,
        )
        .map_err(|err| {
            tracing::warn!(pid, error = %err, "Failed to read addonlist.txt for manual hotplug");
            CoreError::Conflict(ADDONLIST_SYNC_FAILED.into())
        })?;

        let managed_prefixes =
            collect_managed_vpk_dir_prefixes(&self.config, Some(&snapshot.mod_dir));
        let is_managed_addon_vpk = |p: &str| -> bool {
            let norm = normalize_win_vpk_path(p);
            managed_prefixes
                .iter()
                .any(|prefix| strip_win_dir_prefix(&norm, prefix).is_some())
        };

        let mut to_unmount: Vec<String> = snapshot
            .mounted_vpks
            .iter()
            .filter(|mounted| {
                is_managed_addon_vpk(mounted)
                    && !path_in_list_with_junctions(
                        &desired_vpks,
                        mounted,
                        &self.config,
                        &snapshot.mod_dir,
                    )
            })
            .cloned()
            .collect();

        let raw_to_mount: Vec<String> = if force_full_reload {
            desired_vpks.clone()
        } else {
            desired_vpks
                .iter()
                .filter(|disk_vpk| {
                    !path_in_list_with_junctions(
                        active_mounted,
                        disk_vpk,
                        &self.config,
                        &snapshot.mod_dir,
                    )
                })
                .cloned()
                .collect()
        };

        let mut deferred_restricted_vpks = Vec::new();
        let mut evicted_restricted_vpks = Vec::new();
        let to_mount: Vec<String> = if snapshot.is_connected {
            let scope_mounted =
                expand_engine_path_aliases(&snapshot.mounted_vpks, &self.config, &snapshot.mod_dir);
            let plan = plan_in_game_vpk_mounts_with_policy(
                &raw_to_mount,
                &post_enabled_vpks,
                &scope_mounted,
                &snapshot.level_name_short,
                force_full_reload,
                policy_from_snapshot(snapshot),
            );
            for stray in plan.stray_mounted_campaign_vpks {
                push_unique_path(&mut to_unmount, stray);
            }
            for restricted in &plan.restricted_mounted_vpks {
                push_unique_path(&mut to_unmount, restricted.clone());
            }
            deferred_restricted_vpks = plan.deferred_server_restricted_vpks;
            evicted_restricted_vpks = plan.restricted_mounted_vpks;
            plan.mount_vpks
        } else {
            raw_to_mount.clone()
        };

        if snapshot.is_connected && !to_unmount.is_empty() {
            if !has_active_map(snapshot) {
                return Err(CoreError::Conflict(HOTPLUG_MAP_CHANGED.into()));
            }
            let addons_by_id: HashMap<AddonId, AddonSummary> = self
                .db
                .list_addons()
                .unwrap_or_default()
                .into_iter()
                .map(|a| (a.id.clone(), a))
                .collect();
            let mut check_pool = post_enabled_vpks.clone();
            for u in &to_unmount {
                let candidate = Path::new(u);
                let disabled_path = format!("{u}.disabled");
                if candidate.is_file() {
                    push_unique_path(&mut check_pool, u.clone());
                } else if Path::new(&disabled_path).is_file() {
                    push_unique_path(&mut check_pool, disabled_path);
                }
            }
            for u in &to_unmount {
                let disabled_path = format!("{u}.disabled");
                let probe_str = if Path::new(u).is_file() {
                    u.as_str()
                } else if Path::new(&disabled_path).is_file() {
                    disabled_path.as_str()
                } else {
                    u.as_str()
                };
                check_active_custom_map_unload_conflict(
                    &snapshot.level_name_short,
                    &[probe_str.to_string()],
                    &check_pool,
                    &addons_by_id,
                    &[],
                )?;
            }
        }

        let mut hints = pre_unmount_hints.clone();
        if force_full_reload && !snapshot.addons_restricted_by_server() {
            hints.merge(&HotplugReloadHints::full());
        }
        for p in &to_mount {
            if let Ok(file_hints) = inspect_vpk_reload_hints(Path::new(p)) {
                hints.merge(&file_hints);
            }
        }
        for p in &to_unmount {
            if snapshot.is_connected
                && !path_in_list_with_junctions(active_mounted, p, &self.config, &snapshot.mod_dir)
            {
                continue;
            }
            let candidate = Path::new(p);
            let fallback_disabled = PathBuf::from(format!("{p}.disabled"));
            let hint_path = if candidate.is_file() {
                candidate
            } else {
                fallback_disabled.as_path()
            };
            if let Ok(file_hints) = inspect_vpk_reload_hints(hint_path) {
                hints.merge(&file_hints);
            }
        }

        let options = HotplugApplyOptions {
            pre_unmount_applied: *pre_unmount_hints != HotplugReloadHints::default(),
            ..hotplug_apply_options(
                &self.config,
                snapshot,
                &to_unmount,
                &raw_to_mount,
                &desired_vpks,
                &post_enabled_vpks,
            )
        };
        write_addonlist(addonlist).map_err(|err| {
            tracing::warn!(pid, error = %err, "Failed to write addonlist.txt for manual hotplug");
            CoreError::Conflict(ADDONLIST_SYNC_FAILED.into())
        })?;
        let (mut report, updated_snapshot) = {
            let _mutation_guard = self.game_manager.enter_mutation_rpc();
            self.game_manager.bridge().apply_hotplug(
                pid,
                &to_unmount,
                &to_mount,
                &desired_vpks,
                &hints,
                &options,
            )?
        };
        if snapshot.addons_restricted_by_server()
            && (!deferred_restricted_vpks.is_empty()
                || !evicted_restricted_vpks.is_empty()
                || force_full_reload)
        {
            let warn = format_server_restriction_warning(snapshot);
            if !warn.is_empty() && !report.warnings.iter().any(|w| w == &warn) {
                report.warnings.insert(0, warn);
            }
        }
        self.game_manager
            .update_from_snapshot(&self.config, &updated_snapshot);
        self.events.emit(CoreEvent::AddonHotplugApplied {
            report: report.clone(),
        });
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addonlist_transaction_preserves_a_checkbox_saved_after_planning() {
        let root = tempfile::tempdir().unwrap();
        let addons_dir = root.path().join("addons");
        let addonlist = root.path().join("addonlist.txt");
        std::fs::create_dir(&addons_dir).unwrap();
        let cfg = AppConfig {
            loading_dir: addons_dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let disk = vec![addons_dir.join("skin.vpk").to_string_lossy().into_owned()];
        let mut desired = disk.clone();
        let first = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false).unwrap();
        write_addonlist(first).unwrap();

        let plan = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false).unwrap();
        assert_eq!(desired, disk);
        let saved_by_game = "\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
        std::fs::write(&addonlist, saved_by_game).unwrap();

        assert!(write_addonlist(plan).is_err());
        assert_eq!(std::fs::read_to_string(&addonlist).unwrap(), saved_by_game);

        let next = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false).unwrap();
        assert!(desired.is_empty());
        write_addonlist(next).unwrap();
        assert_eq!(
            AddonListFile::read(&addonlist).unwrap().entries,
            vec![("skin.vpk".into(), false)]
        );
    }

    #[derive(Default)]
    struct TestEvents(Mutex<Vec<CoreEvent>>);

    impl TestEvents {
        fn drain(&self) -> Vec<CoreEvent> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl crate::EventSink for TestEvents {
        fn emit(&self, event: CoreEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    struct FailingApplyBridge {
        snapshot: Mutex<HookRuntimeSnapshot>,
        apply_results: Mutex<VecDeque<Result<(), CoreError>>>,
        apply_calls: Mutex<usize>,
    }

    impl FailingApplyBridge {
        fn new(pid: u32, mod_dir: &Path) -> Self {
            Self {
                snapshot: Mutex::new(HookRuntimeSnapshot {
                    pid,
                    protocol_version: l4a_protocol::HOOK_PROTOCOL_VERSION,
                    insecure_verified: true,
                    mod_dir: mod_dir.to_string_lossy().into_owned(),
                    mounted_vpks: vec![mod_dir
                        .join("pak01_dir.vpk")
                        .to_string_lossy()
                        .into_owned()],
                    ..Default::default()
                }),
                apply_results: Mutex::new(VecDeque::new()),
                apply_calls: Mutex::new(0),
            }
        }

        fn push_apply_result(&self, res: Result<(), CoreError>) {
            self.apply_results.lock().unwrap().push_back(res);
        }

        fn take_apply_calls(&self) -> usize {
            std::mem::replace(&mut *self.apply_calls.lock().unwrap(), 0)
        }
    }

    impl crate::game::GameHookBridge for FailingApplyBridge {
        fn is_hook_dll_staged(&self) -> bool {
            true
        }

        fn probe_process(&self) -> DiscoveredGameProcess {
            let snap = self.snapshot.lock().unwrap();
            let exe = Path::new(&snap.mod_dir)
                .parent()
                .map(|root| root.join("left4dead2.exe").to_string_lossy().into_owned());
            DiscoveredGameProcess::InsecureInstance {
                pid: snap.pid,
                exe_path: exe,
                engine_ready: true,
            }
        }

        fn ensure_attached(&self, _pid: u32) -> Result<HookRuntimeSnapshot, CoreError> {
            Ok(self.snapshot.lock().unwrap().clone())
        }

        fn query_attached(&self, pid: u32) -> Option<HookRuntimeSnapshot> {
            let snap = self.snapshot.lock().unwrap();
            (snap.pid == pid).then(|| snap.clone())
        }

        fn hook_is_present(&self, pid: u32) -> bool {
            self.snapshot.lock().unwrap().pid == pid
        }

        fn unmount_vpks(
            &self,
            _pid: u32,
            _paths: &[String],
            _expected_map: &HotplugMapState,
        ) -> Result<(Vec<String>, HookRuntimeSnapshot), CoreError> {
            Ok((Vec::new(), self.snapshot.lock().unwrap().clone()))
        }

        fn apply_hotplug(
            &self,
            _pid: u32,
            _unmount_vpks: &[String],
            mount_vpks: &[String],
            _desired_enabled_addon_vpks: &[String],
            _hints: &HotplugReloadHints,
            _options: &HotplugApplyOptions,
        ) -> Result<(HotplugSyncReport, HookRuntimeSnapshot), CoreError> {
            *self.apply_calls.lock().unwrap() += 1;
            if let Some(Err(err)) = self.apply_results.lock().unwrap().pop_front() {
                return Err(err);
            }
            let mut snap = self.snapshot.lock().unwrap();
            for m in mount_vpks {
                if !snap.mounted_vpks.iter().any(|p| p == m) {
                    snap.mounted_vpks.insert(0, m.clone());
                }
            }
            let report = HotplugSyncReport {
                applied: true,
                phase: snap.session_phase(),
                mounted_vpks: mount_vpks.to_vec(),
                ..Default::default()
            };
            Ok((report, snap.clone()))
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
            Err(CoreError::Unsupported("not implemented".into()))
        }

        fn launch_via_steam(
            &self,
            _steam_exe: &Path,
            _extra_args: &[String],
        ) -> Result<(), CoreError> {
            Err(CoreError::Unsupported("not implemented".into()))
        }
    }

    fn make_unit_engine(
        root: &Path,
        cfg: AppConfig,
        hook: Arc<dyn crate::game::GameHookBridge>,
        events: Arc<TestEvents>,
    ) -> L4aEngine {
        let paths = crate::AppPaths::from_runtime_dir(root.join("runtime"));
        let db = Arc::new(crate::db::LocalDb::open(&paths.db_path).unwrap());
        let mirror = Arc::new(crate::mirror::MirrorRouter::empty());
        let steam = Arc::new(crate::steam::MockSteamBridge::new(false));
        let resolver = Arc::new(crate::workshop::WorkshopResolver::new(
            vec![Arc::new(crate::workshop::SteamBridgeProvider::new(
                steam.clone(),
            ))],
            crate::workshop::SourceRoutingPolicy::default(),
        ));
        L4aEngine::with_dependencies_and_game_hook(
            paths, db, cfg, mirror, steam, resolver, hook, events,
        )
        .unwrap()
    }

    #[test]
    fn c2_transient_apply_failure_queues_deferred_sync_and_recovers_on_retry() {
        let dir = tempfile::tempdir().unwrap();
        let game_root = dir.path().join("Left 4 Dead 2");
        let mod_dir = game_root.join("left4dead2");
        let addons = mod_dir.join("addons");
        let workshop = addons.join("workshop");
        std::fs::create_dir_all(&workshop).unwrap();
        std::fs::write(game_root.join("left4dead2.exe"), b"MZ").unwrap();
        std::fs::write(mod_dir.join("pak01_dir.vpk"), b"PAK01").unwrap();
        std::fs::write(mod_dir.join("addonlist.txt"), "\"AddonList\"\n{\n}\n").unwrap();
        l4a_vpk::write_vpk(
            addons.join("skin.vpk.disabled"),
            &[l4a_vpk::VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: br#""AddonInfo" { "addontitle" "Deferred Skin" }"#.to_vec(),
            }],
        )
        .unwrap();

        let cfg = AppConfig {
            loading_dir: addons.to_string_lossy().into_owned(),
            workshop_dir: workshop.to_string_lossy().into_owned(),
            enable_hotplug: true,
            enable_live_hotplug: true,
            ..Default::default()
        };
        let pid = 4242;
        let bridge = Arc::new(FailingApplyBridge::new(pid, &mod_dir));
        bridge.push_apply_result(Err(CoreError::Conflict(HOOK_TIMEOUT.into())));
        let events = Arc::new(TestEvents::default());
        let engine = make_unit_engine(dir.path(), cfg, bridge.clone(), events.clone());

        let snap = engine.scan().unwrap();
        let skin_id = snap
            .addons
            .iter()
            .find(|a| a.title == "Deferred Skin")
            .unwrap()
            .id
            .clone();

        engine
            .toggle_addons(std::slice::from_ref(&skin_id), true, false)
            .unwrap();
        assert!(engine.deferred_hotplug.lock().unwrap().is_some());
        assert!(events.drain().iter().any(|ev| matches!(
            ev,
            CoreEvent::AddonHotplugApplied { report }
                if report.warnings.iter().any(|w| w == HOTPLUG_SYNC_QUEUED)
        )));

        let ready_status = GameInstanceStatus {
            state: GameInstanceState::HookReady,
            pid: Some(pid),
            ..Default::default()
        };
        engine.retry_deferred_hotplug(&ready_status);
        assert!(engine.deferred_hotplug.lock().unwrap().is_none());
        assert!(bridge.take_apply_calls() >= 2);
    }

    #[test]
    fn c3_non_utf8_addonlist_pauses_retry_until_changed_and_transient_error_retains_restore() {
        let dir = tempfile::tempdir().unwrap();
        let game_root = dir.path().join("Left 4 Dead 2");
        let mod_dir = game_root.join("left4dead2");
        let addons = mod_dir.join("addons");
        let workshop = addons.join("workshop");
        std::fs::create_dir_all(&workshop).unwrap();
        std::fs::write(game_root.join("left4dead2.exe"), b"MZ").unwrap();
        std::fs::write(mod_dir.join("pak01_dir.vpk"), b"PAK01").unwrap();
        let addonlist_path = mod_dir.join("addonlist.txt");
        std::fs::write(&addonlist_path, b"\xff\xfe").unwrap();

        let skin_path = addons.join("skin.vpk");
        l4a_vpk::write_vpk(
            &skin_path,
            &[l4a_vpk::VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: br#""AddonInfo" { "addontitle" "Recoverable Skin" }"#.to_vec(),
            }],
        )
        .unwrap();

        let cfg = AppConfig {
            loading_dir: addons.to_string_lossy().into_owned(),
            workshop_dir: workshop.to_string_lossy().into_owned(),
            enable_hotplug: true,
            enable_live_hotplug: true,
            ..Default::default()
        };
        let pid = 5151;
        let bridge = Arc::new(FailingApplyBridge::new(pid, &mod_dir));
        let events = Arc::new(TestEvents::default());
        let engine = make_unit_engine(dir.path(), cfg.clone(), bridge.clone(), events.clone());

        let skin_str = skin_path.to_string_lossy().into_owned();
        // Part A: `sync_hints` hitting non-UTF8 `addonlist.txt` pauses on `(len, mtime)` with 0 apply calls.
        engine.defer_hotplug(
            &cfg,
            Some(DeferredLiveHotplug::sync(
                pid,
                HotplugReloadHints {
                    has_materials: true,
                    ..Default::default()
                },
            )),
            None,
        );

        let ready_status = GameInstanceStatus {
            state: GameInstanceState::HookReady,
            pid: Some(pid),
            ..Default::default()
        };

        // 1st retry hits non-UTF8 `addonlist.txt`: pauses on `(len, mtime)` and emits 1 warning.
        engine.retry_deferred_hotplug(&ready_status);
        assert_eq!(bridge.take_apply_calls(), 0);
        assert!(events.drain().iter().any(|ev| matches!(
            ev,
            CoreEvent::AddonHotplugApplied { report }
                if report.warnings.iter().any(|w| w == ADDONLIST_SYNC_FAILED)
        )));

        // 2nd immediate retry sees unchanged invalid `addonlist.txt` and short-circuits cleanly.
        engine.retry_deferred_hotplug(&ready_status);
        assert!(events.drain().is_empty());

        // Fix `addonlist.txt` with valid UTF-8 -> queued sync unpauses and converges.
        std::fs::write(
            &addonlist_path,
            "\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n",
        )
        .unwrap();
        engine.retry_deferred_hotplug(&ready_status);
        assert_eq!(bridge.take_apply_calls(), 1);
        assert!(engine.deferred_hotplug.lock().unwrap().is_none());

        // Part B: transient `TimedOut` failure on `restore_vpks` retains `VpkRestore` with backoff.
        let mut restores = VecDeque::new();
        restores.push_back(VpkRestore {
            paths: vec![skin_str.clone()],
            previous_head: Vec::new(),
            previous_desired: vec![skin_str.clone()],
            previous_enabled: vec![skin_str],
        });
        engine.defer_hotplug(
            &cfg,
            Some(DeferredLiveHotplug {
                pid,
                sync_hints: None,
                restores,
            }),
            None,
        );
        bridge.push_apply_result(Err(CoreError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "pipe timeout",
        ))));
        engine.retry_deferred_hotplug(&ready_status);
        assert_eq!(bridge.take_apply_calls(), 1);
        {
            let guard = engine.deferred_hotplug.lock().unwrap();
            let pending = guard
                .as_ref()
                .expect("restore must remain queued on TimedOut");
            assert_eq!(pending.live.as_ref().unwrap().restores.len(), 1);
            assert!(pending.next_retry_at.is_some());
            assert_eq!(pending.backoff_secs, 2);
        }

        // Clear backoff deadline and confirm restore converges on the subsequent retry.
        engine
            .deferred_hotplug
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .next_retry_at = None;
        engine.retry_deferred_hotplug(&ready_status);
        assert_eq!(bridge.take_apply_calls(), 1);
        assert!(engine.deferred_hotplug.lock().unwrap().is_none());
    }
}
