use super::context::{FolderContext, LogicalEntry};
use super::{dedup_preserve, FolderTogglePlan};
use l4a_protocol::{AddonDirType, AddonId, FolderId, FolderMode};
use std::collections::{HashMap, HashSet};

#[derive(Default, Clone, Copy)]
pub(super) struct SubtreeSelectOpts<'a> {
    pub(super) reroll_under: Option<&'a HashSet<FolderId>>,
    pub(super) pinned: Option<&'a HashMap<FolderId, LogicalEntry>>,
    pub(super) normal_leaf_targets: Option<(&'a FolderId, &'a HashSet<AddonId>)>,
    pub(super) remembered_filter: Option<&'a HashSet<AddonId>>,
}

impl FolderContext {
    pub(super) fn pick_roll_index(&self, entries: &[LogicalEntry], seed: Option<u64>) -> usize {
        let inactive: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.loading_ids().iter().any(|id| self.is_enabled(id)))
            .map(|(i, _)| i)
            .collect();
        if entries.len() >= 2 && !inactive.is_empty() {
            inactive[pick_index(inactive.len(), seed)]
        } else {
            pick_index(entries.len(), seed)
        }
    }

    fn expand_logical_entry(
        &self,
        entry: &LogicalEntry,
        rng_seed: Option<u64>,
        opts: SubtreeSelectOpts<'_>,
        active_enable_folders: &mut HashSet<FolderId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) -> Vec<AddonId> {
        match entry {
            LogicalEntry::Addon(id) => vec![id.clone()],
            LogicalEntry::Bundle(ids) => ids.clone(),
            LogicalEntry::Subfolder {
                folder_id: child_id,
                ..
            } => self.select_enable_targets_for_subtree(
                child_id,
                derive_sub_seed(rng_seed, child_id.as_str()),
                opts,
                active_enable_folders,
                remember_updates,
            ),
        }
    }

    pub(super) fn select_enable_targets_for_subtree(
        &self,
        folder_id: &FolderId,
        rng_seed: Option<u64>,
        opts: SubtreeSelectOpts<'_>,
        active_enable_folders: &mut HashSet<FolderId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) -> Vec<AddonId> {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return Vec::new();
        };
        if let Some(entry) = opts.pinned.and_then(|m| m.get(folder_id)) {
            let branch = self.expand_logical_entry(
                entry,
                rng_seed,
                SubtreeSelectOpts {
                    remembered_filter: None,
                    ..opts
                },
                active_enable_folders,
                remember_updates,
            );
            remember_updates.push((folder_id.clone(), branch.clone()));
            return branch;
        }

        let direct_loading: Vec<AddonId> = folder
            .addon_ids
            .iter()
            .filter(|id| self.is_in_dir(id, AddonDirType::Loading))
            .cloned()
            .collect();
        let children = self.children_by_parent.get(&Some(folder_id.clone()));

        match folder.mode {
            FolderMode::Normal => {
                if let Some((leaf_id, targets)) = opts.normal_leaf_targets {
                    if leaf_id == folder_id {
                        let mut selected: Vec<AddonId> = direct_loading
                            .into_iter()
                            .filter(|id| self.is_enabled(id) || targets.contains(id))
                            .collect();
                        if let Some(child_ids) = children {
                            for child_id in child_ids {
                                if self
                                    .subtree_ids_in_dir(child_id, AddonDirType::Loading)
                                    .iter()
                                    .any(|id| self.is_enabled(id))
                                {
                                    selected.extend(self.select_enable_targets_for_subtree(
                                        child_id,
                                        derive_sub_seed(rng_seed, child_id.as_str()),
                                        opts,
                                        active_enable_folders,
                                        remember_updates,
                                    ));
                                }
                            }
                        }
                        return selected;
                    }
                }
                if let Some(rem_set) = opts.remembered_filter {
                    let rem_direct: Vec<AddonId> = direct_loading
                        .iter()
                        .filter(|id| rem_set.contains(*id))
                        .cloned()
                        .collect();
                    let matching_children: Vec<&FolderId> = children
                        .into_iter()
                        .flatten()
                        .filter(|cid| {
                            self.subtree_ids_in_dir(cid, AddonDirType::Loading)
                                .iter()
                                .any(|id| rem_set.contains(id))
                        })
                        .collect();
                    if !rem_direct.is_empty() || !matching_children.is_empty() {
                        let mut selected = rem_direct;
                        for child_id in matching_children {
                            selected.extend(self.select_enable_targets_for_subtree(
                                child_id,
                                derive_sub_seed(rng_seed, child_id.as_str()),
                                opts,
                                active_enable_folders,
                                remember_updates,
                            ));
                        }
                        return selected;
                    }
                }
                active_enable_folders.insert(folder_id.clone());
                let mut selected = direct_loading;
                if let Some(child_ids) = children {
                    for child_id in child_ids {
                        selected.extend(self.select_enable_targets_for_subtree(
                            child_id,
                            derive_sub_seed(rng_seed, child_id.as_str()),
                            opts,
                            active_enable_folders,
                            remember_updates,
                        ));
                    }
                }
                selected
            }
            FolderMode::Lockstep => {
                active_enable_folders.insert(folder_id.clone());
                let mut selected = direct_loading;
                let child_opts = SubtreeSelectOpts {
                    remembered_filter: None,
                    ..opts
                };
                if let Some(child_ids) = children {
                    for child_id in child_ids {
                        selected.extend(self.select_enable_targets_for_subtree(
                            child_id,
                            derive_sub_seed(rng_seed, child_id.as_str()),
                            child_opts,
                            active_enable_folders,
                            remember_updates,
                        ));
                    }
                }
                selected
            }
            FolderMode::Single | FolderMode::SingleRandom => {
                let entries = self.logical_entries(folder_id);
                if entries.is_empty() {
                    return Vec::new();
                }
                let should_reroll = folder.mode == FolderMode::SingleRandom
                    && opts.reroll_under.is_some_and(|s| s.contains(folder_id));
                let mut used_remembered: Option<HashSet<AddonId>> = None;
                let chosen_idx = if should_reroll {
                    self.pick_roll_index(&entries, rng_seed)
                } else {
                    let active_idx = entries
                        .iter()
                        .position(|e| e.loading_ids().iter().any(|id| self.is_enabled(id)));
                    let rem = self
                        .remembered_by_folder
                        .get(folder_id)
                        .map_or(&[][..], Vec::as_slice);
                    let remembered_idx = active_idx
                        .is_none()
                        .then(|| {
                            entries
                                .iter()
                                .position(|e| e.loading_ids().iter().any(|id| rem.contains(id)))
                        })
                        .flatten();
                    if remembered_idx.is_some() {
                        used_remembered = Some(rem.iter().cloned().collect());
                    }
                    active_idx.or(remembered_idx).unwrap_or_else(|| {
                        if folder.mode == FolderMode::SingleRandom {
                            pick_index(entries.len(), rng_seed)
                        } else {
                            0
                        }
                    })
                };
                let branch = self.expand_logical_entry(
                    &entries[chosen_idx],
                    rng_seed,
                    SubtreeSelectOpts {
                        remembered_filter: used_remembered.as_ref(),
                        ..opts
                    },
                    active_enable_folders,
                    remember_updates,
                );
                remember_updates.push((folder_id.clone(), branch.clone()));
                branch
            }
        }
    }

    pub(super) fn record_disabled_single_remembers(
        &self,
        to_disable: &[AddonId],
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        if to_disable.is_empty() {
            return;
        }
        let disable_set: HashSet<&AddonId> = to_disable.iter().collect();
        let recorded: HashSet<FolderId> =
            remember_updates.iter().map(|(id, _)| id.clone()).collect();
        for fid in &self.folder_order {
            if recorded.contains(fid) || !self.is_single_mode(fid) {
                continue;
            }
            let active: Vec<AddonId> = self
                .subtree_ids_in_dir(fid, AddonDirType::Loading)
                .into_iter()
                .filter(|id| self.is_enabled(id))
                .collect();
            if !active.is_empty() && active.iter().all(|id| disable_set.contains(id)) {
                remember_updates.push((fid.clone(), active));
            }
        }
    }

    fn collect_ancestor_exclusions(
        &self,
        folder_id: &FolderId,
        selected: &[AddonId],
        to_disable: &mut Vec<AddonId>,
        skipped_workshop: &mut Vec<AddonId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        let selected_set: HashSet<&AddonId> = selected.iter().collect();
        for (ancestor_id, active_child_id) in self.ancestors_with_child(folder_id) {
            if !self.is_single_mode(&ancestor_id) {
                continue;
            }
            let active_subtree: HashSet<FolderId> = self
                .subtree_folder_ids(&active_child_id)
                .into_iter()
                .collect();
            for fid in self.subtree_folder_ids(&ancestor_id) {
                if active_subtree.contains(&fid) {
                    continue;
                }
                let Some(folder) = self.folders_by_id.get(&fid) else {
                    continue;
                };
                for aid in &folder.addon_ids {
                    if !self.is_enabled(aid) || selected_set.contains(aid) {
                        continue;
                    }
                    if self.is_in_dir(aid, AddonDirType::Loading) {
                        to_disable.push(aid.clone());
                    } else if self.is_in_dir(aid, AddonDirType::Workshop) {
                        skipped_workshop.push(aid.clone());
                    }
                }
            }
            if !selected.is_empty() {
                remember_updates.push((ancestor_id, selected.to_vec()));
            }
        }
    }

    pub(super) fn finish_disable_plan(&self, scope_id: &FolderId) -> FolderTogglePlan {
        let to_disable: Vec<AddonId> = self
            .subtree_ids_in_dir(scope_id, AddonDirType::Loading)
            .into_iter()
            .filter(|id| self.is_enabled(id))
            .collect();
        let skipped_workshop: Vec<AddonId> = self
            .subtree_ids_in_dir(scope_id, AddonDirType::Workshop)
            .into_iter()
            .filter(|id| self.is_enabled(id))
            .collect();
        let mut remember_updates = Vec::new();
        self.record_disabled_single_remembers(&to_disable, &mut remember_updates);
        FolderTogglePlan::without_enable(scope_id, to_disable, skipped_workshop, remember_updates)
    }

    pub(super) fn finish_enable_plan(
        &self,
        scope_folder_id: &FolderId,
        selected_addon_ids: Vec<AddonId>,
        mut remember_updates: Vec<(FolderId, Vec<AddonId>)>,
        mut skipped_workshop_only: Vec<AddonId>,
        active_enable_folders: &HashSet<FolderId>,
        disable_unselected_in_scope: bool,
    ) -> FolderTogglePlan {
        let selected_addon_ids = dedup_preserve(selected_addon_ids);
        let selected_set: HashSet<&AddonId> = selected_addon_ids.iter().collect();
        let to_enable: Vec<AddonId> = selected_addon_ids
            .iter()
            .filter(|id| !self.is_enabled(id))
            .cloned()
            .collect();
        let mut to_disable = Vec::new();
        if disable_unselected_in_scope {
            for fid in self.subtree_folder_ids(scope_folder_id) {
                let Some(folder) = self.folders_by_id.get(&fid) else {
                    continue;
                };
                let wants_ws_enabled = active_enable_folders.contains(&fid);
                for aid in &folder.addon_ids {
                    if self.is_in_dir(aid, AddonDirType::Loading) {
                        if self.is_enabled(aid) && !selected_set.contains(aid) {
                            to_disable.push(aid.clone());
                        }
                    } else if self.is_in_dir(aid, AddonDirType::Workshop)
                        && self.is_enabled(aid) != wants_ws_enabled
                    {
                        skipped_workshop_only.push(aid.clone());
                    }
                }
            }
        }
        self.collect_ancestor_exclusions(
            scope_folder_id,
            &selected_addon_ids,
            &mut to_disable,
            &mut skipped_workshop_only,
            &mut remember_updates,
        );
        self.record_disabled_single_remembers(&to_disable, &mut remember_updates);
        FolderTogglePlan {
            folder_id: scope_folder_id.clone(),
            to_enable: dedup_preserve(to_enable),
            to_disable: dedup_preserve(to_disable),
            selected_addon_ids,
            skipped_workshop_only: dedup_preserve(skipped_workshop_only),
            remember_updates,
        }
    }
}

fn derive_sub_seed(seed: Option<u64>, salt: &str) -> Option<u64> {
    seed.map(|mut h| {
        h ^= 0x9e37_79b9_7f4a_7c15;
        for b in salt.bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x1000_0000_01b3);
        }
        h ^ (h >> 30)
    })
}

fn pick_index(len: usize, seed_override: Option<u64>) -> usize {
    if len <= 1 {
        return 0;
    }
    match seed_override {
        Some(raw) => (raw as usize) % len,
        None => fastrand::usize(0..len),
    }
}
