use super::L4aEngine;
use crate::error::CoreError;
use crate::grouping::{
    apply_profile_checked, create_manual_bundle, delete_bundle, delete_folder, delete_profile,
    execute_folder_toggle_plan, import_collection_to_folder, move_addons_to_folder, move_folder,
    plan_roll_random_folder, plan_toggle_addons_in_folder, plan_toggle_folder,
    rebuild_auto_bundles, save_folder, save_profile, set_bundle_locked, set_folder_addons,
    track_workshop_collection, untrack_workshop_collection, FolderTogglePlan,
};
use crate::ops::{
    apply_renames_checked, delete_addons_checked, move_addons_checked, preview_batch_rename,
    search_by_map_code, toggle_addons_checked,
};
use crate::reconcile::resolve_reconcile_issue;
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonFolder, AddonId, AddonOperationOutcome, AddonSummary,
    BundleId, BundleRecord, DashboardSnapshot, FolderDeletePolicy, FolderId, FolderToggleReport,
    InstallState, IssueId, LoadoutProfile, ProfileApplyReport, ProfileId, ReconcileAction,
    ReconcileBatchItem, ReconcileBatchReport, ReconcileItemResult, RenamePreviewItem,
    RenameRuleConfig, SaveFolderRequest, TaskId, TrackedCollectionRecord, WorkshopId,
};
use std::collections::{BTreeSet, HashSet};

fn batch_did_mutate(report: &AddonBatchReport) -> bool {
    report
        .items
        .iter()
        .any(|item| item.outcome == AddonOperationOutcome::Applied)
}

impl L4aEngine {
    pub fn resolve_issue(
        &self,
        issue_id: &IssueId,
        action: ReconcileAction,
    ) -> Result<DashboardSnapshot, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();
        let target = if matches!(
            action,
            ReconcileAction::Ignore | ReconcileAction::LeaveInWorkshop
        ) {
            super::game::VpkMutationTarget::default()
        } else {
            self.target_for_issues_with_actions(&[(issue_id.clone(), Some(action))])
        };
        let result = self.run_with_vpk_hotplug(&cfg, target, || {
            resolve_reconcile_issue(
                &self.db,
                &cfg,
                &self.paths.image_cache_dir,
                issue_id,
                action,
            )
        });
        if result.is_err() {
            self.refresh_after_error(&cfg);
        } else {
            self.refresh_bundles_logged();
        }
        let snapshot = result.and_then(|()| self.snapshot_locked());
        drop(workspace);
        self.emit_workspace_update();
        snapshot
    }

    pub fn resolve_issues_batch(
        &self,
        items: &[ReconcileBatchItem],
    ) -> Result<ReconcileBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();

        let mutating_items: Vec<(IssueId, Option<ReconcileAction>)> = items
            .iter()
            .filter(|i| {
                !matches!(
                    i.action,
                    ReconcileAction::Ignore | ReconcileAction::LeaveInWorkshop
                )
            })
            .map(|i| (i.issue_id.clone(), Some(i.action)))
            .collect();
        let target = self.target_for_issues_with_actions(&mutating_items);
        let (results, any_ok) = self.run_with_vpk_hotplug_issues_if(
            &cfg,
            target,
            |check| {
                let mut results = Vec::with_capacity(items.len());
                let mut any_ok = false;
                for item in items {
                    let check_res = if matches!(
                        item.action,
                        ReconcileAction::Ignore | ReconcileAction::LeaveInWorkshop
                    ) {
                        Ok(())
                    } else {
                        check(&item.issue_id)
                    };
                    let error = check_res
                        .and_then(|()| {
                            resolve_reconcile_issue(
                                &self.db,
                                &cfg,
                                &self.paths.image_cache_dir,
                                &item.issue_id,
                                item.action,
                            )
                        })
                        .err()
                        .map(|err| {
                            self.refresh_after_error(&cfg);
                            err.into()
                        });
                    if error.is_none() {
                        any_ok = true;
                    }
                    results.push(ReconcileItemResult {
                        issue_id: item.issue_id.clone(),
                        action: item.action,
                        ok: error.is_none(),
                        error,
                    });
                }
                Ok((results, any_ok))
            },
            |(_, any_ok)| *any_ok,
        )?;
        if any_ok {
            self.refresh_bundles_logged();
        }

        let snapshot = self.snapshot_locked();
        drop(workspace);
        self.emit_workspace_update();
        Ok(ReconcileBatchReport {
            items: results,
            snapshot: snapshot?,
        })
    }

    pub fn move_addons(
        &self,
        addon_ids: &[AddonId],
        target_dir_type: AddonDirType,
    ) -> Result<AddonBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();
        let target = self.target_for_addons(addon_ids);
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| {
                move_addons_checked(
                    &self.db,
                    &cfg,
                    &self.paths.image_cache_dir,
                    addon_ids,
                    target_dir_type,
                    check,
                )
            },
            batch_did_mutate,
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report);
        if report.refresh_error.is_none() {
            self.refresh_bundles_logged();
        }
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn toggle_addons(
        &self,
        addon_ids: &[AddonId],
        enabled: bool,
        allow_workshop_dir: bool,
    ) -> Result<AddonBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();
        let target = if enabled {
            super::game::VpkMutationTarget::default()
        } else {
            self.target_for_addons_primary_only(addon_ids)
        };
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| {
                toggle_addons_checked(
                    &self.db,
                    &cfg,
                    &self.paths.image_cache_dir,
                    addon_ids.iter().map(|id| (id, enabled)),
                    allow_workshop_dir,
                    check,
                )
            },
            batch_did_mutate,
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report);
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn preview_rename(
        &self,
        rules: &RenameRuleConfig,
        addon_ids: &[AddonId],
    ) -> Result<Vec<RenamePreviewItem>, CoreError> {
        let _workspace = self.lock_workspace()?;
        let mut normalized = rules.clone();
        crate::ops::normalize_rename_rules(&mut normalized);
        preview_batch_rename(&self.db, &self.config(), &normalized, addon_ids)
    }

    pub fn apply_renames(
        &self,
        renames: &[(AddonId, String)],
    ) -> Result<AddonBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();
        let rename_ids: Vec<AddonId> = renames.iter().map(|(id, _)| id.clone()).collect();
        let target = self.target_for_addons_primary_only(&rename_ids);
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| {
                apply_renames_checked(&self.db, &cfg, &self.paths.image_cache_dir, renames, check)
            },
            batch_did_mutate,
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report);
        if report.refresh_error.is_none() {
            self.refresh_bundles_logged();
        }
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn delete_addons(
        &self,
        addon_ids: &[AddonId],
        delete_disk_file: bool,
        purge_known_record: bool,
    ) -> Result<AddonBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let report = self.delete_addons_locked(addon_ids, delete_disk_file, purge_known_record)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn safe_delete_obsolete_dependency(
        &self,
        workshop_id: WorkshopId,
        delete_disk_file: bool,
        purge_known_record: bool,
    ) -> Result<AddonBatchReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let addons = self.db.list_addons()?;
        let installed: HashSet<_> = addons
            .iter()
            .filter(|addon| addon.install_state == InstallState::Installed)
            .filter_map(|addon| addon.workshop_id)
            .collect();
        let parents: BTreeSet<_> = self
            .db
            .list_all_active_dependency_edges()?
            .into_iter()
            .filter_map(|(parent, dep)| {
                (dep == workshop_id && installed.contains(&parent)).then_some(parent)
            })
            .collect();
        if !parents.is_empty() {
            let ids: Vec<_> = parents.into_iter().map(|id| id.to_string()).collect();
            return Err(CoreError::Conflict(format!(
                "已安装的工坊条目仍依赖 {workshop_id}: {}",
                ids.join(", ")
            )));
        }
        let addon = addons
            .iter()
            .find(|addon| addon.workshop_id == Some(workshop_id))
            .ok_or_else(|| CoreError::NotFound(format!("未找到模组: {workshop_id}")))?;
        let report = self.delete_addons_locked(
            std::slice::from_ref(&addon.id),
            delete_disk_file,
            purge_known_record,
        )?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    fn delete_addons_locked(
        &self,
        addon_ids: &[AddonId],
        delete_disk_file: bool,
        purge_known_record: bool,
    ) -> Result<AddonBatchReport, CoreError> {
        let cfg = self.config();
        self.suppress_watcher();
        let target = if delete_disk_file {
            self.target_for_addons(addon_ids)
        } else {
            super::game::VpkMutationTarget::default()
        };
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| {
                delete_addons_checked(
                    &self.db,
                    &cfg,
                    &self.paths.image_cache_dir,
                    addon_ids,
                    delete_disk_file,
                    purge_known_record,
                    check,
                )
            },
            batch_did_mutate,
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report);
        if report.refresh_error.is_none() {
            self.refresh_bundles_logged();
        }
        Ok(report)
    }

    pub fn rebuild_bundles(&self) -> Result<Vec<BundleRecord>, CoreError> {
        let workspace = self.lock_workspace()?;
        let res = rebuild_auto_bundles(&self.db)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(res)
    }

    pub fn create_manual_bundle(
        &self,
        name: String,
        member_addon_ids: Vec<AddonId>,
    ) -> Result<BundleRecord, CoreError> {
        create_manual_bundle(&self.db, name, member_addon_ids)
    }

    pub fn set_bundle_locked(&self, id: &BundleId, locked: bool) -> Result<(), CoreError> {
        set_bundle_locked(&self.db, id, locked)
    }

    pub fn delete_bundle(&self, id: &BundleId) -> Result<(), CoreError> {
        let workspace = self.lock_workspace()?;
        delete_bundle(&self.db, id)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(())
    }

    pub async fn track_collection(
        &self,
        collection_id: WorkshopId,
        auto_sync: bool,
    ) -> Result<TrackedCollectionRecord, CoreError> {
        let resolver = self.resolver.read().unwrap().clone();
        track_workshop_collection(&self.db, &resolver, collection_id, auto_sync).await
    }

    pub fn untrack_collection(&self, collection_id: WorkshopId) -> Result<(), CoreError> {
        untrack_workshop_collection(&self.db, collection_id)
    }

    pub fn save_folder(&self, req: SaveFolderRequest) -> Result<AddonFolder, CoreError> {
        let saved = save_folder(&self.db, req)?;
        self.emit_workspace_update();
        Ok(saved)
    }

    pub fn move_folder(
        &self,
        folder_id: &FolderId,
        parent_id: Option<&FolderId>,
        sort_order: Option<i32>,
    ) -> Result<AddonFolder, CoreError> {
        let moved = move_folder(&self.db, folder_id, parent_id, sort_order)?;
        self.emit_workspace_update();
        Ok(moved)
    }

    pub fn delete_folder(
        &self,
        folder_id: &FolderId,
        policy: FolderDeletePolicy,
    ) -> Result<(), CoreError> {
        delete_folder(&self.db, folder_id, policy)?;
        self.emit_workspace_update();
        Ok(())
    }

    pub fn move_addons_to_folder(
        &self,
        addon_ids: &[AddonId],
        folder_id: Option<&FolderId>,
    ) -> Result<(), CoreError> {
        move_addons_to_folder(&self.db, addon_ids, folder_id)?;
        self.emit_workspace_update();
        Ok(())
    }

    pub fn set_folder_addons(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Result<AddonFolder, CoreError> {
        let updated = set_folder_addons(&self.db, folder_id, addon_ids)?;
        self.emit_workspace_update();
        Ok(updated)
    }

    pub fn import_collection_to_folder(
        &self,
        collection_id: WorkshopId,
        parent_id: Option<&FolderId>,
    ) -> Result<AddonFolder, CoreError> {
        let folder = import_collection_to_folder(&self.db, collection_id, parent_id)?;
        self.emit_workspace_update();
        Ok(folder)
    }

    fn execute_folder_plan_with_hotplug(
        &self,
        plan: FolderTogglePlan,
    ) -> Result<FolderToggleReport, CoreError> {
        let cfg = self.config();
        self.suppress_watcher();
        let target = self.target_for_folder_plan(&plan);
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| {
                execute_folder_toggle_plan(
                    &self.db,
                    &cfg,
                    &self.paths.image_cache_dir,
                    plan.clone(),
                    check,
                )
            },
            |r| batch_did_mutate(&r.batch),
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report.batch);
        Ok(report)
    }

    pub fn toggle_folder(
        &self,
        folder_id: &FolderId,
        enabled: bool,
    ) -> Result<FolderToggleReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let plan = plan_toggle_folder(&self.db, folder_id, enabled, None)?;
        let report = self.execute_folder_plan_with_hotplug(plan)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn toggle_addons_in_folder(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
        enabled: bool,
    ) -> Result<FolderToggleReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let plan = plan_toggle_addons_in_folder(&self.db, folder_id, addon_ids, enabled)?;
        let report = self.execute_folder_plan_with_hotplug(plan)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn roll_random_folder(
        &self,
        folder_id: &FolderId,
    ) -> Result<FolderToggleReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let plan = plan_roll_random_folder(&self.db, folder_id, None)?;
        let report = self.execute_folder_plan_with_hotplug(plan)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn save_profile(&self, profile: LoadoutProfile) -> Result<LoadoutProfile, CoreError> {
        save_profile(&self.db, profile)
    }

    pub fn delete_profile(&self, id: &ProfileId) -> Result<(), CoreError> {
        delete_profile(&self.db, id)
    }

    pub fn apply_profile(&self, id: &ProfileId) -> Result<ProfileApplyReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.suppress_watcher();
        let target = self.target_for_profile(id);
        let mut report = self.run_with_vpk_hotplug_if(
            &cfg,
            target,
            |check| apply_profile_checked(&self.db, id, &self.paths.image_cache_dir, &cfg, check),
            |r| batch_did_mutate(&r.batch),
        )?;
        super::game::enrich_secured_batch_report(&self.game_manager, &mut report.batch);
        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn search_by_map_code(&self, query: &str) -> Result<Vec<AddonSummary>, CoreError> {
        search_by_map_code(&self.db, query)
    }

    pub fn clear_task(&self, task_id: &TaskId) -> Result<bool, CoreError> {
        let removed = self.db.delete_task(task_id)?;
        if removed {
            self.emit_workspace_update();
        }
        Ok(removed)
    }

    pub fn clear_finished_tasks(&self) -> Result<usize, CoreError> {
        let count = self.db.clear_finished_tasks()?;
        if count > 0 {
            self.emit_workspace_update();
        }
        Ok(count)
    }
}
