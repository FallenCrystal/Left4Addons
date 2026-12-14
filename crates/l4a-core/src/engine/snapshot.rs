use super::L4aEngine;
use crate::error::CoreError;
use crate::grouping::rebuild_auto_bundles;
use crate::reconcile::{auto_resolve_by_policy_checked, select_auto_policy_action};
use crate::scanner::scan_workspace;
use l4a_protocol::{CoreEvent, DashboardSnapshot};
use std::collections::HashMap;

impl L4aEngine {
    pub fn scan(&self) -> Result<DashboardSnapshot, CoreError> {
        self.scan_internal(false)
    }

    pub fn scan_external(&self) -> Result<DashboardSnapshot, CoreError> {
        self.scan_internal(true)
    }

    pub(super) fn refresh_bundles_logged(&self) {
        if let Err(err) = rebuild_auto_bundles(&self.db) {
            tracing::warn!(error = %err, "Failed to rebuild campaign bundles automatically");
        }
    }

    fn scan_internal(&self, external_change: bool) -> Result<DashboardSnapshot, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        scan_workspace(&self.db, &cfg, &self.paths.image_cache_dir)?;
        let issues = self.db.list_open_reconcile_issues()?;
        let auto_issue_actions: Vec<_> = issues
            .iter()
            .filter_map(|issue| {
                select_auto_policy_action(&cfg, issue).map(|act| (issue.id.clone(), Some(act)))
            })
            .collect();
        if !auto_issue_actions.is_empty() {
            self.suppress_watcher();
            let target = self.target_for_issues_with_actions(&auto_issue_actions);
            match self.run_with_vpk_hotplug_issues_if(
                &cfg,
                target,
                |check| {
                    auto_resolve_by_policy_checked(
                        &self.db,
                        &cfg,
                        &self.paths.image_cache_dir,
                        &issues,
                        check,
                    )
                },
                |(resolved, _)| *resolved > 0,
            ) {
                Ok((resolved, Some(err))) => {
                    tracing::warn!(
                        resolved,
                        error = %err,
                        "Partial failure during automatic reconcile policy"
                    );
                    if resolved == 0 {
                        if let CoreError::Conflict(msg) = err {
                            tracing::warn!(
                                error = %msg,
                                "Deferred automatic reconcile policy while VPK is actively in use in-game"
                            );
                        } else {
                            return Err(err);
                        }
                    }
                }
                Ok(_) => {}
                Err(CoreError::Conflict(msg)) => {
                    tracing::warn!(
                        error = %msg,
                        "Deferred automatic reconcile policy while VPK is actively in use in-game"
                    );
                }
                Err(err) => return Err(err),
            }
        }
        self.refresh_bundles_logged();
        let snapshot = self.snapshot_locked()?;
        drop(workspace);
        if !snapshot.open_issues.is_empty() {
            self.events.emit(CoreEvent::ReconcileIssuesDetected {
                count: snapshot.open_issues.len(),
            });
        }
        self.events
            .emit(CoreEvent::SnapshotUpdated { external_change });
        Ok(snapshot)
    }

    pub fn snapshot(&self) -> Result<DashboardSnapshot, CoreError> {
        let _workspace = self.lock_workspace()?;
        self.snapshot_locked()
    }

    pub(super) fn snapshot_locked(&self) -> Result<DashboardSnapshot, CoreError> {
        let filter_cache = self.filter_cache.lock().unwrap();
        let config = self.config();
        let addons = self.db.list_addons()?;
        let filter_policy_signature = self.current_filter_policy_signature(&config);
        let raw_verdict_rows = self
            .db
            .list_filter_verdicts_for_policy(&filter_policy_signature, None)?;

        let addon_sigs_by_key: HashMap<String, String> = addons
            .iter()
            .map(|addon| {
                (
                    format!("addon:{}", addon.id.as_str()),
                    crate::filter::compute_addon_state_sig(addon),
                )
            })
            .collect();

        let cached_filter_verdicts = raw_verdict_rows
            .into_iter()
            .filter_map(|row| {
                if let Some(current_sig) = addon_sigs_by_key.get(&row.verdict.target_key) {
                    if row.addon_state_sig.as_deref() != Some(current_sig.as_str()) {
                        return None;
                    }
                } else if row.addon_state_sig.is_some() {
                    return None;
                }
                Some(row.verdict)
            })
            .collect();

        let load_priority = self.compute_load_priority_state(&config, &addons)?;

        Ok(DashboardSnapshot {
            host_os: std::env::consts::OS.to_string(),
            config,
            addons,
            bundles: self.db.list_bundles()?,
            collections: self.db.list_tracked_collections()?,
            folders: self.db.list_folders()?,
            profiles: self.db.list_profiles()?,
            open_issues: self.db.list_open_reconcile_issues()?,
            tasks: self.db.list_tasks()?,
            filter_exclusions: self.db.list_filter_exclusions()?,
            cached_filter_verdicts,
            filter_policy_signature,
            filter_cache_generation: filter_cache.generation,
            load_priority,
        })
    }
}
