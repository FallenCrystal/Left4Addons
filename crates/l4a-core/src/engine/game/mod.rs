mod addonlist;
mod hotplug_tx;
mod load_order;
mod paths_and_locks;

#[cfg(test)]
mod tests;

pub(super) use hotplug_tx::{DeferredHotplug, VpkMutationTarget};
pub(super) use paths_and_locks::enrich_secured_batch_report;

use self::addonlist::{reconcile_addonlist, write_addonlist};
use self::load_order::{collect_ordered_vpk_inventory_from_db, compute_reordered_vpks};
use self::paths_and_locks::{
    check_active_custom_map_unload_conflict, collect_startup_locked_set_from_db,
    expand_engine_path_aliases, path_in_list_with_junctions, push_unique_path,
};
use super::L4aEngine;
use crate::error::CoreError;
use crate::game::{collect_managed_vpk_dir_prefixes, StartupLockedSet};
use l4a_protocol::{
    head_mounted_vpks, normalize_win_vpk_path, strip_win_dir_prefix, win_vpk_match_key, AddonId,
    AddonSummary, AppConfig, CoreEvent, GameInstanceStatus, HookRuntimeSnapshot,
    HotplugApplyOptions, HotplugMapState, HotplugReloadHints, HotplugSyncReport, InstallState,
    IssueId, LaunchGameRequest, ReconcileAction,
};
use l4a_vpk::{
    inspect_hotplug_vpk_scopes, inspect_vpk_reload_hints, plan_in_game_vpk_mounts_with_policy,
    InGameVpkMountPlan, ServerAddonPolicy,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(super) const WARNING_SELECTIVE_CAMPAIGN_DEFERRED: &str =
    "game.warnings.selectiveCampaignDeferred";
pub(super) const ADDONLIST_SYNC_FAILED: &str = "game.errors.addonlistSyncFailed";
pub(super) const STARTUP_VPK_LOCKED: &str = "game.errors.unhookedStartupVpkLocked";
pub(super) const HOTPLUG_MAP_CHANGED: &str = "game.errors.mapChangedDuringHotplug";
pub(super) const HOOK_TIMEOUT: &str = "game.errors.hookTimeout";
pub(super) const HOTPLUG_SYNC_QUEUED: &str = "game.warnings.hotplugSyncQueued";
pub(super) const ACTIVE_CUSTOM_MAP_UNLOAD: &str = "i18n:game.errors.activeMapUnload:";

pub(super) fn has_active_map(snapshot: &HookRuntimeSnapshot) -> bool {
    snapshot.is_in_game && !snapshot.level_name_short.trim().is_empty()
}

pub(super) fn merge_reload_hints(hints: &mut HotplugReloadHints, paths: &[String]) {
    for path in paths {
        if let Ok(file_hints) = inspect_vpk_reload_hints(Path::new(path)) {
            hints.merge(&file_hints);
        }
    }
}

pub(super) fn collect_reload_hints(paths: &[String]) -> HotplugReloadHints {
    let mut hints = HotplugReloadHints::default();
    merge_reload_hints(&mut hints, paths);
    hints
}

pub(super) fn plan_hotplug_mounts(
    cfg: &AppConfig,
    snap: &HookRuntimeSnapshot,
    candidates: &[String],
    on_disk: &[String],
    scope_mounted_base: &[String],
    evict_stray_campaigns: bool,
) -> InGameVpkMountPlan {
    if !snap.is_connected {
        return InGameVpkMountPlan {
            mount_vpks: candidates.to_vec(),
            ..Default::default()
        };
    }
    let scope_mounted = expand_engine_path_aliases(scope_mounted_base, cfg, &snap.mod_dir);
    plan_in_game_vpk_mounts_with_policy(
        candidates,
        on_disk,
        &scope_mounted,
        &snap.level_name_short,
        evict_stray_campaigns,
        policy_from_snapshot(snap),
    )
}

pub(super) struct HotplugApplySpec<'a> {
    pub(super) pid: u32,
    pub(super) unmounts: &'a [String],
    pub(super) mounts: &'a [String],
    pub(super) scope_candidates: &'a [String],
    pub(super) desired: &'a [String],
    pub(super) on_disk: &'a [String],
    pub(super) hints: &'a HotplugReloadHints,
    pub(super) pre_unmount_applied: bool,
    pub(super) temporary_restore: bool,
    pub(super) restricted_warning: bool,
    pub(super) selective_warning: bool,
}

pub(super) fn apply_hotplug_and_update(
    game_manager: &crate::game::GameInstanceManager,
    cfg: &AppConfig,
    snap: &HookRuntimeSnapshot,
    spec: &HotplugApplySpec<'_>,
) -> Result<HotplugSyncReport, CoreError> {
    let options = HotplugApplyOptions {
        pre_unmount_applied: spec.pre_unmount_applied,
        temporary_restore: spec.temporary_restore,
        ..hotplug_apply_options(
            cfg,
            snap,
            spec.unmounts,
            spec.scope_candidates,
            spec.desired,
            spec.on_disk,
        )
    };
    let (mut report, updated_snap) = {
        let _mutation_guard = game_manager.enter_mutation_rpc();
        game_manager.bridge().apply_hotplug(
            spec.pid,
            spec.unmounts,
            spec.mounts,
            spec.desired,
            spec.hints,
            &options,
        )?
    };
    append_in_game_policy_warnings(
        &mut report.warnings,
        snap,
        spec.restricted_warning,
        spec.selective_warning,
    );
    game_manager.update_from_snapshot(cfg, &updated_snap);
    Ok(report)
}

pub(super) fn hotplug_apply_options(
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

fn append_in_game_policy_warnings(
    warnings: &mut Vec<String>,
    snap: &HookRuntimeSnapshot,
    restricted: bool,
    selective_deferred: bool,
) {
    if restricted {
        let warn = format_server_restriction_warning(snap);
        if !warn.is_empty() && !warnings.iter().any(|w| w == &warn) {
            warnings.insert(0, warn);
        }
    }
    if selective_deferred
        && !warnings
            .iter()
            .any(|w| w == WARNING_SELECTIVE_CAMPAIGN_DEFERRED)
    {
        warnings.push(WARNING_SELECTIVE_CAMPAIGN_DEFERRED.to_string());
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

    pub(super) fn probe_hotplug_session(
        &self,
        cfg: &AppConfig,
        ensure_startup_lock: bool,
        error_context: &str,
    ) -> (Option<(u32, HookRuntimeSnapshot)>, bool) {
        let discovered = self.game_manager.bridge().probe_running_only();
        let game_pid = discovered.pid().filter(|_| {
            self.game_manager
                .process_uses_managed_addons(cfg, &discovered)
        });
        if ensure_startup_lock && game_pid.is_some() {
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
                    tracing::warn!(error = %err, "{error_context}");
                    None
                }
            }
        } else {
            self.game_manager.attached_hook_session_only(cfg)
        };
        let unhooked_running = is_game_running && active_session.is_none();
        (active_session, unhooked_running)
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
            self.sync_addonlist_for_load_order_best_effort(&cfg);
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

    pub(in crate::engine) fn target_for_addons(&self, addon_ids: &[AddonId]) -> VpkMutationTarget {
        VpkMutationTarget {
            addon_ids: addon_ids.to_vec(),
            issue_targets: HashMap::new(),
            extra_paths: Vec::new(),
            include_workshop_dummies: true,
            report_addon_conflicts: addon_ids.len() > 1,
        }
    }

    pub(in crate::engine) fn target_for_addons_primary_only(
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

    pub(in crate::engine) fn target_for_profile(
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
        let enabled_set: HashSet<_> = profile.enabled_addon_ids.into_iter().collect();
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

    pub(in crate::engine) fn target_for_folder_plan(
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

    pub(in crate::engine) fn target_for_issues_with_actions(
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
                    | ReconcileAction::EnableWorkshopFile
                    | ReconcileAction::ImportToLoadingAndCreateDummy,
                ) => {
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

    pub(super) fn clone_game_sync_ctx(&self) -> GameSyncCtx {
        GameSyncCtx {
            db: self.db.clone(),
            config: self.config(),
            game_manager: self.game_manager.clone(),
            events: self.events.clone(),
            deferred_hotplug: self.deferred_hotplug.clone(),
        }
    }
}

pub(super) struct GameSyncCtx {
    db: Arc<crate::db::LocalDb>,
    config: AppConfig,
    game_manager: Arc<crate::game::GameInstanceManager>,
    events: Arc<dyn super::EventSink>,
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

    pub(super) fn sync_attached(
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

        let inv = collect_ordered_vpk_inventory_from_db(&self.db, &self.config, active_mounted)?;
        let all_enabled_disk_vpks = inv.enabled_disk;
        let post_enabled_vpks = inv.enabled_real;
        let dummy_vpks = inv.enabled_dummies;
        let mut desired_vpks = post_enabled_vpks.clone();
        let priority_order = (!inv.saved_load_order.is_empty())
            .then_some((post_enabled_vpks.as_slice(), dummy_vpks.as_slice()));

        let addonlist = reconcile_addonlist(
            &self.config,
            &all_enabled_disk_vpks,
            &[],
            &mut desired_vpks,
            false,
            priority_order,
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
            let mut missing_or_reordered: Vec<String> = desired_vpks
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
                .collect();
            for reordered in compute_reordered_vpks(
                active_mounted,
                &desired_vpks,
                &self.config,
                &snapshot.mod_dir,
            ) {
                push_unique_path(&mut missing_or_reordered, reordered);
            }
            missing_or_reordered
        };

        let plan = plan_hotplug_mounts(
            &self.config,
            snapshot,
            &raw_to_mount,
            &post_enabled_vpks,
            &snapshot.mounted_vpks,
            force_full_reload,
        );
        for stray in plan.stray_mounted_campaign_vpks {
            push_unique_path(&mut to_unmount, stray);
        }
        for restricted in &plan.restricted_mounted_vpks {
            push_unique_path(&mut to_unmount, restricted.clone());
        }
        let to_mount = plan.mount_vpks;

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
            let mut probes = Vec::with_capacity(to_unmount.len());
            for u in &to_unmount {
                let disabled_path = format!("{u}.disabled");
                let probe = if Path::new(u).is_file() {
                    push_unique_path(&mut check_pool, u.clone());
                    u.clone()
                } else if Path::new(&disabled_path).is_file() {
                    push_unique_path(&mut check_pool, disabled_path.clone());
                    disabled_path
                } else {
                    u.clone()
                };
                probes.push(probe);
            }
            for probe in probes {
                check_active_custom_map_unload_conflict(
                    &snapshot.level_name_short,
                    &[probe],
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
        merge_reload_hints(&mut hints, &to_mount);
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

        write_addonlist(addonlist).map_err(|err| {
            tracing::warn!(pid, error = %err, "Failed to write addonlist.txt for manual hotplug");
            CoreError::Conflict(ADDONLIST_SYNC_FAILED.into())
        })?;
        let report = apply_hotplug_and_update(
            &self.game_manager,
            &self.config,
            snapshot,
            &HotplugApplySpec {
                pid,
                unmounts: &to_unmount,
                mounts: &to_mount,
                scope_candidates: &raw_to_mount,
                desired: &desired_vpks,
                on_disk: &post_enabled_vpks,
                hints: &hints,
                pre_unmount_applied: *pre_unmount_hints != HotplugReloadHints::default(),
                temporary_restore: false,
                restricted_warning: snapshot.addons_restricted_by_server()
                    && (!plan.deferred_server_restricted_vpks.is_empty()
                        || !plan.restricted_mounted_vpks.is_empty()
                        || force_full_reload),
                selective_warning: false,
            },
        )?;
        self.events.emit(CoreEvent::AddonHotplugApplied {
            report: report.clone(),
        });
        Ok(report)
    }
}
