use super::addonlist::{
    read_addonlist_ranks, reconcile_addonlist, resolve_addonlist_context, write_addonlist,
    AddonlistRanks, AddonlistRelMapper,
};
use super::hotplug_tx::DeferredLiveHotplug;
use super::paths_and_locks::EnginePathAliasResolver;
use super::{
    apply_hotplug_and_update, collect_reload_hints, plan_hotplug_mounts, HotplugApplySpec,
    ADDONLIST_SYNC_FAILED, HOTPLUG_SYNC_QUEUED,
};
use crate::engine::L4aEngine;
use crate::error::CoreError;
use l4a_protocol::{
    head_mounted_vpks, win_vpk_match_key, AddonDirType, AddonId, AddonSummary, AppConfig,
    CoreEvent, FileRole, HotplugReloadHints, InstallState, LoadPriorityApplyReport,
    LoadPriorityState,
};
use l4a_vpk::InGameVpkMountPlan;
use std::collections::{HashMap, HashSet};
use std::io;

pub(super) struct OrderedVpkInventory {
    pub(super) saved_load_order: Vec<AddonId>,
    pub(super) enabled_real: Vec<String>,
    pub(super) enabled_disk: Vec<String>,
    pub(super) enabled_dummies: Vec<String>,
}

pub(super) fn collect_ordered_vpk_inventory_from_db(
    db: &crate::db::LocalDb,
    cfg: &AppConfig,
    fallback_head_order: &[String],
) -> Result<OrderedVpkInventory, CoreError> {
    let rows = db.list_physical_files()?;
    let saved_load_order = db.list_load_order()?;

    let mut enabled_entries: Vec<(String, FileRole)> = rows
        .iter()
        .filter(|r| r.record.enabled && r.record.role != FileRole::Corrupted)
        .map(|r| (r.record.path.clone(), r.record.role))
        .collect();

    order_vpks_by_priority_and_addonlist(
        cfg,
        &rows,
        &saved_load_order,
        &mut enabled_entries,
        fallback_head_order,
    );

    let enabled_real: Vec<String> = enabled_entries
        .iter()
        .filter(|(_, role)| *role == FileRole::RealAddon)
        .map(|(path, _)| path.clone())
        .collect();
    let enabled_dummies: Vec<String> = enabled_entries
        .iter()
        .filter(|(_, role)| matches!(role, FileRole::DummyV1 | FileRole::DummyV2))
        .map(|(path, _)| path.clone())
        .collect();
    let enabled_disk: Vec<String> = enabled_entries.into_iter().map(|(path, _)| path).collect();

    Ok(OrderedVpkInventory {
        saved_load_order,
        enabled_real,
        enabled_disk,
        enabled_dummies,
    })
}

/// Computes the exact subset of VPK paths in `after` that participated in at least one relative
/// priority inversion against `before` (junction-aware), in `O(N)` time.
pub(super) fn compute_reordered_vpks(
    before: &[String],
    after: &[String],
    cfg: &AppConfig,
    mod_dir: &str,
) -> Vec<String> {
    if before.len() < 2 || after.len() < 2 {
        return Vec::new();
    }
    let aliases = EnginePathAliasResolver::new(cfg, mod_dir);
    let mut before_pos: HashMap<String, usize> = HashMap::with_capacity(before.len() * 2);
    for (idx, path) in before.iter().enumerate() {
        for alias in aliases.expand_one(path) {
            let key = win_vpk_match_key(&alias);
            if !key.is_empty() {
                before_pos.entry(key).or_insert(idx);
            }
        }
    }

    let mut common: Vec<(usize, &String)> = Vec::new();
    let mut seen_pos: HashSet<usize> = HashSet::new();
    for path in after {
        let matched = aliases
            .expand_one(path)
            .into_iter()
            .find_map(|alias| before_pos.get(&win_vpk_match_key(&alias)).copied());
        if let Some(pos) = matched {
            if seen_pos.insert(pos) {
                common.push((pos, path));
            }
        }
    }
    if common.len() < 2 {
        return Vec::new();
    }

    let mut inverted = vec![false; common.len()];
    let mut max_so_far = common[0].0;
    for i in 1..common.len() {
        if common[i].0 < max_so_far {
            inverted[i] = true;
        } else {
            max_so_far = common[i].0;
        }
    }
    let mut min_so_far = common[common.len() - 1].0;
    for i in (0..common.len() - 1).rev() {
        if common[i].0 > min_so_far {
            inverted[i] = true;
        } else {
            min_so_far = common[i].0;
        }
    }

    common
        .into_iter()
        .enumerate()
        .filter(|&(i, _)| inverted[i])
        .map(|(_, (_, path))| path.clone())
        .collect()
}

fn sort_installed_addons_by_priority<'a>(
    addons: &'a [AddonSummary],
    saved_rank: &HashMap<&AddonId, usize>,
    addonlist_rank: &HashMap<String, usize>,
    mapper: &AddonlistRelMapper,
) -> Vec<&'a AddonSummary> {
    let mut installed: Vec<&AddonSummary> = addons
        .iter()
        .filter(|a| a.install_state == InstallState::Installed)
        .collect();
    installed.sort_by_cached_key(|addon| {
        let r_saved = saved_rank.get(&addon.id).copied().unwrap_or(usize::MAX);
        let r_addonlist = addon
            .enabled
            .then_some(addon.current_path.as_deref())
            .flatten()
            .and_then(|cp| addonlist_rank.get(&mapper.rel_lower(cp)).copied())
            .unwrap_or(usize::MAX);
        (
            r_saved,
            r_addonlist,
            u8::from(!addon.enabled),
            addon.title.to_lowercase(),
            addon.id.as_str().to_owned(),
        )
    });
    installed
}

fn order_vpks_by_priority_and_addonlist(
    cfg: &AppConfig,
    rows: &[crate::db::repo::PhysicalFileRow],
    saved_load_order: &[AddonId],
    entries: &mut [(String, FileRole)],
    fallback_head_order: &[String],
) {
    if entries.len() <= 1 {
        return;
    }

    let addonlist_ctx = resolve_addonlist_context(cfg, true);
    let mapper = AddonlistRelMapper::new(cfg, addonlist_ctx.as_ref().map(|(_, d)| d.as_path()));
    let addonlist_rank = if let Some((ref addonlist_path, ref addons_dir)) = addonlist_ctx {
        let indexed: HashSet<String> = entries
            .iter()
            .map(|(full, _)| mapper.rel_lower(full))
            .collect();
        read_addonlist_ranks(addonlist_path, addons_dir, cfg, &indexed)
            .map(|r| r.rank_by_key)
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let mut fallback_rank: HashMap<String, usize> = HashMap::new();
    if addonlist_rank.is_empty() && fallback_head_order.len() >= 2 {
        for (idx, mounted) in fallback_head_order.iter().enumerate() {
            let norm_lower = win_vpk_match_key(mounted);
            fallback_rank.entry(norm_lower).or_insert(idx);
        }
    }

    let has_custom_order = !saved_load_order.is_empty();
    let mut meta_by_path: HashMap<String, (u8, usize, u8)> = HashMap::new();
    if has_custom_order {
        let order_rank: HashMap<&AddonId, usize> = saved_load_order
            .iter()
            .enumerate()
            .map(|(idx, id)| (id, idx))
            .collect();
        for row in rows {
            let is_dummy = u8::from(matches!(
                row.record.role,
                FileRole::DummyV1 | FileRole::DummyV2
            ));
            let r_saved = row
                .addon_id
                .as_ref()
                .and_then(|id| order_rank.get(id).copied())
                .unwrap_or(usize::MAX);
            let dir_rank = if r_saved == usize::MAX || row.record.dir_type == AddonDirType::Loading
            {
                0u8
            } else {
                1u8
            };
            meta_by_path.insert(
                win_vpk_match_key(&row.record.path),
                (is_dummy, r_saved, dir_rank),
            );
        }
    }

    entries.sort_by_cached_key(|(full, _)| {
        let rel_lower = mapper.rel_lower(full);
        let full_lower = win_vpk_match_key(full);
        let r_addonlist = addonlist_rank
            .get(&rel_lower)
            .copied()
            .unwrap_or(usize::MAX);
        let r_fallback = fallback_rank
            .get(&full_lower)
            .copied()
            .unwrap_or(usize::MAX);
        let (is_dummy, r_saved, dir_rank) = if has_custom_order {
            meta_by_path
                .get(&full_lower)
                .copied()
                .unwrap_or((0, usize::MAX, 0))
        } else {
            (0, usize::MAX, 0)
        };
        (
            is_dummy,
            r_saved,
            dir_rank,
            r_addonlist,
            r_fallback,
            rel_lower,
            full_lower,
        )
    });
}

impl L4aEngine {
    pub(super) fn collect_ordered_vpk_inventory(
        &self,
        cfg: &AppConfig,
        fallback_head_order: &[String],
    ) -> Result<OrderedVpkInventory, CoreError> {
        collect_ordered_vpk_inventory_from_db(&self.db, cfg, fallback_head_order)
    }

    pub(super) fn collect_enabled_real_vpks_ordered(
        &self,
        cfg: &AppConfig,
        fallback_head_order: &[String],
    ) -> Result<Vec<String>, CoreError> {
        Ok(self
            .collect_ordered_vpk_inventory(cfg, fallback_head_order)?
            .enabled_real)
    }

    pub(super) fn sync_addonlist_for_load_order_best_effort(&self, cfg: &AppConfig) {
        let Ok(inv) = self.collect_ordered_vpk_inventory(cfg, &[]) else {
            return;
        };
        if inv.saved_load_order.is_empty() {
            return;
        }
        let mut desired = inv.enabled_real.clone();
        let priority_order = Some((inv.enabled_real.as_slice(), inv.enabled_dummies.as_slice()));
        if let Err(err) = reconcile_addonlist(
            cfg,
            &inv.enabled_disk,
            &[],
            &mut desired,
            false,
            priority_order,
        )
        .and_then(write_addonlist)
        {
            tracing::warn!(
                error = %err,
                "Failed to pre-sync addonlist.txt with saved load priority before launching game"
            );
        }
    }

    pub(crate) fn compute_load_priority_state(
        &self,
        cfg: &AppConfig,
        addons: &[AddonSummary],
    ) -> Result<LoadPriorityState, CoreError> {
        let saved_order = self.db.list_load_order()?;
        let custom_order_active = !saved_order.is_empty();
        let saved_rank: HashMap<&AddonId, usize> = saved_order
            .iter()
            .enumerate()
            .map(|(idx, id)| (id, idx))
            .collect();

        let physical_rows = self.db.list_physical_files()?;
        let addonlist_ctx = resolve_addonlist_context(cfg, true);
        let addonlist_found = addonlist_ctx.is_some();
        let mapper = AddonlistRelMapper::new(cfg, addonlist_ctx.as_ref().map(|(_, d)| d.as_path()));
        let indexed = mapper.indexed_from_rows_and_addons(&physical_rows, addons);

        let mut addonlist_unreadable = false;
        let ranks = if let Some((ref addonlist_path, ref addons_dir)) = addonlist_ctx {
            match read_addonlist_ranks(addonlist_path, addons_dir, cfg, &indexed) {
                Ok(parsed) => parsed,
                Err(_) => {
                    addonlist_unreadable = true;
                    AddonlistRanks::default()
                }
            }
        } else {
            AddonlistRanks::default()
        };

        let installed =
            sort_installed_addons_by_priority(addons, &saved_rank, &ranks.rank_by_key, &mapper);
        let ordered_addon_ids: Vec<AddonId> = installed.iter().map(|a| a.id.clone()).collect();
        let mut addonlist_disabled_addon_ids = Vec::new();
        let mut expected_enabled_keys: Vec<String> = Vec::new();
        let mut seen_expected = HashSet::new();

        for addon in &installed {
            if !addon.enabled {
                continue;
            }
            if let Some(ref cp) = addon.current_path {
                let rel_lower = mapper.rel_lower(cp);
                if !rel_lower.is_empty() {
                    if ranks.disabled_keys.contains(&rel_lower) {
                        addonlist_disabled_addon_ids.push(addon.id.clone());
                    }
                    if seen_expected.insert(rel_lower.clone()) {
                        expected_enabled_keys.push(rel_lower);
                    }
                }
            }
        }

        let addonlist_out_of_sync = if !custom_order_active || !addonlist_found {
            false
        } else if addonlist_unreadable {
            true
        } else {
            let mut prev_rank: Option<usize> = None;
            let mut max_expected_rank: Option<usize> = None;
            let mut drift = false;
            for key in &expected_enabled_keys {
                let Some(&rank) = ranks.rank_by_key.get(key) else {
                    drift = true;
                    break;
                };
                if prev_rank.is_some_and(|prev| rank <= prev) {
                    drift = true;
                    break;
                }
                prev_rank = Some(rank);
                max_expected_rank = Some(rank);
            }
            if !drift {
                if let Some(max_real) = max_expected_rank {
                    drift = physical_rows
                        .iter()
                        .filter(|r| {
                            r.record.enabled
                                && matches!(r.record.role, FileRole::DummyV1 | FileRole::DummyV2)
                        })
                        .filter_map(|r| {
                            ranks
                                .rank_by_key
                                .get(&mapper.rel_lower(&r.record.path))
                                .copied()
                        })
                        .any(|dummy_rank| dummy_rank < max_real);
                }
            }
            drift
        };

        Ok(LoadPriorityState {
            custom_order_active,
            ordered_addon_ids,
            addonlist_found,
            addonlist_out_of_sync,
            addonlist_disabled_addon_ids,
        })
    }

    pub fn set_addon_load_order(
        &self,
        addon_ids: &[AddonId],
    ) -> Result<LoadPriorityApplyReport, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        let known_ids: HashSet<AddonId> = self
            .db
            .list_addons()?
            .into_iter()
            .map(|addon| addon.id)
            .collect();
        let filtered_ids: Vec<AddonId> = addon_ids
            .iter()
            .filter(|id| known_ids.contains(*id))
            .cloned()
            .collect();
        self.db.replace_load_order(&filtered_ids)?;
        let saved_order = self.db.list_load_order()?;

        let (active_session, unhooked_running) = self.probe_hotplug_session(
            &cfg,
            false,
            "Failed to establish live game hook session before applying load priority",
        );

        let fallback_head = active_session
            .as_ref()
            .map(|(_, snap)| head_mounted_vpks(&snap.mounted_vpks))
            .unwrap_or(&[]);
        let inv = self.collect_ordered_vpk_inventory(&cfg, fallback_head)?;
        let mut desired_vpks = inv.enabled_real.clone();

        let mut report = LoadPriorityApplyReport {
            ordered_count: saved_order.len(),
            addonlist_synced: false,
            applied_live: false,
            requires_restart: false,
            warnings: Vec::new(),
        };

        let priority_order = (!saved_order.is_empty())
            .then_some((inv.enabled_real.as_slice(), inv.enabled_dummies.as_slice()));
        let require_existing = saved_order.is_empty() && !cfg.enable_hotplug;

        let write_result = || {
            let mut desired_try = inv.enabled_real.clone();
            let plan = reconcile_addonlist(
                &cfg,
                &inv.enabled_disk,
                &[],
                &mut desired_try,
                require_existing,
                priority_order,
            )?;
            let had_target = plan.is_some();
            write_addonlist(plan)?;
            Ok::<(bool, Vec<String>), io::Error>((had_target, desired_try))
        };

        let sync_res = match write_result() {
            Ok(ok) => Ok(ok),
            Err(err) if err.kind() == io::ErrorKind::Other => write_result(),
            Err(err) => Err(err),
        };
        let addonlist_sync_ok = match sync_res {
            Ok((synced, updated_desired)) => {
                report.addonlist_synced = synced;
                desired_vpks = updated_desired;
                true
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed to sync addonlist.txt after load priority update");
                report.warnings.push(ADDONLIST_SYNC_FAILED.to_string());
                if cfg.enable_hotplug {
                    self.defer_hotplug(
                        &cfg,
                        active_session.as_ref().map(|(pid, _)| {
                            DeferredLiveHotplug::sync(*pid, HotplugReloadHints::default())
                        }),
                        Some(Vec::new()),
                    );
                }
                false
            }
        };

        if !addonlist_sync_ok {
            // Fail closed: never execute live Hotplug mutations when addonlist.txt could not be
            // safely read/written (in-game "0" flags would be unknown and Main Menu
            // `update_addon_paths` would read a stale/unreadable file).
        } else if let Some((pid, snap)) = active_session {
            let active_mounted = if snap.is_connected {
                head_mounted_vpks(&snap.mounted_vpks)
            } else {
                snap.mounted_vpks.as_slice()
            };
            let reordered_vpks =
                compute_reordered_vpks(active_mounted, &desired_vpks, &cfg, &snap.mod_dir);

            let plan = if reordered_vpks.is_empty() {
                InGameVpkMountPlan::default()
            } else {
                plan_hotplug_mounts(
                    &cfg,
                    &snap,
                    &reordered_vpks,
                    &inv.enabled_real,
                    &snap.mounted_vpks,
                    false,
                )
            };
            let server_restricted_in_game = snap.is_connected
                && snap.addons_restricted_by_server()
                && !saved_order.is_empty()
                && !desired_vpks.is_empty();
            let should_update_hook = !reordered_vpks.is_empty()
                || snap.dirty_in_game
                || (snap.is_connected && !saved_order.is_empty() && !desired_vpks.is_empty());

            if should_update_hook {
                let hints = collect_reload_hints(&plan.mount_vpks);
                match apply_hotplug_and_update(
                    &self.game_manager,
                    &cfg,
                    &snap,
                    &HotplugApplySpec {
                        pid,
                        unmounts: &[],
                        mounts: &plan.mount_vpks,
                        scope_candidates: &reordered_vpks,
                        desired: &desired_vpks,
                        on_disk: &inv.enabled_real,
                        hints: &hints,
                        pre_unmount_applied: false,
                        temporary_restore: false,
                        restricted_warning: !plan.deferred_server_restricted_vpks.is_empty()
                            || server_restricted_in_game,
                        selective_warning: !plan.deferred_selective_vpks.is_empty(),
                    },
                ) {
                    Ok(hotplug_report) => {
                        for w in &hotplug_report.warnings {
                            if !report.warnings.iter().any(|existing| existing == w) {
                                report.warnings.push(w.clone());
                            }
                        }
                        report.applied_live =
                            !plan.mount_vpks.is_empty() && !hotplug_report.mounted_vpks.is_empty();
                        if report.applied_live || !hotplug_report.warnings.is_empty() {
                            self.events.emit(CoreEvent::AddonHotplugApplied {
                                report: hotplug_report,
                            });
                        }
                    }
                    Err(err) => {
                        if self.handle_hotplug_apply_error(
                            &cfg,
                            pid,
                            &snap,
                            HotplugReloadHints::default(),
                            err,
                            "Failed to apply live load priority hotplug",
                        ) {
                            report.warnings.push(HOTPLUG_SYNC_QUEUED.to_string());
                        }
                    }
                }
            }
        } else if unhooked_running && !saved_order.is_empty() && !inv.enabled_real.is_empty() {
            report.requires_restart = true;
        }

        drop(workspace);
        self.emit_workspace_update();
        Ok(report)
    }

    pub fn reset_addon_load_order(&self) -> Result<LoadPriorityState, CoreError> {
        let workspace = self.lock_workspace()?;
        let cfg = self.config();
        self.db.clear_load_order()?;
        let addons = self.db.list_addons()?;
        let state = self.compute_load_priority_state(&cfg, &addons)?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(state)
    }
}
