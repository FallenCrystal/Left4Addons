use super::L4aEngine;
use crate::error::CoreError;
use crate::game::{
    collect_managed_vpk_dir_prefixes, normalize_lock_vpk_path, DiscoveredGameProcess,
    StartupLockedSet,
};
use crate::ops::addon_path;
use l4a_protocol::{
    head_mounted_vpks, normalize_win_vpk_path, strip_win_dir_prefix, win_vpk_match_key,
    win_vpk_paths_eq, AddonId, AddonSummary, AppConfig, CoreEvent, FileRole, GameInstanceStatus,
    HookRuntimeSnapshot, HotplugReloadHints, HotplugSyncReport, InstallState, IssueId,
    LaunchGameRequest,
};
use l4a_steam::resolve_l4d2_game_paths;
use l4a_vpk::{
    inspect_vpk_mount_scope, inspect_vpk_reload_hints, is_official_valve_map,
    normalize_addonlist_key, plan_in_game_vpk_mounts_with_policy, vpk_backs_active_custom_map,
    AddonListFile, ServerAddonPolicy,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const WARNING_SELECTIVE_CAMPAIGN_DEFERRED: &str = "game.warnings.selectiveCampaignDeferred";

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
    pub extra_paths: Vec<PathBuf>,
    pub include_workshop_dummies: bool,
}

struct PreparedHotplugTx {
    active_pid: Option<u32>,
    unhooked_running: bool,
    pre_enabled_vpks: Vec<String>,
    pre_unmounted_candidates: Vec<String>,
    pre_hints: HotplugReloadHints,
}

fn paths_eq(a: &str, b: &str) -> bool {
    win_vpk_paths_eq(a, b)
}

/// Resolves NTFS junction / symlink equivalence between a configured directory (`cfg.loading_dir` /
/// `cfg.workshop_dir`) and L4D2's `<mod_dir>\addons` so VPK paths match across junctions.
fn expand_engine_path_aliases(paths: &[String], cfg: &AppConfig, mod_dir: &str) -> Vec<String> {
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
    touched_addons: &[(AddonSummary, Vec<String>)],
) -> Result<(), CoreError> {
    let current_map = current_map.trim();
    if current_map.is_empty() || is_official_valve_map(current_map) {
        return Ok(());
    }

    let make_err = |title: &str| -> CoreError {
        let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"\"".to_string());
        let map_json = serde_json::to_string(current_map).unwrap_or_else(|_| "\"\"".to_string());
        CoreError::Conflict(format!(
            r#"i18n:game.errors.activeMapUnload:{{"title":{title_json},"map":{map_json}}}"#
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

    if let Ok(rows) = db.list_physical_files() {
        for row in rows {
            if row.record.enabled {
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

    pub async fn launch_game(
        &self,
        request: LaunchGameRequest,
    ) -> Result<GameInstanceStatus, CoreError> {
        // Release AppID 550 Steamworks session first so Steam does not complain L4D2 is already running.
        self.steam_bridge.shutdown().await;
        let cfg = self.config();
        let startup_set = self.capture_startup_locked_set(&cfg);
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
        let db = self.db.clone();
        let manager = self.game_manager.clone();
        tokio::task::spawn_blocking(move || {
            let cfg_cap = cfg.clone();
            manager.detach_manual_with_capture(&cfg, move || {
                collect_startup_locked_set_from_db(&db, &cfg_cap)
            })
        })
        .await
        .map_err(|err| CoreError::Io(std::io::Error::other(err)))?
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
            extra_paths: Vec::new(),
            include_workshop_dummies: true,
        }
    }

    pub(super) fn target_for_addons_primary_only(
        &self,
        addon_ids: &[AddonId],
    ) -> VpkMutationTarget {
        VpkMutationTarget {
            addon_ids: addon_ids.to_vec(),
            extra_paths: Vec::new(),
            include_workshop_dummies: false,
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
            extra_paths: Vec::new(),
            include_workshop_dummies: false,
        }
    }

    pub(super) fn target_for_issues(&self, issue_ids: &[IssueId]) -> VpkMutationTarget {
        let mut target = VpkMutationTarget {
            include_workshop_dummies: true,
            ..VpkMutationTarget::default()
        };
        let Ok(issues) = self.db.list_open_reconcile_issues() else {
            return target;
        };
        for issue in issues {
            if issue_ids.iter().any(|id| id == &issue.id) {
                if let Some(addon_id) = issue.addon_id {
                    target.addon_ids.push(addon_id);
                }
                if let Some(lp) = issue.loading_path {
                    target.extra_paths.push(PathBuf::from(lp));
                }
                if let Some(wp) = issue.workshop_path {
                    target.extra_paths.push(PathBuf::from(wp));
                }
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
        self.run_with_vpk_hotplug_if(cfg, target, mutate_fn, |_| true)
    }

    pub(super) fn run_with_vpk_hotplug_if<T>(
        &self,
        cfg: &AppConfig,
        target: VpkMutationTarget,
        mutate_fn: impl FnOnce() -> Result<T, CoreError>,
        did_mutate: impl FnOnce(&T) -> bool,
    ) -> Result<T, CoreError> {
        let prepared = self.prepare_vpk_hotplug(cfg, &target)?;

        match mutate_fn() {
            Ok(value) => {
                if did_mutate(&value) {
                    self.commit_vpk_hotplug(cfg, prepared);
                } else {
                    self.rollback_vpk_hotplug(cfg, &prepared);
                }
                Ok(value)
            }
            Err(err) => {
                self.rollback_vpk_hotplug(cfg, &prepared);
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

        let mut candidate_vpks = Vec::new();
        let mut touched_addons: Vec<(AddonSummary, Vec<String>)> = Vec::new();

        for id in &target.addon_ids {
            if let Some(addon) = addons.get(id) {
                let mut addon_paths = Vec::new();
                if let Ok(path) = addon_path(cfg, addon) {
                    let path_str = path.to_string_lossy().into_owned();
                    addon_paths.push(path_str.clone());
                    if is_enabled_vpk_path(path) {
                        push_unique_path(&mut candidate_vpks, path_str);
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
                            push_unique_path(&mut candidate_vpks, ws_str);
                        }
                    }
                }
                touched_addons.push((addon.clone(), addon_paths));
            }
        }

        for extra in &target.extra_paths {
            if is_enabled_vpk_path(extra) {
                let extra_str = extra.to_string_lossy().into_owned();
                push_unique_path(&mut candidate_vpks, extra_str.clone());
                for addon in addons.values() {
                    if addon
                        .current_path
                        .as_deref()
                        .is_some_and(|cp| paths_eq(cp, &extra_str))
                    {
                        touched_addons.push((addon.clone(), vec![extra_str.clone()]));
                    }
                }
            }
        }

        let discovered = self.game_manager.bridge().probe_running_only();
        if let Some(pid) = discovered.pid() {
            self.game_manager
                .ensure_startup_lock_for_process(Some(pid), || {
                    self.capture_startup_locked_set(cfg)
                });
        }
        let is_game_running = discovered.pid().is_some() || self.game_manager.is_launching();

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

        // While the game is running without an active Hotplug hook, block disabling or mutating
        // VPKs that were already enabled when the game started (including startup-enabled Dummy
        // files in `workshop/` belonging to disabled `loading/` addons).
        if unhooked_running {
            for (addon, addon_paths) in &touched_addons {
                if addon.enabled && self.game_manager.is_startup_locked(&addon.id, addon_paths) {
                    return Err(CoreError::Conflict(
                        "game.errors.unhookedStartupVpkLocked".into(),
                    ));
                }
            }
            let dummy_id = AddonId(String::new());
            if !candidate_vpks.is_empty()
                && self
                    .game_manager
                    .is_startup_locked(&dummy_id, &candidate_vpks)
            {
                return Err(CoreError::Conflict(
                    "game.errors.unhookedStartupVpkLocked".into(),
                ));
            }
            for extra in &target.extra_paths {
                if is_enabled_vpk_path(extra) {
                    let extra_str = extra.to_string_lossy().into_owned();
                    if self
                        .game_manager
                        .is_startup_locked(&dummy_id, std::slice::from_ref(&extra_str))
                    {
                        return Err(CoreError::Conflict(
                            "game.errors.unhookedStartupVpkLocked".into(),
                        ));
                    }
                }
            }
        }

        let mut active_pid = None;
        let mut pre_unmounted_candidates = Vec::new();
        let mut pre_hints = HotplugReloadHints::default();

        if let Some((pid, snapshot)) = active_session {
            // In-game safety gate: forbid unloading the custom map BSP / companion VPK currently running
            // (never falsely blocking Mutation packs on official Valve maps `c1m1`..`c14m2`).
            if snapshot.is_connected && !snapshot.level_name_short.trim().is_empty() {
                check_active_custom_map_unload_conflict(
                    &snapshot.level_name_short,
                    &candidate_vpks,
                    &pre_enabled_vpks,
                    &addons,
                    &touched_addons,
                )?;
            }

            let head_mounted = head_mounted_vpks(&snapshot.mounted_vpks);
            for path_str in &candidate_vpks {
                if !snapshot.is_connected
                    || path_in_list_with_junctions(head_mounted, path_str, cfg, &snapshot.mod_dir)
                {
                    if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                        pre_hints.merge(&hints);
                    }
                }
            }

            active_pid = Some(pid);
            if !candidate_vpks.is_empty() {
                let unmount_requests =
                    expand_engine_path_aliases(&candidate_vpks, cfg, &snapshot.mod_dir);
                let _mutation_guard = self.game_manager.enter_mutation_rpc();
                match self
                    .game_manager
                    .bridge()
                    .unmount_vpks(pid, &unmount_requests)
                {
                    Ok((actually_unmounted, updated_snap)) => {
                        self.game_manager.update_from_snapshot(cfg, &updated_snap);
                        pre_unmounted_candidates = actually_unmounted;
                    }
                    Err(err) => {
                        tracing::warn!(
                            pid,
                            error = %err,
                            "Failed to pre-unmount VPKs via game hook; proceeding with disk operation"
                        );
                    }
                }
            }
        } else {
            for path_str in &candidate_vpks {
                if let Ok(hints) = inspect_vpk_reload_hints(Path::new(path_str)) {
                    pre_hints.merge(&hints);
                }
            }
        }

        Ok(PreparedHotplugTx {
            active_pid,
            unhooked_running,
            pre_enabled_vpks,
            pre_unmounted_candidates,
            pre_hints,
        })
    }

    fn commit_vpk_hotplug(&self, cfg: &AppConfig, prepared: PreparedHotplugTx) {
        let maybe_snap = prepared
            .active_pid
            .and_then(|pid| self.game_manager.snapshot_for_active_pid(pid));
        let fallback_head = maybe_snap
            .as_ref()
            .map(|s| head_mounted_vpks(&s.mounted_vpks))
            .unwrap_or(&[]);

        let Ok(post_enabled_vpks) = self.collect_enabled_real_vpks_ordered(cfg, fallback_head)
        else {
            return;
        };
        let all_enabled_disk_vpks = self
            .collect_all_enabled_disk_vpks_ordered(cfg, fallback_head)
            .unwrap_or_else(|_| post_enabled_vpks.clone());

        let mut unmounted_vpks: Vec<String> = prepared
            .pre_enabled_vpks
            .iter()
            .filter(|pre| !path_in_list(&post_enabled_vpks, pre))
            .cloned()
            .collect();

        let mounted_vpks: Vec<String> = post_enabled_vpks
            .iter()
            .filter(|post| {
                !path_in_list(&prepared.pre_enabled_vpks, post)
                    || path_in_list(&prepared.pre_unmounted_candidates, post)
            })
            .cloned()
            .collect();

        if unmounted_vpks.is_empty() && mounted_vpks.is_empty() {
            return;
        }

        if let Some(pid) = prepared.active_pid.filter(|_| maybe_snap.is_some()) {
            let mut effective_mounts = mounted_vpks.clone();
            let mut deferred_selective_vpks = Vec::new();
            let mut deferred_restricted_vpks = Vec::new();
            let mut evicted_restricted_vpks = Vec::new();

            if let Some(ref snap) = maybe_snap {
                let mut activated = mounted_vpks.clone();
                let active_in_engine = if snap.is_connected {
                    head_mounted_vpks(&snap.mounted_vpks)
                } else {
                    snap.mounted_vpks.as_slice()
                };
                for m in active_in_engine {
                    push_unique_path(&mut activated, m.clone());
                }
                // Keep `addonlist.txt` reconciled on disk during hotplug while preserving `"0"` on
                // any untouched VPKs the player disabled inside L4D2's Add-ons menu.
                sync_addonlist_file(cfg, &all_enabled_disk_vpks, &activated, false);
                if snap.is_connected {
                    let plan = plan_in_game_vpk_mounts_with_policy(
                        &mounted_vpks,
                        &post_enabled_vpks,
                        &snap.mounted_vpks,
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
            }

            let mut merged_hints = prepared.pre_hints;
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

            let _mutation_guard = self.game_manager.enter_mutation_rpc();
            match self.game_manager.bridge().apply_hotplug(
                pid,
                &unmounted_vpks,
                &effective_mounts,
                &post_enabled_vpks,
                &merged_hints,
            ) {
                Ok((mut report, updated_snap)) => {
                    if let Some(ref snap) = maybe_snap {
                        if !deferred_restricted_vpks.is_empty()
                            || !evicted_restricted_vpks.is_empty()
                        {
                            let warn = format_server_restriction_warning(snap);
                            if !warn.is_empty() && !report.warnings.iter().any(|w| w == &warn) {
                                report.warnings.insert(0, warn);
                            }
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
                Err(err) => {
                    tracing::warn!(pid, error = %err, "Failed to apply post-mutation VPK hotplug");
                    let _ = self
                        .game_manager
                        .refresh_status_with_capture(cfg, || self.capture_startup_locked_set(cfg));
                }
            }
        } else if cfg.enable_hotplug && !prepared.unhooked_running {
            sync_addonlist_file(cfg, &all_enabled_disk_vpks, &mounted_vpks, true);
        }
    }

    fn rollback_vpk_hotplug(&self, cfg: &AppConfig, prepared: &PreparedHotplugTx) {
        let Some(pid) = prepared.active_pid else {
            return;
        };
        if prepared.pre_unmounted_candidates.is_empty() {
            return;
        }
        let maybe_snap = self.game_manager.snapshot_for_active_pid(pid);
        let fallback_head = maybe_snap
            .as_ref()
            .map(|s| {
                if s.is_connected {
                    head_mounted_vpks(&s.mounted_vpks)
                } else {
                    s.mounted_vpks.as_slice()
                }
            })
            .unwrap_or(&[]);
        let desired = self
            .collect_enabled_real_vpks_ordered(cfg, fallback_head)
            .unwrap_or_else(|_| prepared.pre_enabled_vpks.clone());
        let mut still_on_disk: Vec<String> = prepared
            .pre_unmounted_candidates
            .iter()
            .filter(|p| {
                let mod_dir = maybe_snap
                    .as_ref()
                    .map(|s| s.mod_dir.as_str())
                    .unwrap_or("");
                path_in_list_with_junctions(&desired, p, cfg, mod_dir)
                    && is_enabled_vpk_path(Path::new(p))
            })
            .cloned()
            .collect();
        if let Some(ref snap) = maybe_snap {
            if snap.is_connected {
                still_on_disk = plan_in_game_vpk_mounts_with_policy(
                    &still_on_disk,
                    &desired,
                    &snap.mounted_vpks,
                    &snap.level_name_short,
                    false,
                    policy_from_snapshot(snap),
                )
                .mount_vpks;
            }
        }
        if still_on_disk.is_empty() {
            return;
        }
        let _mutation_guard = self.game_manager.enter_mutation_rpc();
        if let Ok((_, snap)) = self.game_manager.bridge().apply_hotplug(
            pid,
            &[],
            &still_on_disk,
            &desired,
            &HotplugReloadHints::default(),
        ) {
            self.game_manager.update_from_snapshot(cfg, &snap);
        }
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
            .filter(|r| r.record.enabled)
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
        if let Ok(content) = std::fs::read_to_string(&addonlist_path) {
            let parsed = AddonListFile::parse(&content);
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

fn sync_addonlist_file(
    cfg: &AppConfig,
    on_disk_full_paths: &[String],
    activated_full_paths: &[String],
    require_existing_file: bool,
) {
    let Some((addonlist_path, addons_dir)) = resolve_addonlist_context(cfg, require_existing_file)
    else {
        return;
    };
    let addons_prefix = normalize_win_vpk_path(&addons_dir.to_string_lossy());
    let loading_prefix = normalize_win_vpk_path(&cfg.loading_dir);
    let workshop_prefix = normalize_win_vpk_path(&cfg.workshop_dir);

    let to_rel = |list: &[String]| -> Vec<String> {
        let mut out = Vec::with_capacity(list.len());
        for full in list {
            let rel =
                relative_addonlist_key(full, &addons_prefix, &loading_prefix, &workshop_prefix);
            if !rel.is_empty() {
                out.push(rel);
            }
        }
        out
    };

    let rel_on_disk = to_rel(on_disk_full_paths);
    let rel_activated = to_rel(activated_full_paths);

    if let Err(err) =
        AddonListFile::sync_file_selective(&addonlist_path, &rel_on_disk, &rel_activated)
    {
        tracing::warn!(
            path = %addonlist_path.display(),
            error = %err,
            "Failed to sync addonlist.txt"
        );
    }
}

struct GameSyncCtx {
    db: std::sync::Arc<crate::db::LocalDb>,
    config: AppConfig,
    game_manager: std::sync::Arc<crate::game::GameInstanceManager>,
    events: std::sync::Arc<dyn super::EventSink>,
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

        let active_mounted = if snapshot.is_connected {
            head_mounted_vpks(&snapshot.mounted_vpks)
        } else {
            snapshot.mounted_vpks.as_slice()
        };

        let all_physical = self.db.list_physical_files()?;
        let mut all_enabled_disk_vpks: Vec<String> = all_physical
            .iter()
            .filter(|r| r.record.enabled)
            .map(|r| r.record.path.clone())
            .collect();
        order_vpks_by_addonlist(&self.config, &mut all_enabled_disk_vpks, active_mounted);

        let mut post_enabled_vpks: Vec<String> = all_physical
            .into_iter()
            .filter(|r| r.record.enabled && r.record.role == FileRole::RealAddon)
            .map(|r| r.record.path)
            .collect();
        order_vpks_by_addonlist(&self.config, &mut post_enabled_vpks, active_mounted);

        let activated_for_sync: Vec<String> = if force_full_reload {
            post_enabled_vpks.clone()
        } else {
            active_mounted.to_vec()
        };
        sync_addonlist_file(
            &self.config,
            &all_enabled_disk_vpks,
            &activated_for_sync,
            false,
        );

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
                        &post_enabled_vpks,
                        mounted,
                        &self.config,
                        &snapshot.mod_dir,
                    )
            })
            .cloned()
            .collect();

        if snapshot.is_connected
            && !snapshot.level_name_short.trim().is_empty()
            && !to_unmount.is_empty()
        {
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

        let raw_to_mount: Vec<String> = if force_full_reload {
            post_enabled_vpks.clone()
        } else {
            post_enabled_vpks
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
            let plan = plan_in_game_vpk_mounts_with_policy(
                &raw_to_mount,
                &post_enabled_vpks,
                &snapshot.mounted_vpks,
                &snapshot.level_name_short,
                force_full_reload,
                policy_from_snapshot(&snapshot),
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
            raw_to_mount
        };

        let mut hints = if force_full_reload && !snapshot.addons_restricted_by_server() {
            HotplugReloadHints::full()
        } else {
            HotplugReloadHints::default()
        };
        for p in &to_mount {
            if let Ok(file_hints) = inspect_vpk_reload_hints(Path::new(p)) {
                hints.merge(&file_hints);
            }
        }
        for p in &to_unmount {
            if snapshot.is_connected && !path_in_list(active_mounted, p) {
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

        let (mut report, updated_snapshot) = {
            let _mutation_guard = self.game_manager.enter_mutation_rpc();
            self.game_manager.bridge().apply_hotplug(
                pid,
                &to_unmount,
                &to_mount,
                &post_enabled_vpks,
                &hints,
            )?
        };
        if snapshot.addons_restricted_by_server()
            && (!deferred_restricted_vpks.is_empty()
                || !evicted_restricted_vpks.is_empty()
                || force_full_reload)
        {
            let warn = format_server_restriction_warning(&snapshot);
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
